//! "Unlock after a restart": installs `backseat-unlock`, the small root service
//! that types your password into the login screen when your phone sends it.
//! The one step here that needs the password, asked by the desktop.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use phone_remote_host::greeter::PROGRAM;
use phone_remote_host::host;

use crate::setup::as_administrator;

const UNIT: &str = "/etc/systemd/system/backseat-unlock.service";
/// What an older setup of the owner's put in front of the background part, to
/// hold it until the desktop was up. It would hold it from the login screen too.
const WAIT_DROP_IN: &str = ".config/systemd/user/backseat.service.d/10-desktop-ready.conf";
const WAIT_SCRIPT: &str = ".local/bin/backseat-wait-for-desktop";

/// The program comes in on standard input: root cannot read inside an AppImage
/// that a user has opened, and a copy left in a folder could be swapped.
const INSTALL: &str = r#"set -e
umask 022
install -d -m 755 /usr/local/lib/backseat
cat >/usr/local/lib/backseat/backseat-unlock.new
chmod 755 /usr/local/lib/backseat/backseat-unlock.new
mv -f /usr/local/lib/backseat/backseat-unlock.new /usr/local/lib/backseat/backseat-unlock
printf '%s' "$1" >/etc/systemd/system/backseat-unlock.service
systemctl daemon-reload
systemctl enable backseat-unlock.service
systemctl restart backseat-unlock.service
loginctl enable-linger "$2"
"#;

const REMOVE: &str = r#"set -e
systemctl disable --now backseat-unlock.service || true
rm -f /etc/systemd/system/backseat-unlock.service
rm -rf /usr/local/lib/backseat
systemctl daemon-reload
"#;

/// Change the number in the first line when the helper changes, so that the app
/// offers to set it up again.
fn unit_text(user: u32) -> String {
    format!(
        "# backseat-unlock 1\n\
         [Unit]\nDescription=Backseat: type your password into the login screen from your phone\n\n\
         [Service]\n\
         ExecStartPre=+-/usr/bin/env modprobe uinput\n\
         ExecStart={PROGRAM} {user}\n\
         Restart=on-failure\n\
         RuntimeDirectory=backseat-unlock\n\
         RuntimeDirectoryMode=0755\n\
         NoNewPrivileges=yes\n\
         CapabilityBoundingSet=CAP_CHOWN\n\
         ProtectSystem=strict\n\
         ProtectHome=yes\n\
         PrivateTmp=yes\n\
         PrivateNetwork=yes\n\
         RestrictAddressFamilies=AF_UNIX\n\
         DevicePolicy=closed\n\
         DeviceAllow=/dev/uinput rw\n\
         MemoryDenyWriteExecute=yes\n\n\
         [Install]\nWantedBy=multi-user.target\n"
    )
}

fn user() -> Result<u32> {
    use std::os::unix::fs::MetadataExt;
    let user = fs::metadata("/proc/self").context("/proc")?.uid();
    if user == 0 {
        bail!("open Backseat as yourself, not as the administrator");
    }
    Ok(user)
}

/// The helper inside the AppImage: usr/bin/backseat and usr/lib/backseat-unlock.
fn shipped() -> Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name("../lib/backseat-unlock"))
}

#[derive(Clone, Copy, serde::Serialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Off,
    On,
    /// Installed by a version with an older helper.
    Old,
}

pub fn state() -> State {
    let Ok(found) = fs::read_to_string(UNIT) else {
        return State::Off;
    };
    if !Path::new(PROGRAM).is_file() {
        State::Off
    } else if user().is_ok_and(|user| found == unit_text(user)) {
        State::On
    } else {
        State::Old
    }
}

pub fn set_up() -> Result<()> {
    let program = fs::read(shipped()?)
        .context("this copy of Backseat was built without the unlock service")?;
    let user = user()?;
    let (text, user) = (unit_text(user), user.to_string());
    as_administrator(&["sh", "-c", INSTALL, "sh", &text, &user], Some(&program))?;
    stop_waiting_for_the_desktop()?;
    restart_background()
}

pub fn remove() -> Result<()> {
    as_administrator(&["sh", "-c", REMOVE], None)?;
    restart_background()
}

fn stop_waiting_for_the_desktop() -> Result<()> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Ok(());
    };
    let drop_in = home.join(WAIT_DROP_IN);
    if fs::read_to_string(&drop_in).is_ok_and(|t| t.contains("backseat-wait-for-desktop")) {
        fs::remove_file(drop_in)?;
        let _ = fs::remove_file(home.join(WAIT_SCRIPT));
    }
    Ok(())
}

/// The background part looks for the helper when it starts.
fn restart_background() -> Result<()> {
    for args in [["daemon-reload", ""], ["try-restart", "backseat.service"]] {
        host::command("systemctl")
            .arg("--user")
            .args(args.iter().filter(|a| !a.is_empty()))
            .status()
            .context("systemctl")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_service_runs_the_helper_for_one_user_and_little_else() {
        let unit = unit_text(1000);
        assert!(unit.contains(&format!("ExecStart={PROGRAM} 1000\n")));
        assert!(unit.contains("PrivateNetwork=yes"));
        assert!(INSTALL.contains(PROGRAM) && INSTALL.contains(UNIT));
    }
}
