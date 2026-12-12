//! Operating-system detection, expressed as plain data.
//!
//! [`Platform::detect`] reads [`std::env::consts::OS`]. No runtime probes,
//! environment inspection beyond that constant, or OS API calls are made.
//! An unsupported target OS yields `None` rather than being misreported as a
//! supported platform.

use std::fmt;

/// The three OS families this crate has static plans for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Platform {
    /// Microsoft Windows.
    Windows,
    /// Linux (any distribution).
    Linux,
    /// Apple macOS.
    MacOS,
}

impl Platform {
    /// All supported platforms, in a stable order (useful for tables/tests).
    pub const ALL: [Platform; 3] = [Platform::Windows, Platform::Linux, Platform::MacOS];

    /// Detects the current OS from [`std::env::consts::OS`].
    ///
    /// Returns `None` on any target this crate has no static data for. The
    /// caller must decide how to handle an unknown platform; nothing here
    /// silently substitutes a different OS.
    pub fn detect() -> Option<Self> {
        Self::detect_from(std::env::consts::OS)
    }

    /// Maps an OS name to a platform, accepting common aliases.
    ///
    /// Matching is ASCII case-insensitive and trims surrounding whitespace.
    /// `macos`, `darwin` and `osx` all map to [`Platform::MacOS`].
    pub fn detect_from(os: &str) -> Option<Self> {
        match os.trim().to_ascii_lowercase().as_str() {
            "windows" | "win32" => Some(Self::Windows),
            "linux" => Some(Self::Linux),
            "macos" | "darwin" | "osx" => Some(Self::MacOS),
            _ => None,
        }
    }

    /// Detects the current OS, falling back to `default` when unsupported.
    ///
    /// The fallback is caller-supplied on purpose: this crate never guesses.
    pub fn detect_or(default: Self) -> Self {
        Self::detect().unwrap_or(default)
    }

    /// Stable lowercase identifier used in plans and serialized output.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Linux => "linux",
            Self::MacOS => "macos",
        }
    }

    /// Coarse family used by capability and plan tables.
    pub fn family(self) -> PlatformFamily {
        match self {
            Self::Windows => PlatformFamily::Windows,
            Self::Linux | Self::MacOS => PlatformFamily::UnixLike,
        }
    }
}

impl fmt::Display for Platform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Coarse OS family. This describes API style, not security properties.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PlatformFamily {
    /// Windows APIs.
    Windows,
    /// POSIX-like APIs (Linux and macOS here).
    UnixLike,
}

impl PlatformFamily {
    /// Stable lowercase identifier.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::UnixLike => "unix-like",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_from_known_os_names() {
        assert_eq!(Platform::detect_from("windows"), Some(Platform::Windows));
        assert_eq!(Platform::detect_from("linux"), Some(Platform::Linux));
        assert_eq!(Platform::detect_from("macos"), Some(Platform::MacOS));
    }

    #[test]
    fn detect_from_accepts_platform_aliases() {
        assert_eq!(Platform::detect_from("win32"), Some(Platform::Windows));
        assert_eq!(Platform::detect_from("darwin"), Some(Platform::MacOS));
        assert_eq!(Platform::detect_from("OSX"), Some(Platform::MacOS));
    }

    #[test]
    fn detect_from_ignores_case_and_whitespace() {
        assert_eq!(
            Platform::detect_from("  WINDOWS\n"),
            Some(Platform::Windows)
        );
        assert_eq!(Platform::detect_from("\tLiNuX "), Some(Platform::Linux));
    }

    #[test]
    fn detect_from_unknown_os_is_none() {
        assert_eq!(Platform::detect_from("freebsd"), None);
        assert_eq!(Platform::detect_from(""), None);
        assert_eq!(Platform::detect_from("unknown"), None);
    }

    #[test]
    fn detect_agrees_with_env_consts() {
        // Holds on every target, including unsupported ones.
        assert_eq!(
            Platform::detect(),
            Platform::detect_from(std::env::consts::OS)
        );
    }

    #[test]
    fn detect_or_uses_caller_supplied_fallback() {
        let fallback = Platform::Linux;
        assert_eq!(
            Platform::detect_or(fallback),
            Platform::detect().unwrap_or(fallback)
        );
    }

    #[test]
    fn as_str_is_stable_lowercase() {
        assert_eq!(Platform::Windows.as_str(), "windows");
        assert_eq!(Platform::Linux.as_str(), "linux");
        assert_eq!(Platform::MacOS.as_str(), "macos");
        assert_eq!(Platform::MacOS.to_string(), "macos");
    }

    #[test]
    fn all_platforms_are_distinct_and_ordered() {
        assert_eq!(Platform::ALL.len(), 3);
        let mut sorted = Platform::ALL;
        sorted.sort();
        assert_eq!(sorted, Platform::ALL);
        let set: std::collections::BTreeSet<_> = Platform::ALL.iter().collect();
        assert_eq!(set.len(), 3);
    }

    #[test]
    fn family_groups_unix_like_platforms() {
        assert_eq!(Platform::Windows.family(), PlatformFamily::Windows);
        assert_eq!(Platform::Linux.family(), PlatformFamily::UnixLike);
        assert_eq!(Platform::MacOS.family(), PlatformFamily::UnixLike);
        assert_eq!(PlatformFamily::UnixLike.as_str(), "unix-like");
    }
}
