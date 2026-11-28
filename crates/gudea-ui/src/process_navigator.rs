//! Process-backed navigation for the native window — **demonstration, not
//! sandboxing**.
//!
//! [`ProcessBackedNavigator`] ties the existing
//! [`ProcessSupervisor`]/[`SiteIsolationPolicy`]/attestation data models to a
//! navigation: when a typed location crosses a site boundary it ensures a
//! child for the new site (reusing an eligible pooled child when possible),
//! registers a deny-by-default attestation granting only `read-dom`, and
//! dispatches a typed [`IpcRequest`] through the supervisor. `dispatch`
//! enforces attestation **before** any bytes reach the child.
//!
//! ## Honest scope and the deliberate duplication
//!
//! * **Children are NOT sandboxed.** The supervisor only re-runs the binary
//!   with `--child-mode <id>` and pipes. No Job Object, namespace, seccomp,
//!   privilege drop or resource limit is applied. Process keys are strings,
//!   not OS handles.
//! * The child's response hash is consumed **as data only** (status line,
//!   diagnostics, tests). The parent **still renders the same page locally**
//!   with `gudea_browser::render_html_source` for display. This duplicates the
//!   engine work on purpose: it demonstrates the IPC/placement path without
//!   pretending the parent stopped trusting or rendering content.
//! * Attestation and capability checks are policy data. Frames are
//!   unauthenticated and tokens are forgeable by code that can construct them.
//! * Process-backed mode is **off by default** (`--process-backed` or Ctrl+P
//!   enables it). Disabled navigation does no process work at all.
//! * A failed dispatch never blocks the user: it falls back to the parent's
//!   local rendering, with a typed [`FallbackReason`] for diagnostics.

use std::collections::BTreeSet;
use std::fmt;

use gudea_platform::ipc::{IpcRequest, ResponseStatus};
use gudea_platform::supervisor::{
    ChildFactory, NavigationPlan, Placement, ProcessSupervisor, StdChildFactory, SupervisorError,
    SupervisorOptions,
};
use gudea_security::{
    IsolationReason, Operation, Origin, ProcessCapabilityAttestation, SiteInstance,
    SiteIsolationPolicy,
};

/// Wire operation used for a demonstration render request.
///
/// `read-dom` is the attested operation; the payload is the page source to
/// render. It exercises the same typed attestation path as any other IPC op.
pub const RENDER_OPERATION: Operation = Operation::ReadDom;

/// Stable string form of [`RENDER_OPERATION`] used on the IPC wire.
pub const RENDER_OPERATION_NAME: &str = "read-dom";

/// Default capability token id presented by the navigator.
pub const DEFAULT_TOKEN_ID: u64 = 1;

/// Why the navigator did not dispatch a request and rendering stayed local.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FallbackReason {
    /// Process-backed mode is disabled (the default).
    Disabled,
    /// The location has no tuple origin (e.g. `about:` or a local path).
    UnmappableOrigin {
        /// The location that could not be mapped.
        location: String,
    },
    /// No attestation is registered for the target child's process key.
    AttestationMissing {
        /// Process key of the target child.
        process_key: String,
    },
    /// An attestation check denied the request before any bytes were written.
    AttestationDenied {
        /// Process key of the target child.
        process_key: String,
        /// Typed denial reason rendered as text.
        reason: String,
    },
    /// Spawn or IPC failed.
    Ipc {
        /// Supervisor/IPC failure text.
        detail: String,
    },
    /// A child replied with a non-OK status or bad correlation ids.
    BadResponse {
        /// What was wrong with the response.
        detail: String,
    },
}

impl From<SupervisorError> for FallbackReason {
    fn from(error: SupervisorError) -> Self {
        match error {
            SupervisorError::AttestationMissing { process_key } => {
                Self::AttestationMissing { process_key }
            }
            SupervisorError::AttestationDenied {
                process_key,
                reason,
            } => Self::AttestationDenied {
                process_key,
                reason,
            },
            other => Self::Ipc {
                detail: other.to_string(),
            },
        }
    }
}

impl fmt::Display for FallbackReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Disabled => f.write_str("process-backed mode disabled"),
            Self::UnmappableOrigin { location } => {
                write!(f, "no tuple origin for {location:?}")
            }
            Self::AttestationMissing { process_key } => {
                write!(f, "no attestation for process {process_key}")
            }
            Self::AttestationDenied {
                process_key,
                reason,
            } => {
                write!(f, "attestation denied for {process_key}: {reason}")
            }
            Self::Ipc { detail } => write!(f, "IPC failure: {detail}"),
            Self::BadResponse { detail } => write!(f, "bad child response: {detail}"),
        }
    }
}

/// Placement of one navigation, decided without spawning anything.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlacementDecision {
    /// An existing child may host the target site.
    Reuse {
        /// Id of the pooled child.
        child_id: u64,
        /// Site boundary crossed from the current site, if any.
        boundary: Option<IsolationReason>,
    },
    /// A new child is required; its id is assigned by `ensure_child`.
    Spawn {
        /// Site boundary crossed from the current site, if any.
        boundary: Option<IsolationReason>,
    },
}

impl PlacementDecision {
    /// The isolation reason that forced a process boundary, if any.
    pub fn boundary(&self) -> Option<IsolationReason> {
        match self {
            Self::Reuse { boundary, .. } | Self::Spawn { boundary } => *boundary,
        }
    }

    /// Whether this decision reuses a pooled child.
    pub fn is_reuse(&self) -> bool {
        matches!(self, Self::Reuse { .. })
    }
}

/// Evidence returned by a successful child dispatch.
///
/// This is data about the demonstration IPC round trip. The pixels the user
/// sees are rendered locally by the parent; this hash is not used for display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderReceipt {
    /// Child that answered.
    pub child_id: u64,
    /// Correlation id of the request.
    pub request_id: u64,
    /// Opaque hash payload returned by the child.
    pub pixel_hash: String,
    /// Whether the child was reused rather than freshly spawned.
    pub reused: bool,
    /// Why a process boundary was crossed, if it was.
    pub boundary: Option<IsolationReason>,
    /// Process key the request was attested against.
    pub process_key: String,
}

/// Outcome of one navigation through the process-backed navigator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProcessNavigationResult {
    /// Local rendering must proceed; no child pixels are involved.
    LocalFallback {
        /// Why no child was used.
        reason: FallbackReason,
    },
    /// A child was dispatched and returned a hash (used as data only).
    Dispatched(RenderReceipt),
}

impl ProcessNavigationResult {
    /// Whether a child actually answered.
    pub fn is_dispatched(&self) -> bool {
        matches!(self, Self::Dispatched(_))
    }

    /// The receipt, when dispatch succeeded.
    pub fn receipt(&self) -> Option<&RenderReceipt> {
        match self {
            Self::Dispatched(receipt) => Some(receipt),
            Self::LocalFallback { .. } => None,
        }
    }

    /// The fallback reason, when no child was used.
    pub fn fallback_reason(&self) -> Option<&FallbackReason> {
        match self {
            Self::LocalFallback { reason } => Some(reason),
            Self::Dispatched(_) => None,
        }
    }

    /// One human-readable status line for diagnostics.
    pub fn status_line(&self) -> String {
        match self {
            Self::Dispatched(receipt) => format!(
                "process-backed: child {} {} for {} (hash {})",
                receipt.child_id,
                if receipt.reused { "reused" } else { "spawned" },
                receipt.process_key,
                receipt.pixel_hash
            ),
            Self::LocalFallback { reason } => {
                format!("process-backed: local fallback ({reason})")
            }
        }
    }
}

/// Builds the deny-by-default attestation used for render requests.
///
/// A caller can register a different attestation first (e.g. one that grants
/// nothing) to exercise denial: [`ProcessBackedNavigator::navigate`] only
/// installs this default when no attestation exists for the process key.
pub fn default_attestation(site: &SiteInstance) -> ProcessCapabilityAttestation {
    let attestation = ProcessCapabilityAttestation::new(site.process_key().clone());
    match site.origin_tuple() {
        Some(origin) => attestation.grant(origin, &[RENDER_OPERATION]),
        None => attestation,
    }
}

/// Owns the supervisor and the navigation state for one browser window.
pub struct ProcessBackedNavigator {
    supervisor: ProcessSupervisor,
    enabled: bool,
    auto_attest: bool,
    token_id: u64,
    next_request_id: u64,
    current_site: Option<SiteInstance>,
    /// Keys whose attestation was installed by this navigator. Only these may
    /// be widened when a coalesced child starts hosting an additional origin;
    /// caller-supplied attestations are never silently changed.
    auto_attested: BTreeSet<String>,
}

impl ProcessBackedNavigator {
    /// Creates a navigator that launches `binary_path` in child mode.
    ///
    /// No process is spawned until process-backed mode is enabled and a
    /// navigation actually needs a child.
    pub fn new(
        binary_path: impl Into<std::path::PathBuf>,
        policy: SiteIsolationPolicy,
        options: SupervisorOptions,
    ) -> Result<Self, SupervisorError> {
        Self::with_factory(
            binary_path,
            Box::new(StdChildFactory::new()),
            policy,
            options,
        )
    }

    /// Like [`Self::new`], with an injectable child factory for tests.
    pub fn with_factory(
        binary_path: impl Into<std::path::PathBuf>,
        factory: Box<dyn ChildFactory>,
        policy: SiteIsolationPolicy,
        options: SupervisorOptions,
    ) -> Result<Self, SupervisorError> {
        Ok(Self {
            supervisor: ProcessSupervisor::new(binary_path, factory, policy, options)?,
            enabled: false,
            auto_attest: true,
            token_id: DEFAULT_TOKEN_ID,
            next_request_id: 1,
            current_site: None,
            auto_attested: BTreeSet::new(),
        })
    }

    /// Whether process-backed mode is enabled (always `false` initially).
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Enables or disables process-backed mode at runtime.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// Builder form of [`Self::set_enabled`].
    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.set_enabled(enabled);
        self
    }

    /// Whether a default attestation is installed when none is registered.
    pub fn auto_attest(&self) -> bool {
        self.auto_attest
    }

    /// Disables automatic attestation registration (useful for testing denial
    /// when no grant exists at all).
    pub fn with_auto_attest(mut self, auto_attest: bool) -> Self {
        self.auto_attest = auto_attest;
        self
    }

    /// Site instance of the last successfully dispatched navigation.
    pub fn current_site(&self) -> Option<&SiteInstance> {
        self.current_site.as_ref()
    }

    /// Number of live children in the supervisor pool.
    pub fn child_count(&self) -> usize {
        self.supervisor.child_count()
    }

    /// Read-only access to the underlying supervisor.
    pub fn supervisor(&self) -> &ProcessSupervisor {
        &self.supervisor
    }

    /// Mutable access to the underlying supervisor.
    pub fn supervisor_mut(&mut self) -> &mut ProcessSupervisor {
        &mut self.supervisor
    }

    /// Registers (or replaces) an attestation keyed by its process key.
    ///
    /// A caller-supplied attestation is never widened automatically.
    pub fn register_attestation(&mut self, attestation: ProcessCapabilityAttestation) {
        self.auto_attested
            .remove(attestation.process_key().as_str());
        self.supervisor.register_attestation(attestation);
    }

    fn register_auto_attestation(&mut self, attestation: ProcessCapabilityAttestation) {
        self.auto_attested
            .insert(attestation.process_key().as_str().to_string());
        self.supervisor.register_attestation(attestation);
    }

    /// Looks up a registered attestation.
    pub fn attestation_for(&self, site: &SiteInstance) -> Option<&ProcessCapabilityAttestation> {
        self.supervisor.attestation_for(site.process_key())
    }

    /// Terminates and clears all children.
    pub fn shutdown(&mut self) {
        self.supervisor.shutdown();
    }

    /// Decides placement for `target` without spawning or dispatching.
    pub fn decide_placement(&self, target: &SiteInstance) -> PlacementDecision {
        let boundary = self.current_site.as_ref().and_then(|current| {
            match self.supervisor.plan_navigation(current, target) {
                NavigationPlan::NewChild(reason) => Some(reason),
                NavigationPlan::ReuseCurrent => None,
            }
        });
        match self.supervisor.placement_for(target) {
            Placement::Reuse { child_id } => PlacementDecision::Reuse { child_id, boundary },
            Placement::Spawn => PlacementDecision::Spawn { boundary },
        }
    }

    /// Navigates to `location` with already-loaded `html`.
    ///
    /// Returns a receipt when a child answered, otherwise a typed local
    /// fallback reason. The caller **always** renders locally for display;
    /// this method never returns pixels.
    pub fn navigate(&mut self, location: &str, html: &str) -> ProcessNavigationResult {
        if !self.enabled {
            return ProcessNavigationResult::LocalFallback {
                reason: FallbackReason::Disabled,
            };
        }
        let origin = match Origin::parse(location) {
            Ok(origin) => origin,
            Err(_) => {
                return ProcessNavigationResult::LocalFallback {
                    reason: FallbackReason::UnmappableOrigin {
                        location: location.to_string(),
                    },
                }
            }
        };
        let target = SiteInstance::for_origin(origin);
        let decision = self.decide_placement(&target);
        // `ensure_child` both spawns when needed and refreshes LRU recency on
        // reuse (the earlier `decide_placement` call spawned nothing).
        let reused = decision.is_reuse();
        let child_id = match self.supervisor.ensure_child(&target) {
            Ok(child_id) => child_id,
            Err(error) => {
                return ProcessNavigationResult::LocalFallback {
                    reason: error.into(),
                }
            }
        };
        // A coalesced child can host several sites. Dispatch is keyed to the
        // *host's* process key, so requests and attestations must use that key
        // even when the navigated site has a different key of its own.
        let host = self
            .supervisor
            .children()
            .find(|child| child.child_id() == child_id)
            .map(|child| (child.process_key().clone(), child.site().clone()));
        let Some((host_key, host_site)) = host else {
            return ProcessNavigationResult::LocalFallback {
                reason: FallbackReason::Ipc {
                    detail: format!("child {child_id} vanished after placement"),
                },
            };
        };
        if self.auto_attest
            && (self.supervisor.attestation_for(&host_key).is_none()
                || self.auto_attested.contains(host_key.as_str()))
        {
            let mut attestation = self
                .supervisor
                .attestation_for(&host_key)
                .cloned()
                .unwrap_or_else(|| ProcessCapabilityAttestation::new(host_key.clone()));
            for site in [&target, &host_site] {
                if let Some(origin) = site.origin_tuple() {
                    attestation = attestation.grant(origin, &[RENDER_OPERATION]);
                }
            }
            self.register_auto_attestation(attestation);
        }
        let request = IpcRequest {
            request_id: self.next_request_id,
            child_id,
            process_key: host_key.as_str().to_string(),
            operation: RENDER_OPERATION_NAME.to_string(),
            origin: target
                .origin_tuple()
                .map_or_else(String::new, |o| o.origin_key()),
            token_id: self.token_id,
            payload: html.to_string(),
        };
        self.next_request_id = self.next_request_id.wrapping_add(1);
        let response = match self.supervisor.dispatch(child_id, &request) {
            Ok(response) => response,
            Err(error) => {
                return ProcessNavigationResult::LocalFallback {
                    reason: error.into(),
                }
            }
        };
        if response.status != ResponseStatus::Ok {
            return ProcessNavigationResult::LocalFallback {
                reason: FallbackReason::BadResponse {
                    detail: format!(
                        "child returned status {} ({})",
                        response.status.as_str(),
                        response.reason
                    ),
                },
            };
        }
        if response.request_id != request.request_id || response.child_id != child_id {
            return ProcessNavigationResult::LocalFallback {
                reason: FallbackReason::BadResponse {
                    detail: "response correlation ids do not match the request".to_string(),
                },
            };
        }
        self.current_site = Some(target);
        ProcessNavigationResult::Dispatched(RenderReceipt {
            child_id,
            request_id: request.request_id,
            pixel_hash: response.payload,
            reused,
            boundary: decision.boundary(),
            process_key: request.process_key.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    use gudea_platform::ipc::{FrameCap, IpcResponse, IpcTimeout};
    use gudea_platform::supervisor::FakeChildFactory;

    const HASH: &str = "fnv1a64:0123456789abcdef";
    const HTML: &str = "<html><body><p>process demo</p></body></html>";

    fn site(url: &str) -> SiteInstance {
        SiteInstance::for_origin(Origin::parse(url).unwrap())
    }

    fn cap() -> FrameCap {
        FrameCap::new(8192).unwrap()
    }

    fn opts(max_children: usize) -> SupervisorOptions {
        SupervisorOptions {
            max_children,
            frame_cap: cap(),
            timeout: IpcTimeout::from_millis(10),
            allow_coalescing: false,
        }
    }

    fn navigator<F: ChildFactory + 'static>(
        factory: F,
        policy: SiteIsolationPolicy,
        options: SupervisorOptions,
    ) -> ProcessBackedNavigator {
        ProcessBackedNavigator::with_factory("/fake/gudea", Box::new(factory), policy, options)
            .unwrap()
            .with_enabled(true)
    }

    /// Fake factory that records every request and answers with a fixed hash.
    fn recording_factory() -> (Rc<RefCell<FakeChildFactory>>, Rc<RefCell<Vec<IpcRequest>>>) {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let sink = Rc::clone(&seen);
        let factory = FakeChildFactory::with_responder(move |request| {
            sink.borrow_mut().push(request.clone());
            IpcResponse {
                request_id: request.request_id,
                child_id: request.child_id,
                status: ResponseStatus::Ok,
                reason: String::new(),
                payload: HASH.to_string(),
            }
        });
        (Rc::new(RefCell::new(factory)), seen)
    }

    fn standard() -> (ProcessBackedNavigator, Rc<RefCell<Vec<IpcRequest>>>) {
        let (factory, seen) = recording_factory();
        (
            navigator(factory, SiteIsolationPolicy::default(), opts(4)),
            seen,
        )
    }

    // --- toggle and disabled behavior ---

    #[test]
    fn default_mode_is_disabled() {
        let (factory, _) = recording_factory();
        let nav = navigator(factory, SiteIsolationPolicy::default(), opts(4));
        nav.supervisor(); // supervisor exists, but process mode is off
        let nav = ProcessBackedNavigator::with_factory(
            "/fake/gudea",
            Box::new(FakeChildFactory::new()),
            SiteIsolationPolicy::default(),
            opts(4),
        )
        .unwrap();
        assert!(!nav.enabled());
    }

    #[test]
    fn builder_and_setter_toggle_process_mode() {
        let (factory, _) = recording_factory();
        let mut nav = navigator(factory, SiteIsolationPolicy::default(), opts(4));
        assert!(nav.enabled());
        nav.set_enabled(false);
        assert!(!nav.enabled());
        nav.set_enabled(true);
        assert!(nav.enabled());
    }

    #[test]
    fn disabled_navigation_does_not_spawn_or_dispatch() {
        let (factory, seen) = recording_factory();
        let mut nav = navigator(factory, SiteIsolationPolicy::default(), opts(4));
        nav.set_enabled(false);
        let result = nav.navigate("https://example.com/a", HTML);
        assert_eq!(
            result,
            ProcessNavigationResult::LocalFallback {
                reason: FallbackReason::Disabled
            }
        );
        assert!(seen.borrow().is_empty());
        assert_eq!(nav.child_count(), 0);
        assert!(nav.current_site().is_none());
    }

    #[test]
    fn enable_after_disabled_navigation_spawns_on_next_navigation() {
        let (factory, _) = recording_factory();
        let mut nav = navigator(factory, SiteIsolationPolicy::default(), opts(4));
        nav.set_enabled(false);
        assert!(!nav.navigate("https://example.com", HTML).is_dispatched());
        nav.set_enabled(true);
        assert!(nav.navigate("https://example.com", HTML).is_dispatched());
        assert_eq!(nav.child_count(), 1);
    }

    #[test]
    fn toggle_off_stops_further_dispatch() {
        let (factory, seen) = recording_factory();
        let mut nav = navigator(factory, SiteIsolationPolicy::default(), opts(4));
        assert!(nav.navigate("https://example.com", HTML).is_dispatched());
        nav.set_enabled(false);
        assert!(!nav.navigate("https://example.org", HTML).is_dispatched());
        assert_eq!(seen.borrow().len(), 1);
        assert_eq!(nav.child_count(), 1);
    }

    // --- placement decisions ---

    #[test]
    fn first_navigation_spawns_one_child_and_records_site() {
        let (mut nav, _) = standard();
        assert!(nav.current_site().is_none());
        let result = nav.navigate("https://example.com/page", HTML);
        assert!(result.is_dispatched());
        assert_eq!(nav.child_count(), 1);
        assert_eq!(nav.current_site(), Some(&site("https://example.com/page")));
    }

    #[test]
    fn request_carries_operation_origin_key_process_key_and_payload() {
        let (mut nav, seen) = standard();
        nav.navigate("https://example.com/a?b=1", HTML);
        let requests = seen.borrow();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].operation, RENDER_OPERATION_NAME);
        assert_eq!(requests[0].origin, "https://example.com");
        assert_eq!(
            requests[0].process_key,
            site("https://example.com").process_key().as_str()
        );
        assert_eq!(requests[0].payload, HTML);
        assert_eq!(requests[0].token_id, DEFAULT_TOKEN_ID);
        assert_eq!(requests[0].request_id, 1);
        assert_eq!(requests[0].child_id, 1);
    }

    #[test]
    fn same_origin_navigation_reuses_current_child() {
        let (mut nav, _) = standard();
        assert!(nav.navigate("https://example.com/a", HTML).is_dispatched());
        let result = nav.navigate("https://example.com/b", HTML);
        let receipt = result.receipt().unwrap();
        assert!(receipt.reused);
        assert_eq!(receipt.child_id, 1);
        assert_eq!(nav.child_count(), 1);
        assert!(receipt.boundary.is_none());
    }

    #[test]
    fn cross_site_navigation_spawns_a_second_child() {
        let (mut nav, _) = standard();
        nav.navigate("https://example.com", HTML);
        let result = nav.navigate("https://example.org", HTML);
        let receipt = result.receipt().unwrap();
        assert!(!receipt.reused);
        assert_eq!(receipt.child_id, 2);
        assert_eq!(nav.child_count(), 2);
    }

    #[test]
    fn cross_site_boundary_reason_is_reported() {
        let (mut nav, _) = standard();
        nav.navigate("https://example.com", HTML);
        let result = nav.navigate("https://example.org", HTML);
        assert_eq!(
            result.receipt().unwrap().boundary,
            Some(IsolationReason::CrossSite)
        );
    }

    #[test]
    fn same_site_different_port_reports_different_origin_boundary() {
        let (mut nav, _) = standard();
        nav.navigate("https://example.com", HTML);
        let result = nav.navigate("https://example.com:8443", HTML);
        assert_eq!(
            result.receipt().unwrap().boundary,
            Some(IsolationReason::DifferentOrigin)
        );
        assert_eq!(nav.child_count(), 2);
    }

    #[test]
    fn navigating_back_to_previous_site_reuses_its_child_with_boundary() {
        let (mut nav, _) = standard();
        nav.navigate("https://example.com", HTML);
        nav.navigate("https://example.org", HTML);
        let result = nav.navigate("https://example.com/again", HTML);
        let receipt = result.receipt().unwrap();
        assert!(receipt.reused);
        assert_eq!(receipt.child_id, 1);
        assert_eq!(receipt.boundary, Some(IsolationReason::CrossSite));
        assert_eq!(nav.child_count(), 2);
    }

    #[test]
    fn decide_placement_does_not_spawn_or_dispatch() {
        let (factory, seen) = recording_factory();
        let mut nav = navigator(factory, SiteIsolationPolicy::default(), opts(4));
        assert_eq!(
            nav.decide_placement(&site("https://example.com")),
            PlacementDecision::Spawn { boundary: None }
        );
        assert_eq!(nav.child_count(), 0);
        nav.navigate("https://example.com", HTML);
        assert_eq!(
            nav.decide_placement(&site("https://example.org")),
            PlacementDecision::Spawn {
                boundary: Some(IsolationReason::CrossSite)
            }
        );
        assert_eq!(
            nav.decide_placement(&site("https://example.com/other")),
            PlacementDecision::Reuse {
                child_id: 1,
                boundary: None
            }
        );
        assert_eq!(nav.child_count(), 1);
        assert_eq!(seen.borrow().len(), 1);
    }

    #[test]
    fn placement_for_prefers_existing_process_key() {
        let (mut nav, _) = standard();
        nav.navigate("https://example.com", HTML);
        assert_eq!(
            nav.supervisor()
                .placement_for(&site("https://example.com/x")),
            Placement::Reuse { child_id: 1 }
        );
        assert_eq!(
            nav.supervisor().placement_for(&site("https://example.org")),
            Placement::Spawn
        );
    }

    #[test]
    fn permissive_policy_with_coalescing_reuses_shareable_child() {
        let (factory, _) = recording_factory();
        let mut options = opts(4);
        options.allow_coalescing = true;
        let mut nav = navigator(factory, SiteIsolationPolicy::permissive(), options);
        nav.navigate("https://example.com", HTML);
        let result = nav.navigate("https://unrelated.test:8443", HTML);
        assert!(result.receipt().unwrap().reused);
        assert_eq!(nav.child_count(), 1);
    }

    #[test]
    fn coalesced_child_attestation_is_widened_to_the_new_origin() {
        let (factory, _) = recording_factory();
        let mut options = opts(4);
        options.allow_coalescing = true;
        let mut nav = navigator(factory, SiteIsolationPolicy::permissive(), options);
        nav.navigate("https://example.com", HTML);
        nav.navigate("https://unrelated.test:8443", HTML);
        let host = site("https://example.com");
        let attestation = nav.attestation_for(&host).unwrap();
        assert!(attestation
            .check_strings(
                host.process_key(),
                "https://example.com",
                RENDER_OPERATION_NAME
            )
            .is_allowed());
        assert!(attestation
            .check_strings(
                host.process_key(),
                "https://unrelated.test:8443",
                RENDER_OPERATION_NAME
            )
            .is_allowed());
    }

    #[test]
    fn caller_attestation_is_not_widened_when_a_child_is_coalesced() {
        let (factory, seen) = recording_factory();
        let mut options = opts(4);
        options.allow_coalescing = true;
        let mut nav = navigator(factory, SiteIsolationPolicy::permissive(), options);
        let host = site("https://example.com");
        nav.register_attestation(
            ProcessCapabilityAttestation::new(host.process_key().clone())
                .grant_any(&[Operation::FileWrite]),
        );
        assert!(!nav.navigate("https://example.com", HTML).is_dispatched());
        assert!(!nav
            .navigate("https://unrelated.test:8443", HTML)
            .is_dispatched());
        assert!(seen.borrow().is_empty());
    }

    #[test]
    fn strict_policy_with_coalescing_still_spawns_on_boundary() {
        let (factory, _) = recording_factory();
        let mut options = opts(4);
        options.allow_coalescing = true;
        let mut nav = navigator(factory, SiteIsolationPolicy::default(), options);
        nav.navigate("https://example.com", HTML);
        let result = nav.navigate("https://example.org", HTML);
        assert!(!result.receipt().unwrap().reused);
        assert_eq!(nav.child_count(), 2);
    }

    // --- attestation ---

    #[test]
    fn attestation_is_registered_for_the_render_operation() {
        let (mut nav, _) = standard();
        nav.navigate("https://example.com", HTML);
        let target = site("https://example.com");
        let attestation = nav.attestation_for(&target).unwrap();
        assert_eq!(attestation.process_key(), target.process_key());
        assert!(attestation
            .check_strings(
                target.process_key(),
                "https://example.com",
                RENDER_OPERATION_NAME
            )
            .is_allowed());
    }

    #[test]
    fn attestation_for_unvisited_site_is_none() {
        let (nav, _) = standard();
        assert!(nav.attestation_for(&site("https://example.org")).is_none());
    }

    #[test]
    fn caller_supplied_attestation_is_preserved_by_navigate() {
        let (factory, _) = recording_factory();
        let mut nav = navigator(factory, SiteIsolationPolicy::default(), opts(4));
        let target = site("https://example.com");
        nav.register_attestation(
            ProcessCapabilityAttestation::new(target.process_key().clone())
                .grant_any(&[Operation::NetworkFetch]),
        );
        nav.navigate("https://example.com", HTML);
        assert!(nav
            .attestation_for(&target)
            .unwrap()
            .check_strings(
                target.process_key(),
                "https://example.com",
                RENDER_OPERATION_NAME
            )
            .is_denied());
    }

    #[test]
    fn denying_attestation_blocks_dispatch_and_records_no_request() {
        let (factory, seen) = recording_factory();
        let mut nav = navigator(factory, SiteIsolationPolicy::default(), opts(4));
        let target = site("https://example.com");
        nav.register_attestation(
            ProcessCapabilityAttestation::new(target.process_key().clone())
                .grant_any(&[Operation::FileWrite]),
        );
        let result = nav.navigate("https://example.com", HTML);
        assert_eq!(
            result.fallback_reason().unwrap(),
            &FallbackReason::AttestationDenied {
                process_key: target.process_key().as_str().to_string(),
                reason: "process origin:https://example.com is not attested for read-dom at origin https://example.com".to_string(),
            }
        );
        assert!(seen.borrow().is_empty(), "no bytes may reach the child");
    }

    #[test]
    fn auto_attest_off_without_attestation_falls_back() {
        let (factory, seen) = recording_factory();
        let mut nav =
            navigator(factory, SiteIsolationPolicy::default(), opts(4)).with_auto_attest(false);
        let result = nav.navigate("https://example.com", HTML);
        assert!(matches!(
            result.fallback_reason(),
            Some(FallbackReason::AttestationMissing { .. })
        ));
        assert!(seen.borrow().is_empty());
    }

    #[test]
    fn attestation_bound_to_another_key_does_not_authorize_child() {
        let (factory, seen) = recording_factory();
        let mut nav =
            navigator(factory, SiteIsolationPolicy::default(), opts(4)).with_auto_attest(false);
        let other = site("https://example.org");
        nav.register_attestation(
            ProcessCapabilityAttestation::new(other.process_key().clone())
                .grant(&other.origin_tuple().unwrap(), &[RENDER_OPERATION]),
        );
        let result = nav.navigate("https://example.com", HTML);
        assert!(matches!(
            result.fallback_reason(),
            Some(FallbackReason::AttestationMissing { .. })
        ));
        assert!(seen.borrow().is_empty());
    }

    // --- reuse, eviction and lifecycle ---

    #[test]
    fn pool_eviction_kills_the_least_recently_used_child() {
        let (factory, _) = recording_factory();
        let mut nav = navigator(factory, SiteIsolationPolicy::default(), opts(2));
        nav.navigate("https://a.example", HTML);
        nav.navigate("https://b.example", HTML);
        nav.navigate("https://a.example/again", HTML); // refresh A
        nav.navigate("https://c.example", HTML); // spawns 3, evicts 2
        assert_eq!(nav.child_count(), 2);
        assert!(nav
            .supervisor()
            .children()
            .any(|child| child.child_id() == 1));
        assert!(nav
            .supervisor()
            .children()
            .any(|child| child.child_id() == 3));
    }

    #[test]
    fn reuse_refreshes_lru_recency() {
        let (factory, _) = recording_factory();
        let mut nav = navigator(Rc::clone(&factory), SiteIsolationPolicy::default(), opts(3));
        nav.navigate("https://a.example", HTML);
        nav.navigate("https://b.example", HTML);
        nav.navigate("https://a.example/again", HTML);
        let last_used = nav
            .supervisor()
            .children()
            .map(|child| (child.child_id(), child.last_used()))
            .collect::<Vec<_>>();
        assert!(last_used[0].1 > last_used[1].1, "{last_used:?}");
    }

    #[test]
    fn child_ids_are_unique_and_use_the_child_mode_contract() {
        let (factory, _) = recording_factory();
        let mut nav = navigator(Rc::clone(&factory), SiteIsolationPolicy::default(), opts(4));
        nav.navigate("https://a.example", HTML);
        nav.navigate("https://b.example", HTML);
        let specs = factory.borrow().spawned_specs().to_vec();
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[0].child_id, 1);
        assert_eq!(specs[1].child_id, 2);
        assert_eq!(specs[0].argv(), vec!["--child-mode", "1"]);
        assert_eq!(specs[1].argv(), vec!["--child-mode", "2"]);
    }

    #[test]
    fn shutdown_kills_every_child() {
        let (factory, _) = recording_factory();
        let mut nav = navigator(Rc::clone(&factory), SiteIsolationPolicy::default(), opts(4));
        nav.navigate("https://a.example", HTML);
        nav.navigate("https://b.example", HTML);
        nav.shutdown();
        assert_eq!(nav.child_count(), 0);
        assert_eq!(factory.borrow().killed_ids(), vec![1, 2]);
    }

    // --- response data and fallback ---

    #[test]
    fn response_hash_is_propagated_as_data() {
        let (mut nav, _) = standard();
        let result = nav.navigate("https://example.com", HTML);
        assert_eq!(result.receipt().unwrap().pixel_hash, HASH);
        assert!(result.status_line().contains(HASH));
    }

    #[test]
    fn receipt_records_child_id_request_id_and_reuse_flag() {
        let (mut nav, _) = standard();
        let first = nav.navigate("https://example.com", HTML);
        let receipt = first.receipt().unwrap();
        assert_eq!(receipt.child_id, 1);
        assert_eq!(receipt.request_id, 1);
        assert!(!receipt.reused);
        assert_eq!(
            receipt.process_key,
            site("https://example.com").process_key().as_str()
        );
        let second = nav.navigate("https://example.com/next", HTML);
        let receipt = second.receipt().unwrap();
        assert_eq!(receipt.request_id, 2);
        assert!(receipt.reused);
    }

    #[test]
    fn correlation_mismatch_is_reported_as_bad_response() {
        let factory = FakeChildFactory::with_responder(|request| IpcResponse {
            request_id: request.request_id.wrapping_add(100),
            child_id: request.child_id,
            status: ResponseStatus::Ok,
            reason: String::new(),
            payload: HASH.to_string(),
        });
        let mut nav = navigator(factory, SiteIsolationPolicy::default(), opts(4));
        let result = nav.navigate("https://example.com", HTML);
        assert!(matches!(
            result.fallback_reason(),
            Some(FallbackReason::BadResponse { detail }) if detail.contains("correlation")
        ));
    }

    #[test]
    fn denied_status_response_falls_back_to_local() {
        let factory = FakeChildFactory::with_responder(|request| IpcResponse {
            request_id: request.request_id,
            child_id: request.child_id,
            status: ResponseStatus::Denied,
            reason: "fake policy".to_string(),
            payload: String::new(),
        });
        let mut nav = navigator(factory, SiteIsolationPolicy::default(), opts(4));
        let result = nav.navigate("https://example.com", HTML);
        assert!(matches!(
            result.fallback_reason(),
            Some(FallbackReason::BadResponse { detail }) if detail.contains("denied")
        ));
    }

    #[test]
    fn error_status_response_falls_back_to_local() {
        let factory = FakeChildFactory::with_responder(|request| IpcResponse {
            request_id: request.request_id,
            child_id: request.child_id,
            status: ResponseStatus::Error,
            reason: "fake render failure".to_string(),
            payload: String::new(),
        });
        let mut nav = navigator(factory, SiteIsolationPolicy::default(), opts(4));
        let result = nav.navigate("https://example.com", HTML);
        assert!(matches!(
            result.fallback_reason(),
            Some(FallbackReason::BadResponse { detail }) if detail.contains("error")
        ));
    }

    #[test]
    fn silent_child_times_out_and_falls_back() {
        let mut options = opts(4);
        options.timeout = IpcTimeout::from_millis(2);
        let mut nav = navigator(
            FakeChildFactory::silent(),
            SiteIsolationPolicy::default(),
            options,
        );
        let result = nav.navigate("https://example.com", HTML);
        assert!(matches!(
            result.fallback_reason(),
            Some(FallbackReason::Ipc { detail }) if detail.contains("timeout")
        ));
    }

    #[test]
    fn fallback_does_not_change_current_site() {
        let (factory, _) = recording_factory();
        let mut nav = navigator(factory, SiteIsolationPolicy::default(), opts(4));
        nav.navigate("https://example.com", HTML);
        let target = site("https://example.org");
        nav.register_attestation(
            ProcessCapabilityAttestation::new(target.process_key().clone())
                .grant_any(&[Operation::FileWrite]),
        );
        nav.navigate("https://example.org", HTML);
        assert_eq!(nav.current_site(), Some(&site("https://example.com")));
    }

    #[test]
    fn fallback_after_spawn_leaves_the_child_in_the_pool() {
        let factory = FakeChildFactory::with_responder(|request| IpcResponse {
            request_id: request.request_id,
            child_id: request.child_id,
            status: ResponseStatus::Error,
            reason: "nope".to_string(),
            payload: String::new(),
        });
        let mut nav = navigator(factory, SiteIsolationPolicy::default(), opts(4));
        assert!(!nav.navigate("https://example.com", HTML).is_dispatched());
        assert_eq!(nav.child_count(), 1);
        assert!(nav.current_site().is_none());
    }

    #[test]
    fn unmappable_origin_falls_back_without_spawning() {
        let (factory, seen) = recording_factory();
        let mut nav = navigator(factory, SiteIsolationPolicy::default(), opts(4));
        for location in ["about:welcome", "about:settings", "page.html", "./local"] {
            let result = nav.navigate(location, HTML);
            assert_eq!(
                result.fallback_reason(),
                Some(&FallbackReason::UnmappableOrigin {
                    location: location.to_string()
                })
            );
        }
        assert_eq!(nav.child_count(), 0);
        assert!(seen.borrow().is_empty());
    }

    #[test]
    fn local_renderer_still_produces_pixels_after_a_fallback() {
        let (mut nav, _) = standard();
        let result = nav.navigate("page.html", HTML);
        assert!(!result.is_dispatched());
        // The parent's own engine remains the display path; this proves the
        // local render works independently of any child response.
        let page = gudea_browser::render_html_source(HTML, 800).unwrap();
        assert!(page.canvas.width() > 0);
        assert!(page.canvas.height() > 0);
        assert!(!page.canvas.pixels().is_empty());
    }

    #[test]
    fn fallback_reason_display_is_human_readable() {
        assert_eq!(
            FallbackReason::Disabled.to_string(),
            "process-backed mode disabled"
        );
        assert!(FallbackReason::AttestationDenied {
            process_key: "origin:https://example.com".to_string(),
            reason: "no grant".to_string(),
        }
        .to_string()
        .contains("no grant"));
        assert!(FallbackReason::Ipc {
            detail: "boom".to_string()
        }
        .to_string()
        .contains("boom"));
        assert!(FallbackReason::BadResponse {
            detail: "bad".to_string()
        }
        .to_string()
        .contains("bad"));
    }

    #[test]
    fn navigators_have_independent_pool_and_site_state() {
        let (factory_a, _) = recording_factory();
        let (factory_b, _) = recording_factory();
        let mut a = navigator(factory_a, SiteIsolationPolicy::default(), opts(4));
        let mut b = navigator(factory_b, SiteIsolationPolicy::default(), opts(4));
        a.navigate("https://a.example", HTML);
        assert_eq!(a.child_count(), 1);
        assert_eq!(b.child_count(), 0);
        assert!(b.current_site().is_none());
        b.navigate("https://b.example", HTML);
        assert_eq!(a.current_site(), Some(&site("https://a.example")));
        assert_eq!(b.current_site(), Some(&site("https://b.example")));
    }

    #[test]
    fn supervisor_configuration_errors_are_reported_at_construction() {
        assert!(matches!(
            ProcessBackedNavigator::new("", SiteIsolationPolicy::default(), opts(4)),
            Err(SupervisorError::EmptyBinaryPath)
        ));
        assert!(matches!(
            ProcessBackedNavigator::new("/fake/gudea", SiteIsolationPolicy::default(), opts(0)),
            Err(SupervisorError::InvalidMaxChildren)
        ));
    }

    #[test]
    fn custom_token_id_is_used_in_requests() {
        let (factory, seen) = recording_factory();
        let mut nav = navigator(factory, SiteIsolationPolicy::default(), opts(4));
        nav.token_id = 99;
        nav.navigate("https://example.com", HTML);
        assert_eq!(seen.borrow()[0].token_id, 99);
    }
}
