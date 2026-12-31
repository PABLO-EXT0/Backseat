//! A phone made of rustls and a pretend laptop.

#![allow(dead_code)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use phone_remote_host::desktop::{Desktop, Frame, Input, Mic, Rect, Screen, Speaker};
use phone_remote_host::identity::Identity;
use phone_remote_host::proto::{self, Action, Button, Msg, Role};
use phone_remote_host::server::Server;
use tokio::io::{AsyncRead, AsyncWrite, DuplexStream, duplex};
use tokio::sync::{broadcast, mpsc};
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::client::danger::{
    HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier,
};
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use tokio_rustls::rustls::{ClientConfig, DigitallySignedStruct, Error, SignatureScheme};

pub type Log = Arc<Mutex<Vec<String>>>;
/// The size of the pretend screen's frames.
pub const FRAME: usize = 16 * 1024;

struct Fake {
    log: Log,
    copied: broadcast::Sender<String>,
    pictures: bool,
    taken: Arc<AtomicUsize>,
}

struct FakeInput(Log);
struct FakeMic(Log);

fn note(log: &Log, what: impl Into<String>) {
    log.lock().unwrap().push(what.into());
}

impl Input for FakeInput {
    fn point(&mut self, x: f64, y: f64) -> Result<()> {
        note(&self.0, format!("point {x} {y}"));
        Ok(())
    }
    fn move_by(&mut self, _: f64, _: f64) -> Result<()> {
        Ok(())
    }
    fn button(&mut self, button: Button, down: bool) -> Result<()> {
        note(&self.0, format!("button {button:?} {down}"));
        Ok(())
    }
    fn scroll(&mut self, _: f64, _: f64) -> Result<()> {
        Ok(())
    }
    fn text(&mut self, text: &str) -> Result<()> {
        note(&self.0, format!("text {text}"));
        Ok(())
    }
    fn key(&mut self, _: &str, _: u8) -> Result<()> {
        Ok(())
    }
    fn hold(&mut self, mods: u8) -> Result<()> {
        note(&self.0, format!("hold {mods}"));
        Ok(())
    }
    fn release(&mut self) {
        note(&self.0, "release");
    }
}

impl Mic for FakeMic {
    fn push(&mut self, samples: &[u8]) {
        note(&self.0, format!("sound {}", samples.len()));
    }
}

impl Drop for FakeMic {
    fn drop(&mut self) {
        note(&self.0, "mic off");
    }
}

/// Keeps its sender, so the sound does not end by itself.
struct FakeSpeaker(Log, mpsc::Sender<Vec<u8>>);

impl Drop for FakeSpeaker {
    fn drop(&mut self) {
        note(&self.0, "speaker off");
    }
}

impl Desktop for Fake {
    fn notice(&self, text: &str) {
        note(&self.log, format!("notice: {text}"));
    }
    fn window_under_pointer(&self) -> Option<Rect> {
        None
    }
    fn input(&self) -> Result<Box<dyn Input>> {
        Ok(Box::new(FakeInput(self.log.clone())))
    }
    fn mic(&self) -> Result<Box<dyn Mic>> {
        note(&self.log, "mic on");
        Ok(Box::new(FakeMic(self.log.clone())))
    }
    /// Offers frames as fast as they are taken, and counts them.
    fn screen(&self, away: bool) -> Result<Screen> {
        note(&self.log, format!("screen away={away}"));
        if !self.pictures {
            anyhow::bail!("none")
        }
        let (send, frames) = mpsc::channel(2);
        let taken = self.taken.clone();
        tokio::spawn(async move {
            let frame = || Frame {
                key: false,
                data: vec![0; FRAME],
            };
            while send.send(frame()).await.is_ok() {
                taken.fetch_add(1, Ordering::SeqCst);
            }
        });
        Ok(Screen {
            width: 4,
            height: 2,
            frames,
        })
    }
    fn speaker(&self) -> Result<Speaker> {
        note(&self.log, "speaker on");
        let (send, sound) = mpsc::channel(4);
        send.try_send(vec![7; 1920])?;
        Ok(Speaker {
            sound,
            device: Box::new(FakeSpeaker(self.log.clone(), send)),
        })
    }
    fn set_clipboard(&self, text: String) -> Result<()> {
        note(&self.log, format!("clipboard {text}"));
        Ok(())
    }
    fn clipboard(&self) -> broadcast::Receiver<String> {
        self.copied.subscribe()
    }
    fn action(&self, action: Action) -> Result<()> {
        note(&self.log, format!("{action:?}"));
        Ok(())
    }
}

#[derive(Debug)]
struct Trust;

impl ServerCertVerifier for Trust {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Ok(HandshakeSignatureValid::assertion())
    }
    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Ok(HandshakeSignatureValid::assertion())
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        tokio_rustls::rustls::crypto::aws_lc_rs::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

pub struct Laptop {
    pub server: Server,
    pub identity: Identity,
    pub log: Log,
    pub copied: broadcast::Sender<String>,
    pub dir: std::path::PathBuf,
    /// Frames of the pretend screen that were taken from it.
    pub taken: Arc<AtomicUsize>,
}

impl Drop for Laptop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub fn laptop(name: &str) -> Laptop {
    make_laptop(name, false)
}

pub fn make_laptop(name: &str, pictures: bool) -> Laptop {
    let dir = std::env::temp_dir().join(format!("phone-remote-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let identity = Identity::load(&dir).unwrap();
    let log = Log::default();
    let copied = broadcast::Sender::new(4);
    let fake = Fake {
        log: log.clone(),
        copied: copied.clone(),
        pictures,
        taken: Arc::default(),
    };
    let taken = fake.taken.clone();
    let server = Server::new(identity.clone(), Arc::new(fake), "laptop".into()).unwrap();
    Laptop {
        server,
        identity,
        log,
        copied,
        dir,
        taken,
    }
}

/// The same with a desktop of the test's own.
pub fn laptop_showing(name: &str, desktop: Arc<dyn Desktop>) -> Laptop {
    let mut made = make_laptop(name, false);
    made.server = Server::new(made.identity.clone(), desktop, "laptop".into()).unwrap();
    made
}

pub struct PhoneKey(rcgen::CertifiedKey<rcgen::KeyPair>);

impl PhoneKey {
    pub fn new() -> Self {
        Self(rcgen::generate_simple_self_signed(vec!["phone".into()]).unwrap())
    }

    /// Over a pipe in memory, as if from the home network.
    pub async fn hello(
        &self,
        laptop: &Laptop,
        role: Role,
        pair: Option<&str>,
    ) -> (TlsStream<DuplexStream>, Msg) {
        let (near, far) = duplex(64 * 1024);
        let server = laptop.server.clone();
        tokio::spawn(async move {
            if let Err(e) = server.serve(far, None).await {
                eprintln!("server: {e:#}")
            }
        });
        let (mut stream, reply) = self.say_hello(near, role, pair).await;
        // Every control connection is told about the relay first.
        if role == Role::Control && matches!(reply, Msg::Welcome { .. }) {
            assert!(matches!(read(&mut stream).await, Some(Msg::Relay { .. })));
        }
        (stream, reply)
    }

    /// TLS and `hello` over any stream that reaches the laptop.
    pub async fn say_hello<S>(&self, over: S, role: Role, pair: Option<&str>) -> (TlsStream<S>, Msg)
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        let key = PrivateKeyDer::Pkcs8(self.0.signing_key.serialize_der().into());
        let config = ClientConfig::builder_with_provider(Arc::new(
            tokio_rustls::rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Trust))
        .with_client_auth_cert(vec![self.0.cert.der().clone()], key)
        .unwrap();
        let name = ServerName::try_from("phone-remote").unwrap();
        let mut stream = TlsConnector::from(Arc::new(config))
            .connect(name, over)
            .await
            .unwrap();
        let hello = Msg::Hello {
            version: proto::VERSION,
            role,
            name: "test phone".into(),
            pair: pair.map(Into::into),
        };
        proto::write_msg(&mut stream, &hello).await.unwrap();
        let reply = read(&mut stream).await.unwrap();
        (stream, reply)
    }
}

pub async fn read<S>(stream: &mut TlsStream<S>) -> Option<Msg>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let read = proto::read_frame(stream, proto::MAX_FROM_LAPTOP);
    let (kind, body) = timeout(Duration::from_secs(5), read)
        .await
        .expect("no answer")
        .ok()?;
    proto::parse(kind, &body).ok()
}

pub fn refused(msg: &Msg) -> bool {
    matches!(msg, Msg::Refused { .. })
}

pub async fn wait_for(log: &Log, what: &str) {
    for _ in 0..1000 {
        if log.lock().unwrap().iter().any(|l| l == what) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never saw {what:?}: {:?}", log.lock().unwrap());
}
