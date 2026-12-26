//! The laptop's screen: wlroots screencopy, encoded to H.264 by ffmpeg. A new
//! frame is taken only when the screen changed and the last one was written,
//! so a slow link skips frames instead of falling behind.

use std::io::Write;
use std::os::fd::AsFd;
use std::process::{Child, ChildStdin, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use tokio::sync::mpsc;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_buffer, wl_output, wl_registry, wl_shm, wl_shm_pool};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum, delegate_noop};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1::{self as frame, ZwlrScreencopyFrameV1 as ScreenFrame},
    zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1 as Manager,
};

use crate::desktop::{Frame, Screen};
use crate::{flv, host};

/// Small text has to stay readable when zoomed in on, so the picture is sent at
/// the screen's full size, at a set quality, with room for bursts.
struct Quality {
    fps: u64,
    max_bitrate: &'static str,
    buffer: &'static str,
    /// The encoders' constant quality: higher is coarser and smaller.
    nvenc: &'static str,
    x264: &'static str,
}

const AT_HOME: Quality = Quality {
    fps: 30,
    max_bitrate: "25M",
    buffer: "4M",
    nvenc: "19",
    x264: "20",
};
/// Through the relay, which may be mobile data.
const AWAY: Quality = Quality {
    fps: 15,
    max_bitrate: "2500k",
    buffer: "1M",
    nvenc: "28",
    x264: "28",
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Shape {
    format: wl_shm::Format,
    width: u32,
    height: u32,
    stride: u32,
}

#[derive(Default)]
struct State {
    shape: Option<Shape>,
    announced: bool,
    upside_down: bool,
    done: Option<bool>,
}

struct Capturer {
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
    manager: Manager,
    output: wl_output::WlOutput,
    shm: wl_shm::WlShm,
    buffer: Option<(wl_buffer::WlBuffer, std::fs::File, Shape)>,
}

impl Capturer {
    fn new() -> Result<Self> {
        let connection = Connection::connect_to_env().context("no Wayland desktop")?;
        let (globals, queue) = registry_queue_init::<State>(&connection)?;
        let qh = queue.handle();
        Ok(Self {
            manager: globals
                .bind(&qh, 3..=3, ())
                .context("this desktop has no screen capture")?,
            output: globals.bind(&qh, 1..=4, ()).context("no screen")?,
            shm: globals.bind(&qh, 1..=1, ())?,
            connection,
            queue,
            state: State::default(),
            buffer: None,
        })
    }

    /// Waits for events until `ready`, giving up when `stop` says so.
    fn wait(&mut self, stop: &dyn Fn() -> bool, ready: fn(&State) -> bool) -> Result<()> {
        while !ready(&self.state) {
            if stop() {
                bail!("stopped");
            }
            self.queue.dispatch_pending(&mut self.state)?;
            if ready(&self.state) {
                break;
            }
            self.connection.flush()?;
            let Some(guard) = self.queue.prepare_read() else {
                continue;
            };
            let fd = guard.connection_fd();
            let mut fds = [PollFd::new(&fd, PollFlags::IN)];
            let tick = Timespec {
                tv_sec: 0,
                tv_nsec: 200_000_000,
            };
            if poll(&mut fds, Some(&tick))? > 0 {
                guard.read()?;
            }
        }
        Ok(())
    }

    /// Fills the buffer with the screen. With `changes`, waits for something to move.
    fn grab(&mut self, changes: bool, stop: &dyn Fn() -> bool) -> Result<Shape> {
        let qh = self.queue.handle();
        self.state = State::default();
        let frame = self.manager.capture_output(1, &self.output, &qh, ());
        self.wait(stop, |s| s.announced || s.done == Some(false))?;
        let shape = self.state.shape.context("screen capture failed")?;
        if self.buffer.as_ref().is_none_or(|b| b.2 != shape) {
            let size = shape
                .stride
                .checked_mul(shape.height)
                .context("screen too large")?;
            let file = memfd::MemfdOptions::default().create("screen")?.into_file();
            file.set_len(size.into())?;
            let pool = self.shm.create_pool(file.as_fd(), size as i32, &qh, ());
            let buffer = pool.create_buffer(
                0,
                shape.width as i32,
                shape.height as i32,
                shape.stride as i32,
                shape.format,
                &qh,
                (),
            );
            pool.destroy();
            if let Some((old, ..)) = self.buffer.replace((buffer, file, shape)) {
                old.destroy();
            }
        }
        let buffer = &self.buffer.as_ref().context("no buffer")?.0;
        if changes {
            frame.copy_with_damage(buffer);
        } else {
            frame.copy(buffer);
        }
        self.wait(stop, |s| s.done.is_some())?;
        frame.destroy();
        if self.state.done != Some(true) {
            bail!("screen capture failed");
        }
        Ok(shape)
    }

    fn pixels(&self, into: &mut Vec<u8>) -> Result<()> {
        use std::os::unix::fs::FileExt;
        let (_, file, shape) = self.buffer.as_ref().context("no buffer")?;
        let (row, stride, height) = (
            shape.width as usize * 4,
            shape.stride as usize,
            shape.height as usize,
        );
        into.resize(row * height, 0);
        for y in 0..height {
            let from = if self.state.upside_down {
                height - 1 - y
            } else {
                y
            };
            file.read_exact_at(&mut into[y * row..(y + 1) * row], (from * stride) as u64)?;
        }
        Ok(())
    }
}

fn pixel_format(format: wl_shm::Format) -> Result<&'static str> {
    use wl_shm::Format as F;
    Ok(match format {
        F::Xrgb8888 | F::Argb8888 => "bgr0",
        F::Xbgr8888 | F::Abgr8888 => "rgb0",
        F::Xrgb2101010 | F::Argb2101010 => "x2rgb10le",
        F::Xbgr2101010 | F::Abgr2101010 => "x2bgr10le",
        other => bail!("unknown screen format {other:?}"),
    })
}

/// NVIDIA's encoder when it works on this laptop, otherwise the processor.
fn encoder_args(quality: &Quality) -> Vec<&'static str> {
    static NVENC: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let nvenc = *NVENC.get_or_init(|| {
        host::command(host::ffmpeg())
            .args(["-v", "quiet", "-f", "lavfi", "-i", "color=s=640x360:d=0.1"])
            .args(["-c:v", "h264_nvenc", "-f", "null", "-"])
            .stdin(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    });
    if nvenc {
        vec![
            "-c:v",
            "h264_nvenc",
            "-preset",
            "p4",
            "-tune",
            "ull",
            "-zerolatency",
            "1",
            "-delay",
            "0",
            "-rc",
            "vbr",
            "-cq",
            quality.nvenc,
            "-b:v",
            "0",
        ]
    } else {
        vec![
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-tune",
            "zerolatency",
            "-crf",
            quality.x264,
        ]
    }
}

fn start_encoder(shape: Shape, quality: &Quality) -> Result<Child> {
    let size = format!("{}x{}", shape.width, shape.height);
    host::command(host::ffmpeg())
        .args(["-v", "error", "-probesize", "32", "-analyzeduration", "0"])
        .args([
            "-f",
            "rawvideo",
            "-pix_fmt",
            pixel_format(shape.format)?,
            "-s",
            &size,
        ])
        .args(["-use_wallclock_as_timestamps", "1", "-i", "-"])
        .args([
            "-vf",
            "crop=trunc(iw/2)*2:trunc(ih/2)*2",
            "-fps_mode",
            "passthrough",
        ])
        .args(encoder_args(quality))
        // A key frame every two seconds or so.
        .args(["-pix_fmt", "yuv420p", "-bf", "0"])
        .args(["-g", &(quality.fps * 2).to_string()])
        .args(["-maxrate", quality.max_bitrate, "-bufsize", quality.buffer])
        .args(["-flush_packets", "1", "-f", "flv", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .context("could not start ffmpeg")
}

fn feed(
    capturer: &mut Capturer,
    mut to: ChildStdin,
    first: Shape,
    frames: &mpsc::Sender<Frame>,
    fps: u64,
) -> Result<()> {
    let stop = || frames.is_closed();
    let mut pixels = Vec::new();
    let pace = Duration::from_millis(1000 / fps);
    capturer.pixels(&mut pixels)?;
    to.write_all(&pixels)?;
    loop {
        let began = Instant::now();
        let shape = capturer.grab(true, &stop)?;
        if shape != first {
            bail!("the screen changed size");
        }
        capturer.pixels(&mut pixels)?;
        to.write_all(&pixels)?;
        thread::sleep(pace.saturating_sub(began.elapsed()));
    }
}

/// Starts capturing the first screen. `away` sends less.
pub fn start(away: bool) -> Result<Screen> {
    let quality = if away { &AWAY } else { &AT_HOME };
    let (frames, received) = mpsc::channel(2);
    let (ready, started) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let begun = (|| {
            let mut capturer = Capturer::new()?;
            let deadline = Instant::now() + Duration::from_secs(3);
            let shape = capturer.grab(false, &|| Instant::now() > deadline)?;
            let child = start_encoder(shape, quality)?;
            anyhow::Ok((capturer, shape, child))
        })();
        let (mut capturer, shape, mut child) = match begun {
            Ok(begun) => begun,
            Err(e) => {
                let _ = ready.send(Err(e));
                return;
            }
        };
        let _ = ready.send(Ok((shape.width & !1, shape.height & !1)));
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return;
        };
        let sender = frames.clone();
        let reader = thread::spawn(move || {
            let Ok(mut flv) = flv::Reader::new(std::io::BufReader::new(output)) else {
                return;
            };
            while let Ok(frame) = flv.frame() {
                if sender.blocking_send(frame).is_err() {
                    break;
                }
            }
        });
        if let Err(e) = feed(&mut capturer, input, shape, &frames, quality.fps)
            && !frames.is_closed()
        {
            crate::log::log(&format!("screen: {e:#}"));
        }
        let _ = child.kill();
        let _ = child.wait();
        let _ = reader.join();
    });
    let (width, height) = started
        .recv()
        .map_err(|_| anyhow!("screen capture stopped"))??;
    Ok(Screen {
        width,
        height,
        frames: received,
    })
}

impl Dispatch<ScreenFrame, ()> for State {
    fn event(
        state: &mut Self,
        _: &ScreenFrame,
        event: frame::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            frame::Event::Buffer {
                format: WEnum::Value(format),
                width,
                height,
                stride,
            } => {
                state.shape = Some(Shape {
                    format,
                    width,
                    height,
                    stride,
                });
            }
            frame::Event::BufferDone => state.announced = true,
            frame::Event::Flags {
                flags: WEnum::Value(flags),
            } => {
                state.upside_down = flags.contains(frame::Flags::YInvert);
            }
            frame::Event::Ready { .. } => state.done = Some(true),
            frame::Event::Failed => state.done = Some(false),
            _ => {}
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
delegate_noop!(State: Manager);
delegate_noop!(State: ignore wl_output::WlOutput);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
