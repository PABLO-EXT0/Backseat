//! The wire format both ends speak. See docs/PROTOCOL.md.

use std::io;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const VERSION: u32 = 1;

/// A JSON [`Msg`].
pub const KIND_JSON: u8 = 1;
/// Sound, signed 16-bit little-endian at 48 kHz: mono from the phone's
/// microphone, stereo from the laptop.
pub const KIND_AUDIO: u8 = 2;
/// One H.264 access unit (Annex B), after a byte that is 1 for a key frame.
pub const KIND_VIDEO: u8 = 3;

pub const MAX_HELLO: usize = 4 * 1024;
pub const MAX_FROM_PHONE: usize = 256 * 1024;
pub const MAX_FROM_LAPTOP: usize = 8 * 1024 * 1024;
/// Longest text typed or copied in one message.
pub const MAX_TEXT: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Pointer, keys, clipboard and actions.
    Control,
    /// The microphone. It is on for as long as the connection is open.
    Mic,
    /// The laptop's screen.
    Screen,
    /// The laptop's sound, played on the phone.
    Sound,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Button {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    VolumeUp,
    VolumeDown,
    VolumeMute,
    PlayPause,
    Lock,
    /// End the desktop session. Unsaved work is lost.
    LogOut,
    /// Suspend the laptop.
    Sleep,
    /// Show or hide the Scratch workspace.
    Scratch,
    WorkspaceNext,
    WorkspacePrevious,
}

/// Modifier bits of [`Msg::Key`].
pub const MOD_SHIFT: u8 = 1;
pub const MOD_CTRL: u8 = 2;
pub const MOD_ALT: u8 = 4;
pub const MOD_SUPER: u8 = 8;

/// Text that must not end up in a log.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("(hidden)")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Msg {
    /// The phone's first message. `pair` is the code from the laptop's screen,
    /// sent only the first time.
    Hello {
        version: u32,
        role: Role,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pair: Option<String>,
    },
    Welcome {
        version: u32,
        name: String,
    },
    /// How to reach the laptop from away, sent after `welcome` on a control
    /// connection. No fields when there is no relay.
    Relay {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        host: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        port: Option<u16>,
        /// The phone's key for the relay, in hex.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
    },
    Refused {
        reason: String,
    },
    /// Where the finger touched, 0 to 1 across and down the screen.
    Point {
        x: f64,
        y: f64,
    },
    /// Touchpad movement, in laptop pixels.
    Move {
        dx: f64,
        dy: f64,
    },
    Button {
        button: Button,
        down: bool,
    },
    /// Positive is right and down, in wheel notches.
    Scroll {
        dx: f64,
        dy: f64,
    },
    Text {
        text: String,
    },
    /// A named key (`enter`, `left`, `f5`) or one character, with modifiers.
    Key {
        key: String,
        #[serde(default)]
        mods: u8,
    },
    /// Modifiers held down until this says otherwise, for Super+scroll,
    /// Shift+click and the like.
    Modifiers {
        mods: u8,
    },
    /// The clipboard, in both directions.
    Clipboard {
        text: String,
    },
    Action {
        action: Action,
    },
    /// The size of the screen, before its video starts.
    Screen {
        width: u32,
        height: u32,
    },
    /// Asks for the window under the pointer.
    WindowAt,
    /// Its place in parts of the screen; all zero when there is none.
    Window {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    },
    /// Nobody is logged in: the laptop shows its login screen. Sent after
    /// `relay` on a control connection; the only thing to do then is `unlock`.
    Locked,
    /// The password for the login screen.
    Unlock {
        password: Secret,
    },
    /// What became of `unlock`: nothing when it was typed, or why it was not.
    Unlocked {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        problem: Option<String>,
    },
    Ping {
        id: u64,
    },
    Pong {
        id: u64,
    },
}

pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R, max: usize) -> io::Result<(u8, Vec<u8>)> {
    let kind = r.read_u8().await?;
    let len = r.read_u32().await? as usize;
    if len > max {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too long"));
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body).await?;
    Ok((kind, body))
}

pub async fn write_frame<W: AsyncWrite + Unpin>(
    w: &mut W,
    kind: u8,
    body: &[u8],
) -> io::Result<()> {
    let len = u32::try_from(body.len()).map_err(|_| io::ErrorKind::InvalidInput)?;
    let mut head = [kind, 0, 0, 0, 0];
    head[1..].copy_from_slice(&len.to_be_bytes());
    w.write_all(&head).await?;
    w.write_all(body).await?;
    w.flush().await
}

pub async fn write_msg<W: AsyncWrite + Unpin>(w: &mut W, msg: &Msg) -> io::Result<()> {
    write_frame(w, KIND_JSON, &serde_json::to_vec(msg)?).await
}

pub fn parse(kind: u8, body: &[u8]) -> io::Result<Msg> {
    if kind != KIND_JSON {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected a message",
        ));
    }
    Ok(serde_json::from_slice(body)?)
}
