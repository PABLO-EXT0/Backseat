use std::collections::{HashMap, VecDeque};
use std::io;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::sync::{Notify, Semaphore, mpsc, oneshot};
use tokio::time::{Instant, sleep, sleep_until, timeout};

use crate::wire::{self, Key, hex, read_line};

/// What each socket holds on its way. Kept small on purpose: on a slow link,
/// whatever waits here is screen picture that arrives late.
const SOCKET_BUFFER: u32 = 64 * 1024;
const WRITE_WITHIN: Duration = Duration::from_secs(10);
/// Time for the other direction to finish after one has ended.
const CLOSE_WITHIN: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// To say who you are.
    pub auth: Duration,
    /// For the laptop to dial in for a phone.
    pub data: Duration,
    pub ping: Duration,
    /// A laptop that says nothing for this long is gone.
    pub silent: Duration,
    /// A pipe that carries nothing for this long is closed.
    pub idle: Duration,
    /// Connections that have not proved anything, in all and per address.
    pub strangers: usize,
    pub strangers_per_address: usize,
    /// Phones waiting for the laptop.
    pub waiting: usize,
    pub open: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            auth: Duration::from_secs(5),
            data: Duration::from_secs(8),
            ping: Duration::from_secs(20),
            silent: Duration::from_secs(60),
            idle: Duration::from_secs(60),
            strangers: 128,
            strangers_per_address: 8,
            waiting: 16,
            open: 32,
        }
    }
}

/// Listens with small buffers, which accepted connections take over.
pub fn listen(at: SocketAddr) -> io::Result<TcpListener> {
    let socket = if at.is_ipv4() {
        TcpSocket::new_v4()?
    } else {
        TcpSocket::new_v6()?
    };
    socket.set_reuseaddr(true)?;
    socket.set_send_buffer_size(SOCKET_BUFFER)?;
    socket.set_recv_buffer_size(SOCKET_BUFFER)?;
    socket.bind(at)?;
    socket.listen(128)
}

/// One address, or for IPv6 the /64 it comes from: one machine has all of it.
fn group(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from_bits(v6.to_bits() & (!0 << 64))),
        v4 => v4,
    }
}

/// Unproven connections. When there is no room the oldest goes, never the
/// newest, so idle strangers cannot keep the owner out.
#[derive(Default)]
struct Strangers {
    next: u64,
    queue: VecDeque<(u64, IpAddr, Arc<Notify>)>,
}

struct Laptop {
    id: u64,
    send: mpsc::Sender<String>,
    replaced: Arc<Notify>,
}

struct Waiting {
    /// Takes the laptop's data connection.
    give: oneshot::Sender<TcpStream>,
}

#[derive(Default)]
struct State {
    strangers: Strangers,
    laptop: Option<Laptop>,
    laptops: u64,
    waiting: HashMap<String, Waiting>,
}

struct Relay {
    host: Key,
    phone: Key,
    limits: Limits,
    state: Mutex<State>,
    open: Arc<Semaphore>,
}

/// Leaves the queue of strangers when dropped.
struct Stranger<'a> {
    relay: &'a Relay,
    id: u64,
    out: Arc<Notify>,
}

impl Drop for Stranger<'_> {
    fn drop(&mut self) {
        let mut state = self.relay.state.lock().unwrap();
        state.strangers.queue.retain(|w| w.0 != self.id);
    }
}

/// Removes a waiting phone's place however its wait ends.
struct Place<'a> {
    relay: &'a Relay,
    id: String,
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.relay.state.lock().unwrap().waiting.remove(&self.id);
    }
}

/// Serves until the task is dropped. `host` is the laptop's key.
pub async fn serve(listener: TcpListener, host: Key, limits: Limits) {
    let relay = Arc::new(Relay {
        host,
        phone: wire::phone_key(&host),
        limits,
        state: Mutex::default(),
        open: Arc::new(Semaphore::new(limits.open)),
    });
    loop {
        // Running out of file handles for a moment must not stop the relay.
        let Ok((socket, from)) = listener.accept().await else {
            sleep(Duration::from_millis(200)).await;
            continue;
        };
        let _ = socket.set_nodelay(true);
        // Counted here, so a flood cannot outrun the limit.
        let (id, out) = relay.enter(group(from.ip()));
        let relay = relay.clone();
        tokio::spawn(async move {
            let stranger = Stranger {
                relay: &relay,
                id,
                out,
            };
            // Nothing is logged: it would be a list of who came from where.
            let _ = relay
                .client(socket, from.ip().to_canonical(), stranger)
                .await;
        });
    }
}

async fn say<W: AsyncWrite + Unpin>(to: &mut W, line: &str) -> io::Result<()> {
    timeout(WRITE_WITHIN, to.write_all(format!("{line}\n").as_bytes())).await?
}

fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|_| io::Error::other("no randomness"))?;
    Ok(bytes)
}

impl Relay {
    fn enter(&self, from: IpAddr) -> (u64, Arc<Notify>) {
        let mut state = self.state.lock().unwrap();
        let strangers = &mut state.strangers;
        let same = |w: &(u64, IpAddr, Arc<Notify>)| w.1 == from;
        let crowded = if strangers.queue.iter().filter(|w| same(w)).count()
            >= self.limits.strangers_per_address
        {
            strangers.queue.iter().position(same)
        } else {
            (strangers.queue.len() >= self.limits.strangers).then_some(0)
        };
        if let Some(old) = crowded.and_then(|at| strangers.queue.remove(at)) {
            old.2.notify_one();
        }
        strangers.next += 1;
        let (id, out) = (strangers.next, Arc::new(Notify::new()));
        strangers.queue.push_back((id, from, out.clone()));
        (id, out)
    }

    async fn client(
        &self,
        mut socket: TcpStream,
        from: IpAddr,
        stranger: Stranger<'_>,
    ) -> io::Result<()> {
        let nonce = hex(&random::<16>()?);
        let hello = async {
            say(&mut socket, &format!("{} {nonce}", wire::GREETING)).await?;
            read_line(&mut socket).await
        };
        let line = tokio::select! {
            line = timeout(self.limits.auth, hello) => line??,
            () = stranger.out.notified() => return Ok(()),
        };
        let words: Vec<&str> = line.split(' ').collect();
        match words[..] {
            ["laptop", proof] if wire::proves(&self.host, &["laptop", &nonce], proof) => {
                drop(stranger);
                self.laptop(socket).await
            }
            ["phone", proof] if wire::proves(&self.phone, &["phone", &nonce], proof) => {
                drop(stranger);
                self.phone(socket, from).await
            }
            ["data", id, proof] if wire::proves(&self.host, &["data", &nonce, id], proof) => {
                drop(stranger);
                let waiting = self.state.lock().unwrap().waiting.remove(id);
                if let Some(waiting) = waiting {
                    let _ = waiting.give.send(socket);
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// The laptop's control connection.
    async fn laptop(&self, mut socket: TcpStream) -> io::Result<()> {
        say(&mut socket, "ok").await?;
        let (send, mut lines) = mpsc::channel(32);
        let replaced = Arc::new(Notify::new());
        let id = {
            let mut state = self.state.lock().unwrap();
            state.laptops += 1;
            let id = state.laptops;
            let new = Laptop {
                id,
                send,
                replaced: replaced.clone(),
            };
            if let Some(old) = state.laptop.replace(new) {
                old.replaced.notify_one();
            }
            id
        };
        eprintln!("the laptop is connected");
        let (reader, mut writer) = socket.split();
        let mut reader = BufReader::new(reader);
        let answers = async {
            loop {
                if timeout(self.limits.silent, read_line(&mut reader)).await?? != "pong" {
                    return Err(io::Error::from(io::ErrorKind::InvalidData));
                }
            }
        };
        let asks = async {
            let mut ping = tokio::time::interval(self.limits.ping);
            ping.tick().await;
            loop {
                let line = tokio::select! {
                    _ = ping.tick() => "ping".into(),
                    line = lines.recv() => match line {
                        Some(line) => line,
                        None => return Ok(()),
                    },
                };
                say(&mut writer, &line).await?;
            }
        };
        let result = tokio::select! {
            result = answers => result,
            result = asks => result,
            () = replaced.notified() => Ok(()),
        };
        let mut state = self.state.lock().unwrap();
        if state.laptop.as_ref().is_some_and(|l| l.id == id) {
            state.laptop = None;
        }
        drop(state);
        eprintln!("a laptop connection ended");
        result
    }

    async fn phone(&self, mut phone: TcpStream, from: IpAddr) -> io::Result<()> {
        // Held for as long as the pipe is open.
        let slot = self.open.clone().try_acquire_owned().ok();
        let laptop = match slot {
            Some(_) => self.call_laptop(from).await?,
            None => None,
        };
        let Some(mut data) = laptop else {
            return say(&mut phone, "away").await;
        };
        say(&mut data, "ok").await?;
        say(&mut phone, "ok").await?;
        pipe(phone, data, self.limits.idle).await;
        Ok(())
    }

    /// Asks the laptop for a data connection, and waits for it.
    async fn call_laptop(&self, from: IpAddr) -> io::Result<Option<TcpStream>> {
        let id = hex(&random::<16>()?);
        let (give, taken) = oneshot::channel();
        let _place = {
            let mut state = self.state.lock().unwrap();
            if state.waiting.len() >= self.limits.waiting {
                return Ok(None);
            }
            let Some(laptop) = &state.laptop else {
                return Ok(None);
            };
            if laptop.send.try_send(format!("open {id} {from}")).is_err() {
                return Ok(None);
            }
            state.waiting.insert(id.clone(), Waiting { give });
            Place { relay: self, id }
        };
        Ok(timeout(self.limits.data, taken)
            .await
            .ok()
            .and_then(Result::ok))
    }
}

/// Copies both ways until both ends are done, or nothing has moved for `idle`.
async fn pipe(mut a: TcpStream, mut b: TcpStream, idle: Duration) {
    let (from_a, to_a) = a.split();
    let (from_b, to_b) = b.split();
    let moved = Mutex::new(Instant::now());
    let both = async {
        let one = copy(from_a, to_b, &moved);
        let other = copy(from_b, to_a, &moved);
        tokio::pin!(one, other);
        // A clean end of one direction leaves the other a moment to finish; an
        // error ends both.
        tokio::select! {
            done = &mut one => if done.is_ok() {
                let _ = timeout(CLOSE_WITHIN, other).await;
            },
            done = &mut other => if done.is_ok() {
                let _ = timeout(CLOSE_WITHIN, one).await;
            },
        }
    };
    let quiet = async {
        loop {
            let until = *moved.lock().unwrap() + idle;
            if Instant::now() >= until {
                return;
            }
            sleep_until(until).await;
        }
    };
    tokio::select! {
        () = both => {}
        () = quiet => {}
    }
}

async fn copy<R, W>(mut from: R, mut to: W, moved: &Mutex<Instant>) -> io::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut buffer = vec![0; 16 * 1024];
    loop {
        let read = from.read(&mut buffer).await?;
        if read == 0 {
            return to.shutdown().await;
        }
        *moved.lock().unwrap() = Instant::now();
        let mut rest = &buffer[..read];
        while !rest.is_empty() {
            let written = to.write(rest).await?;
            if written == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            rest = &rest[written..];
            *moved.lock().unwrap() = Instant::now();
        }
    }
}
