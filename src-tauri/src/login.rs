//! At login, Backseat opens by itself in Hyprland's Scratch workspace (Super+S),
//! without taking the screen. Elsewhere it starts in the tray.

use std::path::PathBuf;
use std::time::Duration;

use phone_remote_host::host;
use tauri::{AppHandle, Manager};

const RULE: &str = "backseat-at-login";

fn hyprland() -> Option<String> {
    std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()
}

pub fn has_scratch() -> bool {
    hyprland().is_some()
}

/// Called by the background part once there is a desktop. Opens the app once
/// for each login, not again when the background part restarts.
pub fn open_window() {
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from) else {
        return;
    };
    let note = runtime.join("backseat-opened");
    let session = hyprland()
        .or_else(|| std::env::var("WAYLAND_DISPLAY").ok())
        .unwrap_or_default();
    if std::fs::read_to_string(&note).is_ok_and(|seen| seen == session) {
        return;
    }
    let Ok(program) = std::env::var("APPIMAGE") else {
        return;
    };
    // A unit of its own, so restarting the background part leaves it open.
    let mut command = host::command("systemd-run");
    command.args(["--user", "--collect", "--quiet"]);
    for name in ["WAYLAND_DISPLAY", "HYPRLAND_INSTANCE_SIGNATURE", "DISPLAY"] {
        if let Ok(value) = std::env::var(name) {
            command.arg(format!("--setenv={name}={value}"));
        }
    }
    command.args(["--setenv=APPIMAGELAUNCHER_DISABLE=true", "--"]);
    command.args([program.as_str(), "--login"]);
    match command.status() {
        Ok(status) if status.success() => {
            let _ = std::fs::write(note, session);
        }
        _ => eprintln!("could not open Backseat at login"),
    }
}

fn rule(enabled: bool) -> String {
    format!(
        "hl.window_rule({{name=\"{RULE}\",match={{class=\"^backseat$\"}},\
         workspace=\"special:scratch silent\",suppress_event=\"activate activatefocus\",\
         enabled={enabled}}})"
    )
}

fn eval(code: &str) {
    let _ = host::command("hyprctl").args(["eval", code]).output();
}

/// Before the window is made: says where it goes.
pub fn hold() {
    eval(&rule(true));
}

/// Lets go of the rule once the window is there, so opening Backseat by hand
/// is as before.
pub fn release(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        for _ in 0..100 {
            std::thread::sleep(Duration::from_millis(200));
            let shown = app
                .get_webview_window("main")
                .is_some_and(|w| w.is_visible().is_ok_and(|v| v));
            if shown {
                break;
            }
        }
        std::thread::sleep(Duration::from_secs(3));
        eval(&rule(false));
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_rule_names_the_scratch_workspace_and_can_be_switched_off() {
        assert!(super::rule(true).contains("workspace=\"special:scratch silent\""));
        assert!(super::rule(false).ends_with("enabled=false})"));
    }
}
