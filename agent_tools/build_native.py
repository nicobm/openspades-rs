#!/usr/bin/env python3
"""Build OpenSpades natively on Linux, without Flatpak.

This is a developer/agent tool. End users install the game with:

    python3 build.py            # builds and installs the Flatpak

Usage:

    ./agent_tools/build_native.py [--debug] [--run] [--clean]

It uses the Rust workspace in `src/` and the `cargo` on PATH (or in
~/.cargo/bin). The result is `src/target/release/openspades` (or `debug`).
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
    print("  install Rust from https://rustup.rs and run this script again", file=sys.stderr)
    raise SystemExit(1)


def run(args: list[str], env: dict[str, str] | None = None) -> None:
    print("+", " ".join(args), file=sys.stderr)
    status = subprocess.run(args, cwd=ROOT, env=env).returncode
    if status != 0:
        raise SystemExit(status)


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--debug", action="store_true", help="build without optimizations")
    parser.add_argument("--run", action="store_true", help="run the game after building")
    parser.add_argument("--clean", action="store_true", help="run cargo clean first")
    parser.add_argument("--no-tests", action="store_true", help="skip cargo test")
    parser.add_argument("--jobs", type=int, default=1, help="parallel rustc jobs (default 1)")
    args = parser.parse_args(argv)

    cargo = find_cargo()
    os.environ["CARGO_BUILD_JOBS"] = str(args.jobs)
    os.environ.setdefault("CARGO_INCREMENTAL", "0")
    os.environ.setdefault("CARGO_PROFILE_DEV_DEBUG", "0")
    os.environ.setdefault("CARGO_PROFILE_RELEASE_DEBUG", "0")
    profile = "debug" if args.debug else "release"
    cargo_args = ["build", "--jobs", str(args.jobs), "--manifest-path", str(RUST / "Cargo.toml")]
    if not args.debug:
        cargo_args.append("--release")

    if args.clean:
        run([cargo, "clean", "--manifest-path", str(RUST / "Cargo.toml")])

    run([cargo, *cargo_args])

    if not args.no_tests:
        run([cargo, "test", "--jobs", str(args.jobs), "--manifest-path", str(RUST / "Cargo.toml"), "--workspace"])

    binary = RUST / "target" / profile / "openspades"
    if not binary.is_file():
        print(f"error: the binary was not produced at {binary}", file=sys.stderr)
        return 1

    print(f"\nbuilt: {binary}", file=sys.stderr)
    if args.run:
        if not (os.environ.get("WAYLAND_DISPLAY") or os.environ.get("XDG_SESSION_TYPE") == "wayland"):
            print(
                "error: OpenSpades is Wayland-only; WAYLAND_DISPLAY is not set",
                file=sys.stderr,
            )
            return 1
        run([str(binary)])
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
