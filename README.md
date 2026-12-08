# OpenSpades RS

**Play it with Flatpak — one command:**

```bash
git clone https://github.com/nicobm/openspades-rs.git
cd openspades-rs
python3 build.py
flatpak run io.github.nicobm.OpenSpadesRs
```

That is the whole install: `build.py` installs `flatpak` and `flatpak-builder`
if they are missing (using the system package manager, or a **toolbox** /
**distrobox** container when the host cannot install them), installs the
GNOME runtime and the Rust SDK extension, compiles the game, and installs it
per-user. GNOME asks for your administrator password through PolicyKit when a
system runtime has to be installed.

---

## Index

1. [What is OpenSpades?](#1-what-is-openspades)
2. [The Rust port](#2-the-rust-port)
3. [Features](#3-features)
4. [Quick start (Flatpak)](#4-quick-start-flatpak)
5. [Flatpak details](#5-flatpak-details)
6. [Build from source (Cargo, development)](#6-build-from-source-cargo-development)
7. [Native development (`agent_tools`)](#7-native-development-agent_tools)
8. [Project layout](#8-project-layout)
9. [Controls](#9-controls)
10. [Configuration and data directories](#10-configuration-and-data-directories)
11. [Troubleshooting](#11-troubleshooting)
12. [Contributing](#12-contributing)
13. [License](#13-license)
14. [Links](#14-links)
15. [Credits and acknowledgements](#15-credits-and-acknowledgements)

---

## 1. What is OpenSpades?

OpenSpades is an open-source voxel first-person shooter and a compatible
client of **Ace of Spades 0.75**. It connects to vanilla, pyspades and pysnip
servers. The game features fully destructible terrain, several game modes
(including Capture the Flag), and a scriptable UI.

This repository is an **independent Rust port** of OpenSpades. It does not
contain the original C++ tree: the upstream code is used only as an external
behavioral reference (see [`src/REFERENCE.md`](src/REFERENCE.md)). The game
that ships from this repository is built entirely from `src/`.

## 2. The Rust port

The goal is a **100% Rust game**:

- No C, C++, or assembly in the game binary. Inline assembly (CPUID) and
  SSE/SSE2 intrinsics are replaced by `std::arch` Rust intrinsics or portable
  Rust.
- No C library linked in: SDL2, GLEW, OpenAL, FreeType, ENet, AngelScript,
  libopus and zlib are replaced with Rust crates and Rust implementations
  (`winit`, `wgpu` on Vulkan, `cpal`, `flate2` with its Rust backend, …).
- Sounds are synthesized at run time by `osp-audio::synth`; the build does not
  depend on Opus (available only as an optional codec feature).
- The AngelScript UI and skin system (~13,700 lines) is rewritten as native
  Rust (`osp-ui`).
- The only non-Rust code is tooling: `build.py` (Flatpak) and
  `agent_tools/*.py` (native development). The game itself is 100% Rust.

The migration is tracked wave by wave in
[`src/MAP.md`](src/MAP.md); architecture decisions are in
[`src/DECISIONS.md`](src/DECISIONS.md), and the behavior rules are in
[`src/RULES.md`](src/RULES.md).

> **Status:** the foundation, the destructible map, the client simulation
> (`World`/`Player`/`Weapon`), the wgpu renderer, procedural audio, the Rust UI
> crate, a local first-person match against bots, and a standalone ENet/UDP
> server are implemented and tested. The client interoperates with a real
> piqueserver 1.4.2. Advanced render passes are deferred. See `src/MAP.md` for
> the exact state; the full workspace currently passes **399 tests**.

## 3. Features

- Fully destructible voxel terrain.
- Ace of Spades 0.75 protocol compatibility (vanilla, pyspades, pysnip).
- Capture the Flag and Territory Control game modes.
- Vulkan renderer (`wgpu`) with an automatic **OpenGL fallback** when Vulkan
  is unavailable, and a procedural voxel world.
- Shadows, SSAO, bloom, FXAA and depth of field are deferred to a later render
  wave (see `docs/HANDOVER_PROMPT.md`); the current renderer is complete for
  play without them.
- Procedurally synthesized audio (gunshots, footsteps, UI, impacts) mixed by a
  software mixer; no sample assets. Distance attenuation and equal-power pan
  follow the local listener.
- Built-in server list, friends and configuration screens.
- Standalone Rust server (`openspades-server`) over ENet/UDP with bots, CTF/TC,
  procedural maps and protocol 0.75.
- Connect to remote 0.75 servers from the menu (`Connect`) or with `--connect`,
  with a map-download screen; the local match remains the offline mode.
- Cross-platform codebase; Linux is the first Rust target.

## 4. Quick start (Flatpak)

### Requirements

- A Linux desktop running **Wayland**. X11 is not supported by this port.
- A GPU with a working **Vulkan** driver (Mesa/RADV/ANV or the vendor driver).
  If Vulkan is unavailable, the renderer falls back to OpenGL (wgpu GL
  backend).
- Python 3 (already present on virtually every distribution).
- Flatpak. `build.py` installs it if missing.
- About 2 GB of disk space for the runtime, SDK and build cache.

### Install

```bash
git clone https://github.com/nicobm/openspades-rs.git
cd openspades-rs
python3 build.py
```

The script prints its progress as six steps:

```
✓ 1/6  Flatpak tools ready (flatpak, flatpak-builder, cargo)
✓ 2/6  System Flathub remote ready
✓ 3/6  GNOME runtime and SDK ready
✓ 4/6  Rust workspace and resources staged
✓ 5/6  Flatpak built
✓ 6/6  Flatpak installed (io.github.nicobm.OpenSpadesRs)
```

Then launch:

```bash
flatpak run io.github.nicobm.OpenSpadesRs
```

It also appears in your desktop application menu as **OpenSpades**.

### Build options

| Option | Effect |
|---|---|
| `--verbose` | Stream the full build output instead of one progress line per phase. |
| `--clean` | Ignore the module cache and rebuild everything. |
| `--debug` | Also install the `.Debug` runtime (gdb symbols). |
| `--toolbox` | Force the toolbox container backend. |
| `--distrobox` | Force the distrobox container backend. |
| `--backend=native\|toolbox\|distrobox` | Same as the flags above. |
| `-h`, `--help` | Show help. |

### How the build backend is chosen

1. If `flatpak-builder` is on the host, it builds natively.
2. Otherwise, if `toolbox` is installed, it builds in a rootless
   `fedora-openspades-build` toolbox (Fedora 45 image).
3. Otherwise, if `distrobox` is installed, it builds in a distrobox container.
4. Otherwise it offers to install `flatpak-builder` with the system package
   manager, or to install `distrobox`, and runs the command for you.

Runtimes and SDKs are always installed from the **system** Flathub remote
(PolicyKit will ask for the administrator password). There is no user-remote
fallback, so the runtime is shared by every Flatpak application.

### Uninstall

```bash
flatpak uninstall --user io.github.nicobm.OpenSpadesRs
```

## 5. Flatpak details

| Item | Value |
|---|---|
| Application ID | `io.github.nicobm.OpenSpadesRs` |
| Manifest | [`io.github.nicobm.OpenSpadesRs.yml`](io.github.nicobm.OpenSpadesRs.yml) |
| Runtime | `org.gnome.Platform` 51 (freedesktop 26.08 base) |
| SDK | `org.gnome.Sdk` 51 + `org.freedesktop.Sdk.Extension.rust-stable` |
| Command | `openspades` |

Permissions requested by the manifest:

- `--socket=wayland` — display (Wayland only).
- `--socket=pulseaudio` — sound.
- `--device=dri` — GPU rendering (Vulkan, or the OpenGL fallback).
- `--device=input` — game controllers.
- `--share=network` — multiplayer.

The sandbox has **no access to the host filesystem and no access to the
user's home directory**. Only Flatpak's private per-app storage
(`~/.var/app/io.github.nicobm.OpenSpadesRs`) is used for settings, logs and screenshots;
it is managed by Flatpak itself and is not listed as a filesystem permission.

The Flatpak builds the Rust workspace with Cargo from the SDK's Rust
extension. The build is reproducible from `src/Cargo.lock`.

## 6. Build from source (Cargo, development)

For development, prefer the scripts in [`agent_tools/`](agent_tools) (see the
next section). The raw equivalent is:

```bash
cd src
cargo build --release
cargo test
./target/release/openspades --version
```

`build.py` is the supported way to produce the installable game; the Cargo
build only builds the binary and does not install resources.

The C++ original is **not** part of this repository. If you need it as a
reference, clone it separately as described in
[`src/REFERENCE.md`](src/REFERENCE.md).

## 7. Native development (`agent_tools`)

`build.py` is only the end-user Flatpak build. For development, build and run
natively (no Flatpak, much faster):

```bash
./agent_tools/playtest.py                    # build + play (windowed)
./agent_tools/server.py                      # build + run the server (10 bots)
./agent_tools/build_native.py                # release build + tests
./agent_tools/build_native.py --debug --run  # debug build, then launch
./agent_tools/run_native.py                  # launch the release build
./agent_tools/test.py --fix                  # fmt, clippy -D warnings, tests
```

These scripts are Python (developer tooling), require Rust 1.88+, a Wayland
session and a working Vulkan driver (OpenGL fallback is automatic), and are
documented in [`agent_tools/README.md`](agent_tools/README.md).

The helper scripts build with **one rustc job and no debuginfo** so the workspace
builds on small VMs. Override with `--jobs N` when you have more RAM.

### Standalone server

Build and run the authoritative Rust server (no Flatpak):

```bash
cargo run --manifest-path src/Cargo.toml -p osp-server \
  --bin openspades-server -- --port 32887 --bots 10 --mode ctf
```

It prints the `aos://HOST:PORT:0.75` address and serves the procedural map,
joins, movement, blocks, chat and 60 Hz snapshots over ENet/UDP. Connect the
game to it from the menu (`Connect`) or directly:

```bash
./agent_tools/playtest.py --connect aos://127.0.0.1:32887:0.75
```

To test the raw wire path without the window, use the probe:

```bash
cargo run --manifest-path src/Cargo.toml -p osp-net --example probe -- \
  aos://127.0.0.1:32887:0.75
```

### Headless render (no window)

For CI and low-resource machines, render one frame offscreen and save a PNG:

```bash
./agent_tools/build_native.py --no-tests
./src/target/release/openspades --headless --width 640 --height 360 \
  --region 192 --output /tmp/openspades.png
```

`--region 0` renders the whole map; the default renders a 256×256 terrain
region to keep memory and CPU low.

## 8. Project layout

```
.
├── build.py                     # Flatpak build/install script (Python, tooling)
├── io.github.nicobm.OpenSpadesRs.yml        # Flatpak manifest
├── openspades.desktop           # desktop entry
├── openspades.svg               # application icon
├── io.github.nicobm.OpenSpadesRs.appdata.xml
├── agent_tools/                 # native dev scripts (Python, tooling)
├── docs/HANDOVER_PROMPT.md      # next-session handover and deferred work
├── AGENTS.md                    # agent instructions and upstream references
├── NOTICE.md                       # attribution and license summary
└── src/
    ├── Cargo.toml               # workspace
    ├── Cargo.lock
    ├── MAP.md                   # port plan and status
    ├── DECISIONS.md             # architecture decisions (ADRs)
    ├── GLOSSARY.md              # domain terms
    ├── RULES.md                 # behavior rules for the port
    ├── game/
    │   ├── core/                # osp-core: math, strings, bitmap, voxel, streams
    │   ├── app/                 # openspades: entry point and game loop
    │   ├── codec/               # osp-codec: image/audio/model formats
    │   ├── net/                 # osp-net: ENet-compatible transport + protocol
    │   ├── enet/                # osp-enet: pure-Rust ENet client and server
    │   ├── render/              # osp-render: wgpu device, renderer, shaders
    │   ├── client/              # osp-client: world, player, weapons, game modes
    │   ├── audio/               # osp-audio: procedural synth, device, playback
    │   └── ui/                  # osp-ui: menus, console, HUD (replaces .as)
    └── server/                  # osp-server: authoritative server and bots
```

The C++ original is a separate checkout (`reference/openspades`, ignored by
Git) used only to compare behavior while porting. The vendored C/C++ libraries
of the original (`AngelScript`, `ENet`, `json`, `unzip`, `kiss_fft130`) are
replaced by Rust crates and are never linked by this project.

## 9. Controls

Default bindings (configurable in the settings file):

| Action | Key |
|---|---|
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

## 10. Configuration and data directories

The Flatpak keeps user data inside the sandbox:

```
~/.var/app/io.github.nicobm.OpenSpadesRs/config/openspades/    # settings
~/.var/app/io.github.nicobm.OpenSpadesRs/data/openspades/      # logs
```

No assets are installed. The world and its colors are generated by
`GameMap::procedural()` in `osp-client`; there is nothing to override yet.

## 11. Troubleshooting

- **`flatpak-builder` not found** — run `python3 build.py` and accept the
  prompt; it installs it with your package manager, or uses toolbox/distrobox.
- **PolicyKit password prompt** — expected: runtimes/SDKs are installed into
  the system Flatpak installation.
- **No window under Wayland** — this port is Wayland-only; X11 sessions are not
  supported. Check `flatpak run io.github.nicobm.OpenSpadesRs --version` first.
- **Build log** — on failure the last 40 lines are printed; the full log is in
  `$XDG_RUNTIME_DIR/fedora-openspades-build.log` while the script runs.
- **Audio** — the sandbox uses PulseAudio/PipeWire; make sure the sound server
  is running on the host.

More notes: [`TROUBLESHOOTING.md`](TROUBLESHOOTING.md).

## 12. Contributing

- Port rules: [`src/RULES.md`](src/RULES.md).
- Plan and claims: [`src/MAP.md`](src/MAP.md).
- Before porting a unit, read its ADRs in
  [`src/DECISIONS.md`](src/DECISIONS.md) and the term list in
  [`src/GLOSSARY.md`](src/GLOSSARY.md).
- Every unit must build with `cargo build` and pass `cargo test`.
- No new C/C++/assembly code, and no `*-sys` crate that compiles C/C++.
- Reference checkout for porting: [`src/REFERENCE.md`](src/REFERENCE.md).

## 13. License

This port is free software under the **GNU General Public License v3.0**
(GPL-3.0), because it is a derivative of both OpenSpades and piqueserver.
See [`LICENSE.md`](LICENSE.md) and [`NOTICE.md`](NOTICE.md).

This is a Rust port derived from the source code of OpenSpades and
piqueserver. OpenSpades is GPL-3.0-or-later and piqueserver is GPL-3.0; a
translation of GPL-covered code is a derivative work, so the combined port is
distributed as GPL-3.0. It cannot be relicensed under a permissive license such
as MIT. GPL is a free/libre license: it guarantees the four freedoms and keeps
the port free.

No assets from the original are included; the procedural world is generated
in code. Any future assets must be free-culture and GPL-compatible.

OpenSpades' release audio files carry an exception that forbids modifying or
redistributing them separately. This port does not use them: every sound is
synthesized at run time by `osp-audio`, and no pak, audio file, map, texture or
model from OpenSpades is copied, modified or redistributed. See `NOTICE.md`.

## 14. Links

- Official website: <https://openspades.yvt.jp>
- Upstream repository: <https://github.com/yvt/openspades>
- Community: <https://buildandshoot.com>
- Rust port map: [`src/MAP.md`](src/MAP.md)

## 15. Multiplayer compatibility

The client's ENet and Ace of Spades 0.75 protocol implementation has been
validated live against **piqueserver 1.4.2** (`GAME_VERSION = 3`): ENet
handshake, version/extension negotiation, fragmented and zlib-compressed map
download, `StateData`, join, spawn and in-game packets (position, orientation,
input, chat) all interoperate. The probe lives at
`src/game/net/examples/probe.rs`.

The network path is implemented but the app still defaults to the in-process
local match; connecting the client to a remote server is the next integration
step.

## 16. Credits and acknowledgements

OpenSpades RS is a **Rust port derived from the source code** of OpenSpades
and piqueserver. The C++ client, the Python server and their protocols were
studied and translated into Rust; this repository contains the Rust port, not
the original sources or assets.

- **OpenSpades** — the original client, by yvt and contributors.
  <https://github.com/yvt/openspades> — GPL-3.0-or-later. Used as the
  reference for the client, rendering, simulation, protocol and UI behavior.
- **piqueserver** — the Python Ace of Spades 0.75 server, by the piqueserver
  contributors. <https://github.com/piqueserver/piqueserver> — GPL-3.0.
  The Rust server in `src/server` is a port derived from its source code.
- **Ace of Spades 0.75, pyspades and pysnip** — Ben Aksoy, Mathias Kaerlev and
  contributors. The protocol, game rules and voxel formats originate there.
- **ENet** — reliable UDP protocol and range coder, by Lee Salzman and
  contributors (<https://github.com/lsalzman/enet>, MIT). The Rust port in
  `src/game/enet` reimplements the wire protocol and range coder; no C code
  is linked.

Because piqueserver is licensed under **GPL-3.0**, the combined port is
distributed under **GPL-3.0**. The parts derived from OpenSpades remain
available under GPL-3.0-or-later; the combined distribution is GPL-3.0.
See [`LICENSE.md`](LICENSE.md) and [`NOTICE.md`](NOTICE.md) for the full texts
and attribution.
