//! OpenSpades entry point (Rust port).
//!
//! The original entry point lives in `Sources/Gui/Main.cpp`. This binary owns
//! the process, runs the Wayland + Vulkan render loop and drives the local
//! `World`/`Player` simulation. Subsystems are moved over wave by wave and
//! recorded in `src/MAP.md`.
//!
//! `--headless` renders one frame offscreen (no window) and writes a PNG, which
//! is what CI and low-resource development machines use.

#![forbid(unsafe_code)]

mod session;

use std::collections::HashSet;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{DeviceEvent, ElementState, Ime, KeyEvent, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

use osp_audio::device::AudioEngine;
use osp_audio::spatial::{Listener, spatialize};
use osp_audio::synth::Sfx;
use osp_client::{
    BlockActionType, BlockHitAction, BuildFailureReason, FallingBlock, GameMap, Grenade, GunCasing,
    HitType, LocalEntity, LocalEntityList, ParticleSpriteEntity, PlayerInput, SmokeSpriteEntity,
    SmokeType, ToolType, Tracer, WeaponInput, WeaponType, WorldListener, game_mode::CtfGameMode,
    game_mode::TcGameMode,
};
use osp_core::bitmap::Bitmap;
use osp_core::math::{IntVector3, Vector3, Vector4, sample_random_float};
use osp_net::NetEvent;
use osp_render::camera::Camera;
use osp_render::device::Gpu;
use osp_render::effects::{
    EffectInstance, MuzzleFlash, block_axes, block_cursor_colored, muzzle_flash,
};
use osp_render::models::{
    MapObjectModel, PlayerModel, ViewmodelPose, WeaponKind, team_color, viewmodel_muzzle_posed,
};
use osp_render::renderer::{Region, Renderer};
use osp_ui::{
    BindAction, BitmapFont, ChatKind, ChatLog, Color, Console, ConsoleKey, DamageFeedback, Hud,
    KeyBindings, Locale, Menu, MenuAction, MenuKey, Panel, PreferenceCategory, PreferenceItem,
    Preferences, Rect, Scoreboard, ServerEntry, ServerList, UiText, View,
};

use session::{GameSession, JoinOptions, SessionPhase};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const FIXED_DT: f32 = 1.0 / 60.0;
/// The HUD bitmap never gets smaller than this, so the layout stays readable
/// on tiny windows; the overlay pass stretches it to the real viewport.
const MIN_HUD_WIDTH: u32 = 640;
const MIN_HUD_HEIGHT: u32 = 360;
const HUD_MARGIN: i32 = 10;

/// Bullet speed used to turn the tracer trajectory into a visible streak
/// length (the client tracer multiplies it by its 1/100 s shutter time).
const BULLET_VELOCITY: f32 = 500.0;
/// Visual size of a spent casing sprite.
const CASING_SIZE: f32 = 0.06;
/// Fraction of a second a bullet impact particle survives.
const IMPACT_PARTICLE_LIFETIME: f32 = 0.35;

/// Audible radius of positional sounds, in world units.
const AUDIO_MAX_DISTANCE: f32 = 90.0;
/// Inverse-distance rolloff used for positional sounds.
const AUDIO_ROLLOFF: f32 = 0.12;
/// Gain used when there is no local listener (dead, map loading, menus).
const AUDIO_FALLBACK_GAIN: f32 = 0.7;

/// Display name used for the human player in local and remote matches.
const PLAYER_NAME: &str = "Player";

const TEAM_BLUE: i32 = 0;
const TEAM_GREEN: i32 = 1;

/// Builds the default in-app preferences model including the live language
/// selector (`en`/`es`).
fn build_preferences(locale: Locale) -> Preferences {
    let selected_lang = if locale == Locale::Spanish { 1 } else { 0 };
    Preferences::new(vec![
        PreferenceCategory::new("Game").with_item(PreferenceItem::choice(
            "language",
            "Language",
            ["English", "Espanol"],
            selected_lang,
        )),
    ])
}

/// Default local bookmarks shown in the Connect server browser.
fn default_server_list() -> ServerList {
    ServerList::from_entries(vec![
        ServerEntry::new(
            "aos://127.0.0.1:32887:0.75",
            "Local Server (default)",
            0,
            32,
            0,
        )
        .with_favorite(true),
        ServerEntry::new("aos://127.0.0.1:32888:0.75", "Local Server (alt)", 0, 32, 0),
    ])
}

/// Picks the built-in UI locale from standard POSIX environment variables.
fn detect_locale() -> Locale {
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(var)
            && !value.trim().is_empty()
        {
            return Locale::from_code(&value);
        }
    }
    Locale::English
}

/// Returns whether a `winit` physical key matches a `KeyBindings` key name.
fn key_code_matches(code: KeyCode, name: &str) -> bool {
    match name.trim().to_ascii_lowercase().as_str() {
        "w" => code == KeyCode::KeyW,
        "s" => code == KeyCode::KeyS,
        "a" => code == KeyCode::KeyA,
        "d" => code == KeyCode::KeyD,
        "v" => code == KeyCode::KeyV,
        "r" => code == KeyCode::KeyR,
        "t" => code == KeyCode::KeyT,
        "y" => code == KeyCode::KeyY,
        "e" => code == KeyCode::KeyE,
        "f" => code == KeyCode::KeyF,
        "q" => code == KeyCode::KeyQ,
        "c" => code == KeyCode::KeyC,
        "g" => code == KeyCode::KeyG,
        "1" => code == KeyCode::Digit1,
        "2" => code == KeyCode::Digit2,
        "3" => code == KeyCode::Digit3,
        "4" => code == KeyCode::Digit4,
        "space" => code == KeyCode::Space,
        "ctrl" => code == KeyCode::ControlLeft || code == KeyCode::ControlRight,
        "shift" => code == KeyCode::ShiftLeft || code == KeyCode::ShiftRight,
        "tab" => code == KeyCode::Tab,
        "backquote" | "`" => code == KeyCode::Backquote,
        "f1" => code == KeyCode::F1,
        "up" => code == KeyCode::ArrowUp,
        "down" => code == KeyCode::ArrowDown,
        "left" => code == KeyCode::ArrowLeft,
        "right" => code == KeyCode::ArrowRight,
        _ => false,
    }
}

/// Returns whether any pressed key satisfies `action` under `bindings`.
fn action_pressed(keys: &HashSet<KeyCode>, bindings: &KeyBindings, action: BindAction) -> bool {
    let name = bindings.get(action);
    keys.iter().any(|&code| key_code_matches(code, name))
}

/// Human-readable label for a team index (`0` = Blue, `1` = Green), matching
/// the names the server sends in `StateData`.
fn team_label(team: i32) -> &'static str {
    if team == TEAM_GREEN { "Green" } else { "Blue" }
}

/// The team used after pressing Enter on the `Team` row.
fn next_team(team: i32) -> i32 {
    if team == TEAM_GREEN {
        TEAM_BLUE
    } else {
        TEAM_GREEN
    }
}

fn parse_team(value: &str) -> Result<i32, String> {
    match value.to_ascii_lowercase().as_str() {
        "blue" => Ok(TEAM_BLUE),
        "green" => Ok(TEAM_GREEN),
        _ => Err(format!("--team must be blue or green: {value}")),
    }
}

/// Human-readable label for a weapon.
fn weapon_label(weapon: WeaponType) -> &'static str {
    match weapon {
        WeaponType::Rifle => "Rifle",
        WeaponType::Smg => "SMG",
        WeaponType::Shotgun => "Shotgun",
    }
}

/// The weapon used after pressing Enter on the `Weapon` row.
fn next_weapon(weapon: WeaponType) -> WeaponType {
    match weapon {
        WeaponType::Rifle => WeaponType::Smg,
        WeaponType::Smg => WeaponType::Shotgun,
        WeaponType::Shotgun => WeaponType::Rifle,
    }
}

fn parse_weapon(value: &str) -> Result<WeaponType, String> {
    match value.to_ascii_lowercase().as_str() {
        "rifle" => Ok(WeaponType::Rifle),
        "smg" => Ok(WeaponType::Smg),
        "shotgun" => Ok(WeaponType::Shotgun),
        _ => Err(format!("--weapon must be rifle, smg or shotgun: {value}")),
    }
}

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
    println!("  --bots N                Bots in the local match (default 10)");
    println!("  --team blue|green        Team used for the next match (default blue)");
    println!("  --weapon rifle|smg|shotgun  Weapon used for the next match (default rifle)");
    println!("  --connect ADDRESS       Connect to an aos://HOST:PORT:0.75 server");
    println!("  --server [OPTIONS]      Run the dedicated server (use --server --help for options)");
    println!();
    println!("Wayland only. WASD move, Space jump, Ctrl crouch, Shift sprint,");
    println!("V sneak, 1-4 tools, R reload, mouse look/fire, Esc menu.");
    println!("T global chat, Y team chat, ` console, F1 preferences.");
    println!("Menu: Up/Down select, Enter activate; mouse hover/click works.");
    println!("Connect: type/paste an aos:// address, Enter connects, Esc cancels.");
}

struct Options {
    headless: bool,
    audio_test: bool,
    output: PathBuf,
    width: u32,
    height: u32,
    region: Option<Region>,
    camera: Camera,
    bots: usize,
    /// Team used when the player starts a local match or joins a server.
    team: i32,
    /// Weapon used when the player starts a local match or joins a server.
    weapon: WeaponType,
    /// Server address given with `--connect`; connected right after the window
    /// and GPU are ready.
    connect: Option<String>,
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
            bots: 10,
            team: TEAM_GREEN,
            weapon: WeaponType::Rifle,
            connect: None,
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
            "--bots" => {
                i += 1;
                options.bots = args
                    .get(i)
                    .ok_or_else(|| "--bots needs a number".to_owned())?
                    .parse()
                    .map_err(|_| "--bots must be a number".to_owned())?;
            }
            "--team" => {
                i += 1;
                options.team = parse_team(
                    args.get(i)
                        .ok_or_else(|| "--team needs blue or green".to_owned())?,
                )?;
            }
            "--weapon" => {
                i += 1;
                options.weapon = parse_weapon(
                    args.get(i)
                        .ok_or_else(|| "--weapon needs rifle, smg or shotgun".to_owned())?,
                )?;
            }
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
            "--connect" => {
                i += 1;
                options.connect = Some(
                    args.get(i)
                        .ok_or_else(|| "--connect needs an aos:// address".to_owned())?
                        .clone(),
                );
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
    /// Explicit world-space source. `None` resolves through `player` at drain
    /// time (eye for weapon fire, feet for other sounds), falling back to the
    /// listener for sounds the local player makes.
    position: Option<Vector3>,
}

/// Authoritative-world events that spawn client-side visual effects.
#[derive(Debug, Clone)]
enum EffectSpawn {
    /// A player fired a weapon: spawn a casing and a muzzle flash.
    WeaponFire { player: i32 },
    /// A bullet travelled from `start` to `end`.
    Tracer { start: Vector3, end: Vector3 },
    /// A bullet or spade hit a block.
    BlockHit {
        position: Vector3,
        block: IntVector3,
        normal: IntVector3,
    },
    /// A grenade exploded at `position`.
    Explosion { position: Vector3 },
    /// A chunk of blocks broke off the map.
    FallingBlocks { blocks: Vec<IntVector3> },
    /// The local player placed, dug or destroyed a block.
    BlockAction {
        position: IntVector3,
        action: BlockActionType,
    },
    /// The local player drew a line of blocks.
    BlockLine { start: IntVector3, end: IntVector3 },
    /// The local player threw a grenade.
    GrenadeThrown(Grenade),
    /// A locally predicted shot hit another player.
    HitPlayer { target: u8, hit_type: HitType },
}

#[derive(Clone)]
struct AudioQueue {
    events: Arc<Mutex<Vec<SoundEvent>>>,
    effects: Arc<Mutex<Vec<EffectSpawn>>>,
    feedback: Arc<Mutex<FeedbackSignals>>,
    local_player_id: i32,
}

/// One-frame combat feedback signals produced by world events and consumed by
/// the HUD painter on the next refresh.
#[derive(Debug, Default)]
struct FeedbackSignals {
    /// The local player landed a hit (or a kill) this frame.
    hit_marker: bool,
    /// The player who most recently killed the local player, if known.
    killer_id: Option<i32>,
}

impl AudioQueue {
    fn push(&self, kind: SoundKind, player: Option<i32>, position: Option<Vector3>) {
        self.events.lock().unwrap().push(SoundEvent {
            kind,
            player,
            position,
        });
    }

    fn push_effect(&self, effect: EffectSpawn) {
        self.effects.lock().unwrap().push(effect);
    }
}

impl WorldListener for AudioQueue {
    fn player_made_footstep(&mut self, player_id: i32) {
        let sfx = if self.events.lock().unwrap().len() % 2 == 0 {
            Sfx::Footstep
        } else {
            Sfx::FootstepAlt
        };
        self.push(SoundKind::Sfx(sfx), Some(player_id), None);
    }

    fn player_jumped(&mut self, player_id: i32) {
        self.push(SoundKind::Sfx(Sfx::Jump), Some(player_id), None);
    }

    fn player_landed(&mut self, player_id: i32, hurt: bool) {
        self.push(
            SoundKind::Sfx(if hurt { Sfx::Hit } else { Sfx::Land }),
            Some(player_id),
            None,
        );
    }

    fn player_fired_weapon(&mut self, player_id: i32) {
        self.push(SoundKind::WeaponFire, Some(player_id), None);
        self.push_effect(EffectSpawn::WeaponFire { player: player_id });
    }

    fn player_dry_fired_weapon(&mut self, player_id: i32) {
        self.push(SoundKind::Sfx(Sfx::DryFire), Some(player_id), None);
    }

    fn player_reloading_weapon(&mut self, player_id: i32) {
        self.push(SoundKind::Sfx(Sfx::ReloadStart), Some(player_id), None);
    }

    fn player_reloaded_weapon(&mut self, player_id: i32) {
        self.push(SoundKind::Sfx(Sfx::ReloadDone), Some(player_id), None);
    }

    fn player_changed_tool(&mut self, player_id: i32) {
        self.push(SoundKind::Sfx(Sfx::ToolSwitch), Some(player_id), None);
    }

    fn player_threw_grenade(&mut self, player_id: i32, grenade: Option<&Grenade>) {
        self.push(SoundKind::Sfx(Sfx::GrenadeThrow), Some(player_id), None);
        // The remote client predicts the throw; the app forwards the exact
        // grenade to the server. The local match already owns it.
        if let Some(grenade) = grenade {
            self.push_effect(EffectSpawn::GrenadeThrown(*grenade));
        }
    }

    fn player_missed_spade(&mut self, player_id: i32) {
        self.push(SoundKind::Sfx(Sfx::SpadeSwing), Some(player_id), None);
    }

    fn player_restocked(&mut self, player_id: i32) {
        self.push(SoundKind::Sfx(Sfx::Restock), Some(player_id), None);
    }

    fn local_player_pulled_grenade_pin(&mut self) {
        self.push(SoundKind::Sfx(Sfx::GrenadePin), None, None);
    }

    fn local_player_block_action(&mut self, position: IntVector3, action: BlockActionType) {
        if action == BlockActionType::Create {
            self.push(
                SoundKind::Sfx(Sfx::BlockPlace),
                Some(self.local_player_id),
                Some(Vector3::make(
                    position.x as f32 + 0.5,
                    position.y as f32 + 0.5,
                    position.z as f32 + 0.5,
                )),
            );
        }
        self.push_effect(EffectSpawn::BlockAction { position, action });
    }

    fn local_player_created_line_block(&mut self, start: IntVector3, end: IntVector3) {
        self.push(
            SoundKind::Sfx(Sfx::BlockPlace),
            Some(self.local_player_id),
            Some(Vector3::make(
                end.x as f32 + 0.5,
                end.y as f32 + 0.5,
                end.z as f32 + 0.5,
            )),
        );
        self.push_effect(EffectSpawn::BlockLine { start, end });
    }

    fn player_hit_block_with_spade(
        &mut self,
        player_id: i32,
        hit_pos: Vector3,
        block_pos: IntVector3,
        normal: IntVector3,
    ) {
        self.push(
            SoundKind::Sfx(Sfx::SpadeHit),
            Some(player_id),
            Some(hit_pos),
        );
        self.push_effect(EffectSpawn::BlockHit {
            position: hit_pos,
            block: block_pos,
            normal,
        });
    }

    fn bullet_hit_block(&mut self, hit_pos: Vector3, block_pos: IntVector3, normal: IntVector3) {
        self.push(SoundKind::Sfx(Sfx::BlockDestroy), None, Some(hit_pos));
        self.push_effect(EffectSpawn::BlockHit {
            position: hit_pos,
            block: block_pos,
            normal,
        });
    }

    fn add_bullet_tracer(&mut self, _player_id: i32, muzzle_pos: Vector3, hit_pos: Vector3) {
        self.push_effect(EffectSpawn::Tracer {
            start: muzzle_pos,
            end: hit_pos,
        });
    }

    fn grenade_exploded(&mut self, grenade: &osp_client::Grenade) {
        self.push(
            SoundKind::Sfx(Sfx::Explosion),
            None,
            Some(grenade.position()),
        );
        self.push_effect(EffectSpawn::Explosion {
            position: grenade.position(),
        });
    }

    fn grenade_bounced(&mut self, grenade: &osp_client::Grenade) {
        self.push(
            SoundKind::Sfx(Sfx::GrenadeBounce),
            None,
            Some(grenade.position()),
        );
    }

    fn grenade_dropped_into_water(&mut self, grenade: &osp_client::Grenade) {
        self.push(
            SoundKind::Sfx(Sfx::WaterSplash),
            None,
            Some(grenade.position()),
        );
    }

    fn blocks_fell(&mut self, blocks: Vec<IntVector3>) {
        if !blocks.is_empty() {
            self.push_effect(EffectSpawn::FallingBlocks { blocks });
        }
    }

    fn bullet_hit_player(
        &mut self,
        hurt_player_id: i32,
        hit_type: HitType,
        _hit_pos: Vector3,
        by_player_id: i32,
    ) {
        // The local player landed a shot on someone else: show a hit marker,
        // play a distinct confirmation sound, and report the client-detected
        // hit to a remote server.
        if by_player_id == self.local_player_id && hurt_player_id != self.local_player_id {
            let sfx = if hit_type == HitType::Head {
                Sfx::Headshot
            } else {
                Sfx::Hit
            };
            self.push(SoundKind::Sfx(sfx), None, None);
            self.feedback.lock().unwrap().hit_marker = true;
            self.push_effect(EffectSpawn::HitPlayer {
                target: hurt_player_id.clamp(0, u8::MAX as i32) as u8,
                hit_type,
            });
        }
    }

    fn player_killed_player(
        &mut self,
        killer_id: i32,
        victim_id: i32,
        _kill_type: osp_client::KillType,
    ) {
        if killer_id == self.local_player_id && victim_id != self.local_player_id {
            self.feedback.lock().unwrap().hit_marker = true;
        }
        if victim_id == self.local_player_id && killer_id != victim_id {
            self.feedback.lock().unwrap().killer_id = Some(killer_id);
        }
    }

    fn local_player_hurt(
        &mut self,
        _hurt_type: osp_client::HurtType,
        _source_given: bool,
        _source: Vector3,
    ) {
        self.push(SoundKind::Sfx(Sfx::Hit), None, None);
    }

    fn local_player_build_error(&mut self, _reason: BuildFailureReason) {
        self.push(SoundKind::Sfx(Sfx::BuildError), None, None);
    }
}

// ---------------------------------------------------------------------------
// Graphics / game state
// ---------------------------------------------------------------------------

/// Builds the offline match for the chosen team/weapon and routes its
/// authoritative world events (footsteps, shots, hits) to audio and to the
/// local effect spawner.
fn build_local_match(
    bots: usize,
    team: i32,
    weapon: WeaponType,
    audio_queue: &Arc<Mutex<Vec<SoundEvent>>>,
    effect_queue: &Arc<Mutex<Vec<EffectSpawn>>>,
    feedback: &Arc<Mutex<FeedbackSignals>>,
) -> Result<osp_server::LocalMatch, String> {
    let mut game = osp_server::LocalMatch::new_with_options(bots, team, weapon, PLAYER_NAME)
        .map_err(|e| e.to_string())?;
    let local_player_id = game.local_player_id();
    game.server_mut()
        .world_mut()
        .set_listener(Some(Box::new(AudioQueue {
            events: audio_queue.clone(),
            effects: effect_queue.clone(),
            feedback: feedback.clone(),
            local_player_id,
        })));
    Ok(game)
}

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
    effect_queue: Arc<Mutex<Vec<EffectSpawn>>>,
    /// Short-lived client entities (tracers, casings, particles, smoke,
    /// falling blocks) simulated against the client map.
    entities: LocalEntityList,
    /// Offline local match or a remote ENet session.
    game: GameSession,
    /// Bot count used to rebuild the offline match when leaving a server.
    bots: usize,
    /// Team chosen in the startup menu for the next match.
    selected_team: i32,
    /// Weapon chosen in the startup menu for the next match.
    selected_weapon: WeaponType,
    /// Team/weapon the current offline match was built with, so pressing Play
    /// again only rebuilds when the selection changed.
    local_selection: Option<(i32, WeaponType)>,
    /// Renderer generation of the map currently meshed; rebuilt when a remote
    /// map finishes downloading.
    render_map_generation: u64,
    /// Whether the network world listener was attached to the remote world.
    remote_listener_attached: bool,
    /// Address text shown by the Connect editor.
    connect_input: String,
    /// Saved/local server bookmarks shown in the Connect browser.
    server_list: ServerList,
    /// Validation error shown under the Connect editor.
    connect_error: Option<String>,
    /// Whether the app should connect right after startup (`--connect`).
    pending_connect: Option<String>,
    camera: Camera,
    hud: Hud,
    /// Decaying hurt ring, hit marker and the death/limbo screen.
    damage: DamageFeedback,
    /// Drawn while the scoreboard key is held.
    scoreboard: Scoreboard,
    /// Combat feedback signals raised by world events.
    feedback: Arc<Mutex<FeedbackSignals>>,
    /// Whether the scoreboard is currently held open.
    scoreboard_visible: bool,
    /// Last observed local health, used to spot damage between frames.
    previous_health: Option<i32>,
    /// Whether the local player was alive on the previous frame.
    was_alive: bool,
    /// Remaining death/limbo seconds, counted down by the UI.
    death_seconds: f32,
    console: Console,
    chat: ChatLog,
    preferences: Preferences,
    /// Built-in UI language detected from the environment (`en`/`es`).
    locale: Locale,
    /// Top-level screen: the startup/main menu, the connection screen or the
    /// live match.
    screen: AppScreen,
    /// Startup/main menu model, valid while `screen` is [`AppScreen::Menu`].
    menu: Menu,
    /// Dark panel painted behind the menu rows.
    menu_panel: Panel,
    /// Which overlay currently owns keyboard input.
    ui_mode: UiMode,
    /// Monotonic UI clock in seconds, used for chat fading and timestamps.
    ui_elapsed: f32,
    hud_bitmap: Option<Bitmap>,
    last_frame: Instant,
    step_accumulator: f32,
    cursor_grabbed: bool,
    /// True when the compositor accepted a real pointer lock.
    cursor_locked: bool,
    /// Countdown for a second lock attempt after entering play.
    grab_retry: f32,
    /// Decaying mouse-look sway fed to the viewmodel pose (`0..=1`).
    viewmodel_sway: f32,
    /// Decaying firing recoil impulse fed to the viewmodel pose (`0..=1`).
    viewmodel_recoil: f32,
    /// Short-lived additive flash at the local viewmodel muzzle.
    muzzle_flash: Option<MuzzleFlash>,
}

/// Which UI surface, if any, currently captures keyboard input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UiMode {
    Game,
    ChatGlobal,
    ChatTeam,
    Console,
    Preferences,
    /// Server-address editor opened from the menu.
    Connect,
}

/// Top-level application screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AppScreen {
    /// Startup/main menu drawn over the 3D scene; gameplay is paused.
    Menu,
    /// Connecting to (or downloading the map of) a remote server.
    Loading,
    /// A local or remote match with its HUD and overlays.
    Playing,
}

impl UiMode {
    /// Whether an overlay is open, in which case game input is suppressed.
    const fn is_active(self) -> bool {
        !matches!(self, Self::Game)
    }

    /// Whether the overlay consumes text and editing keys.
    const fn is_text_input(self) -> bool {
        matches!(
            self,
            Self::ChatGlobal | Self::ChatTeam | Self::Console | Self::Connect
        )
    }
}

impl Graphics {
    fn new(
        gpu: Gpu,
        window: Arc<Window>,
        game: GameSession,
        bots: usize,
        audio_queue: Arc<Mutex<Vec<SoundEvent>>>,
        effect_queue: Arc<Mutex<Vec<EffectSpawn>>>,
        feedback: Arc<Mutex<FeedbackSignals>>,
        renderer: Renderer,
        connect_input: Option<String>,
        selected_team: i32,
        selected_weapon: WeaponType,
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

        let (connect_input, pending_connect) = match connect_input {
            Some(text) => (text.clone(), Some(text)),
            None => ("aos://127.0.0.1:32887:0.75".to_owned(), None),
        };

        let locale = detect_locale();
        let mut graphics = Self {
            window,
            gpu,
            renderer,
            audio,
            audio_queue,
            effect_queue,
            entities: LocalEntityList::new(),
            game,
            bots,
            selected_team,
            selected_weapon,
            local_selection: Some((selected_team, selected_weapon)),
            render_map_generation: 0,
            remote_listener_attached: false,
            connect_input,
            server_list: default_server_list(),
            connect_error: None,
            pending_connect,
            camera: Camera::default(),
            hud: Hud::new(),
            damage: DamageFeedback::new(),
            scoreboard: Scoreboard::new(),
            feedback,
            scoreboard_visible: false,
            previous_health: None,
            was_alive: true,
            death_seconds: 0.0,
            console: Console::new(),
            chat: ChatLog::new(),
            preferences: build_preferences(locale),
            locale,
            screen: AppScreen::Menu,
            menu: Menu::startup(),
            menu_panel: Panel::new(Color::rgba(6, 10, 16, 215))
                .with_border(Color::rgba(140, 155, 170, 230), 1),
            ui_mode: UiMode::Game,
            ui_elapsed: 0.0,
            hud_bitmap: None,
            last_frame: Instant::now(),
            step_accumulator: 0.0,
            cursor_grabbed: false,
            cursor_locked: false,
            grab_retry: 0.0,
            viewmodel_sway: 0.0,
            viewmodel_recoil: 0.0,
            muzzle_flash: None,
        };
        graphics.refresh_menu_labels();
        graphics.push_startup_help();
        graphics.sync_camera();
        // The startup menu owns the pointer until the player picks Play.
        graphics.release_cursor();
        Ok(graphics)
    }

    /// Rewrites menu rows using the active built-in locale and selection.
    fn refresh_menu_labels(&mut self) {
        let team_name = if self.selected_team == TEAM_GREEN {
            self.locale.text(UiText::Green)
        } else {
            self.locale.text(UiText::Blue)
        };
        self.menu
            .set_label(MenuAction::Play, self.locale.text(UiText::Play));
        self.menu
            .set_label(MenuAction::Connect, self.locale.text(UiText::Connect));
        self.menu.set_label(
            MenuAction::CycleTeam,
            format!("{}: {}", self.locale.text(UiText::Team), team_name),
        );
        self.menu.set_label(
            MenuAction::CycleWeapon,
            format!(
                "{}: {}",
                self.locale.text(UiText::Weapon),
                weapon_label(self.selected_weapon)
            ),
        );
        self.menu.set_label(
            MenuAction::Preferences,
            self.locale.text(UiText::Preferences),
        );
        self.menu
            .set_label(MenuAction::Quit, self.locale.text(UiText::Quit));
    }

    /// Cycles the startup team selection and updates the menu label.
    fn cycle_team(&mut self) {
        self.selected_team = next_team(self.selected_team);
        self.refresh_menu_labels();
    }

    /// Cycles the startup weapon selection and updates the menu label.
    fn cycle_weapon(&mut self) {
        self.selected_weapon = next_weapon(self.selected_weapon);
        self.refresh_menu_labels();
    }

    /// Fills the console and chat with a short usage hint (no assets).
    fn push_startup_help(&mut self) {
        self.console
            .push_output("OpenSpades console. Commands are echoed, not executed.");
        self.console
            .push_output("Press Enter to submit, ` to close, Up/Down for history.");
        self.chat.push_system(
            "T global chat, Y team chat, ` console, F1 preferences.",
            self.ui_elapsed,
        );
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
                    let font = BitmapFont::with_scale(scale.clamp(1, 3));
                    self.hud.font = font;
                    self.damage.font = font;
                    self.scoreboard.font = font;
                    self.console.font = font;
                    self.chat.font = font;
                    self.preferences.font = font;
                    self.menu.set_font(font);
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

    /// Repaints the local match HUD and any open UI overlay for the current
    /// frame. `dt` advances the UI clock used by chat fading and the console
    /// caret.
    fn refresh_hud(&mut self, dt: f32) {
        if !self.prepare_hud_bitmap() {
            return;
        }

        let dt = dt.clamp(0.0, 0.1);
        self.ui_elapsed += dt;
        self.console.tick(dt);
        self.chat.prune(self.ui_elapsed);
        self.damage.tick(dt);

        // Consume the one-frame combat signals raised by world events.
        let (hit_marker, killer_id) = {
            let mut signals = self.feedback.lock().unwrap();
            let hit_marker = signals.hit_marker;
            signals.hit_marker = false;
            (hit_marker, signals.killer_id.take())
        };
        if hit_marker {
            self.damage.trigger_hit_marker();
        }
        if let Some(killer_id) = killer_id {
            let name = self
                .game
                .client_world()
                .player_persistent(killer_id.max(0) as usize)
                .map(|persistent| persistent.name.trim().to_owned())
                .filter(|name| !name.is_empty());
            self.damage.set_killer(name);
        }

        let health = self.game.local_health().unwrap_or(0).max(0);
        if let Some(previous) = self.previous_health {
            if health < previous {
                self.damage.trigger_hurt((previous - health) as f32);
            }
        }
        self.previous_health = Some(health);
        self.hud.health = health;
        self.hud.max_health = self.hud.max_health.max(1);
        if let Some((clip, stock)) = self.game.local_ammo() {
            self.hud.clip = clip.max(0) as u32;
            self.hud.stock = stock.max(0) as u32;
        }
        self.hud.blocks = self.game.local_blocks().unwrap_or(0).max(0) as u32;
        self.hud.grenades = self.game.local_grenades().unwrap_or(0).max(0) as u32;
        let alive = self
            .game
            .local_player()
            .map(|player| player.is_alive())
            .unwrap_or(false);

        // Death starts a limbo countdown; respawn clears the transient state.
        if self.was_alive && !alive {
            let world = self.game.client_world();
            // Remote respawn deadlines use the server's clock, which can be
            // ahead of the freshly loaded client world; clamp to a sane limbo
            // length instead of showing a minute-long countdown.
            let remaining = world
                .get_local_player()
                .map(|player| (player.respawn_time() - world.get_time()).clamp(0.0, 10.0))
                .unwrap_or(0.0);
            self.death_seconds = if remaining > 0.0 { remaining } else { 3.0 };
        }
        if alive {
            if !self.was_alive {
                self.damage.set_killer(None::<String>);
                self.death_seconds = 0.0;
            }
        } else {
            self.death_seconds = (self.death_seconds - dt).max(0.0);
        }
        self.was_alive = alive;
        self.hud.alive = alive;

        if self.scoreboard_visible {
            self.refresh_scoreboard();
        }

        let tool = self.game.local_tool();
        let font = self.hud.font;
        let accent = self.hud.accent;

        let Some((width, height)) = self
            .hud_bitmap
            .as_ref()
            .map(|bitmap| (bitmap.width() as i32, bitmap.height() as i32))
        else {
            return;
        };

        // Lay the overlays out before taking the bitmap, so each model can be
        // borrowed separately from the pixel buffer.
        if self.screen == AppScreen::Menu {
            let panel_width = (width - 80).clamp(340, 560);
            let panel_height = (height - 100).clamp(240, 380);
            let rect = Rect::new(
                (width - panel_width) / 2,
                (height - panel_height) / 2,
                panel_width,
                panel_height,
            );
            self.menu.layout(rect);
            self.menu_panel.layout(rect);
        }
        if !self.chat.is_empty() || self.chat.is_input_open() {
            let line = self.chat.font.line_height() as i32;
            let glyph = self.chat.font.glyph_height() as i32;
            let rows = self.chat.max_visible_lines.max(1) as i32
                + if self.chat.is_input_open() { 1 } else { 0 };
            let panel_height = line * rows + 16;
            let bottom = height - HUD_MARGIN - glyph - 14;
            let top = (bottom - panel_height).max(HUD_MARGIN);
            let panel_width = (width - HUD_MARGIN * 2).clamp(1, 420);
            self.chat
                .layout(Rect::new(HUD_MARGIN, top, panel_width, panel_height));
        }
        match self.ui_mode {
            UiMode::Console => {
                let panel_width = (width - HUD_MARGIN * 2).max(1);
                let panel_height = ((height * 45) / 100).max(140).min(height - HUD_MARGIN * 2);
                self.console
                    .layout(Rect::new(HUD_MARGIN, HUD_MARGIN, panel_width, panel_height));
            }
            UiMode::Preferences => {
                let panel_width = (width - 80).clamp(340, 720);
                let panel_height = (height - 80).clamp(240, 400);
                self.preferences.layout(Rect::new(
                    (width - panel_width) / 2,
                    (height - panel_height) / 2,
                    panel_width,
                    panel_height,
                ));
            }
            _ => {}
        }

        let now = self.ui_elapsed;
        let Some(bitmap) = self.hud_bitmap.as_mut() else {
            return;
        };

        // The startup screen is a menu over the frozen 3D scene: no HUD.
        // Preferences and the Connect editor replace the menu panel while
        // they are open.
        if self.screen == AppScreen::Menu {
            if self.ui_mode == UiMode::Preferences {
                self.preferences.draw(bitmap);
            } else if self.ui_mode == UiMode::Connect {
                Self::draw_connect_editor(
                    bitmap,
                    self.hud.font,
                    self.locale,
                    &self.connect_input,
                    &self.server_list,
                    self.connect_error.as_deref(),
                    self.ui_elapsed,
                );
            } else {
                self.menu_panel.draw(bitmap);
                self.menu.draw(bitmap);
            }
            return;
        }

        // The connection screen replaces the HUD until the match starts.
        if self.screen == AppScreen::Loading {
            Self::draw_loading(
                bitmap,
                self.hud.font,
                self.locale,
                self.game.phase(),
                self.game.error(),
                self.game.status_string(),
                self.game.map_progress(),
                self.game.map_size(),
                self.game.map_received_bytes(),
            );
            return;
        }

        // Health, ammo, blocks, grenades, alive status and the crosshair.
        self.hud.draw(bitmap);

        // The Hud model has no tool field, so the selected tool is a small
        // extra label drawn with the same font.
        if let Some(tool) = tool {
            let label = format!("TOOL {}", tool_name(tool));
            font.draw_text(bitmap, HUD_MARGIN, HUD_MARGIN, &label, accent);
        }

        // Damage feedback and the death/limbo screen sit above the HUD.
        self.damage.draw(bitmap);
        if !alive {
            self.damage.draw_death_screen(bitmap, self.death_seconds);
        }

        // The scoreboard is held open over the damage layer.
        if self.scoreboard_visible {
            self.scoreboard.draw(bitmap);
        }

        // Chat log sits above the bottom-left HUD block.
        if !self.chat.is_empty() || self.chat.is_input_open() {
            self.chat.draw(bitmap, now);
        }
        if self.ui_mode == UiMode::Console {
            self.console.draw(bitmap);
        }
        if self.ui_mode == UiMode::Preferences {
            self.preferences.draw(bitmap);
        }
    }

    /// Rebuilds the scoreboard from the client world: team headers and scores
    /// from the world/game mode, players and persistent kills from the world.
    fn refresh_scoreboard(&mut self) {
        let world = self.game.client_world();
        let ctf = world
            .get_mode()
            .and_then(|mode| mode.as_any().downcast_ref::<CtfGameMode>());

        self.scoreboard.clear_players();
        for team_index in 0..2 {
            let team = world.get_team(team_index as i32);
            let score = ctf
                .map(|ctf| ctf.team(team_index as usize).score)
                .unwrap_or(0);
            let color = Color::rgb(
                team.color.x.clamp(0, 255) as u8,
                team.color.y.clamp(0, 255) as u8,
                team.color.z.clamp(0, 255) as u8,
            );
            self.scoreboard
                .set_team(team_index as usize, team.name.clone(), score, color);
        }

        let local = world.local_player_index();
        for index in 0..world.num_player_slots() {
            let Some(player) = world.get_player(index) else {
                continue;
            };
            let team = player.team_id();
            if !(0..2).contains(&team) {
                continue;
            }
            let persistent = world.player_persistent(index);
            let name = persistent
                .map(|persistent| persistent.name.trim().to_owned())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| format!("PLAYER {}", index));
            let kills = persistent
                .map(|persistent| persistent.kills.max(0) as u32)
                .unwrap_or(0);
            self.scoreboard.push_player(
                team as usize,
                name,
                kills,
                player.is_alive(),
                Some(index) == local,
            );
        }
    }

    /// Paints the Connect address editor and local server browser over the menu.
    #[allow(clippy::too_many_arguments)]
    fn draw_connect_editor(
        bitmap: &mut Bitmap,
        font: BitmapFont,
        locale: Locale,
        input: &str,
        servers: &ServerList,
        error: Option<&str>,
        elapsed: f32,
    ) {
        let (width, height) = (bitmap.width() as i32, bitmap.height() as i32);
        let panel_width = (width - 80).clamp(360, 640);
        let panel_height = 250;
        let rect = Rect::new(
            (width - panel_width) / 2,
            (height - panel_height) / 2,
            panel_width,
            panel_height,
        );
        let mut panel =
            Panel::new(Color::rgba(8, 13, 19, 235)).with_border(Color::rgba(140, 155, 170, 235), 1);
        panel.layout(rect);
        panel.draw(bitmap);

        let x = rect.x + 18;
        font.draw_text(
            bitmap,
            x,
            rect.y + 16,
            &locale.text(UiText::ConnectToServer).to_uppercase(),
            Color::rgb(250, 220, 120),
        );
        font.draw_text(
            bitmap,
            x,
            rect.y + 44,
            &format!("{}:", locale.text(UiText::Address).to_uppercase()),
            Color::rgba(160, 168, 176, 230),
        );
        let caret = if elapsed % 1.0 < 0.5 { "_" } else { " " };
        let address = format!("{input}{caret}");
        font.draw_text(bitmap, x, rect.y + 62, &address, Color::WHITE);

        if let Some(error) = error {
            font.draw_text(
                bitmap,
                x,
                rect.y + 88,
                &error.to_uppercase(),
                Color::rgb(235, 110, 100),
            );
        }

        font.draw_text(
            bitmap,
            x,
            rect.y + 114,
            &format!("{}:", locale.text(UiText::Servers).to_uppercase()),
            Color::rgba(160, 168, 176, 230),
        );
        for (index, entry) in servers.entries().iter().take(4).enumerate() {
            let selected = index == servers.selected_index();
            let marker = if selected { ">" } else { " " };
            let row = format!("{marker} {}  {}", entry.name, entry.address);
            let color = if selected {
                Color::rgb(250, 220, 120)
            } else {
                Color::rgba(200, 208, 216, 230)
            };
            font.draw_text(bitmap, x, rect.y + 134 + (index as i32) * 18, &row, color);
        }

        let footer = format!(
            "UP/DOWN   ENTER {}   {}",
            locale.text(UiText::Connect).to_uppercase(),
            locale.text(UiText::Cancel).to_uppercase()
        );
        font.draw_text(
            bitmap,
            x,
            rect.y + 216,
            &footer,
            Color::rgba(190, 200, 210, 235),
        );
    }

    /// Paints the connection/map-download screen.
    #[allow(clippy::too_many_arguments)]
    fn draw_loading(
        bitmap: &mut Bitmap,
        font: BitmapFont,
        locale: Locale,
        phase: SessionPhase,
        error: Option<&str>,
        status_string: Option<&str>,
        map_progress: Option<f32>,
        map_size: u32,
        map_received: u64,
    ) {
        let (width, height) = (bitmap.width() as i32, bitmap.height() as i32);
        let panel_width = (width - 80).clamp(360, 620);
        let panel_height = 210;
        let rect = Rect::new(
            (width - panel_width) / 2,
            (height - panel_height) / 2,
            panel_width,
            panel_height,
        );
        let mut panel =
            Panel::new(Color::rgba(8, 13, 19, 235)).with_border(Color::rgba(140, 155, 170, 235), 1);
        panel.layout(rect);
        panel.draw(bitmap);

        let x = rect.x + 18;
        let failed = phase == SessionPhase::Failed;
        let title = if failed {
            locale.text(UiText::ConnectionFailed).to_uppercase()
        } else {
            locale.text(UiText::Connecting).to_uppercase()
        };
        font.draw_text(
            bitmap,
            x,
            rect.y + 16,
            &title,
            if failed {
                Color::rgb(235, 110, 100)
            } else {
                Color::rgb(250, 220, 120)
            },
        );

        let status = error
            .or(status_string)
            .unwrap_or("Waiting for the server")
            .to_uppercase();
        font.draw_text(bitmap, x, rect.y + 46, &status, Color::WHITE);

        if !failed && phase == SessionPhase::ReceivingMap {
            let progress = map_progress.unwrap_or_else(|| {
                if map_size > 0 {
                    (map_received as f32 / map_size as f32).clamp(0.0, 1.0)
                } else {
                    0.0
                }
            });
            let bar = Rect::new(x, rect.y + 78, rect.width - 36, 16);
            let mut background = Panel::new(Color::rgba(20, 26, 33, 255))
                .with_border(Color::rgba(90, 105, 120, 230), 1);
            background.layout(bar);
            background.draw(bitmap);
            let fill_width = (bar.width as f32 * progress).round() as i32;
            if fill_width > 0 {
                let mut fill = Panel::new(Color::rgba(80, 150, 220, 255));
                fill.layout(Rect::new(bar.x, bar.y, fill_width, bar.height));
                fill.draw(bitmap);
            }
            font.draw_text(
                bitmap,
                x,
                rect.y + 106,
                &format!(
                    "MAP {} / {} B  {:.0}%",
                    map_received,
                    map_size,
                    progress * 100.0
                ),
                Color::rgba(180, 190, 200, 235),
            );
        }

        let footer = if failed {
            format!(
                "{}   {}",
                locale.text(UiText::Retry).to_uppercase(),
                locale.text(UiText::ReturnToMenu).to_uppercase()
            )
        } else {
            locale.text(UiText::Cancel).to_uppercase()
        };
        font.draw_text(
            bitmap,
            x,
            rect.y + 160,
            &footer,
            Color::rgba(190, 200, 210, 235),
        );
    }

    // ------------------------------------------------------------------
    // UI input
    // ------------------------------------------------------------------

    /// Opens an overlay, or returns to the game. Releasing/grabbing the cursor
    /// keeps mouse look from fighting the text input.
    fn set_ui_mode(&mut self, mode: UiMode) {
        // Close editors that are not the target of this mode.
        if mode != UiMode::ChatGlobal && mode != UiMode::ChatTeam {
            self.chat.cancel_input();
        }
        if mode != UiMode::Console {
            self.console.clear_input();
        }
        match mode {
            UiMode::ChatGlobal => self.chat.open_input(ChatKind::Global),
            UiMode::ChatTeam => self.chat.open_input(ChatKind::Team),
            UiMode::Console => self.console.clear_input(),
            UiMode::Connect | UiMode::Preferences | UiMode::Game => {}
        }
        let was_active = self.ui_mode.is_active();
        self.ui_mode = mode;
        // The menu owns a visible pointer; only the live match grabs it.
        if self.screen == AppScreen::Playing {
            if mode.is_active() && !was_active {
                self.release_cursor();
            } else if !mode.is_active() && was_active {
                self.grab_cursor();
            }
        }
    }

    /// Enters the match (local or remote) and captures the pointer.
    fn start_game(&mut self) {
        self.screen = AppScreen::Playing;
        self.ui_mode = UiMode::Game;
        self.chat.cancel_input();
        self.console.clear_input();
        self.step_accumulator = 0.0;
        self.previous_health = None;
        self.was_alive = true;
        self.death_seconds = 0.0;
        self.grab_cursor();
        self.grab_retry = 0.5;
    }

    /// Starts (or restarts) the offline match with the selected team/weapon
    /// and enters it.
    fn start_local_game(&mut self) -> Result<(), String> {
        let selection = (self.selected_team, self.selected_weapon);
        if !matches!(self.game, GameSession::Local(_)) || self.local_selection != Some(selection) {
            let local = build_local_match(
                self.bots,
                selection.0,
                selection.1,
                &self.audio_queue,
                &self.effect_queue,
                &self.feedback,
            )?;
            self.game = GameSession::Local(local);
            self.remote_listener_attached = false;
            self.local_selection = Some(selection);
        }
        self.start_game();
        Ok(())
    }

    /// Opens the server-address editor from the menu.
    fn open_connect_editor(&mut self) {
        self.connect_error = None;
        self.ui_mode = UiMode::Connect;
        self.release_cursor();
    }

    /// Replaces the current match with a remote session and shows the loading
    /// screen. Address errors stay in the editor; connection errors surface on
    /// the loading screen.
    fn connect_to(&mut self, text: &str) -> Result<(), String> {
        let options = JoinOptions {
            team: if self.selected_team == TEAM_GREEN { 1 } else { 0 },
            weapon: self.selected_weapon,
            name: PLAYER_NAME.to_owned(),
        };
        let session = GameSession::connect_with_options(text, options)?;
        self.game.disconnect();
        self.game = session;
        self.local_selection = None;
        self.connect_input = text.trim().to_owned();
        self.connect_error = None;
        self.remote_listener_attached = false;
        self.screen = AppScreen::Loading;
        self.ui_mode = UiMode::Game;
        self.chat.cancel_input();
        self.console.clear_input();
        self.step_accumulator = 0.0;
        self.previous_health = None;
        self.was_alive = true;
        self.death_seconds = 0.0;
        self.release_cursor();
        Ok(())
    }

    /// Retries the last remote server address after a failed connection or
    /// disconnect.
    fn reconnect(&mut self) -> Result<(), String> {
        let address = self.connect_input.clone();
        self.connect_to(&address)
    }

    /// Pumps the connection while the loading screen is shown and enters the
    /// match once the server has created the local player.
    fn update_loading(&mut self, dt: f32) {
        if let Err(err) = self.game.advance(dt.clamp(0.0, 0.1)) {
            eprintln!("connection error: {err}");
        }
        self.sync_remote_listener();
        self.drain_net_events();
        if self.game.phase().is_playing() {
            self.start_game();
        }
    }

    /// Leaves the match for the startup menu and frees the pointer. A remote
    /// connection is dropped and the offline match is rebuilt behind the menu.
    fn show_menu(&mut self) {
        if self.game.is_remote() {
            self.game.disconnect();
            let selection = (self.selected_team, self.selected_weapon);
            match build_local_match(
                self.bots,
                selection.0,
                selection.1,
                &self.audio_queue,
                &self.effect_queue,
                &self.feedback,
            ) {
                Ok(local) => {
                    self.game = GameSession::Local(local);
                    self.remote_listener_attached = false;
                    self.local_selection = Some(selection);
                }
                Err(err) => eprintln!("could not restart the offline match: {err}"),
            }
        }
        self.screen = AppScreen::Menu;
        self.ui_mode = UiMode::Game;
        self.chat.cancel_input();
        self.console.clear_input();
        self.menu.select(0);
        self.previous_health = None;
        self.was_alive = true;
        self.death_seconds = 0.0;
        self.release_cursor();
    }

    /// Rebuilds the terrain renderer when a downloaded remote map appears.
    fn sync_render_map(&mut self) -> Result<(), String> {
        let generation = self.game.map_generation();
        if generation == self.render_map_generation {
            return Ok(());
        }
        let Some(map) = self.game.client_world().map() else {
            return Ok(());
        };
        match Renderer::new(&self.gpu, map) {
            Ok(renderer) => {
                self.renderer = renderer;
                self.entities = LocalEntityList::new();
                self.render_map_generation = generation;
                Ok(())
            }
            Err(err) => {
                // Avoid rebuilding every frame if the map cannot be meshed.
                self.render_map_generation = generation;
                Err(err)
            }
        }
    }

    /// Attaches the audio/effect listener to the remote world once its local
    /// player exists (the world is only created after the map download).
    fn sync_remote_listener(&mut self) {
        if !self.game.is_remote() || self.remote_listener_attached {
            return;
        }
        if self.game.local_player().is_none() {
            return;
        }
        let queue = AudioQueue {
            events: self.audio_queue.clone(),
            effects: self.effect_queue.clone(),
            feedback: self.feedback.clone(),
            local_player_id: self.game.local_player_id(),
        };
        self.game
            .client_world_mut()
            .set_listener(Some(Box::new(queue)));
        self.remote_listener_attached = true;
    }

    /// Applies remote server notifications to the chat log and spots a lost
    /// connection during play.
    fn drain_net_events(&mut self) {
        let events = self.game.take_events();
        for event in events {
            match event {
                NetEvent::Chat {
                    player_id,
                    chat_type,
                    text,
                } => {
                    let name = self
                        .game
                        .client_world()
                        .player_persistent(player_id as usize)
                        .map(|persistent| persistent.name.trim().to_owned())
                        .filter(|name| !name.is_empty())
                        .unwrap_or_else(|| format!("PLAYER {player_id}"));
                    let now = self.ui_elapsed;
                    if chat_type == 0 {
                        self.chat.push_global(name, text, now);
                    } else {
                        self.chat.push_team(name, text, now);
                    }
                }
                NetEvent::Kill { victim, killer, .. } => {
                    let name = |id: u8| {
                        self.game
                            .client_world()
                            .player_persistent(id as usize)
                            .map(|persistent| persistent.name.trim().to_owned())
                            .filter(|name| !name.is_empty())
                            .unwrap_or_else(|| format!("PLAYER {id}"))
                    };
                    let message = if killer == victim {
                        format!("{} died", name(victim))
                    } else {
                        format!("{} killed {}", name(killer), name(victim))
                    };
                    let now = self.ui_elapsed;
                    self.chat.push_system(message, now);
                }
                NetEvent::PlayerLeft { player_id } => {
                    let name = self
                        .game
                        .client_world()
                        .player_persistent(player_id as usize)
                        .map(|persistent| persistent.name.trim().to_owned())
                        .filter(|name| !name.is_empty())
                        .unwrap_or_else(|| format!("PLAYER {player_id}"));
                    let now = self.ui_elapsed;
                    self.chat.push_system(format!("{name} left"), now);
                }
                NetEvent::IntelPickup { player_id } => {
                    let name = self
                        .game
                        .client_world()
                        .player_persistent(player_id as usize)
                        .map(|persistent| persistent.name.trim().to_owned())
                        .filter(|name| !name.is_empty())
                        .unwrap_or_else(|| format!("PLAYER {player_id}"));
                    let now = self.ui_elapsed;
                    self.chat.push_system(
                        format!("{name} {}", self.locale.text(UiText::IntelTaken)),
                        now,
                    );
                    if let Some(audio) = self.audio.as_mut() {
                        audio.play(Sfx::Restock, 0.7, 0.0);
                    }
                }
                NetEvent::IntelDrop { player_id } => {
                    let name = self
                        .game
                        .client_world()
                        .player_persistent(player_id as usize)
                        .map(|persistent| persistent.name.trim().to_owned())
                        .filter(|name| !name.is_empty())
                        .unwrap_or_else(|| format!("PLAYER {player_id}"));
                    let now = self.ui_elapsed;
                    self.chat.push_system(
                        format!("{name} {}", self.locale.text(UiText::IntelDropped)),
                        now,
                    );
                }
                NetEvent::IntelCapture { player_id, winning } => {
                    let name = self
                        .game
                        .client_world()
                        .player_persistent(player_id as usize)
                        .map(|persistent| persistent.name.trim().to_owned())
                        .filter(|name| !name.is_empty())
                        .unwrap_or_else(|| format!("PLAYER {player_id}"));
                    let message = if winning {
                        format!(
                            "{name} {} - {}",
                            self.locale.text(UiText::IntelCaptured),
                            self.locale.text(UiText::RoundWon)
                        )
                    } else {
                        format!("{name} {}", self.locale.text(UiText::IntelCaptured))
                    };
                    let now = self.ui_elapsed;
                    self.chat.push_system(message, now);
                    if let Some(audio) = self.audio.as_mut() {
                        audio.play(Sfx::Restock, 0.9, 0.0);
                    }
                }
                NetEvent::TerritoryCapture {
                    territory_id,
                    state,
                    winning,
                } => {
                    let owner = match state {
                        0 => team_label(TEAM_BLUE),
                        1 => team_label(TEAM_GREEN),
                        _ => "Neutral",
                    };
                    let message = if winning {
                        format!("Territory {territory_id} captured by {owner} - round won!")
                    } else {
                        format!("Territory {territory_id} captured by {owner}")
                    };
                    let now = self.ui_elapsed;
                    self.chat.push_system(message, now);
                    if let Some(audio) = self.audio.as_mut() {
                        audio.play(Sfx::Restock, 0.8, 0.0);
                    }
                }
                NetEvent::MapLoaded | NetEvent::Disconnected { .. } => {}
            }
        }
        if self.screen == AppScreen::Playing && self.game.phase() == SessionPhase::Failed {
            // Surface the connection error on the loading screen instead of
            // pretending the match is still live.
            self.screen = AppScreen::Loading;
            self.ui_mode = UiMode::Game;
            self.release_cursor();
        }
    }

    /// Maps a window-space pointer position to the HUD bitmap, which the
    /// overlay pass stretches to the viewport.
    fn pointer_to_hud(&self, x: f64, y: f64) -> (i32, i32) {
        let (window_width, window_height) = self.gpu.size();
        let (hud_width, hud_height) = self.hud_size();
        let scale_x = hud_width as f64 / window_width.max(1) as f64;
        let scale_y = hud_height as f64 / window_height.max(1) as f64;
        ((x * scale_x) as i32, (y * scale_y) as i32)
    }

    fn release_cursor(&mut self) {
        let _ = self.window.set_cursor_grab(CursorGrabMode::None);
        self.window.set_cursor_visible(true);
        self.cursor_grabbed = false;
        self.cursor_locked = false;
    }

    /// Routes a key press to the open overlay. Must only be called while
    /// [`UiMode::is_active`] is true.
    fn handle_ui_key(&mut self, event: &KeyEvent) {
        let key = match &event.logical_key {
            Key::Named(NamedKey::Backspace) => Some(ConsoleKey::Backspace),
            Key::Named(NamedKey::Delete) => Some(ConsoleKey::Delete),
            Key::Named(NamedKey::ArrowLeft) => Some(ConsoleKey::Left),
            Key::Named(NamedKey::ArrowRight) => Some(ConsoleKey::Right),
            Key::Named(NamedKey::ArrowUp) => Some(ConsoleKey::Up),
            Key::Named(NamedKey::ArrowDown) => Some(ConsoleKey::Down),
            Key::Named(NamedKey::Home) => Some(ConsoleKey::Home),
            Key::Named(NamedKey::End) => Some(ConsoleKey::End),
            Key::Named(NamedKey::PageUp) => Some(ConsoleKey::PageUp),
            Key::Named(NamedKey::PageDown) => Some(ConsoleKey::PageDown),
            Key::Named(NamedKey::Tab) => Some(ConsoleKey::Tab),
            Key::Named(NamedKey::Enter) => Some(ConsoleKey::Enter),
            _ => None,
        };

        match self.ui_mode {
            UiMode::Game => {}
            UiMode::ChatGlobal | UiMode::ChatTeam => {
                if key == Some(ConsoleKey::Enter) {
                    if let Some((kind, text)) = self.chat.submit_input() {
                        self.push_local_chat(kind, text);
                    }
                    self.set_ui_mode(UiMode::Game);
                } else if let Some(key) = key {
                    self.chat.handle_input_key(key);
                } else {
                    self.insert_text(event);
                }
            }
            UiMode::Console => {
                if let Some(key) = key {
                    if let Some(command) = self.console.handle_key(key) {
                        // No interpreter is wired yet: echo the command.
                        self.console.push_output(format!("> {command}"));
                    }
                } else {
                    self.insert_text(event);
                }
            }
            UiMode::Connect => match key {
                Some(ConsoleKey::Up) => {
                    if self.server_list.select_previous()
                        && let Some(entry) = self.server_list.selected()
                    {
                        self.connect_input = entry.address.clone();
                        self.connect_error = None;
                    }
                }
                Some(ConsoleKey::Down) => {
                    if self.server_list.select_next()
                        && let Some(entry) = self.server_list.selected()
                    {
                        self.connect_input = entry.address.clone();
                        self.connect_error = None;
                    }
                }
                Some(ConsoleKey::Backspace) => {
                    self.connect_input.pop();
                    self.connect_error = None;
                }
                Some(ConsoleKey::Enter) => {
                    let text = self.connect_input.clone();
                    if let Err(err) = self.connect_to(&text) {
                        self.connect_error = Some(err);
                    }
                }
                _ => {}
            },
            UiMode::Preferences => match key {
                Some(ConsoleKey::Up) => {
                    self.preferences.previous_item();
                }
                Some(ConsoleKey::Down) => {
                    self.preferences.next_item();
                }
                Some(ConsoleKey::Left) => {
                    if self.preferences.decrement() {
                        self.sync_preferences();
                    }
                }
                Some(ConsoleKey::Right) => {
                    if self.preferences.increment() {
                        self.sync_preferences();
                    }
                }
                Some(ConsoleKey::Enter) => {
                    if self.preferences.activate() {
                        self.sync_preferences();
                    }
                }
                Some(ConsoleKey::Tab) | Some(ConsoleKey::PageDown) => {
                    self.preferences.next_tab();
                }
                Some(ConsoleKey::PageUp) => {
                    self.preferences.previous_tab();
                }
                _ => {}
            },
        }
    }

    /// Applies live preference changes (such as UI language) to the app.
    fn sync_preferences(&mut self) {
        if let Some(item) = self
            .preferences
            .categories()
            .iter()
            .flat_map(|cat| cat.items.iter())
            .find(|item| item.key == "language")
            && let Some((_, index)) = item.kind.value_enum()
        {
            let next = if index == 1 {
                Locale::Spanish
            } else {
                Locale::English
            };
            if next != self.locale {
                self.locale = next;
                self.refresh_menu_labels();
            }
        }
    }

    /// Inserts the printable text carried by a key event into the active
    /// editor. Called for key presses that are not editing/navigation keys.
    fn insert_text(&mut self, event: &KeyEvent) {
        let text = match (&event.text, &event.logical_key) {
            (Some(text), _) => text.as_str(),
            (None, Key::Character(text)) => text.as_str(),
            _ => return,
        };
        self.insert_chars(text);
    }

    /// Routes an IME commit string into the active editor.
    fn handle_ime_commit(&mut self, text: &str) {
        self.insert_chars(text);
    }

    /// Inserts every non-control character of `text` into the open editor.
    fn insert_chars(&mut self, text: &str) {
        if !self.ui_mode.is_text_input() {
            return;
        }
        for ch in text.chars() {
            if ch.is_control() {
                continue;
            }
            match self.ui_mode {
                UiMode::ChatGlobal | UiMode::ChatTeam => {
                    self.chat.handle_input_key(ConsoleKey::Char(ch));
                }
                UiMode::Console => {
                    self.console.handle_key(ConsoleKey::Char(ch));
                }
                UiMode::Connect => {
                    if self.connect_input.len() < 128 {
                        self.connect_input.push(ch);
                        self.connect_error = None;
                    }
                }
                _ => {}
            }
        }
    }

    /// Appends a locally submitted chat line (offline) or sends it to the
    /// server (remote; the echo arrives through [`NetEvent::Chat`]).
    fn push_local_chat(&mut self, kind: ChatKind, text: String) {
        if self.game.is_remote() {
            let global = !matches!(kind, ChatKind::Team);
            if let Err(err) = self.game.send_chat(&text, global) {
                eprintln!("chat error: {err}");
            }
            return;
        }
        let now = self.ui_elapsed;
        match kind {
            ChatKind::Team => self.chat.push_team("You", text, now),
            ChatKind::Global | ChatKind::System => self.chat.push_global("You", text, now),
        }
    }

    fn update_world(
        &mut self,
        keys: &HashSet<KeyCode>,
        keybinds: &KeyBindings,
        mouse_primary: bool,
        mouse_secondary: bool,
        dt: f32,
    ) {
        if self.grab_retry > 0.0 {
            self.grab_retry = (self.grab_retry - dt).max(0.0);
            if self.grab_retry == 0.0 && self.screen == AppScreen::Playing && !self.cursor_locked {
                self.grab_cursor();
            }
        }

        let input = PlayerInput {
            move_forward: action_pressed(keys, keybinds, BindAction::MoveForward),
            move_backward: action_pressed(keys, keybinds, BindAction::MoveBackward),
            move_left: action_pressed(keys, keybinds, BindAction::MoveLeft),
            move_right: action_pressed(keys, keybinds, BindAction::MoveRight),
            jump: action_pressed(keys, keybinds, BindAction::Jump),
            crouch: action_pressed(keys, keybinds, BindAction::Crouch),
            sneak: action_pressed(keys, keybinds, BindAction::Sneak),
            sprint: action_pressed(keys, keybinds, BindAction::Sprint),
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

        // Viewmodel impulses decay exponentially; a fresh fire or mouse turn
        // re-arms them through `spawn_effects`/`turn_local_player`.
        let decay = (-6.0 * dt.clamp(0.0, 0.1)).exp();
        self.viewmodel_sway = (self.viewmodel_sway * decay).clamp(0.0, 1.0);
        self.viewmodel_recoil = (self.viewmodel_recoil - dt.clamp(0.0, 0.1) * 5.0).clamp(0.0, 1.0);

        let dirty = self.game.client_world_mut().take_dirty_chunks();
        if !dirty.is_empty() {
            if let Some(map) = self.game.client_world().map() {
                self.renderer
                    .update_dirty_chunks(&self.gpu.device, map, &dirty);
            }
        }

        self.sync_remote_listener();
        self.drain_net_events();
        self.sync_camera();
        self.drain_audio();
        self.advance_muzzle_flash(dt);
        self.spawn_effects();
        self.update_entities(dt);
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
            // Remote players are drawn between their last two snapshots; the
            // local player and slots without interpolation use the
            // authoritative transform.
            let (position, front) = self
                .game
                .render_transform(index)
                .unwrap_or((player.position(), player.front()));
            let mut model = PlayerModel::new(position, front, player.team_id());
            model.alive = player.is_alive();
            model.crouch = player.input().crouch;
            model.weapon = model_weapon(player.weapon_type(), player.tool());
            // Position-derived pose: limbs swing as the player moves.
            model.walk_phase = position.x * 1.3 + position.y * 1.1;
            models.push(model);
        }
        models
    }

    /// Procedural CTF intel/checkpoints and TC territory checkpoints for the
    /// current client world. Empty for other modes or before the mode exists.
    fn collect_map_objects(&self) -> Vec<MapObjectModel> {
        map_objects_from_world(self.game.client_world())
    }

    /// Weapon shown in the local player's hands, when they are alive.
    /// Moves the block palette selection and pushes the color to the server.
    fn cycle_block_color(&mut self, step: i32) {
        if self.game.local_tool() != Some(ToolType::Block) {
            return;
        }
        let current = self
            .game
            .local_player()
            .map(|player| player.block_color())
            .unwrap_or(osp_core::math::IntVector3::make(111, 111, 111));
        let index = osp_client::block_palette_index(current);
        let next = osp_client::step_block_palette(index, step);
        let color = osp_client::block_palette()[next];
        if let Err(err) = self.game.set_block_color(color) {
            eprintln!("block color error: {err}");
        }
    }

    fn local_viewmodel(&self) -> Option<WeaponKind> {
        self.game
            .local_player()
            .filter(|player| player.is_alive())
            .map(|player| model_weapon(player.weapon_type(), player.tool()))
    }

    /// Placement preview for the Block tool: ray-casts from the local eye along
    /// the look direction and returns a cursor at the empty cell in front of
    /// the hit face. Returns `None` when no map is loaded, the tool is not
    /// Block, the ray starts inside a block, the hit is farther than the build
    /// reach, or the target cell is outside the map or already solid.
    fn local_block_cursor(&self) -> Option<EffectInstance> {
        let player = self.game.local_player()?;
        if !player.is_alive() || player.tool() != ToolType::Block {
            return None;
        }
        let eye = self.game.local_eye()?;
        let front = self.game.local_front()?.normalize();
        let map = self.game.client_world().map()?;
        let result = map.cast_ray2(eye, front, 96);
        if !result.hit || result.start_solid {
            return None;
        }
        // Keep the preview within the intended reach (OpenSpades builds nearby).
        if (result.hit_pos - eye).length() > 12.0 {
            return None;
        }
        // The hit normal points back toward the eye, so adding it to the hit
        // cell yields the empty placement cell.
        let target = [
            result.hit_block.x + result.normal.x,
            result.hit_block.y + result.normal.y,
            result.hit_block.z + result.normal.z,
        ];
        let inside = target[0] >= 0
            && target[1] >= 0
            && target[2] >= 0
            && (target[0] as usize) < map.width()
            && (target[1] as usize) < map.height()
            && (target[2] as usize) < map.depth();
        if !inside || map.is_solid(target[0], target[1], target[2]) {
            return None;
        }
        let held = player.block_color();
        block_cursor_colored(
            target,
            [result.normal.x, result.normal.y, result.normal.z],
            [
                held.x as f32 / 255.0,
                held.y as f32 / 255.0,
                held.z as f32 / 255.0,
            ],
        )
    }

    /// Animation pose for the first-person viewmodel, derived from local
    /// movement, the walk cycle, reload state, crouch and the decaying
    /// mouse/fire impulses.
    fn viewmodel_pose(&self) -> ViewmodelPose {
        let Some(player) = self.game.local_player() else {
            return ViewmodelPose::default();
        };
        let velocity = player.velocity();
        let speed = (velocity.x * velocity.x + velocity.y * velocity.y).sqrt();
        let moving = (speed / 6.0).clamp(0.0, 1.0);
        let reload = if player.weapon().is_reloading() {
            player.weapon().get_reload_progress().clamp(0.0, 1.0)
        } else {
            0.0
        };
        ViewmodelPose {
            bob: player.get_walk_animation_progress() * (0.25 + 0.75 * moving),
            sway: self.viewmodel_sway,
            recoil: self.viewmodel_recoil,
            reload,
            crouch: if player.input().crouch { 1.0 } else { 0.0 },
        }
    }

    /// The local player's ears: eye position and look direction.
    ///
    /// `up` is world Z, matching `Player::right`, so the stereo field stays
    /// level even when the player looks up or down.
    fn listener(&self) -> Option<Listener> {
        let world = self.game.client_world();
        let local = world.local_player_index()?;
        let player = world.get_player(local)?;
        Some(Listener::new(
            player.eye(),
            player.front(),
            Vector3::make(0.0, 0.0, 1.0),
        ))
    }

    fn drain_audio(&mut self) {
        let events: Vec<SoundEvent> = self.audio_queue.lock().unwrap().drain(..).collect();
        if events.is_empty() {
            return;
        }
        let listener = self.listener();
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

            let source = event.position.or_else(|| {
                let player = self
                    .game
                    .client_world()
                    .get_player(event.player? as usize)?;
                Some(match event.kind {
                    // Shots ring out at the muzzle, near the eye.
                    SoundKind::WeaponFire => player.eye(),
                    // Footsteps and handling noise come from the feet/body.
                    _ => player.position(),
                })
            });

            let (gain, pan) = match listener {
                Some(listener) => {
                    // A sound with no known source (local hurt, build errors)
                    // originates at the listener: centered and at full gain.
                    let source = source.unwrap_or(listener.position);
                    let params = spatialize(&listener, source, AUDIO_MAX_DISTANCE, AUDIO_ROLLOFF);
                    (params.gain, params.pan)
                }
                // No live local player yet: keep the sound audible and centered.
                None => (AUDIO_FALLBACK_GAIN, 0.0),
            };
            if gain > 0.0 {
                sounds.push((sfx, gain, pan));
            }
        }
        let Some(audio) = self.audio.as_mut() else {
            return;
        };
        for (sfx, gain, pan) in sounds {
            audio.play(sfx, gain, pan);
        }
    }

    /// Ages the local muzzle flash and drops it once its lifetime ends.
    fn advance_muzzle_flash(&mut self, dt: f32) {
        let expired = if let Some(flash) = self.muzzle_flash.as_mut() {
            flash.advance(dt);
            flash.is_expired()
        } else {
            false
        };
        if expired {
            self.muzzle_flash = None;
        }
    }

    /// Places the local muzzle flash at the viewmodel barrel tip.
    ///
    /// The viewmodel lives in view space (X right, Y up, -Z forward); this
    /// converts its posed muzzle point into world space with the local
    /// player's basis so the flash lands exactly where the gun points.
    fn spawn_local_muzzle_flash(&mut self) {
        let Some(kind) = self.local_viewmodel() else {
            return;
        };
        let Some(muzzle) = viewmodel_muzzle_posed(kind, &self.viewmodel_pose()) else {
            return;
        };
        let Some((eye, front, right, up)) = self
            .game
            .local_player()
            .map(|player| (player.eye(), player.front(), player.right(), player.up()))
        else {
            return;
        };
        let position = eye + right * muzzle[0] + up * muzzle[1] + front * (-muzzle[2]);
        let size = match kind {
            WeaponKind::Shotgun => 0.12,
            WeaponKind::Rifle => 0.09,
            WeaponKind::Smg => 0.075,
            _ => 0.085,
        };
        self.muzzle_flash = Some(muzzle_flash([position.x, position.y, position.z], size));
    }

    /// Turns queued authoritative-world events into local effect entities.
    ///
    /// The server listener already saw the authoritative positions, so the
    /// tracer and explosion events carry exact world coordinates. Casing and
    /// muzzle-flash spawns look the player up in the client world, which the
    /// snapshot that produced the event has just updated.
    fn spawn_effects(&mut self) {
        let effects: Vec<EffectSpawn> = self.effect_queue.lock().unwrap().drain(..).collect();
        for effect in effects {
            match effect {
                EffectSpawn::BlockAction { position, action } => {
                    if let Err(err) = self.game.send_block_action(position, action) {
                        eprintln!("block action error: {err}");
                    }
                }
                EffectSpawn::BlockLine { start, end } => {
                    if let Err(err) = self.game.send_block_line(start, end) {
                        eprintln!("block line error: {err}");
                    }
                }
                EffectSpawn::GrenadeThrown(grenade) => {
                    if let Err(err) = self.game.send_grenade(&grenade) {
                        eprintln!("grenade error: {err}");
                    }
                }
                EffectSpawn::HitPlayer { target, hit_type } => {
                    if let Err(err) = self.game.send_hit(target, hit_type) {
                        eprintln!("hit error: {err}");
                    }
                }
                EffectSpawn::WeaponFire { player } => {
                    let Some((eye, front, right)) = self
                        .game
                        .client_world()
                        .get_player(player as usize)
                        .map(|player| (player.eye(), player.front(), player.right()))
                    else {
                        continue;
                    };
                    let muzzle = eye + front * 0.35;
                    let fly = (right + Vector3::make(0.0, 0.0, 0.55)).normalize();
                    self.entities
                        .push(LocalEntity::GunCasing(GunCasing::new(muzzle, front, fly)));

                    if player == self.game.local_player_id() {
                        self.viewmodel_recoil = 1.0;
                        self.spawn_local_muzzle_flash();
                    } else {
                        // Remote players get a world-space particle flash; the
                        // local player's flash is the additive viewmodel one.
                        let mut flash =
                            ParticleSpriteEntity::new(Vector4::make(1.0, 0.82, 0.32, 1.0));
                        flash.set_life_time(0.06, 0.0, 0.06);
                        flash.set_trajectory(muzzle, Vector3::zero(), 1.0, 0.0);
                        flash.set_radius(0.09, 0.0, 1.0);
                        flash.set_additive(true);
                        flash.set_block_hit_action(BlockHitAction::Ignore);
                        self.entities.push(LocalEntity::Particle(flash));
                    }
                }
                EffectSpawn::Tracer { start, end } => {
                    if (end - start).length() > 1e-4 {
                        self.entities
                            .push(LocalEntity::Tracer(Tracer::with_random_offset(
                                start,
                                end,
                                BULLET_VELOCITY,
                            )));
                    }
                }
                EffectSpawn::BlockHit {
                    position,
                    block,
                    normal,
                } => {
                    // Bullet/spade hit positions sit exactly on the block
                    // face; push the debris slightly outward so it does not
                    // start inside the solid voxel.
                    let surface = position
                        + Vector3::make(normal.x as f32, normal.y as f32, normal.z as f32) * 0.15;
                    let color = self.block_hit_color(block);
                    for _ in 0..5 {
                        let velocity = Vector3::make(
                            random_unit() * 3.5,
                            random_unit() * 3.5,
                            1.0 + sample_random_float() * 2.0,
                        );
                        push_particle(
                            &mut self.entities,
                            surface,
                            velocity,
                            color,
                            0.045 + sample_random_float() * 0.03,
                            IMPACT_PARTICLE_LIFETIME,
                            false,
                            1.0,
                        );
                    }

                    let mut dust =
                        SmokeSpriteEntity::new(Vector4::make(0.55, 0.50, 0.44, 0.55), 60.0);
                    dust.particle.set_life_time(0.35, 0.02, 0.3);
                    dust.particle
                        .set_trajectory(surface, Vector3::make(0.0, 0.0, 0.6), 0.7, -0.05);
                    dust.particle.set_radius(0.12, 0.35, 0.8);
                    dust.particle.set_block_hit_action(BlockHitAction::Ignore);
                    self.entities.push(LocalEntity::Smoke(dust));
                }
                EffectSpawn::Explosion { position } => {
                    for _ in 0..9 {
                        let offset = Vector3::make(
                            random_unit() * 0.5,
                            random_unit() * 0.5,
                            sample_random_float() * 0.8,
                        );
                        let velocity = Vector3::make(
                            random_unit() * 2.5,
                            random_unit() * 2.5,
                            1.0 + sample_random_float() * 2.5,
                        );
                        let color =
                            Vector4::make(1.0, 0.45 + sample_random_float() * 0.35, 0.12, 1.0);
                        push_particle(
                            &mut self.entities,
                            position + offset,
                            velocity,
                            color,
                            0.12 + sample_random_float() * 0.12,
                            0.5 + sample_random_float() * 0.5,
                            true,
                            0.4,
                        );
                    }
                    for _ in 0..7 {
                        let offset = Vector3::make(
                            random_unit() * 0.7,
                            random_unit() * 0.7,
                            sample_random_float() * 0.7,
                        );
                        let velocity = Vector3::make(
                            random_unit() * 0.8,
                            random_unit() * 0.8,
                            0.6 + sample_random_float() * 0.8,
                        );
                        let mut smoke = SmokeSpriteEntity::with_type(
                            Vector4::make(0.30, 0.30, 0.32, 0.55),
                            60.0,
                            SmokeType::Explosion,
                        );
                        smoke
                            .particle
                            .set_life_time(1.0 + sample_random_float() * 0.6, 0.05, 0.8);
                        smoke
                            .particle
                            .set_trajectory(position + offset, velocity, 0.8, -0.05);
                        smoke
                            .particle
                            .set_radius(0.45 + sample_random_float() * 0.35, 0.9, 0.8);
                        smoke.particle.set_block_hit_action(BlockHitAction::Ignore);
                        self.entities.push(LocalEntity::Smoke(smoke));
                    }
                }
                EffectSpawn::FallingBlocks { blocks } => {
                    // A huge structural collapse would allocate a very large
                    // chunk; normal gameplay clusters are small. Skip the
                    // visual chunk (the map edit itself is unaffected) rather
                    // than risk a memory spike on a low-RAM machine.
                    if !blocks.is_empty() && blocks.len() <= 512 {
                        if let Ok(block) = FallingBlock::new(&blocks) {
                            self.entities.push(LocalEntity::FallingBlock(block));
                        }
                    }
                }
            }
        }
    }

    /// Advances the local entities against the client map and prunes expired
    /// ones. An empty list is a no-op (and never panics).
    fn update_entities(&mut self, dt: f32) {
        let dt = dt.clamp(0.0, 0.1);
        if dt <= 0.0 {
            return;
        }
        let Some(map) = self.game.client_world().map() else {
            return;
        };
        let clip = |x: i32, y: i32, z: i32| map.is_solid(x, y, z);
        self.entities.update(dt, &clip);
    }

    /// Converts simulated entities into renderer instances.
    fn collect_effects(&self) -> Vec<EffectInstance> {
        let mut effects = Vec::with_capacity(self.entities.len());
        for entity in self.entities.entities() {
            match entity {
                LocalEntity::Tracer(tracer) => {
                    let Some((start, end)) = tracer.visible_segment() else {
                        continue;
                    };
                    let color = tracer.color();
                    effects.push(EffectInstance::Tracer {
                        start: vec3_array(start),
                        end: vec3_array(end),
                        width: 0.045,
                        color: [color.x, color.y, color.z, color.w],
                    });
                }
                LocalEntity::GunCasing(casing) => {
                    effects.push(EffectInstance::Sprite {
                        position: vec3_array(casing.position()),
                        size: CASING_SIZE,
                        color: [0.85, 0.68, 0.24, 1.0],
                    });
                }
                LocalEntity::Particle(particle) => {
                    let color = particle.color();
                    let alpha = (color.w * particle.fade_alpha()).clamp(0.0, 1.0);
                    if alpha <= 0.0 {
                        continue;
                    }
                    effects.push(EffectInstance::Sprite {
                        position: vec3_array(particle.position()),
                        size: particle.size().max(0.01),
                        color: [color.x, color.y, color.z, alpha],
                    });
                }
                LocalEntity::Smoke(smoke) => {
                    let particle = &smoke.particle;
                    let color = particle.color();
                    let alpha = (color.w * particle.fade_alpha()).clamp(0.0, 1.0);
                    if alpha <= 0.0 {
                        continue;
                    }
                    effects.push(EffectInstance::Smoke {
                        position: vec3_array(particle.position()),
                        size: particle.size().max(0.05),
                        color: [color.x, color.y, color.z, alpha],
                    });
                }
                LocalEntity::FallingBlock(block) => {
                    let size = block.size();
                    let half_extents = [
                        (size.x as f32 * 0.5).max(0.05),
                        (size.y as f32 * 0.5).max(0.05),
                        (size.z as f32 * 0.5).max(0.05),
                    ];
                    effects.push(EffectInstance::Block {
                        center: vec3_array(block.position()),
                        half_extents,
                        axes: block_axes(&block.matrix()),
                        color: [0.56, 0.50, 0.44, 1.0],
                    });
                }
                LocalEntity::Corpse(_) => {}
            }
        }
        if let Some(flash) = self.muzzle_flash.and_then(|flash| flash.instance()) {
            effects.push(flash);
        }
        if let Some(cursor) = self.local_block_cursor() {
            effects.push(cursor);
        }
        effects
    }

    /// Color of the hit block, falling back to a neutral stone tone when the
    /// position is outside the map or no map is loaded.
    fn block_hit_color(&self, block: IntVector3) -> Vector4 {
        let packed = self
            .game
            .client_world()
            .map()
            .filter(|map| {
                block.x >= 0
                    && block.y >= 0
                    && block.z >= 0
                    && (block.x as usize) < map.width()
                    && (block.y as usize) < map.height()
                    && (block.z as usize) < map.depth()
            })
            .map(|map| map.get_color(block.x, block.y, block.z))
            .unwrap_or(0x00b0_9c_84);
        Vector4::make(
            (packed & 0xff) as f32 / 255.0,
            ((packed >> 8) & 0xff) as f32 / 255.0,
            ((packed >> 16) & 0xff) as f32 / 255.0,
            1.0,
        )
    }

    fn turn_local_player(&mut self, longitude: f32, latitude: f32) {
        // The local match turns the authoritative player; the remote session
        // predicts the turn locally and sends the orientation on its next
        // position tick.
        self.game.turn(longitude, latitude);
        self.viewmodel_sway =
            (self.viewmodel_sway + (longitude.abs() + latitude.abs()) * 10.0).clamp(0.0, 1.0);
    }

    fn grab_cursor(&mut self) {
        if self.cursor_locked {
            self.window.set_cursor_visible(false);
            return;
        }
        // Try Locked directly first; toggling None -> Locked immediately can
        // cause Wayland compositors to reject or cancel the pointer lock.
        match self.window.set_cursor_grab(CursorGrabMode::Locked) {
            Ok(()) => {
                eprintln!("[input] pointer locked (360-degree relative look enabled)");
                self.cursor_locked = true;
                self.cursor_grabbed = true;
                self.window.set_cursor_visible(false);
            }
            Err(error) => {
                eprintln!("[input] pointer lock unavailable ({error}); using confined cursor");
                match self.window.set_cursor_grab(CursorGrabMode::Confined) {
                    Ok(()) => {
                        self.cursor_locked = false;
                        self.cursor_grabbed = true;
                        self.window.set_cursor_visible(false);
                    }
                    Err(error) => {
                        eprintln!("[input] cursor grab failed: {error}");
                        self.cursor_locked = false;
                        self.cursor_grabbed = false;
                        self.window.set_cursor_visible(true);
                    }
                }
            }
        }
    }
}

fn vec3_array(v: Vector3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

/// Uniform random value in `[-1, 1]`.
fn random_unit() -> f32 {
    sample_random_float() * 2.0 - 1.0
}

/// Builds a debris particle with the shared fade and collision rules.
#[allow(clippy::too_many_arguments)]
fn push_particle(
    list: &mut LocalEntityList,
    position: Vector3,
    velocity: Vector3,
    color: Vector4,
    size: f32,
    lifetime: f32,
    additive: bool,
    gravity_scale: f32,
) {
    let mut particle = ParticleSpriteEntity::new(color);
    particle.set_life_time(lifetime, 0.02, (lifetime * 0.6).max(0.01));
    particle.set_trajectory(position, velocity, 0.6, gravity_scale);
    particle.set_radius(size, size * 0.6, 0.9);
    particle.set_rotation(
        sample_random_float() * std::f32::consts::TAU,
        random_unit() * 4.0,
    );
    particle.set_additive(additive);
    particle.set_block_hit_action(BlockHitAction::BounceWeak);
    list.push(LocalEntity::Particle(particle));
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
    keybinds: KeyBindings,
    mouse_primary: bool,
    mouse_secondary: bool,
    camera: Camera,
    bots: usize,
    /// Team/weapon selected at startup (`--team`, `--weapon`).
    team: i32,
    weapon: WeaponType,
    /// Address from `--connect`, consumed when the graphics are created.
    connect: Option<String>,
    /// Last pointer position in window (physical) coordinates.
    pointer: (f64, f64),
}

impl App {
    fn new(
        camera: Camera,
        bots: usize,
        team: i32,
        weapon: WeaponType,
        connect: Option<String>,
    ) -> Self {
        Self {
            graphics: None,
            keys: HashSet::new(),
            keybinds: KeyBindings::default(),
            mouse_primary: false,
            mouse_secondary: false,
            camera,
            bots,
            team,
            weapon,
            connect,
            pointer: (-1.0, -1.0),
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
        let audio_queue = Arc::new(Mutex::new(Vec::new()));
        let effect_queue = Arc::new(Mutex::new(Vec::new()));
        let feedback = Arc::new(Mutex::new(FeedbackSignals::default()));
        let game = GameSession::local(build_local_match(
            self.bots,
            self.team,
            self.weapon,
            &audio_queue,
            &effect_queue,
            &feedback,
        )?);

        let renderer = Renderer::new(
            &gpu,
            game.client_world().map().expect("local match has a map"),
        )?;

        let mut graphics = Graphics::new(
            gpu,
            window,
            game,
            self.bots,
            audio_queue,
            effect_queue,
            feedback,
            renderer,
            self.connect.take(),
            self.team,
            self.weapon,
        )?;
        if let Some(target) = graphics.pending_connect.take() {
            eprintln!("connecting to {target}");
            if let Err(err) = graphics.connect_to(&target) {
                eprintln!("openspades: {err}");
            }
        }
        self.camera = graphics.camera;
        self.graphics = Some(graphics);
        eprintln!(
            "controls: WASD move, Space jump, Ctrl crouch, Shift sprint, V sneak, \
             1-4 tools, R reload, mouse fire, hold Tab scoreboard, T/Y chat, ` console, \
             F1 preferences, Esc menu"
        );
        Ok(())
    }

    /// Applies a menu choice. `Play` enters the offline match, `Connect` opens
    /// the server editor, `Team`/`Weapon` cycle the next match options,
    /// `Preferences` opens the settings panel and `Quit` closes the window.
    fn activate_menu_action(&mut self, action: MenuAction, event_loop: &ActiveEventLoop) {
        match action {
            MenuAction::Play => {
                if let Some(graphics) = self.graphics.as_mut()
                    && let Err(err) = graphics.start_local_game()
                {
                    eprintln!("could not start the offline match: {err}");
                }
            }
            MenuAction::Connect | MenuAction::JoinServer => {
                if let Some(graphics) = self.graphics.as_mut() {
                    graphics.open_connect_editor();
                }
            }
            MenuAction::CycleTeam => {
                if let Some(graphics) = self.graphics.as_mut() {
                    graphics.cycle_team();
                }
            }
            MenuAction::CycleWeapon => {
                if let Some(graphics) = self.graphics.as_mut() {
                    graphics.cycle_weapon();
                }
            }
            MenuAction::Preferences => {
                if let Some(graphics) = self.graphics.as_mut() {
                    graphics.set_ui_mode(UiMode::Preferences);
                }
            }
            MenuAction::Quit => event_loop.exit(),
        }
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
            WindowEvent::Focused(focused) => {
                if let Some(graphics) = self.graphics.as_mut() {
                    if focused
                        && graphics.screen == AppScreen::Playing
                        && !graphics.ui_mode.is_active()
                    {
                        graphics.grab_cursor();
                    } else if !focused {
                        graphics.release_cursor();
                    }
                }
            }
            WindowEvent::CursorEntered { .. } => {
                if let Some(graphics) = self.graphics.as_mut() {
                    if graphics.screen == AppScreen::Playing
                        && !graphics.ui_mode.is_active()
                        && !graphics.cursor_locked
                    {
                        graphics.grab_cursor();
                    }
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Released {
                    if let PhysicalKey::Code(code) = event.physical_key {
                        self.keys.remove(&code);
                    }
                    return;
                }
                if event.state != ElementState::Pressed {
                    return;
                }

                let (screen, mode) = self
                    .graphics
                    .as_ref()
                    .map_or((AppScreen::Playing, UiMode::Game), |graphics| {
                        (graphics.screen, graphics.ui_mode)
                    });
                if mode.is_active() {
                    if matches!(event.logical_key, Key::Named(NamedKey::Escape)) {
                        if let Some(graphics) = self.graphics.as_mut() {
                            graphics.set_ui_mode(UiMode::Game);
                        }
                    } else if matches!(event.logical_key, Key::Named(NamedKey::F1)) {
                        if let Some(graphics) = self.graphics.as_mut() {
                            let target = if mode == UiMode::Preferences {
                                UiMode::Game
                            } else {
                                UiMode::Preferences
                            };
                            graphics.set_ui_mode(target);
                        }
                    } else if let Some(graphics) = self.graphics.as_mut() {
                        graphics.handle_ui_key(&event);
                    }
                    return;
                }

                if screen == AppScreen::Playing {
                    if let PhysicalKey::Code(code) = event.physical_key {
                        let step = match code {
                            KeyCode::ArrowLeft => -1,
                            KeyCode::ArrowRight => 1,
                            KeyCode::ArrowUp => -8,
                            KeyCode::ArrowDown => 8,
                            _ => 0,
                        };
                        if step != 0 {
                            if let Some(graphics) = self.graphics.as_mut() {
                                if graphics.game.local_tool() == Some(ToolType::Block) {
                                    graphics.cycle_block_color(step);
                                    return;
                                }
                            }
                        }
                    }
                }

                if matches!(event.logical_key, Key::Named(NamedKey::Escape)) {
                    // Remote play and the connection screen disconnect and
                    // return to the menu instead of quitting the process.
                    if screen != AppScreen::Menu {
                        if let Some(graphics) = self.graphics.as_mut() {
                            graphics.show_menu();
                        }
                        self.keys.clear();
                        self.mouse_primary = false;
                        self.mouse_secondary = false;
                        self.pointer = (-1.0, -1.0);
                    }
                    return;
                }
                if screen != AppScreen::Loading
                    && matches!(event.logical_key, Key::Named(NamedKey::F1))
                {
                    if let Some(graphics) = self.graphics.as_mut() {
                        graphics.set_ui_mode(UiMode::Preferences);
                    }
                    return;
                }

                if screen == AppScreen::Loading {
                    if matches!(event.logical_key, Key::Named(NamedKey::Enter))
                        && let Some(graphics) = self.graphics.as_mut()
                        && graphics.game.phase() == SessionPhase::Failed
                        && let Err(err) = graphics.reconnect()
                    {
                        graphics.connect_error = Some(err);
                    }
                    return;
                }

                if screen == AppScreen::Menu {
                    let key = match event.logical_key {
                        Key::Named(NamedKey::ArrowUp) => Some(MenuKey::Up),
                        Key::Named(NamedKey::ArrowDown) => Some(MenuKey::Down),
                        Key::Named(NamedKey::Enter) => Some(MenuKey::Enter),
                        _ => None,
                    };
                    let action = key.and_then(|key| {
                        self.graphics
                            .as_mut()
                            .and_then(|graphics| graphics.menu.on_key(key))
                    });
                    if let Some(action) = action {
                        self.activate_menu_action(action, event_loop);
                    }
                    return;
                }

                if let PhysicalKey::Code(code) = event.physical_key {
                    let overlay = if key_code_matches(code, self.keybinds.get(BindAction::ChatGlobal))
                    {
                        Some(UiMode::ChatGlobal)
                    } else if key_code_matches(code, self.keybinds.get(BindAction::ChatTeam)) {
                        Some(UiMode::ChatTeam)
                    } else if key_code_matches(code, self.keybinds.get(BindAction::Console)) {
                        Some(UiMode::Console)
                    } else {
                        None
                    };
                    if let Some(mode) = overlay {
                        if let Some(graphics) = self.graphics.as_mut() {
                            graphics.set_ui_mode(mode);
                        }
                        return;
                    }
                    self.keys.insert(code);

                    if key_code_matches(code, self.keybinds.get(BindAction::ToolSpade)) {
                        self.select_tool(ToolType::Spade);
                    } else if key_code_matches(code, self.keybinds.get(BindAction::ToolBlock)) {
                        self.select_tool(ToolType::Block);
                    } else if key_code_matches(code, self.keybinds.get(BindAction::ToolWeapon)) {
                        self.select_tool(ToolType::Weapon);
                    } else if key_code_matches(code, self.keybinds.get(BindAction::ToolGrenade)) {
                        self.select_tool(ToolType::Grenade);
                    } else if key_code_matches(code, self.keybinds.get(BindAction::Reload))
                        && let Some(graphics) = self.graphics.as_mut()
                        && let Err(err) = graphics.game.reload()
                    {
                        eprintln!("reload error: {err}");
                    }
                }
            }
            WindowEvent::Ime(Ime::Commit(text)) => {
                if let Some(graphics) = self.graphics.as_mut() {
                    graphics.handle_ime_commit(&text);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = (position.x, position.y);
                let menu_hover = self.graphics.as_ref().is_some_and(|graphics| {
                    graphics.screen == AppScreen::Menu && !graphics.ui_mode.is_active()
                });
                if menu_hover {
                    let pointer = self.pointer;
                    if let Some(graphics) = self.graphics.as_mut() {
                        let (x, y) = graphics.pointer_to_hud(pointer.0, pointer.1);
                        graphics.menu.on_mouse_move(x, y);
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let pressed = state == ElementState::Pressed;
                let (screen, ui_active) = self
                    .graphics
                    .as_ref()
                    .map_or((AppScreen::Playing, false), |graphics| {
                        (graphics.screen, graphics.ui_mode.is_active())
                    });
                if screen == AppScreen::Menu {
                    if pressed && button == MouseButton::Left && !ui_active {
                        let pointer = self.pointer;
                        let action = self.graphics.as_mut().and_then(|graphics| {
                            let (x, y) = graphics.pointer_to_hud(pointer.0, pointer.1);
                            graphics.menu.on_click(x, y)
                        });
                        if let Some(action) = action {
                            self.activate_menu_action(action, event_loop);
                        }
                    }
                    return;
                }
                let ui_active = ui_active || screen != AppScreen::Playing;
                match button {
                    MouseButton::Left => {
                        self.mouse_primary = pressed;
                        if pressed && !ui_active {
                            if let Some(graphics) = self.graphics.as_mut() {
                                if !graphics.cursor_locked {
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
                let (start_screen, ui_active) = self
                    .graphics
                    .as_ref()
                    .map_or((AppScreen::Playing, false), |graphics| {
                        (graphics.screen, graphics.ui_mode.is_active())
                    });
                let suppressed = HashSet::new();
                let ui_active = ui_active || start_screen != AppScreen::Playing;
                let keys = if ui_active { &suppressed } else { &self.keys };
                let scoreboard_visible = start_screen == AppScreen::Playing
                    && !ui_active
                    && action_pressed(&self.keys, &self.keybinds, BindAction::Scoreboard);
                let primary = self.mouse_primary && !ui_active;
                let secondary = self.mouse_secondary && !ui_active;
                if let Some(graphics) = self.graphics.as_mut() {
                    let dt = now
                        .duration_since(graphics.last_frame)
                        .as_secs_f32()
                        .min(0.1);
                    graphics.last_frame = now;
                    graphics.scoreboard_visible = scoreboard_visible;
                    match start_screen {
                        AppScreen::Playing => {
                            graphics.update_world(keys, &self.keybinds, primary, secondary, dt);
                        }
                        AppScreen::Loading => graphics.update_loading(dt),
                        AppScreen::Menu => {}
                    }
                    graphics.refresh_hud(dt);
                    if let Err(err) = graphics.sync_render_map() {
                        eprintln!("openspades: could not mesh the new map: {err}");
                    }
                    // `update_world`/`update_connection` may have switched
                    // screens (remote match started, connection lost).
                    let screen = graphics.screen;
                    let players = graphics.collect_player_models();
                    let map_objects = if screen == AppScreen::Playing {
                        graphics.collect_map_objects()
                    } else {
                        Vec::new()
                    };
                    let viewmodel = if screen == AppScreen::Playing {
                        graphics.local_viewmodel()
                    } else {
                        None
                    };
                    let effects = if screen == AppScreen::Playing {
                        graphics.collect_effects()
                    } else {
                        Vec::new()
                    };
                    let viewmodel_pose = if screen == AppScreen::Playing {
                        graphics.viewmodel_pose()
                    } else {
                        ViewmodelPose::default()
                    };
                    let hud_bitmap = graphics.hud_bitmap.as_ref();
                    if let Err(err) = graphics.renderer.draw_with_players_objects(
                        &mut graphics.gpu,
                        &graphics.camera,
                        &players,
                        &map_objects,
                        viewmodel,
                        &viewmodel_pose,
                        &effects,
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
                if graphics.screen == AppScreen::Playing
                    && graphics.ui_mode == UiMode::Game
                    && graphics.cursor_grabbed
                {
                    let (longitude, latitude) = mouse_look_delta(delta.0, delta.1);
                    graphics.turn_local_player(longitude, latitude);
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

/// Converts winit mouse motion (pixels, Y down) into `(longitude, latitude)`.
///
/// Yaw grows counter-clockwise, so a rightward mouse delta decreases it. Winit
/// Y grows downward, so a downward mouse delta decreases latitude (looks down).
fn mouse_look_delta(dx: f64, dy: f64) -> (f32, f32) {
    (-(dx as f32) * 0.0025, -(dy as f32) * 0.0025)
}

/// Builds the procedural map objects for the client world, mirroring
/// `Client::DrawCTFObjects` and `Client::DrawTCObjects`.
///
/// CTF: one checkpoint at each team base, and the intel at its home flag
/// position only while the *other* team does not carry it. A carried intel is
/// attached to the carrier's torso in the flag owner's color. TC: one
/// checkpoint per territory, white when unowned (`owner_team_id == 2`).
fn map_objects_from_world(world: &osp_client::World) -> Vec<MapObjectModel> {
    let Some(mode) = world.get_mode() else {
        return Vec::new();
    };

    if let Some(ctf) = mode.as_any().downcast_ref::<CtfGameMode>() {
        let mut objects = Vec::with_capacity(4);
        for team_index in 0..2usize {
            let team = ctf.team(team_index);
            let team_id = team_index as i32;
            let color = map_object_team_color(world, team_id);
            objects.push(MapObjectModel::checkpoint(team.base_pos, color));

            // `DrawCTFObjects`: a team's flag is at home unless the other
            // team carries it.
            if !ctf.team(1 - team_index).has_intel {
                objects.push(MapObjectModel::intel(team.flag_pos, color));
            }

            // `ClientPlayer`: the carried intel uses the other team's color
            // and is drawn at the carrier's torso.
            if team.has_intel {
                let carrier = team.carrier as usize;
                if let Some(player) = world.get_player(carrier)
                    && player.is_alive()
                    && player.team_id() == team_id
                {
                    let mut position = player.position();
                    position.z += 0.70;
                    let carried_color = map_object_team_color(world, 1 - team_id);
                    objects.push(MapObjectModel::intel(position, carried_color));
                }
            }
        }
        return objects;
    }

    if let Some(tc) = mode.as_any().downcast_ref::<TcGameMode>() {
        let mut objects = Vec::with_capacity(tc.num_territories());
        for index in 0..tc.num_territories() {
            let Some(territory) = tc.territory(index) else {
                continue;
            };
            let color = if (0..2).contains(&territory.owner_team_id) {
                map_object_team_color(world, territory.owner_team_id)
            } else {
                [1.0, 1.0, 1.0]
            };
            objects.push(MapObjectModel::checkpoint(territory.pos, color));
        }
        return objects;
    }

    Vec::new()
}

/// Team color normalized to `0..=1`. Falls back to the renderer palette when
/// the client world still has the default black team color (no state applied
/// yet), so the objects never disappear into a black silhouette.
fn map_object_team_color(world: &osp_client::World, team_id: i32) -> [f32; 3] {
    let color = world.get_team(team_id).color;
    if color.x == 0 && color.y == 0 && color.z == 0 {
        team_color(team_id)
    } else {
        [
            (color.x as f32 / 255.0).clamp(0.0, 1.0),
            (color.y as f32 / 255.0).clamp(0.0, 1.0),
            (color.z as f32 / 255.0).clamp(0.0, 1.0),
        ]
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let program = args
        .first()
        .cloned()
        .unwrap_or_else(|| "openspades".to_owned());

    if args.get(1).map(String::as_str) == Some("--server") {
        let server_program = format!("{program} --server");
        return osp_server::cli::run_from_args(&server_program, &args[2..]);
    }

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
    let mut app = App::new(
        options.camera,
        options.bots,
        options.team,
        options.weapon,
        options.connect,
    );
    if let Err(err) = event_loop.run_app(&mut app) {
        eprintln!("openspades: event loop failed: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_right_turns_right_and_mouse_down_looks_down() {
        let (longitude, latitude) = mouse_look_delta(10.0, 0.0);
        assert!(longitude < 0.0, "rightward motion must decrease yaw");
        assert_eq!(latitude, 0.0);
        let (longitude, latitude) = mouse_look_delta(0.0, 10.0);
        assert_eq!(longitude, 0.0);
        assert!(latitude < 0.0, "downward motion must look down");
    }

    #[test]
    fn team_and_weapon_default_to_green_and_rifle() {
        let options = parse_options(&[]).unwrap();
        assert_eq!(options.team, TEAM_GREEN);
        assert_eq!(options.weapon, WeaponType::Rifle);
    }

    #[test]
    fn cli_parses_team_and_weapon() {
        let args: Vec<String> = ["--team", "green", "--weapon", "smg"]
            .iter()
            .map(|arg| (*arg).to_owned())
            .collect();
        let options = parse_options(&args).unwrap();
        assert_eq!(options.team, TEAM_GREEN);
        assert_eq!(options.weapon, WeaponType::Smg);
        assert_eq!(team_label(options.team), "Green");
        assert_eq!(weapon_label(options.weapon), "SMG");
    }

    #[test]
    fn invalid_team_and_weapon_are_rejected() {
        let args = vec!["--team".to_owned(), "purple".to_owned()];
        assert!(parse_options(&args).is_err());
        let args = vec!["--weapon".to_owned(), "laser".to_owned()];
        assert!(parse_options(&args).is_err());
    }

    #[test]
    fn team_and_weapon_cycle_wrap_around() {
        assert_eq!(next_team(TEAM_BLUE), TEAM_GREEN);
        assert_eq!(next_team(TEAM_GREEN), TEAM_BLUE);
        assert_eq!(next_weapon(WeaponType::Rifle), WeaponType::Smg);
        assert_eq!(next_weapon(WeaponType::Smg), WeaponType::Shotgun);
        assert_eq!(next_weapon(WeaponType::Shotgun), WeaponType::Rifle);
    }

    use osp_client::game_mode::{TcGameMode, TcTerritory};
    use osp_client::{GameProperties, Player, World};
    use osp_core::server_address::ProtocolVersion;
    use osp_render::models::MapObjectKind;

    fn ctf_world() -> World {
        let mut world = World::new(GameProperties::new(ProtocolVersion::V075));
        world.get_team_mut(0).color = IntVector3::make(64, 96, 200);
        world.get_team_mut(1).color = IntVector3::make(80, 180, 80);

        let mut ctf = CtfGameMode::new();
        for (team, base, flag) in [
            (
                0,
                Vector3::make(100.0, 100.0, 5.0),
                Vector3::make(104.0, 100.0, 5.0),
            ),
            (
                1,
                Vector3::make(400.0, 400.0, 6.0),
                Vector3::make(396.0, 400.0, 6.0),
            ),
        ] {
            let ctf_team = ctf.team_mut(team);
            ctf_team.base_pos = base;
            ctf_team.flag_pos = flag;
        }
        world.set_mode(Some(Box::new(ctf)));
        world
    }

    fn ctf_mode_mut(world: &mut World) -> &mut CtfGameMode {
        world
            .get_mode_mut()
            .expect("ctf mode")
            .as_any_mut()
            .downcast_mut::<CtfGameMode>()
            .expect("ctf mode")
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn map_objects_are_empty_without_a_mode() {
        let world = World::new(GameProperties::new(ProtocolVersion::V075));
        assert!(map_objects_from_world(&world).is_empty());
    }

    #[test]
    fn ctf_draws_two_checkpoints_and_two_home_flags_with_team_colors() {
        let world = ctf_world();
        let objects = map_objects_from_world(&world);
        assert_eq!(objects.len(), 4);

        // Per team: checkpoint at the base, intel at the home flag.
        assert_eq!(objects[0].kind, MapObjectKind::Checkpoint);
        assert_eq!(objects[0].position, Vector3::make(100.0, 100.0, 5.0));
        assert_eq!(objects[1].kind, MapObjectKind::Intel);
        assert_eq!(objects[1].position, Vector3::make(104.0, 100.0, 5.0));
        assert_eq!(objects[2].kind, MapObjectKind::Checkpoint);
        assert_eq!(objects[2].position, Vector3::make(400.0, 400.0, 6.0));
        assert_eq!(objects[3].kind, MapObjectKind::Intel);
        assert_eq!(objects[3].position, Vector3::make(396.0, 400.0, 6.0));

        // Blue vs green, normalized from the world team colors.
        assert!(close(objects[0].color[0], 64.0 / 255.0));
        assert!(close(objects[0].color[2], 200.0 / 255.0));
        assert!(close(objects[2].color[1], 180.0 / 255.0));
        assert_ne!(objects[0].color, objects[2].color);
        assert_eq!(objects[0].scale, 1.0);
        assert_eq!(objects[1].yaw, 0.0);
    }

    #[test]
    fn ctf_hides_the_home_flag_of_the_team_being_stolen_from() {
        let mut world = ctf_world();
        // Team 1 carries team 0's intel: team 0's home flag disappears.
        ctf_mode_mut(&mut world).team_mut(1).has_intel = true;

        let objects = map_objects_from_world(&world);
        assert_eq!(objects.len(), 3);
        let team0_flag = Vector3::make(104.0, 100.0, 5.0);
        assert!(
            !objects
                .iter()
                .any(|o| o.kind == MapObjectKind::Intel && o.position == team0_flag),
            "team 0's flag must be hidden while team 1 carries it"
        );
        // Team 1's own flag is still home.
        assert!(objects.iter().any(|o| {
            o.kind == MapObjectKind::Intel && o.position == Vector3::make(396.0, 400.0, 6.0)
        }));
    }

    #[test]
    fn ctf_carried_intel_follows_the_carrier_in_the_owner_color() {
        let mut world = ctf_world();
        {
            let team = ctf_mode_mut(&mut world).team_mut(0);
            team.has_intel = true;
            team.carrier = 3;
        }
        let player = Player::new(
            &world,
            3,
            WeaponType::Rifle,
            0,
            Vector3::make(50.0, 60.0, 7.0),
            IntVector3::make(0, 0, 0),
        )
        .expect("player");
        world.set_player(3, Some(player)).expect("player slot");

        let objects = map_objects_from_world(&world);
        // Two checkpoints, team 0's home flag (still at home) and the carried
        // intel; team 1's flag is hidden because team 0 carries it.
        assert_eq!(objects.len(), 4);
        let carried = objects
            .iter()
            .find(|o| o.kind == MapObjectKind::Intel && close(o.position.z, 7.7))
            .expect("carried intel");
        assert!(close(carried.position.x, 50.0));
        assert!(close(carried.position.y, 60.0));
        assert!(close(carried.position.z, 7.7), "attached above the torso");
        // The carried flag wears the color of the team it belongs to.
        assert!(close(carried.color[1], 180.0 / 255.0));
    }

    #[test]
    fn tc_draws_a_checkpoint_per_territory_and_white_when_unowned() {
        let mut world = World::new(GameProperties::new(ProtocolVersion::V075));
        world.get_team_mut(0).color = IntVector3::make(64, 96, 200);
        world.get_team_mut(1).color = IntVector3::make(80, 180, 80);

        let mut tc = TcGameMode::new();
        for (pos, owner) in [
            (Vector3::make(10.0, 20.0, 3.0), 0),
            (Vector3::make(30.0, 40.0, 4.0), 1),
            (Vector3::make(50.0, 60.0, 5.0), 2),
        ] {
            tc.add_territory(TcTerritory {
                pos,
                owner_team_id: owner,
                ..Default::default()
            });
        }
        world.set_mode(Some(Box::new(tc)));

        let objects = map_objects_from_world(&world);
        assert_eq!(objects.len(), 3);
        assert!(objects.iter().all(|o| o.kind == MapObjectKind::Checkpoint));
        assert_eq!(objects[0].position, Vector3::make(10.0, 20.0, 3.0));
        assert!(close(objects[0].color[0], 64.0 / 255.0));
        assert!(close(objects[1].color[1], 180.0 / 255.0));
        assert_eq!(objects[2].color, [1.0, 1.0, 1.0]);
    }
}
