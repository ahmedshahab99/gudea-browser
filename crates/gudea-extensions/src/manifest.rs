//! Manifest validation and the permission / host-pattern vocabulary.
//!
//! A [`Manifest`] is only produced by [`Manifest::parse`] (or
//! [`Manifest::from_json`]), so every instance has already been checked:
//!
//! * `manifest_version` must be the integer `2`;
//! * required strings are present and non-empty where appropriate;
//! * `permissions` only contains first-party, known permission names;
//! * `host_permissions` and `content_scripts[].matches` are valid match
//!   patterns (including `*` wildcards and `<all_urls>`);
//! * script paths are relative and free of `.` / `..` traversal segments.
//!
//! Unknown fields are **preserved** (and re-emitted by [`Manifest::to_json`])
//! but are otherwise inert: they never contribute a permission, an origin or
//! a capability. All failures carry a JSON field path such as
//! `content_scripts[0].js[1]`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use gudea_security::capability::Operation;
use gudea_security::origin::Origin;

use crate::json::{self, Json, JsonError};

/// Every first-party permission name this platform recognizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Permission {
    ActiveTab,
    Alarms,
    Bookmarks,
    ClipboardRead,
    ClipboardWrite,
    Cookies,
    Downloads,
    Geolocation,
    History,
    Notifications,
    Scripting,
    /// Grants a read of the non-sensitive sync-journal projection only.
    SyncCapability,
    Storage,
    Tabs,
    WebRequest,
}

/// All known permissions, in a stable order.
pub const ALL_PERMISSIONS: &[Permission] = &[
    Permission::ActiveTab,
    Permission::Alarms,
    Permission::Bookmarks,
    Permission::ClipboardRead,
    Permission::ClipboardWrite,
    Permission::Cookies,
    Permission::Downloads,
    Permission::Geolocation,
    Permission::History,
    Permission::Notifications,
    Permission::Scripting,
    Permission::SyncCapability,
    Permission::Storage,
    Permission::Tabs,
    Permission::WebRequest,
];

impl Permission {
    /// The manifest spelling of this permission.
    pub fn as_str(self) -> &'static str {
        match self {
            Permission::ActiveTab => "activeTab",
            Permission::Alarms => "alarms",
            Permission::Bookmarks => "bookmarks",
            Permission::ClipboardRead => "clipboardRead",
            Permission::ClipboardWrite => "clipboardWrite",
            Permission::Cookies => "cookies",
            Permission::Downloads => "downloads",
            Permission::Geolocation => "geolocation",
            Permission::History => "history",
            Permission::Notifications => "notifications",
            Permission::Scripting => "scripting",
            Permission::SyncCapability => "sync",
            Permission::Storage => "storage",
            Permission::Tabs => "tabs",
            Permission::WebRequest => "webRequest",
        }
    }

    /// Looks up a known permission by its exact manifest spelling.
    ///
    /// Equivalent to `value.parse::<Permission>()`; see the [`FromStr`]
    /// implementation for the possible error.
    pub fn from_name(value: &str) -> Option<Self> {
        ALL_PERMISSIONS
            .iter()
            .copied()
            .find(|permission| permission.as_str() == value)
    }

    /// Capability operations this permission maps to.
    ///
    /// Some permissions (for example `alarms` or `geolocation`) deliberately
    /// map to no standing IPC capability in this data model; documenting that
    /// mapping is preferable to inventing a powerful operation for them.
    pub fn operations(self) -> &'static [Operation] {
        match self {
            Permission::Bookmarks
            | Permission::Cookies
            | Permission::History
            | Permission::Storage => &[Operation::StorageRead, Operation::StorageWrite],
            // Read-only: a sync grant never implies storage writes.
            Permission::SyncCapability => &[Operation::StorageRead],
            Permission::ClipboardRead => &[Operation::ClipboardRead],
            Permission::ClipboardWrite => &[Operation::ClipboardWrite],
            Permission::Downloads => &[Operation::FileWrite],
            Permission::Scripting => &[Operation::WriteDom],
            Permission::Tabs => &[Operation::ReadDom],
            Permission::WebRequest => &[Operation::NetworkFetch],
            Permission::ActiveTab
            | Permission::Alarms
            | Permission::Geolocation
            | Permission::Notifications => &[],
        }
    }
}

impl fmt::Display for Permission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error returned when a string names no known [`Permission`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownPermission(pub String);

impl fmt::Display for UnknownPermission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown permission {:?}", self.0)
    }
}

impl std::error::Error for UnknownPermission {}

impl std::str::FromStr for Permission {
    type Err = UnknownPermission;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::from_name(value).ok_or_else(|| UnknownPermission(value.to_string()))
    }
}

/// Why a host / match pattern was rejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatternErrorKind {
    MissingDelimiter,
    InvalidScheme(String),
    UnsupportedFilePattern,
    EmptyHost,
    InvalidHost(String),
    PortNotAllowed(String),
    InvalidPath,
}

/// A typed host-pattern error that retains the offending pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatternError {
    pub pattern: String,
    pub kind: PatternErrorKind,
}

impl fmt::Display for PatternError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = match &self.kind {
            PatternErrorKind::MissingDelimiter => "expected scheme://host/path".to_string(),
            PatternErrorKind::InvalidScheme(s) => format!("invalid scheme {:?}", s),
            PatternErrorKind::UnsupportedFilePattern => {
                "file:// patterns are not supported".to_string()
            }
            PatternErrorKind::EmptyHost => "empty host".to_string(),
            PatternErrorKind::InvalidHost(h) => format!("invalid host {:?}", h),
            PatternErrorKind::PortNotAllowed(p) => {
                format!("ports are not allowed in patterns: {:?}", p)
            }
            PatternErrorKind::InvalidPath => {
                "path must start with '/' and contain no whitespace".to_string()
            }
        };
        write!(f, "invalid pattern {:?}: {}", self.pattern, reason)
    }
}

impl std::error::Error for PatternError {}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SchemePattern {
    Any,
    Exact(String),
}

impl SchemePattern {
    fn matches(&self, scheme: &str) -> bool {
        match self {
            SchemePattern::Any => true,
            SchemePattern::Exact(expected) => expected == scheme,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum HostPatternKind {
    Any,
    Exact(String),
    Subdomains(String),
}

impl HostPatternKind {
    fn matches(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        match self {
            HostPatternKind::Any => true,
            HostPatternKind::Exact(expected) => expected == &host,
            HostPatternKind::Subdomains(domain) => {
                host == *domain || host.ends_with(&format!(".{}", domain))
            }
        }
    }
}

/// A Chrome-style host / match pattern such as `https://*.example.com/*`.
///
/// Supported forms: `<all_urls>`, `scheme://host/path` where `scheme` is `*` or
/// one of `http`, `https`, `ws`, `wss`, `ftp`, `host` is `*`, an exact host, or
/// `*.domain` (which also matches the bare `domain`), and `path` starts with
/// `/` and may contain `*` wildcards. Explicit ports and `file://` patterns
/// are rejected; see [`PatternError`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostPattern {
    raw: String,
    scheme: SchemePattern,
    host: HostPatternKind,
    path: String,
}

impl HostPattern {
    /// Parses and validates a pattern.
    pub fn parse(input: &str) -> Result<Self, PatternError> {
        let fail = |kind| PatternError {
            pattern: input.to_string(),
            kind,
        };
        if input == "<all_urls>" {
            return Ok(Self {
                raw: input.to_string(),
                scheme: SchemePattern::Any,
                host: HostPatternKind::Any,
                path: "*".to_string(),
            });
        }
        let (scheme_text, rest) = input
            .split_once("://")
            .ok_or_else(|| fail(PatternErrorKind::MissingDelimiter))?;
        let scheme_text = scheme_text.to_ascii_lowercase();
        let scheme = if scheme_text == "*" {
            SchemePattern::Any
        } else if matches!(
            scheme_text.as_str(),
            "http" | "https" | "ws" | "wss" | "ftp"
        ) {
            SchemePattern::Exact(scheme_text.clone())
        } else if scheme_text == "file" {
            return Err(fail(PatternErrorKind::UnsupportedFilePattern));
        } else {
            return Err(fail(PatternErrorKind::InvalidScheme(scheme_text)));
        };

        let slash = rest
            .find('/')
            .ok_or_else(|| fail(PatternErrorKind::InvalidPath))?;
        let host_text = &rest[..slash];
        let path = &rest[slash..];
        if !path.starts_with('/')
            || path
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || c == '#')
        {
            return Err(fail(PatternErrorKind::InvalidPath));
        }
        if host_text.is_empty() {
            return Err(fail(PatternErrorKind::EmptyHost));
        }
        if let Some((_, port)) = host_text.rsplit_once(':') {
            return Err(fail(PatternErrorKind::PortNotAllowed(port.to_string())));
        }
        let host_text = host_text.to_ascii_lowercase();
        let host = if host_text == "*" {
            HostPatternKind::Any
        } else if let Some(domain) = host_text.strip_prefix("*.") {
            if !valid_host_body(domain) {
                return Err(fail(PatternErrorKind::InvalidHost(domain.to_string())));
            }
            HostPatternKind::Subdomains(domain.to_string())
        } else {
            if !valid_host_body(&host_text) {
                return Err(fail(PatternErrorKind::InvalidHost(host_text.clone())));
            }
            HostPatternKind::Exact(host_text.clone())
        };
        Ok(Self {
            raw: input.to_string(),
            scheme,
            host,
            path: path.to_string(),
        })
    }

    /// The original pattern text.
    pub fn as_str(&self) -> &str {
        &self.raw
    }

    /// Whether this is the special `<all_urls>` pattern.
    pub fn is_all_urls(&self) -> bool {
        self.raw == "<all_urls>"
    }

    /// Whether this pattern grants access to `url`.
    ///
    /// The URL's origin is parsed with `gudea_security::origin::Origin`; an
    /// unparseable URL (an opaque origin, for example) does not match. Only
    /// the path component is glob-matched; query and fragment are ignored.
    pub fn matches_url(&self, url: &str) -> bool {
        let origin = match Origin::parse(url) {
            Ok(origin) => origin,
            Err(_) => return false,
        };
        self.scheme.matches(origin.scheme())
            && self.host.matches(origin.host())
            && glob_match(&self.path, url_path(url))
    }

    /// Whether this pattern has a concrete scheme and host that can be turned
    /// into an exact origin (used to derive capability scopes).
    pub fn exact_origin(&self) -> Option<Origin> {
        let (scheme, host) = match (&self.scheme, &self.host) {
            (SchemePattern::Exact(scheme), HostPatternKind::Exact(host)) => (scheme, host),
            _ => return None,
        };
        Origin::new(scheme, host, None).ok()
    }

    /// The registrable-domain scope for a single-scheme subdomain pattern.
    pub fn site_scope(&self) -> Option<(String, String)> {
        match (&self.scheme, &self.host) {
            (SchemePattern::Exact(scheme), HostPatternKind::Subdomains(domain)) => Some((
                scheme.clone(),
                gudea_security::origin::registrable_domain(domain),
            )),
            _ => None,
        }
    }
}

impl fmt::Display for HostPattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.raw)
    }
}

fn valid_host_body(host: &str) -> bool {
    !host.is_empty()
        && host.split('.').all(|label| {
            !label.is_empty()
                && label
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
}

fn url_path(url: &str) -> &str {
    let after_scheme = match url.find("://") {
        Some(index) => &url[index + 3..],
        None => return "/",
    };
    let start = match after_scheme.find('/') {
        Some(index) => index,
        None => return "/",
    };
    let tail = &after_scheme[start..];
    let end = tail.find(['?', '#']).unwrap_or(tail.len());
    &tail[..end]
}

/// Glob matching where `*` means any sequence of characters (including empty).
fn glob_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let mut pi = 0usize;
    let mut ti = 0usize;
    let mut star: Option<usize> = None;
    let mut star_text = 0usize;
    while ti < text.len() {
        if pi < pattern.len() && (pattern[pi] == text[ti] || pattern[pi] == '*') {
            if pattern[pi] == '*' {
                star = Some(pi);
                star_text = ti;
                pi += 1;
            } else {
                pi += 1;
                ti += 1;
            }
        } else if let Some(index) = star {
            pi = index + 1;
            star_text += 1;
            ti = star_text;
        } else {
            return false;
        }
    }
    while pi < pattern.len() && pattern[pi] == '*' {
        pi += 1;
    }
    pi == pattern.len()
}

/// Why manifest validation failed.
#[derive(Clone, Debug, PartialEq)]
pub enum ManifestErrorKind {
    Json(JsonError),
    MissingField(String),
    WrongType {
        expected: &'static str,
        found: &'static str,
    },
    UnsupportedManifestVersion(String),
    EmptyValue(String),
    UnknownPermission(String),
    DuplicatePermission(String),
    InvalidPattern(PatternError),
    InvalidFilePath(String),
    EmptyArray(&'static str),
    InvalidBackground(String),
}

/// A manifest validation error with its JSON field path.
#[derive(Clone, Debug, PartialEq)]
pub struct ManifestError {
    pub path: String,
    pub kind: ManifestErrorKind,
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = match &self.kind {
            ManifestErrorKind::Json(error) => error.to_string(),
            ManifestErrorKind::MissingField(field) => format!("missing required field {:?}", field),
            ManifestErrorKind::WrongType { expected, found } => {
                format!("expected {}, found {}", expected, found)
            }
            ManifestErrorKind::UnsupportedManifestVersion(value) => {
                format!("unsupported manifest_version {}", value)
            }
            ManifestErrorKind::EmptyValue(field) => format!("{:?} must not be empty", field),
            ManifestErrorKind::UnknownPermission(name) => format!("unknown permission {:?}", name),
            ManifestErrorKind::DuplicatePermission(name) => {
                format!("duplicate permission {:?}", name)
            }
            ManifestErrorKind::InvalidPattern(error) => error.to_string(),
            ManifestErrorKind::InvalidFilePath(path) => format!("invalid file path {:?}", path),
            ManifestErrorKind::EmptyArray(field) => format!("{:?} must not be empty", field),
            ManifestErrorKind::InvalidBackground(value) => {
                format!("invalid background entry {:?}", value)
            }
        };
        if self.path.is_empty() {
            write!(f, "{}", reason)
        } else {
            write!(f, "{}: {}", self.path, reason)
        }
    }
}

impl std::error::Error for ManifestError {}

/// One `content_scripts` entry: match patterns plus JS file paths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentScript {
    pub matches: Vec<HostPattern>,
    pub js: Vec<String>,
    unknown_fields: BTreeMap<String, Json>,
}

impl ContentScript {
    pub fn unknown_fields(&self) -> &BTreeMap<String, Json> {
        &self.unknown_fields
    }

    pub fn to_json(&self) -> Json {
        let mut map = self.unknown_fields.clone();
        map.insert(
            "matches".to_string(),
            Json::Array(
                self.matches
                    .iter()
                    .map(|p| Json::String(p.raw.clone()))
                    .collect(),
            ),
        );
        map.insert(
            "js".to_string(),
            Json::Array(self.js.iter().cloned().map(Json::String).collect()),
        );
        Json::Object(map)
    }

    fn from_json(value: &Json, path: &str) -> Result<Self, ManifestError> {
        let object = expect_object(value, path)?;
        let matches_json = required_array(object, "matches", path)?;
        if matches_json.is_empty() {
            return Err(error(
                path_child(path, "matches"),
                ManifestErrorKind::EmptyArray("matches"),
            ));
        }
        let mut matches = Vec::with_capacity(matches_json.len());
        for (index, item) in matches_json.iter().enumerate() {
            let item_path = path_index(&path_child(path, "matches"), index);
            let text = match item {
                Json::String(s) => s,
                other => {
                    return Err(error(
                        item_path,
                        ManifestErrorKind::WrongType {
                            expected: "string",
                            found: other.kind(),
                        },
                    ))
                }
            };
            let pattern = HostPattern::parse(text)
                .map_err(|kind| error(item_path, ManifestErrorKind::InvalidPattern(kind)))?;
            matches.push(pattern);
        }

        let js_json = required_array(object, "js", path)?;
        if js_json.is_empty() {
            return Err(error(
                path_child(path, "js"),
                ManifestErrorKind::EmptyArray("js"),
            ));
        }
        let mut js = Vec::with_capacity(js_json.len());
        for (index, item) in js_json.iter().enumerate() {
            let item_path = path_index(&path_child(path, "js"), index);
            let text = match item {
                Json::String(s) => s,
                other => {
                    return Err(error(
                        item_path,
                        ManifestErrorKind::WrongType {
                            expected: "string",
                            found: other.kind(),
                        },
                    ))
                }
            };
            validate_file_path(text).map_err(|_| {
                error(
                    item_path.clone(),
                    ManifestErrorKind::InvalidFilePath(text.clone()),
                )
            })?;
            js.push(text.clone());
        }

        let mut unknown_fields = BTreeMap::new();
        for (key, value) in object {
            if key != "matches" && key != "js" {
                unknown_fields.insert(key.clone(), value.clone());
            }
        }
        Ok(Self {
            matches,
            js,
            unknown_fields,
        })
    }
}

/// A fully validated manifest. Construct one with [`Manifest::parse`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub description: String,
    pub permissions: Vec<Permission>,
    pub host_permissions: Vec<HostPattern>,
    pub content_scripts: Vec<ContentScript>,
    pub background: Option<String>,
    unknown_fields: BTreeMap<String, Json>,
}

const KNOWN_FIELDS: &[&str] = &[
    "manifest_version",
    "name",
    "version",
    "description",
    "permissions",
    "host_permissions",
    "content_scripts",
    "background",
];

impl Manifest {
    /// Parses a manifest from JSON text.
    pub fn parse(input: &str) -> Result<Self, ManifestError> {
        let value = json::parse(input)
            .map_err(|kind| error(String::new(), ManifestErrorKind::Json(kind)))?;
        Self::from_json(&value)
    }

    /// Validates an already-parsed JSON value.
    pub fn from_json(value: &Json) -> Result<Self, ManifestError> {
        let object = expect_object(value, "")?;

        let version = object.get("manifest_version").ok_or_else(|| {
            error(
                "manifest_version".to_string(),
                ManifestErrorKind::MissingField("manifest_version".to_string()),
            )
        })?;
        match version {
            Json::Number(raw) if raw == "2" => {}
            Json::Number(raw) => {
                return Err(error(
                    "manifest_version".to_string(),
                    ManifestErrorKind::UnsupportedManifestVersion(raw.clone()),
                ))
            }
            other => {
                return Err(error(
                    "manifest_version".to_string(),
                    ManifestErrorKind::WrongType {
                        expected: "number",
                        found: other.kind(),
                    },
                ))
            }
        }

        let name = required_nonempty_string(object, "name", "")?;
        let manifest_version_text = required_nonempty_string(object, "version", "")?;
        let description = required_string(object, "description", "")?;

        let mut permissions = Vec::new();
        if let Some(items) = optional_array(object, "permissions", "")? {
            let base = "permissions".to_string();
            for (index, item) in items.iter().enumerate() {
                let item_path = path_index(&base, index);
                let text = match item {
                    Json::String(s) => s,
                    other => {
                        return Err(error(
                            item_path,
                            ManifestErrorKind::WrongType {
                                expected: "string",
                                found: other.kind(),
                            },
                        ))
                    }
                };
                let permission = Permission::from_name(text).ok_or_else(|| {
                    error(
                        item_path.clone(),
                        ManifestErrorKind::UnknownPermission(text.clone()),
                    )
                })?;
                if permissions.contains(&permission) {
                    return Err(error(
                        item_path,
                        ManifestErrorKind::DuplicatePermission(text.clone()),
                    ));
                }
                permissions.push(permission);
            }
        }

        let mut host_permissions = Vec::new();
        if let Some(items) = optional_array(object, "host_permissions", "")? {
            let base = "host_permissions".to_string();
            for (index, item) in items.iter().enumerate() {
                let item_path = path_index(&base, index);
                let text = match item {
                    Json::String(s) => s,
                    other => {
                        return Err(error(
                            item_path,
                            ManifestErrorKind::WrongType {
                                expected: "string",
                                found: other.kind(),
                            },
                        ))
                    }
                };
                let pattern = HostPattern::parse(text)
                    .map_err(|kind| error(item_path, ManifestErrorKind::InvalidPattern(kind)))?;
                host_permissions.push(pattern);
            }
        }

        let mut content_scripts = Vec::new();
        if let Some(items) = optional_array(object, "content_scripts", "")? {
            let base = "content_scripts".to_string();
            for (index, item) in items.iter().enumerate() {
                content_scripts.push(ContentScript::from_json(item, &path_index(&base, index))?);
            }
        }

        let background = match object.get("background") {
            Some(value) => Some(parse_background(value)?),
            None => None,
        };

        let mut unknown_fields = BTreeMap::new();
        for (key, value) in object {
            if !KNOWN_FIELDS.contains(&key.as_str()) {
                unknown_fields.insert(key.clone(), value.clone());
            }
        }

        Ok(Self {
            name,
            version: manifest_version_text,
            description,
            permissions,
            host_permissions,
            content_scripts,
            background,
            unknown_fields,
        })
    }

    /// Unknown top-level fields, preserved verbatim but never authoritative.
    pub fn unknown_fields(&self) -> &BTreeMap<String, Json> {
        &self.unknown_fields
    }

    pub fn has_unknown_field(&self, key: &str) -> bool {
        self.unknown_fields.contains_key(key)
    }

    /// All capability operations implied by this manifest's permissions.
    pub fn granted_operations(&self) -> BTreeSet<Operation> {
        self.permissions
            .iter()
            .flat_map(|permission| permission.operations().iter().copied())
            .collect()
    }

    /// Host patterns from both `host_permissions` and content scripts,
    /// de-duplicated by their raw text, in a stable order.
    pub fn host_access_patterns(&self) -> Vec<&HostPattern> {
        let mut seen = BTreeSet::new();
        let mut result = Vec::new();
        for pattern in self.host_permissions.iter().chain(
            self.content_scripts
                .iter()
                .flat_map(|script| script.matches.iter()),
        ) {
            if seen.insert(pattern.as_str()) {
                result.push(pattern);
            }
        }
        result
    }

    /// Re-serializes the manifest, including preserved unknown fields.
    pub fn to_json(&self) -> Json {
        let mut map = self.unknown_fields.clone();
        map.insert(
            "manifest_version".to_string(),
            Json::Number("2".to_string()),
        );
        map.insert("name".to_string(), Json::String(self.name.clone()));
        map.insert("version".to_string(), Json::String(self.version.clone()));
        map.insert(
            "description".to_string(),
            Json::String(self.description.clone()),
        );
        map.insert(
            "permissions".to_string(),
            Json::Array(
                self.permissions
                    .iter()
                    .map(|p| Json::String(p.as_str().to_string()))
                    .collect(),
            ),
        );
        map.insert(
            "host_permissions".to_string(),
            Json::Array(
                self.host_permissions
                    .iter()
                    .map(|p| Json::String(p.as_str().to_string()))
                    .collect(),
            ),
        );
        map.insert(
            "content_scripts".to_string(),
            Json::Array(
                self.content_scripts
                    .iter()
                    .map(ContentScript::to_json)
                    .collect(),
            ),
        );
        if let Some(script) = &self.background {
            map.insert("background".to_string(), Json::String(script.clone()));
        }
        Json::Object(map)
    }

    /// Serializes the manifest to compact JSON text.
    pub fn to_string_json(&self) -> String {
        json::stringify(&self.to_json())
    }
}

fn error(path: String, kind: ManifestErrorKind) -> ManifestError {
    ManifestError { path, kind }
}

fn path_child(base: &str, key: &str) -> String {
    if base.is_empty() {
        key.to_string()
    } else {
        format!("{}.{}", base, key)
    }
}

fn path_index(base: &str, index: usize) -> String {
    format!("{}[{}]", base, index)
}

fn expect_object<'a>(
    value: &'a Json,
    path: &str,
) -> Result<&'a BTreeMap<String, Json>, ManifestError> {
    value.as_object().ok_or_else(|| {
        error(
            path.to_string(),
            ManifestErrorKind::WrongType {
                expected: "object",
                found: value.kind(),
            },
        )
    })
}

fn required_string(
    object: &BTreeMap<String, Json>,
    key: &str,
    base: &str,
) -> Result<String, ManifestError> {
    let value = object.get(key).ok_or_else(|| {
        error(
            path_child(base, key),
            ManifestErrorKind::MissingField(key.to_string()),
        )
    })?;
    match value {
        Json::String(s) => Ok(s.clone()),
        other => Err(error(
            path_child(base, key),
            ManifestErrorKind::WrongType {
                expected: "string",
                found: other.kind(),
            },
        )),
    }
}

fn required_nonempty_string(
    object: &BTreeMap<String, Json>,
    key: &str,
    base: &str,
) -> Result<String, ManifestError> {
    let value = required_string(object, key, base)?;
    if value.trim().is_empty() {
        return Err(error(
            path_child(base, key),
            ManifestErrorKind::EmptyValue(key.to_string()),
        ));
    }
    Ok(value)
}

fn optional_array<'a>(
    object: &'a BTreeMap<String, Json>,
    key: &str,
    base: &str,
) -> Result<Option<&'a [Json]>, ManifestError> {
    match object.get(key) {
        None => Ok(None),
        Some(Json::Array(items)) => Ok(Some(items)),
        Some(other) => Err(error(
            path_child(base, key),
            ManifestErrorKind::WrongType {
                expected: "array",
                found: other.kind(),
            },
        )),
    }
}

fn required_array<'a>(
    object: &'a BTreeMap<String, Json>,
    key: &str,
    base: &str,
) -> Result<&'a [Json], ManifestError> {
    optional_array(object, key, base)?.ok_or_else(|| {
        error(
            path_child(base, key),
            ManifestErrorKind::MissingField(key.to_string()),
        )
    })
}

fn parse_background(value: &Json) -> Result<String, ManifestError> {
    match value {
        Json::String(s) => {
            validate_file_path(s).map_err(|_| {
                error(
                    "background".to_string(),
                    ManifestErrorKind::InvalidBackground(s.clone()),
                )
            })?;
            Ok(s.clone())
        }
        Json::Object(map) => {
            let script = map.get("script").ok_or_else(|| {
                error(
                    "background.script".to_string(),
                    ManifestErrorKind::MissingField("script".to_string()),
                )
            })?;
            match script {
                Json::String(s) => {
                    validate_file_path(s).map_err(|_| {
                        error(
                            "background.script".to_string(),
                            ManifestErrorKind::InvalidBackground(s.clone()),
                        )
                    })?;
                    Ok(s.clone())
                }
                other => Err(error(
                    "background.script".to_string(),
                    ManifestErrorKind::WrongType {
                        expected: "string",
                        found: other.kind(),
                    },
                )),
            }
        }
        other => Err(error(
            "background".to_string(),
            ManifestErrorKind::WrongType {
                expected: "string or object",
                found: other.kind(),
            },
        )),
    }
}

fn validate_file_path(path: &str) -> Result<(), ()> {
    if path.is_empty()
        || path.starts_with('/')
        || path.contains('\\')
        || path.chars().any(|c| c.is_control())
        || path
            .split('/')
            .any(|segment| segment.is_empty() || segment == "." || segment == "..")
    {
        Err(())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base(json_tail: &str) -> String {
        format!(
            "{{\"manifest_version\":2,\"name\":\"Demo\",\"version\":\"1.0.0\",\"description\":\"A demo\"{}}}",
            json_tail
        )
    }

    fn parse(tail: &str) -> Result<Manifest, ManifestError> {
        Manifest::parse(&base(tail))
    }

    #[test]
    fn accepts_minimal_valid_manifest() {
        let manifest = parse("").unwrap();
        assert_eq!(manifest.name, "Demo");
        assert_eq!(manifest.version, "1.0.0");
        assert_eq!(manifest.description, "A demo");
        assert!(manifest.permissions.is_empty());
        assert!(manifest.host_permissions.is_empty());
        assert!(manifest.content_scripts.is_empty());
        assert_eq!(manifest.background, None);
    }

    #[test]
    fn accepts_full_valid_manifest() {
        let manifest = parse(
            ",\"permissions\":[\"storage\",\"tabs\"],\
             \"host_permissions\":[\"https://*.example.com/*\"],\
             \"content_scripts\":[{\"matches\":[\"https://example.com/*\"],\"js\":[\"content/main.js\"]}],\
             \"background\":{\"script\":\"bg.js\"}",
        )
        .unwrap();
        assert_eq!(
            manifest.permissions,
            vec![Permission::Storage, Permission::Tabs]
        );
        assert_eq!(
            manifest.host_permissions[0].as_str(),
            "https://*.example.com/*"
        );
        assert_eq!(manifest.content_scripts[0].js, vec!["content/main.js"]);
        assert_eq!(manifest.background.as_deref(), Some("bg.js"));
    }

    #[test]
    fn accepts_background_as_plain_string() {
        let manifest = parse(",\"background\":\"bg/worker.js\"").unwrap();
        assert_eq!(manifest.background.as_deref(), Some("bg/worker.js"));
    }

    #[test]
    fn rejects_wrong_manifest_version() {
        let error = Manifest::parse("{\"manifest_version\":3,\"name\":\"X\"}").unwrap_err();
        assert_eq!(error.path, "manifest_version");
        assert!(matches!(
            error.kind,
            ManifestErrorKind::UnsupportedManifestVersion(ref v) if v == "3"
        ));
    }

    #[test]
    fn rejects_version_one_and_non_numeric_version() {
        let one = Manifest::parse(
            "{\"manifest_version\":1,\"name\":\"X\",\"version\":\"1\",\"description\":\"\"}",
        )
        .unwrap_err();
        assert_eq!(one.path, "manifest_version");
        let text = Manifest::parse(
            "{\"manifest_version\":\"2\",\"name\":\"X\",\"version\":\"1\",\"description\":\"\"}",
        )
        .unwrap_err();
        assert!(matches!(
            text.kind,
            ManifestErrorKind::WrongType {
                expected: "number",
                found: "string"
            }
        ));
    }

    #[test]
    fn reports_missing_and_empty_required_fields_with_paths() {
        let missing =
            Manifest::parse("{\"manifest_version\":2,\"version\":\"1\",\"description\":\"\"}")
                .unwrap_err();
        assert_eq!(missing.path, "name");
        assert_eq!(
            missing.kind,
            ManifestErrorKind::MissingField("name".to_string())
        );

        let empty = Manifest::parse(
            "{\"manifest_version\":2,\"name\":\"   \",\"version\":\"1\",\"description\":\"\"}",
        )
        .unwrap_err();
        assert_eq!(empty.path, "name");
        assert_eq!(
            empty.kind,
            ManifestErrorKind::EmptyValue("name".to_string())
        );
    }

    #[test]
    fn rejects_unknown_permission_with_field_path() {
        let error = parse(",\"permissions\":[\"storage\",\"root-access\"]").unwrap_err();
        assert_eq!(error.path, "permissions[1]");
        assert_eq!(
            error.kind,
            ManifestErrorKind::UnknownPermission("root-access".to_string())
        );
    }

    #[test]
    fn rejects_duplicate_permission_with_field_path() {
        let error = parse(",\"permissions\":[\"storage\",\"storage\"]").unwrap_err();
        assert_eq!(error.path, "permissions[1]");
        assert_eq!(
            error.kind,
            ManifestErrorKind::DuplicatePermission("storage".to_string())
        );
    }

    #[test]
    fn rejects_wrong_field_types() {
        let error = parse(",\"permissions\":\"storage\"").unwrap_err();
        assert_eq!(
            error.kind,
            ManifestErrorKind::WrongType {
                expected: "array",
                found: "string"
            }
        );
        let error = parse(",\"permissions\":[7]").unwrap_err();
        assert_eq!(
            error.kind,
            ManifestErrorKind::WrongType {
                expected: "string",
                found: "number"
            }
        );
    }

    #[test]
    fn rejects_invalid_host_patterns_with_field_paths() {
        let error = parse(",\"host_permissions\":[\"https://example.com:8080/*\"]").unwrap_err();
        assert_eq!(error.path, "host_permissions[0]");
        assert!(matches!(
            error.kind,
            ManifestErrorKind::InvalidPattern(ref p)
                if p.kind == PatternErrorKind::PortNotAllowed("8080".to_string())
        ));

        let error = parse(",\"host_permissions\":[\"file:///*\"]").unwrap_err();
        assert!(matches!(
            error.kind,
            ManifestErrorKind::InvalidPattern(ref p)
                if p.kind == PatternErrorKind::UnsupportedFilePattern
        ));
    }

    #[test]
    fn rejects_missing_content_script_fields() {
        let error = parse(",\"content_scripts\":[{\"js\":[\"a.js\"]}]").unwrap_err();
        assert_eq!(error.path, "content_scripts[0].matches");
        assert_eq!(
            error.kind,
            ManifestErrorKind::MissingField("matches".to_string())
        );

        let error = parse(",\"content_scripts\":[{\"matches\":[\"https://x.test/*\"],\"js\":[]}]")
            .unwrap_err();
        assert_eq!(error.path, "content_scripts[0].js");
        assert_eq!(error.kind, ManifestErrorKind::EmptyArray("js"));
    }

    #[test]
    fn rejects_path_traversal_in_script_files() {
        let error = parse(
            ",\"content_scripts\":[{\"matches\":[\"https://x.test/*\"],\"js\":[\"../evil.js\"]}]",
        )
        .unwrap_err();
        assert_eq!(error.path, "content_scripts[0].js[0]");
        assert_eq!(
            error.kind,
            ManifestErrorKind::InvalidFilePath("../evil.js".to_string())
        );
    }

    #[test]
    fn unknown_fields_are_preserved_but_not_authoritative() {
        let manifest = parse(
            ",\"admin\":true,\"permissions_extra\":[\"clipboardRead\"],\
             \"content_scripts\":[{\"matches\":[\"https://x.test/*\"],\"js\":[\"a.js\"],\"run_at\":\"later\"}]",
        )
        .unwrap();
        assert!(manifest.has_unknown_field("admin"));
        assert!(manifest.has_unknown_field("permissions_extra"));
        assert_eq!(
            manifest.content_scripts[0].unknown_fields().get("run_at"),
            Some(&Json::String("later".to_string()))
        );
        assert!(manifest.permissions.is_empty());
        assert!(manifest.granted_operations().is_empty());

        let text = manifest.to_string_json();
        let reparsed = Manifest::parse(&text).unwrap();
        assert_eq!(reparsed, manifest);
    }

    #[test]
    fn known_fields_cannot_be_shadowed_by_unknown_fields_on_reserialize() {
        let manifest = parse(",\"x\":1").unwrap();
        let json = manifest.to_json();
        assert_eq!(
            json.get("manifest_version"),
            Some(&Json::Number("2".to_string()))
        );
        assert_eq!(json.get("x"), Some(&Json::Number("1".to_string())));
    }

    #[test]
    fn host_access_patterns_are_deduplicated_and_stable() {
        let manifest = parse(
            ",\"host_permissions\":[\"https://a.test/*\"],\
             \"content_scripts\":[{\"matches\":[\"https://a.test/*\",\"https://b.test/*\"],\"js\":[\"a.js\"]}]",
        )
        .unwrap();
        let patterns = manifest.host_access_patterns();
        assert_eq!(
            patterns.iter().map(|p| p.as_str()).collect::<Vec<_>>(),
            vec!["https://a.test/*", "https://b.test/*"]
        );
    }

    #[test]
    fn permission_operation_mapping_is_explicit() {
        assert_eq!(
            Permission::Storage.operations(),
            &[Operation::StorageRead, Operation::StorageWrite]
        );
        assert_eq!(Permission::Scripting.operations(), &[Operation::WriteDom]);
        assert!(Permission::Geolocation.operations().is_empty());
        assert_eq!(
            Permission::from_name("clipboardRead"),
            Some(Permission::ClipboardRead)
        );
        assert_eq!(Permission::from_name("ClipboardRead"), None);
        // The `FromStr` trait implementation agrees with `from_name`.
        assert_eq!(
            "clipboardRead".parse::<Permission>(),
            Ok(Permission::ClipboardRead)
        );
        assert_eq!(
            "ClipboardRead".parse::<Permission>(),
            Err(UnknownPermission("ClipboardRead".to_string()))
        );
    }

    #[test]
    fn sync_permission_is_known_and_read_only() {
        let manifest = parse(",\"permissions\":[\"sync\"]").unwrap();
        assert_eq!(manifest.permissions, vec![Permission::SyncCapability]);
        assert_eq!(
            Permission::SyncCapability.operations(),
            &[Operation::StorageRead]
        );
        assert_eq!(
            Permission::from_name("sync"),
            Some(Permission::SyncCapability)
        );
        assert!(ALL_PERMISSIONS.contains(&Permission::SyncCapability));
        // Misspelled variants are not recognized.
        assert_eq!(Permission::from_name("syncCapability"), None);
        assert!(parse(",\"permissions\":[\"syncCapability\"]").is_err());
    }

    #[test]
    fn invalid_json_reports_error_kind_and_root_path() {
        let error = Manifest::parse("{").unwrap_err();
        assert_eq!(error.path, "");
        assert!(matches!(error.kind, ManifestErrorKind::Json(_)));
    }
}
