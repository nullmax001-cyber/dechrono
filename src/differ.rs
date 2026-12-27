//! Runs a format string through chrono and jiff and compares what comes out.
//! Nothing in here is a lookup table of known differences: it calls both libraries.

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use jiff::{civil, fmt::strtime, Timestamp, ZonedDateTime};
use std::fmt::Write;

/// What kind of value the format string is applied to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `DateTime<Utc>` / `Timestamp`
    Utc,
    /// `DateTime<FixedOffset | Local>` / `ZonedDateTime`
    Offset,
    /// `NaiveDateTime` / `civil::DateTime`
    DateTime,
    /// `NaiveDate` / `civil::Date`
    Date,
    /// `NaiveTime` / `civil::Time`
    Time,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sample {
    pub input: String,
    pub chrono: Result<String, String>,
    pub jiff: Result<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Same,
    /// Both libraries produce something, and it is not the same thing.
    Differs(Sample),
    /// chrono works, jiff returns an error.
    JiffRejects(Sample),
    /// chrono returns an error, jiff works.
    ChronoRejects(Sample),
    /// Neither accepts the format string.
    BothReject,
}

/// Instants picked so that padding, fractions, 12-hour clocks, two-digit years
/// and offsets with minutes all show up at least once.
const GRID: &[&str] = &[
    "2024-03-10T14:07:08.007+08:00",
    "2024-03-05T04:07:08+00:00",
    "2024-11-30T00:00:00+00:00",
    "2023-12-31T12:30:59.5-05:00",
    "2025-01-01T23:59:01.000123+05:30",
    "1999-07-04T09:08:07.123456789+00:00",
    "1969-07-20T20:17:40+00:00",
    "2069-06-07T01:02:03.000000040-03:00",
];

fn grid() -> impl Iterator<Item = DateTime<FixedOffset>> {
    GRID.iter()
        .map(|s| DateTime::parse_from_rfc3339(s).expect("grid entries are valid"))
}

fn civil_dt(c: NaiveDateTime) -> civil::DateTime {
    use chrono::{Datelike, Timelike};
    civil::datetime(
        c.year() as i16,
        c.month() as i8,
        c.day() as i8,
        c.hour() as i8,
        c.minute() as i8,
        c.second() as i8,
        c.nanosecond() as i32,
    )
}

pub fn to_jiff(c: DateTime<FixedOffset>) -> ZonedDateTime {
    let ts = Timestamp::from_nanosecond(c.timestamp_nanos_opt().unwrap() as i128).unwrap();
    let offset = jiff::tz::Offset::from_seconds(c.offset().local_minus_utc()).unwrap();
    ts.to_zoned_datetime(jiff::tz::TimeZone::fixed(offset))
}

fn chrono_write(d: impl std::fmt::Display) -> Result<String, String> {
    let mut s = String::new();
    write!(s, "{d}")
        .map(|_| s)
        .map_err(|_| "formatting error (`to_string()` panics)".into())
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub fn format_one(
    kind: Kind,
    c: DateTime<FixedOffset>,
    fmt: &str,
) -> (Result<String, String>, Result<String, String>) {
    let z = to_jiff(c);
    match kind {
        Kind::Utc => (
            chrono_write(c.with_timezone(&Utc).format(fmt)),
            strtime::format(fmt, z.timestamp()).map_err(err),
        ),
        Kind::Offset => (
            chrono_write(c.format(fmt)),
            strtime::format(fmt, &z).map_err(err),
        ),
        Kind::DateTime => {
            let n = c.naive_local();
            (
                chrono_write(n.format(fmt)),
                strtime::format(fmt, civil_dt(n)).map_err(err),
            )
        }
        Kind::Date => {
            let n = c.naive_local();
            (
                chrono_write(n.date().format(fmt)),
                strtime::format(fmt, civil_dt(n).date()).map_err(err),
            )
        }
        Kind::Time => {
            let n = c.naive_local();
            (
                chrono_write(n.time().format(fmt)),
                strtime::format(fmt, civil_dt(n).time()).map_err(err),
            )
        }
    }
}

/// What `strftime(fmt).to_string()` prints. Unlike `strtime::format`, it does
/// not fail on a specifier that jiff does not know.
pub fn lenient(fmt: &str) -> String {
    to_jiff(grid().next().unwrap()).strftime(fmt).to_string()
}

fn classify(samples: impl Iterator<Item = Sample>) -> Outcome {
    let mut any_ok = false;
    let mut rejects = None;
    let mut looser = None;
    for s in samples {
        match (&s.chrono, &s.jiff) {
            (Ok(a), Ok(b)) if a == b => any_ok = true,
            // A changed value outranks everything else, because nobody sees it.
            (Ok(_), Ok(_)) => return Outcome::Differs(s),
            (Ok(_), Err(_)) => rejects = rejects.or(Some(s)),
            (Err(_), Ok(_)) => looser = looser.or(Some(s)),
            (Err(_), Err(_)) => {}
        }
    }
    match (rejects, looser, any_ok) {
        (Some(s), _, _) => Outcome::JiffRejects(s),
        (_, Some(s), _) => Outcome::ChronoRejects(s),
        (_, _, true) => Outcome::Same,
        _ => Outcome::BothReject,
    }
}

/// Compare formatting with `fmt` over the whole grid.
pub fn format(kind: Kind, fmt: &str) -> Outcome {
    classify(grid().map(|c| {
        let (chrono, jiff) = format_one(kind, c, fmt);
        let input = match kind {
            Kind::Utc => c
                .with_timezone(&Utc)
                .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true),
            Kind::Offset => c.to_rfc3339(),
            Kind::DateTime => format!("{:?}", c.naive_local()),
            Kind::Date => format!("{:?}", c.naive_local().date()),
            Kind::Time => format!("{:?}", c.naive_local().time()),
        };
        Sample {
            input,
            chrono,
            jiff,
        }
    }))
}

/// Specifiers that mean something else in jiff, and a spelling that jiff
/// prints the way chrono did. A suggestion is only made after it was checked.
const RESPELL: &[(&str, &str)] = &[
    ("%c", "%a %b %e %H:%M:%S %Y"),
    ("%x", "%m/%d/%y"),
    ("%r", "%I:%M:%S %p"),
    ("%v", "%e-%b-%Y"),
    ("%+", "%Y-%m-%dT%H:%M:%S%.f%:z"),
    ("%f", "%9f"),
];

/// A format string for jiff that reproduces chrono's output on the whole grid.
pub fn suggest(kind: Kind, fmt: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = fmt;
    'outer: while let Some(ch) = rest.chars().next() {
        if ch == '%' {
            for (from, to) in RESPELL {
                if let Some(tail) = rest.strip_prefix(from) {
                    out.push_str(to);
                    rest = tail;
                    continue 'outer;
                }
            }
            // Copy the `%` and the character after it, so `%%c` stays literal.
            let two: String = rest.chars().take(2).collect();
            rest = &rest[two.len()..];
            out.push_str(&two);
            continue;
        }
        out.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    if out == fmt {
        return None;
    }
    grid()
        .all(|c| {
            let (want, _) = format_one(kind, c, fmt);
            let (_, got) = format_one(kind, c, &out);
            want.is_ok() && want == got
        })
        .then_some(out)
}

fn show_ndt(n: NaiveDateTime) -> String {
    // Same spelling as jiff's, so that equal values compare equal.
    civil_dt(n).to_string()
}

/// chrono can hold second 60 and jiff clamps it, so say so instead of hiding it.
fn show_leap(n: NaiveDateTime) -> String {
    use chrono::Timelike;
    if n.nanosecond() >= 1_000_000_000 {
        return format!("{n:?}");
    }
    show_ndt(n)
}

pub fn parse_one(
    kind: Kind,
    fmt: &str,
    s: &str,
) -> (Result<String, String>, Result<String, String>) {
    match kind {
        Kind::Utc | Kind::Offset => (
            DateTime::parse_from_str(s, fmt)
                .map(|d| show_leap(d.naive_utc()) + "Z")
                .map_err(err),
            Timestamp::strptime(fmt, s)
                .map(|t| t.to_string())
                .map_err(err),
        ),
        Kind::DateTime => (
            NaiveDateTime::parse_from_str(s, fmt)
                .map(show_leap)
                .map_err(err),
            civil::DateTime::strptime(fmt, s)
                .map(|t| t.to_string())
                .map_err(err),
        ),
        Kind::Date => (
            NaiveDate::parse_from_str(s, fmt)
                .map(|d| show_ndt(d.and_time(NaiveTime::MIN))[..10].to_string())
                .map_err(err),
            civil::Date::strptime(fmt, s)
                .map(|t| t.to_string())
                .map_err(err),
        ),
        Kind::Time => (
            NaiveTime::parse_from_str(s, fmt)
                .map(|t| {
                    let d = NaiveDate::from_ymd_opt(2000, 1, 1).unwrap();
                    show_leap(d.and_time(t))[11..].to_string()
                })
                .map_err(err),
            civil::Time::strptime(fmt, s)
                .map(|t| t.to_string())
                .map_err(err),
        ),
    }
}

/// Compare parsing. The inputs are what chrono itself prints for `fmt`, plus
/// the spellings of an offset that real data mixes.
pub fn parse(kind: Kind, fmt: &str) -> Outcome {
    let mut inputs: Vec<String> = Vec::new();
    let mut push = |s: String| {
        if !inputs.contains(&s) {
            inputs.push(s)
        }
    };
    for c in grid() {
        let (printed, _) = format_one(
            if kind == Kind::Utc {
                Kind::Offset
            } else {
                kind
            },
            c,
            fmt,
        );
        let Ok(s) = printed else { continue };
        if fmt.ends_with("%z") || fmt.ends_with("%:z") || fmt.ends_with("%#z") {
            let cut = s.rfind(['+', '-']).unwrap_or(s.len());
            for z in ["%z", "%:z"] {
                push(format!("{}{}", &s[..cut], c.format(z)));
            }
        }
        // `%f` counts nanoseconds in chrono and is a fraction in jiff, so the
        // short forms that real data has are what tells them apart.
        if fmt.contains(".%f") {
            if let Some(dot) = s.rfind('.') {
                let digits = s[dot + 1..]
                    .chars()
                    .take_while(char::is_ascii_digit)
                    .count();
                push(format!("{}5{}", &s[..=dot], &s[dot + 1 + digits..]));
            }
        }
        push(s);
    }
    if fmt.contains("%#z") {
        if let Some(c) = grid().next() {
            push(chrono_write(c.format(&fmt.replace("%#z", "%:z"))).unwrap_or_default());
        }
    }
    classify(inputs.into_iter().map(|input| {
        let (chrono, jiff) = parse_one(kind, fmt, &input);
        Sample {
            input,
            chrono,
            jiff,
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_date_is_the_same() {
        for k in [Kind::Utc, Kind::Offset, Kind::DateTime, Kind::Date] {
            assert_eq!(format(k, "%Y-%m-%d"), Outcome::Same, "{k:?}");
        }
        assert_eq!(parse(Kind::Date, "%Y-%m-%d"), Outcome::Same);
        assert_eq!(parse(Kind::DateTime, "%Y-%m-%d %H:%M:%S"), Outcome::Same);
        assert_eq!(parse(Kind::Time, "%H:%M"), Outcome::Same);
    }

    #[test]
    fn bare_f_changes_value_when_parsing() {
        let Outcome::Differs(s) = parse(Kind::DateTime, "%Y-%m-%d %H:%M:%S.%f") else {
            panic!("expected a changed value")
        };
        assert_ne!(s.chrono, s.jiff);
    }

    #[test]
    fn locale_formats_differ_and_have_a_respelling() {
        for f in ["%c", "%x", "%r", "%f"] {
            assert!(matches!(format(Kind::Utc, f), Outcome::Differs(_)), "{f}");
            let s = suggest(Kind::Utc, f).unwrap_or_else(|| panic!("no respelling for {f}"));
            for c in grid() {
                assert_eq!(
                    format_one(Kind::Utc, c, f).0,
                    format_one(Kind::Utc, c, &s).1
                );
            }
        }
    }

    #[test]
    fn plus_is_rejected_and_not_given_a_wrong_respelling() {
        assert!(matches!(format(Kind::Utc, "%+"), Outcome::JiffRejects(_)));
        // `%.f` prints 1 digit in jiff where chrono prints 3, so no suggestion.
        assert_eq!(suggest(Kind::Utc, "%+"), None);
    }

    #[test]
    fn literal_percent_is_not_respelled() {
        assert_eq!(suggest(Kind::Utc, "%%c"), None);
        assert_eq!(suggest(Kind::Utc, "%%%x").as_deref(), Some("%%%m/%d/%y"));
    }

    #[test]
    fn two_digit_years_pivot_differently() {
        assert!(matches!(parse(Kind::Date, "%d/%m/%y"), Outcome::Differs(_)));
    }

    #[test]
    fn offset_with_colon_is_rejected_by_z() {
        assert!(matches!(
            parse(Kind::Offset, "%Y-%m-%dT%H:%M:%S%z"),
            Outcome::JiffRejects(_)
        ));
    }

    #[test]
    fn nonsense_is_rejected_by_both() {
        assert_eq!(format(Kind::Utc, "%"), Outcome::BothReject);
        // A time has no year in either library.
        assert_eq!(format(Kind::Time, "%Y"), Outcome::BothReject);
    }
}
