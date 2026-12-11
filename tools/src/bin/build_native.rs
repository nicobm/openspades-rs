use std::env;
use std::process::{Command, ExitCode};

use osp_tools::{find_cargo, has_wayland, repo_root, run_step};

fn main() -> ExitCode {
    let mut debug = false;
    let mut run_after = false;
    let mut clean = false;
    let mut no_tests = false;
    let mut jobs: usize = 1;

    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--debug" => debug = true,
            "--run" => run_after = true,
            "--clean" => clean = true,
            "--no-tests" => no_tests = true,
            "--jobs" => {
                let val = args.next().unwrap_or_else(|| {
                    eprintln!("error: --jobs requires a number");
                    std::process::exit(2);
                });
                jobs = val.parse().unwrap_or_else(|_| {
                    eprintln!("error: invalid --jobs value: {val}");
                    std::process::exit(2);
                });
            }
            "-h" | "--help" => {
                println!(
                    "Usage: cargo run -p osp-tools --bin build-native -- [--debug] [--run] [--clean] [--no-tests] [--jobs N]"
                );
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("error: unknown argument: {other}");
                return ExitCode::from(2);
            }
        }
    }

    let Ok(cargo) = find_cargo() else {
        return ExitCode::from(1);
    };

    if clean {
        if let Err(code) = run_step(&cargo, &["clean"], jobs) {
            return code;
        }
    }

    let jobs_str = jobs.to_string();
    let mut build_args = vec!["build", "--jobs", &jobs_str, "-p", "openspades"];
    if !debug {
        build_args.push("--release");
    }
    if let Err(code) = run_step(&cargo, &build_args, jobs) {
        return code;
    }

    if !no_tests {
        if let Err(code) = run_step(&cargo, &["test", "--jobs", &jobs_str, "--workspace"], jobs) {
            return code;
        }
    }

    let profile = if debug { "debug" } else { "release" };
    let binary = repo_root().join("target").join(profile).join("openspades");
    if !binary.is_file() {
        eprintln!("error: the binary was not produced at {}", binary.display());
        return ExitCode::from(1);
    }
    eprintln!("\nbuilt: {}", binary.display());

    if run_after {
        if !has_wayland() {
            eprintln!("error: OpenSpades is Wayland-only; WAYLAND_DISPLAY is not set");
            return ExitCode::from(1);
        }
        let status = Command::new(&binary).current_dir(repo_root()).status();
        return match status {
            Ok(s) => ExitCode::from(s.code().unwrap_or(1) as u8),
            Err(e) => {
                eprintln!("error: failed to launch {}: {e}", binary.display());
                ExitCode::from(1)
            }
        };
    }

    ExitCode::SUCCESS
}
