use std::env;
use std::process::{Command, ExitCode};

use osp_tools::{apply_low_ram_env, find_cargo, has_wayland, repo_root, run_step};

fn main() -> ExitCode {
    let mut debug = false;
    let mut no_build = false;
    let mut clean = false;
    let mut jobs: usize = 1;
    let mut bots: usize = 10;
    let mut connect: Option<String> = None;
    let mut extra: Vec<String> = Vec::new();

    let mut args = env::args().skip(1);
    let mut passthrough = false;
    while let Some(arg) = args.next() {
        if passthrough {
            extra.push(arg);
            continue;
        }
        match arg.as_str() {
            "--" => passthrough = true,
            "--debug" => debug = true,
            "--no-build" => no_build = true,
            "--clean" => clean = true,
            "--jobs" => {
                let v = args.next().expect("--jobs requires a value");
                jobs = v.parse().expect("invalid --jobs");
            }
            "--bots" => {
                let v = args.next().expect("--bots requires a value");
                bots = v.parse().expect("invalid --bots");
            }
            "--connect" => {
                connect = Some(args.next().expect("--connect requires a URL"));
            }
            "-h" | "--help" => {
                println!(
                    "Usage: cargo run -p osp-tools --bin playtest -- [--debug] [--no-build] [--clean] [--jobs N] [--bots N] [--connect AOS_URL] [-- ARGS...]"
                );
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("error: unknown argument: {other}");
                return ExitCode::from(2);
            }
        }
    }

    if extra.iter().any(|a| a == "--headless") {
        eprintln!("error: playtest is the windowed tester; do not pass --headless");
        return ExitCode::from(2);
    }
    if !has_wayland() {
        eprintln!("error: OpenSpades is Wayland-only; WAYLAND_DISPLAY is not set");
        return ExitCode::from(1);
    }

    let Ok(cargo) = find_cargo() else {
        return ExitCode::from(1);
    };
    let jobs_str = jobs.to_string();
    if !no_build {
        if clean {
            if let Err(code) = run_step(&cargo, &["clean"], jobs) {
                return code;
            }
        }
        let mut build_args = vec!["build", "--jobs", &jobs_str, "-p", "openspades"];
        if !debug {
            build_args.push("--release");
        }
        if let Err(code) = run_step(&cargo, &build_args, jobs) {
            return code;
        }
    }

    let profile = if debug { "debug" } else { "release" };
    let binary = repo_root().join("target").join(profile).join("openspades");
    if !binary.is_file() {
        eprintln!(
            "error: {} does not exist (run without --no-build)",
            binary.display()
        );
        return ExitCode::from(1);
    }

    eprintln!("\nOpenSpades RS — local match against bots");
    eprintln!("  WASD move, Space jump, Ctrl crouch, Shift sprint, V sneak");
    eprintln!("  1-4 tools, R reload, mouse look/fire, Esc quit");
    eprintln!("  T global chat, Y team chat, ` console, F1 preferences");
    eprintln!("  binary: {}\n", binary.display());

    let mut cmd = Command::new(&binary);
    cmd.current_dir(repo_root());
    apply_low_ram_env(&mut cmd, jobs);
    if env::var_os("RUST_BACKTRACE").is_none() {
        cmd.env("RUST_BACKTRACE", "1");
    }
    if env::var_os("WINIT_UNIX_BACKEND").is_none() {
        cmd.env("WINIT_UNIX_BACKEND", "wayland");
    }
    cmd.arg("--bots").arg(bots.to_string());
    cmd.args(&extra);
    if let Some(url) = connect {
        cmd.arg("--connect").arg(url);
    }

    match cmd.status() {
        Ok(s) => ExitCode::from(s.code().unwrap_or(1) as u8),
        Err(e) => {
            eprintln!("error: failed to launch {}: {e}", binary.display());
            ExitCode::from(1)
        }
    }
}
