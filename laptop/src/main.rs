//! Runs the server. The app window will use the library the same way.
//! `phone-remote-host pair|list|status|remove <fingerprint>` talks to the running
//! one; in a terminal the same words can be typed into it.

use std::net::UdpSocket;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use phone_remote_host::identity::Identity;
use phone_remote_host::linux::Linux;
use phone_remote_host::server::Server;
use phone_remote_host::{local, log::log};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};

const PORT: u16 = 47_800;

fn data_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("PHONE_REMOTE_DIR") {
        return Ok(dir.into());
    }
    let home = std::env::var_os("HOME").context("no home folder")?;
    Ok(PathBuf::from(home).join(".local/share/phone-remote"))
}

fn port() -> Result<u16> {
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

#[tokio::main]
async fn main() -> Result<()> {
    let data = data_dir()?;
    let socket = data.join("control.sock");
    let command: Vec<String> = std::env::args().skip(1).collect();
    if !command.is_empty() {
        println!("{}", local::ask(&socket, &command.join(" ")).await?);
        return Ok(());
    }

    let identity = Identity::load(&data)?;
    // Before anything else, so a second copy changes nothing.
    let commands = local::bind(&socket).await?;
    let name = std::fs::read_to_string("/etc/hostname").unwrap_or_else(|_| "laptop".into());
    let server = Server::new(
        identity.clone(),
        Arc::new(Linux::new(&data)?),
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
    ));
    println!("listening on port {}", port()?);

    let (typed_in, typed_from) = (identity.clone(), server.clone());
    tokio::spawn(async move {
        let mut lines = BufReader::new(tokio::io::stdin()).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            match local::answer(&line, &typed_in, &typed_from, &addresses()) {
                Ok(reply) => println!("{reply}"),
                Err(e) => log(&format!("{e:#}")),
            }
        }
    });

    // Leaving puts the microphone and keys back first.
    let mut terminate = signal(SignalKind::terminate())?;
    let mut hangup = signal(SignalKind::hangup())?;
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate.recv() => {}
        _ = hangup.recv() => {}
    }
    server.close().await;
    let _ = std::fs::remove_file(&socket);
    // The stdin reader would keep the runtime waiting.
    std::process::exit(0);
}
