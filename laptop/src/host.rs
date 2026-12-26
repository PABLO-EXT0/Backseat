//! Starting the laptop's own programs, and finding the ffmpeg shipped inside.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Another program, without the AppImage's surroundings: its libraries must
/// not leak into programs that belong to the system.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    let appdir = std::env::var("APPDIR").ok().filter(|d| !d.is_empty());
    for key in ["APPIMAGE", "APPDIR", "OWD", "ARGV0"] {
        command.env_remove(key);
    }
    let Some(appdir) = appdir else {
        return command;
    };
    for (key, value) in std::env::vars_os() {
        let Some(value) = value.to_str() else {
            continue;
        };
        match without(value, &appdir) {
            Some(kept) if kept.is_empty() => {
                command.env_remove(&key);
            }
            Some(kept) => {
                command.env(&key, kept);
            }
            None => {}
        }
    }
    command
}

/// A list such as `PATH` without the entries inside `appdir`, or `None` when
/// there is nothing to take out.
fn without(value: &str, appdir: &str) -> Option<String> {
    value.contains(appdir).then(|| {
        value
            .split(':')
            .filter(|v| !v.contains(appdir))
            .collect::<Vec<_>>()
            .join(":")
    })
}

/// The name the app ships its ffmpeg under, next to its own program.
const SHIPPED: &str = "backseat-ffmpeg";

/// `PHONE_REMOTE_FFMPEG`, else the shipped one, else (a build from source)
/// whatever `ffmpeg` is installed.
pub fn ffmpeg() -> PathBuf {
    if let Some(chosen) = std::env::var_os("PHONE_REMOTE_FFMPEG") {
        return chosen.into();
    }
    std::env::current_exe()
        .ok()
        .as_deref()
        .and_then(Path::parent)
        .map(|dir| dir.join(SHIPPED))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| "ffmpeg".into())
}

#[cfg(test)]
mod tests {
    use super::without;

    #[test]
    fn takes_the_appimage_out_of_a_list() {
        let dir = "/tmp/.mount_ab";
        assert_eq!(
            without("/tmp/.mount_ab/usr/bin:/usr/bin", dir).as_deref(),
            Some("/usr/bin")
        );
        assert_eq!(without("/tmp/.mount_ab/usr/lib", dir).as_deref(), Some(""));
        assert_eq!(without("/usr/bin", dir), None);
    }
}
