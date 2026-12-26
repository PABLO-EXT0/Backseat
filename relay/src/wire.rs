//! The lines both ends of the relay say before bytes are piped. See
//! docs/PROTOCOL.md.

use std::io;

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use subtle::ConstantTimeEq;
use tokio::io::{AsyncRead, AsyncReadExt};

pub const DEFAULT_PORT: u16 = 47_811;
/// The longest line, its `\n` included.
pub const MAX_LINE: usize = 256;
pub const GREETING: &str = "BSR1";

pub type Key = [u8; 32];

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 64 hex characters.
pub fn parse_key(text: &str) -> Option<Key> {
    let text = text.as_bytes();
    if text.len() != 64 {
        return None;
    }
    let mut key = [0; 32];
    for (byte, pair) in key.iter_mut().zip(text.chunks(2)) {
        let high = char::from(pair[0]).to_digit(16)?;
        let low = char::from(pair[1]).to_digit(16)?;
        *byte = (high * 16 + low) as u8;
    }
    Some(key)
}

/// HMAC-SHA256 of the parts one after the other.
pub fn mac(key: &Key, parts: &[&str]) -> [u8; 32] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("any key length works");
    for part in parts {
        mac.update(part.as_bytes());
    }
    mac.finalize().into_bytes().into()
}

/// The key a phone holds. It cannot be turned back into the laptop's.
pub fn phone_key(host: &Key) -> Key {
    mac(host, &["phone-key"])
}

/// Whether `offered` is the hex of [`mac`], compared in constant time.
pub fn proves(key: &Key, parts: &[&str], offered: &str) -> bool {
    hex(&mac(key, parts))
        .as_bytes()
        .ct_eq(offered.as_bytes())
        .into()
}

/// Reads one line, without its `\n`. Takes nothing after it from the stream, so
/// what follows is left for whoever pipes or decrypts it. Not cancel safe.
pub async fn read_line<R: AsyncRead + Unpin>(from: &mut R) -> io::Result<String> {
    let mut line = Vec::new();
    while line.len() < MAX_LINE {
        match from.read_u8().await? {
            b'\n' => {
                return String::from_utf8(line).map_err(|_| io::ErrorKind::InvalidData.into());
            }
            byte => line.push(byte),
        }
    }
    Err(io::Error::new(io::ErrorKind::InvalidData, "line too long"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same vector is in docs/PROTOCOL.md, for the phone's side.
    #[test]
    fn known_answers() {
        let host = parse_key(&"01".repeat(32)).unwrap();
        let phone = phone_key(&host);
        assert_eq!(
            hex(&phone),
            "950fe0c0bec2efedfb96eeb922189c09a7078c4cb5f6142f446025d6455520eb"
        );
        assert_eq!(
            hex(&mac(&phone, &["phone", &"ab".repeat(16)])),
            "66ab721777a602ca835538578a85adb6580d5689d441e5735f4a2d6c08c67295"
        );
    }

    #[test]
    fn keys_are_64_hex_characters() {
        assert!(parse_key(&"0".repeat(63)).is_none());
        assert!(parse_key(&"g".repeat(64)).is_none());
        assert!(parse_key(&"é".repeat(32)).is_none());
        assert_eq!(parse_key(&"Ff".repeat(32)), Some([255; 32]));
    }
}
