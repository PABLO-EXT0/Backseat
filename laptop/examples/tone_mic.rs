//! Turns the virtual microphone on for a few seconds and plays a tone into it,
//! to try what a program that was already recording hears.

use std::thread::sleep;
use std::time::Duration;

use phone_remote_host::desktop::Mic;
use phone_remote_host::mic::VirtualMic;

fn main() -> anyhow::Result<()> {
    let mut mic = VirtualMic::new(&std::env::temp_dir().join("tone-mic-default"))?;
    for i in 0..300u32 {
        let samples: Vec<u8> = (0..480)
            .flat_map(|n| {
                let t = f64::from(i * 480 + n) / 48000.0;
                (((t * 440.0 * std::f64::consts::TAU).sin() * 12000.0) as i16).to_le_bytes()
            })
            .collect();
        mic.push(&samples);
        sleep(Duration::from_millis(10));
    }
    Ok(())
}
