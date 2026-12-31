//! The laptop app. Opened normally it is the window, and sets itself up to run
//! in the background. With `--service` it is that background part.

mod away;
mod login;
mod setup;
mod tray;
mod underpass;
mod unlock;
mod update;
mod window;

use std::process::ExitCode;

use phone_remote_host::{local, service};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("--service") => service::run(VERSION, login::open_window, || {
            setup::Places::here().forget()
        }),
        // For an installer such as Orbit: set up without showing a window.
        Some("--setup") => setup::Places::here().install(VERSION),
        Some("pair" | "list" | "status" | "remove") => ask(&args.join(" ")),
        // Starts with the window out of sight.
        Some("--tray") => {
            window::run(window::Start::Tray);
            Ok(())
        }
        // What the background part asks for when you log in.
        Some("--login") => {
            window::run(window::Start::Login);
            Ok(())
        }
        _ => {
            window::run(window::Start::Open);
            Ok(())
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e:#}");
            ExitCode::FAILURE
        }
    }
}

/// Sends one command to the background part.
fn ask(command: &str) -> anyhow::Result<()> {
    println!("{}", reply(command)?);
    Ok(())
}

fn reply(command: &str) -> anyhow::Result<String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(local::ask(&service::socket()?, command))
}
