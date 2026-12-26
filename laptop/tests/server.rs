//! The server against a phone made of rustls, with a pretend laptop.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use phone_remote_host::desktop::{Desktop, Input, Mic, Rect, Screen, Speaker};
use phone_remote_host::identity::Identity;
use phone_remote_host::proto::{self, Action, Button, Msg, Role};
use phone_remote_host::server::Server;
use tokio::io::{DuplexStream, duplex};
use tokio::sync::broadcast;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::client::danger::{
    HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier,
};
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use tokio_rustls::rustls::{ClientConfig, DigitallySignedStruct, Error, SignatureScheme};

type Log = Arc<Mutex<Vec<String>>>;

struct Fake {
    log: Log,
    copied: broadcast::Sender<String>,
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
struct FakeSpeaker(Log, #[allow(dead_code)] tokio::sync::mpsc::Sender<Vec<u8>>);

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
    fn screen(&self) -> Result<Screen> {
        anyhow::bail!("none")
    }
    fn speaker(&self) -> Result<Speaker> {
        note(&self.log, "speaker on");
        let (send, sound) = tokio::sync::mpsc::channel(4);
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

struct Laptop {
    server: Server,
    identity: Identity,
    log: Log,
    copied: broadcast::Sender<String>,
    dir: std::path::PathBuf,
}

impl Drop for Laptop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn laptop(name: &str) -> Laptop {
    let dir = std::env::temp_dir().join(format!("phone-remote-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let identity = Identity::load(&dir).unwrap();
    let log = Log::default();
    let copied = broadcast::Sender::new(4);
    let fake = Fake {
        log: log.clone(),
        copied: copied.clone(),
    };
    let server = Server::new(identity.clone(), Arc::new(fake), "laptop".into()).unwrap();
    Laptop {
        server,
        identity,
        log,
        copied,
        dir,
    }
}

struct PhoneKey(rcgen::CertifiedKey<rcgen::KeyPair>);

impl PhoneKey {
    fn new() -> Self {
        Self(rcgen::generate_simple_self_signed(vec!["phone".into()]).unwrap())
    }

    async fn hello(
        &self,
        laptop: &Laptop,
        role: Role,
        pair: Option<&str>,
    ) -> (TlsStream<DuplexStream>, Msg) {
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
        let (near, far) = duplex(64 * 1024);
        let server = laptop.server.clone();
        tokio::spawn(async move {
            if let Err(e) = server.serve(far, None).await {
                eprintln!("server: {e:#}")
            }
        });
        let name = ServerName::try_from("phone-remote").unwrap();
        let mut stream = TlsConnector::from(Arc::new(config))
            .connect(name, near)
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

async fn read(stream: &mut TlsStream<DuplexStream>) -> Option<Msg> {
    let read = proto::read_frame(stream, proto::MAX_FROM_LAPTOP);
    let (kind, body) = timeout(Duration::from_secs(5), read)
        .await
        .expect("no answer")
        .ok()?;
    proto::parse(kind, &body).ok()
}

fn refused(msg: &Msg) -> bool {
    matches!(msg, Msg::Refused { .. })
}

async fn wait_for(log: &Log, what: &str) {
    for _ in 0..1000 {
        if log.lock().unwrap().iter().any(|l| l == what) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never saw {what:?}: {:?}", log.lock().unwrap());
}

#[tokio::test]
async fn a_stranger_is_refused() {
    let laptop = laptop("stranger");
    let phone = PhoneKey::new();
    let (_, reply) = phone.hello(&laptop, Role::Control, None).await;
    assert!(refused(&reply));
    // A guessed code, with no pairing open and with one open.
    let (_, reply) = phone.hello(&laptop, Role::Control, Some("guess")).await;
    assert!(refused(&reply));
    laptop.identity.open_pairing().unwrap();
    let (_, reply) = phone.hello(&laptop, Role::Control, Some("guess")).await;
    assert!(refused(&reply));
    assert!(laptop.identity.phones().is_empty());
    assert!(laptop.log.lock().unwrap().is_empty(), "nothing happened");
}

#[tokio::test]
async fn a_code_works_once_and_the_phone_is_remembered() {
    let laptop = laptop("pair");
    let code = laptop.identity.open_pairing().unwrap();
    let phone = PhoneKey::new();
    let (_, reply) = phone.hello(&laptop, Role::Control, Some(&code)).await;
    assert!(matches!(reply, Msg::Welcome { .. }));
    let (_, reply) = PhoneKey::new()
        .hello(&laptop, Role::Control, Some(&code))
        .await;
    assert!(refused(&reply), "the code is used up");
    let (_, reply) = phone.hello(&laptop, Role::Control, None).await;
    assert!(matches!(reply, Msg::Welcome { .. }));
    let again = Identity::load(&laptop.dir).unwrap();
    assert_eq!(again.phones().len(), 1);
    assert_eq!(again.cert, laptop.identity.cert);
}

#[tokio::test]
async fn wrong_guesses_do_not_cancel_pairing() {
    let laptop = laptop("guesses");
    let code = laptop.identity.open_pairing().unwrap();
    for _ in 0..20 {
        PhoneKey::new()
            .hello(&laptop, Role::Control, Some("wrong"))
            .await;
    }
    let (_, reply) = PhoneKey::new()
        .hello(&laptop, Role::Control, Some(&code))
        .await;
    assert!(matches!(reply, Msg::Welcome { .. }));
}

#[tokio::test]
async fn control_messages_reach_the_desktop_and_copies_come_back() {
    let laptop = laptop("control");
    let code = laptop.identity.open_pairing().unwrap();
    let (mut phone, _) = PhoneKey::new()
        .hello(&laptop, Role::Control, Some(&code))
        .await;
    for msg in [
        Msg::Point { x: 0.5, y: 7.0 },
        Msg::Button {
            button: Button::Right,
            down: true,
        },
        Msg::Text {
            text: "héllo".into(),
        },
        Msg::Clipboard {
            text: "from phone".into(),
        },
        Msg::Action {
            action: Action::Lock,
        },
        Msg::Ping { id: 9 },
    ] {
        proto::write_msg(&mut phone, &msg).await.unwrap();
    }
    assert_eq!(read(&mut phone).await, Some(Msg::Pong { id: 9 }));
    laptop.copied.send("from laptop".into()).unwrap();
    assert_eq!(
        read(&mut phone).await,
        Some(Msg::Clipboard {
            text: "from laptop".into()
        })
    );
    drop(phone);
    wait_for(&laptop.log, "release").await;
    let log = laptop.log.lock().unwrap();
    for line in [
        "point 0.5 1",
        "button Right true",
        "text héllo",
        "clipboard from phone",
        "Lock",
    ] {
        assert!(log.iter().any(|l| l == line), "{line} missing from {log:?}");
    }
}

#[tokio::test]
async fn the_mic_is_on_only_while_connected() {
    let laptop = laptop("mic");
    let code = laptop.identity.open_pairing().unwrap();
    let (mut phone, _) = PhoneKey::new().hello(&laptop, Role::Mic, Some(&code)).await;
    proto::write_frame(&mut phone, proto::KIND_AUDIO, &[0; 960])
        .await
        .unwrap();
    wait_for(&laptop.log, "sound 960").await;
    drop(phone);
    wait_for(&laptop.log, "mic off").await;
}

#[tokio::test]
async fn the_sound_goes_to_the_phone_only_while_connected() {
    let laptop = laptop("sound");
    let code = laptop.identity.open_pairing().unwrap();
    let (mut phone, _) = PhoneKey::new()
        .hello(&laptop, Role::Sound, Some(&code))
        .await;
    let (kind, body) = proto::read_frame(&mut phone, proto::MAX_FROM_LAPTOP)
        .await
        .unwrap();
    assert_eq!((kind, body), (proto::KIND_AUDIO, vec![7; 1920]));
    proto::write_msg(&mut phone, &Msg::Ping { id: 3 })
        .await
        .unwrap();
    assert_eq!(read(&mut phone).await, Some(Msg::Pong { id: 3 }));
    drop(phone);
    wait_for(&laptop.log, "speaker off").await;
}

#[tokio::test]
async fn removing_a_phone_cuts_it_off() {
    let laptop = laptop("remove");
    let code = laptop.identity.open_pairing().unwrap();
    let key = PhoneKey::new();
    let (mut phone, _) = key.hello(&laptop, Role::Mic, Some(&code)).await;
    let fp = laptop.identity.phones()[0].fingerprint.clone();
    assert!(laptop.identity.remove(&fp).unwrap());
    wait_for(&laptop.log, "mic off").await;
    assert_eq!(read(&mut phone).await, None);
    let (_, reply) = key.hello(&laptop, Role::Control, None).await;
    assert!(refused(&reply));
}

#[tokio::test]
async fn an_oversized_frame_ends_the_connection() {
    use tokio::io::AsyncWriteExt;
    let laptop = laptop("big");
    let code = laptop.identity.open_pairing().unwrap();
    let (mut phone, _) = PhoneKey::new()
        .hello(&laptop, Role::Control, Some(&code))
        .await;
    phone
        .write_all(&[proto::KIND_JSON, 0xff, 0xff, 0xff, 0xff])
        .await
        .unwrap();
    phone.flush().await.unwrap();
    assert_eq!(read(&mut phone).await, None);
    wait_for(&laptop.log, "release").await;
}

#[tokio::test]
async fn the_newest_mic_connection_wins() {
    let laptop = laptop("twice");
    let code = laptop.identity.open_pairing().unwrap();
    let key = PhoneKey::new();
    let (mut first, _) = key.hello(&laptop, Role::Mic, Some(&code)).await;
    proto::write_frame(&mut first, proto::KIND_AUDIO, &[0; 2])
        .await
        .unwrap();
    wait_for(&laptop.log, "sound 2").await;
    let (mut second, _) = key.hello(&laptop, Role::Mic, None).await;
    assert_eq!(read(&mut first).await, None);
    proto::write_frame(&mut second, proto::KIND_AUDIO, &[0; 4])
        .await
        .unwrap();
    wait_for(&laptop.log, "sound 4").await;
    let notices: Vec<bool> = laptop
        .log
        .lock()
        .unwrap()
        .iter()
        .filter(|l| l.starts_with("notice:") && l.contains("microphone"))
        .map(|l| l.ends_with(" is on"))
        .collect();
    assert_eq!(
        notices,
        [true, false, true],
        "the last word is that it is on"
    );
}

#[tokio::test(start_paused = true)]
async fn a_held_button_is_let_go_sooner() {
    let laptop = laptop("held");
    let code = laptop.identity.open_pairing().unwrap();
    let (mut phone, _) = PhoneKey::new()
        .hello(&laptop, Role::Control, Some(&code))
        .await;
    let down = Msg::Button {
        button: Button::Left,
        down: true,
    };
    proto::write_msg(&mut phone, &down).await.unwrap();
    let began = tokio::time::Instant::now();
    wait_for(&laptop.log, "release").await;
    assert!(
        began.elapsed() < Duration::from_secs(8),
        "{:?}",
        began.elapsed()
    );
}

#[tokio::test]
async fn silent_strangers_do_not_lock_the_phone_out() {
    let laptop = laptop("crowd");
    let from = Some("10.0.0.9".parse().unwrap());
    let mut held = Vec::new();
    for _ in 0..50 {
        let (near, far) = duplex(1024);
        let server = laptop.server.clone();
        tokio::spawn(async move { server.serve(far, from).await });
        held.push(near);
    }
    let code = laptop.identity.open_pairing().unwrap();
    let (_, reply) = PhoneKey::new()
        .hello(&laptop, Role::Control, Some(&code))
        .await;
    assert!(matches!(reply, Msg::Welcome { .. }));
}

#[tokio::test]
async fn closing_the_server_turns_the_mic_off() {
    let laptop = laptop("close");
    let code = laptop.identity.open_pairing().unwrap();
    let (_phone, _) = PhoneKey::new().hello(&laptop, Role::Mic, Some(&code)).await;
    wait_for(&laptop.log, "mic on").await;
    assert_eq!(laptop.server.connected().len(), 1);
    laptop.server.close().await;
    assert!(laptop.log.lock().unwrap().iter().any(|l| l == "mic off"));
    assert!(laptop.server.connected().is_empty());
}
