//! The phone's sound arrives over Wi-Fi in uneven lumps and is played at an even
//! pace. This holds a little back so that a late lump doesn't leave a hole in a
//! word, which sounds like a robot.

use std::collections::VecDeque;

const MS: usize = 48; // samples at 48 kHz mono
const LEAST: usize = 40 * MS;
const MOST: usize = 160 * MS;
const STEP: usize = 20 * MS;
/// This much more than wanted came in one burst: skip ahead.
const TOO_FAR: usize = 200 * MS;
/// Ramps into and out of a gap, so that it doesn't click.
const FADE: usize = 2 * MS;
/// This long without running dry, and it holds back a little less again.
const CALM: usize = 10_000 * MS;

pub(crate) struct Jitter {
    samples: VecDeque<i16>,
    /// How much it likes to have in hand.
    target: usize,
    playing: bool,
    calm: usize,
}

impl Default for Jitter {
    fn default() -> Self {
        Self {
            samples: VecDeque::new(),
            target: LEAST,
            playing: false,
            calm: 0,
        }
    }
}

impl Jitter {
    /// Takes signed 16-bit little-endian mono.
    pub fn push(&mut self, bytes: &[u8]) {
        let new = bytes.as_chunks::<2>().0;
        self.samples
            .extend(new.iter().copied().map(i16::from_le_bytes));
        if self.samples.len() > self.target + TOO_FAR {
            self.samples.drain(..self.samples.len() - self.target);
        }
    }

    /// Fills all of `out`.
    pub fn pull(&mut self, out: &mut [i16]) {
        let wanted = out.len();
        out.fill(0);
        if wanted == 0 {
            return;
        }
        // A sound server that takes big pieces needs at least one in hand.
        let target = self.target.max(wanted + 10 * MS);
        let starting = !self.playing;
        if starting {
            if self.samples.len() < target {
                return;
            }
            self.playing = true;
        }
        // The two clocks differ a little: play 1% faster or slower until level.
        let have = self.samples.len();
        let take = if have > target + 60 * MS {
            wanted + wanted / 100
        } else if have < target / 2 {
            wanted - wanted / 100
        } else {
            wanted
        };
        if have < take {
            // Ran dry: end softly, and hold more back from now on.
            for (to, from) in out.iter_mut().zip(self.samples.drain(..)) {
                *to = from;
            }
            fade(out[..have.min(wanted)].iter_mut().rev());
            self.playing = false;
            self.target = (self.target + STEP).min(MOST);
            self.calm = 0;
            return;
        }
        let step = take as f64 / wanted as f64;
        for (i, to) in out.iter_mut().enumerate() {
            let at = i as f64 * step;
            let (whole, part) = (at as usize, at.fract());
            let a = f64::from(self.samples[whole]);
            let b = f64::from(self.samples[(whole + 1).min(take - 1)]);
            *to = (a + (b - a) * part).round() as i16;
        }
        self.samples.drain(..take);
        if starting {
            fade(out.iter_mut());
        }
        self.calm += wanted;
        if self.calm >= CALM {
            self.calm = 0;
            self.target = self.target.saturating_sub(STEP / 2).max(LEAST);
        }
    }
}

/// Ramps up from silence along the samples given.
fn fade<'a>(samples: impl Iterator<Item = &'a mut i16>) {
    for (i, s) in samples.take(FADE).enumerate() {
        *s = (i32::from(*s) * i as i32 / FADE as i32) as i16;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PIECE: usize = 10 * MS;

    fn sound(samples: usize) -> Vec<u8> {
        10_000i16.to_le_bytes().repeat(samples)
    }

    fn pull(jitter: &mut Jitter) -> Vec<i16> {
        let mut out = vec![1; PIECE];
        jitter.pull(&mut out);
        out
    }

    /// Silent samples after the first sound: the holes a listener hears.
    fn holes(played: &[i16]) -> usize {
        let start = played.iter().position(|&s| s == 10_000).unwrap();
        played[start..].iter().filter(|&&s| s == 0).count()
    }

    #[test]
    fn late_lumps_leave_no_holes() {
        let mut jitter = Jitter::default();
        let mut played = Vec::new();
        // Every 30 ms, three pieces at once.
        for turn in 0..600 {
            if turn % 3 == 0 {
                jitter.push(&sound(3 * PIECE));
            }
            played.extend(pull(&mut jitter));
        }
        assert_eq!(holes(&played), 0);
    }

    #[test]
    fn holds_more_back_after_running_dry() {
        let mut jitter = Jitter::default();
        let mut played = Vec::new();
        // Stalls of 80 ms, then everything at once.
        for turn in 0..400 {
            if turn % 8 == 0 {
                jitter.push(&sound(8 * PIECE));
            }
            played.extend(pull(&mut jitter));
        }
        assert_eq!(holes(&played[played.len() / 2..]), 0);
    }

    #[test]
    fn a_faster_phone_clock_never_builds_up() {
        let mut jitter = Jitter::default();
        for _ in 0..20_000 {
            jitter.push(&sound(PIECE + 2));
            pull(&mut jitter);
        }
        assert!(jitter.samples.len() <= LEAST + 70 * MS);
    }

    #[test]
    fn a_long_stall_is_skipped_and_an_end_is_soft() {
        let mut jitter = Jitter::default();
        jitter.push(&sound(2_000 * MS));
        assert_eq!(jitter.samples.len(), LEAST);
        let mut last = Vec::new();
        for _ in 0..4 {
            last = pull(&mut jitter);
        }
        assert_eq!(last[PIECE - 1], 10_000);
        pull(&mut jitter); // the last few samples
        assert!(pull(&mut jitter).iter().all(|&s| s == 0));
    }
}
