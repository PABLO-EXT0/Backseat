//! One phone connection, over any byte stream. The home network gives it a TCP
//! socket; the relay link ([`crate::relay`]) gives it one it dialled out.

use std::collections::HashSet;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, ReadHalf, WriteHalf, split};
use tokio::net::TcpListener;
use tokio::sync::{Mutex, broadcast, mpsc, watch};
use tokio::time::timeout;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;

use crate::desktop::{Desktop, Frame, Input, Speaker};
use crate::identity::{Admit, Identity, fingerprint};
use crate::log::log;
use crate::proto::{self, Msg, Role};
use crate::relay;
use crate::sessions::{Sessions, Strangers};
use crate::tls;

/// Time to finish the handshake and say hello.
const HELLO_WITHIN: Duration = Duration::from_secs(10);
/// A control connection pings more often than this, or it is gone.
const QUIET_LIMIT: Duration = Duration::from_secs(15);
/// The same while a button or modifier is down, so that it does not stay down
/// for long on a laptop someone is using.
const HELD_QUIET_LIMIT: Duration = Duration::from_secs(5);
const MIC_QUIET_LIMIT: Duration = Duration::from_secs(5);
const SEND_WITHIN: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub struct Server {
    identity: Identity,
    desktop: Arc<dyn Desktop>,
    acceptor: TlsAcceptor,
    strangers: Strangers,
    sessions: Sessions,
    /// One microphone at a time, and the newest connection gets it.
    mic_slot: Arc<Mutex<()>>,
    mic_turn: Arc<watch::Sender<u64>>,
    /// The same for who plays the laptop's sound.
    sound_slot: Arc<Mutex<()>>,
    sound_turn: Arc<watch::Sender<u64>>,
    closing: Arc<watch::Sender<bool>>,
    name: String,
    relay: Arc<watch::Sender<Option<relay::Config>>>,
    /// Set for connections that come through the relay. Changes when the relay
    /// they came through is no longer the one set up.
    away: Option<watch::Receiver<Option<relay::Config>>>,
}

impl Server {
    pub fn new(identity: Identity, desktop: Arc<dyn Desktop>, name: String) -> Result<Self> {
        let acceptor = TlsAcceptor::from(tls::server_config(&identity)?);
        Ok(Self {
            identity,
            desktop,
            acceptor,
            strangers: Strangers::default(),
            sessions: Sessions::default(),
            mic_slot: Arc::default(),
            mic_turn: Arc::new(watch::Sender::new(0)),
            sound_slot: Arc::default(),
            sound_turn: Arc::new(watch::Sender::new(0)),
            closing: Arc::new(watch::Sender::new(false)),
            name,
            relay: Arc::new(watch::Sender::new(None)),
            away: None,
        })
    }

    /// Sets or forgets the relay. Connections through another one end.
    pub fn set_relay(&self, config: Option<relay::Config>) {
        self.relay.send_if_modified(|old| {
            let changed = *old != config;
            *old = config;
            changed
        });
    }

    pub fn relay(&self) -> Option<relay::Config> {
        self.relay.borrow().clone()
    }

    pub(crate) fn relay_changes(&self) -> watch::Receiver<Option<relay::Config>> {
        self.relay.subscribe()
    }

    /// The same server, for a connection that comes through the relay.
    pub fn relayed(&self) -> Self {
        Self {
            away: Some(self.relay.subscribe()),
            ..self.clone()
        }
    }

    /// What is connected now: the phone's name and what the connection is for.
    pub fn connected(&self) -> Vec<(String, Role)> {
        self.sessions.list()
    }

    /// Ends every connection and waits, so the microphone and held keys are
    /// put back before the program exits.
    pub async fn close(&self) {
        self.closing.send_replace(true);
        let _ = timeout(Duration::from_secs(5), self.sessions.empty()).await;
    }

    pub async fn listen(&self, listener: TcpListener) {
        loop {
            // Running out of file handles for a moment must not stop the server.
            let (socket, from) = match listener.accept().await {
                Ok(accepted) => accepted,
                Err(e) => {
                    log(&format!("could not accept: {e}"));
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    continue;
                }
            };
            let _ = socket.set_nodelay(true);
            let server = self.clone();
            tokio::spawn(async move {
                if let Err(e) = server.serve(socket, Some(from.ip())).await {
                    log(&format!("{from}: {e:#}"));
                }
            });
        }
    }

    /// `from` is the peer's address, when the stream has one of its own.
    pub async fn serve<S>(&self, stream: S, from: Option<IpAddr>) -> Result<()>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let stranger = self.strangers.enter(from, self.away.is_some());
        // Subscribed before the phone is checked, so a removal cannot slip between.
        let mut removals = self.identity.removals();
        let mut closing = self.closing.subscribe();
        let (stream, role, phone) = tokio::select! {
            hello = timeout(HELLO_WITHIN, self.hello(stream)) => hello.context("no hello in time")??,
            () = stranger.pushed_out() => bail!("made way for a newer connection"),
        };
        drop(stranger);

        let name = self
            .identity
            .phones()
            .into_iter()
            .find(|p| p.fingerprint == phone)
            .map_or_else(|| "a phone".into(), |p| p.name);
        let _listed = self.sessions.add(&name, role);
        match role {
            Role::Control => self.desktop.notice(&format!("{name} is connected")),
            Role::Screen => self
                .desktop
                .notice(&format!("{name} is watching the screen")),
            Role::Mic | Role::Sound => {}
        }
        let session = async {
            match role {
                Role::Control => self.control(stream).await,
                Role::Mic => self.mic(stream, &name).await,
                Role::Screen => self.screen(stream).await,
                Role::Sound => self.sound(stream, &name).await,
            }
        };
        let removed = async {
            while removals.changed().await.is_ok() {
                if !self.identity.is_paired(&phone) {
                    break;
                }
            }
        };
        let mut away = self.away.clone();
        let relay_gone = async {
            match &mut away {
                Some(changes) => {
                    let _ = changes.changed().await;
                }
                None => std::future::pending().await,
            }
        };
        let result = tokio::select! {
            result = session => result,
            () = relay_gone => Ok(()),
            () = removed => Ok(()),
            _ = closing.wait_for(|closing| *closing) => Ok(()),
        };
        match role {
            Role::Control => self.desktop.notice(&format!("{name} disconnected")),
            Role::Screen => self
                .desktop
                .notice(&format!("{name} stopped watching the screen")),
            Role::Mic | Role::Sound => {}
        }
        result
    }

    async fn hello<S>(&self, stream: S) -> Result<(TlsStream<S>, Role, String)>
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        let mut stream = self.acceptor.accept(stream).await?;
        let phone = fingerprint(
            stream
                .get_ref()
                .1
                .peer_certificates()
                .and_then(<[_]>::first)
                .context("no certificate")?,
        );
        let (kind, body) = proto::read_frame(&mut stream, proto::MAX_HELLO).await?;
        let Msg::Hello {
            version,
            role,
            name,
            pair,
        } = proto::parse(kind, &body)?
        else {
            bail!("did not say hello");
        };
        let refusal = if version != proto::VERSION {
            Some("version")
        } else {
            match self.identity.admit(&phone, &name, pair.as_deref())? {
                Admit::Refused => Some("not_paired"),
                Admit::Paired => {
                    log(&format!("paired a new phone: {phone}"));
                    self.desktop
                        .notice(&format!("A new phone was paired: {name}"));
                    None
                }
                Admit::Known => None,
            }
        };
        if let Some(reason) = refusal {
            proto::write_msg(
                &mut stream,
                &Msg::Refused {
                    reason: reason.into(),
                },
            )
            .await?;
            stream.shutdown().await?;
            bail!("refused: {reason}");
        }
        let welcome = Msg::Welcome {
            version: proto::VERSION,
            name: self.name.clone(),
        };
        proto::write_msg(&mut stream, &welcome).await?;
        Ok((stream, role, phone))
    }

    async fn control<S>(&self, mut stream: TlsStream<S>) -> Result<()>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        // So a phone paired before the relay was set up learns of it at home.
        let mut changes = self.relay.subscribe();
        let relay = relay::message(changes.borrow_and_update().as_ref());
        // Through the relay, a change ends the connection instead.
        let changes = self.away.is_none().then_some(changes);
        timeout(SEND_WITHIN, proto::write_msg(&mut stream, &relay)).await??;
        if self.desktop.locked() {
            timeout(SEND_WITHIN, proto::write_msg(&mut stream, &Msg::Locked)).await??;
        }
        let (reader, writer) = split(stream);
        let (send, outgoing) = mpsc::channel(32);
        let mut input = Held(self.desktop.input()?);
        let copied = self.desktop.clipboard();
        tokio::select! {
            result = self.commands(reader, &mut input, send) => result,
            result = replies(writer, outgoing, copied, changes) => result,
        }
    }

    async fn commands<S>(
        &self,
        mut reader: ReadHalf<TlsStream<S>>,
        input: &mut Held,
        send: mpsc::Sender<Msg>,
    ) -> Result<()>
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        let mut buttons = HashSet::new();
        let mut mods = 0;
        loop {
            let limit = if buttons.is_empty() && mods == 0 {
                QUIET_LIMIT
            } else {
                HELD_QUIET_LIMIT
            };
            let (kind, body) =
                timeout(limit, proto::read_frame(&mut reader, proto::MAX_FROM_PHONE))
                    .await
                    .context("the phone went quiet")??;
            let input = &mut input.0;
            // One failed action must not drop the connection.
            let done = match proto::parse(kind, &body)? {
                Msg::Point { x, y } => input.point(x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)),
                Msg::Move { dx, dy } => input.move_by(dx.clamp(-1e4, 1e4), dy.clamp(-1e4, 1e4)),
                Msg::Button { button, down } => {
                    if down {
                        buttons.insert(button as u8);
                    } else {
                        buttons.remove(&(button as u8));
                    }
                    input.button(button, down)
                }
                Msg::Scroll { dx, dy } => {
                    input.scroll(dx.clamp(-50.0, 50.0), dy.clamp(-50.0, 50.0))
                }
                Msg::Text { text } if text.len() <= proto::MAX_TEXT => input.text(&text),
                Msg::Key { key, mods } => input.key(&key, mods),
                Msg::Modifiers { mods: held } => {
                    mods = held;
                    input.hold(held)
                }
                Msg::Clipboard { text } if text.len() <= proto::MAX_TEXT => {
                    self.desktop.set_clipboard(text)
                }
                Msg::Action { action } => self.desktop.action(action),
                Msg::WindowAt => {
                    let found = self.desktop.window_under_pointer();
                    let (x, y, width, height) =
                        found.map_or((0.0, 0.0, 0.0, 0.0), |r| (r.x, r.y, r.width, r.height));
                    send.send(Msg::Window {
                        x,
                        y,
                        width,
                        height,
                    })
                    .await?;
                    Ok(())
                }
                Msg::Ping { id } => {
                    send.send(Msg::Pong { id }).await?;
                    Ok(())
                }
                Msg::Unlock { password } => {
                    // Typing takes a while: pings are answered meanwhile.
                    let (desktop, send) = (self.desktop.clone(), send.clone());
                    tokio::task::spawn_blocking(move || {
                        let problem = desktop.unlock(&password.0).err().map(|e| e.to_string());
                        let _ = send.blocking_send(Msg::Unlocked { problem });
                    });
                    Ok(())
                }
                _ => bail!("unexpected message"),
            };
            if let Err(e) = done {
                log(&format!("input: {e:#}"));
            }
        }
    }

    async fn mic<S>(&self, mut stream: TlsStream<S>, name: &str) -> Result<()>
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        let mut turn = 0;
        self.mic_turn.send_modify(|n| {
            *n += 1;
            turn = *n;
        });
        let mut newer = self.mic_turn.subscribe();
        let _slot = self.mic_slot.lock().await;
        if *newer.borrow_and_update() != turn {
            return Ok(());
        }
        let mut mic = self.desktop.mic()?;
        // Said where the mic exists, so the last notice is always the truth.
        let _notice = MicNotice::new(&*self.desktop, name);
        let sound = async {
            loop {
                let (kind, body) = timeout(
                    MIC_QUIET_LIMIT,
                    proto::read_frame(&mut stream, proto::MAX_FROM_PHONE),
                )
                .await
                .context("no sound from the phone")??;
                if kind != proto::KIND_AUDIO || body.len() % 2 != 0 {
                    bail!("not sound");
                }
                mic.push(&body);
            }
        };
        tokio::select! {
            result = sound => result,
            _ = newer.changed() => Ok(()),
        }
    }

    async fn screen<S>(&self, stream: TlsStream<S>) -> Result<()>
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        let screen = self.desktop.screen(self.away.is_some())?;
        let (reader, mut writer) = split(stream);
        let size = Msg::Screen {
            width: screen.width,
            height: screen.height,
        };
        proto::write_msg(&mut writer, &size).await?;
        let body = |frame: Frame| {
            let mut body = Vec::with_capacity(frame.data.len() + 1);
            body.push(u8::from(frame.key));
            body.extend_from_slice(&frame.data);
            body
        };
        send_live(reader, writer, screen.frames, proto::KIND_VIDEO, body).await
    }

    async fn sound<S>(&self, stream: TlsStream<S>, name: &str) -> Result<()>
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        let mut turn = 0;
        self.sound_turn.send_modify(|n| {
            *n += 1;
            turn = *n;
        });
        let mut newer = self.sound_turn.subscribe();
        let _slot = self.sound_slot.lock().await;
        if *newer.borrow_and_update() != turn {
            return Ok(());
        }
        let Speaker { sound, device } = self.desktop.speaker()?;
        self.desktop
            .notice(&format!("The sound now plays on {name}"));
        let (reader, writer) = split(stream);
        let result = tokio::select! {
            result = send_live(reader, writer, sound, proto::KIND_AUDIO, |piece| piece) => result,
            _ = newer.changed() => Ok(()),
        };
        drop(device);
        self.desktop.notice("The sound is back on this laptop");
        result
    }
}

/// Sends what arrives as it comes, to a phone that only pings on this
/// connection. Without the pings it is gone, even if nothing said so, and the
/// source is dropped.
async fn send_live<S, T>(
    mut reader: ReadHalf<TlsStream<S>>,
    mut writer: WriteHalf<TlsStream<S>>,
    mut source: mpsc::Receiver<T>,
    kind: u8,
    body: impl Fn(T) -> Vec<u8>,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (pings, mut pinged) = mpsc::channel(4);
    let out = async {
        loop {
            tokio::select! {
                piece = source.recv() => {
                    let Some(piece) = piece else { break };
                    timeout(SEND_WITHIN, proto::write_frame(&mut writer, kind, &body(piece)))
                        .await
                        .context("the phone stopped taking it")??;
                }
                // A still screen or a quiet laptop sends nothing; this shows the link is alive.
                Some(id) = pinged.recv() => {
                    timeout(SEND_WITHIN, proto::write_msg(&mut writer, &Msg::Pong { id })).await??;
                }
            }
        }
        anyhow::Ok(())
    };
    let gone = async {
        while let Ok(Ok((kind, body))) = timeout(
            QUIET_LIMIT,
            proto::read_frame(&mut reader, proto::MAX_HELLO),
        )
        .await
        {
            let Ok(Msg::Ping { id }) = proto::parse(kind, &body) else {
                break;
            };
            let _ = pings.try_send(id);
        }
    };
    tokio::select! {
        result = out => result,
        () = gone => Ok(()),
    }
}

/// Says the mic is on now, and off when dropped, however that happens.
struct MicNotice<'a>(&'a dyn Desktop, &'a str);

impl<'a> MicNotice<'a> {
    fn new(desktop: &'a dyn Desktop, name: &'a str) -> Self {
        desktop.notice(&format!("{name}'s microphone is on"));
        Self(desktop, name)
    }
}

impl Drop for MicNotice<'_> {
    fn drop(&mut self) {
        self.0.notice(&format!("{}'s microphone is off", self.1));
    }
}

/// Releases held buttons and keys however the connection ends.
struct Held(Box<dyn Input>);

impl Drop for Held {
    fn drop(&mut self) {
        self.0.release();
    }
}

/// What to tell the phone when the relay is changed while it is connected.
async fn next_relay(changes: &mut Option<watch::Receiver<Option<relay::Config>>>) -> Result<Msg> {
    let Some(changes) = changes else {
        return std::future::pending().await;
    };
    changes.changed().await?;
    Ok(relay::message(changes.borrow_and_update().as_ref()))
}

async fn replies<S>(
    mut writer: WriteHalf<TlsStream<S>>,
    mut outgoing: mpsc::Receiver<Msg>,
    mut copied: broadcast::Receiver<String>,
    mut relay: Option<watch::Receiver<Option<relay::Config>>>,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    loop {
        let msg = tokio::select! {
            msg = outgoing.recv() => msg.context("closed")?,
            msg = next_relay(&mut relay) => msg?,
            text = copied.recv() => match text {
                Ok(text) if text.len() <= proto::MAX_TEXT => Msg::Clipboard { text },
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => bail!("clipboard watch stopped"),
            },
        };
        timeout(SEND_WITHIN, proto::write_msg(&mut writer, &msg)).await??;
    }
}
