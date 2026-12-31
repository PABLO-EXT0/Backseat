//! The server as it runs in the background, with or without a terminal.

use std::fs::Metadata;
use std::net::Ipv4Addr;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};

use crate::desktop::Desktop;
use crate::greeter::{self, LoginScreen};
use crate::host;
use crate::identity::Identity;
use crate::linux::Linux;
use crate::local;
use crate::log::log;
use crate::relay;
use crate::server::Server;

/// Not 47800: Boxcar listens there.
pub const PORT: u16 = 47_810;

pub fn data_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("PHONE_REMOTE_DIR") {
        return Ok(dir.into());
    }
    let home = std::env::var_os("HOME").context("no home folder")?;
    Ok(PathBuf::from(home).join(".local/share/phone-remote"))
}

pub fn socket() -> Result<PathBuf> {
    Ok(data_dir()?.join("control.sock"))
}

pub fn port() -> Result<u16> {
    match std::env::var("PHONE_REMOTE_PORT") {
        Ok(port) => port.parse().context("PHONE_REMOTE_PORT"),
        Err(_) => Ok(PORT),
    }
}

/// The addresses this laptop has on the home network. A VPN's own address is left
/// out: asking the system which address it sends from would give that one, and a
/// phone on the same Wi-Fi can't reach it.
fn addresses() -> Vec<String> {
    let Ok(port) = port() else {
        return Vec::new();
    };
    let listed = host::command("ip")
        .args(["-o", "-4", "addr", "show", "up", "scope", "global"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let net = Path::new("/sys/class/net");
    home_addresses(
        &listed,
        |name| net.join(name).join("device").exists(),
        |name| net.join(name).join("tun_flags").exists(),
    )
    .into_iter()
    .map(|ip| format!("{ip}:{port}"))
    .collect()
}

/// Picks from the output of `ip -o -4 addr show`: the network cards, or where
/// there is none (a bridge holds the address) whatever is not a tunnel or a
/// network of containers and virtual machines.
fn home_addresses(
    listed: &str,
    card: impl Fn(&str) -> bool,
    tunnel: impl Fn(&str) -> bool,
) -> Vec<Ipv4Addr> {
    let all: Vec<(&str, Ipv4Addr)> = listed
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace().skip(1);
            let name = words.next()?.split('@').next()?;
            words.find(|w| *w == "inet")?;
            let ip = words.next()?.split('/').next()?.parse().ok()?;
            Some((name, ip))
        })
        .collect();
    let pick = |wanted: &dyn Fn(&str) -> bool| -> Vec<Ipv4Addr> {
        all.iter()
            .filter(|(name, _)| wanted(name) && !tunnel(name))
            .map(|(_, ip)| *ip)
            .collect()
    };
    let cards = pick(&card);
    if !cards.is_empty() {
        return cards;
    }
    const VIRTUAL: [&str; 7] = ["docker", "br-", "virbr", "veth", "tailscale", "wg", "ppp"];
    pick(&|name| !VIRTUAL.iter().any(|start| name.starts_with(start)))
}

/// Not every Hyprland or Sway session tells systemd about itself, so wait for
/// the desktop's socket and find what is needed to reach it.
fn find_desktop() {
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from) else {
        return;
    };
    let newest = |dir: &Path, wanted: fn(&str) -> bool| {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                wanted(&name).then(|| (e.metadata().and_then(|m| m.modified()).ok(), name))
            })
            .max()
            .map(|(_, name)| name)
    };
    let display = loop {
        if let Ok(set) = std::env::var("WAYLAND_DISPLAY") {
            break set;
        }
        let socket = newest(&runtime, |n| {
            n.strip_prefix("wayland-")
                .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
        });
        match socket {
            Some(found) => break found,
            None => std::thread::sleep(Duration::from_secs(2)),
        }
    };
    let hyprland = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")
        .is_none()
        .then(|| newest(&runtime.join("hypr"), |_| true))
        .flatten();
    // SAFETY: called before any other thread is started.
    unsafe {
        std::env::set_var("WAYLAND_DISPLAY", display);
        if let Some(signature) = hyprland {
            std::env::set_var("HYPRLAND_INSTANCE_SIGNATURE", signature);
        }
    }
}

pub fn identity_of(file: &Metadata) -> (u64, u64, i64) {
    (file.ino(), file.len(), file.mtime())
}

/// What became of the file the service runs from.
#[derive(Debug, PartialEq, Eq)]
pub enum Own {
    Same,
    Replaced,
    Gone,
}

pub fn own_file(path: &Path, started_as: (u64, u64, i64)) -> Own {
    match std::fs::metadata(path) {
        Ok(now) if identity_of(&now) == started_as => Own::Same,
        Ok(_) => Own::Replaced,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Own::Gone,
        Err(_) => Own::Same,
    }
}

/// Returns when the AppImage was updated (and no phone is connected) or taken
/// away. Never returns for a build that is not an AppImage.
async fn file_changed(server: &Server) -> Own {
    let file = std::env::var_os("APPIMAGE").map(PathBuf::from);
    let started = file
        .as_deref()
        .and_then(|p| std::fs::metadata(p).ok())
        .map(|m| identity_of(&m));
    let (Some(file), Some(started)) = (file, started) else {
        return std::future::pending().await;
    };
    let mut missing = 0;
    loop {
        tokio::time::sleep(Duration::from_secs(20)).await;
        match own_file(&file, started) {
            Own::Same => missing = 0,
            // Still being written, or in use: try again later.
            Own::Replaced if server.connected().is_empty() => return Own::Replaced,
            Own::Replaced => missing = 0,
            // Twice, so a file being swapped is not taken for removed.
            Own::Gone if missing > 0 => return Own::Gone,
            Own::Gone => missing += 1,
        }
    }
}

/// Runs until told to stop. `desktop` is called once the desktop is there, and
/// `gone` if the app's file was deleted.
pub fn run(version: &str, desktop: fn(), gone: fn()) -> Result<()> {
    let data = data_dir()?;
    let identity = Identity::load(&data)?;
    // With the unlock helper installed, a phone is answered before anyone logs
    // in. Once there is a desktop the service ends, and systemd starts it again
    // for that desktop.
    let login_screen = Path::new(greeter::PROGRAM).exists() && !desktop_there();
    if !login_screen {
        find_desktop();
        std::thread::spawn(desktop);
    }
    let end = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let screen: Arc<dyn Desktop> = if login_screen {
                Arc::new(LoginScreen::new(Path::new(greeter::SOCKET)))
            } else {
                Arc::new(Linux::new(&data)?)
            };
            serve(identity, screen, &data, version).await
        })?;
    if end == Own::Gone {
        gone();
    }
    // The stdin reader would keep the runtime waiting.
    std::process::exit(0);
}

/// Whether someone's desktop is up. A socket left over from before refuses.
fn desktop_there() -> bool {
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from) else {
        return false;
    };
    std::fs::read_dir(runtime)
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            let name = entry.file_name();
            name.to_str().is_some_and(|n| {
                n.strip_prefix("wayland-")
                    .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
            }) && UnixStream::connect(entry.path()).is_ok()
        })
}

/// Returns at a login or a logout, when the unlock helper is installed: the
/// service then has to start over. Never returns otherwise.
async fn session_changed(login_screen: bool) {
    if !Path::new(greeter::PROGRAM).exists() {
        return std::future::pending().await;
    }
    let mut changed = 0;
    loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        // Twice, so a desktop that is restarting itself is not taken for gone.
        changed = if desktop_there() == login_screen {
            changed + 1
        } else {
            0
        };
        if changed > 1 {
            return;
        }
    }
}

async fn serve(
    identity: Identity,
    desktop: Arc<dyn Desktop>,
    data: &Path,
    version: &str,
) -> Result<Own> {
    let socket = socket()?;
    // Before anything else, so a second copy changes nothing.
    let commands = local::bind(&socket).await?;
    let name = std::fs::read_to_string("/etc/hostname").unwrap_or_else(|_| "laptop".into());
    let login_screen = desktop.locked();
    let server = Server::new(identity.clone(), desktop, name.trim().into())?;
    // A damaged file must not stop the laptop working at home.
    match relay::Config::load(data) {
        Ok(config) => server.set_relay(config),
        Err(e) => log(&format!("{e:#}")),
    }
    tokio::spawn(relay::run(server.clone()));
    let at = std::env::var("PHONE_REMOTE_LISTEN").unwrap_or_else(|_| "0.0.0.0".into());
    let listener = TcpListener::bind((at.as_str(), port()?)).await?;
    let listening = server.clone();
    tokio::spawn(async move { listening.listen(listener).await });
    tokio::spawn(local::serve(
        commands,
        identity.clone(),
        server.clone(),
        addresses,
        version.into(),
    ));
    println!("listening on port {}", port()?);

    let (typed_in, typed_from, typed_version) =
        (identity.clone(), server.clone(), version.to_string());
    tokio::spawn(async move {
        let mut lines = BufReader::new(tokio::io::stdin()).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            match local::answer(&line, &typed_in, &typed_from, &addresses(), &typed_version) {
                Ok(reply) => println!("{reply}"),
                Err(e) => log(&format!("{e:#}")),
            }
        }
    });

    // Leaving puts the microphone and keys back first.
    let mut terminate = signal(SignalKind::terminate())?;
    let mut hangup = signal(SignalKind::hangup())?;
    let end = tokio::select! {
        _ = tokio::signal::ctrl_c() => Own::Same,
        _ = terminate.recv() => Own::Same,
        _ = hangup.recv() => Own::Same,
        end = file_changed(&server) => end,
        () = session_changed(login_screen) => Own::Same,
    };
    server.close().await;
    let _ = std::fs::remove_file(&socket);
    Ok(end)
}

#[cfg(test)]
mod address_tests {
    use super::home_addresses;

    const LISTED: &str = "\
2: wlan0    inet 192.168.1.23/24 brd 192.168.1.255 scope global dynamic wlan0\\ valid_lft 100sec
5: underpass    inet 172.19.0.1/30 brd 172.19.0.3 scope global underpass\\ valid_lft forever
6: docker0    inet 172.17.0.1/16 scope global docker0\\ valid_lft forever
";

    #[test]
    fn gives_the_wifi_address_and_not_the_vpns() {
        let found = home_addresses(LISTED, |n| n == "wlan0", |n| n == "underpass");
        assert_eq!(found, [std::net::Ipv4Addr::new(192, 168, 1, 23)]);
    }

    #[test]
    fn without_a_card_leaves_out_tunnels_and_containers() {
        let found = home_addresses(LISTED, |_| false, |n| n == "underpass");
        assert_eq!(found, [std::net::Ipv4Addr::new(192, 168, 1, 23)]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notices_an_update_and_a_removal() {
        let dir = std::env::temp_dir().join(format!("backseat-own-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let app = dir.join("app");
        std::fs::write(&app, "one").unwrap();
        let started = identity_of(&std::fs::metadata(&app).unwrap());
        assert_eq!(own_file(&app, started), Own::Same);
        std::fs::write(dir.join("new"), "second").unwrap();
        std::fs::rename(dir.join("new"), &app).unwrap();
        assert_eq!(own_file(&app, started), Own::Replaced);
        std::fs::remove_file(&app).unwrap();
        assert_eq!(own_file(&app, started), Own::Gone);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
