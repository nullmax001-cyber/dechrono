//! Runs the program on tests/fixture and compares with the `//~` marks.
use std::collections::BTreeSet;
use std::path::Path;
use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_dechrono"))
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap()
}

fn json(args: &[&str]) -> serde_json::Value {
    let mut a = vec!["--json"];
    a.extend(args);
    serde_json::from_slice(&run(&a).stdout).unwrap()
}

#[test]
fn finds_every_mark_and_nothing_else() {
    let mut want = BTreeSet::new();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixture");
    for f in [
        "Cargo.toml",
        "src/lib.rs",
        "src/other.rs",
        "src/migrated.rs",
    ] {
        let text = std::fs::read_to_string(root.join(f)).unwrap();
        for (i, l) in text.lines().enumerate() {
            if let Some((_, rule)) = l.split_once("~ ") {
                // The comment at the top explains the mark and is not one.
                if !l.starts_with("//") {
                    want.insert((f.to_string(), i as u64 + 1, rule.trim().to_string()));
                }
            }
        }
    }
    // Run from inside, so that the `tests/` folder does not count as test code.
    let out = Command::new(env!("CARGO_BIN_EXE_dechrono"))
        .arg("--json")
        .current_dir(&root)
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let got: BTreeSet<_> = v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["file"].as_str().unwrap().replace('\\', "/"),
                f["line"].as_u64().unwrap(),
                f["rule"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let missing: Vec<_> = want.difference(&got).collect();
    let extra: Vec<_> = got.difference(&want).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "missing: {missing:#?}\nextra: {extra:#?}"
    );
    assert_eq!(v["marked_ok"], 2);
    assert_eq!(v["in_tests"], 1);
}

#[test]
fn check_sets_the_exit_code() {
    assert_eq!(
        run(&["--check", "tests/fixture", "--tests"]).status.code(),
        Some(1)
    );
    assert_eq!(run(&["--check", "src/deps.rs"]).status.code(), Some(0));
    assert_eq!(run(&["no/such/folder"]).status.code(), Some(2));
    assert_eq!(run(&["--nope"]).status.code(), Some(2));
}

#[test]
fn only_and_tests_filter() {
    let all = json(&["tests/fixture", "--tests"]);
    let silent = json(&["tests/fixture", "--tests", "--only", "silent"]);
    let n = |v: &serde_json::Value| v["findings"].as_array().unwrap().len();
    assert!(n(&silent) > 0 && n(&silent) < n(&all));
    assert!(silent["findings"]
        .as_array()
        .unwrap()
        .iter()
        .all(|f| f["level"] == "silent"));
}

#[test]
fn format_and_parse_commands_show_both_sides() {
    let o = run(&["format", "%c"]);
    let t = String::from_utf8(o.stdout).unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert!(
        t.contains("chrono DateTime<Utc>") && t.contains("use    %a %b %e %H:%M:%S %Y"),
        "{t}"
    );
    assert_eq!(run(&["format", "%Y-%m-%d"]).status.code(), Some(0));
    let o = run(&["parse", "%d/%m/%y", "01/02/69"]);
    let t = String::from_utf8(o.stdout).unwrap();
    assert!(t.contains("2069-02-01") && t.contains("1969-02-01"), "{t}");
}

#[test]
fn markdown_is_a_checklist() {
    let o = run(&["--markdown", "--tests", "tests/fixture"]);
    let t = String::from_utf8(o.stdout).unwrap();
    assert!(
        t.contains("## Silent") && t.contains("- [ ] `tests/fixture/") || cfg!(windows),
        "{t}"
    );
}

#[test]
fn explain_runs_every_proof() {
    let o = run(&["explain"]);
    assert!(o.status.success());
    let t = String::from_utf8(o.stdout).unwrap();
    assert!(t.matches("=>").count() >= 40, "{t}");
    assert_eq!(run(&["explain", "nope"]).status.code(), Some(2));
}
