//! Port of `Sources/Client/Player.h` / `Player.cpp`.
//!
//! The C++ player stores a `World&` and a `Weapon` that also stores the same
//! reference. Building that in Rust would create a self-referential struct, so
//! [`Player`] is plain owned data and every method that needs the world takes
//! `&mut World` explicitly. The owning index (`player_id`) is used anywhere the
//! original compared `this` with `World::GetLocalPlayer()`.

use osp_core::error::{CoreError, CoreResult};
use osp_core::math::{AABB3, IntVector3, Matrix4, OBB3, Vector3, sample_random_float};
use osp_core::server_address::ProtocolVersion;

use crate::game_properties::GameProperties;
use crate::grenade::Grenade;
use crate::physics::{
    BlockActionType, FALL_DAMAGE_VELOCITY, FALL_SLOW_DOWN, HitType, HurtType, KillType,
    MELEE_DISTANCE_F, WeaponType,
};
use crate::weapon::Weapon;
use crate::world::World;

fn raise(message: impl Into<String>) -> CoreError {
    CoreError::new("RuntimeError", message)
}

fn no_map() -> CoreError {
    raise("no game map is set")
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PlayerInput {
    pub move_forward: bool,
    pub move_backward: bool,
    pub move_left: bool,
    pub move_right: bool,
    pub jump: bool,
    pub crouch: bool,
    pub sneak: bool,
    pub sprint: bool,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct WeaponInput {
    pub primary: bool,
    pub secondary: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum ToolType {
    Spade = 0,
    Block = 1,
    Weapon = 2,
    Grenade = 3,
}

/// Oriented hit boxes in world space.
#[derive(Debug, Clone, Copy)]
pub struct HitBoxes {
    pub torso: OBB3,
    pub limbs: [OBB3; 3],
    pub head: OBB3,
}

#[derive(Debug)]
pub struct Player {
    position: Vector3,
    velocity: Vector3,
    orientation: Vector3,
    eye: Vector3,
    input: PlayerInput,
    weap_input: WeaponInput,
    airborne: bool,
    wade: bool,
    tool: ToolType,

    weapon_type: WeaponType,
    weapon: Weapon,
    player_id: i32,
    team_id: i32,
    color: IntVector3, // obsolete, kept for parity

    health: i32,
    grenades: i32,
    block_stocks: i32,
    block_color: IntVector3,

    // For making footsteps.
    move_distance: f32,
    move_steps: i32,

    last_jump: bool,

    last_climb_time: f32,
    last_jump_time: f32,

    // Tools.
    next_spade_time: f32,
    next_dig_time: f32,
    first_dig: bool,
    next_grenade_time: f32,
    next_block_time: f32,
    holding_grenade: bool,
    grenade_time: f32,
    block_cursor_active: bool,
    block_cursor_dragging: bool,
    block_cursor_pos: IntVector3,
    block_cursor_drag_pos: IntVector3,
    last_single_block_build_seq_done: bool,
    last_reloading_time: f32,

    pending_place_block: bool,
    pending_restock_block: bool,
    can_pending: bool,
    pending_place_block_pos: IntVector3,

    // For local players, completion of a reload is notified by the server.
    reloading_server_side: bool,

    respawn_time: f32,
}

impl Player {
    /// Creates a player and its weapon.
    ///
    /// Mirrors `Player::Player`, except that the weapon is reset explicitly:
    /// the C++ constructor does that too, and `SetWeaponType` (which replaces
    /// the weapon without resetting it) is fixed here to avoid reading
    /// uninitialized ammo/stock.
    pub fn new(
        world: &World,
        player_id: i32,
        weapon_type: WeaponType,
        team_id: i32,
        position: Vector3,
        color: IntVector3,
    ) -> CoreResult<Self> {
        Self::new_with_properties(
            world.game_properties(),
            player_id,
            weapon_type,
            team_id,
            position,
            color,
        )
    }

    pub fn id(&self) -> i32 {
        self.player_id
    }
    pub fn team_id(&self) -> i32 {
        self.team_id
    }
    pub fn is_spectator(&self) -> bool {
        self.team_id >= 2
    }
    pub fn weapon(&self) -> &Weapon {
        &self.weapon
    }
    pub fn weapon_mut(&mut self) -> &mut Weapon {
        &mut self.weapon
    }
    pub fn weapon_type(&self) -> WeaponType {
        self.weapon_type
    }
    pub fn color(&self) -> IntVector3 {
        self.color
    }
    pub fn block_color(&self) -> IntVector3 {
        self.block_color
    }
    pub fn tool(&self) -> ToolType {
        self.tool
    }
    pub fn input(&self) -> PlayerInput {
        self.input
    }
    pub fn weapon_input(&self) -> WeaponInput {
        self.weap_input
    }
    pub fn num_blocks(&self) -> i32 {
        self.block_stocks
    }
    pub fn num_grenades(&self) -> i32 {
        self.grenades
    }
    pub fn health(&self) -> i32 {
        self.health
    }
    pub fn respawn_time(&self) -> f32 {
        self.respawn_time
    }
    pub fn position(&self) -> Vector3 {
        self.position
    }
    pub fn eye(&self) -> Vector3 {
        self.eye
    }
    pub fn velocity(&self) -> Vector3 {
        self.velocity
    }
    pub fn move_steps(&self) -> i32 {
        self.move_steps
    }
    pub fn is_alive(&self) -> bool {
        self.health > 0
    }
    pub fn is_first_dig(&self) -> bool {
        self.first_dig
    }
    pub fn is_block_cursor_active(&self) -> bool {
        self.tool == ToolType::Block && self.block_cursor_active
    }
    pub fn is_block_cursor_dragging(&self) -> bool {
        self.tool == ToolType::Block && self.block_cursor_dragging
    }
    pub fn block_cursor_pos(&self) -> IntVector3 {
        self.block_cursor_pos
    }
    pub fn block_cursor_drag_pos(&self) -> IntVector3 {
        self.block_cursor_drag_pos
    }
    pub fn can_activate_delayed_block_placement(&self) -> bool {
        self.can_pending
    }
    pub fn is_awaiting_reload_completion(&self) -> bool {
        self.reloading_server_side
    }
    pub fn is_tool_weapon(&self) -> bool {
        self.tool == ToolType::Weapon
    }
    pub fn is_cooking_grenade(&self) -> bool {
        self.tool == ToolType::Grenade && self.holding_grenade
    }
    pub fn get_wade(&self) -> bool {
        self.origin().z > 62.0
    }
    pub fn is_on_ground_or_wade(&self) -> bool {
        self.velocity.z.abs() < 0.017 && !self.airborne
    }

    pub fn is_local_player(&self, world: &World) -> bool {
        world.local_player_index() == Some(self.player_id as usize)
    }

    pub fn get_name(&self, world: &World) -> String {
        world
            .player_persistent(self.player_id as usize)
            .map(|p| p.name.clone())
            .unwrap_or_default()
    }

    pub fn get_color(&self, world: &World) -> IntVector3 {
        world.get_team(self.team_id).color
    }

    pub fn front(&self) -> Vector3 {
        self.orientation
    }

    pub fn front_2d(&self) -> Vector3 {
        Vector3::make(self.orientation.x, self.orientation.y, 0.0).normalize()
    }

    pub fn right(&self) -> Vector3 {
        // Right-handed basis with Z up: right = forward × up. This matches
        // `osp_render::Camera::right`, so strafing and mouse look agree with
        // what is drawn on screen.
        Vector3::cross(self.front_2d(), Vector3::make(0.0, 0.0, 1.0)).normalize()
    }

    pub fn left(&self) -> Vector3 {
        -self.right()
    }

    pub fn up(&self) -> Vector3 {
        Vector3::cross(self.right(), self.front()).normalize()
    }

    pub fn origin(&self) -> Vector3 {
        let mut v = self.eye;
        v.z += if self.input.crouch { 0.45 } else { 0.9 };
        v.z += 0.3;
        v
    }

    pub fn set_position(&mut self, v: Vector3) {
        self.position = v;
        self.eye = v;
    }

    pub fn set_velocity(&mut self, v: Vector3) {
        self.velocity = v;
    }

    pub fn set_orientation(&mut self, v: Vector3) {
        self.orientation = v;
    }

    pub fn turn(&mut self, longitude: f32, latitude: f32) {
        let o = self.front();
        let mut lng = o.y.atan2(o.x);
        let mut lat = o.z.atan2((o.x * o.x + o.y * o.y).sqrt());

        lng += longitude;
        lat += latitude;

        let limit = std::f32::consts::PI * 0.49;
        lat = lat.clamp(-limit, limit);

        self.set_orientation(Vector3::make(
            lng.cos() * lat.cos(),
            lng.sin() * lat.cos(),
            lat.sin(),
        ));
    }

    pub fn set_hp(&mut self, world: &mut World, hp: i32, hurt_type: HurtType, p: Vector3) {
        self.health = hp;
        if self.is_local_player(world) {
            world.emit_local_player_hurt(hurt_type, p.x != 0.0 || p.y != 0.0 || p.z != 0.0, p);
        }
    }

    pub fn set_input(&mut self, world: &mut World, mut new_input: PlayerInput) -> CoreResult<()> {
        if !self.is_alive() {
            return Ok(());
        }

        if new_input.crouch != self.input.crouch {
            if new_input.crouch {
                if !self.airborne {
                    self.position.z += 0.9;
                }
            } else {
                // Refuse standing up when there is no room.
                if !self.try_uncrouch(world)? {
                    // A server-originated request is not questioned.
                    if self.is_local_player(world) {
                        new_input.crouch = true;
                    }
                }
            }
        }

        self.input = new_input;
        Ok(())
    }

    pub fn set_weapon_input(
        &mut self,
        world: &mut World,
        mut new_input: WeaponInput,
    ) -> CoreResult<()> {
        if !self.is_alive() {
            return Ok(());
        }

        let local = self.is_local_player(world);
        let time = world.get_time();

        if self.input.sprint
            && !self.input.crouch
            && (self.input.move_backward
                || self.input.move_forward
                || self.input.move_left
                || self.input.move_right)
        {
            new_input.primary = false;
            new_input.secondary = false;
        }

        if self.tool == ToolType::Spade {
            if new_input.secondary {
                new_input.primary = false;
            }
            if new_input.secondary != self.weap_input.secondary && new_input.secondary {
                self.next_dig_time = time + 1.0;
                self.first_dig = true;
            }
        } else if self.tool == ToolType::Grenade {
            if time < self.next_grenade_time {
                new_input.primary = false;
            }
            if self.grenades == 0 {
                new_input.primary = false;
            }
            if self.weap_input.primary
                && self.holding_grenade
                && self.get_grenade_cook_time(world) < 0.15
            {
                // The pin has not been pulled yet.
                new_input.primary = true;
            }
            if new_input.primary != self.weap_input.primary {
                if !new_input.primary {
                    if self.holding_grenade {
                        self.next_grenade_time = time + 0.5;
                        self.throw_grenade(world)?;
                    }
                } else {
                    self.holding_grenade = true;
                    self.grenade_time = time;
                    if local {
                        world.emit_local_player_pulled_grenade_pin();
                    }
                }
            }
        } else if self.tool == ToolType::Block {
            // Work around a bug where placing a block occasionally becomes
            // impossible.
            let max_delay = self
                .get_tool_primary_delay()
                .max(self.get_tool_secondary_delay()?);
            if self.next_block_time > time + max_delay {
                self.next_block_time = time + max_delay;
            }

            if time < self.next_block_time {
                new_input.primary = false;
                new_input.secondary = false;
            }
            if new_input.secondary {
                new_input.primary = false;
            }
            if new_input.secondary != self.weap_input.secondary {
                if new_input.secondary {
                    if self.is_block_cursor_active() {
                        self.block_cursor_dragging = true;
                        self.block_cursor_drag_pos = self.block_cursor_pos;
                    } else if local {
                        // Cannot build; invalid position.
                        world.emit_local_player_build_error(
                            crate::listener::BuildFailureReason::InvalidPosition,
                        );
                    }
                } else {
                    if self.is_block_cursor_dragging() {
                        if self.is_block_cursor_active() {
                            let blocks = world.cube_line(
                                self.block_cursor_drag_pos,
                                self.block_cursor_pos,
                                256,
                            )?;
                            if blocks.len() <= self.block_stocks.max(0) as usize {
                                if local {
                                    world.emit_local_player_created_line_block(
                                        self.block_cursor_drag_pos,
                                        self.block_cursor_pos,
                                    );
                                }
                                // blockStocks -= blocks.size(); decreased when
                                // created
                            } else if local {
                                // Cannot build; insufficient blocks.
                                world.emit_local_player_build_error(
                                    crate::listener::BuildFailureReason::InsufficientBlocks,
                                );
                            }
                            self.next_block_time = time + self.get_tool_secondary_delay()?;
                        } else if local {
                            // Cannot build; invalid position.
                            world.emit_local_player_build_error(
                                crate::listener::BuildFailureReason::InvalidPosition,
                            );
                        }
                    }

                    self.block_cursor_dragging = false;
                    self.block_cursor_active = false;
                }
            }
            if new_input.primary != self.weap_input.primary || new_input.primary {
                if new_input.primary {
                    if !self.weap_input.primary {
                        self.last_single_block_build_seq_done = false;
                    }
                    if self.is_block_cursor_active() && self.block_stocks > 0 {
                        if local {
                            world.emit_local_player_block_action(
                                self.block_cursor_pos,
                                BlockActionType::Create,
                            );
                        }

                        self.last_single_block_build_seq_done = true;
                        // blockStocks--; decreased when created

                        self.next_block_time = time + self.get_tool_primary_delay();
                    } else if self.block_stocks > 0 && self.airborne && self.can_pending && local {
                        self.pending_place_block = true;
                        self.pending_place_block_pos = self.block_cursor_pos;
                    }
                    // else: wait for building to become possible.

                    self.block_cursor_dragging = false;
                    self.block_cursor_active = false;
                } else if !self.last_single_block_build_seq_done && local {
                    // Cannot build; invalid position.
                    world.emit_local_player_build_error(
                        crate::listener::BuildFailureReason::InvalidPosition,
                    );
                }
            }
        } else if self.is_tool_weapon() {
            self.weapon.set_shooting(new_input.primary);

            // Update the weapon state as soon as possible so a very short
            // click still fires. This is skipped for the local player: the
            // client has not sent the weapon update packet yet and the server
            // would reject the hit.
            if !local && self.weapon.frame_next(world, self.player_id, false, 0.0) {
                self.fire_weapon(world)?;
            }
        }
        // `ToolType` is exhaustive, so the original `SPAssert(false)` branch
        // cannot be reached.

        self.weap_input = new_input;
        Ok(())
    }

    pub fn reload(&mut self, world: &mut World) {
        if self.health == 0 {
            // A dead man cannot reload.
            return;
        }
        let local = self.is_local_player(world);
        self.weapon.reload(world, self.player_id, local, true);
        if local && self.weapon.is_reloading() {
            self.reloading_server_side = true;
        }
    }

    pub fn reload_done(&mut self, clip: i32, stock: i32) {
        self.reloading_server_side = false;
        self.weapon.reload_done(clip, stock);
    }

    pub fn restock(&mut self, world: &mut World) {
        if self.health == 0 {
            return;
        }

        self.weapon.restock();
        self.grenades = 3;
        self.pending_restock_block = true;
        self.health = 100;

        world.emit_player_restocked(self.player_id);
    }

    pub fn got_block(&mut self) {
        if self.block_stocks < 50 {
            self.block_stocks += 1;
        }
    }

    pub fn set_tool(&mut self, world: &mut World, tool: ToolType) -> CoreResult<()> {
        if tool == self.tool {
            return Ok(());
        }
        self.tool = tool;
        self.holding_grenade = false;
        self.block_cursor_active = false;
        self.block_cursor_dragging = false;

        self.reloading_server_side = false;

        self.set_weapon_input(world, WeaponInput::default())?;

        self.weapon.abort_reload();

        world.emit_player_changed_tool(self.player_id);
        Ok(())
    }

    pub fn set_held_block_color(&mut self, color: IntVector3) {
        self.block_color = color;
    }

    pub fn force_jump(&mut self, world: &mut World) {
        self.velocity.z = -0.36;
        self.last_jump = true;
        if world.has_listener() && world.get_time() > self.last_jump_time + 0.1 {
            world.emit_player_jumped(self.player_id);
            self.last_jump_time = world.get_time();
        }
    }

    pub fn used_blocks(&mut self, count: i32) {
        self.block_stocks = (self.block_stocks - count).max(0);
    }

    pub fn killed_by(
        &mut self,
        world: &mut World,
        kill_type: KillType,
        killer_id: i32,
        respawn_time: i32,
    ) -> CoreResult<()> {
        self.health = 0;
        self.weapon.set_shooting(false);

        // If the local player is killed while cooking a grenade, drop the live
        // grenade.
        if self.is_local_player(world) && self.tool == ToolType::Grenade && self.holding_grenade {
            self.throw_grenade(world)?;
        }

        world.emit_player_killed_player(killer_id, self.player_id, kill_type);

        self.input = PlayerInput::default();
        self.weap_input = WeaponInput::default();
        self.respawn_time = world.get_time() + respawn_time as f32;
        Ok(())
    }

    pub fn set_weapon_type(
        &mut self,
        world: &mut World,
        weapon_type: WeaponType,
    ) -> CoreResult<()> {
        if self.weapon.get_weapon_type() == weapon_type {
            return Ok(());
        }
        let protocol: ProtocolVersion = world.game_properties().protocol_version;
        let mut weapon = Weapon::new(weapon_type, protocol)?;
        // The original leaves the new weapon's ammo/stock uninitialized here.
        // Reset it so no uninitialized value can be observed.
        weapon.reset();
        self.weapon = weapon;
        self.weapon_type = weapon_type;
        Ok(())
    }

    pub fn set_team(&mut self, team_id: i32) {
        self.team_id = team_id;
    }

    pub fn get_tool_primary_delay(&self) -> f32 {
        match self.tool {
            ToolType::Weapon => self.weapon.get_delay(),
            ToolType::Block => 0.5,
            ToolType::Spade => 0.2,
            ToolType::Grenade => 0.5,
        }
    }

    /// Secondary delay. The original raises `SPInvalidEnum` for weapon and
    /// grenade tools; the same request is an error here.
    pub fn get_tool_secondary_delay(&self) -> CoreResult<f32> {
        match self.tool {
            ToolType::Block => Ok(self.get_tool_primary_delay()),
            ToolType::Spade => Ok(1.0),
            _ => Err(raise("invalid enum value: tool")),
        }
    }

    pub fn get_spade_animation_progress(&self, world: &World) -> f32 {
        let delay = self.get_tool_primary_delay();
        if delay == 0.0 {
            return 0.0;
        }
        1.0 - (self.next_spade_time - world.get_time()) / delay
    }

    pub fn get_dig_animation_progress(&self, world: &World) -> CoreResult<f32> {
        let delay = self.get_tool_secondary_delay()?;
        if delay == 0.0 {
            return Ok(0.0);
        }
        Ok(1.0 - (self.next_dig_time - world.get_time()) / delay)
    }

    pub fn get_time_to_next_grenade(&self, world: &World) -> f32 {
        self.next_grenade_time - world.get_time()
    }

    pub fn get_grenade_cook_time(&self, world: &World) -> f32 {
        world.get_time() - self.grenade_time
    }

    pub fn get_walk_animation_progress(&self) -> f32 {
        self.move_distance * 0.5 + (self.move_steps as f32) * 0.5
    }

    pub fn is_ready_to_use_tool(&self, world: &World) -> bool {
        match self.tool {
            ToolType::Block => world.get_time() > self.next_block_time && self.block_stocks > 0,
            ToolType::Grenade => world.get_time() > self.next_grenade_time && self.grenades > 0,
            ToolType::Spade => true,
            ToolType::Weapon => self.weapon.is_ready_to_shoot(self.is_local_player(world)),
        }
    }

    pub fn is_tool_selectable(&self, tool: ToolType) -> bool {
        match tool {
            ToolType::Spade => true,
            ToolType::Block => self.block_stocks > 0,
            ToolType::Weapon => self.weapon.get_ammo() > 0 || self.weapon.get_stock() > 0,
            ToolType::Grenade => self.grenades > 0,
        }
    }

    pub fn get_hit_boxes(&self) -> HitBoxes {
        let front = self.front();

        let yaw = front.y.atan2(front.x) + std::f32::consts::PI * 0.5;
        let pitch = -front
            .z
            .atan2((front.x * front.x + front.y * front.y).sqrt());

        // Lower axis.
        let lower =
            Matrix4::translate(self.origin()) * Matrix4::rotate(Vector3::make(0.0, 0.0, 1.0), yaw);

        let mut hb = HitBoxes {
            torso: OBB3::default(),
            limbs: [OBB3::default(); 3],
            head: OBB3::default(),
        };

        if self.input.crouch {
            let lower = lower * Matrix4::translate_xyz(0.0, 0.0, -0.4);

            hb.limbs[0] = lower * OBB3::from(AABB3::from_xyzwhd(-0.4, -0.15, 0.5, 0.3, 0.3, 0.5));
            hb.limbs[1] = lower * OBB3::from(AABB3::from_xyzwhd(0.1, -0.15, 0.5, 0.3, 0.3, 0.5));

            let torso = lower * Matrix4::translate_xyz(0.0, 0.0, -0.3);

            hb.torso = torso * OBB3::from(AABB3::from_xyzwhd(-0.4, -0.15, 0.1, 0.8, 0.8, 0.6));
            hb.limbs[2] = torso * OBB3::from(AABB3::from_xyzwhd(-0.6, -0.15, 0.1, 1.2, 0.3, 0.6));

            let mut head = OBB3::from(AABB3::from_xyzwhd(-0.3, -0.3, -0.45, 0.6, 0.6, 0.6));
            head = Matrix4::translate_xyz(0.0, 0.0, -0.15) * head;
            head = Matrix4::rotate(Vector3::make(1.0, 0.0, 0.0), pitch) * head;
            head = Matrix4::translate_xyz(0.0, 0.0, 0.15) * head;
            hb.head = torso * head;
        } else {
            hb.limbs[0] = lower * OBB3::from(AABB3::from_xyzwhd(-0.4, -0.15, 0.0, 0.3, 0.3, 1.0));
            hb.limbs[1] = lower * OBB3::from(AABB3::from_xyzwhd(0.1, -0.15, 0.0, 0.3, 0.3, 1.0));

            let torso = lower * Matrix4::translate_xyz(0.0, 0.0, -1.1);

            hb.torso = torso * OBB3::from(AABB3::from_xyzwhd(-0.4, -0.15, 0.1, 0.8, 0.3, 0.9));
            hb.limbs[2] = torso * OBB3::from(AABB3::from_xyzwhd(-0.6, -0.15, 0.1, 1.2, 0.3, 0.9));

            let mut head = OBB3::from(AABB3::from_xyzwhd(-0.3, -0.3, -0.5, 0.6, 0.6, 0.6));
            head = Matrix4::translate_xyz(0.0, 0.0, -0.1) * head;
            head = Matrix4::rotate(Vector3::make(1.0, 0.0, 0.0), pitch) * head;
            head = Matrix4::translate_xyz(0.0, 0.0, 0.1) * head;
            hb.head = torso * head;
        }

        hb
    }

    pub fn ray_cast_approx(&self, start: Vector3, dir: Vector3) -> bool {
        let diff = self.position - start;

        // |P-A| * cos(theta)
        let c = Vector3::dot(diff, dir);

        // |P-A|^2
        let sq = diff.powered_length();

        // |P-A| * sin(theta)
        let dist = (sq - c * c).sqrt();

        dist < 8.0
    }

    pub fn overlaps_with(&self, aabb: &AABB3) -> bool {
        let (offset, mut m) = if self.input.crouch {
            (0.45, 0.9)
        } else {
            (0.9, 1.35)
        };
        m -= 0.5;
        let player_box = AABB3::from_xyzwhd(
            self.eye.x - 0.45,
            self.eye.y - 0.45,
            self.eye.z,
            0.9,
            0.9,
            offset + m,
        );
        aabb.intersects(player_box)
    }

    pub fn overlaps_with_one_block(&self, block: IntVector3) -> bool {
        self.overlaps_with(&AABB3::from_xyzwhd(
            block.x as f32,
            block.y as f32,
            block.z as f32,
            1.0,
            1.0,
            1.0,
        ))
    }

    pub fn box_distance_to_block(&self, v: IntVector3) -> f32 {
        let e = Vector3::make(v.x as f32, v.y as f32, v.z as f32) + 0.5;
        (e - self.eye).chebyshev_length()
    }

    /// `Player::Update`.
    pub fn update(&mut self, world: &mut World, dt: f32) -> CoreResult<()> {
        self.move_player(world, dt)?;

        if !self.is_alive() {
            // Do death cleanup.
            self.block_cursor_dragging = false;
        }

        if self.tool == ToolType::Spade {
            if self.weap_input.primary {
                if world.get_time() > self.next_spade_time {
                    self.use_spade(world)?;
                    self.next_spade_time = world.get_time() + self.get_tool_primary_delay();
                }
            } else if self.weap_input.secondary && world.get_time() > self.next_dig_time {
                self.dig_with_spade(world)?;
                self.next_dig_time = world.get_time() + self.get_tool_secondary_delay()?;
                self.first_dig = false;
            }
        } else if self.tool == ToolType::Block && self.is_local_player(world) {
            self.update_block_cursor(world)?;
        } else if self.tool == ToolType::Grenade {
            if self.holding_grenade && world.get_time() - self.grenade_time > 2.9 {
                self.throw_grenade(world)?;
            }
        }

        if self.tool != ToolType::Weapon {
            self.weapon.set_shooting(false);
        }
        let local = self.is_local_player(world);
        if self.weapon.frame_next(world, self.player_id, local, dt) {
            self.fire_weapon(world)?;
        }

        if self.weapon.is_reloading() {
            self.last_reloading_time = world.get_time();
        } else if self.reloading_server_side {
            // For some reason the server did not return a WeaponReload packet.
            //
            // The C++ source tests the truth value of
            // `world.GetTime() + lastReloadingTime + .8f`, which is always
            // non-zero for realistic times. The expression is kept verbatim.
            if world.get_time() + self.last_reloading_time + 0.8 != 0.0 {
                self.reloading_server_side = false;
                self.weapon.force_reload_done();
            }
        }

        if self.pending_restock_block {
            self.block_stocks = 50;
            self.pending_restock_block = false;
        }

        Ok(())
    }

    fn update_block_cursor(&mut self, world: &mut World) -> CoreResult<()> {
        let map = world.take_map().ok_or_else(no_map)?;

        let time = world.get_time();
        let mut result = map.cast_ray2(self.get_eye(), self.get_front(), 12);
        self.can_pending = false;

        if self.block_cursor_dragging {
            // Check that the starting point is not floating.
            let start = self.block_cursor_drag_pos;
            if map.is_solid_wrapped(start.x - 1, start.y, start.z)
                || map.is_solid_wrapped(start.x, start.y - 1, start.z)
                || map.is_solid_wrapped(start.x, start.y, start.z - 1)
                || map.is_solid_wrapped(start.x + 1, start.y, start.z)
                || map.is_solid_wrapped(start.x, start.y + 1, start.z)
                || map.is_solid_wrapped(start.x, start.y, start.z + 1)
            {
                // Still okay.
            } else {
                // Cannot build; floating.
                if self.is_local_player(world) {
                    world.emit_local_player_build_error(
                        crate::listener::BuildFailureReason::InvalidPosition,
                    );
                }
                self.block_cursor_dragging = false;
            }
        }

        let candidate = result.hit_block + result.normal;

        if result.hit
            && candidate.z < 62
            && !self.overlaps_with_one_block(candidate)
            && self.box_distance_to_block(candidate) < 3.0
            && candidate.z >= 0
            && !self.pending_place_block
        {
            // Building is possible, and there is no delayed block placement.
            self.block_cursor_active = true;
            self.block_cursor_pos = candidate;
        } else if self.pending_place_block {
            // Delayed Block Placement: placing was impossible while jumping,
            // so it is delayed until it becomes possible while airborne.
            if !self.airborne || self.block_stocks <= 0 {
                self.pending_place_block = false;
                self.last_single_block_build_seq_done = true;
            } else if !self.overlaps_with_one_block(self.pending_place_block_pos)
                && self.box_distance_to_block(self.pending_place_block_pos) < 3.0
            {
                // Now building became possible.
                if self.is_local_player(world) {
                    world.emit_local_player_block_action(
                        self.pending_place_block_pos,
                        BlockActionType::Create,
                    );
                }

                self.pending_place_block = false;
                self.last_single_block_build_seq_done = true;
                self.next_block_time = time + self.get_tool_primary_delay();
            }
        } else {
            // Delayed Block Placement can only be activated when the only
            // reason placement is impossible is that the block overlaps the
            // player's hit box.
            self.can_pending =
                result.hit && candidate.z < 62 && self.box_distance_to_block(candidate) < 3.0;

            self.block_cursor_active = false;
            let mut dist = 11;
            while dist >= 1 && self.box_distance_to_block(result.hit_block + result.normal) > 3.0 {
                result = map.cast_ray2(self.get_eye(), self.get_front(), dist);
                dist -= 1;
            }
            while dist < 12 && self.box_distance_to_block(result.hit_block + result.normal) < 3.0 {
                result = map.cast_ray2(self.get_eye(), self.get_front(), dist);
                dist += 1;
            }

            self.block_cursor_pos = result.hit_block + result.normal;
        }

        world.restore_map(map);
        Ok(())
    }

    pub fn get_eye(&self) -> Vector3 {
        self.eye
    }

    pub fn get_front(&self) -> Vector3 {
        self.front()
    }

    fn reposition_player(&mut self, time: f32) {
        self.eye = self.position;
        let f = self.last_climb_time - time;
        if f > -0.25 {
            self.eye.z += (f + 0.25) / 0.25;
        }
    }

    fn try_uncrouch(&mut self, world: &mut World) -> CoreResult<bool> {
        let x1 = self.position.x + 0.45;
        let x2 = self.position.x - 0.45;
        let y1 = self.position.y + 0.45;
        let y2 = self.position.y - 0.45;
        let z1 = self.position.z + 2.25;
        let z2 = self.position.z - 1.35;

        let map = world.map().ok_or_else(no_map)?;

        // Lower feet.
        if self.airborne
            && !(map.clip_box_f(x1, y1, z1)
                || map.clip_box_f(x2, y1, z1)
                || map.clip_box_f(x1, y2, z1)
                || map.clip_box_f(x2, y2, z1))
        {
            return Ok(true);
        } else if !(map.clip_box_f(x1, y1, z2)
            || map.clip_box_f(x2, y1, z2)
            || map.clip_box_f(x1, y2, z2)
            || map.clip_box_f(x2, y2, z2))
        {
            self.position.z -= 0.9;
            self.eye.z -= 0.9;
            return Ok(true);
        }
        Ok(false)
    }

    fn box_clip_move(&mut self, world: &mut World, fsynctics: f32) -> CoreResult<()> {
        {
            let map = world.map().ok_or_else(no_map)?;

            let mut f = fsynctics * 32.0;
            let nx = f * self.velocity.x + self.position.x;
            let ny = f * self.velocity.y + self.position.y;
            let mut climb = false;
            let offset = if self.input.crouch { 0.45 } else { 0.9 };
            let mut m = if self.input.crouch { 0.9 } else { 1.35 };

            let mut nz = self.position.z + offset;

            if self.velocity.x < 0.0 {
                f = -0.45;
            } else {
                f = 0.45;
            }

            let mut z = m;

            while z >= -1.36
                && !map.clip_box_f(nx + f, self.position.y - 0.45, nz + z)
                && !map.clip_box_f(nx + f, self.position.y + 0.45, nz + z)
            {
                z -= 0.9;
            }
            if z < -1.36 {
                self.position.x = nx;
            } else if !self.input.crouch && self.orientation.z < 0.5 && !self.input.sprint {
                z = 0.35;
                while z >= -2.36
                    && !map.clip_box_f(nx + f, self.position.y - 0.45, nz + z)
                    && !map.clip_box_f(nx + f, self.position.y + 0.45, nz + z)
                {
                    z -= 0.9;
                }
                if z < -2.36 {
                    self.position.x = nx;
                    climb = true;
                } else {
                    self.velocity.x = 0.0;
                }
            } else {
                self.velocity.x = 0.0;
            }

            if self.velocity.y < 0.0 {
                f = -0.45;
            } else {
                f = 0.45;
            }

            z = m;

            while z >= -1.36
                && !map.clip_box_f(self.position.x - 0.45, ny + f, nz + z)
                && !map.clip_box_f(self.position.x + 0.45, ny + f, nz + z)
            {
                z -= 0.9;
            }
            if z < -1.36 {
                self.position.y = ny;
            } else if !self.input.crouch && self.orientation.z < 0.5 && !self.input.sprint && !climb
            {
                z = 0.35;
                while z >= -2.36
                    && !map.clip_box_f(self.position.x - 0.45, ny + f, nz + z)
                    && !map.clip_box_f(self.position.x + 0.45, ny + f, nz + z)
                {
                    z -= 0.9;
                }
                if z < -2.36 {
                    self.position.y = ny;
                    climb = true;
                } else {
                    self.velocity.y = 0.0;
                }
            } else if !climb {
                self.velocity.y = 0.0;
            }

            if climb {
                self.velocity.x *= 0.5;
                self.velocity.y *= 0.5;
                self.last_climb_time = world.get_time();
                nz -= 1.0;
                m = -1.35;
            } else {
                if self.velocity.z < 0.0 {
                    m = -m;
                }
                nz += self.velocity.z * fsynctics * 32.0;
            }

            self.airborne = true;
            if map.clip_box_f(self.position.x - 0.45, self.position.y - 0.45, nz + m)
                || map.clip_box_f(self.position.x - 0.45, self.position.y + 0.45, nz + m)
                || map.clip_box_f(self.position.x + 0.45, self.position.y - 0.45, nz + m)
                || map.clip_box_f(self.position.x + 0.45, self.position.y + 0.45, nz + m)
            {
                if self.velocity.z <= 0.0 {
                    self.wade = self.position.z > 61.0;
                    self.airborne = false;
                }
                self.velocity.z = 0.0;
            } else {
                self.position.z = nz - offset;
            }
        }

        self.reposition_player(world.get_time());
        Ok(())
    }

    fn move_player(&mut self, world: &mut World, fsynctics: f32) -> CoreResult<()> {
        if self.input.jump && !self.last_jump && self.is_on_ground_or_wade() {
            self.velocity.z = 0.36;
            self.last_jump = true;
            if world.has_listener() && world.get_time() > self.last_jump_time + 0.1 {
                world.emit_player_jumped(self.player_id);
                self.last_jump_time = world.get_time();
            }
        } else if !self.input.jump {
            self.last_jump = false;
        }

        let mut f = fsynctics;
        if self.airborne {
            f *= 0.1;
        } else if self.input.crouch {
            f *= 0.3;
        } else if (self.weap_input.secondary && self.is_tool_weapon()) || self.input.sneak {
            f *= 0.5;
        } else if self.input.sprint {
            f *= 1.3;
        }
        if (self.input.move_forward || self.input.move_backward)
            && (self.input.move_right || self.input.move_left)
        {
            f /= 2.0f32.sqrt();
        }

        // Looking up or down should alter speed.
        const MAX_VERT_LOOK_SLOWDOWN: f32 = 0.9;
        const VERT_LOOK_SLOWDOWN_START: f32 = 0.65;
        let slowdown_by_vert_look = (self.get_front().z.abs() - VERT_LOOK_SLOWDOWN_START).max(0.0)
            / (1.0 - VERT_LOOK_SLOWDOWN_START)
            * MAX_VERT_LOOK_SLOWDOWN;

        let front = self.front_2d() * (1.0 - slowdown_by_vert_look);
        let left = self.left();

        if self.input.move_forward {
            self.velocity.x += front.x * f;
            self.velocity.y += front.y * f;
        } else if self.input.move_backward {
            self.velocity.x -= front.x * f;
            self.velocity.y -= front.y * f;
        }
        if self.input.move_left {
            self.velocity.x += left.x * f;
            self.velocity.y += left.y * f;
        } else if self.input.move_right {
            self.velocity.x -= left.x * f;
            self.velocity.y -= left.y * f;
        }

        // Linear approximation, as done in pysnip.
        f = fsynctics + 1.0;
        self.velocity.z -= fsynctics;
        self.velocity.z /= f; // air friction

        if self.wade {
            f = fsynctics * 6.0 + 1.0;
        } else if !self.airborne {
            f = fsynctics * 4.0 + 1.0;
        }

        self.velocity.x /= f;
        self.velocity.y /= f;

        let f2 = self.velocity.z;
        self.box_clip_move(world, fsynctics)?;

        // Hit ground.
        if self.velocity.z == 0.0 && f2 > FALL_SLOW_DOWN {
            self.velocity.x *= 0.5;
            self.velocity.y *= 0.5;

            if f2 > FALL_DAMAGE_VELOCITY {
                world.emit_player_landed(self.player_id, true);
            } else {
                world.emit_player_landed(self.player_id, false);
            }
        }

        if self.velocity.z >= 0.0
            && self.velocity.z < 0.017
            && !self.input.sneak
            && !self.input.crouch
            && !(self.weap_input.secondary && self.is_tool_weapon())
        {
            // Count move distance.
            f = fsynctics * 32.0;
            let dx = f * self.velocity.x;
            let dy = f * self.velocity.y;
            let dist = (dx * dx + dy * dy).sqrt();
            self.move_distance += dist * 0.3;

            let mut made_footstep = false;
            while self.move_distance > 1.0 {
                self.move_steps += 1;
                self.move_distance -= 1.0;

                if world.has_listener() && !made_footstep {
                    world.emit_player_made_footstep(self.player_id);
                    made_footstep = true;
                }
            }
        }

        Ok(())
    }

    fn throw_grenade(&mut self, world: &mut World) -> CoreResult<()> {
        if !self.holding_grenade {
            return Ok(());
        }
        self.grenades -= 1;

        let muzzle = self.get_eye() + self.get_front() * 0.1;
        let mut vel = self.get_front() * 1.0;
        let fuse = 3.0 - (world.get_time() - self.grenade_time);

        if self.health <= 0 {
            // Drop, don't throw.
            vel = Vector3::zero();
        }

        vel = vel + self.velocity;

        if self.is_local_player(world) {
            let grenade = Grenade::new(muzzle, vel, fuse);
            world.emit_player_threw_grenade(self.player_id, Some(&grenade));
            world.add_grenade(grenade);
        } else {
            // The server will send a grenade packet.
            world.emit_player_threw_grenade(self.player_id, None);
        }

        self.holding_grenade = false;
        Ok(())
    }

    fn dig_with_spade(&mut self, world: &mut World) -> CoreResult<()> {
        let map = world.take_map().ok_or_else(no_map)?;

        let muzzle = self.get_eye();
        let dir = self.get_front();
        let map_result = map.cast_ray2(muzzle, dir, 256);
        let out_block = map_result.hit_block;

        if map_result.hit
            && self.box_distance_to_block(map_result.hit_block + map_result.normal) < 3.0
            && out_block.x >= 0
            && out_block.y >= 0
            && out_block.z >= 0
            && out_block.x < map.width() as i32
            && out_block.y < map.height() as i32
            && out_block.z < map.depth() as i32
        {
            if out_block.z < 62 {
                debug_assert!(map.is_solid(out_block.x, out_block.y, out_block.z));

                if self.is_local_player(world) {
                    world.emit_local_player_block_action(out_block, BlockActionType::Dig);
                }

                world.emit_player_hit_block_with_spade(
                    self.player_id,
                    map_result.hit_pos,
                    map_result.hit_block,
                    map_result.normal,
                );
            }
        } else {
            world.emit_player_missed_spade(self.player_id);
        }

        world.restore_map(map);
        Ok(())
    }

    fn use_spade(&mut self, world: &mut World) -> CoreResult<()> {
        let mut map = world.take_map().ok_or_else(no_map)?;

        let mut missed = true;

        let muzzle = self.get_eye();
        let dir = self.get_front();
        let map_result = map.cast_ray2(muzzle, dir, 256);

        let mut hit_player: Option<usize> = None;
        let mut hit_flag = 0;

        for i in 0..world.num_player_slots() {
            let other = match world.get_player(i) {
                Some(p) => p,
                None => continue,
            };
            if i == self.player_id as usize {
                continue;
            }
            if !other.is_alive() || other.team_id() >= 2 {
                continue;
            }
            if !other.ray_cast_approx(muzzle, dir) {
                continue;
            }
            if (self.eye - other.eye()).chebyshev_length() >= MELEE_DISTANCE_F {
                continue;
            }

            let diff = other.eye() - self.eye;
            let mut view = Vector3::make(
                Vector3::dot(diff, self.right()),
                Vector3::dot(diff, self.up()),
                Vector3::dot(diff, self.front()),
            );

            if view.z < 0.0 {
                continue;
            }

            view.x /= view.z;
            view.y /= view.z;
            view.z = 0.0;

            if view.chebyshev_length() < 5.0 {
                hit_player = Some(i);
                hit_flag = 1;
                break;
            }
        }

        let out_block = map_result.hit_block;
        if map_result.hit
            && self.box_distance_to_block(map_result.hit_block + map_result.normal) < 3.0
            && hit_player.is_none()
            && out_block.x >= 0
            && out_block.y >= 0
            && out_block.z >= 0
            && out_block.x < map.width() as i32
            && out_block.y < map.height() as i32
            && out_block.z < map.depth() as i32
        {
            if out_block.z < 62 {
                let (x, y, z) = (out_block.x, out_block.y, out_block.z);
                debug_assert!(map.is_solid(x, y, z));
                missed = false;

                let mut color = map.get_color(x, y, z);
                let mut health = (color >> 24) as i32;
                health -= 55;
                if health <= 0 {
                    health = 0;
                    if self.is_local_player(world) {
                        world.emit_local_player_block_action(out_block, BlockActionType::Tool);
                    }
                }
                color = (color & 0x00ff_ffff) | ((health as u32) << 24);
                if map.is_solid(x, y, z) {
                    map.set(x, y, z, true, color, false);
                }

                world.mark_block_for_regeneration(out_block);
                world.mark_block_dirty(out_block);

                world.emit_player_hit_block_with_spade(
                    self.player_id,
                    map_result.hit_pos,
                    map_result.hit_block,
                    map_result.normal,
                );
            }
        } else if let Some(index) = hit_player {
            if hit_flag != 0 {
                let eye = world
                    .get_player(index)
                    .map(|p| p.eye())
                    .unwrap_or_else(Vector3::zero);
                world.emit_bullet_hit_player(index as i32, HitType::Melee, eye, self.player_id);
            }
        }

        if missed {
            world.emit_player_missed_spade(self.player_id);
        }

        world.restore_map(map);
        Ok(())
    }

    fn fire_weapon(&mut self, world: &mut World) -> CoreResult<()> {
        let mut map = world.take_map().ok_or_else(no_map)?;

        let muzzle = self.get_eye() + self.get_front() * 0.01;

        let pellets = self.weapon.get_pellet_size();
        let mut spread = self.weapon.get_spread();

        if !self.weap_input.secondary {
            spread *= 2.0;
        }

        let local = self.is_local_player(world);

        // Pyspades treats destroying more than one block as a speed hack
        // (the shotgun does this).
        let mut block_destroyed = false;

        let mut dir2 = self.get_front();
        for _ in 0..pellets {
            // AoS 0.75's way (dir2 must not be normalized).
            dir2.x += (sample_random_float() - sample_random_float()) * spread;
            dir2.y += (sample_random_float() - sample_random_float()) * spread;
            dir2.z += (sample_random_float() - sample_random_float()) * spread;
            let dir = dir2.normalize();

            // First do the map ray cast.
            let map_result = map.cast_ray2(muzzle, dir, 500);

            let mut hit_player: Option<usize> = None;
            let mut hit_player_distance = 0.0f32; // Disregarding z.
            let mut hit_player_actual_distance = 0.0f32;
            let mut hit_part = HitBodyPart::None;

            for i in 0..world.num_player_slots() {
                let other = match world.get_player(i) {
                    Some(p) => p,
                    None => continue,
                };
                if i == self.player_id as usize {
                    continue;
                }
                if !other.is_alive() || other.team_id() >= 2 {
                    continue;
                }
                // Quickly reject players unlikely to be hit.
                if !other.ray_cast_approx(muzzle, dir) {
                    continue;
                }

                let hb = other.get_hit_boxes();

                if let Some(hit_pos) = hb.head.ray_cast(muzzle, dir) {
                    let dist = horizontal_length(hit_pos - muzzle);
                    if hit_player.is_none() || dist < hit_player_distance {
                        hit_player = Some(i);
                        hit_player_distance = dist;
                        hit_player_actual_distance = (hit_pos - muzzle).length();
                        hit_part = HitBodyPart::Head;
                    }
                }
                if let Some(hit_pos) = hb.torso.ray_cast(muzzle, dir) {
                    let dist = horizontal_length(hit_pos - muzzle);
                    if hit_player.is_none() || dist < hit_player_distance {
                        hit_player = Some(i);
                        hit_player_distance = dist;
                        hit_player_actual_distance = (hit_pos - muzzle).length();
                        hit_part = HitBodyPart::Torso;
                    }
                }
                for j in 0..3 {
                    if let Some(hit_pos) = hb.limbs[j].ray_cast(muzzle, dir) {
                        let dist = horizontal_length(hit_pos - muzzle);
                        if hit_player.is_none() || dist < hit_player_distance {
                            hit_player = Some(i);
                            hit_player_distance = dist;
                            hit_player_actual_distance = (hit_pos - muzzle).length();
                            hit_part = match j {
                                0 => HitBodyPart::Limb1,
                                1 => HitBodyPart::Limb2,
                                _ => HitBodyPart::Arms,
                            };
                        }
                    }
                }
            }

            let mut final_hit_pos = muzzle + dir * 128.0;

            if map_result.hit
                && horizontal_length(map_result.hit_pos - muzzle) < 128.0
                && (hit_player.is_none()
                    || horizontal_length(map_result.hit_pos - muzzle) < hit_player_distance)
            {
                let out_block = map_result.hit_block;
                final_hit_pos = map_result.hit_pos;

                if out_block.x >= 0
                    && out_block.y >= 0
                    && out_block.z >= 0
                    && out_block.x < map.width() as i32
                    && out_block.y < map.height() as i32
                    && out_block.z < map.depth() as i32
                {
                    if out_block.z == 63 {
                        world.emit_bullet_hit_block(
                            map_result.hit_pos,
                            map_result.hit_block,
                            map_result.normal,
                        );
                    } else if out_block.z == 62 {
                        // Blocks at this level cannot be damaged.
                        world.emit_bullet_hit_block(
                            map_result.hit_pos,
                            map_result.hit_block,
                            map_result.normal,
                        );
                    } else {
                        let (x, y, z) = (out_block.x, out_block.y, out_block.z);
                        debug_assert!(map.is_solid(x, y, z));

                        let block_f = Vector3::make(x as f32 + 0.5, y as f32 + 0.5, z as f32 + 0.5);
                        let distance = horizontal_length(block_f - muzzle);

                        let mut color = map.get_color(x, y, z);
                        let mut health = (color >> 24) as i32;
                        health -= self.weapon.get_damage(HitType::Block, distance);
                        let mut destroy_block = false;
                        if health <= 0 && !block_destroyed {
                            health = 0;
                            block_destroyed = true;
                            destroy_block = true;
                        }
                        color = (color & 0x00ff_ffff) | ((health as u32) << 24);

                        if destroy_block && local {
                            world.emit_local_player_block_action(out_block, BlockActionType::Tool);
                        }

                        if map.is_solid(x, y, z) {
                            map.set(x, y, z, true, color, false);
                        }

                        world.mark_block_for_regeneration(out_block);
                        world.mark_block_dirty(out_block);

                        world.emit_bullet_hit_block(
                            map_result.hit_pos,
                            map_result.hit_block,
                            map_result.normal,
                        );
                    }
                }
            } else if let Some(index) = hit_player {
                if hit_player_distance < 128.0 {
                    final_hit_pos = muzzle + dir * hit_player_actual_distance;

                    let hit_type = match hit_part {
                        HitBodyPart::Head => HitType::Head,
                        HitBodyPart::Torso => HitType::Torso,
                        HitBodyPart::Limb1 | HitBodyPart::Limb2 => HitType::Legs,
                        HitBodyPart::Arms => HitType::Arms,
                        HitBodyPart::None => HitType::Torso,
                    };

                    world.emit_bullet_hit_player(
                        index as i32,
                        hit_type,
                        final_hit_pos,
                        self.player_id,
                    );
                }
            }

            world.emit_add_bullet_tracer(self.player_id, muzzle, final_hit_pos);
        }

        // AoS 0.75 recoil.
        let o = self.orientation;
        let rec = self.weapon.get_recoil();
        let mut up_limit = Vector3::dot(self.front_2d(), o);
        up_limit -= 0.03;

        // Vanilla's horizontal recoil is driven by a triangular wave
        // generator.
        let time = (world.get_time() * 1000.0) as i32;
        let tri_wave = if time % 1024 < 512 {
            (time % 512) as f32 - 255.5
        } else {
            255.5 - (time % 512) as f32
        };

        let mut horz_modifier = 1.0f32;
        let mut vert_modifier = 1.0f32;

        if (self.input.move_left
            || self.input.move_right
            || self.input.move_forward
            || self.input.move_backward)
            && !self.weap_input.secondary
        {
            horz_modifier *= 2.0;
            vert_modifier *= 2.0;
        }

        if self.airborne {
            horz_modifier *= 2.0;
            vert_modifier *= 2.0;
        } else if self.input.crouch {
            horz_modifier /= 2.0;
            vert_modifier /= 2.0;
        }

        horz_modifier *= (1.0 - o.z.powi(4)).sqrt();

        if local {
            let mut o = o;
            o = o + self.right() * rec.x * tri_wave * horz_modifier;
            o = o + self.up() * rec.y.min(up_limit.max(0.0)) * vert_modifier;
            o = o.normalize();
            self.set_orientation(o);
        }

        self.reloading_server_side = false;

        world.restore_map(map);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HitBodyPart {
    None,
    Head,
    Torso,
    Limb1,
    Limb2,
    Arms,
}

fn horizontal_length(v: Vector3) -> f32 {
    (v.x * v.x + v.y * v.y).sqrt()
}

impl Player {
    /// Convenience constructor used by the tests and by callers that do not
    /// have a world yet. The protocol version still comes from `world`.
    pub fn new_with_properties(
        properties: &GameProperties,
        player_id: i32,
        weapon_type: WeaponType,
        team_id: i32,
        position: Vector3,
        color: IntVector3,
    ) -> CoreResult<Self> {
        let mut weapon = Weapon::new(weapon_type, properties.protocol_version)?;
        weapon.reset();
        let orientation = if team_id != 0 {
            Vector3::make(-1.0, 0.0, 0.0)
        } else {
            Vector3::make(1.0, 0.0, 0.0)
        };
        Ok(Self {
            position,
            velocity: Vector3::zero(),
            orientation,
            eye: Vector3::zero(),
            input: PlayerInput::default(),
            weap_input: WeaponInput::default(),
            airborne: false,
            wade: false,
            tool: ToolType::Weapon,
            weapon_type,
            weapon,
            player_id,
            team_id,
            color,
            health: 100,
            grenades: 3,
            block_stocks: 50,
            block_color: IntVector3::make(111, 111, 111),
            move_distance: 0.0,
            move_steps: 0,
            last_jump: false,
            last_climb_time: -100.0,
            last_jump_time: -100.0,
            next_spade_time: 0.0,
            next_dig_time: 0.0,
            first_dig: false,
            next_grenade_time: 0.0,
            next_block_time: 0.0,
            holding_grenade: false,
            grenade_time: 0.0,
            block_cursor_active: false,
            block_cursor_dragging: false,
            block_cursor_pos: IntVector3::default(),
            block_cursor_drag_pos: IntVector3::default(),
            last_single_block_build_seq_done: false,
            last_reloading_time: 0.0,
            pending_place_block: false,
            pending_restock_block: false,
            can_pending: false,
            pending_place_block_pos: IntVector3::default(),
            reloading_server_side: false,
            respawn_time: 0.0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GameMap;
    use crate::game_properties::GameProperties;
    use crate::physics::WeaponType;
    use crate::world::World;

    fn world_with_map() -> World {
        let mut world = World::new(GameProperties::default());
        world.set_map(Some(GameMap::new()));
        world
    }

    fn make_player(world: &World, position: Vector3) -> Player {
        let mut player = Player::new(
            world,
            0,
            WeaponType::Rifle,
            0,
            position,
            IntVector3::make(255, 255, 255),
        )
        .unwrap();
        player.set_position(position);
        player
    }

    #[test]
    fn right_and_up_match_the_renderer_basis() {
        let world = world_with_map();
        let mut player = make_player(&world, Vector3::make(10.5, 10.5, 0.0));

        // Facing +X with Z up: right is -Y and up is +Z.
        player.set_orientation(Vector3::make(1.0, 0.0, 0.0));
        let right = player.right();
        let up = player.up();
        assert!(right.x.abs() < 1e-5 && (right.y + 1.0).abs() < 1e-5 && right.z.abs() < 1e-5);
        assert!(up.x.abs() < 1e-5 && up.y.abs() < 1e-5 && (up.z - 1.0).abs() < 1e-5);

        // Facing +Y: right is +X.
        player.set_orientation(Vector3::make(0.0, 1.0, 0.0));
        let right = player.right();
        assert!((right.x - 1.0).abs() < 1e-5 && right.y.abs() < 1e-5 && right.z.abs() < 1e-5);
    }

    #[test]
    fn strafing_left_moves_to_the_screen_left() {
        let world = world_with_map();
        let mut player = make_player(&world, Vector3::make(10.5, 10.5, 0.0));
        player.set_orientation(Vector3::make(1.0, 0.0, 0.0));
        // Facing +X, screen-left is +Y.
        assert!(player.left().y > 0.9);
        assert!(player.right().y < -0.9);
    }

    #[test]
    fn player_falls_to_the_ground_and_can_walk() {
        let mut world = world_with_map();
        let mut player = make_player(&world, Vector3::make(10.5, 10.5, 3.0));

        for _ in 0..120 {
            player.update(&mut world, 1.0 / 60.0).unwrap();
        }
        let rest = player.position();
        // The block at z = 0 occupies 0..1, so the feet rest at z = 1.
        assert!(rest.z < 2.0);
        assert!(rest.z > 1.0);

        player
            .set_input(
                &mut world,
                PlayerInput {
                    move_forward: true,
                    ..PlayerInput::default()
                },
            )
            .unwrap();
        for _ in 0..30 {
            player.update(&mut world, 1.0 / 60.0).unwrap();
        }
        assert!(player.position().x > 10.8);
        assert!(player.position().z < 2.0);
    }

    #[test]
    fn a_wall_stops_horizontal_movement() {
        let mut map = GameMap::new();
        // A raised platform inside the map, so the player's body is also
        // inside the 0..63 map range.
        for x in 8..=20 {
            for y in 8..=12 {
                map.set(x, y, 12, true, 0x64_00ff00, true);
            }
        }
        // A wall rising from the platform.
        for z in 12..=17 {
            map.set(13, 10, z, true, 0x64_00ff00, true);
        }
        let mut world = World::new(GameProperties::default());
        world.set_map(Some(map));

        let mut player = make_player(&world, Vector3::make(10.5, 10.5, 13.5));
        player
            .set_input(
                &mut world,
                PlayerInput {
                    move_forward: true,
                    ..PlayerInput::default()
                },
            )
            .unwrap();

        for _ in 0..240 {
            player.update(&mut world, 1.0 / 60.0).unwrap();
        }

        assert!(player.position().x < 13.0);
        assert!(player.velocity().x.abs() < 1.0e-6);
    }

    #[test]
    fn crouch_and_uncrouch_respect_the_ceiling() {
        let mut map = GameMap::new();
        // A platform to stand on and a block above the crouched head.
        for x in 9..=11 {
            for y in 9..=11 {
                map.set(x, y, 12, true, 0x64_00ff00, true);
            }
        }
        map.set(10, 10, 9, true, 0x64_00ff00, true);
        let mut world = World::new(GameProperties::default());
        world.set_map(Some(map));
        world.set_local_player_index(Some(0));

        let standing_z = 9.75; // feet on the z = 12 platform
        let mut player = make_player(&world, Vector3::make(10.5, 10.5, standing_z));

        // Crouching moves the position down by 0.9 (the C++ convention).
        player
            .set_input(
                &mut world,
                PlayerInput {
                    crouch: true,
                    ..PlayerInput::default()
                },
            )
            .unwrap();
        assert!(player.input().crouch);
        assert!((player.position().z - (standing_z + 0.9)).abs() < 1.0e-6);

        // There is no room to stand: the local player stays crouched.
        player
            .set_input(&mut world, PlayerInput::default())
            .unwrap();
        assert!(player.input().crouch);
        assert!((player.position().z - (standing_z + 0.9)).abs() < 1.0e-6);

        // Remove the obstacle and try again.
        world.map_mut().unwrap().set(10, 10, 9, false, 0, true);
        player
            .set_input(&mut world, PlayerInput::default())
            .unwrap();
        assert!(!player.input().crouch);
        assert!((player.position().z - standing_z).abs() < 1.0e-6);
    }

    #[test]
    fn uncrouch_is_allowed_while_airborne() {
        let mut map = GameMap::new();
        // Clear the slab at the test position so the "lower feet" branch of
        // TryUncrouch can succeed.
        map.set(10, 10, 0, false, 0, true);
        let mut world = World::new(GameProperties::default());
        world.set_map(Some(map));
        world.set_local_player_index(Some(0));

        let mut player = make_player(&world, Vector3::make(10.5, 10.5, -2.25));
        player.airborne = true;
        player.input.crouch = true;

        player
            .set_input(&mut world, PlayerInput::default())
            .unwrap();
        assert!(!player.input().crouch);
        // The first branch of TryUncrouch keeps the position.
        assert!((player.position().z + 2.25).abs() < 1.0e-6);
    }

    #[test]
    fn hit_boxes_follow_the_body() {
        let world = world_with_map();
        let player = make_player(&world, Vector3::make(10.5, 10.5, -2.25));
        let hb = player.get_hit_boxes();

        let torso_aabb = hb.torso.get_bounding_aabb();
        let torso_center = (torso_aabb.min + torso_aabb.max) * 0.5;
        assert!(hb.torso.contains_point(torso_center));

        let head_aabb = hb.head.get_bounding_aabb();
        let head_center = (head_aabb.min + head_aabb.max) * 0.5;
        assert!(hb.head.contains_point(head_center));

        // The head is above the torso (smaller z means higher in AoS).
        assert!(head_center.z < torso_center.z);

        // Crouching lowers the torso.
        let mut crouched = make_player(&world, Vector3::make(10.5, 10.5, -1.35));
        crouched.input.crouch = true;
        let crouched_aabb = crouched.get_hit_boxes().torso.get_bounding_aabb();
        assert!(crouched_aabb.max.z > torso_aabb.max.z);
    }

    #[test]
    fn firing_damages_the_block_and_consumes_ammo() {
        let mut world = world_with_map();
        world.set_local_player_index(Some(0));
        let mut player = make_player(&world, Vector3::make(30.5, 30.5, -2.25));
        // Look straight down at the ground layer.
        player.set_orientation(Vector3::make(0.0, 0.0, 1.0));

        assert_eq!(world.map().unwrap().get_color(30, 30, 0) >> 24, 100);

        player
            .set_weapon_input(
                &mut world,
                WeaponInput {
                    primary: true,
                    secondary: false,
                },
            )
            .unwrap();
        player.update(&mut world, 0.0).unwrap();

        assert_eq!(player.weapon().get_ammo(), 9);
        // A rifle does 50 block damage per hit.
        assert_eq!(world.map().unwrap().get_color(30, 30, 0) >> 24, 50);
    }

    #[test]
    fn grenade_is_cooked_and_thrown() {
        let mut world = world_with_map();
        world.set_local_player_index(Some(0));
        let mut player = make_player(&world, Vector3::make(10.5, 10.5, -2.25));
        player.set_tool(&mut world, ToolType::Grenade).unwrap();
        assert_eq!(player.tool(), ToolType::Grenade);

        // Pull the pin.
        player
            .set_weapon_input(
                &mut world,
                WeaponInput {
                    primary: true,
                    secondary: false,
                },
            )
            .unwrap();
        assert!(player.is_cooking_grenade());

        // The pin cannot be released during the first 0.15 seconds.
        player
            .set_weapon_input(&mut world, WeaponInput::default())
            .unwrap();
        assert!(player.is_cooking_grenade());

        // Wait, then release: the grenade is thrown with the remaining fuse.
        world.advance(0.2).unwrap();
        player
            .set_weapon_input(&mut world, WeaponInput::default())
            .unwrap();
        assert!(!player.is_cooking_grenade());
        assert_eq!(player.num_grenades(), 2);
        assert_eq!(world.grenades().len(), 1);
        let fuse = world.grenades()[0].fuse();
        assert!((fuse - 2.8).abs() < 1.0e-5);

        // It explodes when the fuse runs out.
        world.advance(2.7).unwrap();
        assert_eq!(world.grenades().len(), 1);
        world.advance(0.2).unwrap();
        assert!(world.grenades().is_empty());
    }

    #[test]
    fn jump_and_wade_flags() {
        let mut world = world_with_map();
        let mut player = make_player(&world, Vector3::make(10.5, 10.5, 3.0));
        // Land first.
        for _ in 0..120 {
            player.update(&mut world, 1.0 / 60.0).unwrap();
        }
        assert!(player.is_on_ground_or_wade());

        player
            .set_input(
                &mut world,
                PlayerInput {
                    jump: true,
                    ..PlayerInput::default()
                },
            )
            .unwrap();
        player.update(&mut world, 1.0 / 60.0).unwrap();
        assert!(player.velocity().z > 0.0);

        // Wading is reported when the origin reaches the water level.
        let mut wader = make_player(&world, Vector3::make(10.5, 10.5, 61.0));
        wader.set_orientation(Vector3::make(1.0, 0.0, 0.0));
        assert!(wader.get_wade());
    }

    #[test]
    fn block_placement_emits_a_create_action() {
        use std::cell::RefCell;
        use std::rc::Rc;

        struct RecordingListener {
            actions: Rc<RefCell<Vec<(IntVector3, BlockActionType)>>>,
        }
        impl crate::listener::WorldListener for RecordingListener {
            fn local_player_block_action(&mut self, position: IntVector3, action: BlockActionType) {
                self.actions.borrow_mut().push((position, action));
            }
        }

        let mut map = GameMap::new();
        for x in 8..=20 {
            for y in 8..=12 {
                map.set(x, y, 12, true, 0x64_00ff00, true);
            }
        }
        // The block the cursor can be placed against.
        map.set(12, 10, 9, true, 0x64_00ff00, true);

        let mut world = World::new(GameProperties::default());
        world.set_map(Some(map));
        world.set_local_player_index(Some(0));

        let actions = Rc::new(RefCell::new(Vec::new()));
        world.set_listener(Some(Box::new(RecordingListener {
            actions: actions.clone(),
        })));

        let mut player = make_player(&world, Vector3::make(10.5, 10.5, 9.75));
        player.set_orientation(Vector3::make(1.0, 0.0, 0.0));
        player.set_tool(&mut world, ToolType::Block).unwrap();

        // Let Update compute the block cursor.
        player.update(&mut world, 0.0).unwrap();
        assert!(player.is_block_cursor_active());

        player
            .set_weapon_input(
                &mut world,
                WeaponInput {
                    primary: true,
                    secondary: false,
                },
            )
            .unwrap();

        let actions = actions.borrow();
        assert_eq!(actions.len(), 1);
        assert_eq!(
            actions[0],
            (IntVector3::make(11, 10, 9), BlockActionType::Create)
        );
    }

    #[test]
    fn tool_delays_match_the_original() {
        let world = world_with_map();
        let mut player = make_player(&world, Vector3::zero());
        assert!((player.get_tool_primary_delay() - 0.5).abs() < 1.0e-6); // rifle
        player.tool = ToolType::Spade;
        assert!((player.get_tool_primary_delay() - 0.2).abs() < 1.0e-6);
        assert_eq!(player.get_tool_secondary_delay().unwrap(), 1.0);
        player.tool = ToolType::Block;
        assert_eq!(player.get_tool_primary_delay(), 0.5);
        assert_eq!(player.get_tool_secondary_delay().unwrap(), 0.5);
        player.tool = ToolType::Weapon;
        assert!(player.get_tool_secondary_delay().is_err());
    }
}
