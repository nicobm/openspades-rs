#![forbid(unsafe_code)]

//! `openspades-server`: standalone Ace of Spades 0.75 server.
//!
//! ```text
//! openspades-server --port 32887 --bind 0.0.0.0 --bots 10 --mode ctf
//! ```
//!
//! The server speaks ENet/UDP and the piqueserver-compatible 0.75 protocol, so
//! both the Rust client (`osp_net::NetClient`) and stock OpenSpades clients can
//! connect with an `aos://HOST:PORT:0.75` address.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let program = args
        .first()
        .cloned()
        .unwrap_or_else(|| "openspades-server".to_owned());
    osp_server::cli::run_from_args(&program, &args[1..])
}
