//! Remappable key bindings stored as plain key names.
//!
//! Keeps `osp-ui` decoupled from `winit` while providing default bindings,
//! conflict-free rebinding, and `SPConfig.cfg`-style `key: value`
//! serialization without touching the filesystem.

use std::collections::BTreeMap;

/// Logical gameplay and UI actions that can be bound to a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BindAction {
    MoveForward,
    MoveBackward,
    MoveLeft,
    MoveRight,
    Jump,
    Crouch,
    Sneak,
    Sprint,
    Reload,
    ToolSpade,
    ToolBlock,
    ToolWeapon,
    ToolGrenade,
    ChatGlobal,
    ChatTeam,
    Console,
    Scoreboard,
    Preferences,
}

impl BindAction {
    pub const ALL: [BindAction; 18] = [
        Self::MoveForward,
        Self::MoveBackward,
        Self::MoveLeft,
        Self::MoveRight,
        Self::Jump,
        Self::Crouch,
        Self::Sneak,
        Self::Sprint,
        Self::Reload,
        Self::ToolSpade,
        Self::ToolBlock,
        Self::ToolWeapon,
        Self::ToolGrenade,
        Self::ChatGlobal,
        Self::ChatTeam,
        Self::Console,
        Self::Scoreboard,
        Self::Preferences,
    ];

    /// Config key written to `SPConfig.cfg`.
    pub const fn config_key(self) -> &'static str {
        match self {
            Self::MoveForward => "bind_forward",
            Self::MoveBackward => "bind_backward",
            Self::MoveLeft => "bind_left",
            Self::MoveRight => "bind_right",
            Self::Jump => "bind_jump",
            Self::Crouch => "bind_crouch",
            Self::Sneak => "bind_sneak",
            Self::Sprint => "bind_sprint",
            Self::Reload => "bind_reload",
            Self::ToolSpade => "bind_tool_spade",
            Self::ToolBlock => "bind_tool_block",
            Self::ToolWeapon => "bind_tool_weapon",
            Self::ToolGrenade => "bind_tool_grenade",
            Self::ChatGlobal => "bind_chat_global",
            Self::ChatTeam => "bind_chat_team",
            Self::Console => "bind_console",
            Self::Scoreboard => "bind_scoreboard",
            Self::Preferences => "bind_preferences",
        }
    }

    /// Default key name for this action.
    pub const fn default_key(self) -> &'static str {
        match self {
            Self::MoveForward => "W",
            Self::MoveBackward => "S",
            Self::MoveLeft => "A",
            Self::MoveRight => "D",
            Self::Jump => "Space",
            Self::Crouch => "Ctrl",
            Self::Sneak => "V",
            Self::Sprint => "Shift",
            Self::Reload => "R",
            Self::ToolSpade => "1",
            Self::ToolBlock => "2",
            Self::ToolWeapon => "3",
            Self::ToolGrenade => "4",
            Self::ChatGlobal => "T",
            Self::ChatTeam => "Y",
            Self::Console => "Backquote",
            Self::Scoreboard => "Tab",
            Self::Preferences => "F1",
        }
    }

    /// Finds an action by its `SPConfig.cfg` key.
    pub fn from_config_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|action| action.config_key() == key)
    }
}

/// Active mapping from [`BindAction`] to key names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyBindings {
    bindings: BTreeMap<BindAction, String>,
}

impl Default for KeyBindings {
    fn default() -> Self {
        let mut bindings = BTreeMap::new();
        for action in BindAction::ALL {
            bindings.insert(action, action.default_key().to_owned());
        }
        Self { bindings }
    }
}

impl KeyBindings {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the key name bound to `action`.
    pub fn get(&self, action: BindAction) -> &str {
        self.bindings
            .get(&action)
            .map(String::as_str)
            .unwrap_or(action.default_key())
    }

    /// Returns the first other action already using `key` (case-insensitive).
    pub fn conflict(&self, action: BindAction, key: &str) -> Option<BindAction> {
        let key = key.trim();
        if key.is_empty() {
            return None;
        }
        self.bindings
            .iter()
            .find(|&(&other, bound)| other != action && bound.eq_ignore_ascii_case(key))
            .map(|(&other, _)| other)
    }

    /// Rebinds `action` to `key`. Returns `false` if `key` is empty or already
    /// assigned to a different action.
    pub fn rebind(&mut self, action: BindAction, key: impl Into<String>) -> bool {
        let key = key.into();
        let trimmed = key.trim();
        if trimmed.is_empty() || self.conflict(action, trimmed).is_some() {
            return false;
        }
        self.bindings.insert(action, trimmed.to_owned());
        true
    }

    /// Resets a single action to its default key.
    pub fn reset(&mut self, action: BindAction) {
        self.bindings.insert(action, action.default_key().to_owned());
    }

    /// Resets all actions to their default keys.
    pub fn reset_all(&mut self) {
        *self = Self::default();
    }

    /// Serializes all bindings in deterministic `key: value` format.
    pub fn to_config_string(&self) -> String {
        let mut out = String::new();
        for action in BindAction::ALL {
            out.push_str(&format!("{}: {}\n", action.config_key(), self.get(action)));
        }
        out
    }

    /// Parses `key: value` lines and applies valid, non-conflicting bindings.
    /// Returns the number of bindings updated.
    pub fn load_config_string(&mut self, input: &str) -> usize {
        let mut updated = 0;
        for line in input.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let Some((key, value)) = trimmed.split_once(':') else {
                continue;
            };
            let Some(action) = BindAction::from_config_key(key.trim()) else {
                continue;
            };
            if self.rebind(action, value.trim()) {
                updated += 1;
            }
        }
        updated
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_have_no_conflicts() {
        let bindings = KeyBindings::default();
        for action in BindAction::ALL {
            assert_eq!(
                bindings.conflict(action, bindings.get(action)),
                None,
                "default key for {action:?} conflicts"
            );
        }
    }

    #[test]
    fn rebind_rejects_empty_and_conflicting_keys() {
        let mut bindings = KeyBindings::default();
        assert!(!bindings.rebind(BindAction::Jump, "   "));
        assert!(!bindings.rebind(BindAction::Jump, "w"));
        assert_eq!(bindings.get(BindAction::Jump), "Space");
        assert!(bindings.rebind(BindAction::Jump, "E"));
        assert_eq!(bindings.get(BindAction::Jump), "E");
        bindings.reset(BindAction::Jump);
        assert_eq!(bindings.get(BindAction::Jump), "Space");
    }

    #[test]
    fn config_roundtrip_preserves_custom_bindings() {
        let mut source = KeyBindings::default();
        assert!(source.rebind(BindAction::MoveForward, "Up"));
        assert!(source.rebind(BindAction::Reload, "F"));
        let serialized = source.to_config_string();

        let mut target = KeyBindings::default();
        let updated = target.load_config_string(&format!("# controls\n{serialized}"));
        assert_eq!(updated, BindAction::ALL.len());
        assert_eq!(target, source);
    }
}
