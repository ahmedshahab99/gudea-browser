//! # gudea-extensions
//!
//! GUDEA's permissioned extension platform: a small first-party JSON
//! parser/serializer, strict manifest validation, a deterministic
//! install/enable/disable registry with capability-checked, deny-by-default
//! host access decisions, content-script URL matching, and a runner that
//! *actually executes* matching content scripts in a caller-supplied
//! `gudea_webapi::Runtime`. All first-party Rust using **`std` only** with
//! first-party path dependencies and `#![forbid(unsafe_code)]`.
//!
//! Most of the crate computes *decisions as data* and never executes code.
//! The one integration point is [`runner::ContentScriptRunner`]: it selects
//! scripts with [`matcher::ContentScriptMatcher`], gates each one through an
//! audited permission decision, loads source from a caller-supplied provider
//! and evaluates it with `gudea_webapi::Runtime::eval`. Scripts run either in
//! the **same runtime as the page** or in a per-extension isolated global
//! environment over the shared host state (see [`runner`]).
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
//! * [`runner`] — [`ContentScriptRunner`]: audited, permission-gated execution
//!   of matched scripts in a `gudea_webapi::Runtime` (shared with the page, or
//!   a per-extension isolated global environment), with per-extension console
//!   capture, duplicate-run prevention, save/restore hint cleanup and a
//!   minimal `chrome.runtime`. **No isolated security realm.**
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
//! * **No isolated-world sandbox.** In [`World::Shared`] (the default)
//!   content scripts are evaluated in the *same* runtime and JS realm as the
//!   page. [`World::Isolated`] gives each extension its own globals and
//!   `window` object over the shared host state, but that is data-level
//!   separation only — **not** a security realm: there is no post-injection
//!   capability gate and DOM/console/timer/storage effects remain shared
//!   (see [`runner`]).
//! * **No background pages / service workers** and no extension lifecycle
//!   beyond install/enable/disable/uninstall.
//! * **No messaging between extension and page beyond the shared runtime.**
//!   Interaction happens only through shared DOM, globals, timers and console.
//!   The single exception is a minimal `chrome.runtime` (`id` and `getURL`
//!   only) installed on the target runtime for the duration of each script's
//!   evaluation and removed/restored afterwards; there are no other
//!   `chrome.*`/`browser.*` APIs, no native messaging and no message-passing
//!   channel.
//! * **No extension UI** (no toolbar, popup, options page, or dashboard).
//! * **No signed or verified packages** — manifests are plain JSON; integrity
//!   and provenance are out of scope.
//! * **No update service** (no version checks, downloads, or auto-update).
//! * No persistence: the registry and audit log live in memory only.
//! * No privileged host access beyond the documented host patterns.

#![forbid(unsafe_code)]

pub mod json;
pub mod manifest;
pub mod matcher;
pub mod registry;
pub mod runner;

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
pub use runner::{ContentScriptRunner, RunReport, ScriptOutcome, ScriptRun, World};
