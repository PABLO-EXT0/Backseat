//! The pointer and keyboard, through the wlroots virtual input protocols
//! (Hyprland and Sway have them). One [`Devices`] per phone connection.

use std::collections::HashSet;
use std::io::{Seek, Write};
use std::os::fd::AsFd;
use std::time::Instant;

use anyhow::{Context, Result};
use wayland_client::globals::{GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_output, wl_pointer, wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 as KeyboardManager,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1 as Keyboard,
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1 as PointerManager,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1 as Pointer,
};

use crate::desktop::Input;
use crate::keymap::{self, Keymap};
use crate::proto::{Button, MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_SUPER};

/// Positions on the screen are sent as parts of this.
const EXTENT: u32 = 65535;
const PIXELS_PER_NOTCH: f64 = 15.0;

struct State;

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
delegate_noop!(State: ignore wl_output::WlOutput);
delegate_noop!(State: KeyboardManager);
delegate_noop!(State: Keyboard);
delegate_noop!(State: PointerManager);
delegate_noop!(State: Pointer);

pub struct Devices {
    connection: Connection,
    queue: EventQueue<State>,
    keyboard: Keyboard,
    pointer: Pointer,
    map: Keymap,
    held_keys: HashSet<u32>,
    held_buttons: HashSet<u32>,
    /// Modifiers the phone is holding down.
    holding: u8,
    started: Instant,
}

fn bind<I>(
    globals: &GlobalList,
    qh: &QueueHandle<State>,
    versions: std::ops::RangeInclusive<u32>,
) -> Result<I>
where
    I: Proxy + 'static,
    State: Dispatch<I, ()>,
{
    globals
        .bind(qh, versions, ())
        .with_context(|| format!("this desktop has no {}", I::interface().name))
}

impl Devices {
    pub fn new() -> Result<Self> {
        let connection = Connection::connect_to_env().context("no Wayland desktop")?;
        let (globals, queue) = registry_queue_init::<State>(&connection)?;
        let qh = queue.handle();
        let seat: wl_seat::WlSeat = bind(&globals, &qh, 1..=7)?;
        // The first screen: the one that is captured too.
        let output: wl_output::WlOutput = bind(&globals, &qh, 1..=4)?;
        let keyboards: KeyboardManager = bind(&globals, &qh, 1..=1)?;
        let pointers: PointerManager = bind(&globals, &qh, 2..=2)?;
        let keyboard = keyboards.create_virtual_keyboard(&seat, &qh, ());
        let pointer =
            pointers.create_virtual_pointer_with_output(Some(&seat), Some(&output), &qh, ());
        let mut devices = Self {
            connection,
            queue,
            keyboard,
            pointer,
            map: Keymap::default(),
            held_keys: HashSet::new(),
            held_buttons: HashSet::new(),
            holding: 0,
            started: Instant::now(),
        };
        devices.send_layout()?;
        devices.sync()?;
        Ok(devices)
    }

    fn sync(&mut self) -> Result<()> {
        self.queue.roundtrip(&mut State)?;
        Ok(())
    }

    fn flush(&self) -> Result<()> {
        self.connection.flush()?;
        Ok(())
    }

    fn now(&self) -> u32 {
        self.started.elapsed().as_millis() as u32
    }

    fn send_layout(&mut self) -> Result<()> {
        let mut text = self.map.xkb().into_bytes();
        text.push(0);
        let mut file: std::fs::File = memfd::MemfdOptions::default().create("keymap")?.into_file();
        file.write_all(&text)?;
        file.rewind()?;
        let format = u32::from(wl_seat_keymap_xkb());
        self.keyboard
            .keymap(format, file.as_fd(), text.len() as u32);
        self.flush()
    }

    fn raw_key(&mut self, code: u32, down: bool) {
        self.keyboard.key(self.now(), code, u32::from(down));
        if down {
            self.held_keys.insert(code);
        } else {
            self.held_keys.remove(&code);
        }
    }

    fn set_mods(&self, mods: u8) {
        // XKB's own bit numbers: Shift, Control, Mod1 (Alt), Mod4 (Super).
        let mask = [(MOD_SHIFT, 1), (MOD_CTRL, 4), (MOD_ALT, 8), (MOD_SUPER, 64)]
            .iter()
            .filter(|(bit, _)| mods & bit != 0)
            .fold(0, |mask, (_, xkb)| mask | xkb);
        self.keyboard.modifiers(mask, 0, 0, 0);
    }

    /// Presses or releases modifier keys until exactly `mods` are down.
    fn set_held(&mut self, mods: u8) {
        let keys = [
            (MOD_SUPER, keymap::SUPER),
            (MOD_CTRL, keymap::CTRL),
            (MOD_ALT, keymap::ALT),
            (MOD_SHIFT, keymap::SHIFT),
        ];
        for (bit, key) in keys {
            let down = mods & bit != 0;
            if down != self.held_keys.contains(&key) {
                self.raw_key(key, down);
                let now = keys
                    .iter()
                    .filter(|(_, key)| self.held_keys.contains(key))
                    .fold(0, |all, (bit, _)| all | bit);
                self.set_mods(now);
            }
        }
    }

    /// Presses and releases one key with these modifiers, and any held ones.
    fn stroke(&mut self, code: u32, mods: u8) {
        self.set_held(self.holding | mods);
        self.raw_key(code, true);
        self.raw_key(code, false);
        self.set_held(self.holding);
    }

    fn character(&mut self, c: char, mods: u8) -> Result<()> {
        let Some(stroke) = self.map.character(c) else {
            return Ok(());
        };
        if stroke.new_layout {
            self.send_layout()?;
        }
        let shift = if stroke.shift { MOD_SHIFT } else { 0 };
        self.stroke(stroke.code, mods | shift);
        Ok(())
    }
}

fn wl_seat_keymap_xkb() -> u8 {
    wayland_client::protocol::wl_keyboard::KeymapFormat::XkbV1 as u8
}

impl Input for Devices {
    fn point(&mut self, x: f64, y: f64) -> Result<()> {
        let at = |v: f64| (v.clamp(0.0, 1.0) * f64::from(EXTENT)) as u32;
        self.pointer
            .motion_absolute(self.now(), at(x), at(y), EXTENT, EXTENT);
        self.pointer.frame();
        self.flush()
    }

    fn move_by(&mut self, dx: f64, dy: f64) -> Result<()> {
        self.pointer.motion(self.now(), dx, dy);
        self.pointer.frame();
        self.flush()
    }

    fn button(&mut self, button: Button, down: bool) -> Result<()> {
        // Linux's button codes.
        let code = match button {
            Button::Left => 0x110,
            Button::Right => 0x111,
            Button::Middle => 0x112,
        };
        let state = if down {
            self.held_buttons.insert(code);
            wl_pointer::ButtonState::Pressed
        } else {
            self.held_buttons.remove(&code);
            wl_pointer::ButtonState::Released
        };
        self.pointer.button(self.now(), code, state);
        self.pointer.frame();
        self.flush()
    }

    fn scroll(&mut self, dx: f64, dy: f64) -> Result<()> {
        let time = self.now();
        self.pointer.axis_source(wl_pointer::AxisSource::Wheel);
        for (notches, axis) in [
            (dy, wl_pointer::Axis::VerticalScroll),
            (dx, wl_pointer::Axis::HorizontalScroll),
        ] {
            if notches == 0.0 {
                continue;
            }
            let pixels = notches * PIXELS_PER_NOTCH;
            if notches.fract() == 0.0 {
                self.pointer
                    .axis_discrete(time, axis, pixels, notches as i32);
            } else {
                self.pointer.axis(time, axis, pixels);
            }
        }
        self.pointer.frame();
        self.flush()
    }

    fn text(&mut self, text: &str) -> Result<()> {
        for (i, c) in text.chars().enumerate() {
            self.character(c, 0)?;
            // Long text waits for the compositor now and then.
            if i % 32 == 31 {
                self.sync()?;
            }
        }
        self.flush()
    }

    fn key(&mut self, key: &str, mods: u8) -> Result<()> {
        if let Some(code) = Keymap::named(key) {
            self.stroke(code, mods);
        } else {
            let mut chars = key.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => self.character(c, mods)?,
                _ => anyhow::bail!("unknown key"),
            }
        }
        self.flush()
    }

    fn hold(&mut self, mods: u8) -> Result<()> {
        self.holding = mods & (MOD_SHIFT | MOD_CTRL | MOD_ALT | MOD_SUPER);
        self.set_held(self.holding);
        self.flush()
    }

    fn release(&mut self) {
        self.holding = 0;
        for code in self.held_buttons.clone() {
            self.pointer
                .button(self.now(), code, wl_pointer::ButtonState::Released);
            self.pointer.frame();
        }
        self.held_buttons.clear();
        for code in self.held_keys.clone() {
            self.raw_key(code, false);
        }
        self.set_mods(0);
        let _ = self.sync();
    }
}

impl Drop for Devices {
    fn drop(&mut self) {
        self.pointer.destroy();
        self.keyboard.destroy();
        let _ = self.connection.flush();
    }
}
