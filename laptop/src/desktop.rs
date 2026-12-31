//! What the server needs from the laptop, so it can be tested without one.

use anyhow::{Result, bail};
use tokio::sync::{broadcast, mpsc};

use crate::proto::{Action, Button};

/// Pointer, keyboard, clipboard and desktop actions of one phone connection.
pub trait Input: Send {
    fn point(&mut self, x: f64, y: f64) -> Result<()>;
    fn move_by(&mut self, dx: f64, dy: f64) -> Result<()>;
    fn button(&mut self, button: Button, down: bool) -> Result<()>;
    fn scroll(&mut self, dx: f64, dy: f64) -> Result<()>;
    fn text(&mut self, text: &str) -> Result<()>;
    fn key(&mut self, key: &str, mods: u8) -> Result<()>;
    fn hold(&mut self, mods: u8) -> Result<()>;
    /// Lets go of anything still held. Also runs when the phone drops off.
    fn release(&mut self);
}

pub trait Mic: Send {
    fn push(&mut self, samples: &[u8]);
}

/// What the laptop plays: signed 16-bit little-endian, stereo, 48 kHz. Dropping
/// it gives the sound back to the laptop.
pub struct Speaker {
    pub sound: mpsc::Receiver<Vec<u8>>,
    pub device: Box<dyn Send>,
}

pub struct Frame {
    pub key: bool,
    pub data: Vec<u8>,
}

pub struct Screen {
    pub width: u32,
    pub height: u32,
    /// Ends when capture stops. Dropping it stops capture.
    pub frames: mpsc::Receiver<Frame>,
}

/// A part of the screen, each value from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

pub trait Desktop: Send + Sync + 'static {
    /// Tells the person at the laptop what a phone is doing.
    fn notice(&self, text: &str);
    /// The window under the pointer, when the desktop says.
    fn window_under_pointer(&self) -> Option<Rect>;
    fn input(&self) -> Result<Box<dyn Input>>;
    /// The microphone exists until the returned value is dropped.
    fn mic(&self) -> Result<Box<dyn Mic>>;
    /// `away` when the phone is reached through the relay: use less data.
    fn screen(&self, away: bool) -> Result<Screen>;
    /// The laptop's sound goes to the phone while this exists.
    fn speaker(&self) -> Result<Speaker>;
    fn set_clipboard(&self, text: String) -> Result<()>;
    /// Text copied on the laptop.
    fn clipboard(&self) -> broadcast::Receiver<String>;
    fn action(&self, action: Action) -> Result<()>;
    /// Whether this is the login screen, with nobody logged in.
    fn locked(&self) -> bool {
        false
    }
    /// Types the password into the login screen. An error says why not, in
    /// words for the person.
    fn unlock(&self, _password: &str) -> Result<()> {
        bail!("Someone is already logged in.")
    }
}
