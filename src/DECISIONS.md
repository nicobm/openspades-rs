# Architecture decisions

Numbered in order; never renumbered. A changed decision gets a new ADR that
supersedes the old one.

## ADR-001: Pure Rust, no C/C++ source in the build

Status: accepted (2026-12-08)

Context: OpenSpades links SDL2, GLEW/OpenGL, OpenAL, FreeType, ENet,
AngelScript, libopus, zlib and libcurl. The user requires "100% Rust, nothing
from another programming language left in the game".

Decision: Every dependency is replaced by a Rust crate or a Rust
implementation. System graphics/audio drivers are used at run time only
(they are part of the OS, not linked source): `winit` for window/input,
`wgpu` (Vulkan) for the GPU, `cpal` for audio. No `*-sys` crate that compiles or
links C/C++ code is allowed.

Inline assembly and platform intrinsics are Rust too: CPUID becomes
`std::arch::x86_64::__cpuid`, SSE/SSE2 code uses `std::arch` Rust intrinsics
with a portable fallback, and no `.S`/`.asm` file remains. The only
non-Rust file in the repository is `build.py`, which is build tooling, not
part of the game.

Consequences: SDL2 image/audio, FreeType, OpenAL, ENet, AngelScript, libopus
and zlib are removed. Asset decoding uses pure-Rust crates (`png`,
`jpeg-decoder`, `flate2` with the Rust backend, `symphonia`). The Flatpak
build has no C toolchain dependency for the game itself.

## ADR-002: Linux first, Flatpak distribution

Status: accepted (2026-12-08)

Context: The user builds with a `build.py` that installs Flatpak with
toolbox/distrobox fallbacks, like `~/Proyectos/apm3-linux/build.py`.

Decision: Target Linux x86_64 first, **Wayland only**. `python3 build.py`
builds and installs a per-user Flatpak (`io.github.nicobm.OpenSpadesRs`) on the GNOME 51
runtime with the freedesktop Rust SDK extension. Windows/macOS packaging comes
later; X11 is not a target.

Consequences: The build script must work on hosts without flatpak-builder by
creating a Fedora toolbox/distrobox container. Runtimes/SDKs are installed
from the system Flathub remote only.

## ADR-003: Rewrite the UI and skins in Rust; drop AngelScript

Status: accepted (2026-12-08)

Context: The complete UI and skin system is AngelScript (~13,700 lines across
68 files) loaded at run time. AngelScript is a C++ library.

Decision: The UI, menus, console, HUD and skins become native Rust code in
`osp-ui`. No AngelScript interpreter is written and no `.as` file is loaded.

Consequences: Bundled UI keeps working (rewritten), but third-party server
scripts that rely on the `.as` API are not supported initially. A Rust-native
mod/skin API can be added later.

## ADR-004: Equivalence is playable/visual parity, not byte equality

Status: accepted (2026-12-08)

Context: This is a real-time 3D game with floating-point physics, GPU
rendering and network timing. Byte-identical output is not meaningful.

Decision: Protocol compatibility with Ace of Spades 0.75 servers, the same
controls and the same gameplay behavior; rendering and audio are compared
visually/aurally. Logic modules keep the original's operation order and float
types (`f32`) where it affects behavior, and are tested with unit tests
derived from the C++ code.

Consequences: Recordings and golden tests focus on pure logic (math, parsers,
protocol encode/decode, voxel data) and on screenshots for the renderer.

## ADR-005: Cargo workspace layout

Status: accepted (2026-12-08)

Context: 85k lines of game code need boundaries that keep later adaptation
cheap.

Decision:

```
src/game/core    osp-core    math, strings, voxel, bitmap, streams, fs, settings
src/game/codec   osp-codec   image/audio/model container formats
src/game/net     osp-net     ENet-compatible transport + AoS protocol
src/game/render  osp-render  GL device and renderer
src/game/client  osp-client  world, player, weapons, game modes
src/game/audio   osp-audio   device and playback
src/game/ui      osp-ui      views, menus, HUD (replaces .as)
src/game/app     openspades  entry point, window, game loop
```

Consequences: The original's directory structure maps onto crates, so a unit
can always be found by its reference path in the upstream checkout. `osp-core` has no dependencies on the
other crates.

## ADR-006: The Rust binary owns the entry point from day one

Status: accepted (2026-12-08)

Context: A whole-app port must stay runnable while units move.

Decision: `src/game/app` is the front door and owns `main`. It starts with
argument handling (`--help`, `--version`) and grows subsystem by subsystem.
The C++ original is kept as an external reference checkout, not in this
repository (see `REFERENCE.md`).

Consequences: There is exactly one installable command, `openspades`, and the
Flatpak always installs the Rust binary.

## ADR-007: Resources are installed as files, paks come later

Status: superseded by ADR-011 (2026-12-08)

Context: The C++ build packs `Resources` into `.pak` files (zip archives)
with a custom manifest.

Decision: The Flatpak installs the resource tree to
`/app/share/openspades/Resources` and the Rust file manager reads it
directly. The `.pak` loader is ported later for compatibility with existing
installations.

Consequences: Development is simpler and resource edits need no repack; the
pack format stays supported as a secondary backend.

## ADR-008: Keep the original math conventions

Status: accepted (2026-12-08)

Context: Every C++ subsystem assumes column-major `Matrix4` with the original
constructor argument order, `Quaternion(v.x, v.y, v.z, w)` layout, and `f32`
precision.

Decision: `osp-core::math` keeps those conventions and operation order,
including known quirks (for example `OBB3::get_distance_to` returns a squared
distance). `glam` is not used for the ported types.

Consequences: Ported code translates line by line without axis/order
mistakes, and tests can compare against the C++ implementation.

## ADR-009: wgpu 31 (Vulkan) + WGSL for rendering

Status: accepted (2026-12-08)

Context: The original renderer targets OpenGL 3.3 through `IGLDevice` and
GLEW. The port needs a modern, safe graphics API whose implementation is Rust,
while still using the system GPU driver.

Decision: Render with `wgpu` 31, trying the Vulkan backend first and then the
GL backend (OpenGL/GLES) when Vulkan is unavailable. Shaders are WGSL; the
original GLSL shaders are translated with `naga`. The window is a Wayland
surface from `winit`.

Consequences: Vulkan is a system driver, not linked game source, so the
100%-Rust rule holds. The render wave rewrites the GL pipeline instead of
compiling the original GLSL directly. OpenGL is no longer a supported target
except through wgpu's GL fallback.

## ADR-010: Latest stable Rust and crates; edition 2024

Status: accepted (2026-12-08)

Context: The user asked for the most modern stack available.

Decision: Use Rust edition 2024 and the latest stable versions of the
dependencies (`winit` 0.30, `wgpu` 31, `flate2` 1, `serde_json` 1, `png` 0.18,
`symphonia`/`opus-pure` for audio, `zip` 9 when the zip filesystem is ported).
The MSRV is 1.88, matching the newest codecs and `wgpu`.

Consequences: The Flatpak Rust SDK extension must be new enough; the GNOME 51
runtime's `org.freedesktop.Sdk.Extension.rust-stable` provides it. Beta crates
(winit 0.31) are avoided until they reach a stable release.

## ADR-011: No bundled assets; the world is procedural

Status: accepted (2026-12-08)

Context: The user requires the most free/libre project possible and no assets
from the original repository. OpenSpades assets are GPL or non-free; bundling
them mixes licensing and ties the port to upstream data.

Decision: Ship no assets at all. `GameMap::procedural()` generates the world,
its colors and materials in Rust. Textures, models, sounds and localization
catalogs are absent until free-culture, GPL-compatible replacements exist.

Consequences: The game is fully self-contained code. Visuals are placeholder
quality, which the user explicitly accepts. Any future asset must carry a
free-culture license and attribution.

## ADR-012: The port stays GPL-3.0-or-later

Status: superseded by ADR-014

Context: This is a translation of the GPL-3.0-or-later OpenSpades source.

Decision: License the port under GPL-3.0-or-later, keep the GPL text in
`LICENSE.md`, and record attribution in `NOTICE.md`. Do not relicense it as MIT.

Consequences: The project remains free/libre and legally redistributable.
A permissive license would require a clean-room reimplementation with no
access to the GPL source, which this port is not.

## ADR-013: Synthesize all audio in Rust; no sound assets

Status: accepted (2026-12-08)

Context: The original ships 146 Opus sound files (guns, footsteps, UI,
feedback). The user wants no assets and the most free build possible, and
procedural synthesis is cheaper than decoding and streaming samples.

Decision: `osp-audio::synth` generates every sound from deterministic noise,
oscillators, one-pole filters and envelopes. The game does not need Opus or
any sample file. `osp-codec` keeps WAV support and an optional `opus` feature
for user-supplied audio, disabled by default.

Consequences: The binary has no audio assets, no Opus dependency and no
decoding cost. Sounds are synthetic/placeholder by design; free-culture
sample packs or user mods can be added later behind the optional codec
feature.

## ADR-014: The combined port is distributed under GPL-3.0

Status: accepted (2026-12-08)

Context: The server is a Rust port derived from piqueserver, which is
licensed under GPL-3.0 (version 3, without an "or later" grant). OpenSpades is
GPL-3.0-or-later. A combined derivative work must satisfy both.

Decision: Distribute the whole repository under GPL-3.0. Change Cargo
metadata and AppStream to GPL-3.0, and state in README/NOTICE that the port is
derived from both OpenSpades and piqueserver.

Consequences: ADR-012 is superseded. OpenSpades-derived parts remain available
under GPL-3.0-or-later, but the combined distribution is GPL-3.0.

## ADR-015: GPU shaders are WGSL, embedded in the binary

Status: accepted (2026-12-08)

Context: The renderer uses wgpu 31. A GPU needs vertex and fragment programs,
and wgpu's native input language is WGSL (WebGPU Shading Language), a W3C
standard. The project requires no C/C++ or assembly in the build and no
bundled assets.

Decision: Keep the five small procedural shaders (`shader.wgsl`,
`effects.wgsl`, `overlay.wgsl`, `sky.wgsl`, `water.wgsl`, 242 lines total) as
WGSL text embedded with `include_str!`. wgpu compiles them with naga, which is
written in Rust. No shader compiler, C compiler or external toolchain is
installed or invoked; the shaders are code, not game assets, and are not
loaded from disk.

Consequences: The build stays `cargo` + `rustc` only and links no C/C++.
Alternatives were rejected: GLSL ties the renderer to OpenGL, rust-gpu
(Rust to SPIR-V) is experimental and needs a nightly toolchain, hand-building
naga IR is impractical, and a software renderer loses GPU performance.

## ADR-016: The workspace is `src/game` plus `src/server`

Status: accepted (2026-12-08)

Context: The client and its engine crates lived in `src/crates`, while the
authoritative server lived in `src/server`. The two names described the same
kind of thing, which made the layout read as if the server were outside the
crates and the game crates were a generic library shelf.

Decision: Rename `src/crates` to `src/game` and keep `src/server` as the
authoritative server package. Both are workspace members; the package names
(`osp-core`, `osp-client`, `osp-server`, `openspades`, ...) do not change.
The server's path dependencies point at `../game/*`.

Consequences: The layout states the split directly: `src/game` is the client
and shared engine, `src/server` is the authoritative server and bots. No build
script or Flatpak path depended on the old directory name.
