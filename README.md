# openspades-rs _(openspades)_

OpenSpades, rewritten in Rust

Independent pure-Rust port of OpenSpades (a voxel FPS compatible with **Ace of Spades 0.75**) and piqueserver for Linux. The repository is named `openspades-rs`; the Cargo package and client binary are `openspades`.

## Background

OpenSpades RS includes destructible voxel terrain, Capture the Flag and Territory Control, a `wgpu` Vulkan renderer with OpenGL fallback, synthesized audio, and a standalone ENet/UDP server. Everything is generated procedurally: the repo contains no maps, textures, models, sounds, or original assets.

## Install

Dependencies: a Linux Wayland desktop, Vulkan (or OpenGL fallback), PipeWire/PulseAudio, and Rust 1.88+.

```bash
cargo build --release
cargo run --release -p openspades
```

Optional Flatpak build:

```bash
flatpak-builder --user --install --force-clean build-dir flatpak/io.github.nicobm.OpenSpadesRs.yml
```

## Usage

```bash
cargo run --release -p openspades
cargo run -p osp-server --bin openspades-server -- --port 32887 --bots 10 --mode ctf
cargo run --release -p openspades -- --connect aos://127.0.0.1:32887:0.75
```

Basic controls: `WASD` move, `Space` jump, mouse attack/aim, `1`–`4` tools, `Tab` scoreboard. Use `--headless` to render a PNG without a window.

## Technologies

- 100% Rust (Edition 2021), including tools; no C/C++ or `*-sys` crates.
- `winit` (Wayland-only) and `wgpu` (Vulkan primary, OpenGL fallback).
- Pure-Rust ENet implementation and Ace of Spades 0.75 protocol.
- Procedural audio (`cpal`), `flate2` pure-Rust backend, embedded WGSL shaders.

## Thanks

- [OpenSpades](https://github.com/yvt/openspades) by yvt and contributors (GPL-3.0-or-later).
- [piqueserver](https://github.com/piqueserver/piqueserver) contributors (GPL-3.0).
- Ace of Spades 0.75, pyspades, and pysnip contributors.
- [ENet](https://github.com/lsalzman/enet) by Lee Salzman and contributors (MIT).

## Contributing

Questions and pull requests are welcome in [GitHub Issues](https://github.com/nicobm/openspades-rs/issues). Read [`AGENTS.md`](AGENTS.md), keep the game pure Rust with no bundled assets, and make sure formatting, Clippy, and the workspace tests pass.

## License

GPL-3.0-only (combined work derived from OpenSpades GPL-3.0-or-later and piqueserver GPL-3.0). See [LICENSE.md](LICENSE.md) and [NOTICE.md](NOTICE.md). © 2026 nicobm and contributors.
