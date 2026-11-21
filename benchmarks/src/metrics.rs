//! Timing statistics — `std::time::Instant` only. No external crates.
//!
//! Every [`Timing`] value is computed from durations actually measured
//! during the current process run. Nothing here estimates, interpolates,
//! or carries numbers across runs.

use std::time::{Duration, Instant};

/// Statistics over N measured iterations of one workload.
///
/// All fields are wall-clock durations measured with [`std::time::Instant`].
#[derive(Debug, Clone)]
pub struct Timing {
    /// Number of measured iterations (samples).
    pub iterations: usize,
    /// Fastest iteration.
    pub min: Duration,
    /// Middle iteration (mean of the two middle samples when N is even).
    pub median: Duration,
    /// Arithmetic mean per iteration (truncated to whole nanoseconds).
    pub mean: Duration,
    /// Slowest iteration.
    pub max: Duration,
    /// Sum of all iterations.
    pub total: Duration,
}

impl Timing {
    /// Computes statistics from measured per-iteration samples.
    ///
    /// # Panics
    ///
    /// Panics when `samples` is empty — the harness always measures at
    /// least one iteration.
    pub fn from_samples(samples: &[Duration]) -> Self {
        assert!(
            !samples.is_empty(),
            "Timing::from_samples needs >= 1 sample"
        );
        let mut sorted = samples.to_vec();
        sorted.sort();
        let n = sorted.len();
        let min = sorted[0];
        let max = sorted[n - 1];
        let total: Duration = sorted.iter().sum();
        let median = if n % 2 == 1 {
            sorted[n / 2]
        } else {
            (sorted[n / 2 - 1] + sorted[n / 2]) / 2
        };
        let mean = total / n as u32;
        Timing {
            iterations: n,
            min,
            median,
            mean,
            max,
            total,
        }
    }
}

/// Runs `run` exactly `iterations` times, timing each call with
/// [`std::time::Instant`]. Returns the statistics plus the per-iteration
/// return values (real output counts produced by the measured runs).
pub fn time_iterations<F: FnMut() -> usize>(iterations: usize, mut run: F) -> (Timing, Vec<usize>) {
    assert!(iterations >= 1, "time_iterations needs >= 1 iteration");
    let mut samples: Vec<Duration> = Vec::with_capacity(iterations);
    let mut results: Vec<usize> = Vec::with_capacity(iterations);
    for _ in 0..iterations {
        let start = Instant::now();
        let out = run();
        samples.push(start.elapsed());
        results.push(out);
    }
    (Timing::from_samples(&samples), results)
}

/// Formats a duration with an adaptive ASCII unit (ns / us / ms / s),
/// three decimal places. Formatting only — the value is the measured one.
pub fn fmt_duration(d: Duration) -> String {
    let ns = d.as_nanos() as f64;
    if ns < 1_000.0 {
        format!("{:.3} ns", ns)
    } else if ns < 1_000_000.0 {
        format!("{:.3} us", ns / 1_000.0)
    } else if ns < 1_000_000_000.0 {
        format!("{:.3} ms", ns / 1_000_000.0)
    } else {
        format!("{:.3} s", ns / 1_000_000_000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timing_stats_odd_and_even() {
        let ms = |n: u64| Duration::from_millis(n);
        let t = Timing::from_samples(&[ms(3), ms(1), ms(2)]);
        assert_eq!(t.iterations, 3);
        assert_eq!(t.min, ms(1));
        assert_eq!(t.median, ms(2));
        assert_eq!(t.max, ms(3));
        assert_eq!(t.total, ms(6));
        assert_eq!(t.mean, ms(2));

        let t = Timing::from_samples(&[ms(4), ms(10), ms(6), ms(8)]);
        assert_eq!(t.median, ms(7)); // (6 + 8) / 2
        assert_eq!(t.mean, ms(7)); // 28 / 4
    }

    #[test]
    fn time_iterations_measures_and_collects() {
        let mut calls = 0usize;
        let (t, results) = time_iterations(3, || {
            calls += 1;
            calls * 10
        });
        assert_eq!(t.iterations, 3);
        assert_eq!(results, vec![10, 20, 30]);
        assert!(t.total >= t.min && t.total >= t.max);
        assert!(t.min <= t.median && t.median <= t.max);
    }

    #[test]
    fn duration_formatting_is_adaptive() {
        assert!(fmt_duration(Duration::from_nanos(500)).ends_with("ns"));
        assert!(fmt_duration(Duration::from_micros(5)).ends_with("us"));
        assert!(fmt_duration(Duration::from_millis(5)).ends_with("ms"));
        assert!(fmt_duration(Duration::from_secs(5)).ends_with("s"));
    }
}
