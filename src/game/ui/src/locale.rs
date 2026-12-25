//! Code-defined UI localization strings (no external asset files).
//!
//! All strings are compiled directly into the binary so the client stays
//! asset-free and works inside a no-filesystem Flatpak sandbox.

/// Supported built-in UI languages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Locale {
    #[default]
    English,
    Spanish,
}

impl Locale {
    /// Short language code (`"en"`, `"es"`).
    pub const fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::Spanish => "es",
        }
    }

    /// Parses a locale code (`en`, `es`, `es-AR`, etc.), defaulting to
    /// [`Locale::English`].
    pub fn from_code(code: &str) -> Self {
        let lower = code.trim().to_ascii_lowercase();
        if lower == "es" || lower.starts_with("es-") || lower.starts_with("es_") {
            Self::Spanish
        } else {
            Self::English
        }
    }

    /// Looks up a UI string by key, returning the key itself if unknown.
    pub const fn text(self, key: UiText) -> &'static str {
        match (self, key) {
            (Self::English, UiText::Play) => "Play",
            (Self::English, UiText::Connect) => "Connect",
            (Self::English, UiText::Team) => "Team",
            (Self::English, UiText::Weapon) => "Weapon",
            (Self::English, UiText::Preferences) => "Preferences",
            (Self::English, UiText::Quit) => "Quit",
            (Self::English, UiText::Blue) => "Blue",
            (Self::English, UiText::Green) => "Green",
            (Self::English, UiText::Connecting) => "Connecting",
            (Self::English, UiText::ReceivingMap) => "Receiving map",
            (Self::English, UiText::Joining) => "Joining the server",
            (Self::English, UiText::Respawning) => "Respawning",
            (Self::English, UiText::Scoreboard) => "Scoreboard",
            (Self::English, UiText::IntelTaken) => "took the intel",
            (Self::English, UiText::IntelDropped) => "dropped the intel",
            (Self::English, UiText::IntelCaptured) => "captured the intel",
            (Self::English, UiText::RoundWon) => "round won!",

            (Self::Spanish, UiText::Play) => "Jugar",
            (Self::Spanish, UiText::Connect) => "Conectar",
            (Self::Spanish, UiText::Team) => "Equipo",
            (Self::Spanish, UiText::Weapon) => "Arma",
            (Self::Spanish, UiText::Preferences) => "Preferencias",
            (Self::Spanish, UiText::Quit) => "Salir",
            (Self::Spanish, UiText::Blue) => "Azul",
            (Self::Spanish, UiText::Green) => "Verde",
            (Self::Spanish, UiText::Connecting) => "Conectando",
            (Self::Spanish, UiText::ReceivingMap) => "Recibiendo mapa",
            (Self::Spanish, UiText::Joining) => "Entrando al servidor",
            (Self::Spanish, UiText::Respawning) => "Reapareciendo",
            (Self::Spanish, UiText::Scoreboard) => "Marcador",
            (Self::Spanish, UiText::IntelTaken) => "tomo la bandera",
            (Self::Spanish, UiText::IntelDropped) => "solto la bandera",
            (Self::Spanish, UiText::IntelCaptured) => "capturo la bandera",
            (Self::Spanish, UiText::RoundWon) => "ronda ganada!",
        }
    }
}

/// Known built-in UI text keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UiText {
    Play,
    Connect,
    Team,
    Weapon,
    Preferences,
    Quit,
    Blue,
    Green,
    Connecting,
    ReceivingMap,
    Joining,
    Respawning,
    Scoreboard,
    IntelTaken,
    IntelDropped,
    IntelCaptured,
    RoundWon,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_locale_codes() {
        assert_eq!(Locale::from_code("en"), Locale::English);
        assert_eq!(Locale::from_code("es"), Locale::Spanish);
        assert_eq!(Locale::from_code("es_AR"), Locale::Spanish);
        assert_eq!(Locale::from_code("es-ES"), Locale::Spanish);
        assert_eq!(Locale::from_code("fr"), Locale::English);
    }

    #[test]
    fn every_key_is_non_empty_in_both_locales() {
        let keys = [
            UiText::Play,
            UiText::Connect,
            UiText::Team,
            UiText::Weapon,
            UiText::Preferences,
            UiText::Quit,
            UiText::Blue,
            UiText::Green,
            UiText::Connecting,
            UiText::ReceivingMap,
            UiText::Joining,
            UiText::Respawning,
            UiText::Scoreboard,
            UiText::IntelTaken,
            UiText::IntelDropped,
            UiText::IntelCaptured,
            UiText::RoundWon,
        ];
        for key in keys {
            assert!(!Locale::English.text(key).is_empty());
            assert!(!Locale::Spanish.text(key).is_empty());
            assert_ne!(Locale::English.text(key), Locale::Spanish.text(key));
        }
    }
}
