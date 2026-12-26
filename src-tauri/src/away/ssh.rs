//! The one SSH connection a setup or removal is done over. The password goes
//! only into SSH's own login and into `sudo`'s standard input.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use russh::client::{self, AuthResult, Handle, KeyboardInteractiveAuthResponse};
use russh::keys::agent::client::AgentClient;
use russh::keys::{Algorithm, HashAlg, PrivateKeyWithHashAlg, PublicKey, load_secret_key};
use russh::{ChannelMsg, Preferred};
use tokio::net::TcpStream;
use tokio::time::timeout;

const CONNECT_WITHIN: Duration = Duration::from_secs(20);
const LOGIN_WITHIN: Duration = Duration::from_secs(45);
const COMMAND_WITHIN: Duration = Duration::from_secs(120);
/// More than any of the commands here says.
const MOST_OUTPUT: usize = 64 * 1024;
/// The servers this laptop has set up, and the key each showed the first time.
const KNOWN: &str = "relay_known_hosts";

/// The server showed another key than the first time.
#[derive(Debug)]
pub struct Changed;

impl std::fmt::Display for Changed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "This server is not showing the identity it had before, so nothing was sent to it. \
             If you reinstalled the server yourself, forget the old identity and try again. \
             If not, someone may be in between.",
        )
    }
}

impl std::error::Error for Changed {}

/// Where and how to log in.
pub struct Login<'a> {
    pub host: &'a str,
    pub port: u16,
    pub user: &'a str,
    /// Empty to use the user's SSH key.
    pub password: &'a str,
    /// Where the user's own SSH keys and agent are.
    pub keys: PathBuf,
    pub agent: bool,
}

fn name(host: &str, port: u16) -> String {
    format!("[{}]:{port}", host.to_ascii_lowercase())
}

fn known(data: &Path) -> Vec<(String, String)> {
    std::fs::read_to_string(data.join(KNOWN))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.split_once(' '))
        .map(|(at, key)| (at.into(), key.into()))
        .collect()
}

fn write_known(data: &Path, entries: &[(String, String)]) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(data)?;
    let text: String = entries
        .iter()
        .map(|(at, key)| format!("{at} {key}\n"))
        .collect();
    let part = data.join("relay_known_hosts.part");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&part)?;
    file.write_all(text.as_bytes())?;
    std::fs::rename(part, data.join(KNOWN))?;
    Ok(())
}

/// Forgets the key of one server, so the next one it shows is taken.
pub fn forget_identity(data: &Path, host: &str, port: u16) -> Result<()> {
    let at = name(host, port);
    let mut entries = known(data);
    entries.retain(|(name, _)| *name != at);
    write_known(data, &entries)
}

/// The SSH port `host` was last set up with.
pub fn port_of(data: &Path, host: &str) -> Option<u16> {
    let start = format!("[{}]:", host.to_ascii_lowercase());
    known(data)
        .iter()
        .rev()
        .find_map(|(at, _)| at.strip_prefix(&start)?.parse().ok())
}

struct Check {
    expected: Option<String>,
    seen: Arc<Mutex<Option<String>>>,
}

impl client::Handler for Check {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        key: &russh::keys::PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let russh::keys::PublicKeyOrCertificate::PublicKey { key, .. } = key else {
            return Ok(false);
        };
        let shown = plain(key)?;
        let accept = self.expected.as_ref().is_none_or(|k| *k == shown);
        *self.seen.lock().unwrap() = Some(shown);
        Ok(accept)
    }
}

/// `type base64`, without a comment.
fn plain(key: &PublicKey) -> Result<String, russh::Error> {
    let text = key
        .to_openssh()
        .map_err(|_| russh::Error::CouldNotReadKey)?;
    Ok(text
        .split_whitespace()
        .take(2)
        .collect::<Vec<_>>()
        .join(" "))
}

/// Asks for the kind of key already known first, so that a server with several
/// keys shows the same one again.
fn preferred(expected: Option<&str>) -> Preferred {
    let mut preferred = Preferred::default();
    let Some(kind) = expected.and_then(|k| k.split(' ').next()) else {
        return preferred;
    };
    let mut order = preferred.key.to_vec();
    order.sort_by_key(|a| match a {
        Algorithm::Rsa { .. } => kind != "ssh-rsa",
        other => other.as_str() != kind,
    });
    preferred.key = order.into();
    preferred
}

pub struct Ssh(Handle<Check>);

/// What a command said and how it ended.
pub struct Ran {
    pub status: u32,
    pub out: String,
}

impl Ssh {
    /// Connects, checks who the server is and logs in. A server seen for the
    /// first time is remembered once the login worked.
    pub async fn open(data: &Path, login: &Login<'_>) -> Result<Self> {
        let at = name(login.host, login.port);
        let expected = known(data)
            .into_iter()
            .find(|(name, _)| *name == at)
            .map(|(_, key)| key);
        let mut config = client::Config::default();
        config.preferred = preferred(expected.as_deref());
        config.keepalive_interval = Some(Duration::from_secs(15));
        let config = Arc::new(config);
        let seen = Arc::new(Mutex::new(None));
        let check = Check {
            expected: expected.clone(),
            seen: seen.clone(),
        };

        let slow = "The server did not answer. Check the address and the SSH port.";
        let socket = timeout(CONNECT_WITHIN, TcpStream::connect((login.host, login.port)))
            .await
            .map_err(|_| anyhow!(slow))?
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::ConnectionRefused => anyhow!(
                    "Nothing answered on SSH port {}. Check the port, and that SSH is on there.",
                    login.port
                ),
                _ => anyhow!("Could not reach that server. Check the address and your internet."),
            })?;
        let handle = timeout(
            CONNECT_WITHIN,
            client::connect_stream(config, socket, check),
        )
        .await
        .map_err(|_| anyhow!(slow))?;
        let mut handle = match handle {
            Ok(handle) => handle,
            Err(e) => {
                let shown = seen.lock().unwrap().take();
                if expected.is_some() && shown.is_some() && shown != expected {
                    return Err(Changed.into());
                }
                bail!("That port did not speak SSH in a way Backseat understands ({e}).");
            }
        };

        timeout(LOGIN_WITHIN, log_in(&mut handle, login))
            .await
            .map_err(|_| anyhow!("The server took too long to let you in. Try again."))??;

        let shown = seen.lock().unwrap().take();
        if let (None, Some(key)) = (expected, shown) {
            let mut entries = known(data);
            entries.push((at, key));
            write_known(data, &entries).context("Could not remember the server's identity")?;
        }
        Ok(Self(handle))
    }

    /// Runs `command`, feeding it `input`.
    pub async fn run(&self, command: &str, input: Vec<u8>) -> Result<Ran> {
        let run = async {
            let mut channel = self.0.channel_open_session().await?;
            channel.exec(true, command).await?;
            if !input.is_empty() {
                // A command that ended without reading it all is judged by how
                // it ended.
                let _ = channel.data_bytes(input).await;
            }
            let _ = channel.eof().await;
            let (mut out, mut status) = (Vec::new(), None);
            while let Some(message) = channel.wait().await {
                match message {
                    ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => {
                        if out.len() < MOST_OUTPUT {
                            out.extend_from_slice(&data);
                        }
                    }
                    ChannelMsg::ExitStatus { exit_status } => status = Some(exit_status),
                    _ => {}
                }
            }
            Ok::<_, russh::Error>((status, out))
        };
        let lost = "The connection to the server broke off. Try again.";
        let (status, out) = timeout(COMMAND_WITHIN, run)
            .await
            .map_err(|_| anyhow!("The server took too long. Try again."))?
            .map_err(|_| anyhow!(lost))?;
        Ok(Ran {
            status: status.context(lost)?,
            out: String::from_utf8_lossy(&out).into_owned(),
        })
    }

    pub async fn close(self) {
        let _ = self
            .0
            .disconnect(russh::Disconnect::ByApplication, "", "en")
            .await;
    }
}

async fn log_in(handle: &mut Handle<Check>, login: &Login<'_>) -> Result<()> {
    let user = login.user;
    if !login.password.is_empty() {
        if handle
            .authenticate_password(user, login.password)
            .await?
            .success()
            || answer_prompts(handle, user, login.password).await?
        {
            return Ok(());
        }
        // The server may take keys only, and the password is for sudo.
        if key_login(handle, login).await.unwrap_or(false) {
            return Ok(());
        }
        bail!("The server did not accept that user name and password.");
    }
    if key_login(handle, login).await? {
        return Ok(());
    }
    bail!("The server did not accept your SSH key for that user. Type the password instead.");
}

/// Servers that ask for the password as a question.
async fn answer_prompts(handle: &mut Handle<Check>, user: &str, password: &str) -> Result<bool> {
    let mut reply = handle
        .authenticate_keyboard_interactive_start(user, None::<String>)
        .await?;
    for _ in 0..3 {
        match reply {
            KeyboardInteractiveAuthResponse::Success => return Ok(true),
            KeyboardInteractiveAuthResponse::Failure { .. } => break,
            KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                // Only hidden answers get the password.
                if prompts.iter().any(|p| p.echo) {
                    break;
                }
                let answers = prompts.iter().map(|_| password.to_string()).collect();
                reply = handle
                    .authenticate_keyboard_interactive_respond(answers)
                    .await?;
            }
        }
    }
    Ok(false)
}

/// The SSH agent first, then the usual key files. An error when there is no key
/// to try.
async fn key_login(handle: &mut Handle<Check>, login: &Login<'_>) -> Result<bool> {
    let user = login.user;
    let rsa = handle.best_supported_rsa_hash().await?.flatten();
    let rsa = rsa.or(Some(HashAlg::Sha256));
    let mut tried = false;
    if login.agent
        && let Ok(mut agent) = AgentClient::connect_env().await
    {
        for identity in agent.request_identities().await.unwrap_or_default() {
            let key = identity.public_key().into_owned();
            tried = true;
            let hash = key.algorithm().is_rsa().then_some(rsa).flatten();
            let reply = handle
                .authenticate_publickey_with(user, key, hash, &mut agent)
                .await;
            if matches!(reply, Ok(AuthResult::Success)) {
                return Ok(true);
            }
        }
    }
    let mut locked = false;
    for file in ["id_ed25519", "id_ecdsa", "id_rsa"] {
        match load_secret_key(login.keys.join(file), None) {
            Ok(key) => {
                tried = true;
                let key = PrivateKeyWithHashAlg::new(Arc::new(key), rsa);
                if handle.authenticate_publickey(user, key).await?.success() {
                    return Ok(true);
                }
            }
            Err(russh::keys::Error::KeyIsEncrypted) => locked = true,
            Err(_) => {}
        }
    }
    if locked {
        bail!(
            "Your SSH key is locked with a passphrase. Type the server password instead, \
             or unlock the key first (ssh-add)."
        );
    }
    if !tried {
        bail!("There is no SSH key on this laptop. Type the server password.");
    }
    Ok(false)
}
