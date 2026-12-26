//! "Use it away from home": puts the relay on the owner's own server over SSH,
//! checks that this laptop can reach it, and keeps only `relay.json` and the
//! server's identity. See docs/SECURITY.md.

mod ssh;

use std::net::{IpAddr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use phone_remote_host::{local, relay};
use serde::{Deserialize, Serialize};

pub use ssh::{Changed, forget_identity};
use ssh::{Login, Ssh};

const INSTALL: &str = include_str!("away/install.sh");
const REMOVE: &str = include_str!("away/remove.sh");

/// What was typed into the window. Never printed: no `Debug`.
#[derive(Deserialize)]
pub struct Server {
    pub host: String,
    pub port: u16,
    pub user: String,
    #[serde(default)]
    pub password: String,
}

/// The places on this laptop it uses.
pub struct Here {
    /// Where `relay.json` and the server's identity are kept.
    pub data: PathBuf,
    /// The running service's control socket.
    pub socket: PathBuf,
    /// Holds `backseat-relay-x86_64` and `backseat-relay-aarch64`.
    pub programs: PathBuf,
    /// The user's `.ssh` folder.
    pub keys: PathBuf,
    pub agent: bool,
}

impl Here {
    pub fn new() -> Result<Self> {
        let home = std::env::var_os("HOME").context("no home folder")?;
        let programs = match std::env::var_os("BACKSEAT_RELAY_DIR") {
            Some(dir) => dir.into(),
            // In the AppImage: usr/bin/backseat and usr/lib/backseat-relay.
            None => std::env::current_exe()?.with_file_name("../lib/backseat-relay"),
        };
        Ok(Self {
            data: phone_remote_host::service::data_dir()?,
            socket: phone_remote_host::service::socket()?,
            programs,
            keys: PathBuf::from(home).join(".ssh"),
            agent: true,
        })
    }
}

/// What the window shows of what is set up.
#[derive(Serialize)]
pub struct Status {
    pub host: Option<String>,
    pub ssh_port: Option<u16>,
}

pub fn status(data: &Path) -> Result<Status> {
    let host = relay::Config::load(data)?.map(|c| c.host);
    let ssh_port = host.as_deref().and_then(|h| ssh::port_of(data, h));
    Ok(Status { host, ssh_port })
}

/// The address as it goes into `relay.json`, and the rest checked.
fn checked(server: &Server) -> Result<(String, &str)> {
    let host = server.host.trim();
    let host = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    let name = !host.is_empty()
        && host.len() <= 253
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b));
    if !name && host.parse::<Ipv6Addr>().is_err() {
        bail!(
            "Type the server's address alone: a name or numbers, without a user, a port or spaces."
        );
    }
    let user = server.user.trim();
    if user.is_empty() || user.chars().any(|c| c.is_whitespace() || c.is_control()) {
        bail!("Type the user name you log in to the server with.");
    }
    if server.port == 0 {
        bail!("The SSH port is usually 22.");
    }
    if server.password.contains(['\n', '\r']) {
        bail!("The password cannot have a line break in it.");
    }
    Ok((host.to_string(), user))
}

/// A connection with a folder on the server to work in.
struct Session {
    ssh: Ssh,
    dir: String,
    /// `x86_64` or `aarch64`.
    arch: &'static str,
    root: bool,
}

impl Session {
    async fn open(
        here: &Here,
        server: &Server,
        say: &(dyn Fn(&str) + Send + Sync),
    ) -> Result<Self> {
        let (host, user) = checked(server)?;
        say("connect");
        let login = Login {
            host: &host,
            port: server.port,
            user,
            password: &server.password,
            keys: here.keys.clone(),
            agent: here.agent,
        };
        let ssh = Ssh::open(&here.data, &login).await?;

        say("check");
        let found = ssh
            .run(
                "sh -c 'uname -s; uname -m; id -u; test -d /run/systemd/system && echo systemd; true'",
                Vec::new(),
            )
            .await?;
        let lines: Vec<&str> = found.out.lines().map(str::trim).collect();
        if found.status != 0 || lines.len() < 3 || lines[0] != "Linux" {
            bail!("That is not a Linux server, which the relay needs.");
        }
        let arch = arch(lines[1])?;
        if lines.get(3) != Some(&"systemd") {
            bail!(
                "That server does not use systemd, which Backseat needs to keep the relay running."
            );
        }
        let root = lines[2] == "0";

        let made = ssh
            .run("sh -c 'mktemp -d /tmp/backseat.XXXXXXXXXX'", Vec::new())
            .await?;
        let dir = made.out.trim().to_string();
        let plain = dir
            .strip_prefix("/tmp/backseat.")
            .is_some_and(|end| !end.is_empty() && end.bytes().all(|b| b.is_ascii_alphanumeric()));
        if made.status != 0 || !plain {
            bail!("Could not make a folder on the server. Is its disk full?");
        }
        Ok(Self {
            ssh,
            dir,
            arch,
            root,
        })
    }

    /// Copies `data` to `name` in the folder. It goes over standard input, never
    /// the command line.
    async fn put(&self, name: &str, data: Vec<u8>) -> Result<()> {
        let command = format!("sh -c 'umask 077; cat >\"$1\"' sh {}/{name}", self.dir);
        if self.ssh.run(&command, data).await?.status != 0 {
            bail!("Could not copy to the server. Is its disk full?");
        }
        Ok(())
    }

    /// Runs a script from the folder as root and returns its last line.
    async fn as_root(&self, script: &str, password: &str) -> Result<String> {
        let typed = if password.is_empty() {
            Vec::new()
        } else {
            format!("{password}\n").into_bytes()
        };
        let sudo = if self.root {
            ""
        } else {
            let sudo = if password.is_empty() {
                "sudo -n"
            } else {
                "sudo -S -p \"\""
            };
            let tried = self
                .ssh
                .run(&format!("sh -c '{sudo} true'"), typed.clone())
                .await?;
            if tried.status != 0 {
                bail!(sudo_problem(&tried.out, password.is_empty()));
            }
            sudo
        };
        let command = format!("sh -c '{sudo} sh \"$1/{script}\" \"$1\"' sh {}", self.dir);
        let input = if self.root { Vec::new() } else { typed };
        let ran = self.ssh.run(&command, input).await?;
        let last = ran.out.trim().lines().last().unwrap_or_default();
        if let Some(why) = last.strip_prefix("fail ") {
            bail!(script_problem(why));
        }
        if ran.status != 0 {
            bail!("The server stopped the work partway. Try again.");
        }
        Ok(last.into())
    }

    /// Takes the folder away, whatever happened.
    async fn close(self) {
        let command = format!("sh -c 'rm -rf \"$1\"' sh {}", self.dir);
        let _ = self.ssh.run(&command, Vec::new()).await;
        self.ssh.close().await;
    }
}

fn arch(uname: &str) -> Result<&'static str> {
    match uname {
        "x86_64" | "amd64" => Ok("x86_64"),
        "aarch64" | "arm64" => Ok("aarch64"),
        _ => bail!(
            "Backseat has no relay for this server's processor ({}).",
            uname.chars().take(20).collect::<String>()
        ),
    }
}

fn sudo_problem(said: &str, no_password: bool) -> &'static str {
    if said.contains("not found") {
        "This user is not root and the server has no sudo. Log in as root."
    } else if said.contains("not in the sudoers") || said.contains("not allowed") {
        "This user is not allowed to use sudo. Log in as root or another user."
    } else if said.contains("tty") {
        "This server only allows sudo from a terminal. Log in as root instead."
    } else if no_password {
        "sudo on this server asks for a password. Type it in the password field."
    } else {
        "sudo did not accept the password."
    }
}

fn script_problem(why: &str) -> &'static str {
    match why {
        "ports" => "Every port from 47811 to 47820 on the server is taken.",
        "user" => "The server would not make a user for the relay to run as.",
        "files" => "The server would not take the relay's files. Is its disk full or read-only?",
        "firewall" => "The server's firewall would not open the port.",
        "start" => {
            "The relay was copied but did not start. On the server, \
             `journalctl -u backseat-relay` says why."
        }
        _ => "The server could not finish the setup.",
    }
}

/// Addresses that only work on the network they are on.
fn home_only(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local(),
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local(),
    }
}

/// 100.64.0.0/10: what Tailscale gives out, and providers behind a shared address.
fn shared(ip: IpAddr) -> bool {
    matches!(ip.to_canonical(), IpAddr::V4(v4) if v4.octets()[0] == 100 && v4.octets()[1] & 0xc0 == 64)
}

/// What to say about an address that a phone away from home cannot use.
fn narrow(host: &str, addresses: &[IpAddr]) -> Option<&'static str> {
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    let all = !addresses.is_empty() && addresses.iter().all(|&ip| home_only(ip) || shared(ip));
    if name.ends_with(".ts.net") || (all && addresses.iter().any(|&ip| shared(ip))) {
        Some(
            "That is a Tailscale or provider-internal address, which your phone cannot reach \
             from mobile data. Use the server's public address.",
        )
    } else if all {
        Some(
            "That address only works on your home network. Use the server's public address \
             to reach your laptop from anywhere.",
        )
    } else {
        None
    }
}

async fn reachable(config: &relay::Config) -> Result<(), relay::Unfit> {
    let mut last = relay::Unfit::Unreachable;
    for _ in 0..3 {
        match relay::check(config).await {
            Ok(()) => return Ok(()),
            Err(e) => last = e,
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    Err(last)
}

/// Tries the installed relay from here and keeps the setting. Returns something
/// the person should know, if anything.
///
/// A laptop that cannot reach it still keeps it, since some routers cannot reach
/// their own public address from inside. Something else answering does not.
async fn keep(here: &Here, config: relay::Config) -> Result<Option<String>> {
    let unseen = match reachable(&config).await {
        Ok(()) => false,
        Err(relay::Unfit::Unreachable) => true,
        Err(relay::Unfit::Stranger) => bail!(
            "Something answered on port {} of that address, but not your relay. \
             Check that the address leads to the server you set up.",
            config.port
        ),
    };
    config
        .save(&here.data)
        .context("Could not save the setting on this laptop")?;
    tell(&here.socket).await;

    let addresses: Vec<IpAddr> = tokio::net::lookup_host((config.host.as_str(), config.port))
        .await
        .map(|all| all.map(|a| a.ip()).collect())
        .unwrap_or_default();
    let narrow = narrow(&config.host, &addresses);
    if !unseen {
        return Ok(narrow.map(Into::into));
    }
    Ok(Some(match narrow {
        Some(why) => format!("{why} This laptop could not reach it there either."),
        None => format!(
            "This laptop could not reach the relay at that address, so test it: turn Wi-Fi \
             off on your phone and connect over mobile data. If that fails, open TCP port {} \
             in your hosting provider's firewall or your router. A server in your own home \
             also needs a router that lets the laptop use its public address.",
            config.port
        ),
    }))
}

/// Tells the service that `relay.json` changed. One that is not running reads it
/// when it starts.
async fn tell(socket: &Path) {
    let _ = local::ask(socket, "relay").await;
}

/// Returns something the person should know, if anything.
pub async fn set_up(
    here: &Here,
    server: &Server,
    say: &(dyn Fn(&str) + Send + Sync),
) -> Result<Option<String>> {
    let session = Session::open(here, server, say).await?;
    let (host, _) = checked(server)?;
    // New every time, which shuts out a phone that was removed. The others are
    // told it when they next connect at home.
    let key = relay::Config::generate_key();
    let done = install(here, &session, server, &key, say).await;
    session.close().await;
    let port = done?;

    say("verify");
    keep(here, relay::Config { host, port, key }).await
}

async fn install(
    here: &Here,
    session: &Session,
    server: &Server,
    key: &str,
    say: &(dyn Fn(&str) + Send + Sync),
) -> Result<u16> {
    say("copy");
    let program = std::fs::read(
        here.programs
            .join(format!("backseat-relay-{}", session.arch)),
    )
    .context("This copy of Backseat came without the relay. Download the app again.")?;
    session.put("relay", program).await?;
    session.put("key", format!("{key}\n").into_bytes()).await?;
    session.put("install.sh", INSTALL.into()).await?;
    say("install");
    let last = session.as_root("install.sh", &server.password).await?;
    last.strip_prefix("port ")
        .and_then(|p| p.parse().ok())
        .context("The server could not finish the setup.")
}

/// Takes the relay off the server, then forgets it here.
pub async fn remove(
    here: &Here,
    server: &Server,
    say: &(dyn Fn(&str) + Send + Sync),
) -> Result<()> {
    let session = Session::open(here, server, say).await?;
    say("remove");
    let done = async {
        session.put("remove.sh", REMOVE.into()).await?;
        session.as_root("remove.sh", &server.password).await
    }
    .await;
    session.close().await;
    done?;
    forget(here).await
}

/// Forgets the relay on this laptop only.
pub async fn forget(here: &Here) -> Result<()> {
    relay::Config::remove(&here.data).context("Could not forget the server on this laptop")?;
    tell(&here.socket).await;
    Ok(())
}

#[cfg(test)]
mod tests;
