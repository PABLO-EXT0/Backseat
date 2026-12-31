//! The one part of Backseat that runs as root. It types a password into the
//! login screen, for one user, and does nothing else.
//!
//! The background part of Backseat (run by that user) connects to a socket,
//! writes the password, closes its side and reads one line: `ok` or why not.
//! Nothing is typed unless the login screen is what the laptop is showing.

mod keys;
mod uinput;

use std::io::{self, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

/// systemd makes this folder for the service and takes it away after.
const SOCKET: &str = "/run/backseat-unlock/sock";
const LONGEST: usize = 256;
/// So many tries in this long, then wait.
const TRIES: usize = 5;
const WINDOW: Duration = Duration::from_secs(600);
const APART: Duration = Duration::from_secs(3);

/// Holds back someone guessing through a phone.
#[derive(Default)]
struct Tries(Vec<Instant>);

impl Tries {
    fn take(&mut self, now: Instant) -> Result<(), &'static str> {
        self.0.retain(|at| now.duration_since(*at) < WINDOW);
        if self
            .0
            .last()
            .is_some_and(|at| now.duration_since(*at) < APART)
        {
            return Err("Wait a few seconds and try again.");
        }
        if self.0.len() >= TRIES {
            return Err("Too many tries. Wait ten minutes, or type it at the laptop.");
        }
        self.0.push(now);
        Ok(())
    }
}

fn strokes(password: &[u8]) -> Result<Vec<(u16, bool)>, &'static str> {
    let text = std::str::from_utf8(password).map_err(|_| "That is not text.")?;
    if text.is_empty() {
        return Err("Type your password first.");
    }
    text.chars()
        .map(|c| keys::of(c).ok_or("Backseat can only type the characters of a US keyboard."))
        .collect()
}

fn loginctl(args: &[&str]) -> Option<String> {
    let out = Command::new("loginctl").args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Whether what the laptop's seat shows is a login screen.
fn at_login_screen(ask: impl Fn(&[&str]) -> Option<String>) -> bool {
    let Some(active) = ask(&["show-seat", "seat0", "--property=ActiveSession", "--value"]) else {
        return false;
    };
    !active.is_empty()
        && ask(&["show-session", &active, "--property=Class", "--value"]).as_deref()
            == Some("greeter")
}

fn answer(stream: &mut UnixStream, user: u32, tries: &mut Tries) -> Result<(), &'static str> {
    let peer = rustix::net::sockopt::socket_peercred(&*stream).map_err(|_| "Not allowed.")?;
    if peer.uid.as_raw() != user {
        return Err("Not allowed.");
    }
    let timeout = Some(Duration::from_secs(5));
    let _ = stream.set_read_timeout(timeout);
    let _ = stream.set_write_timeout(timeout);
    let mut password = Vec::new();
    stream
        .take(LONGEST as u64 + 1)
        .read_to_end(&mut password)
        .map_err(|_| "The password did not arrive.")?;
    if password.len() > LONGEST {
        return Err("That password is too long.");
    }
    let strokes = strokes(&password);
    password.fill(0);
    let strokes = strokes?;
    if !at_login_screen(loginctl) {
        return Err("The login screen is not showing.");
    }
    tries.take(Instant::now())?;
    let mut keyboard = uinput::Keyboard::new().map_err(|_| "Could not make a keyboard.")?;
    // The screen may have changed while the keyboard was made.
    if !at_login_screen(loginctl) {
        return Err("The login screen is not showing.");
    }
    keyboard
        .enter_password(&strokes)
        .map_err(|_| "Could not type the password.")
}

fn serve(user: u32) -> io::Result<()> {
    let _ = std::fs::remove_file(SOCKET);
    let listener = UnixListener::bind(SOCKET)?;
    std::fs::set_permissions(SOCKET, std::fs::Permissions::from_mode(0o600))?;
    std::os::unix::fs::chown(SOCKET, Some(user), None)?;
    let mut tries = Tries::default();
    // One at a time: two typed at once would be neither.
    for stream in listener.incoming() {
        let mut stream = stream?;
        let said = match answer(&mut stream, user, &mut tries) {
            Ok(()) => "ok",
            Err(why) => why,
        };
        // Never the password, only what happened.
        eprintln!("unlock: {said}");
        let _ = writeln!(stream, "{said}");
    }
    Ok(())
}

fn main() -> ExitCode {
    let user = std::env::args().nth(1).and_then(|a| a.parse::<u32>().ok());
    let Some(user) = user.filter(|u| *u != 0) else {
        eprintln!("usage: backseat-unlock <user id>");
        return ExitCode::FAILURE;
    };
    match serve(user) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_only_at_a_login_screen() {
        let shows = |class: &'static str| {
            move |args: &[&str]| Some(if args[0] == "show-seat" { "c1" } else { class }.to_string())
        };
        assert!(at_login_screen(shows("greeter")));
        assert!(!at_login_screen(shows("user")));
        assert!(!at_login_screen(|_: &[&str]| Some(String::new())));
        assert!(!at_login_screen(|_: &[&str]| None));
    }

    #[test]
    fn holds_back_guessing() {
        let mut tries = Tries::default();
        let start = Instant::now();
        assert!(tries.take(start).is_ok());
        assert!(tries.take(start + Duration::from_secs(1)).is_err());
        for n in 1..5 {
            assert!(tries.take(start + Duration::from_secs(4 * n)).is_ok());
        }
        assert!(tries.take(start + Duration::from_secs(60)).is_err());
        assert!(tries.take(start + Duration::from_secs(700)).is_ok());
    }

    #[test]
    fn refuses_what_it_cannot_type() {
        assert_eq!(strokes(b"aB").unwrap(), [(30, false), (48, true)]);
        assert!(strokes(b"").is_err());
        assert!(strokes("pässword".as_bytes()).is_err());
        assert!(strokes(b"two\nlines").is_err());
    }
}
