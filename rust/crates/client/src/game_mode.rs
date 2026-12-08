//! Port of `Sources/Client/IGameMode.h`.
//!
//! The concrete game modes (CTF/TC) are separate units; this module only
//! provides the interface the world stores.

/// The game mode selector carried by every `IGameMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum GameModeType {
    Ctf = 0,
    Tc = 1,
}

impl GameModeType {
    /// The C++ name of this mode (`IGameMode::m_CTF`, `IGameMode::m_TC`).
    pub fn name(self) -> &'static str {
        match self {
            Self::Ctf => "CTF",
            Self::Tc => "TC",
        }
    }
}

/// The object stored inside [`crate::World`] that describes the active game
/// mode.
pub trait GameMode {
    fn mode_type(&self) -> GameModeType;
    /// Allows the network layer to update the concrete mode state without
    /// changing the `World` storage type.
    fn as_any(&self) -> &dyn std::any::Any;
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any;
}

/// One CTF team's score and intel state (`CTFGameMode::Team`).
#[derive(Debug, Clone, Copy, Default)]
pub struct CtfTeam {
    pub score: u32,
    pub has_intel: bool,
    pub carrier: u32,
    pub flag_pos: osp_core::math::Vector3,
    pub base_pos: osp_core::math::Vector3,
}

/// Port of `Sources/Client/CTFGameMode.*`.
#[derive(Debug, Clone)]
pub struct CtfGameMode {
    pub capture_limit: i32,
    teams: [CtfTeam; 2],
}

impl Default for CtfGameMode {
    fn default() -> Self {
        Self::new()
    }
}

impl CtfGameMode {
    pub fn new() -> Self {
        Self {
            capture_limit: 0,
            teams: [CtfTeam::default(); 2],
        }
    }

    pub fn team(&self, index: usize) -> &CtfTeam {
        assert!(index < 2);
        &self.teams[index]
    }

    pub fn team_mut(&mut self, index: usize) -> &mut CtfTeam {
        assert!(index < 2);
        &mut self.teams[index]
    }

    pub fn set_capture_limit(&mut self, limit: i32) {
        self.capture_limit = limit;
    }

    pub fn player_has_intel(&self, player: &crate::Player) -> bool {
        if player.is_spectator() {
            return false;
        }
        let team = &self.teams[player.team_id() as usize];
        team.has_intel && team.carrier == player.id() as u32
    }

    /// Vanilla behavior on a winning `IntelCapture`.
    pub fn reset_team_score_and_intel_holding_status(&mut self) {
        for team in &mut self.teams {
            team.score = 0;
            team.has_intel = false;
        }
    }
}

impl GameMode for CtfGameMode {
    fn mode_type(&self) -> GameModeType {
        GameModeType::Ctf
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// A Territory Control capture point (`TCGameMode::Territory`).
#[derive(Debug, Clone, Copy)]
pub struct TcTerritory {
    pub pos: osp_core::math::Vector3,
    /// Team that owns this territory, or 2 when neutral.
    pub owner_team_id: i32,
    /// Team trying to capture it, or -1.
    pub capturing_team_id: i32,
    pub progress_base_pos: f32,
    pub progress_rate: f32,
    pub progress_start_time: f32,
}

impl Default for TcTerritory {
    fn default() -> Self {
        Self {
            pos: osp_core::math::Vector3::zero(),
            owner_team_id: 0,
            capturing_team_id: -1,
            progress_base_pos: 0.0,
            progress_rate: 0.0,
            progress_start_time: 0.0,
        }
    }
}

impl TcTerritory {
    /// 0 = `owner_team_id` is capturing, 1 = the other team has captured it.
    pub fn get_progress(&self, world_time: f32) -> f32 {
        let dt = world_time - self.progress_start_time;
        let progress = self.progress_base_pos + self.progress_rate * dt;
        progress.clamp(0.0, 1.0)
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct TcTeam;

/// Port of `Sources/Client/TCGameMode.*`.
#[derive(Debug, Clone)]
pub struct TcGameMode {
    pub capture_limit: i32,
    teams: [TcTeam; 2],
    territories: Vec<TcTerritory>,
}

impl Default for TcGameMode {
    fn default() -> Self {
        Self::new()
    }
}

impl TcGameMode {
    pub fn new() -> Self {
        Self {
            capture_limit: 0,
            teams: [TcTeam; 2],
            territories: Vec::new(),
        }
    }

    pub fn team(&self, index: usize) -> &TcTeam {
        assert!(index < 2);
        &self.teams[index]
    }

    pub fn num_territories(&self) -> usize {
        self.territories.len()
    }

    pub fn territory(&self, index: usize) -> Option<&TcTerritory> {
        self.territories.get(index)
    }

    pub fn territory_mut(&mut self, index: usize) -> Option<&mut TcTerritory> {
        self.territories.get_mut(index)
    }

    pub fn add_territory(&mut self, territory: TcTerritory) {
        self.territories.push(territory);
    }
}

impl GameMode for TcGameMode {
    fn mode_type(&self) -> GameModeType {
        GameModeType::Tc
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// A game mode that only carries its type, useful for tests and as a stand-in
/// until the concrete CTF/TC units exist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BasicGameMode {
    mode_type: GameModeType,
}

impl BasicGameMode {
    pub fn new(mode_type: GameModeType) -> Self {
        Self { mode_type }
    }
}

impl GameMode for BasicGameMode {
    fn mode_type(&self) -> GameModeType {
        self.mode_type
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_mode_reports_its_type() {
        let mode = BasicGameMode::new(GameModeType::Tc);
        assert_eq!(mode.mode_type(), GameModeType::Tc);
        assert_eq!(GameModeType::Ctf.name(), "CTF");
    }

    #[test]
    fn ctf_intel_carrier_and_reset() {
        use crate::{GameProperties, Player, WeaponType};
        use osp_core::math::{IntVector3, Vector3};
        use osp_core::server_address::ProtocolVersion;

        let world = crate::World::new(GameProperties::new(ProtocolVersion::V075));
        let player = Player::new(
            &world,
            3,
            WeaponType::Rifle,
            0,
            Vector3::zero(),
            IntVector3::make(0, 0, 0),
        )
        .unwrap();

        let mut mode = CtfGameMode::new();
        assert!(!mode.player_has_intel(&player));
        mode.team_mut(0).has_intel = true;
        mode.team_mut(0).carrier = 3;
        assert!(mode.player_has_intel(&player));
        mode.team_mut(0).carrier = 4;
        assert!(!mode.player_has_intel(&player));

        mode.team_mut(0).score = 2;
        mode.reset_team_score_and_intel_holding_status();
        assert_eq!(mode.team(0).score, 0);
        assert!(!mode.team(0).has_intel);
        assert_eq!(mode.mode_type(), GameModeType::Ctf);
    }

    #[test]
    fn tc_progress_is_clamped() {
        let mut mode = TcGameMode::new();
        mode.add_territory(TcTerritory {
            progress_base_pos: 0.0,
            progress_rate: 0.5,
            progress_start_time: 10.0,
            ..Default::default()
        });
        assert_eq!(mode.num_territories(), 1);
        let territory = mode.territory(0).unwrap();
        assert_eq!(territory.get_progress(10.0), 0.0);
        assert_eq!(territory.get_progress(11.0), 0.5);
        assert_eq!(territory.get_progress(100.0), 1.0);
        assert_eq!(mode.mode_type(), GameModeType::Tc);
    }
}
