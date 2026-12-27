mod deps;
mod differ;
mod report;
mod rules;
mod scan;

use differ::Kind;
use rules::Level;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Like `println!`, but `dechrono | head` ends quietly.
macro_rules! say {
    ($($t:tt)*) => { put(&(format!($($t)*) + "\n")) };
}

fn put(s: &str) {
    if std::io::stdout().write_all(s.as_bytes()).is_err() {
        std::process::exit(0);
    }
}

const HELP: &str = "\
dechrono: find what will silently change when you move from chrono to jiff

USAGE
  dechrono [PATH…]                  scan Rust source (default: the current directory)
  dechrono format <FORMAT>          print one strftime string with both libraries
  dechrono parse <FORMAT> <TEXT>    read one text with both libraries
  dechrono explain [RULE]           run the proof behind a rule, or behind all of them

OPTIONS FOR A SCAN
  --all             list every finding (default: the first 5 of each rule)
  --markdown        write a checklist for an issue or a pull request
  --json            write everything as JSON
  --tests           also report test code, where a changed result fails loudly anyway
  --only <LEVEL>    silent, runtime or decision; can be given more than once
  --check           exit with 1 if there is a silent or runtime finding
  -h, --help        this text
  -V, --version     versions of dechrono, chrono and jiff

Put `// dechrono: ok` on a line, or on the line above, once you have dealt with it.
";

struct Args {
    paths: Vec<PathBuf>,
    out: report::Style,
    all: bool,
    tests: bool,
    check: bool,
    only: Vec<Level>,
}

fn main() -> ExitCode {
    let mut argv: Vec<String> = std::env::args().skip(1).collect();
    // `cargo dechrono` passes the subcommand name along.
    if argv.first().is_some_and(|a| a == "dechrono") && !Path::new("dechrono").exists() {
        argv.remove(0);
    }
    match run(argv) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("dechrono: {e}");
            ExitCode::from(2)
        }
    }
}

fn run(argv: Vec<String>) -> Result<ExitCode, String> {
    match argv.first().map(String::as_str) {
        Some("-h" | "--help") => {
            put(HELP);
            return Ok(ExitCode::SUCCESS);
        }
        Some("-V" | "--version") => {
            say!(
                "dechrono {} (compares chrono {} with jiff {})",
                env!("CARGO_PKG_VERSION"),
                env!("DECHRONO_CHRONO"),
                env!("DECHRONO_JIFF")
            );
            return Ok(ExitCode::SUCCESS);
        }
        Some("format") => return try_format(&argv[1..]),
        Some("parse") => return try_parse(&argv[1..]),
        Some("explain") => return explain(&argv[1..]),
        _ => {}
    }
    let mut a = Args {
        paths: vec![],
        out: report::Style::Text,
        all: false,
        tests: false,
        check: false,
        only: vec![],
    };
    let mut it = argv.into_iter();
    while let Some(s) = it.next() {
        match s.as_str() {
            "--all" => a.all = true,
            "--tests" => a.tests = true,
            "--markdown" => a.out = report::Style::Markdown,
            "--json" => a.out = report::Style::Json,
            "--check" => a.check = true,
            "--only" => a.only.push(match it.next().as_deref() {
                Some("silent") => Level::Silent,
                Some("runtime") => Level::Runtime,
                Some("decision") => Level::Decision,
                _ => return Err("--only takes silent, runtime or decision".into()),
            }),
            s if s.starts_with('-') => return Err(format!("unknown option {s}, see --help")),
            _ => a.paths.push(s.into()),
        }
    }
    if a.paths.is_empty() {
        a.paths.push(".".into());
    }
    scan(a)
}

fn scan(a: Args) -> Result<ExitCode, String> {
    let mut files = vec![];
    let mut manifests = vec![];
    let mut skipped = vec![];
    for p in &a.paths {
        if !p.exists() {
            return Err(format!("{} does not exist", p.display()));
        }
        for entry in ignore::WalkBuilder::new(p)
            .filter_entry(|e| e.file_name() != "target")
            .sort_by_file_name(|a, b| a.cmp(b))
            .build()
        {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            if !entry.file_type().is_some_and(|t| t.is_file()) {
                continue;
            }
            let name = path
                .strip_prefix("./")
                .unwrap_or(path)
                .display()
                .to_string();
            if path.file_name().is_some_and(|n| n == "Cargo.toml") {
                manifests.push((name, read(path)?));
            } else if path.extension().is_some_and(|e| e == "rs") {
                let Ok(text) = std::fs::read_to_string(path) else {
                    skipped.push((name, "not UTF-8".to_string()));
                    continue;
                };
                match syn::parse_file(&text) {
                    Ok(ast) => files.push(scan::Source { name, text, ast }),
                    Err(e) => skipped.push((name, format!("line {}: {e}", e.span().start().line))),
                }
            }
        }
    }
    let index = scan::index(&files);
    let mut r = report::Report {
        files: files.len(),
        skipped,
        ..Default::default()
    };
    for f in &files {
        let mut x = scan::scan_file(f, &index, a.tests);
        r.lines += x.chrono_lines.len();
        r.files_with_chrono += !x.chrono_lines.is_empty() as usize;
        r.allowed += x.allowed;
        r.in_tests += x.in_tests;
        r.findings.append(&mut x.findings);
    }
    r.findings.extend(deps::scan(&manifests));
    if !a.only.is_empty() {
        r.findings.retain(|f| a.only.contains(&f.level));
    }
    put(&report::render(&r, a.out, a.all));
    let bad = r.findings.iter().any(|f| f.level < Level::Decision);
    Ok(ExitCode::from((a.check && bad) as u8))
}

fn read(p: &Path) -> Result<String, String> {
    std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))
}

const KINDS: &[(Kind, &str, &str)] = &[
    (Kind::Utc, "DateTime<Utc>", "Timestamp"),
    (Kind::Offset, "DateTime<FixedOffset>", "ZonedDateTime"),
    (Kind::DateTime, "NaiveDateTime", "civil::DateTime"),
    (Kind::Date, "NaiveDate", "civil::Date"),
    (Kind::Time, "NaiveTime", "civil::Time"),
];

fn plain(r: &Result<String, String>) -> String {
    match r {
        Ok(s) => s.clone(),
        Err(e) => format!("error: {e}"),
    }
}

fn try_format(a: &[String]) -> Result<ExitCode, String> {
    let [fmt] = a else {
        return Err("usage: dechrono format <FORMAT>".into());
    };
    let mut same = true;
    for (k, c, j) in KINDS {
        let s = match differ::format(*k, fmt) {
            differ::Outcome::Same => {
                say!("{c}: same in both");
                continue;
            }
            differ::Outcome::BothReject => {
                say!("{c}: not valid in either");
                continue;
            }
            differ::Outcome::JiffRejects(s) => differ::Sample {
                jiff: Err(format!(
                    "{}. `strftime` prints `{}`",
                    s.jiff.unwrap_err(),
                    differ::lenient(fmt)
                )),
                ..s
            },
            differ::Outcome::Differs(s) | differ::Outcome::ChronoRejects(s) => s,
        };
        same = false;
        say!("{c}: different, for example {}", s.input);
        say!("  chrono {c:<22} {}", plain(&s.chrono));
        say!("  jiff   {j:<22} {}", plain(&s.jiff));
        if let Some(f) = differ::suggest(*k, fmt) {
            say!("  use    {f}");
        }
    }
    Ok(ExitCode::from(!same as u8))
}

fn try_parse(a: &[String]) -> Result<ExitCode, String> {
    let [fmt, text] = a else {
        return Err("usage: dechrono parse <FORMAT> <TEXT>".into());
    };
    let mut same = true;
    for (k, c, j) in KINDS.iter().skip(1) {
        let (x, y) = differ::parse_one(*k, fmt, text);
        match (&x, &y) {
            (Ok(a), Ok(b)) if a == b => say!("{c}: same in both: {a}"),
            (Err(_), Err(_)) => say!("{c}: not valid in either"),
            _ => {
                same = false;
                say!("{c}: different");
                say!("  chrono {c:<22} {}", plain(&x));
                say!("  jiff   {j:<22} {}", plain(&y));
            }
        }
    }
    Ok(ExitCode::from(!same as u8))
}

fn explain(a: &[String]) -> Result<ExitCode, String> {
    let list: Vec<_> = rules::RULES
        .iter()
        .filter(|r| a.is_empty() || a.iter().any(|x| x == r.id))
        .collect();
    if list.is_empty() {
        let ids: Vec<_> = rules::RULES.iter().map(|r| r.id).collect();
        return Err(format!("no such rule. Rules: {}", ids.join(", ")));
    }
    for r in list {
        say!("{} [{}]", r.id, r.level.as_str());
        say!("  {}", r.title);
        let p = (r.proof)();
        if p[0].0 != "-" {
            let w = p.iter().map(|(l, _)| l.chars().count()).max().unwrap_or(0);
            for (l, v) in &p {
                say!("    {l:<w$}  =>  {v}");
            }
        }
        say!("  {}\n", r.fix);
    }
    Ok(ExitCode::SUCCESS)
}
