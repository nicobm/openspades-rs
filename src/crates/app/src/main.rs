//! OpenSpades entry point (Rust port).
//!
//! The original entry point lives in `Sources/Gui/Main.cpp`. This binary owns
//! the process, runs the Wayland + Vulkan render loop and drives the local
//! `World`/`Player` simulation. Subsystems are moved over wave by wave and
//! recorded in `src/MAP.md`.
//!
//! `--headless` renders one frame offscreen (no window) and writes a PNG, which
//! is what CI and low-resource development machines use.

use std::collections::HashSet;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{DeviceEvent, ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

use osp_audio::device::AudioEngine;
use osp_audio::synth::Sfx;
use osp_client::{
    BuildFailureReason, GameMap, PlayerInput, ToolType, WeaponInput, WeaponType, WorldListener,
};
use osp_core::bitmap::Bitmap;
use osp_core::math::{IntVector3, Vector3};
use osp_render::camera::Camera;
use osp_render::device::Gpu;
use osp_render::models::{PlayerModel, WeaponKind};
use osp_render::renderer::{Region, Renderer};
use osp_ui::{BitmapFont, Hud};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const FIXED_DT: f32 = 1.0 / 60.0;
/// The HUD bitmap never gets smaller than this, so the layout stays readable
/// on tiny windows; the overlay pass stretches it to the real viewport.
const MIN_HUD_WIDTH: u32 = 640;
const MIN_HUD_HEIGHT: u32 = 360;
const HUD_MARGIN: i32 = 10;

fn print_help(program: &str) {
    println!("Usage: {program} [OPTIONS]");
    println!();
    println!("OpenSpades — open-source voxel shooter (Rust port)");
    println!();
    println!("Options:");
    println!("  -h, --help              Show this help and exit");
    println!("  -v, --version           Show the version and exit");
    println!("  --headless              Render one frame offscreen and exit");
    println!("  --output PATH           Headless PNG output (default openspades-headless.png)");
    println!("  --width N               Headless width (default 640)");
    println!("  --height N              Headless height (default 360)");
    println!("  --region N              Headless terrain region size (0 = full map, default 256)");
    println!("  --camera X,Y,Z,YAW,PITCH  Camera for the headless render");
    println!("  --audio-test            Play one synthesized sound and exit");
    println!();
    println!("Wayland only. WASD move, Space jump, Ctrl crouch, Shift sprint,");
    println!("V sneak, 1-4 tools, R reload, mouse look/fire, Esc quit.");
}

struct Options {
    headless: bool,
    audio_test: bool,
    output: PathBuf,
    width: u32,
    height: u32,
    region: Option<Region>,
    camera: Camera,
}

impl Default for Options {
    fn default() -> Self {
        let mut camera = Camera::default();
        camera.position = Vector3::make(256.0, 256.0, 70.0);
        camera.yaw = std::f32::consts::PI * 0.5;
        camera.pitch = -0.35;
        Self {
            headless: false,
            audio_test: false,
            output: PathBuf::from("openspades-headless.png"),
            width: 640,
            height: 360,
            region: Some((128, 128, 256, 256)),
            camera,
        }
    }
}

fn parse_camera(value: &str) -> Result<Camera, String> {
    let parts: Vec<f32> = value
        .split(',')
        .map(|part| part.trim().parse::<f32>())
        .collect::<Result<_, _>>()
        .map_err(|_| format!("invalid camera: {value}"))?;
    if parts.len() != 5 {
        return Err(format!("--camera needs X,Y,Z,YAW,PITCH: {value}"));
    }
    Ok(Camera {
        position: Vector3::make(parts[0], parts[1], parts[2]),
        yaw: parts[3],
        pitch: parts[4],
        ..Default::default()
    })
}

fn parse_options(args: &[String]) -> Result<Options, String> {
    let mut options = Options::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--headless" => options.headless = true,
            "--audio-test" => options.audio_test = true,
            "--output" => {
                i += 1;
                options.output = PathBuf::from(
                    args.get(i)
                        .ok_or_else(|| "--output needs a path".to_owned())?,
                );
            }
            "--width" => {
                i += 1;
                options.width = args
                    .get(i)
                    .ok_or_else(|| "--width needs a number".to_owned())?
                    .parse()
                    .map_err(|_| "--width must be a number".to_owned())?;
            }
            "--height" => {
                i += 1;
                options.height = args
                    .get(i)
                    .ok_or_else(|| "--height needs a number".to_owned())?
                    .parse()
                    .map_err(|_| "--height must be a number".to_owned())?;
            }
            "--region" => {
                i += 1;
                let size: i32 = args
                    .get(i)
                    .ok_or_else(|| "--region needs a number".to_owned())?
                    .parse()
                    .map_err(|_| "--region must be a number".to_owned())?;
                options.region = if size <= 0 {
                    None
                } else {
                    let half = size / 2;
                    Some((256 - half, 256 - half, size, size))
                };
            }
            "--camera" => {
                i += 1;
                options.camera = parse_camera(
                    args.get(i)
                        .ok_or_else(|| "--camera needs a value".to_owned())?,
                )?;
            }
            other => return Err(format!("unknown argument: {other}")),
        }
        i += 1;
    }
    Ok(options)
}

// ---------------------------------------------------------------------------
// World event -> audio bridge
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
enum SoundKind {
    Sfx(Sfx),
    WeaponFire,
}

#[derive(Debug, Clone, Copy)]
struct SoundEvent {
    kind: SoundKind,
    player: Option<i32>,
}

#[derive(Clone)]
struct AudioQueue {
    events: Arc<Mutex<Vec<SoundEvent>>>,
}

impl AudioQueue {
    fn push(&self, kind: SoundKind, player: Option<i32>) {
        self.events
            .lock()
            .unwrap()
            .push(SoundEvent { kind, player });
    }
}

impl WorldListener for AudioQueue {
    fn player_made_footstep(&mut self, player_id: i32) {
        self.push(SoundKind::Sfx(Sfx::Footstep), Some(player_id));
    }

    fn player_landed(&mut self, player_id: i32, hurt: bool) {
        self.push(
            SoundKind::Sfx(if hurt { Sfx::Hit } else { Sfx::Footstep }),
            Some(player_id),
        );
    }

    fn player_fired_weapon(&mut self, player_id: i32) {
        self.push(SoundKind::WeaponFire, Some(player_id));
    }

    fn player_dry_fired_weapon(&mut self, player_id: i32) {
        self.push(SoundKind::Sfx(Sfx::UiClick), Some(player_id));
    }

    fn player_reloading_weapon(&mut self, player_id: i32) {
        self.push(SoundKind::Sfx(Sfx::Reload), Some(player_id));
    }

    fn player_reloaded_weapon(&mut self, player_id: i32) {
        self.push(SoundKind::Sfx(Sfx::Reload), Some(player_id));
    }

    fn player_threw_grenade(&mut self, player_id: i32, _grenade: Option<&osp_client::Grenade>) {
        self.push(SoundKind::Sfx(Sfx::UiClick), Some(player_id));
    }

    fn player_hit_block_with_spade(
        &mut self,
        player_id: i32,
        _hit_pos: Vector3,
        _block_pos: IntVector3,
        _normal: IntVector3,
    ) {
        self.push(SoundKind::Sfx(Sfx::BlockDestroy), Some(player_id));
    }

    fn bullet_hit_block(&mut self, _hit_pos: Vector3, _block_pos: IntVector3, _normal: IntVector3) {
        self.push(SoundKind::Sfx(Sfx::BlockDestroy), None);
    }

    fn grenade_exploded(&mut self, _grenade: &osp_client::Grenade) {
        self.push(SoundKind::Sfx(Sfx::Explosion), None);
    }

    fn local_player_hurt(
        &mut self,
        _hurt_type: osp_client::HurtType,
        _source_given: bool,
        _source: Vector3,
    ) {
        self.push(SoundKind::Sfx(Sfx::Hit), None);
    }

    fn local_player_build_error(&mut self, _reason: BuildFailureReason) {
        self.push(SoundKind::Sfx(Sfx::UiClick), None);
    }
}

// ---------------------------------------------------------------------------
// Graphics / game state
// ---------------------------------------------------------------------------

fn tool_name(tool: ToolType) -> &'static str {
    match tool {
        ToolType::Spade => "SPADE",
        ToolType::Block => "BLOCK",
        ToolType::Weapon => "WEAPON",
        ToolType::Grenade => "GRENADE",
    }
}

/// Maps the gameplay tool/weapon pair to the procedural model to draw.
fn model_weapon(weapon: WeaponType, tool: ToolType) -> WeaponKind {
    match tool {
        ToolType::Spade => WeaponKind::Spade,
        ToolType::Block => WeaponKind::Block,
        ToolType::Grenade => WeaponKind::Grenade,
        ToolType::Weapon => match weapon {
            WeaponType::Rifle => WeaponKind::Rifle,
            WeaponType::Smg => WeaponKind::Smg,
            WeaponType::Shotgun => WeaponKind::Shotgun,
        },
    }
}

struct Graphics {
    window: Arc<Window>,
    gpu: Gpu,
    renderer: Renderer,
    audio: Option<AudioEngine>,
    audio_queue: Arc<Mutex<Vec<SoundEvent>>>,
    game: osp_server::LocalMatch,
    camera: Camera,
    hud: Hud,
    hud_bitmap: Option<Bitmap>,
    last_frame: Instant,
    step_accumulator: f32,
    cursor_grabbed: bool,
}

impl Graphics {
    fn new(
        gpu: Gpu,
        window: Arc<Window>,
        game: osp_server::LocalMatch,
        audio_queue: Arc<Mutex<Vec<SoundEvent>>>,
        renderer: Renderer,
    ) -> Result<Self, String> {
        let audio = match AudioEngine::new() {
            Ok(engine) => {
                eprintln!("audio: {} Hz, procedural synthesis", engine.sample_rate());
                Some(engine)
            }
            Err(err) => {
                eprintln!("audio unavailable: {err}");
                None
            }
        };

        let mut graphics = Self {
            window,
            gpu,
            renderer,
            audio,
            audio_queue,
            game,
            camera: Camera::default(),
            hud: Hud::new(),
            hud_bitmap: None,
            last_frame: Instant::now(),
            step_accumulator: 0.0,
            cursor_grabbed: false,
        };
        graphics.sync_camera();
        graphics.grab_cursor();
        Ok(graphics)
    }

    fn sync_camera(&mut self) {
        if let Some(eye) = self.game.local_eye() {
            self.camera.position = eye;
        }
        if let Some(front) = self.game.local_front() {
            let front = front.normalize();
            self.camera.yaw = front.y.atan2(front.x);
            self.camera.pitch = front.z.clamp(-1.0, 1.0).asin();
        }
    }

    /// HUD bitmap size: the window size, but never below the minimum layout.
    fn hud_size(&self) -> (usize, usize) {
        let (width, height) = self.gpu.size();
        (
            width.max(MIN_HUD_WIDTH) as usize,
            height.max(MIN_HUD_HEIGHT) as usize,
        )
    }

    /// Allocates the HUD bitmap (or recreates it after a resize) and clears it
    /// to transparent. Returns `false` when no bitmap could be allocated.
    fn prepare_hud_bitmap(&mut self) -> bool {
        let (width, height) = self.hud_size();
        let matches = self
            .hud_bitmap
            .as_ref()
            .is_some_and(|bitmap| bitmap.width() == width && bitmap.height() == height);
        if !matches {
            match Bitmap::new(width, height) {
                Ok(bitmap) => {
                    // Keep the 5x7 code-defined font readable at 720p and up.
                    let scale = height / MIN_HUD_HEIGHT as usize;
                    self.hud.font = BitmapFont::with_scale(scale.clamp(1, 3));
                    self.hud_bitmap = Some(bitmap);
                }
                Err(err) => {
                    eprintln!("hud: could not allocate a {width}x{height} bitmap: {err}");
                    self.hud_bitmap = None;
                    return false;
                }
            }
        }
        if let Some(bitmap) = self.hud_bitmap.as_mut() {
            bitmap.pixels_mut().fill(0);
        }
        true
    }

    /// Repaints the local match HUD for the current frame.
    fn refresh_hud(&mut self) {
        if !self.prepare_hud_bitmap() {
            return;
        }

        self.hud.health = self.game.local_health().unwrap_or(0).max(0);
        self.hud.max_health = self.hud.max_health.max(1);
        if let Some((clip, stock)) = self.game.local_ammo() {
            self.hud.clip = clip.max(0) as u32;
            self.hud.stock = stock.max(0) as u32;
        }
        self.hud.blocks = self.game.local_blocks().unwrap_or(0).max(0) as u32;
        self.hud.grenades = self.game.local_grenades().unwrap_or(0).max(0) as u32;
        self.hud.alive = self
            .game
            .local_player()
            .map(|player| player.is_alive())
            .unwrap_or(false);

        let tool = self.game.local_tool();
        let font = self.hud.font;
        let accent = self.hud.accent;
        let Some(bitmap) = self.hud_bitmap.as_mut() else {
            return;
        };

        // Health, ammo, blocks, grenades, alive status and the crosshair.
        self.hud.draw(bitmap);

        // The Hud model has no tool field, so the selected tool is a small
        // extra label drawn with the same font.
        if let Some(tool) = tool {
            let label = format!("TOOL {}", tool_name(tool));
            font.draw_text(bitmap, HUD_MARGIN, HUD_MARGIN, &label, accent);
        }
    }

    fn update_world(
        &mut self,
        keys: &HashSet<KeyCode>,
        mouse_primary: bool,
        mouse_secondary: bool,
        dt: f32,
    ) {
        let input = PlayerInput {
            move_forward: keys.contains(&KeyCode::KeyW),
            move_backward: keys.contains(&KeyCode::KeyS),
            move_left: keys.contains(&KeyCode::KeyA),
            move_right: keys.contains(&KeyCode::KeyD),
            jump: keys.contains(&KeyCode::Space),
            crouch: keys.contains(&KeyCode::ControlLeft) || keys.contains(&KeyCode::ControlRight),
            sneak: keys.contains(&KeyCode::KeyV),
            sprint: keys.contains(&KeyCode::ShiftLeft) || keys.contains(&KeyCode::ShiftRight),
        };
        let weapon_input = WeaponInput {
            primary: mouse_primary,
            secondary: mouse_secondary,
        };

        if let Err(err) = self.game.set_input(input, weapon_input) {
            eprintln!("input error: {err}");
        }

        self.step_accumulator = (self.step_accumulator + dt.min(0.1)).min(0.25);
        let mut steps = 0;
        while self.step_accumulator >= FIXED_DT && steps < 8 {
            if let Err(err) = self.game.advance(FIXED_DT) {
                eprintln!("simulation error: {err}");
            }
            self.step_accumulator -= FIXED_DT;
            steps += 1;
        }

        let dirty = self.game.client_world_mut().take_dirty_chunks();
        if !dirty.is_empty() {
            if let Some(map) = self.game.client_world().map() {
                self.renderer
                    .update_dirty_chunks(&self.gpu.device, map, &dirty);
            }
        }

        self.sync_camera();
        self.drain_audio();
    }

    /// All visible player models from the client world, excluding the local
    /// player (drawn as the first-person viewmodel instead).
    fn collect_player_models(&self) -> Vec<PlayerModel> {
        let world = self.game.client_world();
        let local = world.local_player_index();
        let mut models = Vec::new();
        for index in 0..world.num_player_slots() {
            if Some(index) == local {
                continue;
            }
            let Some(player) = world.get_player(index) else {
                continue;
            };
            let position = player.position();
            let mut model = PlayerModel::new(position, player.front(), player.team_id());
            model.alive = player.is_alive();
            model.crouch = player.input().crouch;
            model.weapon = model_weapon(player.weapon_type(), player.tool());
            // Position-derived pose: limbs swing as the player moves.
            model.walk_phase = position.x * 1.3 + position.y * 1.1;
            models.push(model);
        }
        models
    }

    /// Weapon shown in the local player's hands, when they are alive.
    fn local_viewmodel(&self) -> Option<WeaponKind> {
        self.game
            .local_player()
            .filter(|player| player.is_alive())
            .map(|player| model_weapon(player.weapon_type(), player.tool()))
    }

    fn spatial(&self, player: Option<i32>) -> (f32, f32) {
        let world = self.game.client_world();
        let Some(local_index) = world.local_player_index() else {
            return (0.0, 0.7);
        };
        let Some(local) = world.get_player(local_index) else {
            return (0.0, 0.7);
        };
        let Some(id) = player else {
            return (0.0, 0.7);
        };
        if id as usize == local_index {
            return (0.0, 0.8);
        }
        let Some(other) = world.get_player(id as usize) else {
            return (0.0, 0.7);
        };
        let rel = other.position() - local.position();
        let distance = rel.length();
        let pan = if distance > 0.01 {
            (Vector3::dot(rel, local.right()) / distance).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let gain = (1.0 / (1.0 + distance * 0.12)).clamp(0.05, 1.0);
        (pan, gain)
    }

    fn drain_audio(&mut self) {
        let events: Vec<SoundEvent> = self.audio_queue.lock().unwrap().drain(..).collect();
        let mut sounds = Vec::with_capacity(events.len());
        for event in events {
            let sfx = match event.kind {
                SoundKind::Sfx(sfx) => sfx,
                SoundKind::WeaponFire => match event.player {
                    Some(id) => self
                        .game
                        .client_world()
                        .get_player(id as usize)
                        .map(|player| match player.weapon_type() {
                            WeaponType::Rifle => Sfx::RifleShot,
                            WeaponType::Smg => Sfx::SmgShot,
                            WeaponType::Shotgun => Sfx::ShotgunShot,
                        })
                        .unwrap_or(Sfx::RifleShot),
                    None => Sfx::RifleShot,
                },
            };
            let (pan, gain) = self.spatial(event.player);
            sounds.push((sfx, gain, pan));
        }
        let Some(audio) = self.audio.as_mut() else {
            return;
        };
        for (sfx, gain, pan) in sounds {
            audio.play(sfx, gain, pan);
        }
    }

    fn turn_local_player(&mut self, longitude: f32, latitude: f32) {
        // The camera reads the authoritative player, so turn it on the server.
        let index = self.game.local_player_id() as usize;
        let _ = self
            .game
            .server_mut()
            .world_mut()
            .with_player_mut(index, |player, _world| {
                player.turn(longitude, latitude);
            });
    }

    fn grab_cursor(&mut self) {
        // Wayland compositors may refuse Locked; Confined is the fallback.
        let grabbed = self
            .window
            .set_cursor_grab(CursorGrabMode::Locked)
            .or_else(|_| self.window.set_cursor_grab(CursorGrabMode::Confined))
            .is_ok();
        if grabbed {
            self.window.set_cursor_visible(false);
        }
        self.cursor_grabbed = grabbed;
    }
}

// ---------------------------------------------------------------------------
// Headless / audio smoke tests
// ---------------------------------------------------------------------------

fn run_audio_test() -> Result<(), String> {
    let mut audio = AudioEngine::new()?;
    audio.play(Sfx::RifleShot, 1.0, 0.0);
    std::thread::sleep(Duration::from_millis(700));
    println!(
        "audio: played a synthesized rifle shot at {} Hz",
        audio.sample_rate()
    );
    Ok(())
}

fn run_headless(options: &Options) -> Result<(), String> {
    let map = GameMap::procedural();
    let start = Instant::now();
    let image = osp_render::headless::render(
        &map,
        options.width,
        options.height,
        &options.camera,
        options.region,
    )?;

    let mut pixels = Vec::with_capacity((image.width * image.height) as usize);
    for chunk in image.rgba.chunks_exact(4) {
        pixels.push(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    let bitmap =
        osp_core::bitmap::Bitmap::from_pixels(image.width as usize, image.height as usize, pixels)
            .map_err(|e| e.to_string())?;
    let png = osp_codec::image::encode_image(&bitmap, osp_codec::image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    std::fs::write(&options.output, &png)
        .map_err(|e| format!("could not write {}: {e}", options.output.display()))?;

    let mut unique = std::collections::HashSet::new();
    for chunk in image.rgba.chunks_exact(4) {
        unique.insert(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    println!(
        "headless {}x{}: {} unique colors, {} bytes PNG -> {} ({:.0} ms)",
        image.width,
        image.height,
        unique.len(),
        png.len(),
        options.output.display(),
        start.elapsed().as_secs_f64() * 1000.0
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// App
// ---------------------------------------------------------------------------

struct App {
    graphics: Option<Graphics>,
    keys: HashSet<KeyCode>,
    mouse_primary: bool,
    mouse_secondary: bool,
    camera: Camera,
}

impl App {
    fn new(camera: Camera) -> Self {
        Self {
            graphics: None,
            keys: HashSet::new(),
            mouse_primary: false,
            mouse_secondary: false,
            camera,
        }
    }

    fn create_graphics(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
        let attributes = Window::default_attributes()
            .with_title("OpenSpades")
            .with_inner_size(LogicalSize::new(1280.0, 720.0));
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .map_err(|e| format!("could not create a window: {e}"))?,
        );

        let gpu = Gpu::new(window.clone())?;
        eprintln!("GPU: {} — backend {:?}", gpu.info.name, gpu.info.backend);

        // No assets are bundled: the match is generated by code.
        eprintln!("using the procedural map (no assets bundled)");
        let mut game = osp_server::LocalMatch::new().map_err(|e| e.to_string())?;

        // Route authoritative world events (footsteps, shots, hits) to audio.
        let audio_queue = Arc::new(Mutex::new(Vec::new()));
        game.server_mut()
            .world_mut()
            .set_listener(Some(Box::new(AudioQueue {
                events: audio_queue.clone(),
            })));

        let renderer = Renderer::new(
            &gpu,
            game.client_world().map().expect("local match has a map"),
        )?;

        let graphics = Graphics::new(gpu, window, game, audio_queue, renderer)?;
        self.camera = graphics.camera;
        self.graphics = Some(graphics);
        eprintln!(
            "controls: WASD move, Space jump, Ctrl crouch, Shift sprint, V sneak, \
             1-4 tools, R reload, mouse fire, Esc quit"
        );
        Ok(())
    }

    fn select_tool(&mut self, tool: ToolType) {
        if let Some(graphics) = self.graphics.as_mut() {
            if let Err(err) = graphics.game.set_tool(tool) {
                eprintln!("could not select tool: {err}");
            }
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.graphics.is_none() {
            if let Err(err) = self.create_graphics(event_loop) {
                eprintln!("openspades: {err}");
                event_loop.exit();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(graphics) = self.graphics.as_mut() {
                    graphics.gpu.resize(size.width, size.height);
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    match event.state {
                        ElementState::Pressed => {
                            self.keys.insert(code);
                        }
                        ElementState::Released => {
                            self.keys.remove(&code);
                        }
                    }
                }
                if event.state == ElementState::Pressed {
                    if matches!(event.logical_key, Key::Named(NamedKey::Escape)) {
                        event_loop.exit();
                    }
                    match event.physical_key {
                        PhysicalKey::Code(KeyCode::Digit1) => self.select_tool(ToolType::Spade),
                        PhysicalKey::Code(KeyCode::Digit2) => self.select_tool(ToolType::Block),
                        PhysicalKey::Code(KeyCode::Digit3) => self.select_tool(ToolType::Weapon),
                        PhysicalKey::Code(KeyCode::Digit4) => self.select_tool(ToolType::Grenade),
                        PhysicalKey::Code(KeyCode::KeyR) => {
                            if let Some(graphics) = self.graphics.as_mut() {
                                if let Err(err) = graphics.game.reload() {
                                    eprintln!("reload error: {err}");
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let pressed = state == ElementState::Pressed;
                match button {
                    MouseButton::Left => {
                        self.mouse_primary = pressed;
                        if pressed {
                            if let Some(graphics) = self.graphics.as_mut() {
                                if !graphics.cursor_grabbed {
                                    graphics.grab_cursor();
                                }
                            }
                        }
                    }
                    MouseButton::Right => self.mouse_secondary = pressed,
                    _ => {}
                }
            }
            WindowEvent::RedrawRequested => {
                let now = Instant::now();
                let keys = &self.keys;
                let primary = self.mouse_primary;
                let secondary = self.mouse_secondary;
                if let Some(graphics) = self.graphics.as_mut() {
                    let dt = now
                        .duration_since(graphics.last_frame)
                        .as_secs_f32()
                        .min(0.1);
                    graphics.last_frame = now;
                    graphics.update_world(keys, primary, secondary, dt);
                    graphics.refresh_hud();
                    let players = graphics.collect_player_models();
                    let viewmodel = graphics.local_viewmodel();
                    let hud_bitmap = graphics.hud_bitmap.as_ref();
                    if let Err(err) = graphics.renderer.draw_with_players(
                        &mut graphics.gpu,
                        &graphics.camera,
                        &players,
                        viewmodel,
                        hud_bitmap,
                    ) {
                        eprintln!("openspades: render error: {err}");
                        event_loop.exit();
                    }
                }
            }
            _ => {}
        }
    }

    fn device_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _device_id: winit::event::DeviceId,
        event: DeviceEvent,
    ) {
        if let DeviceEvent::MouseMotion { delta } = event {
            if let Some(graphics) = self.graphics.as_mut() {
                if graphics.cursor_grabbed {
                    // Mouse X turns right; mouse Y turns down (winit Y is down).
                    graphics.turn_local_player(delta.0 as f32 * 0.0025, -(delta.1 as f32) * 0.0025);
                }
            }
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(graphics) = self.graphics.as_ref() {
            graphics.window.request_redraw();
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let program = args
        .first()
        .cloned()
        .unwrap_or_else(|| "openspades".to_owned());

    if args
        .iter()
        .skip(1)
        .any(|arg| arg == "-h" || arg == "--help")
    {
        print_help(&program);
        return ExitCode::SUCCESS;
    }
    if args
        .iter()
        .skip(1)
        .any(|arg| arg == "-v" || arg == "--version")
    {
        println!("OpenSpades {VERSION} (Rust)");
        return ExitCode::SUCCESS;
    }

    let options = match parse_options(&args[1..]) {
        Ok(options) => options,
        Err(err) => {
            eprintln!("openspades: {err}");
            eprintln!("Try '{program} --help' for more information.");
            return ExitCode::from(2);
        }
    };

    if options.audio_test {
        return match run_audio_test() {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("openspades: {err}");
                ExitCode::FAILURE
            }
        };
    }

    if options.headless {
        eprintln!("OpenSpades {VERSION} (Rust port, headless Vulkan/OpenGL)");
        return match run_headless(&options) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("openspades: {err}");
                ExitCode::FAILURE
            }
        };
    }

    eprintln!("OpenSpades {VERSION} (Rust port, Wayland + Vulkan/OpenGL)");
    let event_loop = match EventLoop::new() {
        Ok(event_loop) => event_loop,
        Err(err) => {
            eprintln!("openspades: could not create the Wayland event loop: {err}");
            return ExitCode::FAILURE;
        }
    };
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = App::new(options.camera);
    if let Err(err) = event_loop.run_app(&mut app) {
        eprintln!("openspades: event loop failed: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
