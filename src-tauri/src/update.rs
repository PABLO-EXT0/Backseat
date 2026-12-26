//! In-app updates, from the signed feed (docs/RELEASE.md).

use tauri::{AppHandle, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};

async fn newer(app: &AppHandle) -> Result<Option<Update>, String> {
    let fail = |e: tauri_plugin_updater::Error| format!("Could not check for updates ({e}).");
    app.updater().map_err(fail)?.check().await.map_err(fail)
}

/// The newer version the feed offers, if any. Installs nothing.
#[tauri::command]
pub async fn update_check(app: AppHandle) -> Result<Option<String>, String> {
    Ok(newer(&app).await?.map(|u| u.version))
}

/// Downloads, checks the signature, replaces the app and starts it again. The
/// new one restarts the background part.
#[tauri::command]
pub async fn update_install(app: AppHandle) -> Result<(), String> {
    if app.env().appimage.is_none() {
        return Err("This copy was built from source and does not update itself.".into());
    }
    let Some(update) = newer(&app).await? else {
        return Err("There is no newer version.".into());
    };
    update
        .download_and_install(|_, _| {}, || {})
        .await
        .map_err(|e| format!("The update did not install ({e})."))?;
    app.restart()
}
