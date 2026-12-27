//! Which dependencies hand chrono types to this project, and what they offer
//! for jiff. The table was read from crates.io on 2026-12-27.

use crate::rules::rule;
use crate::scan::Finding;

/// (crate, how it speaks jiff). An empty string means it does not yet.
const TABLE: &[(&str, &str)] = &[
    ("arrow", "feature `jiff` (arrow 60)"),
    ("arrow-array", "feature `jiff` (60)"),
    ("async-graphql", "feature `jiff`, for jiff 0.2 (7.2)"),
    ("atom_syndication", ""),
    (
        "aws-smithy-types-convert",
        "feature `convert-jiff-1-x` (0.62)",
    ),
    ("bson", "feature `jiff-0_2`, for jiff 0.2 (3.1)"),
    ("calamine", ""),
    ("clickhouse", ""),
    ("cron", "none; `croner` has a `jiff` feature"),
    ("croner", "feature `jiff` (5.1)"),
    ("diesel", "feature `jiff` (2.4), or the crate `jiff-diesel`"),
    ("duckdb", ""),
    ("fake", ""),
    ("fern", ""),
    ("google-cloud-wkt", ""),
    ("icalendar", ""),
    ("influxdb", ""),
    ("juniper", "feature `jiff`, for jiff 0.2 (0.18)"),
    ("log4rs", ""),
    ("mongodb", "through bson: feature `jiff-0_2`, for jiff 0.2"),
    ("mysql_async", ""),
    ("mysql_common", ""),
    ("oauth2", ""),
    ("openidconnect", ""),
    ("oracle", ""),
    ("pbjson-types", ""),
    ("poem-openapi", ""),
    ("postgres-types", "feature `with-jiff-1` (0.2.15)"),
    ("prost-types", ""),
    ("prost-wkt-types", ""),
    ("pyo3", "optional dependency `jiff`, for jiff 0.2 (0.30)"),
    ("questdb-rs", ""),
    (
        "rmcp",
        "depends on jiff 1 itself (3.17); its `chrono` feature is optional",
    ),
    ("rrule", "none; the crate `jiff-rrule` exists"),
    ("rss", ""),
    ("rusqlite", "optional dependency `jiff` (0.44)"),
    ("rust_xlsxwriter", "feature `jiff` (0.107)"),
    ("salvo-oapi", ""),
    ("schemars", "optional dependency `jiff`, for jiff 0.2 (1.2)"),
    ("scylla", ""),
    ("sea-orm", ""),
    ("sea-query", "feature `with-jiff`, for jiff 0.2 (1.0)"),
    ("serde_with", "feature `jiff_1` (3.25)"),
    ("specta", ""),
    (
        "sqlx",
        "none; the crate `jiff-sqlx` wraps jiff types for Postgres and SQLite",
    ),
    ("tiberius", ""),
    ("tokio-cron-scheduler", ""),
    ("tokio-postgres", "feature `with-jiff-1` (0.7.19)"),
    ("tracing-subscriber", ""),
    ("ts-rs", "feature `jiff-impl`, for jiff 0.2 (12.0)"),
    ("utoipa", "feature `jiff_0_2`, for jiff 0.2 (6.0)"),
    ("zbus", "feature `jiff` (6.9)"),
    ("zvariant", ""),
];

/// Crates that always bring chrono along, whatever features are chosen.
const ALWAYS: &[&str] = &[
    "atom_syndication",
    "cron",
    "icalendar",
    "influxdb2",
    "oauth2",
    "openidconnect",
    "pbjson-types",
    "prost-wkt-types",
    "rrule",
    "tokio-cron-scheduler",
];

fn tables(v: &toml::Table) -> Vec<&toml::Table> {
    let mut out = vec![];
    for k in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(t) = v.get(k).and_then(|t| t.as_table()) {
            out.push(t);
        }
    }
    if let Some(w) = v.get("workspace").and_then(|t| t.as_table()) {
        out.extend(tables(w));
    }
    if let Some(t) = v.get("target").and_then(|t| t.as_table()) {
        for (_, t) in t {
            if let Some(t) = t.as_table() {
                out.extend(tables(t));
            }
        }
    }
    out
}

pub fn scan(manifests: &[(String, String)]) -> Vec<Finding> {
    let mut out: Vec<Finding> = vec![];
    for (file, text) in manifests {
        let Ok(v) = text.parse::<toml::Table>() else {
            continue;
        };
        for t in tables(&v) {
            for (key, spec) in t {
                let name = spec
                    .get("package")
                    .and_then(|p| p.as_str())
                    .unwrap_or(key.as_str());
                if name.starts_with("chrono") {
                    continue;
                }
                let feature = spec
                    .get("features")
                    .and_then(|f| f.as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(|f| f.as_str())
                    .find(|f| f.contains("chrono"));
                if feature.is_none() && !ALWAYS.contains(&name) {
                    continue;
                }
                let line = text
                    .lines()
                    .position(|l| {
                        let l = l.trim_start();
                        l.strip_prefix(key.as_str())
                            .is_some_and(|r| r.trim_start().starts_with(['=', '.']))
                            || l.ends_with(&format!("dependencies.{key}]"))
                    })
                    .map_or(1, |n| n + 1);
                let detail = match TABLE.iter().find(|(n, _)| *n == name) {
                    Some((_, "")) => {
                        format!("{name}: no jiff support found on crates.io (2026-12-27)")
                    }
                    Some((_, how)) => format!("{name}: {how}"),
                    None => format!("{name}: not in our table, look for a jiff feature"),
                };
                if out.iter().any(|f| f.file == *file && f.line == line) {
                    continue;
                }
                out.push(Finding {
                    rule: "dependency",
                    level: rule("dependency").level,
                    file: file.clone(),
                    line,
                    column: 1,
                    code: match feature {
                        Some(f) => format!("{name}, feature \"{f}\""),
                        None => name.to_string(),
                    },
                    detail: Some(detail),
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_features_in_every_kind_of_table() {
        let t = r#"
[dependencies]
sqlx = { version = "0.8", features = ["postgres", "chrono"] }
serde = "1"
chrono = "0.4"
[workspace.dependencies]
pg = { package = "postgres-types", version = "0.2", features = ["with-chrono-0_4"] }
[target.'cfg(unix)'.dependencies]
cron = "0.12"
[dependencies.diesel]
version = "2"
features = ["chrono"]
"#;
        let f = scan(&[("Cargo.toml".into(), t.into())]);
        let mut got: Vec<_> = f.iter().map(|f| (f.line, f.code.as_str())).collect();
        got.sort();
        assert_eq!(
            got,
            [
                (3, "sqlx, feature \"chrono\""),
                (7, "postgres-types, feature \"with-chrono-0_4\""),
                (9, "cron"),
                (10, "diesel, feature \"chrono\""),
            ]
        );
    }

    #[test]
    fn table_is_sorted_and_unique() {
        assert!(TABLE.windows(2).all(|w| w[0].0 < w[1].0));
    }
}
