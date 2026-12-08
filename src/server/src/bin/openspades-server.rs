//! `openspades-server`: standalone Ace of Spades 0.75 server.
//!
//! ```text
//! openspades-server --port 32887 --bind 0.0.0.0 --bots 10 --mode ctf
//! ```
//!
//! The server speaks ENet/UDP and the piqueserver-compatible 0.75 protocol, so
//! both the Rust client (`osp_net::NetClient`) and stock OpenSpades clients can
//! connect with an `aos://HOST:PORT:0.75` address.

use std::net::Ipv4Addr;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use osp_client::{GameMap, GameModeType};
use osp_server::NetworkServer;

const DEFAULT_PORT: u16 = 32887;
const DEFAULT_BOTS: usize = 10;

struct Options {
    bind: Ipv4Addr,
    port: u16,
    bots: usize,
    mode: GameModeType,
    full_map: bool,
}

fn usage(program: &str) -> String {
    format!(
        "usage: {program} [--port <u16>] [--bind <ip>] [--bots <n>] [--mode ctf|tc] [--map small|full]\n\
         \n\
         defaults: --port {DEFAULT_PORT} --bind 0.0.0.0 --bots {DEFAULT_BOTS} --mode ctf --map small"
    )
}

fn parse_options() -> Result<Options, String> {
    let mut options = Options {
        bind: Ipv4Addr::UNSPECIFIED,
        port: DEFAULT_PORT,
        bots: DEFAULT_BOTS,
        mode: GameModeType::Ctf,
        full_map: false,
    };
    let mut arguments = std::env::args();
    let program = arguments
        .next()
        .unwrap_or_else(|| "openspades-server".to_owned());
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--port" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--port requires a value".to_owned())?;
                options.port = value
                    .parse()
                    .map_err(|_| format!("invalid port: {value}"))?;
            }
            "--bind" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--bind requires a value".to_owned())?;
                options.bind = value
                    .parse()
                    .map_err(|_| format!("invalid bind address: {value}"))?;
            }
            "--bots" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--bots requires a value".to_owned())?;
                options.bots = value
                    .parse()
                    .map_err(|_| format!("invalid bot count: {value}"))?;
            }
            "--mode" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--mode requires a value".to_owned())?;
                options.mode = match value.as_str() {
                    "ctf" => GameModeType::Ctf,
                    "tc" => GameModeType::Tc,
                    other => return Err(format!("invalid mode: {other} (expected ctf or tc)")),
                };
            }
            "--map" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--map requires a value".to_owned())?;
                match value.as_str() {
                    "small" => options.full_map = false,
                    "full" => options.full_map = true,
                    other => {
                        return Err(format!(
                            "invalid map: {other} (expected small or full)"
                        ));
                    }
                }
            }
            "--help" | "-h" => {
                return Err(usage(&program));
            }
            other => return Err(format!("unknown argument: {other}\n\n{}", usage(&program))),
        }
    }
    Ok(options)
}

fn main() -> ExitCode {
    let options = match parse_options() {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };

    let map = if options.full_map {
        GameMap::procedural()
    } else {
        GameMap::procedural_small()
    };
    let mut server = match NetworkServer::bind_with_map(
        (options.bind, options.port),
        map,
        options.mode,
        options.bots,
    ) {
        Ok(server) => server,
        Err(error) => {
            eprintln!("failed to bind {}:{}: {error}", options.bind, options.port);
            return ExitCode::from(1);
        }
    };

    let local = match server.local_addr() {
        Ok(address) => address,
        Err(error) => {
            eprintln!("failed to read the bound address: {error}");
            return ExitCode::from(1);
        }
    };
    let display_host = if local.ip().is_unspecified() {
        Ipv4Addr::LOCALHOST.to_string()
    } else {
        local.ip().to_string()
    };
    let mode = if options.mode == GameModeType::Ctf {
        "ctf"
    } else {
        "tc"
    };

    println!("OpenSpades RS server");
    println!("  address: aos://{display_host}:{}:0.75", local.port());
    println!("  bound:   {}:{}", local.ip(), local.port());
    println!("  mode:    {mode}");
    println!("  bots:    {}", options.bots);
    println!("  protocol: Ace of Spades 0.75 (ENet/UDP)");
    println!("  press Ctrl-C to stop");
    println!();

    // 16 ms tick loop with a status line every five seconds.
    let mut last_report = Instant::now();
    loop {
        if let Err(error) = server.step() {
            eprintln!("[server] step failed: {error}");
        }
        if last_report.elapsed() >= Duration::from_secs(5) {
            last_report = Instant::now();
            let status = server.status();
            println!(
                "[status] peers={} joined={} players={} bots={} tick={} mode={}",
                status.peers,
                status.joined,
                status.players,
                status.bots,
                status.tick,
                status.mode.name()
            );
        }
        std::thread::sleep(Duration::from_millis(16));
    }
}
