//! Away from home: the real relay, the laptop's server and a phone made of
//! rustls, all on 127.0.0.1.

mod common;

use std::net::Ipv4Addr;
use std::sync::atomic::Ordering;
use std::time::Duration;

use backseat_relay::wire::{self, hex, mac, read_line};
use common::{FRAME, Laptop, PhoneKey, make_laptop, read, wait_for};
use phone_remote_host::local;
use phone_remote_host::proto::{self, Msg, Role};
use phone_remote_host::relay::{self, Config};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpSocket, TcpStream};
use tokio::time::{sleep, timeout};
use tokio_rustls::client::TlsStream;

struct Away {
    laptop: Laptop,
    port: u16,
    config: Config,
}

/// What the background service does with `relay.json`.
fn command(laptop: &Laptop, line: &str) -> String {
    local::answer(line, &laptop.identity, &laptop.server, &[], "1").unwrap()
}

async fn away(name: &str) -> Away {
    let laptop = make_laptop(name, true);
    let key = Config::generate_key();
    let listener = backseat_relay::listen((Ipv4Addr::LOCALHOST, 0).into()).unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(backseat_relay::serve(
        listener,
        wire::parse_key(&key).unwrap(),
        Default::default(),
    ));
    tokio::spawn(relay::run(laptop.server.clone()));
    let config = Config {
        host: "127.0.0.1".into(),
        port,
        key,
    };
    config.save(&laptop.dir).unwrap();
    assert_eq!(command(&laptop, "relay"), "ok");
    Away {
        laptop,
        port,
        config,
    }
}

/// Calls through the relay, once the laptop is there.
async fn call(away: &Away) -> TcpStream {
    let key = wire::parse_key(&away.config.phone_key().unwrap()).unwrap();
    for _ in 0..200 {
        // A small receive buffer stands for what a slow link holds on the way.
        let socket = TcpSocket::new_v4().unwrap();
        socket.set_recv_buffer_size(64 * 1024).unwrap();
        let mut stream = socket
            .connect((Ipv4Addr::LOCALHOST, away.port).into())
            .await
            .unwrap();
        let greeting = read_line(&mut stream).await.unwrap();
        let nonce = greeting.strip_prefix("BSR1 ").unwrap();
        let proof = hex(&mac(&key, &["phone", nonce]));
        stream
            .write_all(format!("phone {proof}\n").as_bytes())
            .await
            .unwrap();
        let answer = timeout(Duration::from_secs(10), read_line(&mut stream)).await;
        if answer.unwrap().unwrap() == "ok" {
            return stream;
        }
        sleep(Duration::from_millis(20)).await;
    }
    panic!("the laptop never came to the relay");
}

async fn connect(
    away: &Away,
    phone: &PhoneKey,
    role: Role,
    code: Option<&str>,
) -> TlsStream<TcpStream> {
    let (stream, reply) = phone.say_hello(call(away).await, role, code).await;
    assert!(matches!(reply, Msg::Welcome { .. }), "{reply:?}");
    stream
}

#[tokio::test]
async fn the_phone_reaches_the_laptop_through_the_relay() {
    let away = away("relayed").await;
    let link = command(&away.laptop, "code");
    let phone_key = away.config.phone_key().unwrap();
    let fields = format!("&relay=127.0.0.1:{}&rk={phone_key}", away.port);
    assert!(link.contains(&fields), "{link}");
    assert!(!link.contains(&away.config.key), "the laptop's key stays");

    let code = away.laptop.identity.open_pairing().unwrap();
    let phone = PhoneKey::new();
    let mut control = connect(&away, &phone, Role::Control, Some(&code)).await;
    assert_eq!(
        read(&mut control).await,
        Some(Msg::Relay {
            host: Some("127.0.0.1".into()),
            port: Some(away.port),
            key: Some(phone_key),
        })
    );
    proto::write_msg(&mut control, &Msg::Ping { id: 5 })
        .await
        .unwrap();
    assert_eq!(read(&mut control).await, Some(Msg::Pong { id: 5 }));

    // Turning the relay off ends what came through it.
    Config::remove(&away.laptop.dir).unwrap();
    command(&away.laptop, "relay");
    assert_eq!(read(&mut control).await, None);
    wait_for(&away.laptop.log, "release").await;
    assert!(!command(&away.laptop, "code").contains("relay="));
}

#[tokio::test]
async fn a_slow_link_skips_frames_and_does_not_pile_them_up() {
    let away = away("slow").await;
    let code = away.laptop.identity.open_pairing().unwrap();
    let mut screen = connect(&away, &PhoneKey::new(), Role::Screen, Some(&code)).await;
    assert!(matches!(read(&mut screen).await, Some(Msg::Screen { .. })));
    wait_for(&away.laptop.log, "screen away=true").await;
    // The phone reads nothing: capture has to stop being asked for more.
    sleep(Duration::from_secs(1)).await;
    let taken = away.laptop.taken.load(Ordering::SeqCst);
    sleep(Duration::from_millis(500)).await;
    let later = away.laptop.taken.load(Ordering::SeqCst);
    assert!(later - taken <= 1, "still filling: {taken} then {later}");
    assert!(
        later * FRAME < 1536 * 1024,
        "{} KiB on the way",
        later * FRAME / 1024
    );
}

#[tokio::test]
async fn a_phone_connected_at_home_is_told_a_new_key_at_once() {
    let laptop = make_laptop("rekeyed", true);
    let code = laptop.identity.open_pairing().unwrap();
    let phone = PhoneKey::new();
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let at = listener.local_addr().unwrap();
    let server = laptop.server.clone();
    tokio::spawn(async move { server.listen(listener).await });
    let stream = TcpStream::connect(at).await.unwrap();
    let (mut control, _) = phone.say_hello(stream, Role::Control, Some(&code)).await;
    assert!(matches!(
        read(&mut control).await,
        Some(Msg::Relay { key: None, .. })
    ));
    for _ in 0..2 {
        let config = Config {
            host: "relay.example".into(),
            port: 47811,
            key: Config::generate_key(),
        };
        config.save(&laptop.dir).unwrap();
        command(&laptop, "relay");
        assert_eq!(
            read(&mut control).await,
            Some(Msg::Relay {
                host: Some(config.host.clone()),
                port: Some(config.port),
                key: Some(config.phone_key().unwrap()),
            })
        );
    }
}
