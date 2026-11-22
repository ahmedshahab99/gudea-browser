//! Typed process-launch configuration as data.
//!
//! [`ProcessConfig`] records an argv vector, an environment allowlist, a
//! working directory, resource limits and the intended [`SandboxPlan`]. This
//! **type** is intentionally inert: validation only checks that the data is
//! well formed, and none of its fields are applied as OS enforcement. Actual
//! process launching lives in [`crate::supervisor`] and uses
//! `std::process::Command` directly, not this config.

use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::platform::Platform;
use crate::sandbox_plan::SandboxPlan;

/// Environment policy for a (hypothetical) child process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EnvPolicy {
    /// Start with no environment variables at all.
    Empty,
    /// Start empty, then allow only the listed variable names.
    AllowList(BTreeSet<String>),
    /// Inherit the whole environment. Explicit, discouraged opt-in; still
    /// only data — nothing is inherited by this crate.
    InheritAll,
}

impl Default for EnvPolicy {
    fn default() -> Self {
        Self::Empty
    }
}

impl EnvPolicy {
    /// Creates an empty allowlist policy.
    pub fn allow_list() -> Self {
        Self::AllowList(BTreeSet::new())
    }

    /// Adds a variable name to an allowlist policy, creating one if needed.
    ///
    /// Invalid names (empty, containing `=`, NUL or control characters) are
    /// rejected before any data is stored.
    pub fn allow(&mut self, key: impl Into<String>) -> Result<(), ProcessConfigError> {
        let key = key.into();
        validate_env_key(&key)?;
        match self {
            Self::AllowList(keys) => {
                keys.insert(key);
                Ok(())
            }
            Self::Empty => {
                let mut keys = BTreeSet::new();
                keys.insert(key);
                *self = Self::AllowList(keys);
                Ok(())
            }
            Self::InheritAll => Err(ProcessConfigError::InvalidEnvKey {
                key,
                reason: InvalidText::InheritAllCannotBeNarrowed,
            }),
        }
    }

    /// Whether `key` would be visible under this policy.
    pub fn allows(&self, key: &str) -> bool {
        match self {
            Self::Empty => false,
            Self::AllowList(keys) => keys.contains(key),
            Self::InheritAll => !key.is_empty(),
        }
    }

    /// Allowlisted names in stable order, if this is an allowlist policy.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        match self {
            Self::AllowList(keys) => Either::Left(keys.iter().map(String::as_str)),
            _ => Either::Right(std::iter::empty()),
        }
    }

    /// Validates all stored keys.
    pub fn validate(&self) -> Result<(), ProcessConfigError> {
        if let Self::AllowList(keys) = self {
            for key in keys {
                validate_env_key(key)?;
            }
        }
        Ok(())
    }
}

// Minimal either-iterator so `keys()` can return a single concrete type
// without pulling in a dependency.
enum Either<A, B> {
    Left(A),
    Right(B),
}

impl<A, B> Iterator for Either<A, B>
where
    A: Iterator,
    B: Iterator<Item = A::Item>,
{
    type Item = A::Item;

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Left(a) => a.next(),
            Self::Right(b) => b.next(),
        }
    }
}

/// Resource limits as descriptive data. `None` means "not specified"; no
/// limit is applied by this crate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResourceLimits {
    max_memory_bytes: Option<u64>,
    max_address_space_bytes: Option<u64>,
    max_cpu_seconds: Option<u64>,
    max_open_files: Option<u64>,
    max_process_count: Option<u32>,
}

impl ResourceLimits {
    /// No limits specified.
    pub fn none() -> Self {
        Self::default()
    }

    /// Sets the intended maximum resident memory.
    pub fn with_max_memory_bytes(mut self, value: u64) -> Self {
        self.max_memory_bytes = Some(value);
        self
    }

    /// Sets the intended maximum address space.
    pub fn with_max_address_space_bytes(mut self, value: u64) -> Self {
        self.max_address_space_bytes = Some(value);
        self
    }

    /// Sets the intended CPU time budget in seconds.
    pub fn with_max_cpu_seconds(mut self, value: u64) -> Self {
        self.max_cpu_seconds = Some(value);
        self
    }

    /// Sets the intended open-file limit.
    pub fn with_max_open_files(mut self, value: u64) -> Self {
        self.max_open_files = Some(value);
        self
    }

    /// Sets the intended process count limit.
    pub fn with_max_process_count(mut self, value: u32) -> Self {
        self.max_process_count = Some(value);
        self
    }

    /// Intended maximum resident memory, if specified.
    pub fn max_memory_bytes(&self) -> Option<u64> {
        self.max_memory_bytes
    }

    /// Intended maximum address space, if specified.
    pub fn max_address_space_bytes(&self) -> Option<u64> {
        self.max_address_space_bytes
    }

    /// Intended CPU time budget, if specified.
    pub fn max_cpu_seconds(&self) -> Option<u64> {
        self.max_cpu_seconds
    }

    /// Intended open-file limit, if specified.
    pub fn max_open_files(&self) -> Option<u64> {
        self.max_open_files
    }

    /// Intended process count limit, if specified.
    pub fn max_process_count(&self) -> Option<u32> {
        self.max_process_count
    }

    /// Whether any limit was specified.
    pub fn is_empty(&self) -> bool {
        self.max_memory_bytes.is_none()
            && self.max_address_space_bytes.is_none()
            && self.max_cpu_seconds.is_none()
            && self.max_open_files.is_none()
            && self.max_process_count.is_none()
    }
}

/// A fully typed, inert description of a child process to launch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessConfig {
    argv: Vec<String>,
    env: EnvPolicy,
    working_dir: Option<PathBuf>,
    limits: ResourceLimits,
    plan: SandboxPlan,
}

impl ProcessConfig {
    /// Builds a config with an empty environment, no working dir override,
    /// no specified limits and the static sandbox plan for `platform`.
    ///
    /// Returns an error for an empty argv or for arguments containing NUL.
    pub fn new<S: AsRef<str>>(platform: Platform, argv: &[S]) -> Result<Self, ProcessConfigError> {
        if argv.is_empty() {
            return Err(ProcessConfigError::EmptyArgv);
        }
        let mut owned = Vec::with_capacity(argv.len());
        for (index, arg) in argv.iter().enumerate() {
            let arg = arg.as_ref();
            if arg.contains('\0') {
                return Err(ProcessConfigError::InvalidArgument {
                    index,
                    reason: InvalidText::ContainsNul,
                });
            }
            owned.push(arg.to_string());
        }
        Ok(Self {
            argv: owned,
            env: EnvPolicy::Empty,
            working_dir: None,
            limits: ResourceLimits::none(),
            plan: SandboxPlan::for_platform(platform),
        })
    }

    /// Replaces the environment policy.
    pub fn with_env(mut self, env: EnvPolicy) -> Self {
        self.env = env;
        self
    }

    /// Sets the intended working directory. The path is stored, never opened.
    pub fn with_working_dir(mut self, path: impl Into<PathBuf>) -> Self {
        self.working_dir = Some(path.into());
        self
    }

    /// Sets the intended resource limits.
    pub fn with_limits(mut self, limits: ResourceLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Replaces the sandbox plan (still descriptive data).
    pub fn with_plan(mut self, plan: SandboxPlan) -> Self {
        self.plan = plan;
        self
    }

    /// Program and arguments.
    pub fn argv(&self) -> &[String] {
        &self.argv
    }

    /// Environment policy.
    pub fn env(&self) -> &EnvPolicy {
        &self.env
    }

    /// Intended working directory, if any.
    pub fn working_dir(&self) -> Option<&Path> {
        self.working_dir.as_deref()
    }

    /// Intended resource limits.
    pub fn limits(&self) -> &ResourceLimits {
        &self.limits
    }

    /// Intended sandbox plan.
    pub fn plan(&self) -> &SandboxPlan {
        &self.plan
    }

    /// Re-checks all invariants of this config.
    pub fn validate(&self) -> Result<(), ProcessConfigError> {
        if self.argv.is_empty() {
            return Err(ProcessConfigError::EmptyArgv);
        }
        for (index, arg) in self.argv.iter().enumerate() {
            if arg.contains('\0') {
                return Err(ProcessConfigError::InvalidArgument {
                    index,
                    reason: InvalidText::ContainsNul,
                });
            }
        }
        self.env.validate()?;
        if let Some(dir) = &self.working_dir {
            if dir.as_os_str().to_string_lossy().contains('\0') {
                return Err(ProcessConfigError::InvalidArgument {
                    index: self.argv.len(),
                    reason: InvalidText::ContainsNul,
                });
            }
        }
        Ok(())
    }
}

/// Why a piece of process data was rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidText {
    /// A NUL byte cannot be passed in an argv/env/path string.
    ContainsNul,
    /// Environment variable name was empty.
    EmptyKey,
    /// Environment variable name contained '='.
    ContainsEquals,
    /// Environment variable name contained a control character.
    ContainsControlCharacter,
    /// An inherit-all policy cannot be narrowed by adding a single key.
    InheritAllCannotBeNarrowed,
}

/// Errors from building or validating a [`ProcessConfig`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProcessConfigError {
    /// A process must have at least the program name.
    EmptyArgv,
    /// An argv/path entry was invalid.
    InvalidArgument {
        /// Index in argv; `argv.len()` denotes the working directory path.
        index: usize,
        /// Specific problem.
        reason: InvalidText,
    },
    /// An environment variable name was invalid.
    InvalidEnvKey {
        /// Rejected key.
        key: String,
        /// Specific problem.
        reason: InvalidText,
    },
}

impl fmt::Display for ProcessConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyArgv => f.write_str("argv must not be empty"),
            Self::InvalidArgument { index, reason } => {
                write!(f, "invalid argument at index {}: {:?}", index, reason)
            }
            Self::InvalidEnvKey { key, reason } => {
                write!(f, "invalid environment key {:?}: {:?}", key, reason)
            }
        }
    }
}

impl std::error::Error for ProcessConfigError {}

fn validate_env_key(key: &str) -> Result<(), ProcessConfigError> {
    let reason = if key.is_empty() {
        Some(InvalidText::EmptyKey)
    } else if key.contains('=') {
        Some(InvalidText::ContainsEquals)
    } else if key.contains('\0') {
        Some(InvalidText::ContainsNul)
    } else if key.chars().any(char::is_control) {
        Some(InvalidText::ContainsControlCharacter)
    } else {
        None
    };
    match reason {
        Some(reason) => Err(ProcessConfigError::InvalidEnvKey {
            key: key.to_string(),
            reason,
        }),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> ProcessConfig {
        ProcessConfig::new(Platform::Linux, &["/bin/true", "--flag"]).unwrap()
    }

    #[test]
    fn new_rejects_empty_argv() {
        let empty: [&str; 0] = [];
        assert_eq!(
            ProcessConfig::new(Platform::Linux, &empty).unwrap_err(),
            ProcessConfigError::EmptyArgv
        );
    }

    #[test]
    fn new_rejects_nul_in_argument() {
        assert_eq!(
            ProcessConfig::new(Platform::Windows, &["prog", "bad\0arg"]).unwrap_err(),
            ProcessConfigError::InvalidArgument {
                index: 1,
                reason: InvalidText::ContainsNul,
            }
        );
    }

    #[test]
    fn new_stores_argv_in_order() {
        let cfg = config();
        assert_eq!(cfg.argv(), &["/bin/true".to_string(), "--flag".to_string()]);
    }

    #[test]
    fn defaults_are_deny_by_default() {
        let cfg = config();
        assert_eq!(cfg.env(), &EnvPolicy::Empty);
        assert!(!cfg.env().allows("PATH"));
        assert_eq!(cfg.working_dir(), None);
        assert!(cfg.limits().is_empty());
        assert_eq!(cfg.plan().platform(), Platform::Linux);
        assert!(!cfg.plan().is_enforced());
    }

    #[test]
    fn builders_replace_fields() {
        let mut env = EnvPolicy::allow_list();
        env.allow("HOME").unwrap();
        let cfg = config()
            .with_env(env.clone())
            .with_working_dir("/srv/gudea")
            .with_limits(ResourceLimits::none().with_max_memory_bytes(1024))
            .with_plan(SandboxPlan::for_platform(Platform::Windows));
        assert_eq!(cfg.env(), &env);
        assert_eq!(cfg.working_dir(), Some(Path::new("/srv/gudea")));
        assert_eq!(cfg.limits().max_memory_bytes(), Some(1024));
        assert_eq!(cfg.plan().platform(), Platform::Windows);
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn env_allowlist_allows_only_listed_keys() {
        let mut env = EnvPolicy::allow_list();
        env.allow("HOME").unwrap();
        env.allow("LANG").unwrap();
        assert!(env.allows("HOME"));
        assert!(env.allows("LANG"));
        assert!(!env.allows("PATH"));
        let keys: Vec<_> = env.keys().collect();
        assert_eq!(keys, vec!["HOME", "LANG"]);
    }

    #[test]
    fn env_policy_empty_has_no_keys() {
        let env = EnvPolicy::Empty;
        assert_eq!(env.keys().count(), 0);
        assert!(!env.allows("ANYTHING"));
        assert!(env.validate().is_ok());
    }

    #[test]
    fn env_policy_inherit_all_is_explicit() {
        let env = EnvPolicy::InheritAll;
        assert!(env.allows("PATH"));
        assert!(!env.allows(""));
        assert_eq!(env.keys().count(), 0);
        assert!(env.validate().is_ok());
    }

    #[test]
    fn env_policy_allow_upgrades_empty_and_rejects_inherit_all() {
        let mut env = EnvPolicy::Empty;
        env.allow("X").unwrap();
        assert_eq!(env.keys().collect::<Vec<_>>(), vec!["X"]);
        let mut inherit = EnvPolicy::InheritAll;
        assert_eq!(
            inherit.allow("X"),
            Err(ProcessConfigError::InvalidEnvKey {
                key: "X".to_string(),
                reason: InvalidText::InheritAllCannotBeNarrowed,
            })
        );
    }

    #[test]
    fn env_keys_are_validated() {
        let cases = [
            ("", InvalidText::EmptyKey),
            ("A=B", InvalidText::ContainsEquals),
            ("A\0B", InvalidText::ContainsNul),
            ("A\nB", InvalidText::ContainsControlCharacter),
        ];
        for (key, reason) in cases {
            let mut env = EnvPolicy::allow_list();
            assert_eq!(
                env.allow(key),
                Err(ProcessConfigError::InvalidEnvKey {
                    key: key.to_string(),
                    reason,
                })
            );
        }
    }

    #[test]
    fn resource_limits_are_data_only() {
        let limits = ResourceLimits::none()
            .with_max_memory_bytes(1)
            .with_max_address_space_bytes(2)
            .with_max_cpu_seconds(3)
            .with_max_open_files(4)
            .with_max_process_count(5);
        assert!(!limits.is_empty());
        assert_eq!(limits.max_memory_bytes(), Some(1));
        assert_eq!(limits.max_address_space_bytes(), Some(2));
        assert_eq!(limits.max_cpu_seconds(), Some(3));
        assert_eq!(limits.max_open_files(), Some(4));
        assert_eq!(limits.max_process_count(), Some(5));
        assert!(ResourceLimits::none().is_empty());
    }

    #[test]
    fn validate_rejects_nul_in_working_dir() {
        let cfg = config().with_working_dir("bad\0path");
        assert_eq!(
            cfg.validate(),
            Err(ProcessConfigError::InvalidArgument {
                index: 2,
                reason: InvalidText::ContainsNul,
            })
        );
    }

    #[test]
    fn error_display_is_human_readable() {
        assert_eq!(
            ProcessConfigError::EmptyArgv.to_string(),
            "argv must not be empty"
        );
        assert!(ProcessConfigError::InvalidEnvKey {
            key: "A=B".to_string(),
            reason: InvalidText::ContainsEquals,
        }
        .to_string()
        .contains("A=B"));
    }
}
