//! The laptop's clipboard, through the wlroots data control protocol. It tells
//! us when something is copied, whichever window has the focus.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::sync::{Arc, Mutex};
use std::thread;

use anyhow::{Context, Result};
use tokio::sync::broadcast;
use wayland_client::backend::ObjectId;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, delegate_noop, event_created_child,
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{self as device, ZwlrDataControlDeviceV1 as Device},
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1 as Manager,
    zwlr_data_control_offer_v1::{self as offer, ZwlrDataControlOfferV1 as Offer},
    zwlr_data_control_source_v1::{self as source, ZwlrDataControlSourceV1 as Source},
};

use crate::proto::MAX_TEXT;

const TEXT: [&str; 3] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];
/// Password managers mark what must not be passed on.
const SECRET: &str = "x-kde-passwordManagerHint";

struct State {
    offers: HashMap<ObjectId, Vec<String>>,
    copied: broadcast::Sender<String>,
    /// What the phone last set, so it is not sent back to it.
    ours: Arc<Mutex<Option<String>>>,
}

pub struct Clipboard {
    connection: Connection,
    qh: QueueHandle<State>,
    manager: Manager,
    device: Device,
    ours: Arc<Mutex<Option<String>>>,
    copied: broadcast::Sender<String>,
}

impl Clipboard {
    pub fn start() -> Result<Self> {
        let connection = Connection::connect_to_env().context("no Wayland desktop")?;
        let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
        let qh = queue.handle();
        let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=7, ()).context("no seat")?;
        let manager: Manager = globals
            .bind(&qh, 1..=2, ())
            .context("this desktop has no clipboard control")?;
        let device = manager.get_data_device(&seat, &qh, ());
        let copied = broadcast::Sender::new(4);
        let ours = Arc::new(Mutex::new(None));
        let mut state = State {
            offers: HashMap::new(),
            copied: copied.clone(),
            ours: ours.clone(),
        };
        // What was on the clipboard before is read now and reaches nobody.
        queue.roundtrip(&mut state)?;
        thread::spawn(move || while queue.blocking_dispatch(&mut state).is_ok() {});
        Ok(Self {
            connection,
            qh,
            manager,
            device,
            ours,
            copied,
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<String> {
        self.copied.subscribe()
    }

    pub fn set(&self, text: String) -> Result<()> {
        let source = self
            .manager
            .create_data_source(&self.qh, Arc::<str>::from(text.as_str()));
        for mime in TEXT {
            source.offer(mime.into());
        }
        *self.ours.lock().unwrap() = Some(text);
        self.device.set_selection(Some(&source));
        self.connection.flush()?;
        Ok(())
    }
}

fn read_text(pipe: impl Read) -> Option<String> {
    let mut data = Vec::new();
    pipe.take(MAX_TEXT as u64 + 1).read_to_end(&mut data).ok()?;
    (data.len() <= MAX_TEXT)
        .then(|| String::from_utf8(data).ok())
        .flatten()
}

impl Dispatch<Device, ()> for State {
    fn event(
        state: &mut Self,
        _: &Device,
        event: device::Event,
        _: &(),
        connection: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            device::Event::DataOffer { id } => {
                state.offers.insert(id.id(), Vec::new());
            }
            device::Event::Selection { id: Some(offer) } => {
                let mimes = state.offers.remove(&offer.id()).unwrap_or_default();
                let mime = TEXT.iter().find(|m| mimes.iter().any(|have| have == *m));
                if let Some(mime) = mime
                    && !mimes.iter().any(|m| m == SECRET)
                    && let Ok((reader, writer)) = std::io::pipe()
                {
                    offer.receive((*mime).into(), OwnedFd::from(writer).as_fd());
                    let _ = connection.flush();
                    let (copied, ours) = (state.copied.clone(), state.ours.clone());
                    thread::spawn(move || {
                        let Some(text) = read_text(reader) else {
                            return;
                        };
                        let mut ours = ours.lock().unwrap();
                        if ours.as_deref() != Some(text.as_str()) {
                            *ours = None;
                            let _ = copied.send(text);
                        }
                    });
                }
                offer.destroy();
            }
            // The middle-click selection is not the clipboard.
            device::Event::PrimarySelection { id: Some(offer) } => {
                state.offers.remove(&offer.id());
                offer.destroy();
            }
            _ => {}
        }
    }

    event_created_child!(State, Device, [
        device::EVT_DATA_OFFER_OPCODE => (Offer, ()),
    ]);
}

impl Dispatch<Offer, ()> for State {
    fn event(
        state: &mut Self,
        offer: &Offer,
        event: offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let offer::Event::Offer { mime_type } = event
            && let Some(mimes) = state.offers.get_mut(&offer.id())
        {
            mimes.push(mime_type);
        }
    }
}

impl Dispatch<Source, Arc<str>> for State {
    fn event(
        _: &mut Self,
        source: &Source,
        event: source::Event,
        text: &Arc<str>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            source::Event::Send { fd, .. } => {
                let text = text.clone();
                thread::spawn(move || {
                    let _ = std::fs::File::from(fd).write_all(text.as_bytes());
                });
            }
            source::Event::Cancelled => source.destroy(),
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
delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: Manager);
