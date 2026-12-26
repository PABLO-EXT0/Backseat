//! The server as it runs in the background, with or without a terminal.

use std::fs::Metadata;
use std::net::UdpSocket;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};

use crate::identity::Identity;
use crate::linux::Linux;
use crate::local;
use crate::log::log;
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

/// The address this laptop has on the home network. Nothing is sent.
fn addresses() -> Vec<String> {
    let found = || {
        let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
        socket.connect("192.0.2.1:9").ok()?;
        Some(format!(
            "{}:{}",
            socket.local_addr().ok()?.ip(),
            port().ok()?
        ))
    };
    found().into_iter().collect()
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

fn identity_of(file: &Metadata) -> (u64, u64, i64) {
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

/// Runs until told to stop. `gone` is called if the app's file was deleted.
pub fn run(version: &str, gone: fn()) -> Result<()> {
    let data = data_dir()?;
    let identity = Identity::load(&data)?;
    find_desktop();
    let end = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(serve(identity, &data, version))?;
    if end == Own::Gone {
        gone();
    }
    // The stdin reader would keep the runtime waiting.
    std::process::exit(0);
}

async fn serve(identity: Identity, data: &Path, version: &str) -> Result<Own> {
    let socket = socket()?;
    // Before anything else, so a second copy changes nothing.
    let commands = local::bind(&socket).await?;
    let name = std::fs::read_to_string("/etc/hostname").unwrap_or_else(|_| "laptop".into());
    let server = Server::new(
        identity.clone(),
        Arc::new(Linux::new(data)?),
        name.trim().into(),
    )?;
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
    };
    server.close().await;
    let _ = std::fs::remove_file(&socket);
    Ok(end)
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
