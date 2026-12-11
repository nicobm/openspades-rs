use std::env;
use std::process::{Command, ExitCode};

use osp_tools::{find_cargo, has_wayland, repo_root, run_step};

fn main() -> ExitCode {
    let mut debug = false;
    let mut extra = Vec::new();
    let mut passthrough = false;

    for arg in env::args().skip(1) {
        if passthrough {
            extra.push(arg);
            continue;
        }
        match arg.as_str() {
            "--" => passthrough = true,
            "--debug" => debug = true,
            "-h" | "--help" => {
                println!("Usage: cargo run -p osp-tools --bin run-native -- [--debug] [-- ARGS...]");
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("error: unknown argument: {other}");
                return ExitCode::from(2);
            }
        }
    }

    let profile = if debug { "debug" } else { "release" };
    let binary = repo_root().join("target").join(profile).join("openspades");
    if !binary.is_file() {
        eprintln!("building {}...", binary.display());
        let Ok(cargo) = find_cargo() else {
            return ExitCode::from(1);
        };
        let mut build_args = vec!["build", "--jobs", "1", "-p", "openspades"];
        if !debug {
            build_args.push("--release");
        }
        if let Err(code) = run_step(&cargo, &build_args, 1) {
            return code;
        }
    }

    if !has_wayland() {
        eprintln!("error: OpenSpades is Wayland-only; WAYLAND_DISPLAY is not set");
        return ExitCode::from(1);
    }

    match Command::new(&binary).args(&extra).status() {
        Ok(s) => ExitCode::from(s.code().unwrap_or(1) as u8),
        Err(e) => {
            eprintln!("error: failed to launch {}: {e}", binary.display());
            ExitCode::from(1)
        }
    }
}
