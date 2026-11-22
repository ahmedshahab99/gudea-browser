//! Safe filename derivation from URLs/paths, with collision handling.
//!
//! This is pure string work: no filesystem access, no network. The manager
//! combines [`derive_filename`] with the set of already-used target names to
//! produce a collision-free target via [`allocate_filename`].

/// Upper bound on a derived filename, in bytes (char-boundary safe truncation).
pub const MAX_FILENAME_LEN: usize = 120;

/// Derive a single safe filename from a URL or path.
///
/// Steps, in order:
/// 1. Drop any query (`?`) and fragment (`#`).
/// 2. Keep only the last path segment (both `/` and `\` count as separators).
/// 3. Percent-decode `%XX` sequences (then re-sanitize, so an encoded `%2F`
///    cannot smuggle a directory separator back in).
/// 4. Replace every character outside `[A-Za-z0-9._-]` with `_`, collapsing
///    whitespace runs; trim leading/trailing dots, underscores and spaces.
/// 5. Fall back to `"download"` when nothing usable remains.
/// 6. Prefix Windows device names (`CON`, `NUL`, `COM1`…`LPT9`) with `_`.
/// 7. Truncate to [`MAX_FILENAME_LEN`] on a character boundary.
///
/// The result never contains a path separator, a control character, or a
/// leading dot. It is a *name*, not a path — the embedder chooses the download
/// directory.
pub fn derive_filename(raw: &str) -> String {
    let without_query = match raw.find(['?', '#']) {
        Some(i) => &raw[..i],
        None => raw,
    };
    let segment = without_query
        .rsplit(|c| c == '/' || c == '\\')
        .next()
        .unwrap_or("");
    let decoded_bytes = percent_decode(segment.as_bytes());
    let decoded = String::from_utf8_lossy(&decoded_bytes);

    let mut name = String::with_capacity(decoded.len());
    for ch in decoded.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
            name.push(ch);
        } else if ch.is_ascii_whitespace() {
            if !name.is_empty() && !name.ends_with('_') {
                name.push('_');
            }
        } else {
            name.push('_');
        }
    }

    let trimmed = name.trim_matches(|c| c == '.' || c == '_' || c == ' ');
    let mut name = if trimmed.is_empty() {
        "download".to_string()
    } else {
        trimmed.to_string()
    };

    if is_windows_reserved(&name) {
        name.insert(0, '_');
    }
    truncate_char_boundary(&mut name, MAX_FILENAME_LEN);
    name
}

/// Return a name that does not collide (case-insensitively) with any name in
/// `used`, adding ` (1)`, ` (2)`, … before the extension as needed.
///
/// If `desired` is already unique it is returned unchanged. The search space
/// is bounded by `used.len() + 1` iterations, so it always terminates.
pub fn allocate_filename(desired: &str, used: &[String]) -> String {
    if !used.iter().any(|u| u.eq_ignore_ascii_case(desired)) {
        return desired.to_string();
    }
    let (base, ext) = split_extension(desired);
    for n in 1..=used.len() + 1 {
        let candidate = format!("{} ({}){}", base, n, ext);
        if !used.iter().any(|u| u.eq_ignore_ascii_case(&candidate)) {
            return candidate;
        }
    }
    // Unreachable with a well-formed loop, but keep a total function.
    format!("{} ({}){}", base, used.len() + 2, ext)
}

/// Split `"archive.tar.gz"` into `("archive.tar", ".gz")`. A leading dot is
/// part of the name, not an extension (`".bashrc"` → `(".bashrc", "")`).
fn split_extension(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

fn percent_decode(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(a), Some(b)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push(a * 16 + b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn is_windows_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    let generic = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL");
    let numbered = (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem.len() == 4
        && stem.as_bytes()[3].is_ascii_digit()
        && stem.as_bytes()[3] != b'0';
    generic || numbered
}

fn truncate_char_boundary(name: &mut String, max: usize) {
    if name.len() <= max {
        return;
    }
    let mut end = max;
    while end > 0 && !name.is_char_boundary(end) {
        end -= 1;
    }
    name.truncate(end);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_query_and_fragment() {
        assert_eq!(
            derive_filename("https://x.test/a.zip?token=1#part"),
            "a.zip"
        );
    }

    #[test]
    fn takes_last_segment_and_both_separators() {
        assert_eq!(derive_filename("a/b/c.txt"), "c.txt");
        assert_eq!(derive_filename("C:\\tmp\\thing.bin"), "thing.bin");
    }

    #[test]
    fn sanitizes_unsafe_characters() {
        assert_eq!(derive_filename("a b:c*d?e"), "a_b_c_d");
    }

    #[test]
    fn percent_encoded_separator_cannot_escape() {
        assert_eq!(
            derive_filename("https://x.test/%2E%2E%2Fetc%2Fpasswd"),
            "etc_passwd"
        );
    }

    #[test]
    fn empty_and_dot_names_fall_back() {
        assert_eq!(derive_filename("https://x.test/"), "download");
        assert_eq!(derive_filename("..."), "download");
    }

    #[test]
    fn windows_reserved_names_are_prefixed() {
        assert_eq!(derive_filename("CON"), "_CON");
        assert_eq!(derive_filename("nul.txt"), "_nul.txt");
        assert_eq!(derive_filename("COM1"), "_COM1");
    }

    #[test]
    fn collisions_append_number_before_extension() {
        let used = vec!["a.zip".to_string(), "a (1).zip".to_string()];
        assert_eq!(allocate_filename("a.zip", &used), "a (2).zip");
    }

    #[test]
    fn collision_check_is_case_insensitive() {
        let used = vec!["REPORT.PDF".to_string()];
        assert_eq!(allocate_filename("report.pdf", &used), "report (1).pdf");
    }

    #[test]
    fn unique_name_is_unchanged() {
        let used = vec!["other.bin".to_string()];
        assert_eq!(allocate_filename("a.bin", &used), "a.bin");
    }

    #[test]
    fn truncation_is_char_boundary_safe_and_bounded() {
        let long = format!("{}.bin", "x".repeat(MAX_FILENAME_LEN + 50));
        let out = derive_filename(&long);
        assert!(out.len() <= MAX_FILENAME_LEN);
        assert!(out.is_char_boundary(out.len()));
    }
}
