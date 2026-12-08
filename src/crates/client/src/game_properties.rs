//! Port of `Sources/Client/GameProperties.h`.
//!
//! Only the properties that affect the client-side simulation are kept.
//! `HandleServerMessage` belongs to the networking layer and is not part of
//! this unit.

use osp_core::server_address::ProtocolVersion;

/// Properties that affect gameplay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameProperties {
    /// Protocol version that selects weapon statistics.
    pub protocol_version: ProtocolVersion,
    /// The server does not reliably expose its properties and they must be
    /// guessed from loose server information.
    ///
    /// Reserved for a future extension; the simulation keeps the flag.
    pub use_heuristics: bool,
    pub clear_corpse_on_respawn: bool,
    /// Raises the player slot limit to 128.
    pub many_players: bool,
}

impl GameProperties {
    /// Creates properties for the given protocol with the same defaults as the
    /// original constructor.
    pub fn new(protocol_version: ProtocolVersion) -> Self {
        Self {
            protocol_version,
            use_heuristics: true,
            clear_corpse_on_respawn: false,
            many_players: false,
        }
    }

    pub fn max_num_player_slots(&self) -> usize {
        if self.many_players { 128 } else { 32 }
    }
}

impl Default for GameProperties {
    fn default() -> Self {
        Self::new(ProtocolVersion::V075)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults() {
        let p = GameProperties::new(ProtocolVersion::V076);
        assert_eq!(p.protocol_version, ProtocolVersion::V076);
        assert!(p.use_heuristics);
        assert!(!p.clear_corpse_on_respawn);
        assert_eq!(p.max_num_player_slots(), 32);
    }
}
