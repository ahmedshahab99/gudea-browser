//! Command-line parsing for `gudea-bench`, std-only.
//!
//! Every flag maps to a [`Workload`] selection or a timing parameter; no
//! flag changes what a number means. All printed numbers come from live
//! [`std::time::Instant`] measurements during the current run.

/// Which generated workload sizes to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    /// Small inputs — quick smoke runs (also the default).
    Small,
    /// Medium inputs — the default for comparing engine stages.
    Medium,
    /// Large inputs — longer runs for stable medians.
    Large,
}

impl Profile {
    /// The exact lowercase name used on the command line.
    pub fn as_str(self) -> &'static str {
        match self {
            Profile::Small => "small",
            Profile::Medium => "medium",
            Profile::Large => "large",
        }
    }

    fn from_str(value: &str) -> Option<Self> {
        match value {
            "small" => Some(Profile::Small),
            "medium" => Some(Profile::Medium),
            "large" => Some(Profile::Large),
            _ => None,
        }
    }
}

/// A parsed `gudea-bench` invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    /// Generated input size profile.
    pub profile: Profile,
    /// Only run this stage (`None` runs every stage).
    pub stage: Option<String>,
    /// Measured iterations per stage (at least 1).
    pub iterations: u32,
    /// Emit machine-readable JSON instead of a text report.
    pub json: bool,
    /// Optional HTML file for the HTML-parse workload instead of generated input.
    pub input: Option<String>,
    /// Viewport width used by layout/render workloads, in CSS pixels.
    pub width: u32,
    /// Print usage and exit successfully.
    pub help: bool,
}

impl Default for Args {
    fn default() -> Self {
        Args {
            profile: Profile::Small,
            stage: None,
            iterations: 5,
            json: false,
            input: None,
            width: 1280,
            help: false,
        }
    }
}

/// Maps `argv` (program name already stripped) to [`Args`].
///
/// `Err` carries the exact line to print on stderr. Unknown flags and
/// missing values are rejected rather than silently ignored.
pub fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut out = Args::default();
    let mut i = 0usize;
    while i < args.len() {
        let arg = args[i].as_str();
        let mut value = |flag: &str| -> Result<String, String> {
            i += 1;
            args.get(i)
                .cloned()
                .ok_or_else(|| format!("gudea-bench: {flag} needs a value"))
        };
        match arg {
            "--help" | "-h" => out.help = true,
            "--json" => out.json = true,
            "--profile" | "-p" => {
                let raw = value(arg)?;
                out.profile = Profile::from_str(&raw).ok_or_else(|| {
                    format!("gudea-bench: unknown profile {raw:?} (use small, medium or large)")
                })?;
            }
            "--stage" | "-s" => out.stage = Some(value(arg)?),
            "--iterations" | "-n" => {
                let raw = value(arg)?;
                let parsed = raw
                    .parse::<u32>()
                    .map_err(|_| format!("gudea-bench: invalid iteration count {raw:?}"))?;
                if parsed == 0 {
                    return Err("gudea-bench: --iterations must be at least 1".to_string());
                }
                if parsed > 1000 {
                    return Err("gudea-bench: --iterations may not exceed 1000".to_string());
                }
                out.iterations = parsed;
            }
            "--input" | "-f" => out.input = Some(value(arg)?),
            "--width" => {
                let raw = value(arg)?;
                let parsed = raw
                    .parse::<u32>()
                    .map_err(|_| format!("gudea-bench: invalid width {raw:?}"))?;
                if parsed == 0 {
                    return Err("gudea-bench: --width must be at least 1".to_string());
                }
                out.width = parsed;
            }
            other => {
                return Err(format!("gudea-bench: unexpected argument {other:?}"));
            }
        }
        i += 1;
    }
    Ok(out)
}

/// The exact `gudea-bench --help` text.
pub fn usage() -> String {
    format!(
        "gudea-bench — real, measured performance of every GUDEA engine stage\n\
         \n\
         usage:\n\
         \x20 gudea-bench [options]\n\
         \n\
         options:\n\
         \x20 -p, --profile NAME    generated input size: small (default), medium, large\n\
         \x20 -s, --stage ID        run only one stage (see the list below)\n\
         \x20 -n, --iterations N    measured iterations per stage, 1..=1000 (default 5)\n\
         \x20 -f, --input FILE      use FILE for the html-parse stage instead of generated HTML\n\
         \x20 --width N            layout viewport width in CSS px (default 1280)\n\
         \x20 --json               emit a machine-readable JSON report\n\
         \x20 -h, --help            print this help\n\
         \n\
         stages: {}\n\
         \n\
         Every number printed is measured on this machine with std::time::Instant\n\
         during this run. No benchmark numbers are stored in the source or docs.",
        crate::workloads::STAGE_IDS.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn defaults_are_quick_and_honest() {
        let a = parse_args(&[]).unwrap();
        assert_eq!(a.profile, Profile::Small);
        assert_eq!(a.iterations, 5);
        assert_eq!(a.width, 1280);
        assert!(!a.json);
        assert!(!a.help);
    }

    #[test]
    fn parses_every_flag() {
        let a = parse_args(&argv(&[
            "--profile",
            "large",
            "--stage",
            "html-parse",
            "--iterations",
            "9",
            "--input",
            "page.html",
            "--width",
            "800",
            "--json",
        ]))
        .unwrap();
        assert_eq!(a.profile, Profile::Large);
        assert_eq!(a.stage.as_deref(), Some("html-parse"));
        assert_eq!(a.iterations, 9);
        assert_eq!(a.input.as_deref(), Some("page.html"));
        assert_eq!(a.width, 800);
        assert!(a.json);
    }

    #[test]
    fn short_flags_are_accepted() {
        let a = parse_args(&argv(&[
            "-p", "medium", "-s", "js-fib", "-n", "3", "-f", "x.html",
        ]))
        .unwrap();
        assert_eq!(a.profile, Profile::Medium);
        assert_eq!(a.stage.as_deref(), Some("js-fib"));
        assert_eq!(a.iterations, 3);
    }

    #[test]
    fn rejects_bad_values() {
        assert!(parse_args(&argv(&["--profile", "huge"])).is_err());
        assert!(parse_args(&argv(&["--iterations", "0"])).is_err());
        assert!(parse_args(&argv(&["--iterations", "x"])).is_err());
        assert!(parse_args(&argv(&["--iterations", "1001"])).is_err());
        assert!(parse_args(&argv(&["--width", "0"])).is_err());
        assert!(parse_args(&argv(&["--nope"])).is_err());
        assert!(parse_args(&argv(&["--profile"])).is_err());
    }

    #[test]
    fn lists_all_stages_in_usage() {
        let help = usage();
        for id in crate::workloads::STAGE_IDS {
            assert!(help.contains(id), "usage omits stage {id:?}");
        }
    }

    #[test]
    fn parses_every_registered_stage_id() {
        for id in crate::workloads::STAGE_IDS {
            let args = parse_args(&argv(&["--stage", id])).unwrap();
            assert_eq!(args.stage.as_deref(), Some(*id));
        }
    }
}
