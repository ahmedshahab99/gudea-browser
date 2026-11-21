//! Fingerprinting defenses: header normalization policy and
//! navigator-property masking hints.
//!
//! # Status (honest)
//!
//! * **Header normalization policy — Implemented and tested.** The policy is
//!   pure *data* ([`FingerprintPolicy`], [`COMMON_PROFILE`]) plus a
//!   deterministic function ([`normalize_headers`]) producing normalized
//!   header values. Applying it to live network requests is **Planned**
//!   (network-layer integration).
//! * **Navigator-property masking hints — Planned.**
//!   [`NAVIGATOR_MASKING_HINTS`] is *data only*: **nothing in GUDEA applies
//!   it today**. The future DOM layer will read these hints when exposing
//!   `navigator` and related surfaces. Do not treat these values as active
//!   defenses.
//!
//! # Why a "common profile"
//!
//! Fingerprints work by *difference*: any per-client variation (installed
//! fonts via `Accept-Language`, browser build via `Sec-CH-UA`, …) splits
//! users into small groups. The policy therefore pins every
//! privacy-sensitive header to **one fixed value** shared by all GUDEA
//! clients, chosen to resemble the single most common desktop browser
//! profile so normalized clients also blend into a large browser crowd.
//! Trade-off: the fixed values intentionally do not advertise GUDEA's
//! engine identity — the exact strings are policy data and can be re-tuned
//! without code changes. `Accept-Encoding` is limited to codings the
//! std-only network stack can actually decode.

use std::fmt;

/// Fixed, per-client-constant values for privacy-sensitive request headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FingerprintPolicy {
    /// Value sent for `Accept`.
    pub accept: &'static str,
    /// Value sent for `Accept-Language`.
    pub accept_language: &'static str,
    /// Value sent for `Accept-Encoding`.
    pub accept_encoding: &'static str,
    /// Value sent for `Sec-CH-UA`.
    pub sec_ch_ua: &'static str,
    /// Value sent for `Sec-CH-UA-Mobile`.
    pub sec_ch_ua_mobile: &'static str,
    /// Value sent for `Sec-CH-UA-Platform`.
    pub sec_ch_ua_platform: &'static str,
}

/// The privacy-protective common profile: identical for every GUDEA client.
pub const COMMON_PROFILE: FingerprintPolicy = FingerprintPolicy {
    accept: "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8",
    accept_language: "en-US,en;q=0.5",
    accept_encoding: "gzip, deflate",
    sec_ch_ua: "\"Not.A/Brand\";v=\"8\", \"Chromium\";v=\"120\", \"Google Chrome\";v=\"120\"",
    sec_ch_ua_mobile: "?0",
    sec_ch_ua_platform: "\"Windows\"",
};

impl FingerprintPolicy {
    /// The fixed value for a header name (ASCII case-insensitive), or `None`
    /// when the header is not part of the policy (it passes through
    /// unchanged).
    pub fn value_for(&self, name: &str) -> Option<&'static str> {
        if name.eq_ignore_ascii_case("accept") {
            Some(self.accept)
        } else if name.eq_ignore_ascii_case("accept-language") {
            Some(self.accept_language)
        } else if name.eq_ignore_ascii_case("accept-encoding") {
            Some(self.accept_encoding)
        } else if name.eq_ignore_ascii_case("sec-ch-ua") {
            Some(self.sec_ch_ua)
        } else if name.eq_ignore_ascii_case("sec-ch-ua-mobile") {
            Some(self.sec_ch_ua_mobile)
        } else if name.eq_ignore_ascii_case("sec-ch-ua-platform") {
            Some(self.sec_ch_ua_platform)
        } else {
            None
        }
    }

    /// Header names covered by the policy, in a stable order.
    pub fn covered_headers() -> &'static [&'static str] {
        &[
            "accept",
            "accept-language",
            "accept-encoding",
            "sec-ch-ua",
            "sec-ch-ua-mobile",
            "sec-ch-ua-platform",
        ]
    }
}

impl fmt::Display for FingerprintPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "FingerprintPolicy(common profile, {} headers)",
            Self::covered_headers().len()
        )
    }
}

/// Produce the normalized form of a header list under `policy`.
///
/// Headers named by the policy (matched ASCII case-insensitively) get the
/// policy's fixed value; every other header is passed through unchanged.
/// The function is deterministic: the same input and policy always produce
/// the same output (this is tested).
pub fn normalize_headers(
    headers: &[(String, String)],
    policy: &FingerprintPolicy,
) -> Vec<(String, String)> {
    headers
        .iter()
        .map(|(name, value)| match policy.value_for(name) {
            Some(fixed) => (name.clone(), fixed.to_string()),
            None => (name.clone(), value.clone()),
        })
        .collect()
}

/// Masking hints for the DOM layer's `navigator` (and friends) surface.
///
/// **Status: Planned — data only.** These values are NOT applied anywhere in
/// GUDEA today; the future DOM layer will use them to answer
/// `navigator.webdriver`, `navigator.languages`, `navigator.hardwareConcurrency`,
/// etc. with low-entropy values instead of per-client truth.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavigatorMaskingHints {
    /// `navigator.webdriver` must answer `false` even under automation.
    pub webdriver_forced_false: bool,
    /// Fixed `navigator.languages` value.
    pub languages: &'static [&'static str],
    /// Fixed `navigator.hardwareConcurrency` value.
    pub hardware_concurrency: u32,
    /// Fixed `navigator.deviceMemory` value (GiB).
    pub device_memory_gib: u32,
    /// Fixed `navigator.maxTouchPoints` value.
    pub max_touch_points: u32,
    /// Fixed `navigator.plugins.length` value (frozen, non-enumerable).
    pub plugin_count: u32,
    /// Whether to add low-entropy noise to canvas readbacks.
    pub canvas_noise: bool,
    /// Fixed `WEBGL_debug_renderer_info` vendor string.
    pub webgl_vendor: &'static str,
    /// Fixed `WEBGL_debug_renderer_info` renderer string.
    pub webgl_renderer: &'static str,
}

/// The default masking hints (data only — see the type docs).
pub const NAVIGATOR_MASKING_HINTS: NavigatorMaskingHints = NavigatorMaskingHints {
    webdriver_forced_false: true,
    languages: &["en-US", "en"],
    hardware_concurrency: 4,
    device_memory_gib: 8,
    max_touch_points: 0,
    plugin_count: 3,
    canvas_noise: true,
    webgl_vendor: "Google Inc. (Google)",
    webgl_renderer: "ANGLE (Google, Vulkan 1.3.0 (SwiftShader Device (Subzero)), SwiftShader)",
};

#[cfg(test)]
mod tests {
    use super::*;

    fn headers() -> Vec<(String, String)> {
        vec![
            ("Accept".to_string(), "text/plain".to_string()),
            ("accept-language".to_string(), "de-DE,de;q=0.9".to_string()),
            (
                "Sec-CH-UA".to_string(),
                "\"WeirdBrowser\";v=\"7\"".to_string(),
            ),
            ("User-Agent".to_string(), "Gudea/0.1".to_string()),
        ]
    }

    #[test]
    fn normalization_is_deterministic() {
        let a = normalize_headers(&headers(), &COMMON_PROFILE);
        let b = normalize_headers(&headers(), &COMMON_PROFILE);
        assert_eq!(a, b);
    }

    #[test]
    fn known_headers_are_pinned() {
        let out = normalize_headers(&headers(), &COMMON_PROFILE);
        assert_eq!(out[0].1, COMMON_PROFILE.accept);
        assert_eq!(out[1].1, COMMON_PROFILE.accept_language);
        assert_eq!(out[2].1, COMMON_PROFILE.sec_ch_ua);
    }

    #[test]
    fn name_matching_is_case_insensitive() {
        let hs = vec![("ACCEPT-LANGUAGE".to_string(), "fr".to_string())];
        let out = normalize_headers(&hs, &COMMON_PROFILE);
        assert_eq!(out[0].1, COMMON_PROFILE.accept_language);
    }

    #[test]
    fn unknown_headers_pass_through() {
        let out = normalize_headers(&headers(), &COMMON_PROFILE);
        assert_eq!(out[3].0, "User-Agent");
        assert_eq!(out[3].1, "Gudea/0.1");
    }

    #[test]
    fn covered_header_list_is_stable() {
        assert_eq!(FingerprintPolicy::covered_headers().len(), 6);
        assert!(FingerprintPolicy::covered_headers().contains(&"sec-ch-ua-platform"));
    }

    #[test]
    fn masking_hints_are_data_only() {
        let h = NAVIGATOR_MASKING_HINTS.clone();
        assert!(h.webdriver_forced_false);
        assert_eq!(h.languages, ["en-US", "en"]);
        assert_eq!(h.hardware_concurrency, 4);
        // Documented loudly in the type docs: no code applies these hints yet.
    }
}
