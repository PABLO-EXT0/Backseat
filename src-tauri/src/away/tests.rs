use super::*;

fn server(host: &str, user: &str, password: &str) -> Server {
    Server {
        host: host.into(),
        port: 22,
        user: user.into(),
        password: password.into(),
    }
}

#[test]
fn takes_an_address_and_nothing_else() {
    for good in ["relay.example", "127.0.0.1", " ::1 ", "[::1]"] {
        assert!(checked(&server(good, "me", "")).is_ok(), "{good:?}");
    }
    assert_eq!(checked(&server("[::1]", "me", "")).unwrap().0, "::1");
    for bad in [
        "",
        "me@relay.example",
        "relay.example:22",
        "a b",
        "-o x",
        "a;b",
    ] {
        assert!(checked(&server(bad, "me", "")).is_err(), "{bad:?}");
    }
    assert!(checked(&server("relay.example", "", "")).is_err());
    assert!(checked(&server("relay.example", "a b", "")).is_err());
    assert!(checked(&server("relay.example", "me", "a\nb")).is_err());
}

#[test]
fn builds_for_two_processors() {
    assert_eq!(arch("x86_64").unwrap(), "x86_64");
    assert_eq!(arch("arm64").unwrap(), "aarch64");
    assert!(arch("armv7l").is_err());
}

#[test]
fn says_plainly_what_went_wrong() {
    assert!(sudo_problem("sudo: a password is required", true).contains("Type it"));
    assert!(sudo_problem("Sorry, try again.", false).contains("did not accept"));
    assert!(sudo_problem("x is not in the sudoers file", false).contains("not allowed"));
    assert!(script_problem("ports").contains("47811"));
}

#[test]
fn home_addresses_are_noticed() {
    for home in ["127.0.0.1", "192.168.1.2", "10.0.0.1", "::1", "fd00::1"] {
        assert!(home_only(home.parse().unwrap()), "{home}");
    }
    // A VPN's shared range is left alone.
    for away in ["203.0.113.5", "100.64.0.1", "2001:db8::1"] {
        assert!(!home_only(away.parse().unwrap()), "{away}");
    }
}

#[test]
fn a_servers_identity_is_kept_per_port_and_can_be_forgotten() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("relay_known_hosts");
    std::fs::write(
        &file,
        "[relay.example]:22 ssh-ed25519 AAAA\n[relay.example]:2222 ssh-ed25519 BBBB\n",
    )
    .unwrap();
    assert_eq!(ssh::port_of(dir.path(), "Relay.Example"), Some(2222));
    forget_identity(dir.path(), "relay.example", 2222).unwrap();
    assert_eq!(ssh::port_of(dir.path(), "relay.example"), Some(22));
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "[relay.example]:22 ssh-ed25519 AAAA\n"
    );
    let mode = std::fs::metadata(&file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

/// The whole thing against a real SSH server, with a throwaway user. Run with
/// `BACKSEAT_E2E=host,ssh-port,user,password,keys-folder` and
/// `BACKSEAT_RELAY_DIR`; see docs/SECURITY.md. It installs, checks and removes.
#[tokio::test]
#[ignore = "needs a server to install on"]
async fn installs_on_a_real_server_and_removes_again() {
    let given = std::env::var("BACKSEAT_E2E").expect("BACKSEAT_E2E");
    let part: Vec<&str> = given.split(',').collect();
    let dir = tempfile::tempdir().unwrap();
    let here = Here {
        data: dir.path().join("data"),
        socket: dir.path().join("none.sock"),
        programs: std::env::var_os("BACKSEAT_RELAY_DIR")
            .expect("BACKSEAT_RELAY_DIR")
            .into(),
        keys: part[4].into(),
        agent: false,
    };
    let server = Server {
        host: part[0].into(),
        port: part[1].parse().unwrap(),
        user: part[2].into(),
        password: part[3].into(),
    };
    let steps = std::sync::Mutex::new(Vec::new());
    let say = |step: &str| steps.lock().unwrap().push(step.to_string());

    set_up(&here, &server, &say).await.unwrap();
    assert_eq!(
        *steps.lock().unwrap(),
        ["connect", "check", "copy", "install", "verify"]
    );
    let first = relay::Config::load(&here.data).unwrap().unwrap();
    assert_eq!(status(&here.data).unwrap().ssh_port, Some(server.port));
    // Again, over the old one: the same key and port.
    set_up(&here, &server, &say).await.unwrap();
    assert!(relay::Config::load(&here.data).unwrap().unwrap() == first);

    if !server.password.is_empty() {
        let wrong = Server {
            password: "not it".into(),
            host: server.host.clone(),
            user: server.user.clone(),
            port: server.port,
        };
        let here = Here {
            keys: dir.path().join("no-keys"),
            data: here.data.clone(),
            socket: here.socket.clone(),
            programs: here.programs.clone(),
            agent: false,
        };
        let error = set_up(&here, &wrong, &say).await.unwrap_err();
        println!("wrong password: {error}");
        assert!(!error.to_string().contains("not it"));
    }

    // Another identity than the first time is refused.
    let known = here.data.join("relay_known_hosts");
    let true_one = std::fs::read_to_string(&known).unwrap();
    let start = true_one.rsplit_once(' ').unwrap().0;
    std::fs::write(
        &known,
        format!("{start} AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\n"),
    )
    .unwrap();
    let error = set_up(&here, &server, &say).await.unwrap_err();
    println!("changed identity: {error}");
    assert!(error.is::<Changed>());
    std::fs::write(&known, true_one).unwrap();

    if std::env::var_os("BACKSEAT_E2E_KEEP").is_some() {
        std::fs::copy(
            here.data.join("relay.json"),
            std::env::var_os("BACKSEAT_E2E_KEEP").unwrap(),
        )
        .unwrap();
        return;
    }
    remove(&here, &server, &say).await.unwrap();
    assert!(relay::Config::load(&here.data).unwrap().is_none());
    assert!(relay::check(&first).await.is_err());
}
