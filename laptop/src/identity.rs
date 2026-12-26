//! Who the laptop is, which phones it trusts, and the one-time pairing code.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::sync::watch;

pub const PAIRING_LASTS: Duration = Duration::from_secs(120);

pub fn fingerprint(cert_der: &[u8]) -> String {
    Sha256::digest(cert_der)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
    Ok(bytes)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Phone {
    pub fingerprint: String,
    pub name: String,
}

struct Pairing {
    code: String,
    until: Instant,
}

struct State {
    phones: Vec<Phone>,
    pairing: Option<Pairing>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admit {
    Known,
    Paired,
    Refused,
}

#[derive(Clone)]
pub struct Identity {
    pub cert: Vec<u8>,
    pub key: Arc<Vec<u8>>,
    dir: PathBuf,
    state: Arc<Mutex<State>>,
    /// Changes when a phone is removed, so its open connections can close.
    removed: Arc<watch::Sender<u64>>,
}

/// Writes a file only its owner can read, all at once.
pub(crate) fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    let _ = fs::remove_file(&tmp);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(data)?;
    file.sync_all()?;
    fs::rename(&tmp, path)?;
    Ok(())
}

impl Identity {
    /// Reads the laptop's key from `dir`, making one the first time.
    pub fn load(dir: &Path) -> Result<Self> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        let (cert_path, key_path) = (dir.join("cert.der"), dir.join("key.der"));
        if !cert_path.exists() || !key_path.exists() {
            let made = rcgen::generate_simple_self_signed(vec!["phone-remote".into()])?;
            write_private(&key_path, &made.signing_key.serialize_der())?;
            write_private(&cert_path, made.cert.der())?;
        }
        let phones = match fs::read(dir.join("phones.json")) {
            Ok(data) => serde_json::from_slice(&data).context("phones.json is damaged")?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e.into()),
        };
        Ok(Self {
            cert: fs::read(cert_path)?,
            key: Arc::new(fs::read(key_path)?),
            dir: dir.into(),
            state: Arc::new(Mutex::new(State {
                phones,
                pairing: None,
            })),
            removed: Arc::new(watch::Sender::new(0)),
        })
    }

    /// Where the laptop's key files are.
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    /// Starts pairing and returns the one-time code. Only the person at the
    /// laptop may call this.
    pub fn open_pairing(&self) -> Result<String> {
        let code = URL_SAFE_NO_PAD.encode(random::<16>()?);
        self.state.lock().unwrap().pairing = Some(Pairing {
            code: code.clone(),
            until: Instant::now() + PAIRING_LASTS,
        });
        Ok(code)
    }

    /// Ends pairing: the code shown before stops working.
    pub fn close_pairing(&self) {
        self.state.lock().unwrap().pairing = None;
    }

    /// The text of the QR code the phone scans.
    pub fn pairing_link(&self, code: &str, addresses: &[String]) -> String {
        format!(
            "phoneremote://pair?v=1&fp={}&code={code}&at={}",
            fingerprint(&self.cert),
            addresses.join(",")
        )
    }

    /// Decides whether the phone holding this certificate may connect.
    pub fn admit(&self, phone_fp: &str, name: &str, code: Option<&str>) -> Result<Admit> {
        let mut state = self.state.lock().unwrap();
        if state.phones.iter().any(|p| p.fingerprint == phone_fp) {
            return Ok(Admit::Known);
        }
        let Some(offered) = code else {
            return Ok(Admit::Refused);
        };
        let Some(pairing) = state.pairing.as_ref() else {
            return Ok(Admit::Refused);
        };
        if Instant::now() > pairing.until {
            state.pairing = None;
            return Ok(Admit::Refused);
        }
        if !bool::from(pairing.code.as_bytes().ct_eq(offered.as_bytes())) {
            return Ok(Admit::Refused);
        }
        state.pairing = None;
        let name = name.chars().filter(|c| !c.is_control()).take(60).collect();
        let mut phones = state.phones.clone();
        phones.push(Phone {
            fingerprint: phone_fp.into(),
            name,
        });
        self.save(&phones)?;
        state.phones = phones;
        Ok(Admit::Paired)
    }

    fn save(&self, phones: &[Phone]) -> Result<()> {
        write_private(
            &self.dir.join("phones.json"),
            &serde_json::to_vec_pretty(phones)?,
        )
    }

    pub fn phones(&self) -> Vec<Phone> {
        self.state.lock().unwrap().phones.clone()
    }

    pub fn is_paired(&self, phone_fp: &str) -> bool {
        self.state
            .lock()
            .unwrap()
            .phones
            .iter()
            .any(|p| p.fingerprint == phone_fp)
    }

    /// Forgets a phone and closes its connections.
    pub fn remove(&self, phone_fp: &str) -> Result<bool> {
        let mut state = self.state.lock().unwrap();
        let mut phones = state.phones.clone();
        phones.retain(|p| p.fingerprint != phone_fp);
        let found = phones.len() != state.phones.len();
        self.save(&phones)?;
        state.phones = phones;
        drop(state);
        self.removed.send_modify(|n| *n += 1);
        Ok(found)
    }

    pub fn removals(&self) -> watch::Receiver<u64> {
        self.removed.subscribe()
    }
}
