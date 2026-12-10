//! Runtime content-script execution over a shared [`gudea_webapi::Runtime`].
//!
//! This module is the *integration* layer that the rest of `gudea-extensions`
//! deliberately avoided: [`ContentScriptRunner`] selects content scripts with
//! the existing [`ContentScriptMatcher`], asks a caller-supplied source
//! provider for each file's JavaScript, and evaluates it with
//! [`Runtime::eval`].
//!
//! # Shared and separate global environments (important, non-goal)
//!
//! By default scripts are evaluated in the **same** [`gudea_webapi::Runtime`]
//! instance as the page, so top-level declarations share one global
//! environment. [`World::Isolated`] instead gives each extension a fresh
//! interpreter via [`Runtime::isolated_from`] over the same shared DOM,
//! console, timers, storage and event registry. This avoids global-name
//! collisions between page and extension scripts. Isolation is real at the
//! *data* level: each isolated runtime owns its own globals and its own
//! `window` object (see `gudea_webapi::Runtime::isolated_from`), so a script
//! mutating its isolated globals/`window` cannot touch the page's — and two
//! extensions' isolated worlds cannot see each other's mutations.
//!
//! Even in isolated mode this is **not** a JavaScript realm or a security
//! boundary: wrapper objects, console, timers, events and storage are shared,
//! and DOM mutations remain visible to the page. The permission decision made
//! here is a **host-side gate** deciding *whether* a script is injected; it
//! does not sandbox the script after injection. The only extension API
//! surface installed is the minimal `chrome.runtime` described below; there
//! is no `browser.*` object and no messaging/storage extension API.
//!
//! # Permissions and auditing
//!
//! Every candidate file is gated by [`ExtensionRegistry::check_content_script_access`],
//! which denies unless the extension is installed, enabled and declares a
//! matching `content_scripts` entry naming that file. Every decision, allow or
//! deny, is appended to the registry's audit log as
//! [`AuditAction::ContentScriptExecution`](crate::registry::AuditAction::ContentScriptExecution).
//! A script that throws is reported with its extension id and does not stop
//! later scripts.
//!
//! # `document.currentScript`-like data hint
//!
//! The engine has no real `document.currentScript`. Without any engine or
//! webapi change, the runner sets a best-effort data property before each
//! evaluation: `document.__gudeaCurrentScript = { extension, file, url }`.
//! Around the evaluation the runner *saves* any pre-existing value of that
//! property (and of the `chrome` global, below) into a stash variable, and
//! afterwards — on the **same runtime the script ran on**, and whether the
//! script succeeded or threw — restores the saved value, or deletes the
//! property / clears the global when there was none. In
//! [`World::Isolated`] mode nothing is ever installed on, or deleted from,
//! the page runtime, so an isolated run leaves the page's `window`, globals
//! and document properties exactly as they were. It is a plain JS value,
//! observable only for the duration of that script's synchronous evaluation;
//! treat it as a diagnostic hint, **not** as a trusted identity or as the
//! standard API. Disable it with
//! [`ContentScriptRunner::with_current_script_hint`] (when disabled the
//! runner does not touch the hint property at all).
//!
//! # Minimal `chrome.runtime`
//!
//! During each content script's synchronous evaluation — in both worlds —
//! the runner additionally installs a minimal `chrome.runtime` object on the
//! target runtime (as the bare `chrome` global and as `window.chrome`):
//! `chrome.runtime.id` is the extension's id string (e.g. `"ext-1"`), and
//! `chrome.runtime.getURL(path)` returns
//! `chrome-extension://<extension-id>/<path>` with safe joining: the input
//! is always treated as a path relative to the extension root, empty and
//! `.` segments are dropped (so leading and repeated slashes collapse), and
//! any `..` segment — or a non-string argument — throws a `TypeError`
//! instead of being silently normalized away (the *reject* policy; see the
//! tests). That is the whole surface: no messaging, storage, tabs or other
//! `chrome.*`/`browser.*` APIs. Like the hint, the object is removed (and
//! any pre-existing page `chrome` value restored) when the script finishes,
//! so it is never left behind on the hosting runtime.
//!
//! Console output is attributed by slicing the shared captured-console buffer
//! around each `eval`, so lines written during a script are credited to the
//! extension that contributed it. Only lines written synchronously during
//! `eval` are captured (timer callbacks run later, when the embedder pumps the
//! runtime).

use std::collections::{BTreeMap, BTreeSet};

use gudea_webapi::Runtime;

use crate::matcher::ContentScriptMatcher;
use crate::registry::{Decision, ExtensionId, ExtensionRegistry};

/// Key that uniquely identifies one execution attempt.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct ExecutionKey {
    url: String,
    extension: u64,
    file: String,
}

/// Outcome of one matched content-script file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScriptOutcome {
    /// Source was loaded and evaluated without a JavaScript error.
    Executed,
    /// Skipped: this `(url, extension, file)` already ran in this runner.
    Duplicate,
    /// Denied by the permission decision (recorded in the registry audit log).
    Denied(Decision),
    /// The source provider returned `None` for the file path.
    MissingSource,
    /// `Runtime::eval` failed. The message includes the extension id and file.
    Error(String),
}

impl ScriptOutcome {
    pub fn is_executed(&self) -> bool {
        matches!(self, ScriptOutcome::Executed)
    }

    pub fn is_error(&self) -> bool {
        matches!(self, ScriptOutcome::Error(_))
    }
}

/// One file's execution attempt, with the extension that contributed it and
/// the console lines it produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptRun {
    pub extension: ExtensionId,
    pub file: String,
    pub outcome: ScriptOutcome,
    /// Console lines written synchronously by this script during evaluation.
    pub console: Vec<String>,
}

impl ScriptRun {
    /// The stable audit/report key for this run.
    pub fn key(&self) -> (ExtensionId, &str) {
        (self.extension, &self.file)
    }
}

/// Result of one [`ContentScriptRunner::run`] call, in deterministic order
/// (extension id ascending, then file path ascending within an extension).
#[derive(Clone, Debug, Default)]
pub struct RunReport {
    pub url: String,
    pub runs: Vec<ScriptRun>,
}

impl RunReport {
    pub fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    pub fn len(&self) -> usize {
        self.runs.len()
    }

    pub fn executed_count(&self) -> usize {
        self.runs.iter().filter(|r| r.outcome.is_executed()).count()
    }

    pub fn error_count(&self) -> usize {
        self.runs.iter().filter(|r| r.outcome.is_error()).count()
    }

    pub fn denied_count(&self) -> usize {
        self.runs
            .iter()
            .filter(|r| matches!(r.outcome, ScriptOutcome::Denied(_)))
            .count()
    }

    /// All console lines, in execution order.
    pub fn all_console(&self) -> Vec<String> {
        self.runs
            .iter()
            .flat_map(|run| run.console.iter().cloned())
            .collect()
    }

    /// Console lines grouped by the extension that produced them.
    ///
    /// This is the "per-extension console output" projection: because all
    /// scripts share one runtime console buffer, output is separated by
    /// attributing each script's slice to its contributing extension.
    pub fn console_by_extension(&self) -> BTreeMap<ExtensionId, Vec<String>> {
        let mut map: BTreeMap<ExtensionId, Vec<String>> = BTreeMap::new();
        for run in &self.runs {
            if !run.console.is_empty() {
                map.entry(run.extension)
                    .or_default()
                    .extend(run.console.iter().cloned());
            }
        }
        map
    }
}

/// Where an extension's content scripts are evaluated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum World {
    /// The page's own interpreter (legacy behaviour; default).
    Shared,
    /// A fresh interpreter per extension over the shared host state.
    Isolated,
}

/// Executes permissioned content scripts in a caller-supplied runtime.
///
/// The runner remembers which `(url, extension, file)` triples it has already
/// executed so a second `run` for the same page does not inject them again.
/// Call [`ContentScriptRunner::reset`] or [`ContentScriptRunner::forget_url`]
/// to allow re-execution.
#[derive(Clone, Debug)]
pub struct ContentScriptRunner {
    current_script_hint: bool,
    world: World,
    executed: BTreeSet<ExecutionKey>,
}

impl Default for ContentScriptRunner {
    fn default() -> Self {
        Self {
            current_script_hint: true,
            world: World::Shared,
            executed: BTreeSet::new(),
        }
    }
}

impl ContentScriptRunner {
    pub fn new() -> Self {
        Self::default()
    }

    /// Enable or disable the `document.__gudeaCurrentScript` data hint.
    /// Enabled by default.
    pub fn with_current_script_hint(mut self, enabled: bool) -> Self {
        self.current_script_hint = enabled;
        self
    }

    /// Whether the current-script data hint is enabled.
    pub fn current_script_hint(&self) -> bool {
        self.current_script_hint
    }

    /// Choose the global environment used for content-script evaluation.
    /// Defaults to [`World::Shared`].
    pub fn with_world(mut self, world: World) -> Self {
        self.world = world;
        self
    }

    /// The configured evaluation environment.
    pub fn world(&self) -> World {
        self.world
    }

    /// Forget every recorded execution, allowing all scripts to run again.
    pub fn reset(&mut self) {
        self.executed.clear();
    }

    /// Forget recorded executions for one URL only.
    pub fn forget_url(&mut self, url: &str) {
        self.executed.retain(|key| key.url != url);
    }

    /// Whether `(url, extension, file)` has already been executed here.
    pub fn has_run(&self, url: &str, extension: ExtensionId, file: &str) -> bool {
        self.executed.contains(&ExecutionKey {
            url: url.to_string(),
            extension: extension.as_u64(),
            file: file.to_string(),
        })
    }

    pub fn executed_count(&self) -> usize {
        self.executed.len()
    }

    /// Selects, authorizes and evaluates content scripts for `url`.
    ///
    /// `registry` is mutable because each authorization decision is audited.
    /// `runtime` is the page runtime. In [`World::Isolated`] mode each
    /// extension gets a fresh interpreter over the same host state (see
    /// [`Runtime::isolated_from`]); this is not a security realm. `source`
    /// maps a manifest-relative script path to its JavaScript text (return
    /// `None` when the source is unavailable).
    pub fn run<F>(
        &mut self,
        registry: &mut ExtensionRegistry,
        url: &str,
        runtime: &mut Runtime,
        source: F,
    ) -> RunReport
    where
        F: Fn(&str) -> Option<String>,
    {
        // Build a candidate set from *all* installed extensions (not just
        // enabled ones) so disabled extensions are still considered and their
        // denial is audited explicitly. Extensions with no matching
        // content_scripts entry produce no candidates at all.
        let mut matcher = ContentScriptMatcher::new();
        for id in registry.ids() {
            if let Some(extension) = registry.get(id) {
                matcher.add(id, &extension.manifest);
            }
        }
        let matched = matcher.match_url(url);

        // One separate global environment per extension, created from the
        // page runtime so the host state (DOM, console, timers, storage) stays
        // shared. Built up front so the evaluation loop needs no borrow of
        // `runtime` while choosing its target.
        let mut worlds: BTreeMap<ExtensionId, Runtime> = BTreeMap::new();
        if self.world == World::Isolated {
            for id in registry.ids() {
                worlds.insert(id, runtime.isolated_from());
            }
        }

        let mut report = RunReport {
            url: url.to_string(),
            runs: Vec::new(),
        };

        for script in matched.matches {
            let extension = script.extension;
            for file in script.js {
                let key = ExecutionKey {
                    url: url.to_string(),
                    extension: extension.as_u64(),
                    file: file.clone(),
                };

                // 1. Duplicate-run prevention (no audit entry for a no-op).
                if self.executed.contains(&key) {
                    report.runs.push(ScriptRun {
                        extension,
                        file,
                        outcome: ScriptOutcome::Duplicate,
                        console: Vec::new(),
                    });
                    continue;
                }

                // 2. Permission decision + audit (every decision is recorded).
                let decision = registry.check_content_script_access(extension, url, &file);
                if decision.is_denied() {
                    report.runs.push(ScriptRun {
                        extension,
                        file,
                        outcome: ScriptOutcome::Denied(decision),
                        console: Vec::new(),
                    });
                    continue;
                }

                // 3. Load source. A missing source is not an execution, so it
                //    is not marked as run and may be retried later.
                let text = match source(&file) {
                    Some(text) => text,
                    None => {
                        report.runs.push(ScriptRun {
                            extension,
                            file,
                            outcome: ScriptOutcome::MissingSource,
                            console: Vec::new(),
                        });
                        continue;
                    }
                };

                // 4. From here on it is a real execution attempt.
                self.executed.insert(key);

                let console_before = runtime.console().len();
                let target = match self.world {
                    World::Shared => &mut *runtime,
                    World::Isolated => worlds
                        .get_mut(&extension)
                        .expect("isolated world was not created for a matched extension"),
                };
                // Install the data hint (unless disabled) and the minimal
                // `chrome.runtime` on the *target* runtime only, saving any
                // pre-existing page values first. In isolated mode the page
                // runtime is never touched here.
                let _ = target.eval(&install_extension_globals(
                    extension,
                    &file,
                    url,
                    self.current_script_hint,
                ));
                let result = target.eval(&text);
                // Always clean up on the same target runtime — including
                // when the script threw (`result` is `Err`): restore the
                // saved hint/`chrome` values, or remove/clear them when
                // there was no pre-existing value. (Previously this deletion
                // ran on the page runtime even in isolated mode, which both
                // left the hint behind in the isolated world and could
                // delete a page-owned hint property.) Cleanup runs before
                // the console snapshot below (it emits no console output);
                // that ordering is also what releases the mutable borrow of
                // the target for the shared `runtime.console()` read.
                let _ = target.eval(&cleanup_extension_globals(self.current_script_hint));
                let console_after = runtime.console();
                let console = if console_after.len() > console_before {
                    console_after[console_before..].to_vec()
                } else {
                    Vec::new()
                };

                let outcome = match result {
                    Ok(_) => ScriptOutcome::Executed,
                    Err(error) => {
                        ScriptOutcome::Error(format!("{} {} failed: {}", extension, file, error))
                    }
                };
                report.runs.push(ScriptRun {
                    extension,
                    file,
                    outcome,
                    console,
                });
            }
        }

        report
    }
}

/// Name of the stash global holding the pre-existing hint/`chrome` values
/// for the duration of one script evaluation. It is cleared back to
/// `undefined` by [`cleanup_extension_globals`]; a script that overwrites it
/// only degrades cleanup to the safe defaults (clear `chrome`, delete the
/// hint), never to touching a different runtime.
const SAVED_STATE_KEY: &str = "__gudeaContentScriptSaved";

/// Builds the snippet evaluated on the *target* runtime immediately before
/// a content script: save any pre-existing `chrome`/`window.chrome`/hint
/// values into the stash, install the best-effort
/// `document.currentScript`-like data hint (unless disabled), and install
/// the minimal `chrome.runtime` (`id` + `getURL`) as the bare `chrome`
/// global and as `window.chrome`.
fn install_extension_globals(
    extension: ExtensionId,
    file: &str,
    url: &str,
    hint_enabled: bool,
) -> String {
    let mut out = String::new();
    // When the hint is disabled the stash does not even read the hint
    // property, matching the documented "not touched at all" behaviour.
    let (had_hint, hint_value) = if hint_enabled {
        (
            "\"__gudeaCurrentScript\" in document",
            "document.__gudeaCurrentScript",
        )
    } else {
        ("false", "undefined")
    };
    out.push_str(&format!(
        "{key} = {{ \
           hadChrome: typeof chrome !== \"undefined\", \
           chrome: typeof chrome !== \"undefined\" ? chrome : undefined, \
           hadWindowChrome: \"chrome\" in window, \
           windowChrome: window.chrome, \
           hadHint: {had_hint}, \
           hint: {hint_value} \
         }};\n",
        key = SAVED_STATE_KEY,
        had_hint = had_hint,
        hint_value = hint_value,
    ));
    if hint_enabled {
        out.push_str(&format!(
            "document.__gudeaCurrentScript = {{ extension: {}, file: {}, url: {} }};\n",
            js_string_literal(&extension.to_string()),
            js_string_literal(file),
            js_string_literal(url),
        ));
    }
    // Minimal chrome.runtime. getURL policy (reject, do not normalize):
    // the argument must be a string; it is split on '/', any '..' segment
    // throws a TypeError, and empty/'.' segments are dropped, so the
    // result is always `chrome-extension://<id>/<joined>` under the
    // extension root — a leading '/' (or repeated slashes) collapses away.
    let base = js_string_literal(&format!("chrome-extension://{}/", extension));
    out.push_str(&format!(
        "chrome = {{ runtime: {{ \
           id: {id}, \
           getURL: function (path) {{ \
             if (typeof path !== \"string\") {{ \
               throw new TypeError(\"chrome.runtime.getURL requires a string path\"); \
             }} \
             var parts = path.split(\"/\"); \
             var out = []; \
             for (var i = 0; i < parts.length; i++) {{ \
               var seg = parts[i]; \
               if (seg === \"..\") {{ \
                 throw new TypeError(\"chrome.runtime.getURL path must not contain '..' segments\"); \
               }} \
               if (seg === \"\" || seg === \".\") {{ continue; }} \
               out.push(seg); \
             }} \
             return {base} + out.join(\"/\"); \
           }} \
         }} }};\n",
        id = js_string_literal(&extension.to_string()),
        base = base,
    ));
    out.push_str("window.chrome = chrome;\n");
    out
}

/// Builds the snippet evaluated on the *same target runtime* immediately
/// after a content script — whether it succeeded or threw. Restores the
/// stashed pre-existing `chrome`/`window.chrome` values (or clears them
/// when there were none) and, when the hint is enabled, restores the
/// stashed hint property (or deletes it). When the hint is disabled the
/// hint property is not touched at all. If the stash was cleared or
/// replaced by the script, cleanup falls back to those same safe defaults.
fn cleanup_extension_globals(hint_enabled: bool) -> String {
    let hint_restore = if hint_enabled {
        format!(
            "if ({key}.hadHint) {{ document.__gudeaCurrentScript = {key}.hint; }} \
             else {{ delete document.__gudeaCurrentScript; }}\n",
            key = SAVED_STATE_KEY,
        )
    } else {
        String::new()
    };
    let hint_delete = if hint_enabled {
        "delete document.__gudeaCurrentScript;\n".to_string()
    } else {
        String::new()
    };
    format!(
        "if (typeof {key} === \"object\" && {key} !== null) {{\n\
           if ({key}.hadChrome) {{ chrome = {key}.chrome; }} else {{ chrome = undefined; }}\n\
           if ({key}.hadWindowChrome) {{ window.chrome = {key}.windowChrome; }} \
           else {{ delete window.chrome; }}\n\
           {hint_restore}\
           {key} = undefined;\n\
         }} else {{\n\
           chrome = undefined;\n\
           delete window.chrome;\n\
           {hint_delete}\
         }}\n",
        key = SAVED_STATE_KEY,
        hint_restore = hint_restore,
        hint_delete = hint_delete,
    )
}

/// Quotes `input` as a JS double-quoted string literal.
fn js_string_literal(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 2);
    out.push('"');
    for c in input.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Manifest;
    use crate::registry::AuditAction;

    const PAGE: &str = "https://example.com/page?q=1";

    fn manifest(content_scripts: &str, extra: &str) -> Manifest {
        Manifest::parse(&format!(
            "{{\"manifest_version\":2,\"name\":\"M\",\"version\":\"1\",\"description\":\"d\"{}{}}}",
            extra, content_scripts
        ))
        .unwrap()
    }

    /// Manifest with one content-script entry: `matches` / `js` are JSON arrays
    /// (already including their square brackets).
    fn scripted(matches: &str, js: &str, extra: &str) -> Manifest {
        manifest(
            &format!(
                ",\"content_scripts\":[{{\"matches\":{},\"js\":{}}}]",
                matches, js
            ),
            extra,
        )
    }

    fn install(
        registry: &mut ExtensionRegistry,
        matches: &str,
        js: &str,
        enabled: bool,
    ) -> ExtensionId {
        let id = registry.install(scripted(matches, js, ""));
        if enabled {
            registry.enable(id).unwrap();
        }
        id
    }

    fn source_map(entries: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let owned: Vec<(String, String)> = entries
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        move |path: &str| {
            owned
                .iter()
                .find(|(k, _)| k == path)
                .map(|(_, v)| v.clone())
        }
    }

    fn debug(rt: &mut Runtime, expression: &str) -> String {
        rt.eval(expression)
            .unwrap_or_else(|e| panic!("eval failed: {e}"))
            .to_debug_string()
    }

    // ---- 1. matching URLs -------------------------------------------------

    #[test]
    fn exact_match_runs_script() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let src = source_map(&[("a.js", "console.log('ran');")]);
        let report = ContentScriptRunner::new().run(&mut registry, PAGE, &mut rt, src);
        assert_eq!(report.executed_count(), 1);
        assert_eq!(rt.console(), vec!["ran"]);
    }

    #[test]
    fn non_matching_url_runs_nothing() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let src = source_map(&[("a.js", "console.log('ran');")]);
        let report =
            ContentScriptRunner::new().run(&mut registry, "https://other.test/", &mut rt, src);
        assert!(report.is_empty());
        assert!(rt.console().is_empty());
    }

    #[test]
    fn subdomain_wildcard_matches() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://*.example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let src = source_map(&[("a.js", "console.log('sub');")]);
        let report = ContentScriptRunner::new().run(
            &mut registry,
            "https://news.example.com/x",
            &mut rt,
            src,
        );
        assert_eq!(report.executed_count(), 1);
        assert_eq!(rt.console(), vec!["sub"]);
    }

    #[test]
    fn all_urls_matches_any_hierarchical_url() {
        let mut registry = ExtensionRegistry::new();
        install(&mut registry, "[\"<all_urls>\"]", "[\"a.js\"]", true);
        let mut rt = Runtime::new();
        let src = source_map(&[("a.js", "console.log('all');")]);
        let report =
            ContentScriptRunner::new().run(&mut registry, "http://localhost:8080/p", &mut rt, src);
        assert_eq!(report.executed_count(), 1);
    }

    #[test]
    fn path_wildcard_and_query_ignored() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/foo/*/bar\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let src = source_map(&[("a.js", "console.log('path');")]);
        let report = ContentScriptRunner::new().run(
            &mut registry,
            "https://example.com/foo/x/bar?q=1#h",
            &mut rt,
            src,
        );
        assert_eq!(report.executed_count(), 1);
        let mut rt2 = Runtime::new();
        let report2 = ContentScriptRunner::new().run(
            &mut registry,
            "https://example.com/foo/x/baz",
            &mut rt2,
            source_map(&[("a.js", "console.log('x');")]),
        );
        assert!(report2.is_empty());
    }

    #[test]
    fn scheme_mismatch_does_not_run() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let report = ContentScriptRunner::new().run(
            &mut registry,
            "http://example.com/",
            &mut rt,
            source_map(&[("a.js", "console.log('x');")]),
        );
        assert!(report.is_empty());
    }

    #[test]
    fn multiple_patterns_one_matches() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://a.test/*\",\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let report = ContentScriptRunner::new().run(
            &mut registry,
            PAGE,
            &mut rt,
            source_map(&[("a.js", "console.log('x');")]),
        );
        assert_eq!(report.executed_count(), 1);
    }

    #[test]
    fn invalid_url_selects_nothing() {
        let mut registry = ExtensionRegistry::new();
        install(&mut registry, "[\"<all_urls>\"]", "[\"a.js\"]", true);
        let mut rt = Runtime::new();
        let report = ContentScriptRunner::new().run(
            &mut registry,
            "data:text/html,hi",
            &mut rt,
            source_map(&[("a.js", "console.log('x');")]),
        );
        assert!(report.is_empty());
    }

    // ---- 2. permission denial --------------------------------------------

    #[test]
    fn extension_without_content_scripts_never_runs() {
        let mut registry = ExtensionRegistry::new();
        let id = registry.install(manifest(
            "",
            ",\"host_permissions\":[\"https://example.com/*\"]",
        ));
        registry.enable(id).unwrap();
        let mut rt = Runtime::new();
        let report = ContentScriptRunner::new().run(
            &mut registry,
            PAGE,
            &mut rt,
            source_map(&[("a.js", "console.log('x');")]),
        );
        assert!(report.is_empty());
        assert!(rt.console().is_empty());
    }

    #[test]
    fn host_permissions_alone_do_not_grant_execution() {
        // A host_permissions entry for the URL plus a content_scripts entry for
        // a *different* URL: no execution on PAGE.
        let mut registry = ExtensionRegistry::new();
        let id = registry.install(scripted(
            "[\"https://other.test/*\"]",
            "[\"a.js\"]",
            ",\"host_permissions\":[\"https://example.com/*\"]",
        ));
        registry.enable(id).unwrap();
        let mut rt = Runtime::new();
        let report = ContentScriptRunner::new().run(
            &mut registry,
            PAGE,
            &mut rt,
            source_map(&[("a.js", "console.log('x');")]),
        );
        assert!(report.is_empty());
    }

    #[test]
    fn every_decision_is_audited_as_content_script_execution() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        ContentScriptRunner::new().run(
            &mut registry,
            PAGE,
            &mut rt,
            source_map(&[("a.js", "console.log('x');")]),
        );
        let entries: Vec<_> = registry
            .audit_log()
            .iter()
            .filter(|e| e.is_content_script_execution())
            .collect();
        assert_eq!(entries.len(), 1);
        assert!(entries[0].decision().unwrap().is_allowed());
        match &entries[0].action {
            AuditAction::ContentScriptExecution {
                url,
                file,
                decision,
            } => {
                assert_eq!(url, PAGE);
                assert_eq!(file, "a.js");
                assert_eq!(*decision, Decision::Allow);
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn denied_decision_is_audited() {
        let mut registry = ExtensionRegistry::new();
        let id = install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            false,
        );
        let mut rt = Runtime::new();
        ContentScriptRunner::new().run(&mut registry, PAGE, &mut rt, source_map(&[]));
        let entries: Vec<_> = registry
            .audit_log()
            .iter()
            .filter(|e| e.is_content_script_execution())
            .collect();
        assert_eq!(entries.len(), 1);
        assert!(entries[0].decision().unwrap().is_denied());
        assert_eq!(entries[0].extension, Some(id));
    }

    #[test]
    fn denied_run_is_reported_with_decision() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            false,
        );
        let mut rt = Runtime::new();
        let report = ContentScriptRunner::new().run(&mut registry, PAGE, &mut rt, source_map(&[]));
        assert_eq!(report.denied_count(), 1);
        assert!(matches!(report.runs[0].outcome, ScriptOutcome::Denied(_)));
    }

    // ---- 3. disabled / uninstalled ---------------------------------------

    #[test]
    fn disabled_extension_never_runs() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            false,
        );
        let mut rt = Runtime::new();
        let report = ContentScriptRunner::new().run(
            &mut registry,
            PAGE,
            &mut rt,
            source_map(&[("a.js", "console.log('bad');")]),
        );
        assert_eq!(report.executed_count(), 0);
        assert!(rt.console().is_empty());
    }

    #[test]
    fn uninstalled_extension_never_runs() {
        let mut registry = ExtensionRegistry::new();
        let id = install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        registry.uninstall(id).unwrap();
        let mut rt = Runtime::new();
        let report = ContentScriptRunner::new().run(
            &mut registry,
            PAGE,
            &mut rt,
            source_map(&[("a.js", "console.log('bad');")]),
        );
        assert!(report.is_empty());
        assert!(rt.console().is_empty());
    }

    #[test]
    fn disabling_between_runs_prevents_second_run() {
        let mut registry = ExtensionRegistry::new();
        let id = install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let mut runner = ContentScriptRunner::new();
        let src = source_map(&[("a.js", "console.log('x');")]);
        assert_eq!(
            runner
                .run(&mut registry, PAGE, &mut rt, &src)
                .executed_count(),
            1
        );
        registry.disable(id).unwrap();
        runner.forget_url(PAGE);
        let report = runner.run(&mut registry, PAGE, &mut rt, &src);
        assert_eq!(report.denied_count(), 1);
    }

    #[test]
    fn enabling_after_a_denied_run_allows_execution() {
        let mut registry = ExtensionRegistry::new();
        let id = install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            false,
        );
        let mut rt = Runtime::new();
        let mut runner = ContentScriptRunner::new();
        let src = source_map(&[("a.js", "console.log('now');")]);
        assert_eq!(
            runner
                .run(&mut registry, PAGE, &mut rt, &src)
                .denied_count(),
            1
        );
        registry.enable(id).unwrap();
        let report = runner.run(&mut registry, PAGE, &mut rt, &src);
        assert_eq!(report.executed_count(), 1);
        assert_eq!(rt.console(), vec!["now"]);
    }

    // ---- 4. multiple extensions / ordering -------------------------------

    #[test]
    fn multiple_extensions_ordered_by_id() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"one.js\"]",
            true,
        );
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"two.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let src = source_map(&[
            ("one.js", "console.log('one');"),
            ("two.js", "console.log('two');"),
        ]);
        let report = ContentScriptRunner::new().run(&mut registry, PAGE, &mut rt, src);
        let ids: Vec<_> = report.runs.iter().map(|r| r.extension).collect();
        assert_eq!(
            ids,
            vec![ExtensionId::from_u64(1), ExtensionId::from_u64(2)]
        );
        assert_eq!(rt.console(), vec!["one", "two"]);
    }

    #[test]
    fn files_within_an_extension_are_sorted() {
        let manifest = scripted(
            "[\"https://example.com/*\"]",
            "[\"z.js\",\"a.js\",\"m.js\"]",
            "",
        );
        let mut registry = ExtensionRegistry::new();
        let id = registry.install(manifest);
        registry.enable(id).unwrap();
        let mut rt = Runtime::new();
        let src = source_map(&[
            ("z.js", "console.log('z');"),
            ("a.js", "console.log('a');"),
            ("m.js", "console.log('m');"),
        ]);
        let report = ContentScriptRunner::new().run(&mut registry, PAGE, &mut rt, src);
        let files: Vec<_> = report.runs.iter().map(|r| r.file.as_str()).collect();
        assert_eq!(files, vec!["a.js", "m.js", "z.js"]);
        assert_eq!(rt.console(), vec!["a", "m", "z"]);
    }

    #[test]
    fn duplicate_file_across_entries_runs_once() {
        let manifest = manifest(
            ",\"content_scripts\":[\
              {\"matches\":[\"https://example.com/*\"],\"js\":[\"a.js\"]},\
              {\"matches\":[\"https://example.com/*\"],\"js\":[\"a.js\",\"b.js\"]}]",
            "",
        );
        let mut registry = ExtensionRegistry::new();
        let id = registry.install(manifest);
        registry.enable(id).unwrap();
        let mut rt = Runtime::new();
        let src = source_map(&[("a.js", "console.log('a');"), ("b.js", "console.log('b');")]);
        let report = ContentScriptRunner::new().run(&mut registry, PAGE, &mut rt, src);
        assert_eq!(report.executed_count(), 2);
        assert_eq!(rt.console(), vec!["a", "b"]);
    }

    #[test]
    fn only_matching_extension_runs() {
        let mut registry = ExtensionRegistry::new();
        install(&mut registry, "[\"https://a.test/*\"]", "[\"a.js\"]", true);
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"b.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let src = source_map(&[("a.js", "console.log('a');"), ("b.js", "console.log('b');")]);
        let report = ContentScriptRunner::new().run(&mut registry, PAGE, &mut rt, src);
        assert_eq!(report.executed_count(), 1);
        assert_eq!(report.runs[0].file, "b.js");
        assert_eq!(rt.console(), vec!["b"]);
    }

    // ---- 5. missing source ------------------------------------------------

    #[test]
    fn missing_source_is_reported_and_does_not_eval() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let report = ContentScriptRunner::new().run(&mut registry, PAGE, &mut rt, source_map(&[]));
        assert_eq!(report.runs[0].outcome, ScriptOutcome::MissingSource);
        assert!(rt.console().is_empty());
    }

    #[test]
    fn missing_source_can_be_retried() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let mut runner = ContentScriptRunner::new();
        assert_eq!(
            runner
                .run(&mut registry, PAGE, &mut rt, source_map(&[]))
                .runs[0]
                .outcome,
            ScriptOutcome::MissingSource
        );
        assert!(!runner.has_run(PAGE, ExtensionId::from_u64(1), "a.js"));
        let report = runner.run(
            &mut registry,
            PAGE,
            &mut rt,
            source_map(&[("a.js", "console.log('ok');")]),
        );
        assert_eq!(report.executed_count(), 1);
    }

    // ---- 6. error isolation ----------------------------------------------

    #[test]
    fn script_error_is_reported_with_extension_id() {
        let mut registry = ExtensionRegistry::new();
        let id = install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let report = ContentScriptRunner::new().run(
            &mut registry,
            PAGE,
            &mut rt,
            source_map(&[("a.js", "throw new Error('boom');")]),
        );
        assert_eq!(report.error_count(), 1);
        match &report.runs[0].outcome {
            ScriptOutcome::Error(message) => {
                assert!(message.contains(&id.to_string()));
                assert!(message.contains("a.js"));
            }
            other => panic!("expected error, got {other:?}"),
        }
    }

    #[test]
    fn error_does_not_stop_later_scripts() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"b.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let report = ContentScriptRunner::new().run(
            &mut registry,
            PAGE,
            &mut rt,
            source_map(&[
                ("a.js", "throw new Error('boom');"),
                ("b.js", "console.log('after');"),
            ]),
        );
        assert_eq!(report.error_count(), 1);
        assert_eq!(report.executed_count(), 1);
        assert_eq!(rt.console(), vec!["after"]);
    }

    #[test]
    fn console_before_an_error_is_still_captured() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let report = ContentScriptRunner::new().run(
            &mut registry,
            PAGE,
            &mut rt,
            source_map(&[("a.js", "console.log('before'); throw 1;")]),
        );
        assert_eq!(report.runs[0].console, vec!["before"]);
    }

    #[test]
    fn syntax_error_is_isolated() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"b.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let report = ContentScriptRunner::new().run(
            &mut registry,
            PAGE,
            &mut rt,
            source_map(&[
                ("a.js", "this is not javascript"),
                ("b.js", "console.log('ok');"),
            ]),
        );
        assert_eq!(report.error_count(), 1);
        assert_eq!(rt.console(), vec!["ok"]);
    }

    // ---- 7. duplicate-run prevention -------------------------------------

    #[test]
    fn second_run_skips_duplicate_scripts() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let mut runner = ContentScriptRunner::new();
        let src = source_map(&[("a.js", "console.log('once');")]);
        assert_eq!(
            runner
                .run(&mut registry, PAGE, &mut rt, &src)
                .executed_count(),
            1
        );
        let report = runner.run(&mut registry, PAGE, &mut rt, &src);
        assert_eq!(report.runs[0].outcome, ScriptOutcome::Duplicate);
        assert_eq!(rt.console(), vec!["once"]);
    }

    #[test]
    fn duplicate_run_produces_no_new_audit_entry() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let mut runner = ContentScriptRunner::new();
        let src = source_map(&[("a.js", "1;")]);
        runner.run(&mut registry, PAGE, &mut rt, &src);
        let before = registry.audit_log().len();
        runner.run(&mut registry, PAGE, &mut rt, &src);
        assert_eq!(registry.audit_log().len(), before);
    }

    #[test]
    fn forget_url_allows_rerun_for_that_url_only() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\",\"https://b.test/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let mut runner = ContentScriptRunner::new();
        let src = source_map(&[("a.js", "console.log('x');")]);
        runner.run(&mut registry, PAGE, &mut rt, &src);
        runner.run(&mut registry, "https://b.test/", &mut rt, &src);
        assert_eq!(runner.executed_count(), 2);
        runner.forget_url(PAGE);
        assert_eq!(runner.executed_count(), 1);
        let report = runner.run(&mut registry, PAGE, &mut rt, &src);
        assert_eq!(report.executed_count(), 1);
    }

    #[test]
    fn reset_allows_all_scripts_to_run_again() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let mut runner = ContentScriptRunner::new();
        let src = source_map(&[("a.js", "console.log('x');")]);
        runner.run(&mut registry, PAGE, &mut rt, &src);
        runner.reset();
        assert_eq!(runner.executed_count(), 0);
        assert_eq!(
            runner
                .run(&mut registry, PAGE, &mut rt, &src)
                .executed_count(),
            1
        );
    }

    #[test]
    fn duplicate_detection_is_tracked_by_url_extension_and_file() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\",\"https://b.test/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let mut runner = ContentScriptRunner::new();
        let src = source_map(&[("a.js", "1;")]);
        runner.run(&mut registry, PAGE, &mut rt, &src);
        assert!(runner.has_run(PAGE, ExtensionId::from_u64(1), "a.js"));
        assert!(!runner.has_run("https://b.test/", ExtensionId::from_u64(1), "a.js"));
        assert!(!runner.has_run(PAGE, ExtensionId::from_u64(1), "b.js"));
    }

    // ---- 8. shared runtime (same realm) ----------------------------------

    #[test]
    fn extension_script_sees_page_globals() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        rt.eval("var pageValue = 'from-page';").unwrap();
        let src = source_map(&[("a.js", "console.log(pageValue);")]);
        let report = ContentScriptRunner::new().run(&mut registry, PAGE, &mut rt, src);
        assert_eq!(report.error_count(), 0);
        assert_eq!(rt.console(), vec!["from-page"]);
    }

    #[test]
    fn extension_script_mutates_the_page_dom() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        {
            let mut doc = rt.document_mut();
            let root = doc.root();
            let html = doc.create_element("html");
            doc.append_child(root, html).unwrap();
            let body = doc.create_element("body");
            doc.append_child(html, body).unwrap();
        }
        rt.eval("document.body.innerHTML = '<div id=\"target\">old</div>';")
            .unwrap();
        let src = source_map(&[(
            "a.js",
            "document.getElementById('target').textContent = 'new';",
        )]);
        ContentScriptRunner::new().run(&mut registry, PAGE, &mut rt, src);
        assert_eq!(
            debug(&mut rt, "document.getElementById('target').textContent"),
            "\"new\""
        );
    }

    #[test]
    fn extension_globals_are_visible_to_later_page_scripts() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let src = source_map(&[("a.js", "var injectedByExtension = 42;")]);
        ContentScriptRunner::new().run(&mut registry, PAGE, &mut rt, src);
        assert_eq!(debug(&mut rt, "injectedByExtension"), "42");
    }

    #[test]
    fn only_minimal_chrome_runtime_is_installed_during_execution() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let src = source_map(&[("a.js", "console.log(typeof chrome, typeof browser);")]);
        ContentScriptRunner::new().run(&mut registry, PAGE, &mut rt, src);
        // During the script: the minimal `chrome` global exists, `browser`
        // does not. Afterwards (shared world) neither is left behind.
        assert_eq!(rt.console(), vec!["object undefined"]);
        assert_eq!(debug(&mut rt, "typeof chrome"), "\"undefined\"");
        assert_eq!(debug(&mut rt, "typeof browser"), "\"undefined\"");
    }

    // ---- 8b. isolated global environments (not a security realm) ---------

    #[test]
    fn world_defaults_to_shared() {
        assert_eq!(ContentScriptRunner::new().world(), World::Shared);
        assert_eq!(
            ContentScriptRunner::new()
                .with_world(World::Isolated)
                .world(),
            World::Isolated
        );
    }

    #[test]
    fn isolated_script_does_not_see_page_globals() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        rt.eval("var pageValue = 'from-page';").unwrap();
        let src = source_map(&[("a.js", "console.log(typeof pageValue);")]);
        let report = ContentScriptRunner::new().with_world(World::Isolated).run(
            &mut registry,
            PAGE,
            &mut rt,
            src,
        );
        assert_eq!(report.error_count(), 0);
        assert_eq!(rt.console(), vec!["undefined"]);
    }

    #[test]
    fn isolated_globals_do_not_leak_to_later_page_scripts() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let src = source_map(&[("a.js", "var injectedByExtension = 42;")]);
        ContentScriptRunner::new().with_world(World::Isolated).run(
            &mut registry,
            PAGE,
            &mut rt,
            src,
        );
        assert_eq!(
            debug(&mut rt, "typeof injectedByExtension"),
            "\"undefined\""
        );
    }

    #[test]
    fn isolated_script_still_sees_and_mutates_the_shared_dom() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        {
            let mut doc = rt.document_mut();
            let root = doc.root();
            let html = doc.create_element("html");
            doc.append_child(root, html).unwrap();
            let body = doc.create_element("body");
            doc.append_child(html, body).unwrap();
        }
        rt.eval("document.body.innerHTML = '<div id=\"target\">old</div>';")
            .unwrap();
        let src = source_map(&[(
            "a.js",
            "document.getElementById('target').textContent = 'new';",
        )]);
        ContentScriptRunner::new().with_world(World::Isolated).run(
            &mut registry,
            PAGE,
            &mut rt,
            src,
        );
        assert_eq!(
            debug(&mut rt, "document.getElementById('target').textContent"),
            "\"new\""
        );
    }

    #[test]
    fn two_extensions_get_independent_global_environments() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"b.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let src = source_map(&[
            ("a.js", "var onlyA = 7;"),
            ("b.js", "console.log(typeof onlyA);"),
        ]);
        let report = ContentScriptRunner::new().with_world(World::Isolated).run(
            &mut registry,
            PAGE,
            &mut rt,
            src,
        );
        assert_eq!(report.error_count(), 0);
        assert_eq!(rt.console(), vec!["undefined"]);
    }

    #[test]
    fn isolated_world_keeps_console_attribution() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let src = source_map(&[("a.js", "console.log('isolated-line');")]);
        let report = ContentScriptRunner::new().with_world(World::Isolated).run(
            &mut registry,
            PAGE,
            &mut rt,
            src,
        );
        assert_eq!(
            report.console_by_extension().get(&ExtensionId::from_u64(1)),
            Some(&vec!["isolated-line".to_string()])
        );
    }

    // ---- 9. per-extension console ----------------------------------------

    #[test]
    fn console_output_is_attributed_per_extension() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"b.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let src = source_map(&[
            ("a.js", "console.log('a1'); console.log('a2');"),
            ("b.js", "console.log('b1');"),
        ]);
        let report = ContentScriptRunner::new().run(&mut registry, PAGE, &mut rt, src);
        let by_ext = report.console_by_extension();
        assert_eq!(
            by_ext.get(&ExtensionId::from_u64(1)).unwrap(),
            &vec!["a1".to_string(), "a2".to_string()]
        );
        assert_eq!(
            by_ext.get(&ExtensionId::from_u64(2)).unwrap(),
            &vec!["b1".to_string()]
        );
        assert_eq!(report.all_console(), vec!["a1", "a2", "b1"]);
    }

    #[test]
    fn console_slices_do_not_overlap_across_scripts() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\",\"b.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let src = source_map(&[("a.js", "console.log('a');"), ("b.js", "console.log('b');")]);
        let report = ContentScriptRunner::new().run(&mut registry, PAGE, &mut rt, src);
        assert_eq!(report.runs[0].console, vec!["a"]);
        assert_eq!(report.runs[1].console, vec!["b"]);
    }

    // ---- 10. currentScript data hint -------------------------------------

    #[test]
    fn current_script_hint_is_visible_during_execution() {
        let mut registry = ExtensionRegistry::new();
        let id = install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let src = source_map(&[(
            "a.js",
            "console.log(document.__gudeaCurrentScript.extension, document.__gudeaCurrentScript.file);",
        )]);
        ContentScriptRunner::new().run(&mut registry, PAGE, &mut rt, src);
        assert_eq!(rt.console(), vec![format!("{} a.js", id)]);
    }

    #[test]
    fn current_script_hint_is_removed_after_execution() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let src = source_map(&[("a.js", "1;")]);
        ContentScriptRunner::new().run(&mut registry, PAGE, &mut rt, src);
        assert_eq!(
            debug(&mut rt, "typeof document.__gudeaCurrentScript"),
            "\"undefined\""
        );
    }

    #[test]
    fn current_script_hint_can_be_disabled() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let src = source_map(&[("a.js", "console.log(typeof document.__gudeaCurrentScript);")]);
        let mut runner = ContentScriptRunner::new().with_current_script_hint(false);
        assert!(!runner.current_script_hint());
        runner.run(&mut registry, PAGE, &mut rt, src);
        assert_eq!(rt.console(), vec!["undefined"]);
    }

    #[test]
    fn js_string_literal_escapes_special_characters() {
        assert_eq!(js_string_literal("a\"b\\c\nd"), "\"a\\\"b\\\\c\\nd\"");
        assert_eq!(js_string_literal("\u{01}"), "\"\\u0001\"");
    }

    // ---- 11. empty inputs / report helpers -------------------------------

    #[test]
    fn empty_registry_produces_empty_report() {
        let mut registry = ExtensionRegistry::new();
        let mut rt = Runtime::new();
        let report = ContentScriptRunner::new().run(&mut registry, PAGE, &mut rt, source_map(&[]));
        assert!(report.is_empty());
        assert_eq!(report.len(), 0);
        assert_eq!(report.executed_count(), 0);
    }

    #[test]
    fn report_helper_counts() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\",\"b.js\"]",
            true,
        );
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"c.js\"]",
            false,
        );
        let mut rt = Runtime::new();
        let src = source_map(&[("a.js", "1;"), ("b.js", "throw 1;")]);
        let report = ContentScriptRunner::new().run(&mut registry, PAGE, &mut rt, src);
        assert_eq!(report.len(), 3);
        assert_eq!(report.executed_count(), 1);
        assert_eq!(report.error_count(), 1);
        assert_eq!(report.denied_count(), 1);
        assert_eq!(report.runs[0].key(), (ExtensionId::from_u64(1), "a.js"));
    }

    #[test]
    fn console_capture_is_empty_for_non_executed_scripts() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            false,
        );
        let mut rt = Runtime::new();
        let report = ContentScriptRunner::new().run(&mut registry, PAGE, &mut rt, source_map(&[]));
        assert!(report.runs[0].console.is_empty());
        assert!(report.all_console().is_empty());
        assert!(report.console_by_extension().is_empty());
    }

    #[test]
    fn runner_is_cloneable_but_clones_do_not_share_history() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let mut runner = ContentScriptRunner::new();
        let src = source_map(&[("a.js", "console.log('x');")]);
        runner.run(&mut registry, PAGE, &mut rt, &src);
        let mut clone = runner.clone();
        clone.reset();
        assert!(runner.has_run(PAGE, ExtensionId::from_u64(1), "a.js"));
        assert!(!clone.has_run(PAGE, ExtensionId::from_u64(1), "a.js"));
    }

    // ---- 12. per-runtime window + hint/chrome cleanup + chrome.runtime ---

    #[test]
    fn two_isolated_runtimes_from_same_page_do_not_share_globals_or_window() {
        let mut page = Runtime::new();
        page.eval("window.marker = 'page'; var pageOnly = 1;")
            .unwrap();
        let mut iso_a = page.isolated_from();
        let mut iso_b = page.isolated_from();

        iso_a.eval("window.marker = 'a'; var onlyA = 2;").unwrap();
        assert_eq!(debug(&mut iso_b, "typeof window.marker"), "\"undefined\"");
        assert_eq!(debug(&mut iso_b, "typeof onlyA"), "\"undefined\"");
        assert_eq!(debug(&mut iso_b, "typeof pageOnly"), "\"undefined\"");

        iso_b.eval("window.marker = 'b';").unwrap();
        assert_eq!(debug(&mut iso_a, "window.marker"), "\"a\"");
        assert_eq!(debug(&mut page, "window.marker"), "\"page\"");
        assert_eq!(debug(&mut page, "typeof onlyA"), "\"undefined\"");
    }

    #[test]
    fn isolated_extensions_do_not_share_window_mutations_via_runner() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"b.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        rt.eval("window.marker = 'page-marker'; var pageOnly = 'P';")
            .unwrap();
        let src = source_map(&[
            (
                "a.js",
                "console.log('a-sees', typeof window.marker); \
                 window.marker = 'from-a'; var onlyA = 'A';",
            ),
            (
                "b.js",
                "console.log('b-sees', typeof window.marker, typeof onlyA); \
                 window.marker = 'from-b';",
            ),
        ]);
        let report = ContentScriptRunner::new().with_world(World::Isolated).run(
            &mut registry,
            PAGE,
            &mut rt,
            src,
        );
        assert_eq!(report.error_count(), 0);
        assert_eq!(
            rt.console(),
            vec!["a-sees undefined", "b-sees undefined undefined"]
        );
        assert_eq!(debug(&mut rt, "window.marker"), "\"page-marker\"");
        assert_eq!(debug(&mut rt, "typeof onlyA"), "\"undefined\"");
        assert_eq!(debug(&mut rt, "pageOnly"), "\"P\"");
    }

    #[test]
    fn isolated_run_leaves_page_window_hint_and_chrome_unchanged_on_error() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        rt.eval(
            "window.marker = 'page-marker'; \
             document.__gudeaCurrentScript = 'page-own-hint'; \
             chrome = { runtime: { id: 'page-chrome' } }; \
             window.chrome = chrome; \
             var pageVar = 'page-var';",
        )
        .unwrap();
        let src = source_map(&[(
            "a.js",
            "window.marker = 'iso-marker'; \
             document.__gudeaCurrentScript = 'iso-hint'; \
             chrome.runtime.id = 'iso-chrome'; \
             var pageVar = 'hacked'; \
             throw new Error('boom');",
        )]);
        let report = ContentScriptRunner::new().with_world(World::Isolated).run(
            &mut registry,
            PAGE,
            &mut rt,
            src,
        );
        assert_eq!(report.error_count(), 1);
        // The page global state is exactly as it was before the run, even
        // though the isolated script overwrote all of these names (in its
        // own world) and then threw.
        assert_eq!(debug(&mut rt, "window.marker"), "\"page-marker\"");
        assert_eq!(
            debug(&mut rt, "document.__gudeaCurrentScript"),
            "\"page-own-hint\""
        );
        assert_eq!(debug(&mut rt, "chrome.runtime.id"), "\"page-chrome\"");
        assert_eq!(
            debug(&mut rt, "window.chrome.runtime.id"),
            "\"page-chrome\""
        );
        assert_eq!(debug(&mut rt, "pageVar"), "\"page-var\"");
    }

    #[test]
    fn isolated_run_leaves_page_without_hint_or_chrome_after_success() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        rt.eval("window.marker = 'page-marker';").unwrap();
        let src = source_map(&[(
            "a.js",
            "console.log(typeof window.marker, \
                          typeof document.__gudeaCurrentScript, \
                          typeof chrome); \
             window.marker = 'iso'; \
             document.__gudeaCurrentScript = 'iso-hint';",
        )]);
        let report = ContentScriptRunner::new().with_world(World::Isolated).run(
            &mut registry,
            PAGE,
            &mut rt,
            src,
        );
        assert_eq!(report.error_count(), 0);
        // Inside the isolated world: the page's window.marker is not
        // inherited, while hint + chrome are installed for the script.
        assert_eq!(rt.console(), vec!["undefined object object"]);
        // On the page afterwards: nothing was installed or left behind.
        assert_eq!(debug(&mut rt, "window.marker"), "\"page-marker\"");
        assert_eq!(
            debug(&mut rt, "typeof document.__gudeaCurrentScript"),
            "\"undefined\""
        );
        assert_eq!(debug(&mut rt, "typeof chrome"), "\"undefined\"");
        assert_eq!(debug(&mut rt, "typeof window.chrome"), "\"undefined\"");
    }

    #[test]
    fn shared_run_restores_page_hint_and_chrome_afterwards() {
        let mut registry = ExtensionRegistry::new();
        let id = install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        rt.eval(
            "document.__gudeaCurrentScript = 'page-own-hint'; \
             chrome = { runtime: { id: 'page-chrome' } }; \
             window.chrome = chrome; \
             var pageVar = 'page-var';",
        )
        .unwrap();
        let src = source_map(&[(
            "a.js",
            "console.log(document.__gudeaCurrentScript.extension, \
                          chrome.runtime.id, \
                          window.chrome.runtime.id, \
                          pageVar);",
        )]);
        let report = ContentScriptRunner::new().run(&mut registry, PAGE, &mut rt, src);
        assert_eq!(report.error_count(), 0);
        assert_eq!(rt.console(), vec![format!("{0} {0} {0} page-var", id)]);
        // Shared world intentionally runs on the page runtime, but the
        // runner's own hint/chrome installations are still restored away.
        assert_eq!(
            debug(&mut rt, "document.__gudeaCurrentScript"),
            "\"page-own-hint\""
        );
        assert_eq!(debug(&mut rt, "chrome.runtime.id"), "\"page-chrome\"");
        assert_eq!(
            debug(&mut rt, "window.chrome.runtime.id"),
            "\"page-chrome\""
        );
    }

    #[test]
    fn shared_world_still_sees_page_globals_and_window() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        rt.eval("var pageValue = 'from-page'; window.marker = 'page-marker';")
            .unwrap();
        let src = source_map(&[(
            "a.js",
            "console.log(pageValue, window.marker); \
             window.marker = 'shared-write'; var sharedGlobal = 5;",
        )]);
        let report = ContentScriptRunner::new().run(&mut registry, PAGE, &mut rt, src);
        assert_eq!(report.error_count(), 0);
        assert_eq!(rt.console(), vec!["from-page page-marker"]);
        // Shared-world writes are deliberately visible to later page scripts.
        assert_eq!(debug(&mut rt, "window.marker"), "\"shared-write\"");
        assert_eq!(debug(&mut rt, "sharedGlobal"), "5");
    }

    #[test]
    fn chrome_runtime_id_is_the_extension_id_per_isolated_world() {
        let mut registry = ExtensionRegistry::new();
        let first = install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let second = install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"b.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let src = source_map(&[
            (
                "a.js",
                "console.log(chrome.runtime.id, window.chrome.runtime.id);",
            ),
            (
                "b.js",
                "console.log(chrome.runtime.id, window.chrome.runtime.id);",
            ),
        ]);
        let report = ContentScriptRunner::new().with_world(World::Isolated).run(
            &mut registry,
            PAGE,
            &mut rt,
            src,
        );
        assert_eq!(report.error_count(), 0);
        assert_eq!(
            rt.console(),
            vec![format!("{0} {0}", first), format!("{0} {0}", second)]
        );
        assert_eq!(first.to_string(), "ext-1");
        assert_eq!(second.to_string(), "ext-2");
    }

    #[test]
    fn chrome_runtime_exposes_no_messaging_or_storage_surface() {
        let mut registry = ExtensionRegistry::new();
        install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let src = source_map(&[(
            "a.js",
            "console.log(typeof chrome.runtime.sendMessage, \
                          typeof chrome.storage, \
                          typeof chrome.tabs, \
                          typeof chrome.runtime.getURL);",
        )]);
        let report = ContentScriptRunner::new().with_world(World::Isolated).run(
            &mut registry,
            PAGE,
            &mut rt,
            src,
        );
        assert_eq!(report.error_count(), 0);
        assert_eq!(rt.console(), vec!["undefined undefined undefined function"]);
    }

    #[test]
    fn chrome_runtime_get_url_joins_safely_and_rejects_traversal() {
        let mut registry = ExtensionRegistry::new();
        let id = install(
            &mut registry,
            "[\"https://example.com/*\"]",
            "[\"a.js\"]",
            true,
        );
        let mut rt = Runtime::new();
        let src = source_map(&[(
            "a.js",
            "console.log(chrome.runtime.getURL('content.js')); \
             console.log(chrome.runtime.getURL('/content.js')); \
             console.log(chrome.runtime.getURL('a/b/c.js')); \
             console.log(chrome.runtime.getURL('/a//b/./c.js')); \
             console.log(chrome.runtime.getURL('')); \
             try { chrome.runtime.getURL('../secret.js'); console.log('no-throw'); } \
             catch (e) { console.log('threw'); } \
             try { chrome.runtime.getURL('a/../../b'); console.log('no-throw'); } \
             catch (e) { console.log('threw'); } \
             try { chrome.runtime.getURL(42); console.log('no-throw'); } \
             catch (e) { console.log('threw'); }",
        )]);
        let report = ContentScriptRunner::new().with_world(World::Isolated).run(
            &mut registry,
            PAGE,
            &mut rt,
            src,
        );
        assert_eq!(report.error_count(), 0);
        let base = format!("chrome-extension://{}/", id);
        assert_eq!(
            rt.console(),
            vec![
                format!("{}content.js", base),
                format!("{}content.js", base),
                format!("{}a/b/c.js", base),
                format!("{}a/b/c.js", base),
                base,
                "threw".to_string(),
                "threw".to_string(),
                "threw".to_string(),
            ]
        );
    }
}
