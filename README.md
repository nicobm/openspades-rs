# openspades-rs _(openspades)_

OpenSpades, rewritten in Rust

**OpenSpades RS** is a **100% pure-Rust port** of OpenSpades (an open-source voxel first-person shooter compatible with **Ace of Spades 0.75**) and piqueserver for Linux. It features destructible voxel terrain, Capture the Flag and Territory Control modes, a `wgpu` Vulkan renderer (with automatic OpenGL fallback), procedurally synthesized audio, and an authoritative ENet/UDP server — with zero C, C++, or assembly in the game binary.

The repository is named `openspades-rs`, while the Cargo package and client binary are named `openspades`; the workspace also contains the authoritative server, renderer, audio, UI, networking, and tooling crates.

## Table of Contents

- [Background](#background)
- [Install](#install)
- [Usage](#usage)
- [Game Assets](#game-assets)
- [Project Layout](#project-layout)
- [Troubleshooting](#troubleshooting)
- [Maintainers](#maintainers)
- [Thanks](#thanks)
- [Contributing](#contributing)
- [License](#license)

## Background

OpenSpades is an open-source voxel first-person shooter and a compatible client of **Ace of Spades 0.75**, connecting to vanilla, pyspades, and pysnip servers. This repository is an **independent Rust port** derived from the source code of OpenSpades (client) and piqueserver (server). It does not contain the original C++ or Python trees; upstream code is used only as an external behavioral reference (see [`src/REFERENCE.md`](src/REFERENCE.md)).

### Features

- Fully destructible voxel terrain and procedural voxel world (`GameMap::procedural()`).
- Ace of Spades 0.75 protocol compatibility (vanilla, pyspades, pysnip), validated live against **piqueserver 1.4.2** (`GAME_VERSION = 3`).
- Capture the Flag and Territory Control game modes.
- Vulkan renderer (`wgpu`) with an automatic **OpenGL fallback** when Vulkan is unavailable (shadows, SSAO, bloom, FXAA, and depth of field are deferred to a later render wave; see [`docs/HANDOVER_PROMPT.md`](docs/HANDOVER_PROMPT.md)).
- Procedurally synthesized audio (gunshots, footsteps, UI, impacts) mixed by a software mixer (`osp-audio::synth`) with distance attenuation and equal-power panning.
- Built-in server list, friends, and configuration screens (`osp-ui`, rewriting ~13,700 lines of AngelScript UI in native Rust).
- Standalone Rust server (`openspades-server`) over ENet/UDP with bots, CTF/TC, procedural maps, and protocol 0.75.
- Connect to remote 0.75 servers from the menu (`Connect`) or via `--connect`, with a map-download screen; local bot matches remain available offline.

The migration is tracked in [`src/MAP.md`](src/MAP.md), architecture decisions in [`src/DECISIONS.md`](src/DECISIONS.md), domain terms in [`src/GLOSSARY.md`](src/GLOSSARY.md), and behavior rules in [`src/RULES.md`](src/RULES.md). The workspace passes **428 tests**.

---

### Technologies Used

- **Language:** 100% pure Rust (Edition 2021), including all developer tools in [`tools/`](tools/). No C, C++, assembly, or `*-sys` crates that compile C/C++.
- **Windowing & Graphics:** `winit` (Wayland-only) and `wgpu` (Vulkan primary, OpenGL fallback, embedded WGSL shaders compiled via `naga`).
- **Audio:** `cpal` and pure-Rust procedural synthesis (`osp-audio::synth`).
- **Networking:** Pure-Rust ENet reimplementation (`osp-enet`) including adaptive order-2 PPM range coding, and Ace of Spades 0.75 wire protocol (`osp-net`).
- **Compression:** `flate2` with its pure-Rust backend.
- **Packaging:** Flatpak (`org.gnome.Platform` 51 / `org.gnome.Sdk` 51 + `org.freedesktop.Sdk.Extension.rust-stable`).

---

## Install

### Dependencies

- **Linux desktop running Wayland** (X11 is not supported).
- **GPU with Vulkan** (Mesa RADV/ANV or vendor driver), or OpenGL (automatic `wgpu` GL fallback).
- **PulseAudio or PipeWire** for sound.
- **Flatpak build:** `flatpak`, `flatpak-builder`, `org.gnome.Platform//51`, `org.gnome.Sdk//51`, and `org.freedesktop.Sdk.Extension.rust-stable` (~2 GB disk space).
- **Native Cargo build:** Rust 1.88+.

### Flatpak Sandbox Permissions

- `--socket=wayland` — display (Wayland only).
- `--socket=pulseaudio` — sound.
- `--device=dri` — GPU rendering (Vulkan or OpenGL fallback).
- `--device=input` — game controllers (`/dev/input`).
- `--share=network` — multiplayer.

No access to the host filesystem or the user's home directory is granted.

---

### Build

Build and install the Flatpak:

```bash
flatpak-builder --user --install --force-clean build-dir flatpak/io.github.nicobm.OpenSpadesRs.yml
flatpak run io.github.nicobm.OpenSpadesRs
```

Or build and run natively with Cargo:

```bash
cargo build --release -p openspades
cargo run --release -p openspades
```

## Usage

### Native Developer Tools (`osp-tools`)

All developer scripts are pure Rust binaries in [`tools/`](tools/) and default to `--jobs 1` with no debuginfo so the workspace builds on low-RAM VMs (override with `--jobs N`):

```bash
cargo run -p osp-tools --bin playtest                    # build + play (windowed)
cargo run -p osp-tools --bin server                      # build + run server (10 bots)
cargo run -p osp-tools --bin build-native                # release build + tests
cargo run -p osp-tools --bin build-native -- --debug --run
cargo run -p osp-tools --bin run-native                  # launch release build
cargo run -p osp-tools --bin run-native -- -- --audio-test
cargo run -p osp-tools --bin test-workspace -- --fix     # fmt, clippy -D warnings, tests
```

### Standalone Server

```bash
cargo run -p osp-server --bin openspades-server -- --port 32887 --bots 10 --mode ctf
```

It prints the `aos://HOST:PORT:0.75` address and serves the procedural map, joins, movement, blocks, chat, and 60 Hz snapshots over ENet/UDP. Connect directly with:

```bash
cargo run -p osp-tools --bin playtest -- --connect aos://127.0.0.1:32887:0.75
```

To test the raw wire path without opening a window:

```bash
cargo run -p osp-net --example probe -- aos://127.0.0.1:32887:0.75
```

### Headless Render (No Window)

For CI and low-resource machines, render one frame offscreen and save a PNG (`--region 0` renders the whole map; the default renders a 256×256 region):

```bash
cargo run -p osp-tools --bin build-native -- --no-tests
./target/release/openspades --headless --width 640 --height 360 --region 192 --output /tmp/openspades.png
```

---

### Controls

Default bindings (configurable in the settings file):

| Action | Key |
| :--- | :--- |
| Move | `W` `A` `S` `D` |
| Jump | `Space` |
| Crouch | `Ctrl` |
| Sprint | `Shift` |
| Sneak | `V` |
| Attack | Left mouse button |
| Aim down sights | Right mouse button |
| Spade / Block / Weapon / Grenade | `1` `2` `3` `4` |
| Reload | `R` |
| Flashlight | `F` |
| Capture color / intel | `E` |
| Global chat / team chat | `T` / `Y` |
| Expand chat log | `H` |
| Change map scale / toggle map zoom | `M` / `N` |
| Scoreboard | `Tab` |
| Limbo view | `L` |
| Screenshot / scene shot / save map | `0` / `9` / `8` |

---

### Configuration and Data Directories

The Flatpak keeps user data inside the sandbox:

```text
~/.var/app/io.github.nicobm.OpenSpadesRs/config/openspades/    # settings
~/.var/app/io.github.nicobm.OpenSpadesRs/data/openspades/      # logs
```

Uninstall the Flatpak with:

```bash
flatpak uninstall --user io.github.nicobm.OpenSpadesRs
```

---

## Game Assets

**No external game assets are required.** This repository does not include any maps, textures, models, sounds, fonts, or AngelScript files from the original OpenSpades. The voxel world (`GameMap::procedural()`), player models, UI font, and audio (`osp-audio::synth`) are all generated procedurally in Rust at runtime.

---

## Project Layout

```text
openspades-rs/
├── Cargo.toml                         # Workspace manifest
├── Cargo.lock                         # Pinned dependency lockfile
├── AGENTS.md                          # Agent instructions and upstream references
├── LICENSE.md                         # GPL-3.0 license
├── NOTICE.md                          # Attribution and license summary
├── docs/
│   ├── HANDOVER_PROMPT.md             # Next-session handover and deferred work
│   └── PIQUESERVER_ANALYSIS.md        # Protocol analysis notes
├── flatpak/
│   ├── io.github.nicobm.OpenSpadesRs.yml
│   ├── io.github.nicobm.OpenSpadesRs.appdata.xml
│   ├── openspades.desktop
│   └── openspades.svg
├── tools/                             # Pure-Rust native developer & test tools (osp-tools)
│   ├── Cargo.toml
│   └── src/bin/
│       ├── build_native.rs            # Release/debug build + workspace tests
│       ├── playtest.rs                # Windowed local bot match launcher
│       ├── run_native.rs              # Launch native binary
│       ├── server.rs                  # Launch standalone openspades-server
│       └── test_workspace.rs          # fmt, clippy -D warnings, cargo test
└── src/
    ├── MAP.md                         # Port plan and status
    ├── DECISIONS.md                   # Architecture decisions (ADRs)
    ├── GLOSSARY.md                    # Domain terms
    ├── RULES.md                       # Behavior rules for the port
    ├── game/
    │   ├── core/                      # osp-core: math, strings, bitmap, voxel, streams
    │   ├── app/                       # openspades: entry point and game loop
    │   ├── codec/                     # osp-codec: image/audio/model formats
    │   ├── net/                       # osp-net: ENet-compatible transport + protocol
    │   ├── enet/                      # osp-enet: pure-Rust ENet client and server
    │   ├── render/                    # osp-render: wgpu device, renderer, shaders
    │   ├── client/                    # osp-client: world, player, weapons, game modes
    │   ├── audio/                     # osp-audio: procedural synth, device, playback
    │   └── ui/                        # osp-ui: menus, console, HUD
    └── server/                        # osp-server: authoritative server and bots
```

---

## Troubleshooting

- **Missing Flatpak runtime/SDK:** Install `org.gnome.Platform//51`, `org.gnome.Sdk//51`, and `org.freedesktop.Sdk.Extension.rust-stable` from Flathub before running `flatpak-builder`.
- **No window under Wayland:** This port is Wayland-only; X11 sessions are not supported. Check `flatpak run io.github.nicobm.OpenSpadesRs --version` first.
- **Audio:** The sandbox uses PulseAudio/PipeWire; make sure the sound server is running on the host.

---

## Maintainers

- [nicobm](https://github.com/nicobm)

## Thanks

- **OpenSpades** — original C++ client by yvt and contributors (<https://github.com/yvt/openspades>, GPL-3.0-or-later).
- **piqueserver** — Ace of Spades 0.75 server by the piqueserver contributors (<https://github.com/piqueserver/piqueserver>, GPL-3.0).
- **Ace of Spades 0.75, pyspades, and pysnip** — Ben Aksoy, Mathias Kaerlev, and contributors.
- **ENet** — reliable UDP protocol and range coder by Lee Salzman and contributors (<https://github.com/lsalzman/enet>, MIT).

## Contributing

Questions and bug reports are welcome in [GitHub Issues](https://github.com/nicobm/openspades-rs/issues). Pull requests are accepted; read [`AGENTS.md`](AGENTS.md) first, keep the game 100% Rust with no C/C++ or bundled assets, and make sure formatting, Clippy, and the workspace tests pass before opening one.

## License

This port is free software under the **GNU General Public License v3.0** (`GPL-3.0`), because it is a derivative of both OpenSpades (`GPL-3.0-or-later`) and piqueserver (`GPL-3.0`). Copyright © 2026 nicobm and contributors; derived from OpenSpades © 2013 yvt and contributors and piqueserver contributors. See [`LICENSE.md`](LICENSE.md) and [`NOTICE.md`](NOTICE.md).

No assets or audio files from the original OpenSpades are included or redistributed.
