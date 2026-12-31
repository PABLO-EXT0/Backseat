//! The server without the window, for working on it.
//! `phone-remote-host pair|list|status|remove <fingerprint>` talks to the running
//! one; in a terminal the same words can be typed into it.

use anyhow::Result;
use phone_remote_host::{local, service};

fn main() -> Result<()> {
    let command: Vec<String> = std::env::args().skip(1).collect();
    if command.is_empty() {
        return service::run(env!("CARGO_PKG_VERSION"), || {}, || {});
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let socket = service::socket()?;
    println!(
        "{}",
        runtime.block_on(local::ask(&socket, &command.join(" ")))?
    );
    Ok(())
}
