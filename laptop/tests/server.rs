//! The server against a phone made of rustls, with a pretend laptop.

mod common;

use std::time::Duration;

use common::{PhoneKey, laptop, read, refused, wait_for};
use phone_remote_host::identity::Identity;
use phone_remote_host::proto::{self, Action, Button, Msg, Role};
use tokio::io::duplex;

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
        Msg::Action {
            action: Action::LogOut,
        },
        Msg::Action {
            action: Action::Sleep,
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
        "LogOut",
        "Sleep",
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
