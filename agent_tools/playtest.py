#!/usr/bin/env python3
"""Build and play OpenSpades natively on Linux (windowed, no Flatpak).

This is the tester script: it never adds `--headless`. It builds the Rust
workspace, checks that a Wayland session is available, and launches the game
window with a local match against bots.

    ./agent_tools/playtest.py
    ./agent_tools/playtest.py --debug          # debug build, then play
    ./agent_tools/playtest.py --no-build       # run the existing binary
    ./agent_tools/playtest.py --jobs 2         # more RAM available
    ./agent_tools/playtest.py --bots 12        # more bots
    ./agent_tools/playtest.py --connect aos://127.0.0.1:32887:0.75
    ./agent_tools/playtest.py -- --version     # extra args to the game

End users should use `python3 build.py` (Flatpak) instead.
"""

from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WORKSPACE = ROOT / "src"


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


def run(args: list[str], env: dict[str, str]) -> None:
    print("+", " ".join(args), file=sys.stderr)
    status = subprocess.run(args, cwd=ROOT, env=env).returncode
    if status != 0:
        raise SystemExit(status)


def main(argv: list[str]) -> int:
    extra: list[str] = []
    if "--" in argv:
        split = argv.index("--")
        extra = argv[split + 1 :]
        argv = argv[:split]

    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--debug", action="store_true", help="build in debug mode")
    parser.add_argument("--no-build", action="store_true", help="run the existing binary")
    parser.add_argument("--clean", action="store_true", help="cargo clean before building")
    parser.add_argument("--jobs", type=int, default=1, help="parallel rustc jobs (default 1)")
    parser.add_argument("--bots", type=int, default=10, help="bots in the local match (default 10)")
    parser.add_argument(
        "--connect",
        metavar="AOS_URL",
        help="join a remote server, e.g. aos://127.0.0.1:32887:0.75",
    )
    args = parser.parse_args(argv)

    if any(arg == "--headless" for arg in extra):
        print("error: playtest.py is the windowed tester; do not pass --headless", file=sys.stderr)
        return 2

    if not os.environ.get("WAYLAND_DISPLAY"):
        print("error: OpenSpades is Wayland-only; WAYLAND_DISPLAY is not set", file=sys.stderr)
        print("  start a Wayland desktop session and run this script again", file=sys.stderr)
        return 1

    cargo = find_cargo()
    env = dict(os.environ)
    env["CARGO_BUILD_JOBS"] = str(args.jobs)
    env.setdefault("CARGO_INCREMENTAL", "0")
    env.setdefault("CARGO_PROFILE_DEV_DEBUG", "0")
    env.setdefault("CARGO_PROFILE_RELEASE_DEBUG", "0")
    env.setdefault("RUST_BACKTRACE", "1")
    env.setdefault("WINIT_UNIX_BACKEND", "wayland")

    profile = "debug" if args.debug else "release"
    binary = WORKSPACE / "target" / profile / "openspades"

    if not args.no_build:
        if args.clean:
            run([cargo, "clean", "--manifest-path", str(WORKSPACE / "Cargo.toml")], env)
        build = [cargo, "build", "--jobs", str(args.jobs), "--manifest-path", str(WORKSPACE / "Cargo.toml")]
        if not args.debug:
            build.append("--release")
        run(build, env)

    if not binary.is_file():
        print(f"error: {binary} does not exist (run without --no-build)", file=sys.stderr)
        return 1

    print()
    print("OpenSpades RS — local match against bots", file=sys.stderr)
    print("  WASD move, Space jump, Ctrl crouch, Shift sprint, V sneak", file=sys.stderr)
    print("  1-4 tools, R reload, mouse look/fire, Esc quit", file=sys.stderr)
    print("  T global chat, Y team chat, ` console, F1 preferences", file=sys.stderr)
    print(f"  binary: {binary}", file=sys.stderr)
    print()

    game_args = ["--bots", str(args.bots), *extra]
    if args.connect:
        game_args.extend(["--connect", args.connect])
    return subprocess.run([str(binary), *game_args], cwd=ROOT, env=env).returncode


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
