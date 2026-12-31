//! Closing the window keeps Backseat in the tray. The phone's connection is the
//! background part's job (`service`), so nothing here can cut it.
//!
//! The icon is drawn over D-Bus, so no tray library has to be on the laptop.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ksni::TrayMethods;
use phone_remote_host::service::{Own, identity_of, own_file};
use tauri::image::Image;
use tauri::{AppHandle, Manager, Window, WindowEvent};

/// Set once the icon is there. Without it, closing the window ends the app.
static IN_TRAY: AtomicBool = AtomicBool::new(false);

struct Icon {
    app: AppHandle,
}

pub fn show(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn pixmap(image: Image<'_>) -> ksni::Icon {
    // The tray wants alpha first.
    let data = image
        .rgba()
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&[r, g, b, a]| [a, r, g, b])
        .collect();
    ksni::Icon {
        width: image.width() as i32,
        height: image.height() as i32,
        data,
    }
}

impl ksni::Tray for Icon {
    fn id(&self) -> String {
        "backseat".into()
    }

    fn title(&self) -> String {
        "Backseat".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![
            pixmap(tauri::include_image!("icons/32x32.png")),
            pixmap(tauri::include_image!("icons/128x128.png")),
        ]
    }

    fn activate(&mut self, _x: i32, _y: i32, _token: Option<String>) {
        show(&self.app);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::{MenuItem, StandardItem};
        let item = |label: &str, run: fn(&AppHandle)| -> MenuItem<Self> {
            StandardItem {
                label: label.into(),
                activate: Box::new(move |icon: &mut Self, _| run(&icon.app)),
                ..Default::default()
            }
            .into()
        };
        vec![
            item("Open Backseat", show),
            item("Quit (your phone stays connected)", |app| app.exit(0)),
        ]
    }

    /// The bar can start after Backseat, or restart: wait for it.
    fn tray_unavailable(&self, _reason: ksni::Error) -> bool {
        true
    }
}

pub fn start(app: &AppHandle) {
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let icon = Icon {
            app: handle.clone(),
        };
        match icon.assume_sni_available(true).spawn().await {
            Ok(tray) => {
                IN_TRAY.store(true, Ordering::SeqCst);
                // Dropping the handle keeps the icon until the app ends.
                drop(tray);
            }
            Err(e) => eprintln!("no tray icon: {e}"),
        }
    });
    follow_updates(app.clone());
}

/// Hides instead of closing, once there is a tray icon to come back through.
pub fn on_window_event(window: &Window, event: &WindowEvent) {
    if let WindowEvent::CloseRequested { api, .. } = event
        && IN_TRAY.load(Ordering::SeqCst)
    {
        api.prevent_close();
        let _ = window.hide();
    }
}

/// Orbit replaces the AppImage without closing Backseat. A window left in the
/// tray would stay the old version for good, so once it is out of sight it
/// starts again from the new file, still in the tray.
fn follow_updates(app: AppHandle) {
    let Some(file) = app.env().appimage.map(PathBuf::from) else {
        return;
    };
    let Ok(started) = std::fs::metadata(&file) else {
        return;
    };
    let started = identity_of(&started);
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(30));
            let hidden = app
                .get_webview_window("main")
                .is_some_and(|w| w.is_visible().is_ok_and(|v| !v));
            if hidden && own_file(&file, started) == Own::Replaced {
                let mut env = app.env();
                env.args_os = vec!["backseat".into(), "--tray".into()];
                tauri_plugin_single_instance::destroy(&app);
                app.cleanup_before_exit();
                tauri::process::restart(&env);
            }
        }
    });
}
