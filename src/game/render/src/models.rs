//! Procedural player and weapon models.
//!
//! The project bundles no assets, so every model here is generated in Rust from
//! boxes (voxels). A player is a head, torso, two arms and two legs; the legs and
//! arms swing with a walk phase, and a weapon/tool differs per [`WeaponKind`]
//! (rifle, SMG, shotgun, spade, block, grenade). Team colors come from
//! [`team_color`], the head uses a distinct skin tone, and dead players lie on
//! the ground.
//!
//! The same vertex layout as the terrain (`position` + shaded `color`) is used,
//! so one small pipeline draws every model. [`PlayerModelRenderer`] rebuilds one
//! dynamic vertex/index buffer per frame for all visible players, draws them
//! against the terrain depth buffer, and draws a first-person viewmodel with its
//! own projection. [`viewmodel_muzzle`] reports where the first-person barrel
//! ends, which the app uses to place the muzzle flash.
//!
//! Everything above the GPU buffer creation is pure data: mesh generation and
//! its tests never touch `wgpu`.

use osp_core::math::{Matrix4, Vector3};
use wgpu::util::DeviceExt;

/// Depth format shared with the terrain pass.
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

pub const SHADER: &str = include_str!("shader.wgsl");

/// One model vertex: world/view-space position and a per-face shaded color.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ModelVertex {
    pub position: [f32; 3],
    pub color: [f32; 3],
}

/// Vertex/index data for a procedural model.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ModelMesh {
    pub vertices: Vec<ModelVertex>,
    pub indices: Vec<u32>,
}

impl ModelMesh {
    pub fn is_empty(&self) -> bool {
        self.vertices.is_empty() || self.indices.is_empty()
    }

    /// Appends `other`, shifting its indices by the current vertex count.
    pub fn append(&mut self, other: &ModelMesh) {
        let base = self.vertices.len() as u32;
        self.vertices.extend_from_slice(&other.vertices);
        self.indices
            .extend(other.indices.iter().map(|index| index + base));
    }
}

/// Body boxes per player: two legs, torso, two arms, the head and two eyes.
/// The held weapon adds one or two more boxes (see [`push_held_weapon`]).
pub const BODY_BOXES: usize = 8;
pub const VERTICES_PER_BOX: usize = 24;
pub const INDICES_PER_BOX: usize = 36;

/// Weapon (or tool) shown in a player's hands and in the first-person view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WeaponKind {
    /// The default: a rifle.
    #[default]
    Rifle,
    Smg,
    Shotgun,
    Spade,
    Block,
    Grenade,
    /// Nothing held (dead players, or a caller that wants an empty hand).
    None,
}

/// Animation input for the first-person viewmodel.
///
/// All fields are zero in the rest pose; nonzero values are applied as small
/// view-space offsets and rotations. The app derives them from the local
/// player each frame, but the builder stays pure so it can be tested without a
/// GPU.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ViewmodelPose {
    /// Walk-cycle phase in radians; drives vertical bob and a small roll.
    pub bob: f32,
    /// Recent mouse-look sway in `0..=1`; shifts and yaws the model.
    pub sway: f32,
    /// Firing recoil impulse in `0..=1`; kicks the model up and back.
    pub recoil: f32,
    /// Reload progress in `0..=1`; dips and rotates the model.
    pub reload: f32,
    /// Crouch amount in `0..=1`; lowers the model slightly.
    pub crouch: f32,
}

/// Visual input for one player model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerModel {
    /// Eye/feet reference position from the client `World` (z is up here).
    pub position: Vector3,
    /// Facing direction, usually `Player::front()`.
    pub front: Vector3,
    pub team_id: i32,
    pub weapon: WeaponKind,
    pub alive: bool,
    pub crouch: bool,
    /// Walk cycle phase in radians; changing it swings the limbs.
    pub walk_phase: f32,
}

impl PlayerModel {
    pub fn new(position: Vector3, front: Vector3, team_id: i32) -> Self {
        Self {
            position,
            front,
            team_id,
            weapon: WeaponKind::Rifle,
            alive: true,
            crouch: false,
            walk_phase: 0.0,
        }
    }
}

/// Team palette, matching the blue/green teams of the local match.
pub const TEAM_COLORS: [[f32; 3]; 2] = [[0.25, 0.38, 0.80], [0.30, 0.68, 0.30]];

const NEUTRAL_TEAM: [f32; 3] = [0.55, 0.55, 0.60];
/// Skin tone for the head, distinct from every team color.
pub const HEAD_COLOR: [f32; 3] = [0.87, 0.70, 0.55];

const GUNMETAL: [f32; 3] = [0.20, 0.21, 0.24];
const GUN_ACCENT: [f32; 3] = [0.36, 0.37, 0.40];
const BLADE: [f32; 3] = [0.64, 0.66, 0.70];
const HANDLE: [f32; 3] = [0.45, 0.30, 0.16];
const WOOD: [f32; 3] = [0.52, 0.34, 0.18];
const SMG_POLYMER: [f32; 3] = [0.16, 0.19, 0.23];
const RIFLE_STOCK: [f32; 3] = [0.27, 0.28, 0.31];
const BLOCK_BODY: [f32; 3] = [0.72, 0.68, 0.56];
const GRENADE_GREEN: [f32; 3] = [0.24, 0.34, 0.22];
const GRENADE_CAP: [f32; 3] = [0.48, 0.49, 0.52];

/// Team color for `team_id` (0 blue, 1 green, anything else neutral gray).
pub fn team_color(team_id: i32) -> [f32; 3] {
    match team_id {
        0 => TEAM_COLORS[0],
        1 => TEAM_COLORS[1],
        _ => NEUTRAL_TEAM,
    }
}

fn scaled(color: [f32; 3], factor: f32) -> [f32; 3] {
    [color[0] * factor, color[1] * factor, color[2] * factor]
}

// ---------------------------------------------------------------------------
// Box geometry
// ---------------------------------------------------------------------------

struct BoxFace {
    corners: [[f32; 3]; 4],
    shade: f32,
}

/// Six unit-cube faces with the same directional shading as the terrain.
const BOX_FACES: [BoxFace; 6] = [
    BoxFace {
        corners: [
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [1.0, 1.0, 1.0],
            [1.0, 0.0, 1.0],
        ],
        shade: 0.78,
    },
    BoxFace {
        corners: [
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 1.0, 1.0],
            [0.0, 1.0, 0.0],
        ],
        shade: 0.68,
    },
    BoxFace {
        corners: [
            [0.0, 1.0, 0.0],
            [0.0, 1.0, 1.0],
            [1.0, 1.0, 1.0],
            [1.0, 1.0, 0.0],
        ],
        shade: 0.86,
    },
    BoxFace {
        corners: [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 0.0, 1.0],
            [0.0, 0.0, 1.0],
        ],
        shade: 0.62,
    },
    BoxFace {
        corners: [
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 1.0],
            [1.0, 1.0, 1.0],
            [0.0, 1.0, 1.0],
        ],
        shade: 1.0,
    },
    BoxFace {
        corners: [
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
        ],
        shade: 0.45,
    },
];

/// Affine transform applied to generated box corners.
#[derive(Clone, Copy)]
struct Xform {
    m: [[f32; 3]; 3],
    t: [f32; 3],
}

impl Xform {
    const IDENTITY: Self = Self {
        m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        t: [0.0, 0.0, 0.0],
    };

    fn apply(&self, p: [f32; 3]) -> [f32; 3] {
        [
            self.m[0][0] * p[0] + self.m[0][1] * p[1] + self.m[0][2] * p[2] + self.t[0],
            self.m[1][0] * p[0] + self.m[1][1] * p[1] + self.m[1][2] * p[2] + self.t[1],
            self.m[2][0] * p[0] + self.m[2][1] * p[1] + self.m[2][2] * p[2] + self.t[2],
        ]
    }

    /// Returns `self ∘ child`: child is applied first, then self.
    fn then(&self, child: &Xform) -> Xform {
        let mut m = [[0.0f32; 3]; 3];
        for (row, out) in m.iter_mut().enumerate() {
            for (col, cell) in out.iter_mut().enumerate() {
                *cell = (0..3)
                    .map(|k| self.m[row][k] * child.m[k][col])
                    .sum::<f32>();
            }
        }
        let t = self.apply(child.t);
        Xform { m, t }
    }

    fn translate(t: [f32; 3]) -> Self {
        Xform {
            t,
            ..Xform::IDENTITY
        }
    }

    /// Rotation around the local X axis, around `pivot`.
    fn rotate_x(angle: f32, pivot: [f32; 3]) -> Self {
        let (s, c) = angle.sin_cos();
        let m = [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]];
        let rot = Xform {
            m,
            t: [0.0, 0.0, 0.0],
        };
        let translated = rot.apply(pivot);
        Xform {
            m,
            t: [
                pivot[0] - translated[0],
                pivot[1] - translated[1],
                pivot[2] - translated[2],
            ],
        }
    }

    /// Rotation around the local Y axis, around `pivot`.
    fn rotate_y(angle: f32, pivot: [f32; 3]) -> Self {
        let (s, c) = angle.sin_cos();
        let m = [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]];
        let rot = Xform {
            m,
            t: [0.0, 0.0, 0.0],
        };
        let translated = rot.apply(pivot);
        Xform {
            m,
            t: [
                pivot[0] - translated[0],
                pivot[1] - translated[1],
                pivot[2] - translated[2],
            ],
        }
    }

    /// Rotation around the local Z axis, around `pivot`.
    fn rotate_z(angle: f32, pivot: [f32; 3]) -> Self {
        let (s, c) = angle.sin_cos();
        let m = [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]];
        let rot = Xform {
            m,
            t: [0.0, 0.0, 0.0],
        };
        let translated = rot.apply(pivot);
        Xform {
            m,
            t: [
                pivot[0] - translated[0],
                pivot[1] - translated[1],
                pivot[2] - translated[2],
            ],
        }
    }

    /// Uniform scale around the local origin.
    fn scale(factor: f32) -> Self {
        Xform {
            m: [[factor, 0.0, 0.0], [0.0, factor, 0.0], [0.0, 0.0, factor]],
            t: [0.0, 0.0, 0.0],
        }
    }

    /// Places local model space (X right, Y forward, Z up) in the world.
    fn basis(position: Vector3, front: Vector3) -> Self {
        let mut forward = Vector3::make(front.x, front.y, 0.0);
        if forward.length() < 1e-5 {
            forward = Vector3::make(1.0, 0.0, 0.0);
        } else {
            forward = forward.normalize();
        }
        // Local +X is the player's right, local +Y is the facing direction.
        let right = Vector3::make(forward.y, -forward.x, 0.0);
        Xform {
            m: [
                [right.x, forward.x, 0.0],
                [right.y, forward.y, 0.0],
                [0.0, 0.0, 1.0],
            ],
            t: [position.x, position.y, position.z],
        }
    }
}

fn push_box(mesh: &mut ModelMesh, xf: &Xform, min: [f32; 3], max: [f32; 3], color: [f32; 3]) {
    for face in &BOX_FACES {
        let base = mesh.vertices.len() as u32;
        for corner in &face.corners {
            let local = [
                min[0] + (max[0] - min[0]) * corner[0],
                min[1] + (max[1] - min[1]) * corner[1],
                min[2] + (max[2] - min[2]) * corner[2],
            ];
            mesh.vertices.push(ModelVertex {
                position: xf.apply(local),
                color: scaled(color, face.shade),
            });
        }
        mesh.indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
}

// ---------------------------------------------------------------------------
// Player model
// ---------------------------------------------------------------------------

/// Builds one procedural humanoid for `model`.
pub fn build_player_model(model: &PlayerModel) -> ModelMesh {
    let mut mesh = ModelMesh::default();
    push_player_into(&mut mesh, model);
    mesh
}

/// Builds a single mesh holding every model in `models` (one draw call).
pub fn build_player_mesh(models: &[PlayerModel]) -> ModelMesh {
    let mut mesh = ModelMesh::default();
    let mut single = ModelMesh::default();
    for model in models {
        single.vertices.clear();
        single.indices.clear();
        push_player_into(&mut single, model);
        mesh.append(&single);
    }
    mesh
}

fn push_player_into(mesh: &mut ModelMesh, model: &PlayerModel) {
    let team = team_color(model.team_id);
    let pants = scaled(team, 0.55);
    let sleeves = scaled(team, 0.8);

    // Standing (0.85) or crouched (0.55) hip height; the upper body follows.
    let hip_z = if model.crouch { 0.55 } else { 0.85 };
    let torso_bottom = hip_z;
    let torso_top = torso_bottom + 0.57;
    let shoulder_z = torso_top - 0.06;
    let head_bottom = torso_top;
    let head_top = head_bottom + 0.32;
    let weapon_z = torso_bottom + 0.26;

    // A dead player lies on their back, feet at the origin, body along +Y.
    let pose = if model.alive {
        Xform::IDENTITY
    } else {
        Xform::rotate_x(-std::f32::consts::FRAC_PI_2, [0.0, 0.0, 0.0])
            .then(&Xform::translate([0.0, 0.0, 0.18]))
    };
    let body = Xform::basis(model.position, model.front).then(&pose);

    let swing = model.walk_phase.sin();
    let leg_angle = swing * 0.6;
    let arm_angle = -swing * 0.45;

    // Legs (rotated around the hip).
    let left_leg = body.then(&Xform::rotate_x(leg_angle, [-0.16, 0.0, hip_z]));
    push_box(
        mesh,
        &left_leg,
        [-0.26, -0.11, 0.0],
        [-0.06, 0.11, hip_z],
        pants,
    );
    let right_leg = body.then(&Xform::rotate_x(-leg_angle, [0.16, 0.0, hip_z]));
    push_box(
        mesh,
        &right_leg,
        [0.06, -0.11, 0.0],
        [0.26, 0.11, hip_z],
        pants,
    );

    // Torso.
    push_box(
        mesh,
        &body,
        [-0.26, -0.16, torso_bottom],
        [0.26, 0.16, torso_top],
        team,
    );

    // Arms (rotated around the shoulders, opposite to the legs).
    let left_arm = body.then(&Xform::rotate_x(arm_angle, [-0.31, 0.0, shoulder_z]));
    push_box(
        mesh,
        &left_arm,
        [-0.37, -0.11, shoulder_z - 0.46],
        [-0.25, 0.11, shoulder_z],
        sleeves,
    );
    let right_arm = body.then(&Xform::rotate_x(-arm_angle, [0.31, 0.0, shoulder_z]));
    push_box(
        mesh,
        &right_arm,
        [0.25, -0.11, shoulder_z - 0.46],
        [0.37, 0.11, shoulder_z],
        sleeves,
    );

    // Head (distinct skin tone).
    push_box(
        mesh,
        &body,
        [-0.16, -0.16, head_bottom],
        [0.16, 0.16, head_top],
        HEAD_COLOR,
    );

    // Two dark eyes on the face (local +Y is the facing direction), so the
    // procedural player reads as a character from the front.
    const EYE_COLOR: [f32; 3] = [0.03, 0.03, 0.04];
    for x in [-0.07, 0.07] {
        push_box(
            mesh,
            &body,
            [x - 0.032, 0.158, head_bottom + 0.17],
            [x + 0.032, 0.168, head_bottom + 0.24],
            EYE_COLOR,
        );
    }

    // Weapon in front of the torso (living players only).
    if model.alive {
        push_held_weapon(mesh, &body, model.weapon, weapon_z, team);
    }
}

fn push_held_weapon(mesh: &mut ModelMesh, body: &Xform, kind: WeaponKind, z: f32, team: [f32; 3]) {
    match kind {
        WeaponKind::Rifle => {
            push_box(
                mesh,
                body,
                [-0.07, 0.16, z - 0.05],
                [0.07, 0.62, z + 0.07],
                GUNMETAL,
            );
            push_box(
                mesh,
                body,
                [-0.035, 0.62, z - 0.02],
                [0.035, 0.82, z + 0.04],
                GUN_ACCENT,
            );
        }
        WeaponKind::Smg => {
            push_box(
                mesh,
                body,
                [-0.07, 0.16, z - 0.05],
                [0.07, 0.46, z + 0.07],
                GUNMETAL,
            );
            push_box(
                mesh,
                body,
                [-0.03, 0.46, z - 0.01],
                [0.03, 0.60, z + 0.04],
                GUN_ACCENT,
            );
        }
        WeaponKind::Shotgun => {
            push_box(
                mesh,
                body,
                [-0.08, 0.16, z - 0.06],
                [0.08, 0.56, z + 0.08],
                HANDLE,
            );
            push_box(
                mesh,
                body,
                [-0.05, 0.56, z - 0.03],
                [0.05, 0.88, z + 0.05],
                GUNMETAL,
            );
        }
        WeaponKind::Spade => {
            push_box(
                mesh,
                body,
                [-0.03, 0.16, z - 0.03],
                [0.03, 0.55, z + 0.03],
                HANDLE,
            );
            push_box(
                mesh,
                body,
                [-0.10, 0.55, z - 0.05],
                [0.10, 0.74, z + 0.05],
                BLADE,
            );
        }
        WeaponKind::Block => {
            push_box(
                mesh,
                body,
                [-0.13, 0.16, z - 0.13],
                [0.13, 0.42, z + 0.13],
                scaled(team, 0.9),
            );
        }
        WeaponKind::Grenade => {
            push_box(
                mesh,
                body,
                [-0.08, 0.16, z - 0.08],
                [0.08, 0.32, z + 0.08],
                GRENADE_GREEN,
            );
        }
        WeaponKind::None => {}
    }
}

// ---------------------------------------------------------------------------
// Map objects (CTF intel and checkpoints, TC territories)
// ---------------------------------------------------------------------------

/// The two procedural map objects, matching the C++ models
/// `Models/MapObjects/CheckPoint.kv6` and `Models/MapObjects/Intel.kv6`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapObjectKind {
    /// A flat colored base/pad with a short marker post: a team base or a TC
    /// territory checkpoint.
    Checkpoint,
    /// A small flag: a pole, a cloth in the team color and a tiny dark base.
    Intel,
}

/// Visual input for one map object.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapObjectModel {
    /// Ground-level placement, matching `CtfTeam::base_pos`/`flag_pos` and
    /// `TcTerritory::pos` (z is up).
    pub position: Vector3,
    pub kind: MapObjectKind,
    /// Base color before per-face shading. Team color for both objects.
    pub color: [f32; 3],
    /// Rotation around the vertical axis in radians.
    pub yaw: f32,
    /// Uniform size multiplier; generated geometry is already world-sized.
    pub scale: f32,
}

impl MapObjectModel {
    pub fn checkpoint(position: Vector3, color: [f32; 3]) -> Self {
        Self {
            position,
            kind: MapObjectKind::Checkpoint,
            color,
            yaw: 0.0,
            scale: 1.0,
        }
    }

    pub fn intel(position: Vector3, color: [f32; 3]) -> Self {
        Self {
            position,
            kind: MapObjectKind::Intel,
            color,
            yaw: 0.0,
            scale: 1.0,
        }
    }
}

/// Boxes generated for one checkpoint: pad, post and marker cap.
pub const CHECKPOINT_BOXES: usize = 3;
/// Boxes generated for one intel: base, pole and cloth.
pub const INTEL_BOXES: usize = 3;

/// Builds one mesh holding every map object in `objects` (one draw call).
pub fn build_map_object_mesh(objects: &[MapObjectModel]) -> ModelMesh {
    let mut mesh = ModelMesh::default();
    for object in objects {
        push_map_object_into(&mut mesh, object);
    }
    mesh
}

fn push_map_object_into(mesh: &mut ModelMesh, object: &MapObjectModel) {
    let placed = Xform::translate([object.position.x, object.position.y, object.position.z])
        .then(&Xform::rotate_z(object.yaw, [0.0, 0.0, 0.0]))
        .then(&Xform::scale(object.scale.max(0.0)));

    match object.kind {
        MapObjectKind::Checkpoint => {
            // 1.2 × 1.2 pad, a short post and a brighter cap, so the owner
            // color is visible both from above and from the side.
            push_box(
                mesh,
                &placed,
                [-0.60, -0.60, 0.0],
                [0.60, 0.60, 0.08],
                object.color,
            );
            push_box(
                mesh,
                &placed,
                [-0.08, -0.08, 0.08],
                [0.08, 0.08, 0.82],
                object.color,
            );
            push_box(
                mesh,
                &placed,
                [-0.18, -0.18, 0.82],
                [0.18, 0.18, 0.98],
                scaled(object.color, 1.35),
            );
        }
        MapObjectKind::Intel => {
            const INTEL_POLE: [f32; 3] = [0.82, 0.83, 0.86];
            const INTEL_BASE: [f32; 3] = [0.16, 0.17, 0.20];
            // Small dark stand and a light pole; the cloth carries the team
            // color and is the part read from a distance.
            push_box(
                mesh,
                &placed,
                [-0.16, -0.16, 0.0],
                [0.16, 0.16, 0.05],
                INTEL_BASE,
            );
            push_box(
                mesh,
                &placed,
                [-0.025, -0.025, 0.05],
                [0.025, 0.025, 1.20],
                INTEL_POLE,
            );
            push_box(
                mesh,
                &placed,
                [0.025, -0.015, 0.70],
                [0.62, 0.015, 1.08],
                object.color,
            );
        }
    }
}

// ---------------------------------------------------------------------------
// First-person viewmodel
// ---------------------------------------------------------------------------

/// View-space transform for a [`ViewmodelPose`].
///
/// The pivot is roughly the grip of the gun: rotating around it makes recoil
/// and reload read as the weapon moving, not the whole screen. Every term is
/// zero for the default pose, so the transform is exactly the identity.
fn viewmodel_transform(pose: &ViewmodelPose) -> Xform {
    let sway = pose.sway.clamp(0.0, 1.0);
    let recoil = pose.recoil.clamp(0.0, 1.0);
    let reload = pose.reload.clamp(0.0, 1.0);
    let crouch = pose.crouch.clamp(0.0, 1.0);

    // Walk bob: a small vertical/roll oscillation with the step phase.
    let bob_x = pose.bob.sin() * 0.010;
    let bob_y = (pose.bob * 2.0).sin() * 0.006;

    let translate = [
        bob_x + sway * 0.025,
        bob_y + recoil * 0.030 - reload * 0.120 - crouch * 0.050,
        recoil * 0.060,
    ];

    let pivot = [0.26, -0.20, -0.50];
    let rotation = Xform::rotate_x(recoil * 0.15 + reload * 0.55, pivot)
        .then(&Xform::rotate_y(sway * 0.09, pivot))
        .then(&Xform::rotate_z(
            pose.bob.sin() * 0.010 - sway * 0.05,
            pivot,
        ));

    Xform::translate(translate).then(&rotation)
}

/// Builds the first-person model in **view space**: X right, Y up, -Z forward.
///
/// The renderer projects it with the camera's projection matrix only, so the
/// model stays attached to the camera and is drawn on top of the world.
/// This is the rest pose; use [`build_viewmodel_posed`] to animate it.
pub fn build_viewmodel(kind: WeaponKind) -> ModelMesh {
    build_viewmodel_posed(kind, &ViewmodelPose::default())
}

/// Builds the first-person model with a [`ViewmodelPose`] applied.
///
/// The pose is a small view-space transform of the whole weapon: walk bob,
/// mouse sway, firing recoil, reload dip and crouch offset. A default pose
/// reproduces [`build_viewmodel`] exactly.
pub fn build_viewmodel_posed(kind: WeaponKind, pose: &ViewmodelPose) -> ModelMesh {
    let mut mesh = ModelMesh::default();
    let xf = viewmodel_transform(pose);
    let metal = scaled(GUNMETAL, 1.15);

    match kind {
        WeaponKind::Rifle => {
            // Long receiver, thin barrel, a deep magazine, a shoulder stock and
            // a small iron sight: the tallest, longest gun in silhouette.
            push_box(
                &mut mesh,
                &xf,
                [0.17, -0.23, -0.66],
                [0.31, -0.09, -0.24],
                metal,
            );
            push_box(
                &mut mesh,
                &xf,
                [0.225, -0.17, -1.04],
                [0.265, -0.13, -0.66],
                GUN_ACCENT,
            );
            push_box(
                &mut mesh,
                &xf,
                [0.195, -0.40, -0.50],
                [0.285, -0.23, -0.38],
                metal,
            );
            push_box(
                &mut mesh,
                &xf,
                [0.185, -0.24, -0.24],
                [0.295, -0.11, -0.10],
                RIFLE_STOCK,
            );
            push_box(
                &mut mesh,
                &xf,
                [0.225, -0.06, -0.48],
                [0.265, -0.01, -0.42],
                GUN_ACCENT,
            );
        }
        WeaponKind::Smg => {
            // Compact polymer body, short barrel, long curved magazine and a
            // folded wire stock: much shorter than the rifle, with a taller mag.
            push_box(
                &mut mesh,
                &xf,
                [0.17, -0.22, -0.54],
                [0.31, -0.08, -0.24],
                SMG_POLYMER,
            );
            push_box(
                &mut mesh,
                &xf,
                [0.23, -0.17, -0.72],
                [0.27, -0.13, -0.54],
                GUN_ACCENT,
            );
            push_box(
                &mut mesh,
                &xf,
                [0.20, -0.42, -0.50],
                [0.28, -0.22, -0.36],
                metal,
            );
            push_box(
                &mut mesh,
                &xf,
                [0.19, -0.24, -0.24],
                [0.29, -0.11, -0.14],
                SMG_POLYMER,
            );
        }
        WeaponKind::Shotgun => {
            // Wooden stock and pump around a thick, very long barrel: the
            // longest viewmodel, the widest bore.
            push_box(
                &mut mesh,
                &xf,
                [0.16, -0.27, -0.46],
                [0.32, -0.09, -0.16],
                WOOD,
            );
            push_box(
                &mut mesh,
                &xf,
                [0.18, -0.24, -0.64],
                [0.30, -0.10, -0.46],
                metal,
            );
            push_box(
                &mut mesh,
                &xf,
                [0.205, -0.19, -1.10],
                [0.295, -0.11, -0.64],
                GUN_ACCENT,
            );
            push_box(
                &mut mesh,
                &xf,
                [0.195, -0.28, -0.88],
                [0.305, -0.18, -0.70],
                WOOD,
            );
        }
        WeaponKind::Spade => {
            // A long thin handle ending in a broad blade: no barrel at all.
            push_box(
                &mut mesh,
                &xf,
                [0.24, -0.50, -0.56],
                [0.28, -0.10, -0.50],
                HANDLE,
            );
            push_box(
                &mut mesh,
                &xf,
                [0.15, -0.82, -0.62],
                [0.39, -0.50, -0.52],
                BLADE,
            );
        }
        WeaponKind::Block => {
            // A single held cube: the only model with a square silhouette.
            push_box(
                &mut mesh,
                &xf,
                [0.16, -0.40, -0.64],
                [0.40, -0.14, -0.38],
                BLOCK_BODY,
            );
        }
        WeaponKind::Grenade => {
            // A small green body with a gray top cap and a lever: tiny, round
            // and clearly different from every gun.
            push_box(
                &mut mesh,
                &xf,
                [0.20, -0.38, -0.58],
                [0.30, -0.26, -0.46],
                GRENADE_GREEN,
            );
            push_box(
                &mut mesh,
                &xf,
                [0.225, -0.26, -0.545],
                [0.275, -0.205, -0.495],
                GRENADE_CAP,
            );
            push_box(
                &mut mesh,
                &xf,
                [0.28, -0.34, -0.55],
                [0.305, -0.22, -0.51],
                GUN_ACCENT,
            );
        }
        WeaponKind::None => {}
    }

    mesh
}

/// View-space position of the first-person muzzle (the forward end of the
/// barrel), or `None` for tools that do not fire a bullet.
///
/// View space is X right, Y up, -Z forward, matching [`build_viewmodel`]. The
/// app projects this point into the world to place the muzzle flash.
pub fn viewmodel_muzzle(kind: WeaponKind) -> Option<[f32; 3]> {
    match kind {
        WeaponKind::Rifle => Some([0.245, -0.15, -1.04]),
        WeaponKind::Smg => Some([0.250, -0.15, -0.72]),
        WeaponKind::Shotgun => Some([0.250, -0.15, -1.10]),
        WeaponKind::Spade | WeaponKind::Block | WeaponKind::Grenade | WeaponKind::None => None,
    }
}

/// Like [`viewmodel_muzzle`], but with a [`ViewmodelPose`] applied so the flash
/// follows bob, sway and recoil exactly like the gun.
pub fn viewmodel_muzzle_posed(kind: WeaponKind, pose: &ViewmodelPose) -> Option<[f32; 3]> {
    let muzzle = viewmodel_muzzle(kind)?;
    Some(viewmodel_transform(pose).apply(muzzle))
}

// ---------------------------------------------------------------------------
// GPU renderer
// ---------------------------------------------------------------------------

fn create_uniform(device: &wgpu::Device, label: &str) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: 16 * 4,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn create_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniform: &wgpu::Buffer,
    label: &str,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: uniform.as_entire_binding(),
        }],
    })
}

fn create_model_buffers(
    device: &wgpu::Device,
    mesh: &ModelMesh,
    label: &str,
) -> (wgpu::Buffer, wgpu::Buffer, u32) {
    // wgpu rejects empty buffers: use a degenerate triangle instead.
    let (vertices, indices) = if mesh.is_empty() {
        (
            vec![ModelVertex {
                position: [0.0, 0.0, 0.0],
                color: [0.0, 0.0, 0.0],
            }],
            vec![0u32, 0, 0],
        )
    } else {
        (mesh.vertices.clone(), mesh.indices.clone())
    };

    let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: bytemuck::cast_slice(&vertices),
        usage: wgpu::BufferUsages::VERTEX,
    });
    let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: bytemuck::cast_slice(&indices),
        usage: wgpu::BufferUsages::INDEX,
    });
    (vertex_buffer, index_buffer, indices.len() as u32)
}

/// Draws every player with one dynamic vertex/index buffer, plus the local
/// first-person viewmodel.
pub struct PlayerModelRenderer {
    scene_pipeline: wgpu::RenderPipeline,
    viewmodel_pipeline: wgpu::RenderPipeline,
    scene_uniform: wgpu::Buffer,
    scene_bind_group: wgpu::BindGroup,
    viewmodel_uniform: wgpu::Buffer,
    viewmodel_bind_group: wgpu::BindGroup,
    scene_vertices: wgpu::Buffer,
    scene_indices: wgpu::Buffer,
    scene_index_count: u32,
    map_vertices: wgpu::Buffer,
    map_indices: wgpu::Buffer,
    map_index_count: u32,
    viewmodel_vertices: wgpu::Buffer,
    viewmodel_indices: wgpu::Buffer,
    viewmodel_index_count: u32,
}

impl PlayerModelRenderer {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("model shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("model bind group layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("model pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let scene_pipeline = Self::create_pipeline(
            device,
            &shader,
            &pipeline_layout,
            format,
            true,
            "player models",
        );
        let viewmodel_pipeline = Self::create_pipeline(
            device,
            &shader,
            &pipeline_layout,
            format,
            false,
            "first-person viewmodel",
        );

        let scene_uniform = create_uniform(device, "model camera uniforms");
        let scene_bind_group = create_bind_group(
            device,
            &bind_group_layout,
            &scene_uniform,
            "model camera bind group",
        );
        let viewmodel_uniform = create_uniform(device, "viewmodel projection");
        let viewmodel_bind_group = create_bind_group(
            device,
            &bind_group_layout,
            &viewmodel_uniform,
            "viewmodel bind group",
        );

        let empty = ModelMesh::default();
        let (scene_vertices, scene_indices, _) =
            create_model_buffers(device, &empty, "empty players");
        let (map_vertices, map_indices, _) =
            create_model_buffers(device, &empty, "empty map objects");
        let (viewmodel_vertices, viewmodel_indices, _) =
            create_model_buffers(device, &empty, "empty viewmodel");

        Self {
            scene_pipeline,
            viewmodel_pipeline,
            scene_uniform,
            scene_bind_group,
            viewmodel_uniform,
            viewmodel_bind_group,
            scene_vertices,
            scene_indices,
            scene_index_count: 0,
            map_vertices,
            map_indices,
            map_index_count: 0,
            viewmodel_vertices,
            viewmodel_indices,
            viewmodel_index_count: 0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn create_pipeline(
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        layout: &wgpu::PipelineLayout,
        format: wgpu::TextureFormat,
        depth: bool,
        label: &str,
    ) -> wgpu::RenderPipeline {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<ModelVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &[
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x3,
                            offset: 0,
                            shader_location: 0,
                        },
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x3,
                            offset: 12,
                            shader_location: 1,
                        },
                    ],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                unclipped_depth: false,
                polygon_mode: wgpu::PolygonMode::Fill,
                conservative: false,
            },
            depth_stencil: depth.then_some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    }

    /// Rebuilds the dynamic buffer that holds every player.
    pub fn update_players(&mut self, device: &wgpu::Device, players: &[PlayerModel]) {
        let mesh = build_player_mesh(players);
        let (vertices, indices, count) =
            create_model_buffers(device, &mesh, "player model vertices");
        self.scene_vertices = vertices;
        self.scene_indices = indices;
        self.scene_index_count = count;
    }

    /// Rebuilds the dynamic buffer that holds the CTF/TC map objects.
    pub fn update_map_objects(&mut self, device: &wgpu::Device, objects: &[MapObjectModel]) {
        let mesh = build_map_object_mesh(objects);
        let (vertices, indices, count) = create_model_buffers(device, &mesh, "map object vertices");
        self.map_vertices = vertices;
        self.map_indices = indices;
        self.map_index_count = count;
    }

    /// Rebuilds the first-person viewmodel buffer.
    pub fn update_viewmodel(&mut self, device: &wgpu::Device, weapon: WeaponKind) {
        self.update_viewmodel_posed(device, weapon, &ViewmodelPose::default());
    }

    /// Rebuilds the first-person viewmodel buffer with an animation pose.
    pub fn update_viewmodel_posed(
        &mut self,
        device: &wgpu::Device,
        weapon: WeaponKind,
        pose: &ViewmodelPose,
    ) {
        let mesh = build_viewmodel_posed(weapon, pose);
        let (vertices, indices, count) = create_model_buffers(device, &mesh, "viewmodel vertices");
        self.viewmodel_vertices = vertices;
        self.viewmodel_indices = indices;
        self.viewmodel_index_count = count;
    }

    /// Records the player pass. The pass loads the terrain color and depth, so
    /// models are occluded by the world and by each other.
    pub fn encode(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        depth_view: &wgpu::TextureView,
        view_projection: &Matrix4,
    ) {
        self.encode_scene_pass(
            queue,
            encoder,
            view,
            depth_view,
            view_projection,
            "player model pass",
            &self.scene_vertices,
            &self.scene_indices,
            self.scene_index_count,
        );
    }

    /// Records the map-object pass (CTF intel and checkpoints, TC territory
    /// checkpoints) with the same depth state as the player pass. Objects are
    /// occluded by the terrain and can occlude players drawn before them.
    pub fn encode_map_objects(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        depth_view: &wgpu::TextureView,
        view_projection: &Matrix4,
    ) {
        self.encode_scene_pass(
            queue,
            encoder,
            view,
            depth_view,
            view_projection,
            "map object pass",
            &self.map_vertices,
            &self.map_indices,
            self.map_index_count,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_scene_pass(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        depth_view: &wgpu::TextureView,
        view_projection: &Matrix4,
        label: &'static str,
        vertices: &wgpu::Buffer,
        indices: &wgpu::Buffer,
        index_count: u32,
    ) {
        if index_count == 0 {
            return;
        }
        queue.write_buffer(
            &self.scene_uniform,
            0,
            bytemuck::cast_slice(&view_projection.m),
        );

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.scene_pipeline);
        pass.set_bind_group(0, &self.scene_bind_group, &[]);
        pass.set_vertex_buffer(0, vertices.slice(..));
        pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..index_count, 0, 0..1);
    }

    /// Records the viewmodel pass with the camera projection only.
    pub fn encode_viewmodel(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        projection: &Matrix4,
    ) {
        if self.viewmodel_index_count == 0 {
            return;
        }
        queue.write_buffer(
            &self.viewmodel_uniform,
            0,
            bytemuck::cast_slice(&projection.m),
        );

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("viewmodel pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.viewmodel_pipeline);
        pass.set_bind_group(0, &self.viewmodel_bind_group, &[]);
        pass.set_vertex_buffer(0, self.viewmodel_vertices.slice(..));
        pass.set_index_buffer(self.viewmodel_indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..self.viewmodel_index_count, 0, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rifle_model() -> PlayerModel {
        PlayerModel::new(
            Vector3::make(10.0, 20.0, 5.0),
            Vector3::make(1.0, 0.0, 0.0),
            0,
        )
    }

    #[test]
    fn living_player_has_six_body_boxes_plus_the_weapon() {
        let mut unarmed = rifle_model();
        unarmed.weapon = WeaponKind::None;
        let body = build_player_model(&unarmed);
        assert_eq!(body.vertices.len(), BODY_BOXES * VERTICES_PER_BOX);
        assert_eq!(body.indices.len(), BODY_BOXES * INDICES_PER_BOX);

        // The rifle is a receiver plus a barrel: two extra boxes.
        let rifle = build_player_model(&rifle_model());
        assert_eq!(rifle.vertices.len(), (BODY_BOXES + 2) * VERTICES_PER_BOX);
        assert_eq!(rifle.indices.len(), (BODY_BOXES + 2) * INDICES_PER_BOX);
        assert!(!rifle.is_empty());
    }

    #[test]
    fn indices_stay_inside_the_vertex_buffer() {
        let models = [
            rifle_model(),
            PlayerModel::new(
                Vector3::make(12.0, 20.0, 5.0),
                Vector3::make(0.0, 1.0, 0.0),
                1,
            ),
        ];
        let mesh = build_player_mesh(&models);
        let boxes = 2 * (BODY_BOXES + 2);
        assert_eq!(mesh.vertices.len(), boxes * VERTICES_PER_BOX);
        let limit = mesh.vertices.len() as u32;
        assert!(mesh.indices.iter().all(|index| *index < limit));
        assert_eq!(mesh.indices.len(), boxes * INDICES_PER_BOX);
    }

    #[test]
    fn legs_and_arms_are_on_both_sides_of_the_body() {
        let model = rifle_model();
        let mesh = build_player_model(&model);
        let pants = scaled(team_color(model.team_id), 0.55);
        let sleeves = scaled(team_color(model.team_id), 0.8);
        let matches = |color: [f32; 3], base: [f32; 3]| {
            BOX_FACES
                .iter()
                .any(|face| (0..3).all(|axis| (color[axis] - base[axis] * face.shade).abs() < 1e-4))
        };
        let mut pants_sides = [0usize; 2];
        let mut sleeve_sides = [0usize; 2];
        for vertex in &mesh.vertices {
            let local_y = vertex.position[1] - model.position.y;
            let side = if local_y > 0.08 {
                0
            } else if local_y < -0.08 {
                1
            } else {
                continue;
            };
            if matches(vertex.color, pants) {
                pants_sides[side] += 1;
            }
            if matches(vertex.color, sleeves) {
                sleeve_sides[side] += 1;
            }
        }
        assert!(
            pants_sides[0] > 0 && pants_sides[1] > 0,
            "legs are not on both sides: {pants_sides:?}"
        );
        assert!(
            sleeve_sides[0] > 0 && sleeve_sides[1] > 0,
            "arms are not on both sides: {sleeve_sides:?}"
        );
    }

    #[test]
    fn player_has_two_dark_eyes_on_the_face() {
        let model = PlayerModel {
            position: Vector3::zero(),
            front: Vector3::make(1.0, 0.0, 0.0),
            team_id: 0,
            alive: true,
            crouch: false,
            weapon: WeaponKind::Rifle,
            walk_phase: 0.0,
        };
        let mesh = build_player_model(&model);
        let dark = mesh
            .vertices
            .iter()
            .filter(|v| v.color[0] < 0.05 && v.color[1] < 0.05 && v.color[2] < 0.06)
            .count();
        assert!(
            dark >= 2 * VERTICES_PER_BOX,
            "expected two eye boxes, found {dark} dark vertices"
        );
    }

    #[test]
    fn team_colors_are_distinct_and_head_is_its_own_color() {
        assert_ne!(team_color(0), team_color(1));
        assert_ne!(team_color(0), HEAD_COLOR);
        assert_ne!(team_color(1), HEAD_COLOR);
        assert_eq!(team_color(7), NEUTRAL_TEAM);

        let blue = build_player_model(&rifle_model());
        let mut green_model = rifle_model();
        green_model.team_id = 1;
        let green = build_player_model(&green_model);

        // The torso uses the team color; the head keeps the skin tone.
        assert!(blue.vertices.iter().any(|v| {
            (v.color[0] - TEAM_COLORS[0][0] * 0.86).abs() < 1e-3
                && (v.color[1] - TEAM_COLORS[0][1] * 0.86).abs() < 1e-3
        }));
        assert!(green.vertices.iter().any(|v| {
            (v.color[0] - TEAM_COLORS[1][0] * 0.86).abs() < 1e-3
                && (v.color[1] - TEAM_COLORS[1][1] * 0.86).abs() < 1e-3
        }));
        assert!(blue.vertices.iter().any(|v| {
            (v.color[0] - HEAD_COLOR[0] * 0.86).abs() < 1e-3
                && (v.color[1] - HEAD_COLOR[1] * 0.86).abs() < 1e-3
        }));
    }

    #[test]
    fn pose_changes_with_the_walk_phase() {
        let still = build_player_model(&rifle_model());
        let mut walking = rifle_model();
        walking.walk_phase = 1.7;
        let moving = build_player_model(&walking);
        assert_eq!(still.vertices.len(), moving.vertices.len());
        assert!(still.vertices.iter().zip(&moving.vertices).any(|(a, b)| {
            (a.position[0] - b.position[0]).abs() > 1e-3
                || (a.position[1] - b.position[1]).abs() > 1e-3
                || (a.position[2] - b.position[2]).abs() > 1e-3
        }));
    }

    #[test]
    fn facing_direction_rotates_the_body() {
        let east = build_player_model(&rifle_model());
        let mut north_model = rifle_model();
        north_model.front = Vector3::make(0.0, 1.0, 0.0);
        let north = build_player_model(&north_model);
        assert_eq!(east.vertices.len(), north.vertices.len());
        // Same box, different world orientation.
        assert!(
            east.vertices
                .iter()
                .zip(&north.vertices)
                .any(|(a, b)| (a.position[0] - b.position[0]).abs() > 1e-3
                    || (a.position[1] - b.position[1]).abs() > 1e-3)
        );
    }

    #[test]
    fn crouching_lowers_the_head() {
        let standing = build_player_model(&rifle_model());
        let mut crouching = rifle_model();
        crouching.crouch = true;
        let crouched = build_player_model(&crouching);

        let highest = |mesh: &ModelMesh| {
            mesh.vertices
                .iter()
                .map(|v| v.position[2])
                .fold(f32::MIN, f32::max)
        };
        assert!(highest(&crouched) < highest(&standing) - 0.2);
    }

    #[test]
    fn dead_players_lie_down() {
        let standing = build_player_model(&rifle_model());
        let mut fallen = rifle_model();
        fallen.alive = false;
        let lying = build_player_model(&fallen);

        // No weapon on a corpse.
        assert_eq!(lying.vertices.len(), BODY_BOXES * VERTICES_PER_BOX);
        assert_eq!(lying.indices.len(), BODY_BOXES * INDICES_PER_BOX);

        let lowest = |mesh: &ModelMesh| {
            mesh.vertices
                .iter()
                .map(|v| v.position[2])
                .fold(f32::MAX, f32::min)
        };
        let highest = |mesh: &ModelMesh| {
            mesh.vertices
                .iter()
                .map(|v| v.position[2])
                .fold(f32::MIN, f32::max)
        };
        // The standing body is ~1.7 tall along Z; the body lying down is flat.
        assert!(highest(&standing) - lowest(&standing) > 1.5);
        assert!(highest(&lying) - lowest(&lying) < 0.6);
    }

    #[test]
    fn viewmodel_is_non_empty_and_in_view_space() {
        for kind in [
            WeaponKind::Rifle,
            WeaponKind::Smg,
            WeaponKind::Shotgun,
            WeaponKind::Spade,
            WeaponKind::Block,
            WeaponKind::Grenade,
        ] {
            let mesh = build_viewmodel(kind);
            assert!(!mesh.is_empty(), "{kind:?} viewmodel is empty");
            assert_eq!(mesh.indices.len() % 3, 0);
            let limit = mesh.vertices.len() as u32;
            assert!(mesh.indices.iter().all(|index| *index < limit));
            // View space looks down -Z, so every vertex is in front of the eye.
            assert!(
                mesh.vertices
                    .iter()
                    .all(|v| v.position[2] < 0.0 && v.position[2] > -1.5)
            );
        }
        assert!(build_viewmodel(WeaponKind::None).is_empty());
    }

    #[test]
    fn weapons_have_different_meshes() {
        let rifle = build_viewmodel(WeaponKind::Rifle);
        let shotgun = build_viewmodel(WeaponKind::Shotgun);
        assert_ne!(rifle, shotgun);
        let spade = build_viewmodel(WeaponKind::Spade);
        assert_ne!(rifle, spade);
    }

    fn mesh_bounds(mesh: &ModelMesh) -> ([f32; 3], [f32; 3]) {
        let mut min = [f32::MAX; 3];
        let mut max = [f32::MIN; 3];
        for vertex in &mesh.vertices {
            for axis in 0..3 {
                min[axis] = min[axis].min(vertex.position[axis]);
                max[axis] = max[axis].max(vertex.position[axis]);
            }
        }
        (min, max)
    }

    #[test]
    fn each_weapon_has_a_distinct_silhouette() {
        let kinds = [
            WeaponKind::Rifle,
            WeaponKind::Smg,
            WeaponKind::Shotgun,
            WeaponKind::Spade,
            WeaponKind::Block,
            WeaponKind::Grenade,
        ];
        for (index, kind) in kinds.iter().enumerate() {
            let mesh = build_viewmodel(*kind);
            let (min, max) = mesh_bounds(&mesh);
            let size = [max[0] - min[0], max[1] - min[1], max[2] - min[2]];
            for other in &kinds[index + 1..] {
                let other_mesh = build_viewmodel(*other);
                let (other_min, other_max) = mesh_bounds(&other_mesh);
                let other_size = [
                    other_max[0] - other_min[0],
                    other_max[1] - other_min[1],
                    other_max[2] - other_min[2],
                ];
                let same_count = mesh.vertices.len() == other_mesh.vertices.len();
                let size_diff = (0..3)
                    .map(|axis| (size[axis] - other_size[axis]).abs())
                    .fold(0.0, f32::max);
                let min_diff = (0..3)
                    .map(|axis| (min[axis] - other_min[axis]).abs())
                    .fold(0.0, f32::max);
                assert!(
                    !same_count || size_diff > 1e-3 || min_diff > 1e-3,
                    "{kind:?} and {other:?} have the same silhouette"
                );
            }
        }

        // The rifle, SMG and shotgun differ in length, magazine depth and body
        // color; each is built from a different number of boxes.
        let rifle = build_viewmodel(WeaponKind::Rifle);
        let smg = build_viewmodel(WeaponKind::Smg);
        let shotgun = build_viewmodel(WeaponKind::Shotgun);
        assert_eq!(rifle.vertices.len(), 5 * VERTICES_PER_BOX);
        assert_eq!(smg.vertices.len(), 4 * VERTICES_PER_BOX);
        assert_eq!(shotgun.vertices.len(), 4 * VERTICES_PER_BOX);
        let rifle_depth = mesh_bounds(&rifle).0[2];
        let smg_depth = mesh_bounds(&smg).0[2];
        let shotgun_depth = mesh_bounds(&shotgun).0[2];
        assert!(shotgun_depth < rifle_depth && rifle_depth < smg_depth);
    }

    #[test]
    fn each_weapon_uses_distinct_colors() {
        let smg = build_viewmodel(WeaponKind::Smg);
        let shotgun = build_viewmodel(WeaponKind::Shotgun);
        let block = build_viewmodel(WeaponKind::Block);
        let grenade = build_viewmodel(WeaponKind::Grenade);
        let has_color = |mesh: &ModelMesh, color: [f32; 3]| {
            mesh.vertices.iter().any(|vertex| {
                BOX_FACES.iter().any(|face| {
                    (0..3).all(|axis| (vertex.color[axis] - color[axis] * face.shade).abs() < 1e-3)
                })
            })
        };
        // The SMG body is polymer, the shotgun has wooden furniture and the
        // block/grenade use their own tones.
        assert!(has_color(&smg, SMG_POLYMER));
        assert!(has_color(&shotgun, WOOD));
        assert!(has_color(&block, BLOCK_BODY));
        assert!(has_color(&grenade, GRENADE_GREEN));
        assert_ne!(SMG_POLYMER, WOOD);
    }

    #[test]
    fn only_firearms_report_a_muzzle_position() {
        for kind in [WeaponKind::Rifle, WeaponKind::Smg, WeaponKind::Shotgun] {
            let muzzle = viewmodel_muzzle(kind).expect("firearm has a muzzle");
            assert!(muzzle[2] < 0.0);
            // The muzzle sits at the forward end of the built mesh.
            let mesh = build_viewmodel(kind);
            let min_z = mesh
                .vertices
                .iter()
                .map(|v| v.position[2])
                .fold(f32::MAX, f32::min);
            assert!(
                (muzzle[2] - min_z).abs() < 1e-3,
                "{kind:?} muzzle {muzzle:?}"
            );
        }
        for kind in [
            WeaponKind::Spade,
            WeaponKind::Block,
            WeaponKind::Grenade,
            WeaponKind::None,
        ] {
            assert!(viewmodel_muzzle(kind).is_none());
        }
    }

    #[test]
    fn posed_muzzle_follows_the_viewmodel_pose() {
        let rest = viewmodel_muzzle_posed(WeaponKind::Rifle, &ViewmodelPose::default())
            .expect("rifle muzzle");
        assert_eq!(rest, viewmodel_muzzle(WeaponKind::Rifle).unwrap());

        let pose = ViewmodelPose {
            bob: 1.7,
            sway: 1.0,
            recoil: 1.0,
            reload: 1.0,
            crouch: 1.0,
        };
        let posed = viewmodel_muzzle_posed(WeaponKind::Rifle, &pose).expect("rifle muzzle");
        assert!(
            (0..3).any(|axis| (rest[axis] - posed[axis]).abs() > 1e-4),
            "pose must move the muzzle"
        );
        assert!(posed[2] < 0.0 && posed[2] > -1.5);
    }

    #[test]
    fn default_pose_matches_the_rest_viewmodel() {
        for kind in [WeaponKind::Rifle, WeaponKind::Spade, WeaponKind::Block] {
            assert_eq!(
                build_viewmodel(kind),
                build_viewmodel_posed(kind, &ViewmodelPose::default())
            );
        }
    }

    #[test]
    fn viewmodel_pose_terms_move_the_model() {
        let rest = build_viewmodel(WeaponKind::Rifle);
        let poses = [
            ViewmodelPose {
                bob: 1.7,
                ..Default::default()
            },
            ViewmodelPose {
                sway: 1.0,
                ..Default::default()
            },
            ViewmodelPose {
                recoil: 1.0,
                ..Default::default()
            },
            ViewmodelPose {
                reload: 1.0,
                ..Default::default()
            },
            ViewmodelPose {
                crouch: 1.0,
                ..Default::default()
            },
        ];
        for pose in poses {
            let posed = build_viewmodel_posed(WeaponKind::Rifle, &pose);
            assert_eq!(posed.vertices.len(), rest.vertices.len());
            assert!(rest.vertices.iter().zip(&posed.vertices).any(|(a, b)| {
                (a.position[0] - b.position[0]).abs() > 1e-4
                    || (a.position[1] - b.position[1]).abs() > 1e-4
                    || (a.position[2] - b.position[2]).abs() > 1e-4
            }));
        }
    }

    #[test]
    fn viewmodel_pose_keeps_the_model_in_front_of_the_eye() {
        let pose = ViewmodelPose {
            bob: 3.0,
            sway: 1.0,
            recoil: 1.0,
            reload: 1.0,
            crouch: 1.0,
        };
        let mesh = build_viewmodel_posed(WeaponKind::Rifle, &pose);
        assert!(!mesh.is_empty());
        assert!(
            mesh.vertices
                .iter()
                .all(|v| v.position[2] < 0.0 && v.position[2] > -1.5)
        );
    }

    #[test]
    fn empty_viewmodel_stays_empty_with_a_pose() {
        let pose = ViewmodelPose {
            bob: 1.0,
            sway: 0.5,
            recoil: 1.0,
            reload: 0.5,
            crouch: 1.0,
        };
        assert!(build_viewmodel_posed(WeaponKind::None, &pose).is_empty());
    }

    #[test]
    fn empty_player_list_builds_an_empty_mesh() {
        assert!(build_player_mesh(&[]).is_empty());
    }

    #[test]
    fn mesh_append_offsets_indices() {
        let mut unarmed = rifle_model();
        unarmed.weapon = WeaponKind::None;
        let mut base = build_player_model(&unarmed);
        let extra = build_viewmodel(WeaponKind::Rifle);
        let index_count = base.indices.len();
        base.append(&extra);
        assert_eq!(
            base.vertices.len(),
            BODY_BOXES * VERTICES_PER_BOX + extra.vertices.len()
        );
        let limit = base.vertices.len() as u32;
        assert!(base.indices[index_count..].iter().all(|i| *i < limit));
    }

    #[test]
    fn shader_exposes_both_entry_points() {
        assert!(SHADER.contains("fn vs_main"));
        assert!(SHADER.contains("fn fs_main"));
    }

    fn has_base_color(mesh: &ModelMesh, color: [f32; 3]) -> bool {
        // The front face has shade 1.0, so the unshaded base color appears
        // exactly once per box.
        mesh.vertices
            .iter()
            .any(|v| (0..3).all(|axis| (v.color[axis] - color[axis]).abs() < 1e-4))
    }

    #[test]
    fn empty_map_object_list_builds_an_empty_mesh() {
        assert!(build_map_object_mesh(&[]).is_empty());
    }

    #[test]
    fn checkpoint_is_a_pad_post_and_cap() {
        let color = [0.25, 0.38, 0.80];
        let mesh = build_map_object_mesh(&[MapObjectModel::checkpoint(
            Vector3::make(10.0, 20.0, 3.0),
            color,
        )]);
        assert!(!mesh.is_empty());
        assert_eq!(mesh.vertices.len(), CHECKPOINT_BOXES * VERTICES_PER_BOX);
        assert_eq!(mesh.indices.len(), CHECKPOINT_BOXES * INDICES_PER_BOX);
        let limit = mesh.vertices.len() as u32;
        assert!(mesh.indices.iter().all(|index| *index < limit));
        assert!(has_base_color(&mesh, color));

        let (min, max) = mesh_bounds(&mesh);
        // A wide flat pad around the origin, standing on the ground.
        assert!((min[0] - 9.4).abs() < 1e-4 && (max[0] - 10.6).abs() < 1e-4);
        assert!((min[2] - 3.0).abs() < 1e-4);
        assert!(max[2] > 3.9, "checkpoint has a visible post");
    }

    #[test]
    fn intel_is_a_pole_with_a_team_colored_cloth() {
        let color = [0.30, 0.68, 0.30];
        let mesh =
            build_map_object_mesh(&[MapObjectModel::intel(Vector3::make(-4.0, 7.0, 1.5), color)]);
        assert!(!mesh.is_empty());
        assert_eq!(mesh.vertices.len(), INTEL_BOXES * VERTICES_PER_BOX);
        assert_eq!(mesh.indices.len(), INTEL_BOXES * INDICES_PER_BOX);
        assert!(has_base_color(&mesh, color));

        let (min, max) = mesh_bounds(&mesh);
        // Taller than wide: a pole with a cloth near the top.
        assert!(max[2] - min[2] > 1.0);
        assert!(max[0] - min[0] < 1.0);
        assert!((min[2] - 1.5).abs() < 1e-4);
    }

    #[test]
    fn map_object_colors_differ_between_teams() {
        let blue = [0.25, 0.38, 0.80];
        let green = [0.30, 0.68, 0.30];
        let position = Vector3::make(1.0, 2.0, 0.0);
        let blue_mesh = build_map_object_mesh(&[
            MapObjectModel::checkpoint(position, blue),
            MapObjectModel::intel(position, blue),
        ]);
        let green_mesh = build_map_object_mesh(&[
            MapObjectModel::checkpoint(position, green),
            MapObjectModel::intel(position, green),
        ]);
        assert_ne!(blue_mesh, green_mesh);
        assert!(has_base_color(&blue_mesh, blue));
        assert!(!has_base_color(&blue_mesh, green));
        assert!(has_base_color(&green_mesh, green));
        assert!(!has_base_color(&green_mesh, blue));
    }

    #[test]
    fn map_object_yaw_and_scale_transform_the_mesh() {
        let color = [0.8, 0.2, 0.2];
        let base = MapObjectModel::intel(Vector3::zero(), color);
        let turned = MapObjectModel {
            yaw: std::f32::consts::FRAC_PI_2,
            ..base
        };
        let base_mesh = build_map_object_mesh(&[base]);
        let turned_mesh = build_map_object_mesh(&[turned]);
        assert_eq!(base_mesh.vertices.len(), turned_mesh.vertices.len());
        assert!(
            base_mesh
                .vertices
                .iter()
                .zip(&turned_mesh.vertices)
                .any(|(a, b)| (a.position[0] - b.position[0]).abs() > 1e-3
                    || (a.position[1] - b.position[1]).abs() > 1e-3)
        );

        let scaled = MapObjectModel { scale: 2.0, ..base };
        let scaled_mesh = build_map_object_mesh(&[scaled]);
        let (min, max) = mesh_bounds(&base_mesh);
        let (scaled_min, scaled_max) = mesh_bounds(&scaled_mesh);
        assert!((scaled_min[2] - min[2] * 2.0).abs() < 1e-4);
        assert!((scaled_max[2] - max[2] * 2.0).abs() < 1e-4);
    }
}
