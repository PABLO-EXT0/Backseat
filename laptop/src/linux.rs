//! The real laptop: Wayland for input, clipboard and screen, PipeWire for the
//! microphone.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, bail};
use tokio::sync::broadcast;

use crate::clipboard::Clipboard;
use crate::desktop::{Desktop, Input, Mic, Rect, Screen, Speaker};
use crate::log::log;
use crate::proto::{Action, MOD_SUPER};
use crate::{capture, host, mic, speaker, wayland, windows};

pub struct Linux {
    /// Where the old default microphone is noted.
    saved_mic: PathBuf,
    /// The same for the default output.
    saved_speaker: PathBuf,
    clipboard: Clipboard,
    mic_on: Arc<AtomicBool>,
}

struct OneMic {
    mic: mic::VirtualMic,
    on: Arc<AtomicBool>,
}

impl Mic for OneMic {
    fn push(&mut self, samples: &[u8]) {
        self.mic.push(samples);
    }
}

impl Drop for OneMic {
    fn drop(&mut self) {
        self.on.store(false, Ordering::SeqCst);
    }
}

impl Linux {
    pub fn new(data: &Path) -> Result<Self> {
        let saved_mic = data.join("default-mic");
        mic::recover(&saved_mic);
        let saved_speaker = data.join("default-speaker");
        speaker::recover(&saved_speaker);
        Ok(Self {
            saved_mic,
            saved_speaker,
            clipboard: Clipboard::start()?,
            mic_on: Arc::default(),
        })
    }
}

fn run(program: &str, args: &[&str]) -> Result<()> {
    let status = host::command(program)
        .args(args)
        .status()
        .context(program.to_string())?;
    if !status.success() {
        bail!("{program} failed");
    }
    Ok(())
}

/// The user's graphical session. The service runs outside it, so it has to ask.
fn desktop_session() -> Result<String> {
    let user = std::env::var("USER").context("USER")?;
    let out = host::command("loginctl")
        .args(["show-user", &user, "--property=Display", "--value"])
        .output()
        .context("loginctl")?;
    let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || id.is_empty() {
        bail!("no desktop session to log out of");
    }
    Ok(id)
}

impl Desktop for Linux {
    fn notice(&self, text: &str) {
        log(text);
        // A notification too, where the desktop shows them. Sent over D-Bus, so
        // nothing has to be installed for it.
        let body = text.replace('&', "&amp;").replace('<', "&lt;");
        std::thread::spawn(move || {
            let shown = notify_rust::Notification::new()
                .appname("Backseat")
                .summary("Backseat")
                .body(&body)
                .show();
            if let Err(e) = shown {
                log(&format!("no notification: {e}"));
            }
        });
    }

    fn window_under_pointer(&self) -> Option<Rect> {
        windows::under_pointer(|what| {
            let out = host::command("hyprctl").args(["-j", what]).output().ok()?;
            out.status
                .success()
                .then(|| String::from_utf8(out.stdout).ok())?
        })
    }

    fn input(&self) -> Result<Box<dyn Input>> {
        Ok(Box::new(wayland::Devices::new()?))
    }

    fn mic(&self) -> Result<Box<dyn Mic>> {
        if self.mic_on.swap(true, Ordering::SeqCst) {
            bail!("the microphone is already on");
        }
        match mic::VirtualMic::new(&self.saved_mic) {
            Ok(mic) => Ok(Box::new(OneMic {
                mic,
                on: self.mic_on.clone(),
            })),
            Err(e) => {
                self.mic_on.store(false, Ordering::SeqCst);
                Err(e)
            }
        }
    }

    fn screen(&self, away: bool) -> Result<Screen> {
        capture::start(away)
    }

    fn speaker(&self) -> Result<Speaker> {
        let (device, sound) = speaker::VirtualSpeaker::new(&self.saved_speaker)?;
        Ok(Speaker {
            sound,
            device: Box::new(device),
        })
    }

    fn set_clipboard(&self, text: String) -> Result<()> {
        self.clipboard.set(text)
    }

    fn clipboard(&self) -> broadcast::Receiver<String> {
        self.clipboard.subscribe()
    }

    fn action(&self, action: Action) -> Result<()> {
        const SINK: &str = "@DEFAULT_AUDIO_SINK@";
        match action {
            Action::VolumeUp => run("wpctl", &["set-volume", "-l", "1.0", SINK, "5%+"]),
            Action::VolumeDown => run("wpctl", &["set-volume", SINK, "5%-"]),
            Action::VolumeMute => run("wpctl", &["set-mute", SINK, "toggle"]),
            Action::Lock => run("loginctl", &["lock-session"]),
            // Ends the whole graphical session, whatever the compositor.
            Action::LogOut => run("loginctl", &["terminate-session", &desktop_session()?]),
            Action::Sleep => run("systemctl", &["suspend"]),
            Action::PlayPause => self.input()?.key("play_pause", 0),
            // The binding that shows the Scratch workspace.
            Action::Scratch => self.input()?.key("s", MOD_SUPER),
            Action::WorkspaceNext => run(
                "hyprctl",
                &["dispatch", r#"hl.dsp.focus({workspace="e+1"})"#],
            ),
            Action::WorkspacePrevious => run(
                "hyprctl",
                &["dispatch", r#"hl.dsp.focus({workspace="e-1"})"#],
            ),
        }
    }
}
