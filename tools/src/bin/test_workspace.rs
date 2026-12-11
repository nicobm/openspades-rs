use std::env;
use std::process::ExitCode;

use osp_tools::{find_cargo, run_step};

fn main() -> ExitCode {
    let mut fix = false;
    let mut no_clippy = false;
    let mut jobs: usize = 1;

    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--fix" => fix = true,
            "--no-clippy" => no_clippy = true,
            "--jobs" => {
                jobs = args
                    .next()
                    .expect("--jobs requires value")
                    .parse()
                    .expect("invalid --jobs")
            }
            "-h" | "--help" => {
                println!(
                    "Usage: cargo run -p osp-tools --bin test-workspace -- [--fix] [--no-clippy] [--jobs N]"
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
    let jobs_str = jobs.to_string();

    let fmt_res = if fix {
        run_step(&cargo, &["fmt", "--all"], jobs)
    } else {
        run_step(&cargo, &["fmt", "--all", "--", "--check"], jobs)
    };
    if let Err(code) = fmt_res {
        return code;
    }

    if !no_clippy {
        let _ = run_step(
            &cargo,
            &[
                "clippy",
                "--workspace",
                "--all-targets",
                "--jobs",
                &jobs_str,
                "--",
                "-D",
                "warnings",
            ],
            jobs,
        );
    }

    if let Err(code) = run_step(&cargo, &["test", "--jobs", &jobs_str, "--workspace"], jobs) {
        return code;
    }

    ExitCode::SUCCESS
}
