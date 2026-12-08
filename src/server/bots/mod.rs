//! Simple local bots for the in-process server.
//!
//! The AI is intentionally minimal: it changes direction every few tenths of
//! a second, walks, occasionally jumps and fires in bursts. It is enough to
//! exercise movement, weapons, audio, scoring and renderer paths without
//! assets or a real server.

use osp_client::{PlayerInput, WeaponInput};
use osp_core::math::Vector3;

pub const BOT_NAMES: [&str; 8] = [
    "Bot Alpha",
    "Bot Bravo",
    "Bot Charlie",
    "Bot Delta",
    "Bot Echo",
    "Bot Foxtrot",
    "Bot Golf",
    "Bot Hotel",
];

pub struct Bot {
    player_id: i32,
    yaw: f32,
    move_timer: f32,
    fire_timer: f32,
    fire_ticks: u32,
    input: PlayerInput,
    weapon_input: WeaponInput,
}

impl Bot {
    pub fn new(player_id: i32, yaw: f32) -> Self {
        Self {
            player_id,
            yaw,
            move_timer: 0.0,
            fire_timer: 1.0,
            fire_ticks: 0,
            input: PlayerInput::default(),
            weapon_input: WeaponInput::default(),
        }
    }

    pub fn player_id(&self) -> i32 {
        self.player_id
    }

    pub fn yaw(&self) -> f32 {
        self.yaw
    }

    pub fn input(&self) -> PlayerInput {
        self.input
    }

    pub fn weapon_input(&self) -> WeaponInput {
        self.weapon_input
    }

    pub fn update(&mut self, dt: f32, position: Vector3, goal: Option<Vector3>) {
        self.move_timer -= dt;
        self.fire_timer -= dt;
        if self.fire_ticks > 0 {
            self.fire_ticks -= 1;
        }

        if let Some(goal) = goal {
            // Objective-driven movement: face the goal and walk at it. The
            // slight per-bot lateral offset keeps a group from occupying the
            // exact same line without any randomness.
            let dx = goal.x - position.x;
            let dy = goal.y - position.y;
            if dx * dx + dy * dy > 0.001 {
                self.yaw = dy.atan2(dx);
            }
            self.input = PlayerInput {
                move_forward: true,
                move_backward: false,
                move_left: false,
                move_right: false,
                jump: false,
                crouch: false,
                sneak: false,
                sprint: true,
            };
        } else if self.move_timer <= 0.0 {
            self.move_timer = 0.6 + (self.player_id as f32 * 0.13) % 0.7;
            self.yaw += 0.6 + (self.player_id as f32 * 0.31) % 1.1;
            self.input = PlayerInput {
                move_forward: (self.player_id % 3) != 0,
                move_backward: false,
                move_left: false,
                move_right: false,
                jump: (self.player_id % 5) == 0,
                crouch: false,
                sneak: false,
                sprint: true,
            };
        }
        if self.fire_timer <= 0.0 {
            self.fire_timer = 0.8 + (self.player_id as f32 * 0.17) % 1.4;
            self.weapon_input = WeaponInput {
                primary: true,
                secondary: false,
            };
            self.fire_ticks = 3;
        } else if self.fire_ticks == 0 {
            self.weapon_input = WeaponInput::default();
        }
    }
}
