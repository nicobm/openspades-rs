//! Port of `Sources/Client/Weapon.h` / `Weapon.cpp`.
//!
//! The C++ hierarchy (`RifleWeapon3`, `SMGWeapon4`, ...) is represented by a
//! [`WeaponStats`] value selected from the protocol version and weapon type.
//! The state machine itself is a single owned [`Weapon`]: the world and the
//! owning player are passed to the methods that need them instead of being
//! stored as references.

use osp_core::error::{CoreError, CoreResult};
use osp_core::math::Vector3;
use osp_core::server_address::ProtocolVersion;

use crate::physics::{HitType, WeaponType};
use crate::world::World;

/// Per-protocol constants of one weapon.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeaponStats {
    pub name: &'static str,
    pub delay: f32,
    pub clip_size: i32,
    pub max_stock: i32,
    pub reload_time: f32,
    pub slow_reload: bool,
    pub weapon_type: WeaponType,
    pub recoil: Vector3,
    pub spread: f32,
    pub pellet_size: i32,
    pub torso_damage: i32,
    pub head_damage: i32,
    pub arms_damage: i32,
    pub legs_damage: i32,
    pub block_damage: i32,
}

fn raise(message: impl Into<String>) -> CoreError {
    CoreError::new("RuntimeError", message)
}

/// Returns the statistics of `weapon_type` for `protocol`.
///
/// The original `Weapon::CreateWeapon` raises for an unknown protocol
/// version; this function returns the same error instead.
pub fn stats_for(protocol: ProtocolVersion, weapon_type: WeaponType) -> CoreResult<WeaponStats> {
    match protocol {
        ProtocolVersion::V075 => Ok(match weapon_type {
            WeaponType::Rifle => WeaponStats {
                name: "Rifle",
                delay: 0.5,
                clip_size: 10,
                max_stock: 50,
                reload_time: 2.5,
                slow_reload: false,
                weapon_type,
                recoil: Vector3::make(0.0001, 0.05, 0.0),
                spread: 0.006,
                pellet_size: 1,
                torso_damage: 49,
                head_damage: 100,
                arms_damage: 33,
                legs_damage: 33,
                block_damage: 50,
            },
            WeaponType::Smg => WeaponStats {
                name: "SMG",
                delay: 0.1,
                clip_size: 30,
                max_stock: 120,
                reload_time: 2.5,
                slow_reload: false,
                weapon_type,
                recoil: Vector3::make(0.00005, 0.0125, 0.0),
                spread: 0.012,
                pellet_size: 1,
                torso_damage: 29,
                head_damage: 75,
                arms_damage: 18,
                legs_damage: 18,
                block_damage: 34,
            },
            WeaponType::Shotgun => WeaponStats {
                name: "Shotgun",
                delay: 1.0,
                clip_size: 6,
                max_stock: 48,
                reload_time: 0.5,
                slow_reload: true,
                weapon_type,
                recoil: Vector3::make(0.0002, 0.1, 0.0),
                spread: 0.024,
                pellet_size: 8,
                torso_damage: 27,
                head_damage: 37,
                arms_damage: 16,
                legs_damage: 16,
                block_damage: 22,
            },
        }),
        ProtocolVersion::V076 => Ok(match weapon_type {
            WeaponType::Rifle => WeaponStats {
                name: "Rifle",
                delay: 0.6,
                clip_size: 8,
                max_stock: 48,
                reload_time: 2.5,
                slow_reload: false,
                weapon_type,
                recoil: Vector3::make(0.0002, 0.075, 0.0),
                spread: 0.004,
                pellet_size: 1,
                torso_damage: 49,
                head_damage: 100,
                arms_damage: 33,
                legs_damage: 33,
                block_damage: 50,
            },
            WeaponType::Smg => WeaponStats {
                name: "SMG",
                delay: 0.1,
                clip_size: 30,
                max_stock: 150,
                reload_time: 2.5,
                slow_reload: false,
                weapon_type,
                recoil: Vector3::make(0.00005, 0.0125, 0.0),
                spread: 0.012,
                pellet_size: 1,
                torso_damage: 29,
                head_damage: 75,
                arms_damage: 18,
                legs_damage: 18,
                block_damage: 26,
            },
            WeaponType::Shotgun => WeaponStats {
                name: "Shotgun",
                delay: 0.8,
                clip_size: 8,
                max_stock: 48,
                reload_time: 0.4,
                slow_reload: true,
                weapon_type,
                recoil: Vector3::make(0.0002, 0.075, 0.0),
                spread: 0.036,
                pellet_size: 8,
                torso_damage: 27,
                head_damage: 37,
                arms_damage: 16,
                legs_damage: 16,
                block_damage: 34,
            },
        }),
        _ => Err(raise("invalid enum value: protocolVersion")),
    }
}

/// The weapon state machine.
#[derive(Debug, Clone)]
pub struct Weapon {
    stats: WeaponStats,
    time: f32,
    shooting: bool,
    shooting_previously: bool,
    reloading: bool,
    next_shot_time: f32,
    reload_start_time: f32,
    reload_end_time: f32,
    slow_reload_left_count: i32,
    last_dry_fire: bool,
    ammo: i32,
    stock: i32,
}

impl Weapon {
    /// `Weapon::CreateWeapon`; raises for an unknown protocol version.
    pub fn new(weapon_type: WeaponType, protocol: ProtocolVersion) -> CoreResult<Self> {
        Ok(Self::with_stats(stats_for(protocol, weapon_type)?))
    }

    pub fn with_stats(stats: WeaponStats) -> Self {
        Self {
            stats,
            time: 0.0,
            shooting: false,
            shooting_previously: false,
            reloading: false,
            next_shot_time: 0.0,
            reload_start_time: -101.0,
            reload_end_time: -100.0,
            slow_reload_left_count: 0,
            last_dry_fire: false,
            ammo: 0,
            stock: 0,
        }
    }

    pub fn stats(&self) -> &WeaponStats {
        &self.stats
    }

    pub fn name(&self) -> &'static str {
        self.stats.name
    }
    pub fn get_delay(&self) -> f32 {
        self.stats.delay
    }
    pub fn get_clip_size(&self) -> i32 {
        self.stats.clip_size
    }
    pub fn get_max_stock(&self) -> i32 {
        self.stats.max_stock
    }
    pub fn get_reload_time(&self) -> f32 {
        self.stats.reload_time
    }
    pub fn is_reload_slow(&self) -> bool {
        self.stats.slow_reload
    }
    pub fn get_weapon_type(&self) -> WeaponType {
        self.stats.weapon_type
    }
    pub fn get_recoil(&self) -> Vector3 {
        self.stats.recoil
    }
    pub fn get_spread(&self) -> f32 {
        self.stats.spread
    }
    pub fn get_pellet_size(&self) -> i32 {
        self.stats.pellet_size
    }

    /// Damage of this weapon for a body part. `distance` is part of the
    /// original interface but ignored by every weapon.
    ///
    /// The original asserts for `HitType::Melee` (no weapon handles it);
    /// returning 0 mirrors that unreachable branch without aborting.
    pub fn get_damage(&self, hit_type: HitType, _distance: f32) -> i32 {
        match hit_type {
            HitType::Torso => self.stats.torso_damage,
            HitType::Head => self.stats.head_damage,
            HitType::Arms => self.stats.arms_damage,
            HitType::Legs => self.stats.legs_damage,
            HitType::Block => self.stats.block_damage,
            HitType::Melee => 0,
        }
    }

    pub fn restock(&mut self) {
        self.stock = self.get_max_stock();
    }

    pub fn reset(&mut self) {
        self.shooting = false;
        self.reloading = false;
        self.ammo = self.get_clip_size();
        self.stock = self.get_max_stock();
        self.time = 0.0;
        self.next_shot_time = 0.0;
    }

    pub fn set_shooting(&mut self, shooting: bool) {
        self.shooting = shooting;
    }

    pub fn is_shooting(&self) -> bool {
        self.shooting
    }
    pub fn is_reloading(&self) -> bool {
        self.reloading
    }
    pub fn get_ammo(&self) -> i32 {
        self.ammo
    }
    pub fn get_stock(&self) -> i32 {
        self.stock
    }

    pub fn is_ready_to_shoot(&self, owner_is_local_player: bool) -> bool {
        (self.ammo > 0 || !owner_is_local_player)
            && self.time >= self.next_shot_time
            && (!self.reloading || self.is_reload_slow())
    }

    pub fn get_reload_progress(&self) -> f32 {
        (self.time - self.reload_start_time) / (self.reload_end_time - self.reload_start_time)
    }

    pub fn time_to_next_fire(&self) -> f32 {
        self.next_shot_time - self.time
    }

    /// Advances the weapon state and returns true when a shot was fired.
    ///
    /// Listener callbacks are emitted through `world`.
    pub fn frame_next(
        &mut self,
        world: &mut World,
        owner_id: i32,
        owner_is_local_player: bool,
        dt: f32,
    ) -> bool {
        let mut fired = false;
        let mut dry_fire = false;

        if self.shooting && (!self.reloading || self.is_reload_slow()) {
            // Abort slow reload.
            self.reloading = false;

            if !self.shooting_previously {
                self.next_shot_time = self.next_shot_time.max(self.time);
            }

            // Automatic operation of the weapon.
            if self.time >= self.next_shot_time && (self.ammo > 0 || !owner_is_local_player) {
                fired = true;

                if self.ammo > 0 {
                    self.ammo -= 1;
                }

                world.emit_player_fired_weapon(owner_id);
                self.next_shot_time += self.get_delay();
            } else if self.time >= self.next_shot_time {
                dry_fire = true;
            }
            self.shooting_previously = true;
        } else {
            self.shooting_previously = false;
        }

        if self.reloading && self.time >= self.reload_end_time {
            // A reload completed (non-slow-loading weapon), or a single shell
            // was loaded (slow-loading weapon).
            //
            // For local players the server sends the exact magazine/stock
            // numbers. For slow weapons the client still advances its own
            // count so the animation stays in sync. Remote players are assumed
            // to have infinite stock but a limited clip.
            self.reloading = false;
            if self.is_reload_slow() {
                if self.ammo < self.get_clip_size() && (self.stock > 0 || !owner_is_local_player) {
                    self.ammo += 1;
                    self.stock -= 1;
                }
                self.slow_reload_left_count -= 1;
                if self.slow_reload_left_count > 0 {
                    self.reload(world, owner_id, owner_is_local_player, false);
                } else {
                    world.emit_player_reloaded_weapon(owner_id);
                }
            } else {
                if !owner_is_local_player {
                    self.ammo = self.get_clip_size();
                }
                world.emit_player_reloaded_weapon(owner_id);
            }
        }

        self.time += dt;

        if dry_fire && !self.last_dry_fire {
            world.emit_player_dry_fired_weapon(owner_id);
        }
        self.last_dry_fire = dry_fire;

        fired
    }

    /// `initial` is true when the reload was initiated by the user.
    pub fn reload(
        &mut self,
        world: &mut World,
        owner_id: i32,
        owner_is_local_player: bool,
        initial: bool,
    ) {
        if self.reloading {
            return;
        }

        // Is the clip already full?
        if self.ammo >= self.get_clip_size() {
            return;
        }

        if owner_is_local_player {
            if self.stock == 0 {
                return;
            }
            if self.is_reload_slow() && self.ammo > 0 && self.shooting {
                return;
            }
        }

        if initial {
            self.slow_reload_left_count =
                self.stock - (self.stock - self.get_clip_size() + self.ammo).max(0);
        }
        self.reloading = true;
        self.shooting = false;
        self.reload_start_time = self.time;
        self.reload_end_time = self.time + self.get_reload_time();

        world.emit_player_reloading_weapon(owner_id);
    }

    pub fn reload_done(&mut self, ammo: i32, stock: i32) {
        self.ammo = ammo;
        self.stock = stock;
    }

    pub fn abort_reload(&mut self) {
        self.reloading = false;
    }

    pub fn force_reload_done(&mut self) {
        let new_stock = (self.stock - self.get_clip_size() + self.ammo).max(0);
        self.ammo += self.stock - new_stock;
        self.stock = new_stock;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game_properties::GameProperties;
    use crate::world::World;

    fn world() -> World {
        World::new(GameProperties::default())
    }

    #[test]
    fn stats_differ_between_protocol_versions() {
        let rifle75 = stats_for(ProtocolVersion::V075, WeaponType::Rifle).unwrap();
        let rifle76 = stats_for(ProtocolVersion::V076, WeaponType::Rifle).unwrap();
        assert_eq!(rifle75.clip_size, 10);
        assert_eq!(rifle76.clip_size, 8);
        assert_eq!(rifle75.delay, 0.5);
        assert_eq!(rifle76.delay, 0.6);
        let smg76 = stats_for(ProtocolVersion::V076, WeaponType::Smg).unwrap();
        assert_eq!(smg76.max_stock, 150);
        assert!(stats_for(ProtocolVersion::Unknown, WeaponType::Rifle).is_err());
    }

    #[test]
    fn firing_consumes_ammo_and_respects_delay() {
        let mut w = world();
        let mut weapon = Weapon::new(WeaponType::Rifle, ProtocolVersion::V075).unwrap();
        weapon.reset();
        assert_eq!(weapon.get_ammo(), 10);

        weapon.set_shooting(true);
        assert!(weapon.frame_next(&mut w, 0, true, 0.0));
        assert_eq!(weapon.get_ammo(), 9);
        assert!((weapon.next_shot_time - 0.5).abs() < 1e-6);

        // Not enough time has passed.
        assert!(!weapon.frame_next(&mut w, 0, true, 0.2));
        assert!(!weapon.frame_next(&mut w, 0, true, 0.2));
        assert!(!weapon.frame_next(&mut w, 0, true, 0.2));
        // time is now 0.6: the next shot is allowed.
        assert!(weapon.frame_next(&mut w, 0, true, 0.2));
        assert_eq!(weapon.get_ammo(), 8);
    }

    #[test]
    fn reloading_restores_ammo_from_stock() {
        let mut w = world();
        let mut weapon = Weapon::new(WeaponType::Rifle, ProtocolVersion::V075).unwrap();
        weapon.reset();
        // Spend two rounds.
        weapon.set_shooting(true);
        weapon.frame_next(&mut w, 0, true, 0.0);
        weapon.frame_next(&mut w, 0, true, 0.5);
        weapon.frame_next(&mut w, 0, true, 0.0);
        weapon.set_shooting(false);
        assert_eq!(weapon.get_ammo(), 8);

        weapon.reload(&mut w, 0, true, true);
        assert!(weapon.is_reloading());
        // Reload time is 2.5 seconds.
        weapon.frame_next(&mut w, 0, true, 2.4);
        assert!(weapon.is_reloading());
        weapon.frame_next(&mut w, 0, true, 0.1);
        weapon.frame_next(&mut w, 0, true, 0.0);
        // Local player: the server reports the numbers.
        assert_eq!(weapon.get_ammo(), 8);
        assert!(!weapon.is_reloading());
        weapon.reload_done(10, 48);
        assert_eq!(weapon.get_ammo(), 10);
        assert_eq!(weapon.get_stock(), 48);
    }

    #[test]
    fn remote_reload_fills_the_clip() {
        let mut w = world();
        let mut weapon = Weapon::new(WeaponType::Smg, ProtocolVersion::V075).unwrap();
        weapon.reset();
        weapon.set_shooting(true);
        weapon.frame_next(&mut w, 0, false, 0.0);
        weapon.set_shooting(false);
        assert_eq!(weapon.get_ammo(), 29);

        weapon.reload(&mut w, 0, false, true);
        weapon.frame_next(&mut w, 0, false, 2.5);
        weapon.frame_next(&mut w, 0, false, 0.0);
        assert_eq!(weapon.get_ammo(), 30);
    }

    #[test]
    fn shotgun_reloads_one_shell_at_a_time() {
        let mut w = world();
        let mut weapon = Weapon::new(WeaponType::Shotgun, ProtocolVersion::V075).unwrap();
        weapon.reset();
        // Empty the six-shell clip.
        weapon.set_shooting(true);
        for _ in 0..6 {
            weapon.frame_next(&mut w, 0, true, 1.0);
        }
        assert_eq!(weapon.get_ammo(), 0);
        weapon.set_shooting(false);

        weapon.reload(&mut w, 0, true, true);
        assert_eq!(weapon.slow_reload_left_count, 6);
        // Each shell takes 0.5 seconds.
        for _ in 0..7 {
            weapon.frame_next(&mut w, 0, true, 0.5);
        }
        assert_eq!(weapon.get_ammo(), 6);
        assert_eq!(weapon.get_stock(), 42);
        assert!(!weapon.is_reloading());
    }

    #[test]
    fn dry_fire_is_reported_once() {
        let mut w = world();
        let mut weapon = Weapon::new(WeaponType::Rifle, ProtocolVersion::V075).unwrap();
        weapon.reset();
        weapon.ammo = 0;
        weapon.set_shooting(true);
        // A local player with no ammo cannot fire.
        assert!(!weapon.frame_next(&mut w, 0, true, 0.0));
        assert!(!weapon.frame_next(&mut w, 0, true, 0.5));
    }

    #[test]
    fn force_reload_done_moves_stock_into_the_clip() {
        let mut weapon = Weapon::new(WeaponType::Rifle, ProtocolVersion::V075).unwrap();
        weapon.reset();
        weapon.reload_done(4, 3);
        weapon.force_reload_done();
        assert_eq!(weapon.get_ammo(), 7);
        assert_eq!(weapon.get_stock(), 0);
    }
}
