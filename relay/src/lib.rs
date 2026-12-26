//! A small relay between a laptop and its phone: it checks that both know the
//! key, then pipes bytes. The bytes are Backseat's own TLS, which it cannot read.

mod server;
pub mod wire;

pub use server::{Limits, listen, serve};
