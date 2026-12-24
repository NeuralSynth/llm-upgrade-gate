use std::fmt::Write;

use crate::compare::{Changed, Latency, Report};
use crate::interval::{self, Verdict};
use crate::response::Response;

/// Longest part of a response shown in the terminal. `--json` has all of it.
const SHOWN: usize = 400;
const COLUMN: usize = 48;

/// Characters that could control or visually reorder a terminal.
fn is_unsafe(c: char) -> bool {
    c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Makes model or server output safe to print. Line breaks are kept.
pub fn clean(text: &str) -> String {
    text.replace('\t', " ")
        .chars()
        .filter(|&c| c == '\n' || !is_unsafe(c))
        .collect()
}

pub fn json(report: &Report) -> String {
    let text = serde_json::to_string_pretty(report).expect("a report always serializes");
    let mut safe = String::with_capacity(text.len() + 1);
    // JSON allows some of these raw, but only inside strings, where \u means the same.
    for c in text.chars() {
        if c != '\n' && is_unsafe(c) {
            let _ = write!(safe, "\\u{:04x}", c as u32);
        } else {
            safe.push(c);
        }
    }
    safe + "\n"
}

pub fn terminal(report: &Report) -> String {
    let mut out = String::new();
    // Writing to a String cannot fail.
    let _ = write_terminal(report, &mut out);
    out
}

fn label(verdict: Verdict) -> &'static str {
    match verdict {
        Verdict::Pass => "PASS",
        Verdict::Fail => "FAIL",
        Verdict::Inconclusive => "INCONCLUSIVE",
    }
}

fn write_terminal(report: &Report, out: &mut String) -> std::fmt::Result {
    let points = |fraction: f64| fraction * 100.0;
    let margin = (points(report.margin) * 1e6).round() / 1e6;
    writeln!(
        out,
        "{}  ({} requests, up to {margin} points more failures allowed)\n",
        label(report.verdict),
        report.requests
    )?;
    writeln!(
        out,
        "{:<18}{:>7}{:>8}   {:<24}{:>8}  verdict",
        "failure rate", "old", "new", "increase (90% interval)", "requests"
    )?;
    for check in &report.checks {
        let star = if check.baseline == "control" { "*" } else { "" };
        let interval = format!(
            "{:+.1} ({:+.1} to {:+.1})",
            points(check.new_rate - check.baseline_rate),
            points(check.interval.0),
            points(check.interval.1)
        );
        writeln!(
            out,
            "{:<18}{:>6.1}%{:>7.1}%   {interval:<24}{:>8}  {}",
            format!("{}{star}", check.name),
            points(check.baseline_rate),
            points(check.new_rate),
            check.requests,
            label(check.verdict)
        )?;
    }
    writeln!(out)?;

    if report.checks.iter().any(|c| c.baseline == "control") {
        writeln!(
            out,
            "* \"old\" is the control run here: how often it picked different tools from the first run."
        )?;
    }
    for check in &report.checks {
        if let Some(reason) = check.cannot_judge {
            writeln!(out, "{}: {reason}.", check.name)?;
        }
    }
    for check in &report.checks {
        if check.evidence < check.requests as f64 {
            writeln!(
                out,
                "{}: {} requests count as {} separate ones, because some are in groups.",
                check.name,
                check.requests,
                check.evidence.floor()
            )?;
        }
    }
    let borderline = |c: &&crate::compare::Check| {
        c.verdict == Verdict::Inconclusive
            && c.cannot_judge.is_none()
            && c.interval.0 > report.margin
    };
    for check in report.checks.iter().filter(borderline) {
        writeln!(
            out,
            "{}: probably worse, but not certain enough to FAIL when several checks run at once.",
            check.name
        )?;
    }
    if let Some(needed) = interval::needed(report.margin)
        && report
            .checks
            .iter()
            .any(|c| c.evidence < needed as f64 && c.verdict == Verdict::Inconclusive)
    {
        let grouped = report.checks.iter().any(|c| c.evidence < c.requests as f64);
        let separate = if grouped { "separate " } else { "" };
        writeln!(
            out,
            "Even with no failures, a check needs {needed} {separate}requests to pass at this margin."
        )?;
    }
    if report.requests_without_content_check > 0 {
        writeln!(
            out,
            "{} of {} requests had no content check: no expected answer, JSON format or tools.",
            report.requests_without_content_check, report.requests
        )?;
    }
    if report.requests_with_unread_schema > 0 {
        writeln!(
            out,
            "{} requests have a schema llm-upgrade-gate cannot read, so only JSON syntax was checked against it.",
            report.requests_with_unread_schema
        )?;
    }

    let share = |c: &Changed| match c.requests {
        0 => "none to compare".to_string(),
        n => format!("{:.1}% of {n}", points(c.changed as f64 / n as f64)),
    };
    let time = |l: &Option<Latency>| match l {
        Some(l) => format!("{} / {} ms", l.median_ms, l.p95_ms),
        None => "none completed".to_string(),
    };
    let (text, latency) = (&report.text_changes, &report.latency);
    writeln!(out, "\nFor information only, not part of the verdict:")?;
    writeln!(
        out,
        "  Free text differs from old: control {}, new {}",
        share(&text.control),
        share(&text.new)
    )?;
    writeln!(
        out,
        "  Latency, median / p95: old {}, control {}, new {}",
        time(&latency.old),
        time(&latency.control),
        time(&latency.new)
    )?;

    for check in report.checks.iter().filter(|c| c.newly_failing > 0) {
        let (shown, total) = (check.examples.len(), check.newly_failing);
        writeln!(
            out,
            "\n{}: {total} newly failing, showing {shown}",
            check.name
        )?;
        for example in &check.examples {
            let reason: String = one_line(&example.reason).chars().take(SHOWN).collect();
            writeln!(out, "\n  {}: {reason}", one_line(example.id))?;
            side_by_side(example.old, example.new, out)?;
        }
    }
    Ok(())
}

fn one_line(text: &str) -> String {
    clean(&text.replace('\n', " "))
}

/// shortcut: counts characters, so wide ones such as Chinese shift the divider;
/// use the unicode-width crate if that gets in the way.
fn side_by_side(old: &Response, new: &Response, out: &mut String) -> std::fmt::Result {
    let (old, new) = (column("old", old), column("new", new));
    for row in 0..old.len().max(new.len()) {
        let cell = |lines: &[String]| lines.get(row).cloned().unwrap_or_default();
        let line = format!("    {:<COLUMN$} | {}", cell(&old), cell(&new));
        writeln!(out, "{}", line.trim_end())?;
    }
    Ok(())
}

fn column(title: &str, response: &Response) -> Vec<String> {
    let mut text = response.text.clone();
    for call in &response.tool_calls {
        text += &format!("\n[tool call] {} {}", call.name, call.arguments);
    }
    let text = clean(text.trim());
    let mut shown: String = text.chars().take(SHOWN).collect();
    if shown.len() < text.len() {
        shown += "...";
    }
    if shown.is_empty() {
        shown = "(nothing)".into();
    }
    let mut lines = vec![title.to_string()];
    for line in shown.lines() {
        let chars: Vec<char> = line.chars().collect();
        lines.extend(chars.chunks(COLUMN).map(|c| c.iter().collect::<String>()));
    }
    lines
}
