//! How the person at the laptop talks to the running server: a socket only
//! their own user can open. It works when the server has no terminal.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

use crate::identity::{Identity, PAIRING_LASTS, Phone};
use crate::relay;
use crate::server::Server;

pub const HELP: &str = "pair, list, status, relay or remove <fingerprint>";

/// What the window asks for, as JSON.
#[derive(Debug, Serialize, Deserialize)]
pub struct State {
    pub version: String,
    pub phones: Vec<Phone>,
    pub connected: Vec<Connected>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Connected {
    pub name: String,
    /// "control", "mic" or "screen".
    pub role: String,
}

/// A fresh pairing code for the window: the link and its QR code as SVG.
#[derive(Debug, Serialize, Deserialize)]
pub struct Code {
    pub link: String,
    pub svg: String,
    pub seconds: u64,
}

/// The link as a QR code for a terminal: black on a middle grey, which a camera
/// reads and which does not glare in a dark room.
fn qr(text: &str) -> Result<String> {
    let code = qrcode::QrCode::new(text)?;
    let picture = code.render::<qrcode::render::unicode::Dense1x2>().build();
    Ok(picture
        .lines()
        .map(|line| format!("\x1b[30;48;5;247m{line}\x1b[0m\n"))
        .collect())
}

/// Black on a middle grey, which a camera reads and which does not glare.
fn qr_svg(text: &str) -> Result<String> {
    use qrcode::render::svg;
    Ok(qrcode::QrCode::new(text)?
        .render::<svg::Color>()
        .min_dimensions(320, 320)
        .dark_color(svg::Color("#000000"))
        .light_color(svg::Color("#9a9a9a"))
        .build())
}

/// Opens pairing and writes the link for it.
fn link(identity: &Identity, server: &Server, addresses: &[String]) -> Result<String> {
    let mut link = identity.pairing_link(&identity.open_pairing()?, addresses);
    if let Some(relay) = server.relay() {
        link += &relay.link_fields()?;
    }
    Ok(link)
}

/// Carries out one command.
pub fn answer(
    line: &str,
    identity: &Identity,
    server: &Server,
    addresses: &[String],
    version: &str,
) -> Result<String> {
    Ok(
        match line.trim().split_once(' ').unwrap_or((line.trim(), "")) {
            ("pair", _) => {
                let link = link(identity, server, addresses)?;
                format!("{}{link}", qr(&link)?)
            }
            ("code", _) => {
                let link = link(identity, server, addresses)?;
                serde_json::to_string(&Code {
                    svg: qr_svg(&link)?,
                    link,
                    seconds: PAIRING_LASTS.as_secs(),
                })?
            }
            // Read relay.json again, after it was written or removed.
            ("relay", _) => {
                server.set_relay(relay::Config::load(identity.dir())?);
                "ok".into()
            }
            ("cancel", _) => {
                identity.close_pairing();
                "ok".into()
            }
            ("state", _) => serde_json::to_string(&State {
                version: version.into(),
                phones: identity.phones(),
                connected: server
                    .connected()
                    .into_iter()
                    .map(|(name, role)| Connected {
                        name,
                        role: format!("{role:?}").to_lowercase(),
                    })
                    .collect(),
            })?,
            ("list", _) => identity
                .phones()
                .iter()
                .map(|p| format!("{} {}", p.fingerprint, p.name))
                .collect::<Vec<_>>()
                .join("\n"),
            ("status", _) => server
                .connected()
                .iter()
                .map(|(name, role)| format!("{name}: {role:?}"))
                .collect::<Vec<_>>()
                .join("\n"),
            ("remove", fp) => format!("removed: {}", identity.remove(fp.trim())?),
            _ => HELP.into(),
        },
    )
}

/// Fails when a server is already running.
pub async fn bind(path: &Path) -> Result<UnixListener> {
    if UnixStream::connect(path).await.is_ok() {
        bail!("Backseat is already running");
    }
    let _ = fs::remove_file(path);
    let listener = UnixListener::bind(path).context("could not make the control socket")?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

pub async fn serve(
    listener: UnixListener,
    identity: Identity,
    server: Server,
    addresses: fn() -> Vec<String>,
    version: String,
) {
    while let Ok((stream, _)) = listener.accept().await {
        let mut stream = BufReader::new(stream);
        let mut line = String::new();
        if (&mut stream).take(1024).read_line(&mut line).await.is_err() {
            continue;
        }
        let reply = answer(&line, &identity, &server, &addresses(), &version)
            .unwrap_or_else(|e| format!("error: {e:#}"));
        let _ = stream.write_all(reply.as_bytes()).await;
    }
}

/// Sends one command to the running server.
pub async fn ask(path: &Path, command: &str) -> Result<String> {
    let mut stream = UnixStream::connect(path)
        .await
        .context("Backseat is not running")?;
    stream.write_all(format!("{command}\n").as_bytes()).await?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply).await?;
    Ok(reply)
}
