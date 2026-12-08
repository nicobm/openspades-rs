# Port rules

Behavior the port must keep, learned from corrections. Read before changing a
unit; add a rule whenever the user corrects behavior.

1. Keep the original's operation order and `f32` precision in math that feeds
   gameplay, physics or rendering. Do not "improve" a formula while porting.
2. Keep the original's known quirks until a change is approved separately
   (for example `OBB3::get_distance_to` returns a squared distance).
3. `Matrix4` is column-major and its constructors take arguments in the C++
   order (`m00, m10, m20, m30, m01, ...`).
4. Where the C++ code throws (`SPRaise`), return `Err(CoreError)`. Do not
   panic, `unwrap` or `expect` on an input the original rejects.
5. Error message text is part of the behavior: keep the original wording and
   formatting (including `%s`-style values already substituted).
6. Do not add C/C++/assembly code, build scripts, or `*-sys` crates that
   compile C/C++. Inline assembly and SIMD are Rust (`std::arch`) or portable
   Rust. `build.py` and `agent_tools/*.py` (Python) are the only non-Rust files, and
   they are build/developer tooling only.
7. No `.as`/AngelScript at run time: UI and skins are Rust.
8. Resources are read from the installed `Resources` directory; keep the
   original file names and formats so existing data keeps working.
9. The Flatpak must remain installable with `python3 build.py`, including on
   hosts that only have toolbox or distrobox.
- The game is Wayland-only: no X11 paths, features, or Flatpak permissions.
- Rendering uses wgpu 31 with the Vulkan backend and WGSL shaders; OpenGL/glow is not the target.
- Use Rust edition 2024 and the latest stable crate versions; avoid beta crates.
- SDL3 must not be used: it is C and breaks the pure-Rust requirement.
- The game binary must not link C/C++ libraries; system GPU/audio drivers are allowed at run time only.
- With Z up and forward `f`, the right axis is `f × up`. `Player::right`,
  `Camera::right` and the audio listener's right must all use that basis;
  otherwise A/D strafing, mouse X and stereo panning come out inverted.
- The port's world is Z-up: terrain height and the renderer's `up` increase
  with z. Gravity is `-Z`, a jump is `+Z`, and spawns sit above the terrain
  top. When porting a z-down formula from OpenSpades, flip its vertical signs
  and update its tests instead of mixing conventions.
- Before implementing any behavior, read the matching C++ source in the
  yvt/openspades checkout (`Sources/...`; locally at
  `/home/vm/Proyectos/openspades`) and port its constants, order of operations
  and edge cases to Rust. The C++ is the reference even when the Rust
  architecture differs.
