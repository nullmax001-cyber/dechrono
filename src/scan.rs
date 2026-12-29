//! Reads Rust source and finds the places where chrono and jiff disagree.
//!
//! There is no type checker here. Types are followed from imports, signatures,
//! struct fields, constructors and method names. What cannot be followed is
//! left out rather than guessed, except where a method name exists only in
//! chrono (`to_rfc3339`, `num_days`, …).

use crate::differ::{self, Kind, Outcome};
use crate::rules::{rule, Level};
use proc_macro2::{Span, TokenStream, TokenTree};
use std::collections::{BTreeMap, HashMap, HashSet};
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Expr, Lit, Pat, Type};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ty {
    Utc,
    /// Local time of the machine.
    Local,
    Fixed,
    /// `DateTime<T>` with some other or unknown `T`.
    Zoned,
    DateTime,
    Date,
    Time,
    Duration,
    /// The result of subtracting two UTC times. In jiff, `-` between two
    /// Timestamps gives a SignedDuration, and `until` a Span in seconds.
    ElapsedUtc,
    /// Between two values with a local time or an offset. They can become a
    /// Timestamp, as above, or a ZonedDateTime, where `-` gives a Span in hours.
    ElapsedZoned,
    /// Between two NaiveTimes: a Span in hours.
    ElapsedTime,
    /// Between two NaiveDateTimes or NaiveDates: a Span in days.
    ElapsedDays,
    Weekday,
    /// jiff types, for reading code that was already migrated.
    JTimestamp,
    JZoned,
    JCivil,
    /// Differences without a unit. The largest unit they fill is seconds for
    /// timestamps, hours for zoned and days for civil values.
    JSpanSeconds,
    JSpanHours,
    JSpanDays,
}

impl Ty {
    fn is_datetime_tz(self) -> bool {
        matches!(self, Ty::Utc | Ty::Local | Ty::Fixed | Ty::Zoned)
    }
    fn is_chrono(self) -> bool {
        !matches!(
            self,
            Ty::JTimestamp
                | Ty::JZoned
                | Ty::JCivil
                | Ty::JSpanSeconds
                | Ty::JSpanHours
                | Ty::JSpanDays
        )
    }
    fn is_elapsed(self) -> bool {
        matches!(
            self,
            Ty::ElapsedUtc | Ty::ElapsedZoned | Ty::ElapsedTime | Ty::ElapsedDays
        )
    }
    fn is_duration(self) -> bool {
        self == Ty::Duration || self.is_elapsed()
    }
    /// What subtracting two values of this type gives.
    fn difference(self) -> Option<Ty> {
        Some(match self {
            Ty::Utc => Ty::ElapsedUtc,
            Ty::Local | Ty::Fixed | Ty::Zoned => Ty::ElapsedZoned,
            Ty::Time => Ty::ElapsedTime,
            Ty::DateTime | Ty::Date => Ty::ElapsedDays,
            _ => return None,
        })
    }
    fn kind(self) -> Option<Kind> {
        Some(match self {
            Ty::Utc => Kind::Utc,
            Ty::Local | Ty::Fixed | Ty::Zoned => Kind::Offset,
            Ty::DateTime => Kind::DateTime,
            Ty::Date => Kind::Date,
            Ty::Time => Kind::Time,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Finding {
    pub rule: &'static str,
    pub level: Level,
    pub file: String,
    pub line: usize,
    pub column: usize,
    pub code: String,
    /// Concrete before/after for this place, when there is one.
    pub detail: Option<String>,
}

/// What the whole project declares: aliases, fields and functions by name.
#[derive(Default)]
pub struct Index {
    aliases: HashMap<String, Ty>,
    /// `None` when two structs use the same field name for different types.
    fields: HashMap<String, Option<Ty>>,
    fns: HashMap<String, Option<Ty>>,
    /// `const FORMAT: &str = "…"`. `None` when two of them differ.
    texts: HashMap<String, Option<String>>,
}

impl Index {
    fn put(map: &mut HashMap<String, Option<Ty>>, name: String, ty: Option<Ty>) {
        map.entry(name)
            .and_modify(|t| {
                if *t != ty {
                    *t = None
                }
            })
            .or_insert(ty);
    }
}

#[derive(Default, Clone)]
struct Imports {
    /// Local name to full path, for chrono, chrono_tz and jiff only.
    names: HashMap<String, Vec<String>>,
    chrono_glob: bool,
    jiff_glob: bool,
}

const TRACKED: &[&str] = &["chrono", "chrono_tz", "jiff"];

impl Imports {
    fn collect(file: &syn::File) -> Self {
        struct V(Imports);
        impl<'a> Visit<'a> for V {
            fn visit_item_use(&mut self, i: &'a syn::ItemUse) {
                self.0.tree(&i.tree, &mut Vec::new());
            }
        }
        let mut v = V(Imports::default());
        v.visit_file(file);
        v.0
    }

    fn tree(&mut self, t: &syn::UseTree, prefix: &mut Vec<String>) {
        match t {
            syn::UseTree::Path(p) => {
                prefix.push(p.ident.to_string());
                self.tree(&p.tree, prefix);
                prefix.pop();
            }
            syn::UseTree::Name(n) => {
                let name = n.ident.to_string();
                if name == "self" {
                    if let Some(last) = prefix.last().cloned() {
                        self.add(last, prefix.clone());
                    }
                } else {
                    let mut full = prefix.clone();
                    full.push(name.clone());
                    self.add(name, full);
                }
            }
            syn::UseTree::Rename(r) => {
                let mut full = prefix.clone();
                if r.ident != "self" {
                    full.push(r.ident.to_string());
                }
                self.add(r.rename.to_string(), full);
            }
            syn::UseTree::Glob(_) => match prefix.first().map(String::as_str) {
                Some("chrono") => self.chrono_glob = true,
                Some("jiff") => self.jiff_glob = true,
                _ => {}
            },
            syn::UseTree::Group(g) => {
                for t in &g.items {
                    self.tree(t, prefix);
                }
            }
        }
    }

    fn add(&mut self, name: String, full: Vec<String>) {
        if TRACKED.contains(&full[0].as_str()) {
            self.names.insert(name, full);
        }
    }

    /// Full path of `a::b::c` if it leads into chrono, chrono_tz or jiff.
    fn resolve(&self, path: &syn::Path) -> Option<Vec<String>> {
        let segs: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
        let first = segs.first()?;
        if let Some(full) = self.names.get(first) {
            let mut out = full.clone();
            out.extend_from_slice(&segs[1..]);
            return Some(out);
        }
        if TRACKED.contains(&first.as_str()) {
            return Some(segs);
        }
        const GLOB: &[&str] = &[
            "DateTime",
            "Utc",
            "Local",
            "FixedOffset",
            "NaiveDate",
            "NaiveDateTime",
            "NaiveTime",
            "TimeZone",
            "Weekday",
            "Duration",
            "TimeDelta",
        ];
        if self.chrono_glob && GLOB.contains(&first.as_str()) {
            let mut out = vec!["chrono".to_string()];
            out.extend(segs);
            return Some(out);
        }
        if self.jiff_glob
            && ["Timestamp", "ZonedDateTime", "Zoned", "Unit"].contains(&first.as_str())
        {
            let mut out = vec!["jiff".to_string()];
            out.extend(segs);
            return Some(out);
        }
        None
    }
}

fn chrono_type(name: &str) -> Option<Ty> {
    Some(match name {
        "NaiveDateTime" => Ty::DateTime,
        "NaiveDate" => Ty::Date,
        "NaiveTime" => Ty::Time,
        "Duration" | "TimeDelta" => Ty::Duration,
        "Weekday" => Ty::Weekday,
        "DateTime" => Ty::Zoned,
        _ => return None,
    })
}

fn jiff_type(path: &[String]) -> Option<Ty> {
    let last = path.last()?.as_str();
    if path.iter().any(|s| s == "civil") {
        return matches!(last, "Date" | "DateTime" | "Time").then_some(Ty::JCivil);
    }
    Some(match last {
        "Timestamp" => Ty::JTimestamp,
        "ZonedDateTime" | "Zoned" => Ty::JZoned,
        _ => return None,
    })
}

/// Follow a written type. Wrappers such as Option, Vec, Arc and Result are
/// looked through, because `unwrap()` and `?` are looked through as well.
fn ty_of_type(t: &Type, im: &Imports, ix: &Index) -> Option<Ty> {
    match t {
        Type::Reference(r) => ty_of_type(&r.elem, im, ix),
        Type::Paren(p) => ty_of_type(&p.elem, im, ix),
        Type::Group(g) => ty_of_type(&g.elem, im, ix),
        Type::Path(p) => {
            let last = p.path.segments.last()?;
            let first_arg = |n: usize| match &last.arguments {
                syn::PathArguments::AngleBracketed(a) => a
                    .args
                    .iter()
                    .filter_map(|a| match a {
                        syn::GenericArgument::Type(t) => Some(t),
                        _ => None,
                    })
                    .nth(n),
                _ => None,
            };
            if let Some(full) = im.resolve(&p.path) {
                if full[0] == "jiff" {
                    return jiff_type(&full);
                }
                if full[0] == "chrono" {
                    let name = full.last()?.as_str();
                    if name == "DateTime" {
                        let tz = first_arg(0).and_then(|t| match t {
                            Type::Path(p) => im.resolve(&p.path)?.last().cloned(),
                            _ => None,
                        });
                        return Some(match tz.as_deref() {
                            Some("Utc") => Ty::Utc,
                            Some("Local") => Ty::Local,
                            Some("FixedOffset") => Ty::Fixed,
                            _ => Ty::Zoned,
                        });
                    }
                    return chrono_type(name);
                }
                return None;
            }
            let name = last.ident.to_string();
            if let Some(t) = ix.aliases.get(&name) {
                return Some(*t);
            }
            matches!(
                name.as_str(),
                "Option" | "Result" | "Box" | "Arc" | "Rc" | "Cell" | "Cow"
            )
            .then(|| first_arg(0).and_then(|t| ty_of_type(t, im, ix)))
            .flatten()
        }
        _ => None,
    }
}

pub struct Source {
    pub name: String,
    pub text: String,
    pub ast: syn::File,
}

/// First pass: learn the names that files share with each other.
pub fn index(files: &[Source]) -> Index {
    struct V<'x> {
        im: Imports,
        ix: &'x mut Index,
    }
    impl<'a> Visit<'a> for V<'_> {
        fn visit_item_type(&mut self, i: &'a syn::ItemType) {
            if let Some(t) = ty_of_type(&i.ty, &self.im, self.ix) {
                self.ix.aliases.insert(i.ident.to_string(), t);
            }
        }
        fn visit_item_const(&mut self, i: &'a syn::ItemConst) {
            self.text(&i.ident, &i.expr);
        }
        fn visit_impl_item_const(&mut self, i: &'a syn::ImplItemConst) {
            self.text(&i.ident, &i.expr);
        }
        fn visit_item_static(&mut self, i: &'a syn::ItemStatic) {
            self.text(&i.ident, &i.expr);
        }
        fn visit_field(&mut self, f: &'a syn::Field) {
            if let Some(name) = &f.ident {
                let ty = ty_of_type(&f.ty, &self.im, self.ix);
                Index::put(&mut self.ix.fields, name.to_string(), ty);
            }
            visit::visit_field(self, f);
        }
        fn visit_signature(&mut self, s: &'a syn::Signature) {
            let ty = match &s.output {
                syn::ReturnType::Type(_, t) => ty_of_type(t, &self.im, self.ix),
                _ => None,
            };
            Index::put(&mut self.ix.fns, s.ident.to_string(), ty);
        }
    }
    impl V<'_> {
        fn text(&mut self, name: &syn::Ident, e: &Expr) {
            let t = str_lit(e);
            self.ix
                .texts
                .entry(name.to_string())
                .and_modify(|old| {
                    if *old != t {
                        *old = None
                    }
                })
                .or_insert(t);
        }
    }
    let mut ix = Index::default();
    // Twice, so that an alias declared in a later file is known in an earlier one.
    for pass in 0..2 {
        if pass == 1 {
            ix.fields.clear();
            ix.fns.clear();
        }
        for f in files {
            let im = Imports::collect(&f.ast);
            V { im, ix: &mut ix }.visit_file(&f.ast);
        }
    }
    ix
}

#[derive(Default)]
pub struct FileReport {
    pub findings: Vec<Finding>,
    /// Lines that name chrono or call something that belongs to it.
    pub chrono_lines: HashSet<usize>,
    pub allowed: usize,
    /// Findings in test code, left out unless asked for.
    pub in_tests: usize,
}

struct Scanner<'x> {
    file: &'x Source,
    lines: Vec<&'x str>,
    im: Imports,
    ix: &'x Index,
    scope: Vec<HashMap<String, Option<Ty>>>,
    out: FileReport,
    seen: HashSet<(&'static str, usize, usize)>,
    /// The file mentions chrono or jiff at all.
    has_chrono: bool,
    /// Report findings in test code too.
    tests: bool,
    has_jiff: bool,
    /// The file names chrono in code, not only a field of a chrono type.
    direct: bool,
    in_test: usize,
}

/// `tests/…`, `benches/…`, `tests.rs`, `foo_test.rs`: a changed result fails loudly there.
fn test_file(name: &str) -> bool {
    let name = name.replace('\\', "/");
    let mut parts = name.split('/').rev();
    let file = parts.next().unwrap_or("");
    let stem = file.strip_suffix(".rs").unwrap_or(file);
    matches!(stem, "tests" | "test")
        || stem.ends_with("_test")
        || stem.ends_with("_tests")
        || parts.any(|p| matches!(p, "tests" | "benches"))
}

pub fn scan_file(file: &Source, ix: &Index, tests: bool) -> FileReport {
    let im = Imports::collect(&file.ast);
    let has_chrono = file.text.contains("chrono")
        || im.names.values().any(|p| p[0].starts_with("chrono"))
        || ix.aliases.keys().any(|a| file.text.contains(a.as_str()))
        || ix
            .fields
            .iter()
            .any(|(n, t)| t.is_some_and(Ty::is_chrono) && file.text.contains(&format!(".{n}")));
    let has_jiff = file.text.contains("jiff");
    if !has_chrono && !has_jiff {
        return FileReport::default();
    }
    let direct = im.chrono_glob
        || im.names.values().any(|p| p[0] == "chrono")
        || file.text.contains("chrono::");
    let mut s = Scanner {
        file,
        lines: file.text.lines().collect(),
        im,
        ix,
        scope: vec![HashMap::new()],
        out: FileReport::default(),
        seen: HashSet::new(),
        has_chrono,
        tests,
        has_jiff,
        direct,
        in_test: test_file(&file.name) as usize,
    };
    s.visit_file(&file.ast);
    s.out.findings.sort_by_key(|f| (f.line, f.column));
    s.out
}

/// Text of a string literal, if the expression is one.
fn str_lit(e: &Expr) -> Option<String> {
    match e {
        Expr::Lit(l) => match &l.lit {
            Lit::Str(s) => Some(s.value()),
            _ => None,
        },
        Expr::Reference(r) => str_lit(&r.expr),
        Expr::Paren(p) => str_lit(&p.expr),
        Expr::Group(g) => str_lit(&g.expr),
        _ => None,
    }
}

/// jiff's messages explain a lot. One clause is enough in a list.
fn show(r: &Result<String, String>) -> String {
    match r {
        Ok(s) => s.clone(),
        Err(e) => {
            let e = e.strip_prefix("strptime parsing failed: ").unwrap_or(e);
            let short: String = e.chars().take(80).collect();
            let cut = if short.len() < e.len() { "…" } else { "" };
            format!("error: {short}{cut}")
        }
    }
}

/// Methods that hand on the value they are called on, or what is inside it.
const TRANSPARENT: &[&str] = &[
    "unwrap",
    "expect",
    "clone",
    "cloned",
    "copied",
    "to_owned",
    "as_ref",
    "as_mut",
    "ok",
    "unwrap_or",
    "unwrap_or_else",
    "unwrap_or_default",
    "single",
    "earliest",
    "latest",
    "ok_or",
    "ok_or_else",
    "map_err",
    "context",
    "with_context",
    "borrow",
    "deref",
    "into_inner",
    "to_utc_checked",
    "or_else",
    "or",
    "take",
    "max",
    "min",
    "clamp",
    "abs",
];

impl Scanner<'_> {
    fn lookup(&self, name: &str) -> Option<Ty> {
        for s in self.scope.iter().rev() {
            if let Some(t) = s.get(name) {
                return *t;
            }
        }
        None
    }

    fn bind(&mut self, name: String, ty: Option<Ty>) {
        self.scope.last_mut().unwrap().insert(name, ty);
    }

    fn bind_pat(&mut self, p: &Pat, ty: Option<Ty>) {
        match p {
            Pat::Ident(i) => self.bind(i.ident.to_string(), ty),
            Pat::Type(t) => {
                let written = ty_of_type(&t.ty, &self.im, self.ix);
                // `let d: TimeDelta = a - b` still knows where it came from.
                let keep = written == Some(Ty::Duration) && ty.is_some_and(Ty::is_elapsed);
                self.bind_pat(&t.pat, if keep { ty } else { written });
            }
            Pat::Reference(r) => self.bind_pat(&r.pat, ty),
            Pat::Paren(r) => self.bind_pat(&r.pat, ty),
            // `Some(x)`, `Ok(x)`, `LocalResult::Single(x)`: wrappers are looked through.
            Pat::TupleStruct(t) if t.elems.len() == 1 => self.bind_pat(&t.elems[0], ty),
            Pat::TupleStruct(t) => t.elems.iter().for_each(|p| self.bind_pat(p, None)),
            Pat::Tuple(t) => t.elems.iter().for_each(|p| self.bind_pat(p, None)),
            Pat::Struct(s) => {
                for f in &s.fields {
                    let ty = match &f.member {
                        syn::Member::Named(n) => {
                            self.ix.fields.get(&n.to_string()).copied().flatten()
                        }
                        _ => None,
                    };
                    self.bind_pat(&f.pat, ty);
                }
            }
            _ => {}
        }
    }

    fn ty(&self, e: &Expr) -> Option<Ty> {
        match e {
            Expr::Path(p) => match p.path.get_ident() {
                Some(i) => self.lookup(&i.to_string()),
                None => {
                    let full = self.im.resolve(&p.path)?;
                    self.assoc_const(&full)
                }
            },
            Expr::Reference(r) => self.ty(&r.expr),
            Expr::Paren(p) => self.ty(&p.expr),
            Expr::Group(p) => self.ty(&p.expr),
            Expr::Try(t) => self.ty(&t.expr),
            Expr::Await(t) => self.ty(&t.base),
            Expr::Unary(u) => self.ty(&u.expr),
            Expr::Block(b) => match b.block.stmts.last() {
                Some(syn::Stmt::Expr(e, None)) => self.ty(e),
                _ => None,
            },
            Expr::If(i) => match i.then_branch.stmts.last() {
                Some(syn::Stmt::Expr(e, None)) => self.ty(e),
                _ => None,
            },
            Expr::Field(f) => match &f.member {
                syn::Member::Named(n) => self.ix.fields.get(&n.to_string()).copied().flatten(),
                _ => None,
            },
            Expr::Binary(b) => {
                let (l, r) = (self.ty(&b.left), self.ty(&b.right));
                match b.op {
                    syn::BinOp::Sub(_) if l.is_some_and(Ty::is_chrono) => match (l?, r) {
                        (l, _) if l.is_duration() => Some(l),
                        (l, Some(r)) if r.is_duration() => Some(l),
                        (l, Some(_)) => l.difference(),
                        _ => None,
                    },
                    syn::BinOp::Add(_) => l,
                    syn::BinOp::Sub(_) => match (l?, r) {
                        (Ty::JZoned, Some(Ty::JZoned)) => Some(Ty::JSpanHours),
                        (Ty::JCivil, Some(Ty::JCivil)) => Some(Ty::JSpanDays),
                        (l, None) => Some(l),
                        _ => None,
                    },
                    _ => None,
                }
            }
            Expr::Call(c) => self.ty_call(c),
            Expr::MethodCall(m) => self.ty_method(m),
            _ => None,
        }
    }

    fn assoc_const(&self, full: &[String]) -> Option<Ty> {
        let owner = full.get(full.len().checked_sub(2)?)?;
        match full[0].as_str() {
            "chrono" if owner == "DateTime" => Some(Ty::Utc),
            "chrono" => chrono_type(owner),
            _ => None,
        }
    }

    fn ty_call(&self, c: &syn::ExprCall) -> Option<Ty> {
        let Expr::Path(p) = &*c.func else { return None };
        let Some(full) = self.im.resolve(&p.path) else {
            let name = p.path.segments.last()?.ident.to_string();
            if p.path.segments.len() == 1 && matches!(name.as_str(), "Some" | "Ok" | "Box") {
                return self.ty(c.args.first()?);
            }
            if p.path.segments.len() >= 2 {
                let owner = p.path.segments[p.path.segments.len() - 2].ident.to_string();
                // An alias such as `type Stamp = DateTime<Utc>`.
                if let Some(t) = self.ix.aliases.get(&owner) {
                    return Some(*t);
                }
            }
            return self.ix.fns.get(&name).copied().flatten();
        };
        let f = full.last()?.as_str();
        let owner = full.get(full.len().checked_sub(2)?)?.as_str();
        match (full[0].as_str(), owner, f) {
            (
                "chrono",
                "Utc",
                "now"
                | "timestamp_opt"
                | "timestamp_millis_opt"
                | "timestamp_nanos"
                | "timestamp_micros"
                | "with_ymd_and_hms"
                | "from_utc_datetime"
                | "from_local_datetime"
                | "timestamp"
                | "datetime_from_str",
            ) => Some(Ty::Utc),
            (
                "chrono",
                "Local",
                "now"
                | "timestamp_opt"
                | "timestamp_millis_opt"
                | "with_ymd_and_hms"
                | "from_utc_datetime"
                | "from_local_datetime"
                | "datetime_from_str",
            ) => Some(Ty::Local),
            (
                "chrono",
                "DateTime",
                "parse_from_rfc3339" | "parse_from_rfc2822" | "parse_from_str",
            ) => Some(Ty::Fixed),
            (
                "chrono",
                "DateTime",
                "from_timestamp"
                | "from_timestamp_millis"
                | "from_timestamp_micros"
                | "from_timestamp_nanos"
                | "from_timestamp_secs",
            ) => Some(Ty::Utc),
            ("chrono", "DateTime", "from_naive_utc_and_offset" | "from") => {
                let tz = match &p.path.segments[p.path.segments.len() - 2].arguments {
                    syn::PathArguments::AngleBracketed(a) => match a.args.first() {
                        Some(syn::GenericArgument::Type(Type::Path(t))) => {
                            self.im.resolve(&t.path)?.last().cloned()
                        }
                        _ => None,
                    },
                    _ => None,
                };
                Some(match tz.as_deref() {
                    Some("Utc") => Ty::Utc,
                    Some("Local") => Ty::Local,
                    Some("FixedOffset") => Ty::Fixed,
                    _ => Ty::Zoned,
                })
            }
            (
                "chrono",
                "NaiveDate" | "NaiveDateTime" | "NaiveTime" | "Duration" | "TimeDelta",
                _,
            ) => chrono_type(owner),
            (
                "jiff",
                "Timestamp",
                "now" | "new" | "strptime" | "from_second" | "from_millisecond"
                | "from_microsecond" | "from_nanosecond",
            ) => Some(Ty::JTimestamp),
            ("jiff", "ZonedDateTime" | "Zoned", "now" | "new" | "strptime") => Some(Ty::JZoned),
            ("jiff", "civil", "date" | "datetime" | "time") => Some(Ty::JCivil),
            _ => None,
        }
    }

    fn tz_arg(&self, m: &syn::ExprMethodCall) -> Ty {
        let mut e = match m.args.first() {
            Some(e) => e,
            None => return Ty::Zoned,
        };
        while let Expr::Reference(r) = e {
            e = &r.expr;
        }
        if let Expr::Path(p) = e {
            if let Some(full) = self.im.resolve(&p.path) {
                match full.last().map(String::as_str) {
                    Some("Utc") => return Ty::Utc,
                    Some("Local") => return Ty::Local,
                    _ => {}
                }
            }
        }
        Ty::Zoned
    }

    fn ty_method(&self, m: &syn::ExprMethodCall) -> Option<Ty> {
        let name = m.method.to_string();
        // Constructors on a time zone value: `Utc.with_ymd_and_hms(..)`, `tz.timestamp_opt(..)`.
        if matches!(
            name.as_str(),
            "with_ymd_and_hms"
                | "from_local_datetime"
                | "from_utc_datetime"
                | "timestamp_opt"
                | "timestamp_millis_opt"
                | "timestamp_nanos"
                | "timestamp_micros"
                | "datetime_from_str"
        ) && self.has_chrono
        {
            return Some(self.zone_value(&m.receiver));
        }
        let recv = self.ty(&m.receiver);
        if TRANSPARENT.contains(&name.as_str()) {
            return recv;
        }
        let Some(recv) = recv else {
            // These names exist only in chrono.
            if !self.has_chrono {
                return None;
            }
            return match name.as_str() {
                "date_naive" => Some(Ty::Date),
                "naive_utc" | "naive_local" => Some(Ty::DateTime),
                "and_utc" => Some(Ty::Utc),
                "signed_duration_since" => Some(
                    m.args
                        .first()
                        .and_then(|a| self.ty(a))
                        // The other side can have another time zone, so only
                        // a value without one says what the receiver is.
                        .filter(|t| matches!(t, Ty::Date | Ty::DateTime | Ty::Time))
                        .and_then(Ty::difference)
                        .unwrap_or(Ty::Duration),
                ),
                _ => None,
            };
        };
        if recv.is_chrono() {
            return match name.as_str() {
                "with_timezone" => Some(self.tz_arg(m)),
                "to_utc" | "and_utc" => Some(Ty::Utc),
                "fixed_offset" => Some(Ty::Fixed),
                "and_local_timezone" => Some(self.tz_arg(m)),
                "date_naive" => Some(Ty::Date),
                "naive_utc" | "naive_local" => Some(Ty::DateTime),
                "date" if recv == Ty::DateTime => Some(Ty::Date),
                "time" if recv == Ty::DateTime || recv.is_datetime_tz() => Some(Ty::Time),
                "and_time" | "and_hms_opt" | "and_hms_milli_opt" | "and_hms_micro_opt"
                | "and_hms_nano_opt" | "and_hms" => Some(Ty::DateTime),
                "signed_duration_since" => recv.difference(),
                "weekday" => Some(Ty::Weekday),
                "checked_add_signed" | "checked_sub_signed" | "checked_add_days"
                | "checked_sub_days" | "checked_add_months" | "checked_sub_months"
                | "duration_trunc" | "duration_round" | "duration_round_up" | "round_subsecs"
                | "trunc_subsecs" | "succ_opt" | "pred_opt" | "with_year" | "with_month"
                | "with_month0" | "with_day" | "with_day0" | "with_hour" | "with_minute"
                | "with_second" | "with_nanosecond" | "with_ordinal" | "with_time"
                | "checked_add" | "checked_sub" => Some(recv),
                _ => None,
            };
        }
        match (recv, name.as_str()) {
            (Ty::JTimestamp | Ty::JZoned | Ty::JCivil, "until" | "since") => {
                // `until((Unit::Day, x))` or a difference config names its unit.
                match m.args.first() {
                    Some(Expr::Tuple(_)) | None => None,
                    Some(Expr::Call(_) | Expr::MethodCall(_))
                        if m.args[0].to_token_string().contains("Difference") =>
                    {
                        None
                    }
                    Some(_) => Some(match recv {
                        Ty::JTimestamp => Ty::JSpanSeconds,
                        Ty::JZoned => Ty::JSpanHours,
                        _ => Ty::JSpanDays,
                    }),
                }
            }
            (Ty::JTimestamp, "to_zoned_datetime" | "to_zoned" | "in_tz") => Some(Ty::JZoned),
            (Ty::JZoned, "timestamp") => Some(Ty::JTimestamp),
            (Ty::JZoned, "date" | "datetime" | "time") => Some(Ty::JCivil),
            (
                Ty::JTimestamp,
                "checked_add" | "checked_sub" | "saturating_add" | "saturating_sub" | "round",
            ) => Some(recv),
            _ => None,
        }
    }

    /// What was subtracted to get the receiver of `num_…()`, if that is known.
    /// Only a duration has these methods. So in `a - b` one known time is
    /// enough: the other one has to be a time as well.
    fn elapsed(&self, e: &Expr) -> Option<Ty> {
        if let Some(t) = self.ty(e) {
            return t.is_elapsed().then_some(t);
        }
        match e {
            Expr::Paren(p) => self.elapsed(&p.expr),
            Expr::Group(g) => self.elapsed(&g.expr),
            Expr::MethodCall(m) if TRANSPARENT.contains(&m.method.to_string().as_str()) => {
                self.elapsed(&m.receiver)
            }
            Expr::Binary(b) if matches!(b.op, syn::BinOp::Sub(_)) => {
                match (self.ty(&b.left), self.ty(&b.right)) {
                    (Some(t), None) | (None, Some(t)) => t.difference(),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// `num_…()` is a total. Report the ones where `Span::get_…()` is not.
    fn check_total(&mut self, m: &syn::ExprMethodCall, recv: Option<Ty>) {
        if !m.args.is_empty() || !recv.is_none_or(Ty::is_duration) {
            return;
        }
        let name = m.method.to_string();
        let from = self.elapsed(&m.receiver);
        if total_differs(&name, from) {
            let d = total_example(&name, from);
            self.hit("num-units", m.method.span(), Some(d));
        }
    }

    fn zone_value(&self, e: &Expr) -> Ty {
        if let Expr::Path(p) = e {
            if let Some(full) = self.im.resolve(&p.path) {
                match full.last().map(String::as_str) {
                    Some("Utc") => return Ty::Utc,
                    Some("Local") => return Ty::Local,
                    _ => {}
                }
            }
        }
        Ty::Zoned
    }

    fn mark(&mut self, span: Span) {
        self.out.chrono_lines.insert(span.start().line);
    }

    fn hit(&mut self, id: &'static str, span: Span, detail: Option<String>) {
        let at = span.start();
        if !self.seen.insert((id, at.line, at.column)) {
            return;
        }
        if !id.starts_with("jiff-") {
            self.mark(span);
        }
        // `// dechrono: ok` on the line, or alone on the line above.
        let here = self.lines.get(at.line - 1).copied().unwrap_or("");
        let above = at
            .line
            .checked_sub(2)
            .and_then(|i| self.lines.get(i))
            .copied()
            .unwrap_or("");
        if here.contains("dechrono: ok")
            || (above.trim_start().starts_with("//") && above.contains("dechrono: ok"))
        {
            self.out.allowed += 1;
            return;
        }
        if self.in_test > 0 && !self.tests {
            self.out.in_tests += 1;
            return;
        }
        self.out.findings.push(Finding {
            rule: id,
            level: rule(id).level,
            file: self.file.name.clone(),
            line: at.line,
            column: at.column + 1,
            code: here.trim().to_string(),
            detail,
        });
    }

    /// A literal, or a constant that holds one.
    fn text_of(&self, e: &Expr) -> Option<String> {
        str_lit(e).or_else(|| match e {
            Expr::Path(p) => {
                let name = p.path.segments.last()?.ident.to_string();
                self.ix.texts.get(&name).cloned().flatten()
            }
            Expr::Reference(r) => self.text_of(&r.expr),
            _ => None,
        })
    }

    fn check_format(&mut self, kind: Kind, arg: &Expr) {
        let Some(f) = self.text_of(arg) else {
            if !matches!(arg, Expr::Lit(_)) {
                self.hit("format-dynamic", arg.span(), None);
            }
            return;
        };
        let respell = |k| {
            differ::suggest(k, &f)
                .map(|s| format!("; \"{s}\" prints what chrono printed"))
                .unwrap_or_default()
        };
        match differ::format(kind, &f) {
            Outcome::Differs(s) => {
                let d = format!(
                    "\"{f}\" of {}: chrono `{}`, jiff `{}`{}",
                    s.input,
                    show(&s.chrono),
                    show(&s.jiff),
                    respell(kind)
                );
                self.hit("format", arg.span(), Some(d));
            }
            Outcome::JiffRejects(s) => {
                let d = format!(
                    "\"{f}\" of {}: chrono `{}`, jiff `{}`{}",
                    s.input,
                    show(&s.chrono),
                    differ::lenient(&f),
                    respell(kind)
                );
                self.hit("format-unknown", arg.span(), Some(d));
            }
            _ => {}
        }
    }

    fn check_parse(&mut self, kind: Kind, arg: &Expr) {
        let Some(f) = self.text_of(arg) else {
            if !matches!(arg, Expr::Lit(_)) {
                self.hit("format-dynamic", arg.span(), None);
            }
            return;
        };
        let (id, s) = match differ::parse(kind, &f) {
            Outcome::Differs(s) => ("parse", s),
            Outcome::JiffRejects(s) => ("parse-rejected", s),
            _ => return,
        };
        let d = format!(
            "\"{}\" with \"{f}\": chrono `{}`, jiff `{}`",
            s.input,
            show(&s.chrono),
            show(&s.jiff)
        );
        self.hit(id, arg.span(), Some(d));
    }

    fn check_display(&mut self, e: &Expr, debug: bool) {
        let Some(t) = self.ty(e) else { return };
        let span = e.span();
        match t {
            Ty::Weekday if debug => self.hit("weekday-debug", span, None),
            t if t.is_duration() => self.hit("duration-display", span, None),
            // `{:?}` of these is the same text in both.
            Ty::Utc | Ty::DateTime | Ty::Date | Ty::Time if debug => {}
            Ty::Utc | Ty::Local | Ty::Fixed | Ty::Zoned | Ty::DateTime => {
                self.hit("display", span, None)
            }
            _ => {}
        }
    }

    /// `format!`, `println!`, `tracing::info!` and friends.
    fn format_macro(&mut self, mac: &syn::Macro) {
        let Some(args) = macro_args(&mac.tokens) else {
            return;
        };
        let Some(pos) = args.iter().position(|a| str_lit(&a.1).is_some()) else {
            for (_, e) in &args {
                self.visit_expr(e);
            }
            return;
        };
        let text = str_lit(&args[pos].1).unwrap();
        let rest = &args[pos + 1..];
        let mut next = 0;
        for (name, debug) in placeholders(&text) {
            let e: Option<Expr> = match name.as_str() {
                "" => {
                    next += 1;
                    rest.get(next - 1).map(|a| a.1.clone())
                }
                n if n.chars().all(|c| c.is_ascii_digit()) => n
                    .parse()
                    .ok()
                    .and_then(|i: usize| rest.get(i))
                    .map(|a| a.1.clone()),
                n => rest
                    .iter()
                    .find(|a| a.0.as_deref() == Some(n))
                    .map(|a| a.1.clone())
                    .or_else(|| {
                        let mut i = syn::parse_str::<syn::Ident>(n).ok()?;
                        i.set_span(args[pos].1.span());
                        Some(Expr::Path(syn::ExprPath {
                            attrs: vec![],
                            qself: None,
                            path: i.into(),
                        }))
                    }),
            };
            if let Some(e) = e {
                self.check_display(&e, debug);
            }
        }
        for (_, e) in &args {
            self.visit_expr(e);
        }
    }
}

trait TokenString {
    fn to_token_string(&self) -> String;
}

impl TokenString for Expr {
    fn to_token_string(&self) -> String {
        self.span().source_text().unwrap_or_default()
    }
}

/// Split macro input at top-level commas and parse each part as an expression.
/// `name = expr` keeps its name. Parts that are not expressions are dropped.
fn macro_args(ts: &TokenStream) -> Option<Vec<(Option<String>, Expr)>> {
    let mut parts: Vec<Vec<TokenTree>> = vec![vec![]];
    for t in ts.clone() {
        match &t {
            TokenTree::Punct(p) if p.as_char() == ',' || p.as_char() == ';' => parts.push(vec![]),
            _ => parts.last_mut()?.push(t),
        }
    }
    let mut out = vec![];
    for mut p in parts {
        let mut name = None;
        if let [TokenTree::Ident(i), TokenTree::Punct(eq), after, ..] = &p[..] {
            let joined = matches!(after, TokenTree::Punct(q) if "=>".contains(q.as_char()))
                && eq.spacing() == proc_macro2::Spacing::Joint;
            if eq.as_char() == '=' && !joined {
                name = Some(i.to_string());
                p.drain(..2);
            }
        }
        // tracing's `%value` and `?value` sigils.
        if matches!(p.first(), Some(TokenTree::Punct(q)) if "%?".contains(q.as_char())) {
            p.remove(0);
        }
        if let Ok(e) = syn::parse2::<Expr>(p.into_iter().collect()) {
            out.push((name, e));
        }
    }
    Some(out)
}

/// `(argument, is_debug)` for each `{…}` in a format string.
fn placeholders(s: &str) -> Vec<(String, bool)> {
    let mut out = vec![];
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '{' {
            continue;
        }
        if it.peek() == Some(&'{') {
            it.next();
            continue;
        }
        let body: String = it.by_ref().take_while(|c| *c != '}').collect();
        let (name, spec) = body.split_once(':').unwrap_or((&body, ""));
        out.push((name.trim().to_string(), spec.contains('?')));
    }
    out
}

fn has_serde_derive(attrs: &[syn::Attribute], which: &str) -> bool {
    attrs.iter().any(|a| {
        (a.path().is_ident("derive") || a.path().is_ident("cfg_attr"))
            && match &a.meta {
                syn::Meta::List(l) => l.tokens.to_string().contains(which),
                _ => false,
            }
    })
}

fn is_test(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().segments.last().is_some_and(|s| s.ident == "test")
            || (a.path().is_ident("cfg")
                && matches!(&a.meta, syn::Meta::List(l) if l.tokens.to_string() == "test"))
    })
}

impl<'a> Visit<'a> for Scanner<'_> {
    fn visit_item_use(&mut self, i: &'a syn::ItemUse) {
        if let syn::UseTree::Path(p) = &i.tree {
            if p.ident == "chrono" || p.ident == "chrono_tz" {
                self.mark(i.span());
            }
        }
    }

    fn visit_item_mod(&mut self, i: &'a syn::ItemMod) {
        let t = is_test(&i.attrs) as usize;
        self.in_test += t;
        visit::visit_item_mod(self, i);
        self.in_test -= t;
    }

    fn visit_path(&mut self, p: &'a syn::Path) {
        if self
            .im
            .resolve(p)
            .is_some_and(|f| f[0].starts_with("chrono"))
        {
            self.mark(p.span());
        }
        visit::visit_path(self, p);
    }

    fn visit_item_struct(&mut self, i: &'a syn::ItemStruct) {
        let ser = has_serde_derive(&i.attrs, "Serialize");
        let de = has_serde_derive(&i.attrs, "Deserialize");
        let is_pub = matches!(i.vis, syn::Visibility::Public(_)) && self.in_test == 0;
        for f in &i.fields {
            self.field(
                f,
                ser,
                de,
                is_pub && matches!(f.vis, syn::Visibility::Public(_)),
            );
        }
        visit::visit_item_struct(self, i);
    }

    fn visit_item_enum(&mut self, i: &'a syn::ItemEnum) {
        let ser = has_serde_derive(&i.attrs, "Serialize");
        let de = has_serde_derive(&i.attrs, "Deserialize");
        let is_pub = matches!(i.vis, syn::Visibility::Public(_)) && self.in_test == 0;
        for v in &i.variants {
            for f in &v.fields {
                self.field(f, ser, de, is_pub);
            }
        }
        visit::visit_item_enum(self, i);
    }

    fn visit_item_const(&mut self, i: &'a syn::ItemConst) {
        let t = ty_of_type(&i.ty, &self.im, self.ix);
        self.scope[0].insert(i.ident.to_string(), t);
        visit::visit_item_const(self, i);
    }

    fn visit_item_fn(&mut self, i: &'a syn::ItemFn) {
        let t = is_test(&i.attrs) as usize;
        self.in_test += t;
        self.function(&i.sig, &i.vis, Some(&i.block));
        self.in_test -= t;
    }

    fn visit_impl_item_fn(&mut self, i: &'a syn::ImplItemFn) {
        self.function(&i.sig, &i.vis, Some(&i.block));
    }

    fn visit_trait_item_fn(&mut self, i: &'a syn::TraitItemFn) {
        self.function(&i.sig, &syn::Visibility::Inherited, i.default.as_ref());
    }

    fn visit_block(&mut self, b: &'a syn::Block) {
        self.scope.push(HashMap::new());
        visit::visit_block(self, b);
        self.scope.pop();
    }

    fn visit_expr_closure(&mut self, c: &'a syn::ExprClosure) {
        self.scope.push(HashMap::new());
        for p in &c.inputs {
            self.bind_pat(p, None);
        }
        visit::visit_expr_closure(self, c);
        self.scope.pop();
    }

    fn visit_expr_for_loop(&mut self, l: &'a syn::ExprForLoop) {
        self.visit_expr(&l.expr);
        self.scope.push(HashMap::new());
        self.bind_pat(&l.pat, None);
        self.visit_block(&l.body);
        self.scope.pop();
    }

    fn visit_expr_let(&mut self, l: &'a syn::ExprLet) {
        visit::visit_expr_let(self, l);
        let t = self.ty(&l.expr);
        self.bind_pat(&l.pat, t);
    }

    fn visit_expr_match(&mut self, m: &'a syn::ExprMatch) {
        self.visit_expr(&m.expr);
        let t = self.ty(&m.expr);
        for arm in &m.arms {
            self.scope.push(HashMap::new());
            self.bind_pat(&arm.pat, t);
            if let Some((_, g)) = &arm.guard {
                self.visit_expr(g);
            }
            self.visit_expr(&arm.body);
            self.scope.pop();
        }
    }

    fn visit_local(&mut self, l: &'a syn::Local) {
        visit::visit_local(self, l);
        let t = l.init.as_ref().and_then(|i| self.ty(&i.expr));
        // `let d: NaiveDate = s.parse()?`
        if let Pat::Type(p) = &l.pat {
            let want = ty_of_type(&p.ty, &self.im, self.ix);
            if let (Some(w), Some(i)) = (want, &l.init) {
                self.check_fromstr(w, &i.expr);
            }
        }
        self.bind_pat(&l.pat, t);
    }

    fn visit_macro(&mut self, m: &'a syn::Macro) {
        self.format_macro(m);
    }

    fn visit_expr_binary(&mut self, b: &'a syn::ExprBinary) {
        visit::visit_expr_binary(self, b);
        if matches!(
            b.op,
            syn::BinOp::Add(_)
                | syn::BinOp::Sub(_)
                | syn::BinOp::AddAssign(_)
                | syn::BinOp::SubAssign(_)
        ) {
            if let Some(l) = self.ty(&b.left) {
                self.check_days(l, &b.right);
            }
        }
    }

    fn visit_expr_path(&mut self, p: &'a syn::ExprPath) {
        if let Some(full) = self.im.resolve(&p.path) {
            let last = full.last().map(String::as_str);
            if full[0] == "chrono"
                && matches!(
                    last,
                    Some("MIN_UTC" | "MAX_UTC" | "MIN_DATETIME" | "MAX_DATETIME" | "MIN" | "MAX")
                )
                && full
                    .iter()
                    .any(|s| matches!(s.as_str(), "DateTime" | "NaiveDate" | "NaiveDateTime"))
            {
                self.hit("min-max", p.span(), None);
            }
        }
        visit::visit_expr_path(self, p);
    }

    fn visit_expr_call(&mut self, c: &'a syn::ExprCall) {
        if let Expr::Path(p) = &*c.func {
            if let Some(full) = self.im.resolve(&p.path) {
                let f = full.last().unwrap().as_str();
                let owner = full.get(full.len().wrapping_sub(2)).map(String::as_str);
                if full[0] == "chrono" && matches!(f, "parse_from_str" | "parse_and_remainder") {
                    let kind = match owner {
                        Some("DateTime") => Some(Kind::Offset),
                        Some(o) => chrono_type(o).and_then(Ty::kind),
                        None => None,
                    };
                    if let (Some(k), Some(a)) = (kind, c.args.iter().nth(1)) {
                        self.check_parse(k, a);
                    }
                }
                if full[0] == "chrono" && f == "parse_from_rfc3339" {
                    self.hit("rfc3339-parse", c.func.span(), None);
                }
                if full[0] == "chrono"
                    && matches!(
                        f,
                        "from_timestamp"
                            | "from_timestamp_secs"
                            | "from_timestamp_millis"
                            | "from_timestamp_micros"
                    )
                    && !matches!(c.args.first(), Some(Expr::Lit(_)) | None)
                {
                    self.hit("epoch-range", c.func.span(), None);
                }
                if full[0] == "jiff" && matches!(f, "strptime" | "format" | "parse") {
                    if let Some(s) = c.args.first().and_then(|a| self.text_of(a)) {
                        self.check_jiff_format(&s, c.args[0].span());
                    }
                }
            }
        }
        visit::visit_expr_call(self, c);
    }

    fn visit_expr_method_call(&mut self, m: &'a syn::ExprMethodCall) {
        self.method(m);
        visit::visit_expr_method_call(self, m);
    }
}

impl Scanner<'_> {
    fn field(&mut self, f: &syn::Field, ser: bool, de: bool, public: bool) {
        let with_chrono = f.attrs.iter().any(|a| {
            a.path().is_ident("serde")
                && matches!(&a.meta, syn::Meta::List(l) if l.tokens.to_string().contains("chrono :: serde")
                    || l.tokens.to_string().contains("chrono::serde"))
        });
        // Any other `with = …` or skip decides the text itself.
        let custom = f.attrs.iter().any(|a| {
            (a.path().is_ident("serde") || a.path().is_ident("serde_as"))
                && matches!(&a.meta, syn::Meta::List(l) if {
                    let t = l.tokens.to_string();
                    t.contains("with") || t.contains("as =") || t.trim() == "skip"
                })
        });
        if with_chrono {
            self.hit("serde-with", f.ty.span(), None);
        }
        // Look inside `Option<…>`, `Vec<…>` and maps for this one.
        let Some(t) = find_chrono_type(&f.ty, &self.im, self.ix) else {
            return;
        };
        let span = f.ty.span();
        if !custom && !with_chrono {
            if ser && (t.is_datetime_tz() || matches!(t, Ty::DateTime | Ty::Time)) {
                let d = match t {
                    Ty::Utc => {
                        r#"chrono "2024-03-10T06:07:08.100Z", Timestamp "2024-03-10T06:07:08.1Z""#
                    }
                    Ty::DateTime => {
                        r#"chrono "2024-03-10T06:07:08.100", civil::DateTime "2024-03-10T06:07:08.1""#
                    }
                    Ty::Time => r#"chrono "06:07:08.100", civil::Time "06:07:08.1""#,
                    _ => {
                        r#"chrono "2024-03-10T14:07:08+08:00", ZonedDateTime "2024-03-10T14:07:08+08:00[+08:00]""#
                    }
                };
                self.hit("serde-output", span, Some(d.to_string()));
            }
            if de && matches!(t, Ty::DateTime | Ty::Date | Ty::Time) {
                self.hit("serde-input", span, None);
            }
        }
        if public {
            self.hit("public-api", span, None);
        }
    }

    fn function(
        &mut self,
        sig: &syn::Signature,
        vis: &syn::Visibility,
        block: Option<&syn::Block>,
    ) {
        self.scope.push(HashMap::new());
        let public = matches!(vis, syn::Visibility::Public(_)) && self.in_test == 0;
        for i in &sig.inputs {
            if let syn::FnArg::Typed(t) = i {
                let ty = ty_of_type(&t.ty, &self.im, self.ix);
                self.bind_pat(&t.pat, ty);
                if public && find_chrono_type(&t.ty, &self.im, self.ix).is_some() {
                    self.hit("public-api", t.ty.span(), None);
                }
                self.visit_type(&t.ty);
            }
        }
        if let syn::ReturnType::Type(_, t) = &sig.output {
            if public && find_chrono_type(t, &self.im, self.ix).is_some() {
                self.hit("public-api", t.span(), None);
            }
            self.visit_type(t);
        }
        if let Some(b) = block {
            self.visit_block(b);
        }
        self.scope.pop();
    }

    fn check_fromstr(&mut self, want: Ty, e: &Expr) {
        let mut e = e;
        loop {
            match e {
                Expr::Try(t) => e = &t.expr,
                Expr::MethodCall(m) if m.method == "parse" && m.args.is_empty() => break,
                Expr::MethodCall(m) if TRANSPARENT.contains(&m.method.to_string().as_str()) => {
                    e = &m.receiver
                }
                _ => return,
            }
        }
        if want.is_chrono() && want != Ty::Duration && want != Ty::Weekday {
            self.hit("fromstr", e.span(), Some(fromstr_example(want)));
        }
    }

    /// `x + Duration::days(n)` where x is an instant.
    fn check_days(&mut self, left: Ty, right: &Expr) {
        let mut r = right;
        while let Expr::Reference(x) = r {
            r = &x.expr;
        }
        if let Expr::Call(c) = r {
            if let Expr::Path(p) = &*c.func {
                if let Some(full) = self.im.resolve(&p.path) {
                    let f = full.last().unwrap().as_str();
                    let dur = full.iter().any(|s| s == "Duration" || s == "TimeDelta");
                    if full[0] == "chrono"
                        && dur
                        && matches!(f, "days" | "weeks" | "try_days" | "try_weeks")
                    {
                        match left {
                            Ty::Utc => self.hit("timestamp-days", right.span(), None),
                            Ty::Local | Ty::Zoned => self.hit("zoned-days", right.span(), None),
                            _ => {}
                        }
                    }
                }
            }
        }
        if left == Ty::JTimestamp {
            if let Some(unit) = span_unit(r) {
                self.hit(
                    "jiff-timestamp-days",
                    right.span(),
                    Some(format!("the unit is {unit}")),
                );
            }
        }
    }

    /// `timestamp.until((Unit::Day, x))` always returns an error.
    fn check_until_unit(&mut self, t: &syn::ExprTuple) {
        let Some(Expr::Path(p)) = t.elems.first() else {
            return;
        };
        let Some(full) = self.im.resolve(&p.path) else {
            return;
        };
        if let [.., owner, unit] = &full[..] {
            if full[0] == "jiff"
                && owner == "Unit"
                && matches!(unit.as_str(), "Day" | "Week" | "Month" | "Year")
            {
                self.hit("jiff-until-unit", p.span(), None);
            }
        }
    }

    fn check_jiff_format(&mut self, f: &str, span: Span) {
        let bad = [Kind::Offset, Kind::DateTime].iter().all(|k| {
            matches!(
                differ::format(*k, f),
                Outcome::JiffRejects(_) | Outcome::BothReject
            )
        });
        if bad {
            let e = jiff::fmt::strtime::format(f, &jiff::ZonedDateTime::default());
            let e = e.err().map(|e| e.to_string()).unwrap_or_default();
            self.hit("jiff-format", span, Some(format!("\"{f}\": {e}")));
        }
    }

    fn method(&mut self, m: &syn::ExprMethodCall) {
        let name = m.method.to_string();
        let span = m.method.span();
        let recv = self.ty(&m.receiver);
        if self.has_chrono {
            match name.as_str() {
                "format" if m.args.len() == 1 => {
                    if let Some(k) = recv.and_then(Ty::kind) {
                        self.check_format(k, &m.args[0]);
                    } else if recv.is_none()
                        && self.text_of(&m.args[0]).is_some_and(|s| s.contains('%'))
                    {
                        // The receiver is unknown, but a strftime string gives it away.
                        self.check_format(Kind::Offset, &m.args[0]);
                    }
                }
                "datetime_from_str" => {
                    if let Some(a) = m.args.iter().nth(1) {
                        self.check_parse(Kind::DateTime, a);
                    }
                }
                "to_rfc3339" if recv.is_some() || self.direct => self.hit("rfc3339", span, None),
                "to_string" if recv.is_some_and(Ty::is_chrono) => {
                    self.check_display(&m.receiver, false)
                }
                n if n.starts_with("num_") => self.check_total(m, recv),
                "timestamp"
                | "timestamp_millis"
                | "timestamp_micros"
                | "timestamp_subsec_millis"
                | "timestamp_subsec_micros"
                | "timestamp_subsec_nanos"
                    if recv.is_some_and(Ty::is_datetime_tz) =>
                {
                    self.hit("before-1970", span, None)
                }
                "with_ymd_and_hms" | "from_local_datetime" | "and_local_timezone" => {
                    let z = if name == "and_local_timezone" {
                        self.tz_arg(m)
                    } else {
                        self.zone_value(&m.receiver)
                    };
                    // UTC has no gaps.
                    if z != Ty::Utc {
                        self.hit("local-gap", span, None);
                    }
                }
                "checked_add_signed" | "checked_sub_signed" => {
                    if let (Some(t), Some(a)) = (recv, m.args.first()) {
                        self.check_days(t, a);
                    }
                }
                "parse" => {
                    if let Some(t) = &m.turbofish {
                        if let Some(syn::GenericArgument::Type(t)) = t.args.first() {
                            if let Some(t) = ty_of_type(t, &self.im, self.ix) {
                                if t.is_chrono() && t != Ty::Duration && t != Ty::Weekday {
                                    self.hit("fromstr", span, Some(fromstr_example(t)));
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        if self.has_jiff {
            match name.as_str() {
                "strftime" if m.args.len() == 1 => {
                    if let Some(f) = self.text_of(&m.args[0]) {
                        self.check_jiff_format(&f, m.args[0].span());
                    }
                }
                // Units above the largest one that the difference fills are always 0.
                n if n.starts_with("get_") && m.args.is_empty() => {
                    const UNITS: &[&str] = &[
                        "get_minutes",
                        "get_hours",
                        "get_days",
                        "get_weeks",
                        "get_months",
                        "get_years",
                    ];
                    let (from, what) = match recv {
                        Some(Ty::JSpanSeconds) => (0, "timestamps fills seconds"),
                        Some(Ty::JSpanHours) => (2, "zoned datetimes fills hours"),
                        Some(Ty::JSpanDays) => (3, "civil values fills days"),
                        _ => return,
                    };
                    if UNITS[from..].contains(&n) {
                        let d = format!(
                            "a difference of {what} and nothing larger, so {n}() is always 0"
                        );
                        self.hit("jiff-span-get", span, Some(d));
                    }
                }
                "until" | "since" if recv == Some(Ty::JTimestamp) => {
                    if let Some(Expr::Tuple(t)) = m.args.first() {
                        self.check_until_unit(t);
                    }
                }
                "checked_add" | "checked_sub" | "saturating_add" | "saturating_sub"
                    if recv == Some(Ty::JTimestamp) =>
                {
                    if let Some(a) = m.args.first() {
                        self.check_days(Ty::JTimestamp, a);
                    }
                }
                _ => {}
            }
        }
    }
}

/// Is `num_…()` on a difference like this another number than `Span::get_…()`?
/// `None` is a duration that could not be followed to a subtraction.
fn total_differs(method: &str, from: Option<Ty>) -> bool {
    match method {
        "num_weeks" | "num_minutes" => true,
        "num_days" => from != Some(Ty::ElapsedDays),
        "num_hours" => from != Some(Ty::ElapsedTime),
        // Not for UTC times or durations that somebody constructed: their
        // rewrite is a SignedDuration, which has no `get_…()` to get wrong.
        "num_seconds" | "num_milliseconds" | "num_microseconds" | "num_nanoseconds" => {
            matches!(
                from,
                Some(Ty::ElapsedZoned | Ty::ElapsedTime | Ty::ElapsedDays)
            )
        }
        _ => false,
    }
}

/// One difference, read with this method and with its look-alikes in jiff.
fn total_example(method: &str, from: Option<Ty>) -> String {
    use jiff::{tz::TimeZone, Timestamp};
    let (a, b) = ("2024-01-01T00:00:00Z", "2024-01-11T00:05:07.500250125Z");
    let c = {
        let t = |s: &str| s.parse::<chrono::DateTime<chrono::Utc>>().unwrap();
        t(b) - t(a)
    };
    let t = |s: &str| s.parse::<Timestamp>().unwrap();
    let (a, b) = (t(a), t(b));
    let (za, zb) = (
        a.to_zoned_datetime(TimeZone::UTC),
        b.to_zoned_datetime(TimeZone::UTC),
    );
    let (ca, cb) = (za.datetime(), zb.datetime());
    let (span, total) = match from {
        // Zoned hours are a total. They are only wrong as Timestamps.
        Some(Ty::ElapsedZoned) if method != "num_hours" => (za.until(&zb), za.duration_until(&zb)),
        // Times fill the same units as zoned values.
        Some(Ty::ElapsedTime) => (za.until(&zb), za.duration_until(&zb)),
        Some(Ty::ElapsedDays) => (ca.until(cb), ca.duration_until(cb)),
        _ => (a.until(b), b - a),
    };
    let span = span.unwrap();
    let (chrono, jiff, instead, same): (i64, i64, _, i128) = match method {
        "num_weeks" => (
            c.num_weeks(),
            span.get_weeks().into(),
            "as_hours() / 168",
            (total.as_hours() / 168).into(),
        ),
        "num_days" => (
            c.num_days(),
            span.get_days().into(),
            "as_hours() / 24",
            (total.as_hours() / 24).into(),
        ),
        "num_hours" => (
            c.num_hours(),
            span.get_hours().into(),
            "as_hours()",
            total.as_hours().into(),
        ),
        "num_minutes" => (
            c.num_minutes(),
            span.get_minutes(),
            "as_mins()",
            total.as_mins().into(),
        ),
        "num_seconds" => (
            c.num_seconds(),
            span.get_seconds(),
            "as_secs()",
            total.as_secs().into(),
        ),
        "num_milliseconds" => (
            c.num_milliseconds(),
            span.get_milliseconds(),
            "as_millis()",
            total.as_millis(),
        ),
        "num_microseconds" => (
            c.num_microseconds().unwrap(),
            span.get_microseconds(),
            "as_micros()",
            total.as_micros(),
        ),
        _ => (
            c.num_nanoseconds().unwrap(),
            span.get_nanoseconds(),
            "as_nanos()",
            total.as_nanos(),
        ),
    };
    let get = method.replace("num_", "get_");
    format!(
        "over 10 days, 5 minutes and 7.500250125 seconds: chrono {method}() `{chrono}`, jiff until(…)?.{get}() `{jiff}`; duration_until(…).{instead} `{same}`"
    )
}

/// One text that this type reads differently, run through both libraries now.
fn fromstr_example(t: Ty) -> String {
    use jiff::civil;
    fn r<T: ToString, E: std::fmt::Display>(x: Result<T, E>) -> String {
        show(&x.map(|v| v.to_string()).map_err(|e| e.to_string()))
    }
    let (s, a, b) = match t {
        Ty::Date => {
            let s = "2024-3-1";
            (
                s,
                r(s.parse::<chrono::NaiveDate>()),
                r(s.parse::<civil::Date>()),
            )
        }
        Ty::DateTime => {
            let s = "2024-03-01T01:02:03+08:00";
            (
                s,
                r(s.parse::<chrono::NaiveDateTime>()),
                r(s.parse::<civil::DateTime>()),
            )
        }
        Ty::Time => {
            let s = "9:30";
            (
                s,
                r(s.parse::<chrono::NaiveTime>()),
                r(s.parse::<civil::Time>()),
            )
        }
        _ => {
            let s = "2024-03-01 01:02:03 UTC";
            (
                s,
                r(s.parse::<chrono::DateTime<chrono::Utc>>()),
                r(s.parse::<jiff::Timestamp>()),
            )
        }
    };
    format!("\"{s}\": chrono `{a}`, jiff `{b}`")
}

/// `1.day()`, `n.weeks()`, `Span::new().days(3)`.
fn span_unit(e: &Expr) -> Option<&'static str> {
    let Expr::MethodCall(m) = e else { return None };
    let n = m.method.to_string();
    let unit = match n.as_str() {
        "day" | "days" => "days",
        "week" | "weeks" => "weeks",
        "month" | "months" => "months",
        "year" | "years" => "years",
        _ => return span_unit(&m.receiver),
    };
    Some(unit)
}

/// The first chrono type anywhere inside a type.
fn find_chrono_type(t: &Type, im: &Imports, ix: &Index) -> Option<Ty> {
    struct V<'x>(&'x Imports, &'x Index, Option<Ty>);
    impl<'a> Visit<'a> for V<'_> {
        fn visit_type(&mut self, t: &'a Type) {
            if self.2.is_none() {
                self.2 = ty_of_type(t, self.0, self.1).filter(|t| t.is_chrono());
                visit::visit_type(self, t);
            }
        }
    }
    let mut v = V(im, ix, None);
    v.visit_type(t);
    v.2
}

/// Count findings per rule, worst level first.
pub fn by_rule(f: &[Finding]) -> BTreeMap<(Level, &'static str), Vec<&Finding>> {
    let mut m: BTreeMap<_, Vec<&Finding>> = BTreeMap::new();
    for x in f {
        m.entry((x.level, x.rule)).or_default().push(x);
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOTALS: &[&str] = &[
        "num_weeks",
        "num_days",
        "num_hours",
        "num_minutes",
        "num_seconds",
        "num_milliseconds",
        "num_microseconds",
        "num_nanoseconds",
    ];

    /// chrono's total, jiff's `get_…()`, and what the advice gives.
    fn numbers(m: &str, from: Option<Ty>) -> [String; 3] {
        let text = total_example(m, from);
        let v: Vec<_> = text.split('`').skip(1).step_by(2).collect();
        [v[0].into(), v[1].into(), v[2].into()]
    }

    #[test]
    fn the_advice_for_totals_gives_what_chrono_gave() {
        for from in [
            None,
            Some(Ty::ElapsedZoned),
            Some(Ty::ElapsedTime),
            Some(Ty::ElapsedDays),
        ] {
            for m in TOTALS {
                let [chrono, _, advice] = numbers(m, from);
                assert_eq!(chrono, advice, "{m} {from:?}");
            }
        }
    }

    /// Where `-` gives a Span, a total is reported if and only if jiff's
    /// getter really gives another number.
    #[test]
    fn totals_are_reported_exactly_where_the_getter_is_wrong() {
        for from in [
            Some(Ty::ElapsedZoned),
            Some(Ty::ElapsedTime),
            Some(Ty::ElapsedDays),
        ] {
            for m in TOTALS {
                let [chrono, get, _] = numbers(m, from);
                assert_eq!(total_differs(m, from), chrono != get, "{m} {from:?}");
            }
        }
        for from in [None, Some(Ty::ElapsedUtc)] {
            for m in TOTALS.iter().filter(|m| total_differs(m, from)) {
                let [chrono, get, _] = numbers(m, from);
                assert_ne!(chrono, get, "{m} {from:?}");
            }
        }
    }
}
