//! What the old install.sh did, done by the app itself: the background service,
//! the menu entry, and the few system settings that need the password.

use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::{Context, Result, bail};
use phone_remote_host::host;
use phone_remote_host::service::PORT;

const UNIT: &str = "backseat.service";
const ICON: &[u8] = include_bytes!("../icons/icon.png");
/// Addresses of home networks. The firewall is opened for these only.
const HOME_NETWORKS: [&str; 3] = ["192.168.0.0/16", "10.0.0.0/8", "172.16.0.0/12"];

pub struct Places {
    config: PathBuf,
    data: PathBuf,
    home: PathBuf,
    /// The AppImage being run, if it is one.
    appimage: Option<PathBuf>,
}

impl Places {
    pub fn here() -> Self {
        let var = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        let home = var("HOME").unwrap_or_else(|| "/".into());
        Self {
            config: var("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config")),
            data: var("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share")),
            appimage: var("APPIMAGE"),
            home,
        }
    }

    fn unit(&self) -> PathBuf {
        self.config.join("systemd/user").join(UNIT)
    }

    /// Backseat's own folder, apart from the paired phones.
    fn own(&self) -> PathBuf {
        self.data.join("backseat")
    }

    fn entry(&self) -> PathBuf {
        self.data.join("applications/backseat.desktop")
    }

    /// Whether another program keeps the AppImage at `path` and its menu entry.
    fn kept_by_another(&self, path: &Path) -> bool {
        path.starts_with(self.data.join("orbit/apps"))
            || path.starts_with(self.home.join("Applications"))
    }

    /// The file the service runs. An AppImage opened from a place like Downloads
    /// is first copied somewhere it will stay.
    fn settle(&self, version: &str) -> Result<PathBuf> {
        let Some(running) = &self.appimage else {
            return Ok(std::env::current_exe()?);
        };
        if self.kept_by_another(running) {
            return Ok(running.clone());
        }
        let kept = self.own().join("Backseat.AppImage");
        if *running == kept {
            return Ok(kept);
        }
        let noted = self.own().join("version");
        let have = fs::read_to_string(&noted).unwrap_or_default();
        // An older download that is opened again must not undo an update.
        if kept.is_file() && !newer_or_same(version, have.trim()) {
            return Ok(kept);
        }
        fs::create_dir_all(self.own())?;
        if !same_contents(running, &kept) {
            let part = self.own().join("Backseat.AppImage.part");
            fs::copy(running, &part).context("could not copy Backseat into place")?;
            fs::set_permissions(&part, fs::Permissions::from_mode(0o755))?;
            fs::rename(&part, &kept)?;
        }
        fs::write(noted, version)?;
        Ok(kept)
    }

    /// Whether the person turned "run in the background" off.
    pub fn background(&self) -> bool {
        !self.own().join("off").exists()
    }

    pub fn set_background(&self, on: bool, version: &str) -> Result<()> {
        let off = self.own().join("off");
        if on {
            match fs::remove_file(off) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        } else {
            fs::create_dir_all(self.own())?;
            fs::write(off, "")?;
        }
        self.install(version)
    }

    /// Makes everything right. Safe to run at every start.
    pub fn install(&self, version: &str) -> Result<()> {
        let program = self.settle(version)?;
        self.remove_first_release()?;
        self.menu(&program)?;

        let text = unit_text(&program)?;
        let changed = fs::read_to_string(self.unit()).ok().as_deref() != Some(&text);
        if changed {
            write(&self.unit(), text.as_bytes(), 0o644)?;
            systemctl(&["daemon-reload"])?;
        }
        if !self.background() {
            return systemctl(&["disable", "--now", UNIT]);
        }
        systemctl(&["enable", UNIT])?;
        // An update keeps the same unit, so also compare what is running.
        let old = running_version().is_some_and(|v| v != version && newer_or_same(version, &v));
        if changed || old {
            systemctl(&["restart", UNIT])
        } else {
            systemctl(&["start", UNIT])
        }
    }

    /// 0.1.0 came as a script that put these here.
    fn remove_first_release(&self) -> Result<()> {
        let pair_entry = self.data.join("applications/backseat-pair.desktop");
        let bin = self.home.join(".local/bin");
        let ran_from_bin =
            fs::read_to_string(self.unit()).is_ok_and(|t| t.contains(".local/bin/backseat"));
        if !pair_entry.exists() && !ran_from_bin {
            return Ok(());
        }
        for path in [bin.join("backseat"), bin.join("backseat-pair"), pair_entry] {
            remove(&path)?;
        }
        Ok(())
    }

    fn menu(&self, program: &Path) -> Result<()> {
        // Orbit writes its own entry, and so does AppImageLauncher.
        if self.kept_by_another(program)
            || self
                .data
                .join("applications/orbit-backseat.desktop")
                .exists()
        {
            return remove(&self.entry());
        }
        let icon = self.own().join("icon.png");
        write(&icon, ICON, 0o644)?;
        let text = format!(
            "[Desktop Entry]\nType=Application\nName=Backseat\nComment=Your laptop, from your phone\nExec={}\nIcon={}\nTerminal=false\nCategories=Utility;\nStartupWMClass=backseat\n",
            quoted(program)?,
            icon.display(),
        );
        write(&self.entry(), text.as_bytes(), 0o644)
    }

    /// The app was deleted: stop starting it.
    pub fn forget(&self) {
        let _ = systemctl(&["disable", UNIT]);
        let _ = remove(&self.unit());
        let _ = remove(&self.entry());
        let _ = systemctl(&["daemon-reload"]);
    }

    fn firewall_note(&self) -> PathBuf {
        self.own().join("firewall")
    }

    /// The firewall that is on and has not been told about Backseat.
    pub fn firewall(&self) -> Option<Firewall> {
        let found = Firewall::active()?;
        let told = fs::read_to_string(self.firewall_note()).unwrap_or_default();
        (told != found.note()).then_some(found)
    }

    /// Lets phones on the home network in. Asks for the password.
    pub fn allow_through_firewall(&self) -> Result<()> {
        let Some(firewall) = Firewall::active() else {
            return Ok(());
        };
        as_administrator(&["sh", "-c", &firewall.script()], None)?;
        write(&self.firewall_note(), firewall.note().as_bytes(), 0o644)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Firewall {
    Ufw,
    Firewalld,
}

impl Firewall {
    fn active() -> Option<Self> {
        let on = |unit: &str| {
            host::command("systemctl")
                .args(["is-active", "--quiet", unit])
                .status()
                .is_ok_and(|s| s.success())
        };
        // ufw's unit counts as active even when ufw itself is switched off.
        let ufw_on = fs::read_to_string("/etc/ufw/ufw.conf").is_ok_and(|t| {
            t.lines()
                .any(|l| l.trim().eq_ignore_ascii_case("ENABLED=yes"))
        });
        if ufw_on && on("ufw") {
            Some(Self::Ufw)
        } else if on("firewalld") {
            Some(Self::Firewalld)
        } else {
            None
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Ufw => "ufw",
            Self::Firewalld => "firewalld",
        }
    }

    fn note(self) -> String {
        format!("{} {PORT}", self.name())
    }

    /// Only fixed text goes into what runs as administrator.
    fn script(self) -> String {
        let each = HOME_NETWORKS.map(|net| match self {
            Self::Ufw => format!(
                "ufw allow from {net} to any port {PORT} proto tcp comment Backseat"
            ),
            Self::Firewalld => format!(
                "firewall-cmd --permanent --add-rich-rule='rule family=ipv4 source address={net} port port={PORT} protocol=tcp accept'"
            ),
        });
        let mut script = format!("set -e; {}", each.join("; "));
        if self == Self::Firewalld {
            script.push_str("; firewall-cmd --reload");
        }
        script
    }
}

/// Parts of the desktop's sound system Backseat calls on, when missing.
pub fn missing_sound_tools() -> Vec<&'static str> {
    [("pw-metadata", "pipewire"), ("wpctl", "wireplumber")]
        .into_iter()
        .filter(|(tool, _)| !on_path(tool))
        .map(|(_, package)| package)
        .collect()
}

fn on_path(tool: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|d| d.join(tool).is_file()))
}

/// Installs them with the system's package manager. Asks for the password.
pub fn install_sound_tools() -> Result<()> {
    let missing = missing_sound_tools();
    if missing.is_empty() {
        return Ok(());
    }
    let mut command = if on_path("pacman") {
        vec!["pacman", "-S", "--needed", "--noconfirm"]
    } else if on_path("apt-get") {
        vec!["apt-get", "install", "-y"]
    } else if on_path("dnf") {
        vec!["dnf", "install", "-y"]
    } else {
        bail!("this system has no package manager Backseat knows");
    };
    // The names the other systems use for the package with pw-metadata.
    let apt = command[0] == "apt-get";
    let dnf = command[0] == "dnf";
    command.extend(missing.iter().map(|p| match *p {
        "pipewire" if apt => "pipewire-bin",
        "pipewire" if dnf => "pipewire-utils",
        other => other,
    }));
    as_administrator(&command, None)
}

/// Runs `command` as root, after the desktop has asked for the password.
/// `input` is what it reads.
pub(crate) fn as_administrator(command: &[&str], input: Option<&[u8]>) -> Result<()> {
    let mut child = host::command("pkexec")
        .args(command)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .spawn()
        .context("could not ask for the password")?;
    if let (Some(input), Some(mut to)) = (input, child.stdin.take()) {
        // Fails when the password is not given; the code below says so.
        let _ = to.write_all(input);
    }
    match child.wait()?.code() {
        Some(0) => Ok(()),
        Some(126 | 127) => bail!("the password was not given"),
        _ => bail!("the system refused the change"),
    }
}

fn systemctl(args: &[&str]) -> Result<()> {
    let out = host::command("systemctl")
        .arg("--user")
        .args(args)
        .output()
        .context("systemctl")?;
    if !out.status.success() {
        bail!(
            "the background service: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

fn running_version() -> Option<String> {
    let reply = crate::reply("state").ok()?;
    let state: phone_remote_host::local::State = serde_json::from_str(&reply).ok()?;
    Some(state.version)
}

fn numbers(version: &str) -> Vec<u64> {
    version.split('.').map_while(|n| n.parse().ok()).collect()
}

fn newer_or_same(version: &str, than: &str) -> bool {
    numbers(version) >= numbers(than)
}

fn same_contents(a: &Path, b: &Path) -> bool {
    match (fs::read(a), fs::read(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// A path as one word of a unit's or menu entry's command line.
fn quoted(path: &Path) -> Result<String> {
    let text = path
        .to_str()
        .context("Backseat's folder has a name that cannot be used")?;
    if text.chars().any(char::is_control) {
        bail!("Backseat's folder has a name that cannot be used");
    }
    let escaped = text
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%")
        .replace('$', "$$");
    Ok(format!("\"{escaped}\""))
}

fn unit_text(program: &Path) -> Result<String> {
    // Only an AppImage and the built app take `--service`; both are this program.
    Ok(format!(
        "[Unit]\nDescription=Backseat: see and control this laptop from your phone\n\n\
         [Service]\n\
         Environment=APPIMAGELAUNCHER_DISABLE=true\nExecStart={} --service\nStandardInput=null\nRestart=always\nRestartSec=3\n\n\
         [Install]\nWantedBy=default.target\n",
        quoted(program)?
    ))
}

fn write(path: &Path, data: &[u8], mode: u32) -> Result<()> {
    let dir = path.parent().context("no folder")?;
    fs::create_dir_all(dir)?;
    let mut part = path.as_os_str().to_owned();
    part.push(OsStr::new(".part"));
    let mut file = fs::File::create(&part)?;
    file.write_all(data)?;
    file.set_permissions(fs::Permissions::from_mode(mode))?;
    fs::rename(&part, path).with_context(|| format!("could not write {}", path.display()))
}

fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(e).with_context(|| format!("could not remove {}", path.display()))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(root: &Path, appimage: &str) -> Places {
        Places {
            config: root.join(".config"),
            data: root.join(".local/share"),
            home: root.into(),
            appimage: Some(root.join(appimage)),
        }
    }

    fn put(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn keeps_a_downloaded_copy_and_never_goes_back() {
        let dir = tempfile::tempdir().unwrap();
        let download = places(dir.path(), "Downloads/Backseat.AppImage");
        put(download.appimage.as_ref().unwrap(), "two");
        let kept = download.settle("0.1.2").unwrap();
        assert_eq!(
            kept,
            dir.path().join(".local/share/backseat/Backseat.AppImage")
        );
        assert_eq!(fs::read_to_string(&kept).unwrap(), "two");

        put(download.appimage.as_ref().unwrap(), "one");
        assert_eq!(download.settle("0.1.1").unwrap(), kept);
        assert_eq!(fs::read_to_string(&kept).unwrap(), "two");
    }

    #[test]
    fn leaves_orbits_copy_where_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let orbit = places(
            dir.path(),
            ".local/share/orbit/apps/backseat/backseat.AppImage",
        );
        let program = orbit.settle("0.1.1").unwrap();
        assert_eq!(&program, orbit.appimage.as_ref().unwrap());
        orbit.menu(&program).unwrap();
        assert!(!orbit.entry().exists());
    }

    #[test]
    fn removes_the_script_install_but_not_a_stranger() {
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path(), "x");
        let bin = dir.path().join(".local/bin/backseat");
        put(&bin, "not ours");
        places.remove_first_release().unwrap();
        assert!(bin.exists());
        put(
            &places.unit(),
            "ExecStart=/bin/sh -c 'exec \"$$HOME/.local/bin/backseat\"'",
        );
        places.remove_first_release().unwrap();
        assert!(!bin.exists());
    }

    #[test]
    fn writes_paths_the_system_reads_back() {
        assert_eq!(
            quoted(Path::new("/h/a b/50%/$x/Backseat")).unwrap(),
            "\"/h/a b/50%%/$$x/Backseat\""
        );
        assert!(quoted(Path::new("/h/a\nb")).is_err());
        assert!(
            unit_text(Path::new("/h/Backseat"))
                .unwrap()
                .contains("ExecStart=\"/h/Backseat\" --service\n")
        );
    }

    #[test]
    fn opens_the_firewall_to_home_networks_only() {
        let script = Firewall::Ufw.script();
        assert_eq!(script.matches("ufw allow from ").count(), 3);
        assert!(!script.contains("allow 47810"));
        assert!(
            Firewall::Firewalld
                .script()
                .ends_with("firewall-cmd --reload")
        );
    }

    #[test]
    fn compares_versions_by_number() {
        assert!(newer_or_same("0.1.10", "0.1.9"));
        assert!(!newer_or_same("0.1.9", "0.1.10"));
        assert!(newer_or_same("0.1.1", ""));
    }
}
