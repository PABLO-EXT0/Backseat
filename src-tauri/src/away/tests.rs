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
    for away in ["203.0.113.5", "2001:db8::1"] {
        assert!(!home_only(away.parse().unwrap()), "{away}");
    }
}

#[test]
fn addresses_a_phone_cannot_use_are_warned_about() {
    let said = |host: &str, all: &[&str]| {
        let all: Vec<IpAddr> = all.iter().map(|a| a.parse().unwrap()).collect();
        narrow(host, &all).unwrap_or_default()
    };
    for (host, ip) in [
        ("100.64.0.1", "100.64.0.1"),
        ("100.127.255.254", "100.127.255.254"),
        ("myserver", "100.101.1.2"),
        ("box.tail1234.TS.net.", "203.0.113.5"),
    ] {
        assert!(said(host, &[ip]).contains("Tailscale"), "{host}");
    }
    assert!(said("box.tail1234.ts.net", &[]).contains("Tailscale"));
    assert!(said("h", &["100.64.0.1", "fd7a::1"]).contains("Tailscale"));
    assert!(said("h", &["192.168.1.2"]).contains("home network"));
    for ip in ["100.63.255.255", "100.128.0.1", "203.0.113.5"] {
        assert_eq!(said("h", &[ip]), "", "{ip}");
    }
    assert_eq!(said("h", &["100.64.0.1", "203.0.113.5"]), "");
    assert_eq!(said("notts.net.example", &["203.0.113.5"]), "");
}

fn here_in(dir: &Path) -> Here {
    Here {
        data: dir.join("data"),
        socket: dir.join("none.sock"),
        programs: dir.into(),
        keys: dir.into(),
        agent: false,
    }
}

fn relay_at(port: u16) -> relay::Config {
    relay::Config {
        host: "127.0.0.1".into(),
        port,
        key: relay::Config::generate_key(),
    }
}

#[tokio::test]
async fn an_unreachable_relay_is_kept_with_advice() {
    let dir = tempfile::tempdir().unwrap();
    let here = here_in(dir.path());
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let config = relay_at(port);
    let note = keep(&here, config.clone()).await.unwrap().unwrap();
    assert!(note.contains("could not reach"), "{note}");
    assert!(relay::Config::load(&here.data).unwrap() == Some(config));
}

#[tokio::test]
async fn something_else_answering_is_not_kept() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let here = here_in(dir.path());
    let other = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = other.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut caller in other.incoming().flatten() {
            let _ = caller.write_all(b"HTTP/1.1 400 Bad Request\n");
        }
    });
    let error = keep(&here, relay_at(port)).await.unwrap_err();
    assert!(error.to_string().contains("not your relay"), "{error}");
    assert!(relay::Config::load(&here.data).unwrap().is_none());
}

/// install.sh with made-up system commands, where the new relay never listens.
#[test]
fn a_failed_install_puts_the_old_relay_back() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let at = |name: &str| root.join(name);
    for made in ["bin", "etc", "work"] {
        std::fs::create_dir(at(made)).unwrap();
    }
    let stub = |name: &str, body: &str| {
        let file = at("bin").join(name);
        std::fs::write(&file, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    stub(
        "systemctl",
        &format!(
            "case $1 in\n\
             stop) rm -f {r}/running ;;\n\
             restart) touch {r}/running ;;\n\
             is-active) test -e {r}/running ;;\n\
             esac",
            r = root.display()
        ),
    );
    stub("id", "echo backseat-relay");
    stub("install", "eval \"cp \\${$(($# - 1))} \\${$#}\"");
    stub("sleep", "true");
    stub("ufw", "true");
    stub("firewall-cmd", "exit 1");

    let old = [
        ("etc/key", "old key"),
        ("etc/port", "1"),
        ("etc/firewall", "none"),
        ("unit", "old unit"),
        ("program", "old program"),
    ];
    for (file, text) in old {
        std::fs::write(at(file), text).unwrap();
    }
    std::fs::write(at("running"), "").unwrap();
    std::fs::write(at("work/key"), "new key").unwrap();
    std::fs::write(at("work/relay"), "new program").unwrap();

    let script = INSTALL
        .replace(
            "etc=/etc/backseat-relay\n",
            &format!("etc={}\n", at("etc").display()),
        )
        .replace(
            "unit=/etc/systemd/system/backseat-relay.service\n",
            &format!("unit={}\n", at("unit").display()),
        )
        .replace(
            "program=/usr/local/bin/backseat-relay\n",
            &format!("program={}\n", at("program").display()),
        );
    assert!(!script.contains("=/etc/") && !script.contains("=/usr/local/"));
    std::fs::write(at("install.sh"), script).unwrap();

    let path = format!("{}:{}", at("bin").display(), std::env::var("PATH").unwrap());
    let ran = std::process::Command::new("sh")
        .arg(at("install.sh"))
        .arg(at("work"))
        .env("PATH", path)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "fail start\n");
    for (file, text) in old {
        assert_eq!(std::fs::read_to_string(at(file)).unwrap(), text, "{file}");
    }
    assert!(at("running").exists(), "the old relay runs again");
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
    // A relay that will not start leaves the old one running.
    let broken = dir.path().join("broken");
    std::fs::create_dir(&broken).unwrap();
    for arch in ["x86_64", "aarch64"] {
        std::fs::write(
            broken.join(format!("backseat-relay-{arch}")),
            "not a program",
        )
        .unwrap();
    }
    let bad = Here {
        data: here.data.clone(),
        socket: here.socket.clone(),
        programs: broken,
        keys: here.keys.clone(),
        agent: false,
    };
    let error = set_up(&bad, &server, &say).await.unwrap_err();
    println!("broken relay: {error}");
    relay::check(&first).await.unwrap();
    assert!(relay::Config::load(&here.data).unwrap().unwrap() == first);

    // Again, over the old one: the same port, and a new key that alone works.
    set_up(&here, &server, &say).await.unwrap();
    let second = relay::Config::load(&here.data).unwrap().unwrap();
    assert_eq!(second.port, first.port);
    assert!(second.key != first.key);
    relay::check(&second).await.unwrap();
    assert!(relay::check(&first).await.is_err());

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
    assert!(relay::check(&second).await.is_err());
}
