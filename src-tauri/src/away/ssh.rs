//! The one SSH connection a setup or removal is done over. The password goes
//! only into SSH's own login and into `sudo`'s standard input.

use std::io::Read;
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
/// Standard SSH key names tried before any other discovered private keys.
const STANDARD_KEYS: &[&str] = &["id_ed25519", "id_ecdsa", "id_rsa"];
/// Skip files larger than this when scanning for private keys.
const MAX_KEY_FILE_BYTES: u64 = 64 * 1024;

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

async fn connect_once(
    host: &str,
    port: u16,
    expected: Option<String>,
) -> Result<(Handle<Check>, Option<String>)> {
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
    let socket = timeout(CONNECT_WITHIN, TcpStream::connect((host, port)))
        .await
        .map_err(|_| anyhow!(slow))?
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::ConnectionRefused => anyhow!(
                "Nothing answered on SSH port {}. Check the port, and that SSH is on there.",
                port
            ),
            _ => anyhow!("Could not reach that server. Check the address and your internet."),
        })?;
    let handle = timeout(
        CONNECT_WITHIN,
        client::connect_stream(config, socket, check),
    )
    .await
    .map_err(|_| anyhow!(slow))?;
    match handle {
        Ok(handle) => {
            let shown = seen.lock().unwrap().take();
            Ok((handle, shown))
        }
        Err(e) => {
            let shown = seen.lock().unwrap().take();
            if expected.is_some() && shown.is_some() && shown != expected {
                return Err(Changed.into());
            }
            bail!("That port did not speak SSH in a way Backseat understands ({e}).");
        }
    }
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
        let (mut handle, first_seen) =
            connect_once(login.host, login.port, expected.clone()).await?;
        let pinned = expected.clone().or_else(|| first_seen.clone());

        timeout(LOGIN_WITHIN, log_in(&mut handle, login, pinned))
            .await
            .map_err(|_| anyhow!("The server took too long to let you in. Try again."))??;

        if let (None, Some(key)) = (expected, first_seen) {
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

async fn log_in(
    handle: &mut Handle<Check>,
    login: &Login<'_>,
    pinned_expected: Option<String>,
) -> Result<()> {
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
        match key_login(handle, login, pinned_expected).await {
            Ok(true) => return Ok(()),
            Err(e) if e.is::<Changed>() => return Err(e),
            Ok(false) | Err(_) => {}
        }
        bail!("The server did not accept that user name and password.");
    }
    if key_login(handle, login, pinned_expected).await? {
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

fn should_skip_name(name: &str) -> bool {
    name.ends_with(".pub")
        || matches!(
            name,
            "known_hosts" | "known_hosts.old" | "config" | "authorized_keys" | "authorized_keys2"
        )
}

fn looks_like_private_key(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() > MAX_KEY_FILE_BYTES {
        return false;
    }
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let mut head = Vec::new();
    if file.take(1024).read_to_end(&mut head).is_err() {
        return false;
    }
    String::from_utf8_lossy(&head).lines().any(|line| {
        let trimmed = line.trim();
        trimmed.starts_with("-----BEGIN ") && trimmed.ends_with("PRIVATE KEY-----")
    })
}

fn discover_key_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for name in STANDARD_KEYS {
        let path = dir.join(name);
        if looks_like_private_key(&path) {
            found.push(path);
        }
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return found;
    };
    let mut extras = Vec::new();
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        if STANDARD_KEYS.contains(&name) || should_skip_name(name) {
            continue;
        }
        let path = entry.path();
        if looks_like_private_key(&path) {
            extras.push((name.to_string(), path));
        }
    }
    extras.sort_by(|(a, _), (b, _)| a.cmp(b));
    found.extend(extras.into_iter().map(|(_, path)| path));
    found
}

fn load_candidate_keys(dir: &Path) -> (Vec<(String, russh::keys::PrivateKey)>, Vec<String>) {
    let mut usable = Vec::new();
    let mut locked = Vec::new();
    for path in discover_key_files(dir) {
        let Some(name) = path.file_name().and_then(|n| n.to_str()).map(String::from) else {
            continue;
        };
        match load_secret_key(&path, None) {
            Ok(key) => usable.push((name, key)),
            Err(russh::keys::Error::KeyIsEncrypted) => locked.push(name),
            Err(_) => {}
        }
    }
    (usable, locked)
}

fn format_key_failure(
    agent_tried: usize,
    tried_files: &[String],
    locked_files: &[String],
) -> String {
    if agent_tried == 0 && tried_files.is_empty() {
        if !locked_files.is_empty() {
            return format!(
                "Your passphrase-locked SSH key(s) were skipped ({}). \
                 Type the server password instead, or unlock them first (ssh-add).",
                locked_files.join(", ")
            );
        }
        return "There is no SSH key on this laptop. Type the server password instead.".to_string();
    }

    let mut tried_parts = Vec::new();
    if agent_tried > 0 {
        if agent_tried == 1 {
            tried_parts.push("1 SSH agent key".to_string());
        } else {
            tried_parts.push(format!("{agent_tried} SSH agent keys"));
        }
    }
    if !tried_files.is_empty() {
        tried_parts.push(format!("key file(s): {}", tried_files.join(", ")));
    }

    let mut message = format!(
        "The server did not accept your SSH key(s) for that user (tried {}).",
        tried_parts.join(" and ")
    );
    if !locked_files.is_empty() {
        message.push_str(&format!(
            " Skipped passphrase-protected key file(s): {}.",
            locked_files.join(", ")
        ));
    }
    message.push_str(" You can type the server password instead.");
    message
}

async fn best_rsa_hash(handle: &Handle<Check>) -> Result<Option<HashAlg>> {
    Ok(handle
        .best_supported_rsa_hash()
        .await?
        .flatten()
        .or(Some(HashAlg::Sha256)))
}

/// The SSH agent first, then standard key files, then any other discovered
/// private key files sorted by name.
async fn key_login(
    handle: &mut Handle<Check>,
    login: &Login<'_>,
    pinned_expected: Option<String>,
) -> Result<bool> {
    let user = login.user;
    let mut rsa = best_rsa_hash(handle).await?;
    let mut agent_tried = 0usize;
    if login.agent
        && let Ok(mut agent) = AgentClient::connect_env().await
    {
        for identity in agent.request_identities().await.unwrap_or_default() {
            let key = identity.public_key().into_owned();
            agent_tried += 1;
            let mut retried = false;
            loop {
                let hash = key.algorithm().is_rsa().then_some(rsa).flatten();
                match handle
                    .authenticate_publickey_with(user, key.clone(), hash, &mut agent)
                    .await
                {
                    Ok(AuthResult::Success) => return Ok(true),
                    Ok(AuthResult::Failure {
                        remaining_methods, ..
                    }) if !retried && (handle.is_closed() || remaining_methods.is_empty()) => {
                        retried = true;
                        let _ = handle
                            .disconnect(russh::Disconnect::ByApplication, "", "en")
                            .await;
                        let (new_handle, _) =
                            connect_once(login.host, login.port, pinned_expected.clone()).await?;
                        *handle = new_handle;
                        rsa = best_rsa_hash(handle).await?;
                    }
                    Ok(_) => break,
                    Err(_) if !retried => {
                        retried = true;
                        let _ = handle
                            .disconnect(russh::Disconnect::ByApplication, "", "en")
                            .await;
                        let (new_handle, _) =
                            connect_once(login.host, login.port, pinned_expected.clone()).await?;
                        *handle = new_handle;
                        rsa = best_rsa_hash(handle).await?;
                    }
                    Err(e) => return Err(e.into()),
                }
            }
        }
    }

    let (usable, locked_files) = load_candidate_keys(&login.keys);
    let mut tried_files = Vec::new();
    for (file_name, secret) in usable {
        tried_files.push(file_name);
        let secret = Arc::new(secret);
        let mut retried = false;
        loop {
            let key = PrivateKeyWithHashAlg::new(secret.clone(), rsa);
            match handle.authenticate_publickey(user, key).await {
                Ok(AuthResult::Success) => return Ok(true),
                Ok(AuthResult::Failure {
                    remaining_methods, ..
                }) if !retried && (handle.is_closed() || remaining_methods.is_empty()) => {
                    retried = true;
                    let _ = handle
                        .disconnect(russh::Disconnect::ByApplication, "", "en")
                        .await;
                    let (new_handle, _) =
                        connect_once(login.host, login.port, pinned_expected.clone()).await?;
                    *handle = new_handle;
                    rsa = best_rsa_hash(handle).await?;
                }
                Ok(_) => break,
                Err(_) if !retried => {
                    retried = true;
                    let _ = handle
                        .disconnect(russh::Disconnect::ByApplication, "", "en")
                        .await;
                    let (new_handle, _) =
                        connect_once(login.host, login.port, pinned_expected.clone()).await?;
                    *handle = new_handle;
                    rsa = best_rsa_hash(handle).await?;
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    bail!(
        "{}",
        format_key_failure(agent_tried, &tried_files, &locked_files)
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::keys::ssh_key::LineEnding;
    use russh::keys::ssh_key::private::Ed25519Keypair;
    use russh::keys::ssh_key::rand_core::{TryCryptoRng, TryRng};
    use std::convert::Infallible;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;

    struct TestRng(u64);

    impl TryRng for TestRng {
        type Error = Infallible;

        fn try_next_u32(&mut self) -> Result<u32, Self::Error> {
            Ok(self.try_next_u64()? as u32)
        }

        fn try_next_u64(&mut self) -> Result<u64, Self::Error> {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
            Ok(self.0)
        }

        fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), Self::Error> {
            for chunk in dest.chunks_mut(8) {
                let bytes = self.try_next_u64()?.to_le_bytes();
                chunk.copy_from_slice(&bytes[..chunk.len()]);
            }
            Ok(())
        }
    }

    impl TryCryptoRng for TestRng {}

    fn make_ed25519_key(seed_byte: u8) -> russh::keys::PrivateKey {
        russh::keys::PrivateKey::from(Ed25519Keypair::from_seed(&[seed_byte; 32]))
    }

    fn write_key(dir: &Path, file_name: &str, seed_byte: u8, passphrase: Option<&str>) {
        let key = make_ed25519_key(seed_byte);
        let key = if let Some(pass) = passphrase {
            let mut rng = TestRng(u64::from(seed_byte) + 42);
            key.encrypt(&mut rng, pass).expect("encrypt test key")
        } else {
            key
        };
        let pem = key.to_openssh(LineEnding::LF).expect("encode test key");
        std::fs::write(dir.join(file_name), pem.as_bytes()).expect("write test key");
    }

    #[test]
    fn discovers_and_loads_unusual_key_filename() {
        let dir = tempfile::tempdir().unwrap();
        write_key(dir.path(), "custom_deploy_token", 1, None);

        let discovered = discover_key_files(dir.path());
        assert_eq!(discovered, vec![dir.path().join("custom_deploy_token")]);

        let (usable, locked) = load_candidate_keys(dir.path());
        assert_eq!(usable.len(), 1);
        assert_eq!(usable[0].0, "custom_deploy_token");
        assert!(locked.is_empty());
    }

    #[test]
    fn skips_non_key_and_unreadable_files() {
        let dir = tempfile::tempdir().unwrap();
        let fake_header = "-----BEGIN OPENSSH PRIVATE KEY-----\nnot-a-real-key\n-----END OPENSSH PRIVATE KEY-----\n";

        for skip in [
            "id_ed25519.pub",
            "known_hosts",
            "known_hosts.old",
            "config",
            "authorized_keys",
            "authorized_keys2",
        ] {
            std::fs::write(dir.path().join(skip), fake_header).unwrap();
        }
        std::fs::write(dir.path().join("notes.txt"), "just some plain text\n").unwrap();

        let mut oversized = String::from("-----BEGIN OPENSSH PRIVATE KEY-----\n");
        oversized.push_str(&"a".repeat(MAX_KEY_FILE_BYTES as usize + 10));
        oversized.push_str("\n-----END OPENSSH PRIVATE KEY-----\n");
        std::fs::write(dir.path().join("oversized_key"), oversized).unwrap();

        std::fs::create_dir(dir.path().join("subdir_key")).unwrap();

        let unreadable = dir.path().join("unreadable_key");
        write_key(dir.path(), "unreadable_key", 2, None);
        std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o000)).unwrap();

        let discovered = discover_key_files(dir.path());
        let readable_as_root = std::fs::File::open(&unreadable).is_ok();
        std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o600)).unwrap();

        if readable_as_root {
            assert_eq!(discovered, vec![unreadable]);
        } else {
            assert!(discovered.is_empty(), "unexpected files: {discovered:?}");
        }
    }

    #[test]
    fn records_encrypted_key_and_keeps_usable_keys() {
        let dir = tempfile::tempdir().unwrap();
        write_key(dir.path(), "locked_key", 3, Some("test-passphrase"));
        write_key(dir.path(), "usable_key", 4, None);

        let (usable, locked) = load_candidate_keys(dir.path());
        let usable_names: Vec<&str> = usable.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(usable_names, vec!["usable_key"]);
        assert_eq!(locked, vec!["locked_key"]);
    }

    #[test]
    fn orders_standard_keys_before_sorted_extras() {
        let dir = tempfile::tempdir().unwrap();
        for (idx, file_name) in ["zeta_key", "id_rsa", "alpha_key", "id_ed25519", "id_ecdsa"]
            .iter()
            .enumerate()
        {
            write_key(dir.path(), file_name, 10 + idx as u8, None);
        }

        let names: Vec<String> = discover_key_files(dir.path())
            .into_iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            vec!["id_ed25519", "id_ecdsa", "id_rsa", "alpha_key", "zeta_key"]
        );
    }

    #[test]
    fn format_key_failure_reports_filenames_locked_and_password_fallback() {
        let none = format_key_failure(0, &[], &[]);
        assert!(none.contains("no SSH key"));
        assert!(none.contains("password"));

        let only_locked = format_key_failure(0, &[], &["secret_locked".to_string()]);
        assert!(only_locked.contains("secret_locked"));
        assert!(only_locked.contains("ssh-add"));
        assert!(only_locked.contains("password"));
        assert!(!only_locked.contains('/'));

        let mixed = format_key_failure(
            2,
            &["id_ed25519".to_string(), "alpha_key".to_string()],
            &["locked_key".to_string()],
        );
        assert!(mixed.contains("2 SSH agent keys"));
        assert!(mixed.contains("id_ed25519"));
        assert!(mixed.contains("alpha_key"));
        assert!(mixed.contains("locked_key"));
        assert!(mixed.contains("password"));
        assert!(!mixed.contains('/'));
    }

    struct DropOnceServer {
        attempts: Arc<AtomicUsize>,
        drop_on_attempt: usize,
        accepted_pub: String,
    }

    impl russh::server::Handler for DropOnceServer {
        type Error = russh::Error;

        async fn auth_publickey(
            &mut self,
            _user: &str,
            key: russh::server::VerifiedPublicKey<'_>,
        ) -> Result<russh::server::Auth, Self::Error> {
            let attempt = self.attempts.fetch_add(1, Ordering::SeqCst);
            let offered = plain(key.public_key)?;
            if attempt == self.drop_on_attempt {
                return Err(russh::Error::Disconnect);
            }
            if offered == self.accepted_pub {
                Ok(russh::server::Auth::Accept)
            } else {
                Ok(russh::server::Auth::reject())
            }
        }
    }

    #[tokio::test]
    async fn reconnects_once_on_disconnect_and_enforces_pinned_host_key() {
        let dir = tempfile::tempdir().unwrap();
        write_key(dir.path(), "id_ed25519", 21, None);
        write_key(dir.path(), "custom_ok", 22, None);
        let accepted_pub = plain(make_ed25519_key(22).public_key()).unwrap();
        let host_key_a = make_ed25519_key(31);
        let host_key_b = make_ed25519_key(32);
        let pinned_a = plain(host_key_a.public_key()).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let attempts = Arc::new(AtomicUsize::new(0));
        let attempts_srv = attempts.clone();
        let server_task = tokio::spawn(async move {
            let mut config = russh::server::Config::default();
            config.keys.push(host_key_a);
            config.auth_rejection_time = Duration::from_millis(0);
            let config = Arc::new(config);
            for _ in 0..2 {
                let Ok((socket, _)) = listener.accept().await else {
                    break;
                };
                let handler = DropOnceServer {
                    attempts: attempts_srv.clone(),
                    drop_on_attempt: 1,
                    accepted_pub: accepted_pub.clone(),
                };
                let _ = russh::server::run_stream(config.clone(), socket, handler).await;
            }
        });

        let login = Login {
            host: "127.0.0.1",
            port,
            user: "tester",
            password: "",
            keys: dir.path().to_path_buf(),
            agent: false,
        };
        let (mut handle, seen) = connect_once(login.host, login.port, None).await.unwrap();
        assert_eq!(seen.as_deref(), Some(pinned_a.as_str()));
        let ok = key_login(&mut handle, &login, seen).await.unwrap();
        assert!(ok);
        let _ = handle
            .disconnect(russh::Disconnect::ByApplication, "", "en")
            .await;
        let _ = server_task.await;

        // Now verify Changed is propagated immediately if the host key changes on reconnect.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let attempts = Arc::new(AtomicUsize::new(0));
        let attempts_srv = attempts.clone();
        let host_key_a = make_ed25519_key(31);
        let accepted_pub = plain(make_ed25519_key(22).public_key()).unwrap();
        let server_task = tokio::spawn(async move {
            for (idx, hk) in [host_key_a, host_key_b].into_iter().enumerate() {
                let mut config = russh::server::Config::default();
                config.keys.push(hk);
                config.auth_rejection_time = Duration::from_millis(0);
                let config = Arc::new(config);
                let Ok((socket, _)) = listener.accept().await else {
                    break;
                };
                let handler = DropOnceServer {
                    attempts: attempts_srv.clone(),
                    drop_on_attempt: if idx == 0 { 0 } else { 99 },
                    accepted_pub: accepted_pub.clone(),
                };
                let _ = russh::server::run_stream(config, socket, handler).await;
            }
        });

        let login = Login {
            host: "127.0.0.1",
            port,
            user: "tester",
            password: "",
            keys: dir.path().to_path_buf(),
            agent: false,
        };
        let (mut handle, seen) = connect_once(login.host, login.port, None).await.unwrap();
        let err = key_login(&mut handle, &login, seen).await.unwrap_err();
        assert!(
            err.downcast_ref::<Changed>().is_some(),
            "expected Changed, got: {err:?}"
        );
        let _ = server_task.await;
    }
}
