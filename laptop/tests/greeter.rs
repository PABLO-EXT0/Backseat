//! Before anyone logs in: what a phone is told, and where its password goes.

mod common;

use std::io::{Read, Write};
use std::os::unix::net::UnixListener;
use std::sync::Arc;

use common::*;
use phone_remote_host::greeter::LoginScreen;
use phone_remote_host::proto::{self, Msg, Role, Secret};

#[tokio::test]
async fn a_paired_phone_hands_the_password_to_the_login_screen() {
    let dir = tempfile_dir("greeter");
    let socket = dir.join("sock");
    let helper = UnixListener::bind(&socket).unwrap();
    let typed = std::thread::spawn(move || {
        let mut said = Vec::new();
        for answer in ["Wait a few seconds and try again.\n", "ok\n"] {
            let (mut from, _) = helper.accept().unwrap();
            let mut password = String::new();
            from.read_to_string(&mut password).unwrap();
            said.push(password);
            from.write_all(answer.as_bytes()).unwrap();
        }
        said
    });

    let laptop = laptop_showing("greeter", Arc::new(LoginScreen::new(&socket)));
    let code = laptop.identity.open_pairing().unwrap();
    let (mut phone, _) = PhoneKey::new()
        .hello(&laptop, Role::Control, Some(&code))
        .await;
    assert_eq!(read(&mut phone).await, Some(Msg::Locked));

    for problem in [Some("Wait a few seconds and try again.".to_string()), None] {
        let unlock = Msg::Unlock {
            password: Secret("hunter 2!".into()),
        };
        proto::write_msg(&mut phone, &unlock).await.unwrap();
        assert_eq!(read(&mut phone).await, Some(Msg::Unlocked { problem }));
    }
    assert_eq!(typed.join().unwrap(), ["hunter 2!", "hunter 2!"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_password_does_not_show_in_a_log() {
    let unlock = Msg::Unlock {
        password: Secret("hunter2".into()),
    };
    assert!(!format!("{unlock:?}").contains("hunter2"));
}

fn tempfile_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("backseat-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
