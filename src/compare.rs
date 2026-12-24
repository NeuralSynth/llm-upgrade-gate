use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::de::{DeserializeOwned, IgnoredAny};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::checks::{NAMES, Needs, Outcomes, SAME_TOOL_CHOICE, completed};
use crate::interval::{self, Verdict};
use crate::record::RECORDING_VERSION;
use crate::report;
use crate::requests::ExpectedCall;
use crate::response::Response;

const MAX_EXAMPLES: usize = 5;

#[derive(clap::Args)]
pub struct Args {
    /// First recording of the old setup
    #[arg(long)]
    old: PathBuf,
    /// Second recording of the old setup, used to measure normal variation
    #[arg(long)]
    control: PathBuf,
    /// Recording of the new setup
    #[arg(long)]
    new: PathBuf,
    /// Allowed increase in failures, in percentage points
    #[arg(long, default_value = "2", value_parser = parse_margin)]
    margin: f64,
    /// Print the report as JSON
    #[arg(long)]
    json: bool,
}

fn parse_margin(text: &str) -> Result<f64, String> {
    match text.parse::<f64>() {
        Ok(margin) if (0.0..100.0).contains(&margin) => Ok(margin),
        _ => Err("must be a number from 0 up to 100".into()),
    }
}

#[derive(Deserialize)]
struct Header {
    gate_recording: u32,
    requests_sha256: String,
    request_count: usize,
}

#[derive(Deserialize)]
struct Line<Body> {
    id: String,
    body: Body,
    group: Option<String>,
    expect: Option<String>,
    expect_tools: Option<Vec<ExpectedCall>>,
    #[serde(flatten)]
    response: Response,
}

/// One request with its three responses.
pub struct Item {
    pub id: String,
    pub group: Option<String>,
    pub needs: Needs,
    pub old: Response,
    pub control: Response,
    pub new: Response,
}

/// Rates, margins and intervals are fractions, so 0.02 is two percentage points.
#[derive(Serialize)]
pub struct Report<'a> {
    /// Goes up when a field is removed or changes meaning, not when one is added.
    pub report_version: u32,
    pub verdict: Verdict,
    pub margin: f64,
    pub requests: usize,
    /// Requests where only completion and length could be judged.
    pub requests_without_content_check: usize,
    pub requests_with_unread_schema: usize,
    pub checks: Vec<Check<'a>>,
    /// Never affects the verdict.
    pub text_changes: TextChanges,
    /// Never affects the verdict.
    pub latency: Latencies,
}

#[derive(Serialize)]
pub struct Check<'a> {
    pub name: &'static str,
    /// Which recording `new` is measured against.
    pub baseline: &'static str,
    pub verdict: Verdict,
    /// Why the old setup's own runs rule out a verdict, if they do.
    pub cannot_judge: Option<&'static str>,
    /// Requests where the check applies on both sides.
    pub requests: usize,
    /// How many separate requests these are worth. Lower than `requests` if some are grouped.
    pub evidence: f64,
    pub baseline_rate: f64,
    pub new_rate: f64,
    pub interval: (f64, f64),
    pub newly_failing: usize,
    /// The first few newly failing requests.
    pub examples: Vec<Example<'a>>,
}

#[derive(Serialize)]
pub struct Example<'a> {
    pub id: &'a str,
    pub reason: String,
    pub old: &'a Response,
    pub new: &'a Response,
}

/// How many free-text responses differ from the old recording.
#[derive(Serialize)]
pub struct TextChanges {
    pub control: Changed,
    pub new: Changed,
}

#[derive(Default, Serialize)]
pub struct Changed {
    pub changed: usize,
    pub requests: usize,
}

#[derive(Serialize)]
pub struct Latencies {
    pub old: Option<Latency>,
    pub control: Option<Latency>,
    pub new: Option<Latency>,
}

/// Completed requests only, so fast failures do not look like a speed-up.
#[derive(Serialize)]
pub struct Latency {
    pub median_ms: u64,
    pub p95_ms: u64,
}

/// Returns the overall verdict and the text to print.
pub fn run(args: Args) -> Result<(Verdict, String), String> {
    let items = load(&args.old, &args.control, &args.new)?;
    let report = compare(&items, args.margin / 100.0);
    let text = if args.json {
        report::json(&report)
    } else {
        report::terminal(&report)
    };
    Ok((report.verdict, text))
}

fn load(old: &Path, control: &Path, new: &Path) -> Result<Vec<Item>, String> {
    let paths = [old, control, new];
    let real = paths.map(|p| p.canonicalize().ok());
    for (a, b) in [(0, 1), (0, 2), (1, 2)] {
        if real[a].is_some() && real[a] == real[b] {
            let show = paths[a].display();
            return Err(format!(
                "{show} was given twice; each run needs its own file"
            ));
        }
    }
    let (hash, old_lines) = read::<Value>(old)?;
    let mut others = Vec::new();
    for path in [control, new] {
        // The bodies are the same as in `old`, and take up most of the memory.
        let (other_hash, lines) = read::<IgnoredAny>(path)?;
        if other_hash != hash {
            return Err(format!(
                "{} and {} were made from different request files",
                old.display(),
                path.display()
            ));
        }
        let responses: HashMap<_, _> = lines.into_iter().map(|l| (l.id, l.response)).collect();
        others.push((path, responses));
    }
    let take = |(path, responses): &mut (&Path, HashMap<String, Response>), id: &str| {
        responses
            .remove(id)
            .ok_or_else(|| format!("{} has no response for {id:?}", path.display()))
    };
    old_lines
        .into_iter()
        .map(|line| {
            Ok(Item {
                control: take(&mut others[0], &line.id)?,
                new: take(&mut others[1], &line.id)?,
                needs: Needs::new(&line.body, line.expect, line.expect_tools),
                old: line.response,
                group: line.group,
                id: line.id,
            })
        })
        .collect()
}

fn read<Body: DeserializeOwned>(path: &Path) -> Result<(String, Vec<Line<Body>>), String> {
    let show = path.display();
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {show}: {e}"))?;
    let mut rows = bytes.split(|b| *b == b'\n').filter(|row| !row.is_empty());
    let header: Header = rows
        .next()
        .and_then(|row| serde_json::from_slice(row).ok())
        .ok_or_else(|| format!("{show} is not an llm-upgrade-gate recording"))?;
    if !(1..=RECORDING_VERSION).contains(&header.gate_recording) {
        let version = header.gate_recording;
        return Err(format!("{show} uses unsupported format version {version}"));
    }
    let mut lines = Vec::new();
    for (index, row) in rows.enumerate() {
        let line = serde_json::from_slice(row).map_err(|e| {
            format!(
                "{show} is damaged or incomplete at response {}: {e}",
                index + 1
            )
        })?;
        lines.push(line);
    }
    if lines.len() != header.request_count || lines.is_empty() {
        return Err(format!(
            "{show} is incomplete: it has {} of {} responses",
            lines.len(),
            header.request_count
        ));
    }
    Ok((header.requests_sha256, lines))
}

pub fn compare(items: &[Item], margin: f64) -> Report<'_> {
    let outcomes: Vec<[Outcomes; 3]> = items
        .iter()
        .map(|i| [&i.old, &i.control, &i.new].map(|r| i.needs.check(r, &i.old)))
        .collect();
    let pairs: Vec<(usize, Pairs)> = (0..NAMES.len())
        .map(|check| {
            (
                check,
                Pairs::count(items, &outcomes, check, baseline(check), NEW),
            )
        })
        .filter(|(_, pairs)| pairs.n > 0)
        .collect();
    let applicable = pairs.len();
    let checks: Vec<Check> = pairs
        .into_iter()
        .map(|(check, pairs)| judge(check, &pairs, items, &outcomes, margin, applicable))
        .collect();
    let any = |verdict| checks.iter().any(|c| c.verdict == verdict);
    let verdict = if any(Verdict::Fail) {
        Verdict::Fail
    } else if any(Verdict::Inconclusive) {
        Verdict::Inconclusive
    } else {
        Verdict::Pass
    };
    let count = |test: fn(&Needs) -> bool| items.iter().filter(|i| test(&i.needs)).count();
    Report {
        report_version: 1,
        verdict,
        margin,
        requests: items.len(),
        requests_without_content_check: count(|n| !n.checks_content()),
        requests_with_unread_schema: count(|n| n.unread_schema),
        checks,
        text_changes: TextChanges {
            control: changed(items, |i| &i.control),
            new: changed(items, |i| &i.new),
        },
        latency: Latencies {
            old: latency(items, |i| &i.old),
            control: latency(items, |i| &i.control),
            new: latency(items, |i| &i.new),
        },
    }
}

/// Failure counts over the requests where a check applies on both sides.
#[derive(Default)]
struct Pairs {
    n: usize,
    before: usize,
    after: usize,
    worse: Vec<usize>,
    /// How many separate requests these are worth, if each group always fails as one.
    evidence: f64,
}

impl Pairs {
    fn count(
        items: &[Item],
        outcomes: &[[Outcomes; 3]],
        check: usize,
        before: usize,
        after: usize,
    ) -> Self {
        let mut pairs = Self::default();
        let mut alone = 0;
        let mut groups = HashMap::<&str, usize>::new();
        for (index, runs) in outcomes.iter().enumerate() {
            let (Some(old), Some(new)) = (&runs[before][check], &runs[after][check]) else {
                continue;
            };
            pairs.n += 1;
            match &items[index].group {
                Some(group) => *groups.entry(group).or_default() += 1,
                None => alone += 1,
            }
            pairs.before += usize::from(old.is_err());
            pairs.after += usize::from(new.is_err());
            if old.is_ok() && new.is_err() {
                pairs.worse.push(index);
            }
        }
        let squares = alone + groups.values().map(|size| size * size).sum::<usize>();
        pairs.evidence = (pairs.n * pairs.n) as f64 / squares.max(1) as f64;
        pairs
    }

    /// Requests that failed only in the earlier run.
    fn better(&self) -> usize {
        self.worse.len() + self.before - self.after
    }

    /// Newly failing, newly passing and all requests, scaled down to what they are worth.
    fn scaled(&self) -> (f64, f64, f64) {
        let scale = self.evidence / self.n as f64;
        let scaled = |count: usize| count as f64 * scale;
        (
            scaled(self.worse.len()),
            scaled(self.better()),
            self.evidence,
        )
    }

    /// Whether either run is clearly worse than the other.
    fn differs(&self, margin: f64) -> bool {
        let (worse, better, n) = self.scaled();
        [(worse, better), (better, worse)]
            .iter()
            .any(|&(b, c)| interval::verdict(b, c, n, margin, 1) == Verdict::Fail)
    }

    fn verdict(&self, margin: f64, checks: usize) -> Verdict {
        let (worse, better, n) = self.scaled();
        interval::verdict(worse, better, n, margin, checks)
    }
}

const OLD: usize = 0;
const CONTROL: usize = 1;
const NEW: usize = 2;

/// Which run a check measures `new` against.
fn baseline(check: usize) -> usize {
    if check == SAME_TOOL_CHOICE {
        CONTROL
    } else {
        OLD
    }
}

fn judge<'a>(
    check: usize,
    pairs: &Pairs,
    items: &'a [Item],
    outcomes: &[[Outcomes; 3]],
    margin: f64,
    applicable: usize,
) -> Check<'a> {
    let uses_control = baseline(check) == CONTROL;
    let noise = Pairs::count(items, outcomes, check, OLD, CONTROL);
    let cannot_judge = if pairs.before == pairs.n {
        Some("the old setup failed every time, so nothing could get worse")
    } else if !uses_control && noise.n > 0 && noise.differs(margin) {
        Some("the two old runs differ too much, so the old setup is too unstable to judge")
    } else {
        None
    };
    let (worse, better, n) = pairs.scaled();
    let interval = interval::increase(worse, better, n, interval::Z);
    let examples = pairs.worse.iter().take(MAX_EXAMPLES).map(|&index| Example {
        id: &items[index].id,
        reason: match &outcomes[index][NEW][check] {
            Some(Err(reason)) => reason.clone(),
            _ => String::new(),
        },
        old: &items[index].old,
        new: &items[index].new,
    });
    Check {
        name: NAMES[check],
        baseline: if uses_control { "control" } else { "old" },
        verdict: if cannot_judge.is_some() {
            Verdict::Inconclusive
        } else {
            pairs.verdict(margin, applicable)
        },
        cannot_judge,
        requests: pairs.n,
        evidence: pairs.evidence,
        baseline_rate: pairs.before as f64 / pairs.n as f64,
        new_rate: pairs.after as f64 / pairs.n as f64,
        interval,
        newly_failing: pairs.worse.len(),
        examples: examples.collect(),
    }
}

fn changed(items: &[Item], pick: fn(&Item) -> &Response) -> Changed {
    let mut result = Changed::default();
    for item in items {
        let (old, other) = (&item.old, pick(item));
        let usable = |r: &Response| completed(r).is_ok() && !r.text.trim().is_empty();
        if !item.needs.json && usable(old) && usable(other) {
            result.requests += 1;
            result.changed += usize::from(old.text != other.text);
        }
    }
    result
}

fn latency(items: &[Item], pick: fn(&Item) -> &Response) -> Option<Latency> {
    let mut times: Vec<u64> = items
        .iter()
        .map(pick)
        .filter(|r| completed(r).is_ok())
        .map(|r| r.total_ms)
        .collect();
    times.sort_unstable();
    // The smallest time that covers the given share of requests.
    let at = |percent: usize| times.get((times.len() * percent).div_ceil(100).max(1) - 1);
    Some(Latency {
        median_ms: *at(50)?,
        p95_ms: *at(95)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::response::ToolCall;
    use serde_json::json;

    /// SplitMix64: a small repeatable random source.
    struct Random(u64);

    impl Random {
        fn chance(&mut self, probability: f64) -> bool {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut x = self.0;
            x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            ((x ^ (x >> 31)) as f64 / u64::MAX as f64) < probability
        }
    }

    /// A response that fails each kind of check independently at `rate`, and is cut off at `cut`.
    fn respond(kind: usize, rate: f64, cut: f64, random: &mut Random) -> Response {
        let mut response = Response::default();
        if random.chance(rate) {
            response.error = Some("HTTP 500".into());
            return response;
        }
        if random.chance(cut) {
            response.finish_reason = Some("length".into());
        }
        let bad = random.chance(rate);
        if kind == 2 {
            let other = random.chance(rate);
            response.tool_calls.push(ToolCall {
                id: String::new(),
                name: if other { "g" } else { "f" }.into(),
                arguments: if bad { "{" } else { "{}" }.into(),
            });
        } else {
            response.text = if bad { "{" } else { "{}" }.into();
        }
        response
    }

    /// One simulated situation. `Case::default()` is a plain mix of requests.
    #[derive(Clone, Copy)]
    struct Case {
        requests: usize,
        /// How often each check already fails.
        rate: f64,
        /// How much more often the new setup cuts responses off.
        increase: f64,
        /// Whether every other kind of failure rises by `increase` too.
        all_rise: bool,
        /// How many neighbouring requests share one outcome. 1 means failures are independent.
        group: usize,
        /// How many requests at the start are not in a group.
        alone: usize,
        /// Whether the groups are marked with `group`.
        marked: bool,
        /// Kinds of request, in turn: 0 has an exact answer, 1 asks for JSON, 2 offers tools.
        /// Empty means only cut-offs can fail, so nothing else holds back a wrong PASS.
        kinds: &'static [usize],
    }

    impl Default for Case {
        fn default() -> Self {
            Self {
                requests: 500,
                rate: 0.0,
                increase: 0.0,
                all_rise: false,
                group: 1,
                alone: 0,
                marked: false,
                kinds: &[0, 1, 2],
            }
        }
    }

    /// How many of 1,000 comparisons return `verdict`.
    fn count(verdict: Verdict, case: Case) -> usize {
        let Case {
            requests,
            rate,
            increase,
            group,
            alone,
            marked,
            kinds,
            ..
        } = case;
        let mixed = !kinds.is_empty();
        let other = if mixed { rate } else { 0.0 };
        let new_other = other + if case.all_rise { increase } else { 0.0 };
        let kind = |index: usize| {
            let kinds = if mixed { kinds } else { &[0] };
            kinds[index % kinds.len()]
        };
        let group_of = |index: usize| {
            let grouped = index.saturating_sub(alone);
            index.min(alone) + grouped / group
        };
        let mut items: Vec<Item> = (0..requests)
            .map(|index| {
                let kind = kind(group_of(index));
                let body = match kind {
                    1 => json!({"response_format": {"type": "json_object"}}),
                    2 => {
                        json!({"tools": [{"function": {"name": "f"}}, {"function": {"name": "g"}}]})
                    }
                    _ => json!({}),
                };
                let expect = (kind == 0 && mixed).then(|| "{}".to_string());
                Item {
                    id: index.to_string(),
                    group: (marked && index >= alone).then(|| group_of(index).to_string()),
                    needs: Needs::new(&body, expect, None),
                    old: Response::default(),
                    control: Response::default(),
                    new: Response::default(),
                }
            })
            .collect();
        (0..1000)
            .filter(|run| {
                let mut random = Random(*run);
                let (single, grouped) = items.split_at_mut(alone);
                let groups = single.chunks_mut(1).chain(grouped.chunks_mut(group));
                for (index, items) in groups.enumerate() {
                    let kind = kind(index);
                    let old = respond(kind, other, rate, &mut random);
                    let control = respond(kind, other, rate, &mut random);
                    let new = respond(kind, new_other, rate + increase, &mut random);
                    for item in items {
                        item.old = old.clone();
                        item.control = control.clone();
                        item.new = new.clone();
                    }
                }
                compare(&items, 0.02).verdict == verdict
            })
            .count()
    }

    /// Runs `base` with each number of requests and failure rate, one per thread.
    fn simulate(verdict: Verdict, cases: &[(usize, f64)], base: Case) -> Vec<usize> {
        std::thread::scope(|scope| {
            let threads: Vec<_> = cases
                .iter()
                .map(|&(requests, rate)| {
                    let case = Case {
                        requests,
                        rate,
                        ..base
                    };
                    scope.spawn(move || count(verdict, case))
                })
                .collect();
            threads.into_iter().map(|t| t.join().unwrap()).collect()
        })
    }

    #[test]
    fn no_real_change_rarely_fails() {
        let cases = [
            (500, 0.0),
            (500, 0.01),
            (500, 0.05),
            (500, 0.1),
            (500, 0.2),
            (60, 0.1),
            (60, 0.2),
        ];
        let failed = simulate(Verdict::Fail, &cases, Case::default());
        println!("no change: {cases:?} -> {failed:?} of 1000 FAIL");
        assert!(failed.iter().all(|&f| f <= 50), "{cases:?} -> {failed:?}");
    }

    #[test]
    fn ten_point_increase_is_caught() {
        // With 10% already failing, only about 79% are caught: 500 requests are too few.
        let cases = [(500, 0.0), (500, 0.02), (500, 0.05)];
        let base = Case {
            increase: 0.1,
            ..Case::default()
        };
        let failed = simulate(Verdict::Fail, &cases, base);
        println!("10 points worse: {cases:?} -> {failed:?} of 1000 FAIL");
        assert!(failed.iter().all(|&f| f >= 950), "{cases:?} -> {failed:?}");
    }

    #[test]
    fn harmful_change_rarely_passes() {
        let cases = [(133, 0.0), (500, 0.0), (500, 0.05), (500, 0.1)];
        // 2 points is exactly the margin, so only the larger increases are harmful.
        for (increase, limit) in [(0.02, 1000), (0.025, 50), (0.03, 50)] {
            let base = Case {
                increase,
                kinds: &[],
                ..Case::default()
            };
            let passed = simulate(Verdict::Pass, &cases, base);
            println!("{increase} worse: {cases:?} -> {passed:?} of 1000 PASS");
            assert!(
                passed.iter().all(|&p| p <= limit),
                "{cases:?} -> {passed:?}"
            );
        }
    }

    #[test]
    fn several_regressions_at_once_are_caught() {
        let cases = [(500, 0.0), (500, 0.05), (500, 0.1)];
        let base = Case {
            increase: 0.1,
            all_rise: true,
            ..Case::default()
        };
        let failed = simulate(Verdict::Fail, &cases, base);
        println!("everything 10 points worse: {cases:?} -> {failed:?} of 1000 FAIL");
        assert!(failed.iter().all(|&f| f >= 950), "{cases:?} -> {failed:?}");
    }

    #[test]
    fn one_kind_of_request_rarely_fails() {
        let cases = [(500, 0.05), (500, 0.1), (500, 0.2)];
        for (name, kinds) in [("JSON", &[1]), ("tools", &[2])] {
            let base = Case {
                kinds,
                ..Case::default()
            };
            let failed = simulate(Verdict::Fail, &cases, base);
            println!("no change, only {name}: {cases:?} -> {failed:?} of 1000 FAIL");
            assert!(failed.iter().all(|&f| f <= 50), "{cases:?} -> {failed:?}");
        }
    }

    #[test]
    fn marked_groups_keep_the_limits() {
        // A PASS needs evidence worth 133 requests, so it is possible only in the first and fourth.
        for (requests, group, alone) in [
            (1000, 5, 0),
            (500, 10, 0),
            (500, 25, 0),
            (500, 5, 250),
            (500, 20, 300),
        ] {
            let same = Case {
                group,
                alone,
                marked: true,
                ..Case::default()
            };
            let worse = Case {
                increase: 0.025,
                kinds: &[],
                ..same
            };
            for (name, verdict, base) in [
                ("no change", Verdict::Fail, same),
                ("2.5 points worse", Verdict::Pass, worse),
            ] {
                let cases = [0.0, 0.05, 0.1].map(|rate| (requests, rate));
                let wrong = simulate(verdict, &cases, base);
                println!(
                    "{alone} alone, then groups of {group}, {name}: {wrong:?} of 1000 {verdict:?}"
                );
                assert!(wrong.iter().all(|&w| w <= 50), "{group} {alone}: {wrong:?}");
            }
        }
    }

    /// Prints the figures in BENCHMARKS.md. Unmarked groups break the 5% limits, because every
    /// request then counts as separate evidence.
    #[test]
    #[ignore = "measures a known limit, so there is nothing to pass"]
    fn grouped_failures() {
        let cases = [(500, 0.0), (500, 0.05), (1000, 0.05), (2000, 0.05)];
        for (group, marked) in [1, 5, 10, 25]
            .into_iter()
            .flat_map(|g| [(g, false), (g, true)])
        {
            let same = Case {
                group,
                marked,
                ..Case::default()
            };
            let slightly_worse = Case {
                increase: 0.025,
                kinds: &[],
                ..same
            };
            let much_worse = Case {
                increase: 0.1,
                ..same
            };
            for (name, verdict, base) in [
                ("no change, FAIL", Verdict::Fail, same),
                ("2.5 points worse, PASS", Verdict::Pass, slightly_worse),
                ("10 points worse, FAIL", Verdict::Fail, much_worse),
            ] {
                let counts = simulate(verdict, &cases, base);
                println!(
                    "groups of {group}, marked {marked}, {name}: {cases:?} -> {counts:?} of 1000"
                );
            }
        }
    }

    #[test]
    fn latency_ignores_failed_requests() {
        let response = |ms, text: &str| Response {
            total_ms: ms,
            text: text.into(),
            ..Response::default()
        };
        let items: Vec<Item> = (1..=20)
            .map(|ms| Item {
                id: ms.to_string(),
                group: None,
                needs: Needs::default(),
                old: response(ms, "x"),
                control: response(ms, if ms == 20 { "x" } else { "" }),
                new: response(ms, ""),
            })
            .collect();
        let latency = compare(&items, 0.02).latency;
        let old = latency.old.unwrap();
        assert_eq!((old.median_ms, old.p95_ms), (10, 19));
        assert_eq!(latency.control.unwrap().median_ms, 20);
        assert!(latency.new.is_none());
    }
}
