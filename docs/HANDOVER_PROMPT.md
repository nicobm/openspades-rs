# OpenSpades RS — handover prompt for the next session

This document tells a fresh agent/session where the port stands and what to do
next. Read it before changing code. All paths are relative to the repository
root.

## Project constraints (do not violate)

- Pure Rust game. No C/C++, no assembly, no `*-sys` crate that compiles C/C++.
  System GPU/audio drivers are used at run time only.
- No bundled assets. The world, models, UI font and sounds are generated in
  code. Do not copy maps, textures, sounds or AngelScript files from the
  original repository.
- Wayland only. Vulkan is preferred; wgpu's OpenGL backend is the fallback.
- GPL-3.0 (combined port; piqueserver is GPL-3.0). Keep `LICENSE.md` and
  `NOTICE.md`.
- `build.py` is only the end-user Flatpak. `agent_tools/` is native
  development/testing tooling (Python). No other scripting languages.
- Low-RAM VM: build/test with `--jobs 1` and no debuginfo.

## Build and play

```bash
# native developer build + windowed local match
./agent_tools/playtest.py

# native build/test
./agent_tools/build_native.py --jobs 1
./agent_tools/test.py

# headless PNG render
./src/target/release/openspades --headless --width 640 --height 360 \
  --region 192 --output /tmp/openspades.png

# end-user Flatpak
python3 build.py
flatpak run io.github.nicobm.OpenSpadesRs
```

The game starts at a menu (`Play`, `Preferences`, `Quit`). `Play` starts a
local CTF match against bots. `Esc` returns to the menu.

## Where things are

- `src/` — Rust workspace (`Cargo.toml`); crates under `src/game/`.
- `src/server/` — authoritative server: `LocalServer` (in-process), `network`
  (ENet/UDP sessions), `bin/openspades-server.rs`, and bots in `src/server/bots/`.
- `src/game/core` — math, strings, CP437, bitmap, voxel, streams, deflate,
  settings, logging, i18n, CPUID, threads, dispatch, semaphore.
- `src/game/client` — map, loader, world, player, weapons, grenades,
  CTF/TC modes, scene, local entities (corpses, tracers, casings, particles,
  smoke, falling blocks).
- `src/game/codec` — PNG/JPEG/TGA/WAV; optional Opus feature.
- `src/game/net` — AoS 0.75/0.76 packet codec, server decoder, WorldSync,
  NetClient orchestration.
- `src/game/enet` — pure-Rust ENet: wire codec, range coder, client state
  machine.
- `src/game/audio` — procedural synth, mixer, spatialization, pure-Rust `oxisound-pulse` output (PulseAudio/PipeWire).
- `src/game/render` — wgpu 31: terrain chunks, models/viewmodel, effects,
  sky, water, HUD overlay, headless render.
- `src/game/ui` — code-defined bitmap font, views, HUD, menu, console, chat,
  preferences, server list.
- `src/game/app` — Wayland window, menu/playing flow, LocalMatch, HUD.

Port plan and status: `src/MAP.md`. Decisions: `src/DECISIONS.md`. Behavior
rules: `src/RULES.md`. Reference checkout: `src/REFERENCE.md`.

## Current state

As of the last handover update:

- **428 tests passing** with `cargo test --workspace -j1`, no warnings.
- Single-player local match with bots, CTF/TC rules, captures, rounds,
  respawns, HUD, menu, chat/console/preferences, procedural player/viewmodel,
  block cursor, effects, sky, water and 3D audio.
- Networking code (AoS + ENet + NetClient) is implemented and was validated
  live against piqueserver 1.4.2 (0.75): handshake, map download, StateData,
  join and in-game packets. See `src/game/net/examples/probe.rs`.
- The standalone Rust server is implemented and validated against our own
  `NetClient` and probe: ENet handshake, map download, join, movement, blocks
  and chat.
- The app can now join a remote server: `--connect aos://host:port:0.75` or
  the `Connect` menu entry with an address editor, a map-download screen and
  remote input/actions. The local match remains the offline mode.
- Team/weapon selection works from the menu and `--team`/`--weapon`; the
  server defaults to the compact 64x64 island (`--map full` for the large
  world). Bots aim only at visible enemies, separate, and recover when stuck.
- The client was validated live against piqueserver 1.4.2 (0.75).
- Damage feedback, death/limbo screen and the `Tab` scoreboard are done.

## What to do next, in order

1. **Remote play polish**: team/weapon selection before join, mid-session map
   changes and reconnect, an adaptive jitter buffer, and a remote-server
   browser in the menu.
2. **Local match polish**:
   - per-weapon procedural models and muzzle flash,
   - map objects/intel/checkpoint visuals,
   - team/class selection and capture notifications,
   - death/respawn flow feedback,
   - fix bugs found by playing with `playtest.py`.
3. **Audio coverage**: more synthesized events (reload stages, footsteps
   variants, water, ambient), low-pass/occlusion if cheap.
4. **UI/settings**: persist preferences to the config file, key bindings,
   localization strings generated in code (no asset files).
5. **Packaging/CI**: test `build.py` Flatpak end to end, add CI for
   `cargo test --workspace -j1` and headless render.

## Known gaps

- The world is Z-up in the map, renderer and physics, and VOXLAP save/load
  flips z at the boundary. Water sits at the Z-up bottom (z = 0).
- Connecting to a stock piqueserver map assumes the original z-down position
  convention; converting remote positions at the network boundary is pending.
- The local match and server default to the compact 64x64 island; pass
  `--map full` to use the full procedural world.

## Deferred — do NOT implement yet

These advanced renderer features are intentionally postponed until the local
match and basic UI are finished:

- shadow maps (basic/sparse), ambient occlusion (SSAO),
- bloom, FXAA, temporal AA,
- depth of field, camera blur,
- lens flare, lens dust, color correction, nonlinearize,
- radiosity/soft-lit sprites,
- advanced water/refraction.

Do not start these in the next session unless the user explicitly asks. When
they are requested, port them one pass at a time and keep the existing
terrain/model/effect/sky/water/HUD order working.

## Verification checklist for every change

- `cargo fmt` on touched files only (do not reflow unrelated crates).
- `cargo check -p openspades` with no warnings.
- `cargo test --workspace -j1` (or the affected crates) and keep the count
  from dropping.
- Render changes: also run the headless render and inspect the PNG.
- Do not add assets or non-Rust source.
