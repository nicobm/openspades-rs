//! Port of `Sources/Client/ClientCameraMode.h`.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClientCameraMode {
    /// The world is not loaded.
    None,
    /// The fixed "not joined" camera.
    NotJoined,
    /// First-person view of the local player.
    FirstPersonLocal,
    /// First-person view of a non-local player.
    FirstPersonFollow,
    /// Third-person view of the local player.
    ThirdPersonLocal,
    /// Third-person view of a non-local player.
    ThirdPersonFollow,
    /// Free-floating spectator camera.
    Free,
}

impl ClientCameraMode {
    pub fn is_third_person(self) -> bool {
        matches!(self, Self::ThirdPersonLocal | Self::ThirdPersonFollow)
    }

    pub fn is_first_person(self) -> bool {
        matches!(self, Self::FirstPersonLocal | Self::FirstPersonFollow)
    }

    pub fn has_target_player(self) -> bool {
        matches!(
            self,
            Self::ThirdPersonLocal
                | Self::ThirdPersonFollow
                | Self::FirstPersonLocal
                | Self::FirstPersonFollow
        )
    }

    pub fn follows_non_local_player(self) -> bool {
        matches!(
            self,
            Self::ThirdPersonFollow | Self::FirstPersonFollow
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_mode_predicates() {
        assert!(ClientCameraMode::ThirdPersonLocal.is_third_person());
        assert!(!ClientCameraMode::ThirdPersonLocal.is_first_person());
        assert!(ClientCameraMode::FirstPersonFollow.is_first_person());
        assert!(!ClientCameraMode::FirstPersonFollow.is_third_person());
        assert!(ClientCameraMode::ThirdPersonFollow.follows_non_local_player());
        assert!(ClientCameraMode::FirstPersonFollow.follows_non_local_player());
        assert!(!ClientCameraMode::FirstPersonLocal.follows_non_local_player());
        assert!(!ClientCameraMode::Free.has_target_player());
        assert!(ClientCameraMode::FirstPersonLocal.has_target_player());
        assert!(!ClientCameraMode::None.has_target_player());
    }
}
