//! Reaching the phone from away: a connection is kept to a relay on the owner's
//! server, which asks for a new one each time the phone calls. What goes over
//! those is the same TLS as at home. See docs/PROTOCOL.md.

use std::fs;
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv6Addr};
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use backseat_relay::wire::{self, Key, hex, mac, read_line};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpSocket, TcpStream, lookup_host};
use tokio::sync::Semaphore;
use tokio::time::{Instant, sleep, timeout};

use crate::identity::{random, write_private};
use crate::log::log;
use crate::proto::Msg;
use crate::server::Server;

pub use backseat_relay::wire::DEFAULT_PORT;

const FILE: &str = "relay.json";
/// To connect, and for each answer before the phone is piped through.
const WITHIN: Duration = Duration::from_secs(10);
/// The relay pings more often than this.
const QUIET_LIMIT: Duration = Duration::from_secs(60);
/// What may wait in the socket on the way to the phone. Small, so that a slow
/// link makes the capture skip frames instead of building up a delay.
const SEND_BUFFER: u32 = 64 * 1024;
const LONGEST_WAIT: Duration = Duration::from_secs(60);
/// Phone connections through the relay at once.
const MOST: usize = 32;

/// `relay.json` next to the laptop's key.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    /// A name or an address, without a port.
    pub host: String,
    pub port: u16,
    /// The 64 hex characters that are also in the relay's key file.
    pub key: String,
}

/// Never shows the key.
impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

impl Config {
    /// A new key for [`Config::key`].
    pub fn generate_key() -> String {
        hex(&random::<32>().expect("the system gives randomness"))
    }

    /// `None` when no relay is set up in `dir`.
    pub fn load(dir: &Path) -> Result<Option<Self>> {
        let data = match fs::read(dir.join(FILE)) {
            Ok(data) => data,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e).context("could not read relay.json"),
        };
        // Not serde's own words, which can quote the key.
        let Ok(config) = serde_json::from_slice::<Self>(&data) else {
            bail!("relay.json is damaged");
        };
        config.host_key()?;
        Ok(Some(config))
    }

    /// Writes `relay.json`, readable by its owner only. The running server
    /// takes it up when sent the command `relay`.
    pub fn save(&self, dir: &Path) -> Result<()> {
        self.host_key()?;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        write_private(&dir.join(FILE), &serde_json::to_vec(self)?)
    }

    /// Forgets the relay. Send the command `relay` afterwards.
    pub fn remove(dir: &Path) -> Result<()> {
        match fs::remove_file(dir.join(FILE)) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    /// Checks all three fields and returns the key.
    fn host_key(&self) -> Result<Key> {
        // The host goes into the pairing link, so nothing that could end it.
        let name = !self.host.is_empty()
            && self.host.len() <= 253
            && self
                .host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b));
        if !name && self.host.parse::<Ipv6Addr>().is_err() {
            bail!("the relay's address is not a name or an IP address");
        }
        if self.port == 0 {
            bail!("the relay's port cannot be 0");
        }
        wire::parse_key(&self.key).context("the relay's key must be 64 hex characters")
    }

    /// The key the phone gets, in hex.
    pub fn phone_key(&self) -> Result<String> {
        Ok(hex(&wire::phone_key(&self.host_key()?)))
    }

    /// What the pairing link gains.
    pub(crate) fn link_fields(&self) -> Result<String> {
        let (host, port) = (&self.host, self.port);
        let at = if host.contains(':') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        };
        Ok(format!("&relay={at}&rk={}", self.phone_key()?))
    }
}

/// What a phone is told about the relay.
pub(crate) fn message(config: Option<&Config>) -> Msg {
    let known = config.and_then(|c| Some((c, c.phone_key().ok()?)));
    Msg::Relay {
        host: known.as_ref().map(|(c, _)| c.host.clone()),
        port: known.as_ref().map(|(c, _)| c.port),
        key: known.map(|(_, key)| key),
    }
}

/// Keeps the server reachable through whatever relay it has been given.
pub async fn run(server: Server) {
    let mut changes = server.relay_changes();
    loop {
        let config = changes.borrow_and_update().clone();
        let kept = async {
            match &config {
                Some(config) => keep(&server, config).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = kept => {}
            changed = changes.changed() => if changed.is_err() {
                return;
            },
        }
    }
}

/// Connects again and again, waiting longer while it keeps failing.
async fn keep(server: &Server, config: &Config) {
    let slots = Arc::new(Semaphore::new(MOST));
    let mut wait = Duration::from_secs(1);
    let mut said = false;
    loop {
        let began = Instant::now();
        let error = match control(server, config, &slots).await {
            Ok(()) => continue,
            Err(e) => e,
        };
        // A connection that held for a while starts the waiting over.
        let held = began.elapsed() > LONGEST_WAIT / 2;
        if held {
            wait = Duration::from_secs(1);
        }
        // Once, not on every try.
        if held || !said {
            log(&format!("relay: {error:#}"));
            said = true;
        }
        sleep(wait).await;
        wait = (wait * 2).min(LONGEST_WAIT);
    }
}

async fn say(to: &mut TcpStream, line: &str) -> Result<()> {
    timeout(WITHIN, to.write_all(format!("{line}\n").as_bytes())).await??;
    Ok(())
}

async fn hear(from: &mut TcpStream, within: Duration) -> Result<String> {
    timeout(within, read_line(from))
        .await
        .context("the relay went quiet")?
        .context("the relay closed the connection")
}

/// Connects and reads the relay's greeting. Returns its nonce.
async fn dial(config: &Config) -> Result<(TcpStream, String)> {
    let connect = async {
        let mut last = None;
        for at in lookup_host((config.host.as_str(), config.port)).await? {
            let socket = if at.is_ipv4() {
                TcpSocket::new_v4()?
            } else {
                TcpSocket::new_v6()?
            };
            socket.set_send_buffer_size(SEND_BUFFER)?;
            match socket.connect(at).await {
                Ok(stream) => return Ok(stream),
                Err(e) => last = Some(e),
            }
        }
        Err(last.unwrap_or_else(|| ErrorKind::NotFound.into()))
    };
    let mut stream = timeout(WITHIN, connect)
        .await
        .context("the relay did not answer")?
        .context("could not reach the relay")?;
    stream.set_nodelay(true)?;
    let greeting = hear(&mut stream, WITHIN).await?;
    let nonce = greeting
        .split_once(' ')
        .filter(|(word, nonce)| {
            *word == wire::GREETING
                && nonce.len() == 32
                && nonce.bytes().all(|b| b.is_ascii_hexdigit())
        })
        .context(NotRelay)?
        .1
        .to_string();
    Ok((stream, nonce))
}

/// Why [`check`] found no working relay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unfit {
    /// Nothing could be reached there.
    Unreachable,
    /// Something answered that is not a relay with this key.
    Stranger,
}

/// Does the laptop's handshake with the relay once, to see that it can be
/// reached and holds the same key. A running service connects again by itself.
pub async fn check(config: &Config) -> Result<(), Unfit> {
    let key = config.host_key().map_err(|_| Unfit::Stranger)?;
    let (mut relay, nonce) = dial(config).await.map_err(|e| {
        if e.downcast_ref::<NotRelay>().is_some() {
            Unfit::Stranger
        } else {
            Unfit::Unreachable
        }
    })?;
    let proof = hex(&mac(&key, &["laptop", &nonce]));
    say(&mut relay, &format!("laptop {proof}"))
        .await
        .map_err(|_| Unfit::Stranger)?;
    match hear(&mut relay, WITHIN).await {
        Ok(answer) if answer == "ok" => Ok(()),
        _ => Err(Unfit::Stranger),
    }
}

#[derive(Debug)]
struct NotRelay;

impl std::fmt::Display for NotRelay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("that is not a Backseat relay")
    }
}

/// The connection on which the relay says that a phone is calling.
async fn control(server: &Server, config: &Config, slots: &Arc<Semaphore>) -> Result<()> {
    let key = config.host_key()?;
    let (mut relay, nonce) = dial(config).await?;
    let proof = hex(&mac(&key, &["laptop", &nonce]));
    say(&mut relay, &format!("laptop {proof}")).await?;
    if hear(&mut relay, WITHIN).await? != "ok" {
        bail!("the relay refused the key");
    }
    log("relay: connected");
    loop {
        let line = hear(&mut relay, QUIET_LIMIT).await?;
        let words: Vec<&str> = line.split(' ').collect();
        match words[..] {
            ["ping"] => say(&mut relay, "pong").await?,
            ["open", id, phone] => {
                let (Ok(phone), Ok(slot)) =
                    (phone.parse::<IpAddr>(), slots.clone().try_acquire_owned())
                else {
                    continue;
                };
                // Taken now, so a change of relay while dialling ends it too.
                let server = server.relayed();
                let (config, id) = (config.clone(), id.to_string());
                tokio::spawn(async move {
                    if let Err(e) = data(server, &config, &id, phone).await {
                        log(&format!("{phone} through the relay: {e:#}"));
                    }
                    drop(slot);
                });
            }
            _ => {}
        }
    }
}

/// Dials the connection one phone connection is piped into.
async fn data(server: Server, config: &Config, id: &str, phone: IpAddr) -> Result<()> {
    let key = config.host_key()?;
    let (mut stream, nonce) = dial(config).await?;
    let proof = hex(&mac(&key, &["data", &nonce, id]));
    say(&mut stream, &format!("data {id} {proof}")).await?;
    if hear(&mut stream, WITHIN).await? != "ok" {
        bail!("the relay did not take the connection");
    }
    server.serve(stream, Some(phone)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(host: &str) -> Config {
        Config {
            host: host.into(),
            port: DEFAULT_PORT,
            key: Config::generate_key(),
        }
    }

    #[test]
    fn saved_privately_and_forgotten() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("backseat-relay-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(Config::load(&dir).unwrap(), None);
        let saved = config("relay.example");
        assert_eq!(saved.key.len(), 64);
        saved.save(&dir).unwrap();
        let mode = fs::metadata(dir.join(FILE)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(Config::load(&dir).unwrap(), Some(saved.clone()));
        assert!(!format!("{saved:?}").contains(&saved.key));
        Config::remove(&dir).unwrap();
        Config::remove(&dir).unwrap();
        assert_eq!(Config::load(&dir).unwrap(), None);
        fs::write(dir.join(FILE), r#"{"key":"secret"}"#).unwrap();
        let error = format!("{:#}", Config::load(&dir).unwrap_err());
        assert!(!error.contains("secret"), "{error}");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_link_cannot_be_broken_by_the_address() {
        let dir = std::env::temp_dir();
        for bad in ["", "a b", "a&code=x", "host:5", "a/b"] {
            assert!(config(bad).save(&dir).is_err(), "{bad:?}");
        }
        let fields = config("::1").link_fields().unwrap();
        assert!(fields.starts_with("&relay=[::1]:47811&rk="), "{fields}");
    }

    #[test]
    fn says_nothing_when_there_is_no_relay() {
        let none = serde_json::to_string(&message(None)).unwrap();
        assert_eq!(none, r#"{"t":"relay"}"#);
        let some = serde_json::to_value(message(Some(&config("127.0.0.1")))).unwrap();
        assert_eq!(some["port"], 47811);
        assert_eq!(some["key"].as_str().unwrap().len(), 64);
    }
}
