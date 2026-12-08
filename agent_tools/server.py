#!/usr/bin/env python3
"""Build and run the standalone OpenSpades RS server (native, no Flatpak).

Serves the procedural Ace of Spades 0.75 world over ENet/UDP, with bots, so a
client (or the probe) can connect to `aos://HOST:PORT:0.75`.

    ./agent_tools/server.py                       # release build + 10 bots
    ./agent_tools/server.py --bots 16             # more bots
    ./agent_tools/server.py --port 32890 --mode tc
    ./agent_tools/server.py --map full            # the full 512x512 world
    ./agent_tools/server.py --debug               # debug build
    ./agent_tools/server.py --no-build            # run the existing binary
    ./agent_tools/server.py -- --help             # extra args to the server

The server listens on all interfaces by default so another machine can join.
Pass `--bind 127.0.0.1` to keep it local.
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
    parser.add_argument("--jobs", type=int, default=1, help="parallel rustc jobs (default 1)")
    parser.add_argument("--bind", default="0.0.0.0", help="address to bind (default 0.0.0.0)")
    parser.add_argument("--port", type=int, default=32887, help="UDP port (default 32887)")
    parser.add_argument("--bots", type=int, default=10, help="bots in the match (default 10)")
    parser.add_argument("--mode", choices=("ctf", "tc"), default="ctf", help="game mode")
    parser.add_argument(
        "--map",
        choices=("small", "full"),
        default="small",
        help="map size: small 128x128 test island (default) or the full world",
    )
    args = parser.parse_args(argv)

    cargo = find_cargo()
    env = dict(os.environ)
    env["CARGO_BUILD_JOBS"] = str(args.jobs)
    env.setdefault("CARGO_INCREMENTAL", "0")
    env.setdefault("CARGO_PROFILE_DEV_DEBUG", "0")
    env.setdefault("CARGO_PROFILE_RELEASE_DEBUG", "0")
    env.setdefault("RUST_BACKTRACE", "1")

    profile = "debug" if args.debug else "release"
    binary = WORKSPACE / "target" / profile / "openspades-server"

    if not args.no_build:
        build = [
            cargo,
            "build",
            "--jobs",
            str(args.jobs),
            "--manifest-path",
            str(WORKSPACE / "Cargo.toml"),
            "-p",
            "osp-server",
            "--bin",
            "openspades-server",
        ]
        if not args.debug:
            build.append("--release")
        run(build, env)

    if not binary.is_file():
        print(f"error: {binary} does not exist (run without --no-build)", file=sys.stderr)
        return 1

    print()
    print("OpenSpades RS — standalone server", file=sys.stderr)
    print(f"  address: aos://<this-host>:{args.port}:0.75", file=sys.stderr)
    print(f"  bind:    {args.bind}:{args.port}", file=sys.stderr)
    print(f"  mode:    {args.mode.upper()} with {args.bots} bots", file=sys.stderr)
    print("  stop with Ctrl-C", file=sys.stderr)
    print()

    command = [
        str(binary),
        "--bind",
        args.bind,
        "--port",
        str(args.port),
        "--bots",
        str(args.bots),
        "--mode",
        args.mode,
        "--map",
        args.map,
        *extra,
    ]
    return subprocess.run(command, cwd=ROOT, env=env).returncode


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
