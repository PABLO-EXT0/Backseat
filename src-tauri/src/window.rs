//! The window. It can show the pairing code, remove a phone and change how
//! Backseat runs on this laptop, and nothing else.

use phone_remote_host::local::{Code, State};
use serde::Serialize;
use tauri::Manager;

use crate::setup::{self, Places};
use crate::{VERSION, reply, update};

#[derive(Serialize)]
struct Overview {
    version: &'static str,
    background: bool,
    /// What the background part says, when it is running.
    state: Option<State>,
    firewall: Option<&'static str>,
    missing: Vec<&'static str>,
}

#[derive(Serialize)]
struct Shown {
    link: String,
    /// The QR code as a `data:` address.
    picture: String,
    seconds: u64,
}

/// Runs slow work away from the window.
async fn work<T: Send + 'static>(
    what: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(what)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn overview() -> Result<Overview, String> {
    work(|| {
        let places = Places::here();
        Ok(Overview {
            version: VERSION,
            background: places.background(),
            state: reply("state")
                .ok()
                .and_then(|r| serde_json::from_str(&r).ok()),
            firewall: places.firewall().map(setup::Firewall::name),
            missing: setup::missing_sound_tools(),
        })
    })
    .await
}

#[tauri::command]
async fn set_up() -> Result<(), String> {
    work(|| Places::here().install(VERSION)).await
}

#[tauri::command]
async fn set_background(on: bool) -> Result<(), String> {
    work(move || Places::here().set_background(on, VERSION)).await
}

#[tauri::command]
async fn pair() -> Result<Shown, String> {
    work(|| {
        let code: Code = serde_json::from_str(&reply("code")?)?;
        Ok(Shown {
            picture: format!("data:image/svg+xml,{}", encoded(&code.svg)),
            link: code.link,
            seconds: code.seconds,
        })
    })
    .await
}

#[tauri::command]
async fn stop_pairing() -> Result<(), String> {
    work(|| reply("cancel").map(drop)).await
}

#[tauri::command]
async fn remove(fingerprint: String) -> Result<(), String> {
    if fingerprint.len() != 64 || !fingerprint.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Unknown phone.".into());
    }
    work(move || reply(&format!("remove {fingerprint}")).map(drop)).await
}

#[tauri::command]
async fn allow_firewall() -> Result<(), String> {
    work(|| Places::here().allow_through_firewall()).await
}

#[tauri::command]
async fn install_sound() -> Result<(), String> {
    work(setup::install_sound_tools).await
}

/// Percent-encodes everything that is not plainly safe in an address.
fn encoded(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            overview,
            set_up,
            set_background,
            pair,
            stop_pairing,
            remove,
            allow_firewall,
            install_sound,
            update::update_check,
            update::update_install,
        ])
        .run(tauri::generate_context!())
        .expect("Backseat could not open");
}
