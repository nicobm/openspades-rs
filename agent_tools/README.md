# agent_tools

Developer and agent tooling. **End users do not run these scripts**; they
install the game with the Flatpak build:

```bash
python3 build.py
```

These scripts build and test the game natively on Linux (no Flatpak), which is
much faster during development.

| Script | Purpose |
|---|---|
| `build_native.py` | `cargo build` the Rust workspace, run the tests, optionally launch the game. |
| `playtest.py` | Build and launch the windowed game for manual testing (never headless). |
| `server.py` | Build and run the standalone ENet/UDP server with bots. |
| `run_native.py` | Launch the natively built binary (builds it first if needed). |
| `test.py` | `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test --workspace`. |

Audio smoke test (synthesized, no assets):

```bash
./agent_tools/run_native.py -- --audio-test
```

Examples:

```bash
./agent_tools/playtest.py                    # build + play (windowed)
./agent_tools/playtest.py --connect aos://127.0.0.1:32887:0.75
./agent_tools/server.py                      # build + run the server (10 bots)
./agent_tools/server.py --port 32890 --mode tc --bots 16
./agent_tools/build_native.py                # release build + tests
./agent_tools/build_native.py --debug --run  # debug build, then launch
./agent_tools/run_native.py                  # launch the release build
./agent_tools/test.py --fix                  # format, lint, test
```

Requirements: Rust (1.88+), a Wayland session, and a working Vulkan driver
(OpenGL fallback is automatic). `build_native.py` looks for `cargo` on `PATH`
and in `~/.cargo/bin`. The default is `--jobs 1`, no debuginfo and no incremental compilation, so it
builds on low-RAM VMs; pass `--jobs N` if you have more memory.
