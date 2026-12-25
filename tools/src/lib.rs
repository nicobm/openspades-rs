#![forbid(unsafe_code)]

use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

pub fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("tools crate must live under repo root")
        .to_path_buf()
}

pub fn find_cargo() -> Result<PathBuf, ExitCode> {
    if let Some(paths) = env::var_os("PATH") {
        for dir in env::split_paths(&paths) {
            let candidate = dir.join("cargo");
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    if let Some(home) = env::var_os("HOME") {
        let candidate = PathBuf::from(home).join(".cargo/bin/cargo");
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    eprintln!("error: cargo was not found");
    eprintln!("  install Rust from https://rustup.rs and run this tool again");
    Err(ExitCode::from(1))
}

pub fn apply_low_ram_env(cmd: &mut Command, jobs: usize) {
    cmd.env("CARGO_BUILD_JOBS", jobs.to_string());
    if env::var_os("CARGO_INCREMENTAL").is_none() {
        cmd.env("CARGO_INCREMENTAL", "0");
    }
    if env::var_os("CARGO_PROFILE_DEV_DEBUG").is_none() {
        cmd.env("CARGO_PROFILE_DEV_DEBUG", "0");
    }
    if env::var_os("CARGO_PROFILE_RELEASE_DEBUG").is_none() {
        cmd.env("CARGO_PROFILE_RELEASE_DEBUG", "0");
    }
}

pub fn run_step(program: &Path, args: &[&str], jobs: usize) -> Result<(), ExitCode> {
    eprintln!("+ {} {}", program.display(), args.join(" "));
    let mut cmd = Command::new(program);
    cmd.args(args).current_dir(repo_root());
    apply_low_ram_env(&mut cmd, jobs);
    let status = cmd.status().map_err(|e| {
        eprintln!("error: failed to execute {}: {e}", program.display());
        ExitCode::from(1)
    })?;
    if !status.success() {
        return Err(ExitCode::from(status.code().unwrap_or(1) as u8));
    }
    Ok(())
}

pub fn has_wayland() -> bool {
    env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
        || env::var("XDG_SESSION_TYPE").is_ok_and(|v| v == "wayland")
}
