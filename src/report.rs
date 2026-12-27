//! Turns findings into text, a Markdown checklist or JSON.

use crate::rules::{rule, Level};
use crate::scan::{by_rule, Finding};
use serde_json::json;
use std::fmt::Write;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Text,
    Markdown,
    Json,
}

#[derive(Default)]
pub struct Report {
    pub files: usize,
    pub files_with_chrono: usize,
    pub lines: usize,
    pub allowed: usize,
    pub in_tests: usize,
    pub skipped: Vec<(String, String)>,
    pub findings: Vec<Finding>,
}

fn heading(l: Level) -> &'static str {
    match l {
        Level::Silent => "Silent: compiles, and gives a different result",
        Level::Runtime => "Runtime: compiles, and can fail while running",
        Level::Decision => "Decision: no one-to-one replacement",
    }
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn summary(r: &Report) -> String {
    let n = |l| r.findings.iter().filter(|f| f.level == l).count();
    let mut s = String::new();
    if r.lines > 0 {
        let _ = write!(
            s,
            "{} using chrono in {} ({} read). ",
            count(r.lines, "line", "lines"),
            count(r.files_with_chrono, "file", "files"),
            r.files
        );
    } else {
        let _ = write!(
            s,
            "No chrono found ({} read). ",
            count(r.files, "file", "files")
        );
    }
    let _ = write!(
        s,
        "{} silent, {} runtime, {} to decide.",
        n(Level::Silent),
        n(Level::Runtime),
        n(Level::Decision)
    );
    if r.allowed > 0 {
        let _ = write!(s, " {} marked ok.", r.allowed);
    }
    if r.in_tests > 0 {
        let _ = write!(s, " {} more in test code (--tests).", r.in_tests);
    }
    s
}

pub fn render(r: &Report, style: Style, all: bool) -> String {
    match style {
        Style::Json => as_json(r),
        Style::Markdown => markdown(r),
        Style::Text => text(r, all),
    }
}

fn text(r: &Report, all: bool) -> String {
    let mut o = String::new();
    let mut last = None;
    for ((level, id), list) in by_rule(&r.findings) {
        if last != Some(level) {
            let _ = writeln!(o, "{}\n", heading(level));
            last = Some(level);
        }
        let ru = rule(id);
        let _ = writeln!(o, "  {id} ({}): {}", list.len(), ru.title);
        let p = (ru.proof)();
        // A finding with its own numbers does not need the general example.
        if p[0].0 != "-" && list.iter().all(|f| f.detail.is_none()) {
            let w = p.iter().map(|(l, _)| l.chars().count()).max().unwrap_or(0);
            for (l, v) in &p {
                let _ = writeln!(o, "      {l:<w$}  =>  {v}");
            }
        }
        let _ = writeln!(o, "    {}", ru.fix);
        let show = if all { list.len() } else { 5 };
        let mut before = None;
        for f in list.iter().take(show) {
            let _ = writeln!(o, "    {}:{}:{}  {}", f.file, f.line, f.column, f.code);
            if let Some(d) = f.detail.as_ref().filter(|d| before.replace(*d) != Some(*d)) {
                let _ = writeln!(o, "        {d}");
            }
        }
        if list.len() > show {
            let _ = writeln!(o, "    … and {} more (--all)", list.len() - show);
        }
        o.push('\n');
    }
    let _ = writeln!(o, "{}", summary(r));
    for (f, why) in &r.skipped {
        let _ = writeln!(o, "Not read: {f} ({why})");
    }
    o
}

fn markdown(r: &Report) -> String {
    let mut o = format!("{}\n", summary(r));
    let mut last = None;
    for ((level, id), list) in by_rule(&r.findings) {
        if last != Some(level) {
            let _ = writeln!(o, "\n## {}", heading(level));
            last = Some(level);
        }
        let ru = rule(id);
        let _ = writeln!(o, "\n### `{id}`: {}\n", ru.title);
        let p = (ru.proof)();
        if p[0].0 != "-" {
            let _ = writeln!(
                o,
                "| | code | result |\n|---|---|---|\n| chrono | `{}` | `{}` |\n| jiff | `{}` | `{}` |\n",
                p[0].0, p[0].1, p[1].0, p[1].1
            );
        }
        let _ = writeln!(o, "{}\n", ru.fix);
        for f in list {
            let _ = writeln!(
                o,
                "- [ ] `{}:{}` `{}`",
                f.file,
                f.line,
                f.code.replace('`', "'")
            );
            if let Some(d) = &f.detail {
                let _ = writeln!(o, "  - {d}");
            }
        }
    }
    for (f, why) in &r.skipped {
        let _ = writeln!(o, "\nNot read: `{f}` ({why})");
    }
    o
}

fn as_json(r: &Report) -> String {
    let findings: Vec<_> = r
        .findings
        .iter()
        .map(|f| {
            json!({
                "rule": f.rule, "level": f.level.as_str(), "file": f.file, "line": f.line,
                "column": f.column, "code": f.code, "detail": f.detail,
                "title": rule(f.rule).title, "fix": rule(f.rule).fix,
            })
        })
        .collect();
    let v = json!({
        "files_read": r.files, "files_with_chrono": r.files_with_chrono,
        "chrono_lines": r.lines, "marked_ok": r.allowed,
        "in_tests": r.in_tests,
        "not_read": r.skipped.iter().map(|(f, w)| json!({"file": f, "reason": w})).collect::<Vec<_>>(),
        "findings": findings,
    });
    serde_json::to_string_pretty(&v).unwrap() + "\n"
}
