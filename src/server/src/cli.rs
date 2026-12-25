//! Shared CLI entry point for running the standalone Ace of Spades 0.75 server.
//!
//! Used by both `openspades-server` and `openspades --server` so the Flatpak
//! can launch a dedicated server directly from the same entrypoint:
//!
//! ```text
//! flatpak run io.github.nicobm.OpenSpadesRs --server
//! ```

use std::net::{Ipv4Addr, SocketAddr};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use osp_client::{GameMap, GameModeType};

use crate::NetworkServer;

pub const DEFAULT_PORT: u16 = 32887;
pub const DEFAULT_BOTS: usize = 10;

/// Parsed command-line options for the standalone server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerOptions {
    pub bind: Ipv4Addr,
    pub port: u16,
    pub bots: usize,
    pub mode: GameModeType,
    pub full_map: bool,
}

impl Default for ServerOptions {
    fn default() -> Self {
        Self {
            bind: Ipv4Addr::UNSPECIFIED,
            port: DEFAULT_PORT,
            bots: DEFAULT_BOTS,
            mode: GameModeType::Ctf,
            full_map: false,
        }
    }
}

/// Formats usage help for the server CLI.
pub fn usage(program: &str) -> String {
    format!(
        "Usage: {program} [OPTIONS]\n\n\
         OpenSpades RS — Ace of Spades 0.75 server (ENet/UDP)\n\n\
         Options:\n  \
         -h, --help          Show this help and exit\n  \
         --port <u16>        UDP port to listen on (default {DEFAULT_PORT})\n  \
         --bind <ip>         IPv4 address to bind (default 0.0.0.0)\n  \
         --bots <n>          Number of bots (default {DEFAULT_BOTS})\n  \
         --mode ctf|tc       Game mode (default ctf)\n  \
         --map small|full    Procedural map size (default small)"
    )
}

/// Parses server CLI arguments (excluding the program name and `--server`).
///
/// Returns `Ok(None)` when `-h` / `--help` was requested.
pub fn parse_options(args: &[String]) -> Result<Option<ServerOptions>, String> {
    let mut options = ServerOptions::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--port" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or_else(|| "--port requires a value".to_owned())?;
                options.port = value
                    .parse()
                    .map_err(|_| format!("invalid port: {value}"))?;
            }
            "--bind" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or_else(|| "--bind requires a value".to_owned())?;
                options.bind = value
                    .parse()
                    .map_err(|_| format!("invalid bind address: {value}"))?;
            }
            "--bots" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or_else(|| "--bots requires a value".to_owned())?;
                options.bots = value
                    .parse()
                    .map_err(|_| format!("invalid bot count: {value}"))?;
            }
            "--mode" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or_else(|| "--mode requires a value".to_owned())?;
                options.mode = match value.as_str() {
                    "ctf" => GameModeType::Ctf,
                    "tc" => GameModeType::Tc,
                    other => return Err(format!("invalid mode: {other} (expected ctf or tc)")),
                };
            }
            "--map" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or_else(|| "--map requires a value".to_owned())?;
                match value.as_str() {
                    "small" => options.full_map = false,
                    "full" => options.full_map = true,
                    other => {
                        return Err(format!("invalid map: {other} (expected small or full)"));
                    }
                }
            }
            "--help" | "-h" => return Ok(None),
            other => return Err(format!("unknown argument: {other}")),
        }
        i += 1;
    }
    Ok(Some(options))
}

/// Formats the startup banner printed to stdout once the socket is bound.
pub fn format_banner(local: SocketAddr, options: &ServerOptions) -> String {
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
    let map = if options.full_map {
        "full (512x512 procedural world)"
    } else {
        "small (64x64 procedural island)"
    };

    let mut out = String::new();
    out.push_str("OpenSpades RS server\n");
    out.push_str(&format!(
        "  listening: {}:{} (UDP)\n",
        local.ip(),
        local.port()
    ));
    out.push_str(&format!(
        "  connect:   aos://{display_host}:{}:0.75\n",
        local.port()
    ));
    if local.ip().is_unspecified() {
        out.push_str(&format!(
            "  remote:    aos://<YOUR_IP>:{}:0.75 (forward UDP port {} if needed)\n",
            local.port(),
            local.port()
        ));
    }
    out.push_str(&format!("  mode:      {mode}\n"));
    out.push_str(&format!("  map:       {map}\n"));
    out.push_str(&format!("  bots:      {}\n", options.bots));
    out.push_str("  protocol:  Ace of Spades 0.75 (ENet/UDP)\n");
    out.push_str("  stop:      press Ctrl-C\n");
    out
}

/// Runs the standalone server loop until interrupted.
pub fn run_from_args(program: &str, args: &[String]) -> ExitCode {
    let options = match parse_options(args) {
        Ok(Some(options)) => options,
        Ok(None) => {
            println!("{}", usage(program));
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("{program}: {message}");
            eprintln!("Try '{program} --help' for more information.");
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

    println!("{}", format_banner(local, &options));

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

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| (*v).to_owned()).collect()
    }

    #[test]
    fn defaults_match_expected_values() {
        let opts = parse_options(&[]).unwrap().unwrap();
        assert_eq!(opts, ServerOptions::default());
        assert_eq!(opts.port, DEFAULT_PORT);
        assert_eq!(opts.bind, Ipv4Addr::UNSPECIFIED);
        assert_eq!(opts.bots, DEFAULT_BOTS);
        assert_eq!(opts.mode, GameModeType::Ctf);
        assert!(!opts.full_map);
    }

    #[test]
    fn parses_all_options() {
        let opts = parse_options(&args(&[
            "--port",
            "33000",
            "--bind",
            "127.0.0.1",
            "--bots",
            "4",
            "--mode",
            "tc",
            "--map",
            "full",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(opts.port, 33000);
        assert_eq!(opts.bind, Ipv4Addr::LOCALHOST);
        assert_eq!(opts.bots, 4);
        assert_eq!(opts.mode, GameModeType::Tc);
        assert!(opts.full_map);
    }

    #[test]
    fn help_returns_none() {
        assert_eq!(parse_options(&args(&["--help"])).unwrap(), None);
        assert_eq!(parse_options(&args(&["-h"])).unwrap(), None);
    }

    #[test]
    fn rejects_invalid_arguments() {
        assert!(parse_options(&args(&["--bogus"])).is_err());
        assert!(parse_options(&args(&["--port", "nope"])).is_err());
        assert!(parse_options(&args(&["--mode", "dm"])).is_err());
        assert!(parse_options(&args(&["--map", "huge"])).is_err());
    }

    #[test]
    fn banner_includes_port_and_connect_address() {
        let opts = ServerOptions::default();
        let addr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, 32887));
        let banner = format_banner(addr, &opts);
        assert!(banner.contains("listening: 0.0.0.0:32887 (UDP)"));
        assert!(banner.contains("aos://127.0.0.1:32887:0.75"));
        assert!(banner.contains("aos://<YOUR_IP>:32887:0.75"));
        assert!(banner.contains("mode:      ctf"));
    }

    #[test]
    fn banner_omits_remote_hint_for_loopback_bind() {
        let opts = ServerOptions {
            bind: Ipv4Addr::LOCALHOST,
            ..ServerOptions::default()
        };
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, 32887));
        let banner = format_banner(addr, &opts);
        assert!(banner.contains("listening: 127.0.0.1:32887 (UDP)"));
        assert!(!banner.contains("<YOUR_IP>"));
    }
}
