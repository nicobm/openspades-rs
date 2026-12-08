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
    last_position: Vector3,
    stuck_time: f32,
    unstuck_time: f32,
    strafe: f32,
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
            last_position: Vector3::zero(),
            stuck_time: 0.0,
            unstuck_time: 0.0,
            strafe: if player_id % 2 == 0 { 1.0 } else { -1.0 },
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

    pub fn update(
        &mut self,
        dt: f32,
        position: Vector3,
        goal: Option<Vector3>,
        target: Option<Vector3>,
        separation: Vector3,
    ) {
        self.move_timer -= dt;
        self.fire_timer -= dt;
        if self.fire_ticks > 0 {
            self.fire_ticks -= 1;
        }

        // If the bot has not moved for a while it is stuck on terrain or on
        // another bot: turn and jump out of it instead of pushing forever.
        let moved = (position - self.last_position).length();
        if moved < 0.02 {
            self.stuck_time += dt;
        } else {
            self.stuck_time = 0.0;
            self.last_position = position;
        }
        if self.stuck_time > 0.8 {
            self.stuck_time = 0.0;
            self.unstuck_time = 0.6;
            self.strafe = -self.strafe;
        }
        if self.unstuck_time > 0.0 {
            self.unstuck_time = (self.unstuck_time - dt).max(0.0);
        }

        let mut move_dir = Vector3::zero();
        let mut aim_dir = None;

        if let Some(target) = target {
            let to = Vector3::make(target.x - position.x, target.y - position.y, 0.0);
            let distance = to.length();
            let direction = if distance > 0.01 {
                to * (1.0 / distance)
            } else {
                Vector3::zero()
            };
            if direction.length() > 0.01 {
                aim_dir = Some(direction);
            }
            // Hold a middle distance: advance when far, back off when close.
            if distance > 16.0 {
                move_dir = direction;
            } else if distance < 7.0 {
                move_dir = direction * -0.8;
            }
            // Strafe while shooting so a group does not stand in one line.
            let side = Vector3::make(-direction.y, direction.x, 0.0);
            move_dir = move_dir + side * self.strafe * 0.55;
        } else if let Some(goal) = goal {
            let to = Vector3::make(goal.x - position.x, goal.y - position.y, 0.0);
            if to.length() > 0.05 {
                move_dir = to.normalize();
            }
        } else if self.move_timer <= 0.0 {
            self.move_timer = 0.6 + (self.player_id as f32 * 0.13) % 0.7;
            self.yaw += 0.6 + (self.player_id as f32 * 0.31) % 1.1;
            move_dir = Vector3::make(self.yaw.cos(), self.yaw.sin(), 0.0);
        } else {
            move_dir = Vector3::make(self.yaw.cos(), self.yaw.sin(), 0.0);
        }

        // Keep some distance from the other bots.
        move_dir = move_dir + separation * 0.9;
        if self.unstuck_time > 0.0 {
            let side = Vector3::make(-move_dir.y, move_dir.x, 0.0);
            move_dir = move_dir + side * self.strafe;
        }

        if let Some(aim) = aim_dir {
            self.yaw = aim.y.atan2(aim.x);
        } else if move_dir.length() > 0.01 {
            self.yaw = move_dir.y.atan2(move_dir.x);
        }

        let front = Vector3::make(self.yaw.cos(), self.yaw.sin(), 0.0);
        let right = Vector3::make(self.yaw.sin(), -self.yaw.cos(), 0.0);
        let forward_dot = Vector3::dot(move_dir, front);
        let right_dot = Vector3::dot(move_dir, right);
        self.input = PlayerInput {
            move_forward: forward_dot > 0.25,
            move_backward: forward_dot < -0.25,
            move_left: right_dot < -0.25,
            move_right: right_dot > 0.25,
            jump: self.unstuck_time > 0.0,
            crouch: false,
            sneak: false,
            sprint: target.is_some() || goal.is_some(),
        };

        if target.is_some() {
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
        } else {
            // No visible enemy: hold fire instead of shooting at the air.
            self.weapon_input = WeaponInput::default();
            self.fire_timer = self.fire_timer.max(0.3);
        }
    }
}
