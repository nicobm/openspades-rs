//! Port of `Sources/Client/PhysicsConstants.h`.
//!
//! Constant values and enumerations shared by the client-side simulation.

/// Downward speed above which the player is considered to be falling fast
/// enough to slow down horizontally on landing.
pub const FALL_SLOW_DOWN: f32 = 0.24;
/// Downward speed above which landing hurts.
pub const FALL_DAMAGE_VELOCITY: f32 = 0.58;
/// Scalar applied when converting fall speed to damage.
pub const FALL_DAMAGE_SCALAR: i32 = 4096;
/// Maximum distance at which the spade can dig.
pub const MINERANGE: i32 = 3;
pub const SCPITCH: i32 = 128;
pub const MAXSCANDIST: i32 = 128;
pub const MAXSCANSQ: i32 = MAXSCANDIST * MAXSCANDIST;
/// Speed above which a grenade bounce makes a sound.
pub const BOUNCE_SOUND_THRESHOLD: f32 = 0.1;
/// Territory-control capture rate per second while inside the capture
/// distance.
pub const TC_CAPTURE_RATE: f32 = 0.05;
/// Territory-control capture distance.
pub const TC_CAPTURE_DISTANCE: f32 = 16.0;

// The server is actually the authority for melee distance; the value below
// matches the vanilla client approximation.
pub const MELEE_DISTANCE_F: f32 = 3.0;
pub const MELEE_DISTANCE: i32 = 3;
pub const MAX_BLOCK_DISTANCE: i32 = 6;
pub const MAX_DIG_DISTANCE: i32 = 6;

/// Weapon class. The concrete statistics depend on the protocol version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum WeaponType {
    Rifle = 0,
    Smg = 1,
    Shotgun = 2,
}

/// Action reported to the server when the local player interacts with the
/// map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum BlockActionType {
    Create = 0,
    /// Gun and spade.
    Tool = 1,
    Dig = 2,
    Grenade = 3,
}

/// Hit packet / weapon damage query body part.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum HitType {
    Torso = 0,
    Head = 1,
    Arms = 2,
    Legs = 3,
    /// Used for block damage queries.
    Block = 4,
    Melee = 5,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum HurtType {
    Fall = 0,
    Weapon = 1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum KillType {
    Weapon = 0,
    Headshot = 1,
    Melee = 2,
    Grenade = 3,
    Fall = 4,
    TeamChange = 5,
    ClassChange = 6,
}

/// Flags used by the weapon ray cast to describe which body parts were hit.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HitTag(pub u8);

impl HitTag {
    pub const NONE: Self = Self(0);
    pub const HEAD: Self = Self(1);
    pub const TORSO: Self = Self(2);
    pub const LEGS: Self = Self(4);
    pub const ARMS: Self = Self(8);
}

impl std::ops::BitOr for HitTag {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl std::ops::BitOrAssign for HitTag {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_match_the_original() {
        assert_eq!(FALL_DAMAGE_SCALAR, 4096);
        assert_eq!(MAXSCANSQ, 128 * 128);
        assert_eq!(HitTag::HEAD.0 | HitTag::TORSO.0, 3);
        let mut tag = HitTag::NONE;
        tag |= HitTag::ARMS;
        assert_eq!(tag, HitTag::ARMS);
    }
}
