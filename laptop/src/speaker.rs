//! The laptop's sound on the phone: a PipeWire sink. While it exists it is the
//! default one, so what would come out of the laptop's speakers goes to the
//! phone instead, as with headphones. The old default comes back afterwards.

use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use tokio::sync::mpsc;

use crate::log::log;
use crate::mic::{Takeover, let_go, make_default, recover_default, restore_default};

pub const NODE: &str = "phone_remote_speaker";
const SPEAKER: Takeover = Takeover {
    key: "default.configured.audio.sink",
    node: NODE,
};
/// Pieces waiting to be sent. More than this means the network is behind, and
/// new sound is dropped to keep the delay short.
const MAX_WAITING: usize = 16;

pub struct VirtualSpeaker {
    stop: pw::channel::Sender<()>,
    thread: Option<thread::JoinHandle<()>>,
    old_default: Option<Option<String>>,
    saved: PathBuf,
}

/// Puts back the default that a killed run left pointing at the phone.
pub fn recover(saved: &Path) {
    recover_default(SPEAKER, saved);
}

impl VirtualSpeaker {
    /// Also gives what is played: signed 16-bit little-endian, stereo, 48 kHz.
    pub fn new(saved: &Path) -> Result<(Self, mpsc::Receiver<Vec<u8>>)> {
        let (send, sound) = mpsc::channel(MAX_WAITING);
        let (stop, stopped) = pw::channel::channel::<()>();
        let (ready, started) = std::sync::mpsc::channel();
        let thread = thread::spawn(move || {
            if let Err(e) = run(send, stopped, &ready) {
                let _ = ready.send(Err(e));
            }
        });
        started
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| anyhow!("the sound server did not answer"))??;
        let mut speaker = Self {
            stop,
            thread: Some(thread),
            old_default: None,
            saved: saved.into(),
        };
        // Without this the phone would hear nothing, so it is an error.
        speaker.old_default = Some(make_default(SPEAKER, saved)?);
        Ok((speaker, sound))
    }
}

impl Drop for VirtualSpeaker {
    fn drop(&mut self) {
        if let Some(old) = self.old_default.take() {
            match restore_default(SPEAKER, old.as_deref()) {
                Ok(()) => {
                    // Before the device goes, or the music pauses.
                    let_go(NODE);
                    let _ = std::fs::remove_file(&self.saved);
                }
                Err(e) => log(&format!(
                    "sound: could not restore the default output: {e:#}"
                )),
            }
        }
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(
    send: mpsc::Sender<Vec<u8>>,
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
            "media.class" => "Audio/Sink",
            "node.name" => NODE,
            "node.description" => "Phone speaker",
            "node.virtual" => "true",
            "node.latency" => "480/48000",
        },
    )?;

    let _listener = stream
        .add_local_listener_with_user_data(send)
        .process(|stream, send| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let data = &mut buffer.datas_mut()[0];
            let offset = data.chunk().offset() as usize;
            let size = data.chunk().size() as usize;
            if let Some(all) = data.data() {
                let start = offset.min(all.len());
                let end = (start + size).min(all.len());
                // Whole frames only: two channels of two bytes.
                let end = end - (end - start) % 4;
                if end > start {
                    let _ = send.try_send(all[start..end].to_vec());
                }
            }
        })
        .register()?;

    let mut info = spa::param::audio::AudioInfoRaw::new();
    info.set_format(spa::param::audio::AudioFormat::S16LE);
    info.set_rate(48_000);
    info.set_channels(2);
    let mut position = [0; spa::param::audio::MAX_CHANNELS];
    position[0] = spa::sys::SPA_AUDIO_CHANNEL_FL;
    position[1] = spa::sys::SPA_AUDIO_CHANNEL_FR;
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
        spa::utils::Direction::Input,
        None,
        pw::stream::StreamFlags::MAP_BUFFERS,
        &mut params,
    )?;
    let _ = ready.send(Ok(()));
    mainloop.run();
    Ok(())
}
