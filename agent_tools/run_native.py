#!/usr/bin/env python3
"""Run the natively built game with a Wayland session check.

    ./agent_tools/run_native.py [--debug] [-- ARGS...]

Builds first unless the binary already exists (use build_native.py for a
clean build). Extra arguments after `--` are passed to the game.
"""

from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RUST = ROOT / "rust"


def main(argv: list[str]) -> int:
    debug = "--debug" in argv
    if "--debug" in argv:
        argv.remove("--debug")
    extra: list[str] = []
    if "--" in argv:
        split = argv.index("--")
        extra = argv[split + 1:]
        argv = argv[:split]

    binary = RUST / "target" / ("debug" if debug else "release") / "openspades"
    if not binary.is_file():
        print(f"building {binary}...", file=sys.stderr)
        build = [sys.executable, str(ROOT / "agent_tools" / "build_native.py"), "--no-tests"]
        if debug:
            build.append("--debug")
        if subprocess.run(build).returncode != 0:
            return 1

    if not os.environ.get("WAYLAND_DISPLAY"):
        print("error: OpenSpades is Wayland-only; WAYLAND_DISPLAY is not set", file=sys.stderr)
        return 1

    return subprocess.run([str(binary), *extra]).returncode


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
