use serde::Serialize;

use crate::checks::NAMES;

/// 90% two-sided, so 5% on each side.
pub const Z: f64 = 1.644_853_626_951_472_2;

/// Limits for a FAIL when 1 to 7 checks apply: the 5% is shared between them. Without this,
/// several chances of a false alarm push the overall rate past 5%.
const FAIL_Z: [f64; NAMES.len()] = [
    Z, 1.959_964, 2.128_045, 2.241_403, 2.326_348, 2.393_980, 2.449_998,
];

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Verdict {
    Pass,
    Fail,
    Inconclusive,
}

/// Interval for the increase in failure rate between paired runs (Tango, 1998).
/// `z` sets the confidence; `b` and `c` count requests that failed only in the new or only in the
/// old run. They are not whole numbers when requests are grouped.
pub fn increase(b: f64, c: f64, n: f64, z: f64) -> (f64, f64) {
    let observed = (b - c) / n;
    // How many standard errors the data sits from a true increase of `d`.
    let score = |d: f64| {
        // Most likely rate of `better` pairs if the true increase were `d`.
        let linear = (2.0 * n - b + c) * d - b - c;
        let constant = -c * d * (1.0 - d);
        let root = (linear * linear - 8.0 * n * constant).max(0.0).sqrt();
        let rate = (root - linear) / (4.0 * n);
        let variance = n * (2.0 * rate + d * (1.0 - d));
        (b - c - n * d) / variance.max(f64::MIN_POSITIVE).sqrt()
    };
    // The score grows with distance from `observed`, so bisect towards each end.
    let bound = |end: f64| {
        let (mut inside, mut outside) = (observed, end);
        for _ in 0..60 {
            let middle = (inside + outside) / 2.0;
            if score(middle).abs() < z {
                inside = middle;
            } else {
                outside = middle;
            }
        }
        outside
    };
    (bound(-1.0), bound(1.0))
}

/// `checks` is how many checks share the chance of a false FAIL.
pub fn verdict(b: f64, c: f64, n: f64, margin: f64, checks: usize) -> Verdict {
    if increase(b, c, n, FAIL_Z[checks - 1]).0 > margin {
        Verdict::Fail
    } else if increase(b, c, n, Z).1 <= margin {
        Verdict::Pass
    } else {
        Verdict::Inconclusive
    }
}

/// Requests needed to pass when nothing fails on either side.
pub fn needed(margin: f64) -> Option<usize> {
    (margin > 0.0).then(|| (Z * Z * (1.0 - margin) / margin).ceil() as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Expected values were computed separately by numerically maximising the constrained
    /// likelihood, without the closed form used above.
    #[test]
    fn matches_independent_values() {
        for (worse, better, n, low, high) in [
            (0.0, 0.0, 135.0, -0.019647, 0.019647),
            (0.0, 0.0, 270.0, -0.009921, 0.009921),
            (12.0, 2.0, 50.0, 0.085474, 0.320413),
            (2.0, 12.0, 50.0, -0.320413, -0.085474),
            (60.0, 10.0, 500.0, 0.074446, 0.127954),
            (5.0, 5.0, 100.0, -0.057086, 0.057086),
            (10.0, 0.0, 10.0, 0.574116, 1.0),
            (0.0, 3.0, 40.0, -0.173480, -0.006895),
            (1.0, 0.0, 30.0, -0.052148, 0.136404),
        ] {
            let got = increase(worse, better, n, Z);
            let close = (got.0 - low).abs() < 2e-6 && (got.1 - high).abs() < 2e-6;
            assert!(close, "{worse} {better} {n}: {got:?}");
        }
    }

    #[test]
    fn needed_is_the_smallest_passing_size() {
        for margin in [0.01, 0.02, 0.05] {
            let n = needed(margin).unwrap() as f64;
            assert_eq!(verdict(0.0, 0.0, n, margin, 6), Verdict::Pass);
            assert_eq!(verdict(0.0, 0.0, n - 1.0, margin, 6), Verdict::Inconclusive);
        }
    }
}
