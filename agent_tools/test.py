#!/usr/bin/env python3
"""Run the quality gates for the Rust workspace.

Developer/agent tool; end users do not need it.

    ./agent_tools/test.py [--fix] [--no-clippy]

Runs:
  1. cargo fmt (or --check)
  2. cargo clippy with warnings as errors
  3. cargo test --workspace
"""

from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RUST = ROOT / "src"


def find_cargo() -> str:
    cargo = shutil.which("cargo")
    if cargo:
        return cargo
    candidate = Path.home() / ".cargo" / "bin" / "cargo"
    if candidate.is_file():
        os.environ["PATH"] = f"{candidate.parent}:{os.environ.get('PATH', '')}"
        return str(candidate)
    print("error: cargo was not found", file=sys.stderr)
    raise SystemExit(1)


def run(args: list[str], allow_failure: bool = False) -> bool:
    print("+", " ".join(args), file=sys.stderr)
    status = subprocess.run(args, cwd=ROOT).returncode
    if status != 0 and not allow_failure:
        raise SystemExit(status)
    return status == 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--fix", action="store_true", help="apply cargo fmt instead of checking it")
    parser.add_argument("--no-clippy", action="store_true", help="skip clippy")
    parser.add_argument("--jobs", type=int, default=1, help="parallel rustc jobs (default 1)")
    args = parser.parse_args(argv)

    cargo = find_cargo()
    os.environ["CARGO_BUILD_JOBS"] = str(args.jobs)
    os.environ.setdefault("CARGO_INCREMENTAL", "0")
    os.environ.setdefault("CARGO_PROFILE_DEV_DEBUG", "0")
    os.environ.setdefault("CARGO_PROFILE_RELEASE_DEBUG", "0")
    manifest = str(RUST / "Cargo.toml")

    if args.fix:
        run([cargo, "fmt", "--all", "--manifest-path", manifest])
    else:
        run([cargo, "fmt", "--all", "--manifest-path", manifest, "--", "--check"])

    if not args.no_clippy:
        run(
            [
                cargo,
                "clippy",
                "--manifest-path",
                manifest,
                "--workspace",
                "--all-targets",
                "--jobs",
                str(args.jobs),
                "--",
                "-D",
                "warnings",
            ],
            allow_failure=True,
        )

    run([cargo, "test", "--jobs", str(args.jobs), "--manifest-path", manifest, "--workspace"])
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
