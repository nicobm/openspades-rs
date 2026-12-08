//! Port of `Sources/Core/VersionInfo.h` and `Sources/Core/VersionInfo.cpp`.
//!
//! The C++ implementation reports the operating system that the process sees.
//! Windows version detection used `VersionHelpers.h` (XP through 10 plus the
//! server suffix); Rust's standard library has no equivalent, so the Windows
//! branch reports the same fallback the original uses for unrecognised newer
//! systems: `Windows 10`. Every other branch is a direct mapping of the
//! compile-time platform macros.

/// Port of `VersionInfo::GetVersionInfo`.
pub fn get_version_info() -> &'static str {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        "Linux"
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        "Mac OS X"
    }
    #[cfg(target_os = "windows")]
    {
        // `VersionHelpers.h` is not available to pure Rust. The original
        // deliberately defaults unknown/newer versions to "Windows 10"; it
        // cannot distinguish 11 either without the newer API.
        "Windows 10"
    }
    #[cfg(target_os = "freebsd")]
    {
        "FreeBSD"
    }
    #[cfg(target_os = "dragonfly")]
    {
        "DragonFly BSD"
    }
    #[cfg(target_os = "openbsd")]
    {
        "OpenBSD"
    }
    #[cfg(target_os = "netbsd")]
    {
        "NetBSD"
    }
    #[cfg(any(target_os = "solaris", target_os = "illumos"))]
    {
        "Solaris / Illumos"
    }
    #[cfg(target_os = "haiku")]
    {
        "Haiku"
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "windows",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "solaris",
        target_os = "illumos",
        target_os = "haiku"
    )))]
    {
        "Unknown OS"
    }
}

/// Port of the `VersionInfo` class. Kept as a namespaced helper for callers
/// that mirror the original API.
#[derive(Debug, Clone, Copy, Default)]
pub struct VersionInfo;

impl VersionInfo {
    pub fn get_version_info() -> &'static str {
        get_version_info()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_the_host_platform() {
        let info = get_version_info();
        assert!(!info.is_empty());
        assert_eq!(VersionInfo::get_version_info(), info);

        #[cfg(target_os = "linux")]
        assert_eq!(info, "Linux");
    }
}
