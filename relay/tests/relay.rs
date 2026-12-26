//! The relay over real sockets on this computer.

use std::net::Ipv4Addr;
use std::time::Duration;

use backseat_relay::wire::{self, Key, hex, mac, read_line};
use backseat_relay::{Limits, listen, serve};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

const HOST: Key = [3; 32];

async fn relay(limits: Limits) -> u16 {
    let listener = listen((Ipv4Addr::LOCALHOST, 0).into()).unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(serve(listener, HOST, limits));
    port
}

async fn line(stream: &mut TcpStream) -> Option<String> {
    timeout(Duration::from_secs(5), read_line(stream))
        .await
        .expect("no answer")
        .ok()
}

/// Connects and returns the nonce.
async fn greet(port: u16) -> (TcpStream, String) {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .unwrap();
    let greeting = line(&mut stream).await.unwrap();
    let nonce = greeting.strip_prefix("BSR1 ").unwrap().to_string();
    assert_eq!(nonce.len(), 32);
    (stream, nonce)
}

async fn say(stream: &mut TcpStream, text: &str) {
    stream
        .write_all(format!("{text}\n").as_bytes())
        .await
        .unwrap();
}

async fn laptop(port: u16) -> TcpStream {
    let (mut stream, nonce) = greet(port).await;
    let proof = hex(&mac(&HOST, &["laptop", &nonce]));
    say(&mut stream, &format!("laptop {proof}")).await;
    assert_eq!(line(&mut stream).await.as_deref(), Some("ok"));
    stream
}

async fn phone(port: u16) -> TcpStream {
    let (mut stream, nonce) = greet(port).await;
    let proof = hex(&mac(&wire::phone_key(&HOST), &["phone", &nonce]));
    say(&mut stream, &format!("phone {proof}")).await;
    stream
}

/// Answers the next `open` on the control connection.
async fn data(port: u16, control: &mut TcpStream) -> TcpStream {
    let open = line(control).await.unwrap();
    let words: Vec<&str> = open.split(' ').collect();
    assert_eq!((words[0], words[2]), ("open", "127.0.0.1"), "{open}");
    let (mut stream, nonce) = greet(port).await;
    let proof = hex(&mac(&HOST, &["data", &nonce, words[1]]));
    say(&mut stream, &format!("data {} {proof}", words[1])).await;
    stream
}

#[tokio::test]
async fn pipes_both_ways_and_closes_both_ends() {
    let port = relay(Limits::default()).await;
    let mut control = laptop(port).await;
    let mut phone = phone(port).await;
    let mut data = data(port, &mut control).await;
    assert_eq!(line(&mut data).await.as_deref(), Some("ok"));
    assert_eq!(line(&mut phone).await.as_deref(), Some("ok"));
    let mut got = [0; 5];
    phone.write_all(b"there").await.unwrap();
    data.read_exact(&mut got).await.unwrap();
    assert_eq!(&got, b"there");
    data.write_all(b"back!").await.unwrap();
    phone.read_exact(&mut got).await.unwrap();
    assert_eq!(&got, b"back!");
    drop(phone);
    let end = timeout(Duration::from_secs(5), data.read(&mut [0; 1]))
        .await
        .unwrap();
    assert_eq!(end.unwrap(), 0);
}

#[tokio::test]
async fn wrong_keys_are_closed() {
    let port = relay(Limits::default()).await;
    let phone_key = wire::phone_key(&HOST);
    for (word, key) in [
        // A phone's key is not the laptop's, and the other way round.
        ("laptop", phone_key),
        ("phone", HOST),
        ("laptop", [4; 32]),
    ] {
        let (mut stream, nonce) = greet(port).await;
        say(
            &mut stream,
            &format!("{word} {}", hex(&mac(&key, &[word, &nonce]))),
        )
        .await;
        assert_eq!(line(&mut stream).await, None, "{word}");
    }
    // A proof made for another connection.
    let (_first, nonce) = greet(port).await;
    let (mut second, _) = greet(port).await;
    say(
        &mut second,
        &format!("laptop {}", hex(&mac(&HOST, &["laptop", &nonce]))),
    )
    .await;
    assert_eq!(line(&mut second).await, None);
    let (mut long, _) = greet(port).await;
    long.write_all(&[b'a'; 300]).await.unwrap();
    assert_eq!(line(&mut long).await, None);
}

#[tokio::test]
async fn away_without_a_laptop_or_without_its_answer() {
    let limits = Limits {
        data: Duration::from_millis(200),
        ..Limits::default()
    };
    let port = relay(limits).await;
    let mut first = phone(port).await;
    assert_eq!(line(&mut first).await.as_deref(), Some("away"));
    assert_eq!(line(&mut first).await, None);
    let mut control = laptop(port).await;
    let mut second = phone(port).await;
    assert!(line(&mut control).await.unwrap().starts_with("open "));
    assert_eq!(line(&mut second).await.as_deref(), Some("away"));
}

#[tokio::test]
async fn a_newer_laptop_replaces_the_old_one() {
    let port = relay(Limits::default()).await;
    let mut old = laptop(port).await;
    let mut new = laptop(port).await;
    assert_eq!(line(&mut old).await, None);
    let mut phone = phone(port).await;
    let _data = data(port, &mut new).await;
    assert_eq!(line(&mut phone).await.as_deref(), Some("ok"));
}

#[tokio::test]
async fn the_laptop_is_pinged_and_dropped_when_silent() {
    let limits = Limits {
        ping: Duration::from_millis(100),
        silent: Duration::from_millis(500),
        ..Limits::default()
    };
    let port = relay(limits).await;
    let mut control = laptop(port).await;
    for _ in 0..8 {
        assert_eq!(line(&mut control).await.as_deref(), Some("ping"));
        say(&mut control, "pong").await;
    }
    // Now say nothing: more pings, then the end.
    while let Some(ping) = line(&mut control).await {
        assert_eq!(ping, "ping");
    }
}

#[tokio::test]
async fn an_idle_pipe_is_dropped_and_open_pipes_are_capped() {
    let limits = Limits {
        idle: Duration::from_millis(300),
        open: 1,
        ..Limits::default()
    };
    let port = relay(limits).await;
    let mut control = laptop(port).await;
    let mut first = phone(port).await;
    let _data = data(port, &mut control).await;
    assert_eq!(line(&mut first).await.as_deref(), Some("ok"));
    let mut second = phone(port).await;
    assert_eq!(line(&mut second).await.as_deref(), Some("away"));
    assert_eq!(line(&mut first).await, None);
}

#[tokio::test]
async fn silent_strangers_make_way_and_time_out() {
    let limits = Limits {
        auth: Duration::from_millis(500),
        strangers_per_address: 2,
        ..Limits::default()
    };
    let port = relay(limits).await;
    let (mut oldest, _) = greet(port).await;
    let (mut newer, _) = greet(port).await;
    let _newest = greet(port).await;
    let began = std::time::Instant::now();
    assert_eq!(line(&mut oldest).await, None);
    assert!(began.elapsed() < Duration::from_millis(400), "pushed out");
    assert_eq!(line(&mut newer).await, None, "timed out");
    laptop(port).await;
}
