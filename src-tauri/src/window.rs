//! The window. It can show the pairing code, remove a phone and change how
//! Backseat runs on this laptop, and nothing else.

use phone_remote_host::local::{Code, State};
use serde::Serialize;
use tauri::Emitter;

use crate::setup::{self, Places};
use crate::{VERSION, away, login, reply, tray, underpass, unlock, update};

#[derive(Serialize)]
struct Overview {
    version: &'static str,
    background: bool,
    /// What the background part says, when it is running.
    state: Option<State>,
    firewall: Option<&'static str>,
    missing: Vec<&'static str>,
    unlock: unlock::State,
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
            unlock: unlock::state(),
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

#[tauri::command]
async fn set_unlock(on: bool) -> Result<(), String> {
    work(move || {
        if !on {
            return unlock::remove();
        }
        // It is the background part that answers at the login screen.
        Places::here().set_background(true, VERSION)?;
        unlock::set_up()
    })
    .await
}

/// What went wrong with the server, and whether it was its identity.
#[derive(Serialize)]
struct Wrong {
    message: String,
    changed: bool,
}

impl From<anyhow::Error> for Wrong {
    fn from(error: anyhow::Error) -> Self {
        Self {
            changed: error.is::<away::Changed>(),
            // The outermost words are the plain ones.
            message: error.to_string(),
        }
    }
}

/// Tells the window which step is running.
fn steps(app: tauri::AppHandle) -> impl Fn(&str) + Send + Sync {
    move |step| {
        let _ = app.emit("away-step", step);
    }
}

#[tauri::command]
async fn away_status() -> Result<away::Status, Wrong> {
    Ok(away::status(&away::Here::new()?.data)?)
}

#[tauri::command]
fn away_servers() -> Vec<underpass::Server> {
    underpass::list()
}

#[tauri::command]
async fn away_set_up(app: tauri::AppHandle, server: away::Server) -> Result<Option<String>, Wrong> {
    Ok(away::set_up(&away::Here::new()?, &server, &steps(app)).await?)
}

#[tauri::command]
async fn away_remove(app: tauri::AppHandle, server: away::Server) -> Result<(), Wrong> {
    Ok(away::remove(&away::Here::new()?, &server, &steps(app)).await?)
}

#[tauri::command]
async fn away_forget() -> Result<(), Wrong> {
    Ok(away::forget(&away::Here::new()?).await?)
}

#[tauri::command]
async fn away_forget_identity(host: String, port: u16) -> Result<(), Wrong> {
    let host = host.trim().trim_start_matches('[').trim_end_matches(']');
    Ok(away::forget_identity(&away::Here::new()?.data, host, port)?)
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

/// How the app was started.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Start {
    Open,
    Tray,
    Login,
}

pub fn run(start: Start) {
    let scratch = start == Start::Login && login::has_scratch();
    let hidden = start == Start::Tray || (start == Start::Login && !scratch);
    let mut context = tauri::generate_context!();
    if scratch {
        login::hold();
        for window in &mut context.config_mut().app.windows {
            window.focus = false;
        }
    }
    if hidden {
        for window in &mut context.config_mut().app.windows {
            window.visible = false;
        }
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            // Opening at login must not pull up a window that is already there.
            if !args.iter().any(|a| a == "--login" || a == "--tray") {
                tray::show(app);
            }
        }))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(move |app| {
            tray::start(app.handle());
            if scratch {
                login::release(app.handle());
            }
            Ok(())
        })
        .on_window_event(tray::on_window_event)
        .invoke_handler(tauri::generate_handler![
            overview,
            set_up,
            set_background,
            pair,
            stop_pairing,
            remove,
            allow_firewall,
            install_sound,
            set_unlock,
            away_status,
            away_servers,
            away_set_up,
            away_remove,
            away_forget,
            away_forget_identity,
            update::update_check,
            update::update_install,
        ])
        .run(context)
        .expect("Backseat could not open");
}
