//! Takes ffmpeg's FLV output apart into H.264 access units in Annex B form,
//! which Android's decoder reads. FLV gives each frame's length up front, so a
//! frame can be sent the moment it is encoded.

use std::io::{self, Read};

use crate::desktop::Frame;

const START: [u8; 4] = [0, 0, 0, 1];

fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "unexpected video stream")
}

pub struct Reader<R> {
    from: R,
    /// SPS and PPS, sent again before every key frame.
    headers: Vec<u8>,
}

impl<R: Read> Reader<R> {
    pub fn new(mut from: R) -> io::Result<Self> {
        let mut head = [0; 13];
        from.read_exact(&mut head)?;
        if &head[..3] != b"FLV" {
            return Err(bad());
        }
        Ok(Self {
            from,
            headers: Vec::new(),
        })
    }

    pub fn frame(&mut self) -> io::Result<Frame> {
        loop {
            let mut tag = [0; 11];
            self.from.read_exact(&mut tag)?;
            let size = u32::from_be_bytes([0, tag[1], tag[2], tag[3]]) as usize;
            let mut body = vec![0; size + 4];
            self.from.read_exact(&mut body)?;
            body.truncate(size);
            // Video, H.264.
            if tag[0] != 9 || body.len() < 5 || body[0] & 0x0f != 7 {
                continue;
            }
            match body[1] {
                0 => self.headers = parameter_sets(&body[5..]).ok_or_else(bad)?,
                1 => {
                    let key = body[0] >> 4 == 1;
                    let mut data = if key {
                        self.headers.clone()
                    } else {
                        Vec::new()
                    };
                    let mut rest = &body[5..];
                    while rest.len() >= 4 {
                        let len = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
                        let unit = rest.get(4..4 + len).ok_or_else(bad)?;
                        data.extend_from_slice(&START);
                        data.extend_from_slice(unit);
                        rest = &rest[4 + len..];
                    }
                    return Ok(Frame { key, data });
                }
                _ => {}
            }
        }
    }
}

/// The SPS and PPS out of an AVC configuration record.
fn parameter_sets(record: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut at = 5;
    for mask in [0x1f, 0xff] {
        let count = record.get(at)? & mask;
        at += 1;
        for _ in 0..count {
            let len = u16::from_be_bytes([*record.get(at)?, *record.get(at + 1)?]) as usize;
            out.extend_from_slice(&START);
            out.extend_from_slice(record.get(at + 2..at + 2 + len)?);
            at += 2 + len;
        }
    }
    Some(out)
}
