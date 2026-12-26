//! The phone's microphone as a normal microphone of the laptop: a PipeWire
//! source. While it exists it is also the default one, so that programs which
//! record "the default microphone" (a virtual machine's viewer among them)
//! hear the phone. The old default comes back afterwards.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use pipewire as pw;
use pw::properties::properties;
use pw::spa;

use crate::jitter::Jitter;
use crate::log::log;

pub const NODE: &str = "phone_remote_mic";
const RATE: u32 = 48_000;
const MIC: Takeover = Takeover {
    key: "default.configured.audio.source",
    node: NODE,
};

/// One of the sound server's defaults, and the node of ours that takes it over.
#[derive(Clone, Copy)]
pub(crate) struct Takeover {
    pub key: &'static str,
    pub node: &'static str,
}

type Ring = Arc<Mutex<Jitter>>;

pub struct VirtualMic {
    ring: Ring,
    stop: pw::channel::Sender<()>,
    thread: Option<thread::JoinHandle<()>>,
    old_default: Option<Option<String>>,
    /// Where the old default is kept in case the program is killed.
    saved: PathBuf,
}

/// Puts back the default that a killed run left pointing at the phone.
pub fn recover(saved: &Path) {
    recover_default(MIC, saved);
}

pub(crate) fn recover_default(which: Takeover, saved: &Path) {
    let Ok(old) = std::fs::read_to_string(saved) else {
        return;
    };
    match restore_default(which, (!old.is_empty()).then_some(old.as_str())) {
        Ok(()) => {
            let _ = std::fs::remove_file(saved);
        }
        Err(e) => log(&format!(
            "sound: could not restore the default device: {e:#}"
        )),
    }
}

impl VirtualMic {
    pub fn new(saved: &Path) -> Result<Self> {
        let ring = Ring::default();
        let (stop, stopped) = pw::channel::channel::<()>();
        let (ready, started) = std::sync::mpsc::channel();
        let filled = ring.clone();
        let thread = thread::spawn(move || {
            if let Err(e) = run(filled, stopped, &ready) {
                let _ = ready.send(Err(e));
            }
        });
        started
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| anyhow!("the sound server did not answer"))??;
        let mut mic = Self {
            ring,
            stop,
            thread: Some(thread),
            old_default: None,
            saved: saved.into(),
        };
        match make_default(MIC, saved) {
            Ok(old) => mic.old_default = Some(old),
            // The microphone still works; it only has to be picked by hand.
            Err(e) => log(&format!("mic: could not make it the default: {e:#}")),
        }
        Ok(mic)
    }
}

impl crate::desktop::Mic for VirtualMic {
    fn push(&mut self, samples: &[u8]) {
        self.ring.lock().unwrap().push(samples);
    }
}

impl Drop for VirtualMic {
    fn drop(&mut self) {
        if let Some(old) = self.old_default.take() {
            match restore_default(MIC, old.as_deref()) {
                Ok(()) => {
                    let_go(NODE);
                    let _ = std::fs::remove_file(&self.saved);
                }
                Err(e) => log(&format!(
                    "sound: could not restore the default device: {e:#}"
                )),
            }
        }
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn metadata(args: &[&str]) -> Result<String> {
    let out = crate::host::command("pw-metadata")
        .args(args)
        .output()
        .context("pw-metadata")?;
    anyhow::ensure!(out.status.success(), "pw-metadata failed");
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The value in a line like `update: id:0 key:'k' value:'{ "name": "x" }' type:'..'`.
fn value_of(listing: &str, key: &str) -> Option<String> {
    let line = listing.lines().find(|l| l.contains(key))?;
    let rest = line.split_once("value:'")?.1;
    Some(rest.rsplit_once("' type:")?.0.to_string())
}

/// Returns what was configured before.
pub(crate) fn make_default(which: Takeover, saved: &Path) -> Result<Option<String>> {
    let Takeover { key, node } = which;
    let old = value_of(&metadata(&["0", key])?, key).filter(|v| !v.contains(node));
    // Written first, so there is no moment a kill could lose it.
    std::fs::write(saved, old.as_deref().unwrap_or_default())?;
    metadata(&[
        "0",
        key,
        &format!("{{ \"name\": \"{node}\" }}"),
        "Spa:String:JSON",
    ])?;
    Ok(old)
}

pub(crate) fn restore_default(which: Takeover, old: Option<&str>) -> Result<()> {
    let Takeover { key, node } = which;
    // If the person picked another device meanwhile, their choice stays.
    if !value_of(&metadata(&["0", key])?, key).is_some_and(|v| v.contains(node)) {
        return Ok(());
    }
    match old {
        Some(value) => metadata(&["0", key, value, "Spa:String:JSON"])?,
        None => metadata(&["-d", "0", key])?,
    };
    Ok(())
}

/// Waits for programs to be moved off a device that is about to go. Gone from under
/// them, WirePlumber pauses the music and a call loses its sound.
pub(crate) fn let_go(node: &str) {
    let ours = format!("{node}:");
    let until = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < until {
        let linked = crate::host::command("pw-link")
            .arg("-l")
            .output()
            .is_ok_and(|out| {
                out.status.success() && String::from_utf8_lossy(&out.stdout).contains(&ours)
            });
        if !linked {
            return;
        }
        thread::sleep(Duration::from_millis(30));
    }
    log("sound: something stayed on the phone's device");
}

fn run(
    ring: Ring,
    stopped: pw::channel::Receiver<()>,
    ready: &std::sync::mpsc::Sender<Result<()>>,
) -> Result<()> {
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&mainloop, None)?;
    let core = context.connect_rc(None).context("no PipeWire")?;
    let _stop = stopped.attach(mainloop.loop_(), {
        let mainloop = mainloop.clone();
        move |()| mainloop.quit()
    });

    let stream = pw::stream::StreamBox::new(
        &core,
        NODE,
        properties! {
            "media.class" => "Audio/Source",
            "node.name" => NODE,
            "node.description" => "Phone microphone",
            "node.virtual" => "true",
            "node.latency" => "480/48000",
        },
    )?;

    let _listener = stream
        .add_local_listener_with_user_data((ring, [0i16; 8192]))
        .process(|stream, (ring, piece)| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let wanted = buffer.requested() as usize;
            let data = &mut buffer.datas_mut()[0];
            let mut bytes = 0;
            if let Some(out) = data.data() {
                let frames = if wanted > 0 { wanted } else { 480 };
                let frames = frames.min(out.len() / 2).min(piece.len());
                ring.lock().unwrap().pull(&mut piece[..frames]);
                for (to, from) in out.as_chunks_mut::<2>().0.iter_mut().zip(&piece[..frames]) {
                    *to = from.to_le_bytes();
                }
                bytes = frames * 2;
            }
            let chunk = data.chunk_mut();
            *chunk.offset_mut() = 0;
            *chunk.stride_mut() = 2;
            *chunk.size_mut() = bytes as u32;
        })
        .register()?;

    let mut info = spa::param::audio::AudioInfoRaw::new();
    info.set_format(spa::param::audio::AudioFormat::S16LE);
    info.set_rate(RATE);
    info.set_channels(1);
    let mut position = [0; spa::param::audio::MAX_CHANNELS];
    position[0] = spa::sys::SPA_AUDIO_CHANNEL_MONO;
    info.set_position(position);
    let format = spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(spa::pod::Object {
            type_: spa::sys::SPA_TYPE_OBJECT_Format,
            id: spa::sys::SPA_PARAM_EnumFormat,
            properties: info.into(),
        }),
    )?
    .0
    .into_inner();
    let mut params = [spa::pod::Pod::from_bytes(&format).context("format")?];

    stream.connect(
        spa::utils::Direction::Output,
        None,
        pw::stream::StreamFlags::MAP_BUFFERS | pw::stream::StreamFlags::RT_PROCESS,
        &mut params,
    )?;
    let _ = ready.send(Ok(()));
    mainloop.run();
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_the_configured_default() {
        let listing = "Found \"default\" metadata 35\nupdate: id:0 key:'default.configured.audio.source' value:'{ \"name\": \"usb\" }' type:'Spa:String:JSON'\n";
        assert_eq!(
            super::value_of(listing, super::MIC.key).as_deref(),
            Some("{ \"name\": \"usb\" }")
        );
        assert_eq!(
            super::value_of("Found \"default\" metadata 35\n", super::MIC.key),
            None
        );
    }
}
