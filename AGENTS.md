# AGENTS.md

Instructions for anyone (human or agent) changing this repository. Read this
before your first edit.

## What this project is

OpenSpades RS is a **pure-Rust port derived from the source code** of two
upstream projects:

- **OpenSpades** (C++ client), by yvt and contributors:
  <https://github.com/yvt/openspades>.
- **piqueserver** (Python Ace of Spades 0.75 server), by the piqueserver
  contributors: <https://github.com/piqueserver/piqueserver>.

The Rust client is translated from OpenSpades and the Rust server in
`src/server` is a port of piqueserver. This repository contains the Rust port,
not the original sources or assets. See [`README.md`](README.md),
[`NOTICE.md`](NOTICE.md) and [`LICENSE.md`](LICENSE.md). The combined work is
distributed as **GPL-3.0** because piqueserver is GPL-3.0; parts derived from
OpenSpades remain GPL-3.0-or-later.

## Reference sources

When implementing a behavior, read the matching upstream source first and port
its constants, order of operations and edge cases; do not invent a different
algorithm.

- C++ reference: the yvt/openspades checkout. Locally it is at
  `/home/vm/Proyectos/openspades`; otherwise clone it separately (never vendor
  it into this repository).
- Python reference: a piqueserver checkout at the same version as the live
  tests (1.4.2, protocol 0.75).
- Packet layouts, ENet framing and map formats must match the wire behavior,
  not just compile.

## ENet netcode

The transport is a pure-Rust reimplementation of **ENet**, by Lee Salzman and
contributors (MIT license, <https://github.com/lsalzman/enet>). In the
OpenSpades checkout it is vendored at `Sources/ENet` with its own `LICENSE`.

- Rust lives in `src/game/enet`: `protocol.rs` (wire structs and command
  codec), `range.rs` (adaptive order-2 PPM range coder), `client.rs` and
  `server.rs` (handshake, reliable channels, ACKs, retransmission,
  fragmentation, compression and timeouts).
- When changing framing, constants or the range coder, read the matching
  `Sources/ENet/protocol.c`, `compress.c`, `peer.c` or `host.c` and port the
  behavior exactly (ENet fields are network byte order).
- Never replace it with `enet-sys` or link the C library: no C/C++ in the
  game binary.
- Verification: the byte-exact `CONNECT` datagram test captured from libenet,
  range-coder tests, the 127.0.0.1 client↔server loopback tests, and live
  interoperability with piqueserver 1.4.2 (0.75).

The port's own rules are in [`src/RULES.md`](src/RULES.md); decisions are in
[`src/DECISIONS.md`](src/DECISIONS.md); the port plan and status are in
[`src/MAP.md`](src/MAP.md); the next-session handover is in
[`docs/HANDOVER_PROMPT.md`](docs/HANDOVER_PROMPT.md).

## Hard constraints

- Pure Rust game: no C, C++, assembly, or `*-sys` crates that compile C/C++.
  System GPU/audio drivers are used at run time only.
- No assets: no maps, textures, models, sounds, fonts or AngelScript from the
  originals. The world, player models, UI font and audio are generated in
  Rust. WGSL shaders are embedded shader code compiled by wgpu's `naga`, not
  assets or C/C++.
- Wayland only. Vulkan first, wgpu's OpenGL backend as the fallback.
- The game binary must not link C/C++ libraries.
- All code, including developer tooling in `tools/`, is 100% Rust (no Python).
- Low-RAM development: build and test with `--jobs 1` and no debuginfo.

## Layout and commands

```
src/game/     Rust client and shared engine crates
src/server/   authoritative server, bots and the openspades-server binary
docs/         handover and analysis notes
flatpak/      Flatpak manifest, desktop entry, icon and metainfo
tools/        native development and test tools (Rust crate osp-tools)
```

```bash
# windowed native test
cargo run -p osp-tools --bin playtest
cargo run -p osp-tools --bin playtest -- --connect aos://127.0.0.1:32887:0.75

# standalone server
cargo run -p osp-tools --bin server -- --port 32887 --bots 10

# tests
CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 \
  cargo test --jobs 1 --workspace
```

## Before committing

- `cargo fmt` only the files you touched; do not reflow unrelated crates.
- `cargo check -p openspades` with no warnings.
- Run the workspace tests and do not lower the passing count.
- Render changes: also run the headless render and inspect the PNG.
- Update the status in `src/MAP.md` / `docs/HANDOVER_PROMPT.md` when the state
  changes.
