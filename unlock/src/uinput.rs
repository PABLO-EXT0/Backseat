//! A keyboard the kernel makes for us, so the login screen is typed into as if
//! someone sat at the laptop.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::thread::sleep;
use std::time::Duration;

use rustix::ioctl;

use crate::keys;

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
/// `_IOW('U', 100, int)`, `_IOW('U', 101, int)`, `_IO('U', 1)`, `_IO('U', 2)`.
const UI_SET_EVBIT: ioctl::Opcode = ioctl::opcode::write::<i32>(b'U', 100);
const UI_SET_KEYBIT: ioctl::Opcode = ioctl::opcode::write::<i32>(b'U', 101);
const UI_DEV_CREATE: ioctl::Opcode = ioctl::opcode::none(b'U', 1);
const UI_DEV_DESTROY: ioctl::Opcode = ioctl::opcode::none(b'U', 2);

pub struct Keyboard(File);

impl Keyboard {
    pub fn new() -> io::Result<Self> {
        let file = OpenOptions::new().write(true).open("/dev/uinput")?;
        // SAFETY: these take a number by value, as the kernel's header says.
        unsafe {
            set(&file, UI_SET_EVBIT, EV_KEY)?;
            for code in 1..=57 {
                set(&file, UI_SET_KEYBIT, code)?;
            }
        }
        // struct uinput_user_dev: a name of 80 bytes, the id, then zeroes.
        let mut device = [0u8; 80 + 8 + 4 + 4 * 4 * 64];
        device[..15].copy_from_slice(b"Backseat unlock");
        device[80..82].copy_from_slice(&6u16.to_ne_bytes()); // BUS_VIRTUAL
        (&file).write_all(&device)?;
        // SAFETY: no argument.
        unsafe { ioctl::ioctl(&file, ioctl::NoArg::<UI_DEV_CREATE>::new())? };
        // The login screen takes a moment to notice a new keyboard.
        sleep(Duration::from_millis(1000));
        Ok(Self(file))
    }

    fn event(&mut self, kind: u16, code: u16, value: i32) -> io::Result<()> {
        // struct input_event: two longs of time (filled in by the kernel), then these.
        let mut event = [0u8; size_of::<usize>() * 2 + 8];
        let at = size_of::<usize>() * 2;
        event[at..at + 2].copy_from_slice(&kind.to_ne_bytes());
        event[at + 2..at + 4].copy_from_slice(&code.to_ne_bytes());
        event[at + 4..].copy_from_slice(&value.to_ne_bytes());
        self.0.write_all(&event)
    }

    fn key(&mut self, code: u16, down: bool) -> io::Result<()> {
        self.event(EV_KEY, code, i32::from(down))?;
        self.event(EV_SYN, 0, 0)?;
        sleep(Duration::from_millis(8));
        Ok(())
    }

    fn tap(&mut self, code: u16, with: Option<u16>) -> io::Result<()> {
        if let Some(held) = with {
            self.key(held, true)?;
        }
        self.key(code, true)?;
        self.key(code, false)?;
        if let Some(held) = with {
            self.key(held, false)?;
        }
        Ok(())
    }

    /// Empties the password box, types into it and presses Enter.
    pub fn enter_password(&mut self, strokes: &[(u16, bool)]) -> io::Result<()> {
        self.tap(keys::A, Some(keys::CTRL))?;
        self.tap(keys::BACKSPACE, None)?;
        for &(code, shift) in strokes {
            self.tap(code, shift.then_some(keys::SHIFT))?;
        }
        self.tap(keys::ENTER, None)
    }
}

/// # Safety
/// `OPCODE` must be one that takes an integer by value.
unsafe fn set(file: &File, opcode: ioctl::Opcode, value: u16) -> io::Result<()> {
    struct Value(ioctl::Opcode, usize);
    // SAFETY: the kernel only reads the number, and writes nothing back.
    unsafe impl ioctl::Ioctl for Value {
        type Output = ();
        const IS_MUTATING: bool = false;
        fn opcode(&self) -> ioctl::Opcode {
            self.0
        }
        fn as_ptr(&mut self) -> *mut core::ffi::c_void {
            self.1 as *mut core::ffi::c_void
        }
        unsafe fn output_from_ptr(
            _: ioctl::IoctlOutput,
            _: *mut core::ffi::c_void,
        ) -> rustix::io::Result<()> {
            Ok(())
        }
    }
    // SAFETY: the caller's promise.
    unsafe { ioctl::ioctl(file, Value(opcode, value.into()))? };
    Ok(())
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        sleep(Duration::from_millis(500));
        // SAFETY: no argument.
        let _ = unsafe { ioctl::ioctl(&self.0, ioctl::NoArg::<UI_DEV_DESTROY>::new()) };
    }
}
