//! `backseat-relay --port N --key-file PATH`. The key file holds the 64 hex
//! characters of the laptop's relay key.

use std::net::{Ipv4Addr, Ipv6Addr};
use std::process::ExitCode;

use backseat_relay::{Limits, listen, serve, wire};

const USAGE: &str = "usage: backseat-relay --key-file PATH [--port N]";

fn arguments(mut given: impl Iterator<Item = String>) -> Option<(u16, String)> {
    let (mut port, mut file) = (wire::DEFAULT_PORT, None);
    while let Some(name) = given.next() {
        match name.as_str() {
            "--port" => port = given.next()?.parse().ok()?,
            "--key-file" => file = Some(given.next()?),
            _ => return None,
        }
    }
    Some((port, file?))
}

fn run() -> Result<(), String> {
    let (port, file) = arguments(std::env::args().skip(1)).ok_or(USAGE)?;
    let text = std::fs::read_to_string(&file).map_err(|e| format!("cannot read {file}: {e}"))?;
    // The text itself is never printed: it is the key.
    let key = wire::parse_key(text.trim()).ok_or("the key file must hold 64 hex characters")?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async {
        // IPv6 takes IPv4 too on Linux; a server without it gets IPv4 alone.
        let listener = listen((Ipv6Addr::UNSPECIFIED, port).into())
            .or_else(|_| listen((Ipv4Addr::UNSPECIFIED, port).into()))
            .map_err(|e| format!("cannot listen on port {port}: {e}"))?;
        eprintln!("listening on port {port}");
        serve(listener, key, Limits::default()).await;
        Ok(())
    })
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
