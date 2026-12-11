use std::env;
use std::process::{Command, ExitCode};

use osp_tools::{apply_low_ram_env, find_cargo, repo_root, run_step};

fn main() -> ExitCode {
    let mut debug = false;
    let mut no_build = false;
    let mut jobs: usize = 1;
    let mut bind = String::from("0.0.0.0");
    let mut port: u16 = 32887;
    let mut bots: usize = 10;
    let mut mode = String::from("ctf");
    let mut map = String::from("small");
    let mut extra = Vec::new();
    let mut passthrough = false;

    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        if passthrough {
            extra.push(arg);
            continue;
        }
        match arg.as_str() {
            "--" => passthrough = true,
            "--debug" => debug = true,
            "--no-build" => no_build = true,
            "--jobs" => jobs = args.next().expect("--jobs requires value").parse().expect("invalid --jobs"),
            "--bind" => bind = args.next().expect("--bind requires value"),
            "--port" => port = args.next().expect("--port requires value").parse().expect("invalid --port"),
            "--bots" => bots = args.next().expect("--bots requires value").parse().expect("invalid --bots"),
            "--mode" => mode = args.next().expect("--mode requires value"),
            "--map" => map = args.next().expect("--map requires value"),
            "-h" | "--help" => {
                println!(
                    "Usage: cargo run -p osp-tools --bin server -- [--debug] [--no-build] [--jobs N] [--bind ADDR] [--port PORT] [--bots N] [--mode ctf|tc] [--map small|full] [-- ARGS...]"
                );
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("error: unknown argument: {other}");
                return ExitCode::from(2);
            }
        }
    }

    if !no_build {
        let Ok(cargo) = find_cargo() else {
            return ExitCode::from(1);
        };
        let jobs_str = jobs.to_string();
        let mut build_args = vec![
            "build",
            "--jobs",
            &jobs_str,
            "-p",
            "osp-server",
            "--bin",
            "openspades-server",
        ];
        if !debug {
            build_args.push("--release");
        }
        if let Err(code) = run_step(&cargo, &build_args, jobs) {
            return code;
        }
    }

    let profile = if debug { "debug" } else { "release" };
    let binary = repo_root()
        .join("target")
        .join(profile)
        .join("openspades-server");
    if !binary.is_file() {
        eprintln!(
            "error: {} does not exist (run without --no-build)",
            binary.display()
        );
        return ExitCode::from(1);
    }

    eprintln!("\nOpenSpades RS — standalone server");
    eprintln!("  address: aos://<this-host>:{port}:0.75");
    eprintln!("  bind:    {bind}:{port}");
    eprintln!("  mode:    {} with {bots} bots", mode.to_uppercase());
    eprintln!("  stop with Ctrl-C\n");

    let mut cmd = Command::new(&binary);
    cmd.current_dir(repo_root());
    apply_low_ram_env(&mut cmd, jobs);
    if env::var_os("RUST_BACKTRACE").is_none() {
        cmd.env("RUST_BACKTRACE", "1");
    }
    cmd.args([
        "--bind",
        &bind,
        "--port",
        &port.to_string(),
        "--bots",
        &bots.to_string(),
        "--mode",
        &mode,
        "--map",
        &map,
    ]);
    cmd.args(&extra);

    match cmd.status() {
        Ok(s) => ExitCode::from(s.code().unwrap_or(1) as u8),
        Err(e) => {
            eprintln!("error: failed to launch {}: {e}", binary.display());
            ExitCode::from(1)
        }
    }
}
