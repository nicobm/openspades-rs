//! Port of `Sources/Client/IWorldListener.h`.
//!
//! The original listener receives C++ references. The Rust world owns the
//! players and grenades, so keeping those references alive across a callback
//! would make the borrow checker reject otherwise valid simulation code. The
//! trait therefore passes player identifiers and value copies; a listener can
//! query the world again after the callback returns.
//!
//! `IBulletHitScanState` is part of the original interface for the hit-test
//! debugger. The debugger itself is not ported (it writes debug images), so
//! the state cell is intentionally omitted.

use osp_core::math::{IntVector3, Vector3};

use crate::Grenade;
use crate::physics::{BlockActionType, HitType, HurtType, KillType};

/// Why a block could not be placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BuildFailureReason {
    InsufficientBlocks,
    InvalidPosition,
}

/// Events raised by [`crate::World`], [`crate::Player`], [`crate::Weapon`] and
/// [`crate::Grenade`].
///
/// Every method has a no-op default so a test or a client can implement only
/// the events it cares about.
pub trait WorldListener {
    fn player_object_set(&mut self, _player_id: i32) {}
    fn player_made_footstep(&mut self, _player_id: i32) {}
    fn player_jumped(&mut self, _player_id: i32) {}
    fn player_landed(&mut self, _player_id: i32, _hurt: bool) {}
    fn player_fired_weapon(&mut self, _player_id: i32) {}
    fn player_dry_fired_weapon(&mut self, _player_id: i32) {}
    fn player_reloading_weapon(&mut self, _player_id: i32) {}
    fn player_reloaded_weapon(&mut self, _player_id: i32) {}
    fn player_changed_tool(&mut self, _player_id: i32) {}
    /// `grenade` is `Some` only when the local player threw it; remote
    /// grenades are created from a server packet.
    fn player_threw_grenade(&mut self, _player_id: i32, _grenade: Option<&Grenade>) {}
    fn player_missed_spade(&mut self, _player_id: i32) {}
    fn player_hit_block_with_spade(
        &mut self,
        _player_id: i32,
        _hit_pos: Vector3,
        _block_pos: IntVector3,
        _normal: IntVector3,
    ) {
    }
    fn player_killed_player(&mut self, _killer_id: i32, _victim_id: i32, _kill_type: KillType) {}
    fn player_restocked(&mut self, _player_id: i32) {}

    /// A bullet, pellet or spade hit a player.
    ///
    /// `hit_type` is never [`HitType::Block`].
    fn bullet_hit_player(
        &mut self,
        _hurt_player_id: i32,
        _hit_type: HitType,
        _hit_pos: Vector3,
        _by_player_id: i32,
    ) {
    }
    fn bullet_hit_block(&mut self, _hit_pos: Vector3, _block_pos: IntVector3, _normal: IntVector3) {
    }
    fn add_bullet_tracer(&mut self, _player_id: i32, _muzzle_pos: Vector3, _hit_pos: Vector3) {}

    fn grenade_exploded(&mut self, _grenade: &Grenade) {}
    fn grenade_bounced(&mut self, _grenade: &Grenade) {}
    fn grenade_dropped_into_water(&mut self, _grenade: &Grenade) {}

    fn blocks_fell(&mut self, _blocks: Vec<IntVector3>) {}

    fn local_player_pulled_grenade_pin(&mut self) {}
    fn local_player_block_action(&mut self, _position: IntVector3, _action: BlockActionType) {}
    fn local_player_created_line_block(&mut self, _start: IntVector3, _end: IntVector3) {}
    fn local_player_hurt(&mut self, _hurt_type: HurtType, _source_given: bool, _source: Vector3) {}
    fn local_player_build_error(&mut self, _reason: BuildFailureReason) {}
}
