//! The laptop before anyone has logged in: there is no desktop to show or to
//! control, only a password to hand to the login screen. The typing is done by
//! `backseat-unlock`, which the laptop app installs when asked.

use std::io::{BufRead, BufReader, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tokio::sync::broadcast;

use crate::desktop::{Desktop, Input, Mic, Rect, Screen, Speaker};
use crate::log::log;
use crate::proto::{Action, Button};

/// Where the helper is installed. This says whether to answer at the login
/// screen: at boot the helper's socket may not be there yet.
pub const PROGRAM: &str = "/usr/local/lib/backseat/backseat-unlock";
/// Where the installed helper listens.
pub const SOCKET: &str = "/run/backseat-unlock/sock";

pub struct LoginScreen {
    helper: PathBuf,
    /// Kept so the phone's clipboard watch stays open. Nothing is ever sent.
    clipboard: broadcast::Sender<String>,
}

impl LoginScreen {
    pub fn new(helper: &Path) -> Self {
        Self {
            helper: helper.into(),
            clipboard: broadcast::Sender::new(1),
        }
    }
}

/// Keys and pointer lead nowhere here.
struct Nothing;

impl Input for Nothing {
    fn point(&mut self, _: f64, _: f64) -> Result<()> {
        Ok(())
    }
    fn move_by(&mut self, _: f64, _: f64) -> Result<()> {
        Ok(())
    }
    fn button(&mut self, _: Button, _: bool) -> Result<()> {
        Ok(())
    }
    fn scroll(&mut self, _: f64, _: f64) -> Result<()> {
        Ok(())
    }
    fn text(&mut self, _: &str) -> Result<()> {
        Ok(())
    }
    fn key(&mut self, _: &str, _: u8) -> Result<()> {
        Ok(())
    }
    fn hold(&mut self, _: u8) -> Result<()> {
        Ok(())
    }
    fn release(&mut self) {}
}

fn not_yet<T>() -> Result<T> {
    bail!("nobody is logged in yet")
}

impl Desktop for LoginScreen {
    fn notice(&self, text: &str) {
        log(text);
    }

    fn window_under_pointer(&self) -> Option<Rect> {
        None
    }

    fn input(&self) -> Result<Box<dyn Input>> {
        Ok(Box::new(Nothing))
    }

    fn mic(&self) -> Result<Box<dyn Mic>> {
        not_yet()
    }

    fn screen(&self, _away: bool) -> Result<Screen> {
        not_yet()
    }

    fn speaker(&self) -> Result<Speaker> {
        not_yet()
    }

    fn set_clipboard(&self, _: String) -> Result<()> {
        not_yet()
    }

    fn clipboard(&self) -> broadcast::Receiver<String> {
        self.clipboard.subscribe()
    }

    fn action(&self, _: Action) -> Result<()> {
        not_yet()
    }

    fn locked(&self) -> bool {
        true
    }

    fn unlock(&self, password: &str) -> Result<()> {
        let mut helper = UnixStream::connect(&self.helper)
            .context("The unlock service on the laptop is not running.")?;
        helper.set_write_timeout(Some(Duration::from_secs(5)))?;
        // Long enough for the longest password to be typed.
        helper.set_read_timeout(Some(Duration::from_secs(20)))?;
        helper.write_all(password.as_bytes())?;
        helper.shutdown(Shutdown::Write)?;
        let mut said = String::new();
        BufReader::new(helper)
            .read_line(&mut said)
            .context("The unlock service did not answer.")?;
        match said.trim() {
            "ok" => Ok(()),
            "" => bail!("The unlock service did not answer."),
            why => bail!("{why}"),
        }
    }
}
