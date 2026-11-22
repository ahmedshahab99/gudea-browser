//! # gudea-extensions
//!
//! GUDEA's permissioned extension platform **data model**: a small first-party
//! JSON parser/serializer, strict manifest validation, a deterministic
//! install/enable/disable registry with capability-checked, deny-by-default
//! host access decisions, and content-script URL matching. All first-party
//! Rust using **`std` only**, with no dependencies beyond the first-party
//! `gudea-security` crate and `#![forbid(unsafe_code)]`.
//!
//! The crate computes *decisions as data*. It does not fetch resources, run
//! JavaScript, manipulate the DOM, display UI, or hold process privileges.
//!
//! ## Modules
//!
//! * [`json`] — minimal JSON value, parser and deterministic serializer with
//!   full string-escape handling and no `serde`.
//! * [`manifest`] — [`Manifest`] validation, [`Permission`] vocabulary,
//!   [`HostPattern`] match patterns, and typed [`ManifestError`]s with field
//!   paths. Unknown fields are preserved but never grant authority.
//! * [`registry`] — [`ExtensionRegistry`] with deterministic [`ExtensionId`]s,
//!   capability grants from `gudea_security`, per-origin checks, and an audit
//!   log of every decision. It also mints a dedicated read-only `sync`
//!   capability and exposes only the non-sensitive journal projection;
//!   payload bytes and device ids never leave `gudea-sync`.
//! * [`matcher`] — [`ContentScriptMatcher`]: URL → (extension, file list)
//!   decisions, with no script execution.
//!
//! ## Example
//!
//! ```
//! use gudea_extensions::manifest::Manifest;
//! use gudea_extensions::registry::{Decision, ExtensionRegistry};
//! use gudea_extensions::matcher::ContentScriptMatcher;
//! use gudea_security::capability::Operation;
//!
//! let manifest = Manifest::parse(
//!     r#"{
//!       "manifest_version": 2,
//!       "name": "Demo",
//!       "version": "1.0.0",
//!       "description": "Demo extension",
//!       "permissions": ["storage"],
//!       "host_permissions": ["https://example.com/*"],
//!       "content_scripts": [
//!         {"matches": ["https://example.com/*"], "js": ["content.js"]}
//!       ]
//!     }"#,
//! ).unwrap();
//!
//! let mut registry = ExtensionRegistry::new();
//! let id = registry.install(manifest);
//! assert!(!registry.is_enabled(id).unwrap());
//! registry.enable(id).unwrap();
//! assert_eq!(
//!     registry.check_access(id, "https://example.com/", Operation::StorageRead),
//!     Decision::Allow,
//! );
//! let matcher = ContentScriptMatcher::from_registry(&registry);
//! assert_eq!(matcher.files_for(id, "https://example.com/page"), vec!["content.js"]);
//! ```
//!
//! ## Explicit non-goals (nothing here is claimed as implemented)
//!
//! * **No JavaScript sandbox or execution** of any kind (no engine, worker,
//!   renderer, or injection mechanism).
//! * **No extension UI** (no toolbar, popup, options page, or dashboard).
//! * **No signed or verified packages** — manifests are plain JSON; integrity
//!   and provenance are out of scope.
//! * **No update service** (no version checks, downloads, or auto-update).
//! * No persistence: the registry and audit log live in memory only.
//! * No extension messaging APIs, no native messaging, no privileged host
//!   access beyond the documented host patterns.

#![forbid(unsafe_code)]

pub mod json;
pub mod manifest;
pub mod matcher;
pub mod registry;

pub use json::{Json, JsonError, JsonErrorKind};
pub use manifest::{
    ContentScript, HostPattern, Manifest, ManifestError, ManifestErrorKind, PatternError,
    PatternErrorKind, Permission, ALL_PERMISSIONS,
};
pub use matcher::{ContentScriptMatcher, MatchResult, ScriptMatch};
pub use registry::{
    AuditAction, AuditEntry, Decision, DenyCause, ExtensionId, ExtensionRegistry,
    InstalledExtension, RegistryError, SyncAccessError,
};
