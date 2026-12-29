//! Every rule carries a proof: code that runs chrono and jiff side by side.
//! `dechrono explain RULE` executes it, and a test fails if the two sides of a
//! `Silent` rule ever start to agree.

use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, TimeZone, Utc};
use jiff::{civil, SignedDuration, Timestamp, ToSpan, ZonedDateTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// The obvious rewrite compiles and gives a different result.
    Silent,
    /// The obvious rewrite compiles and can return an error or panic.
    Runtime,
    /// There is no one-to-one replacement. Somebody has to choose.
    Decision,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Silent => "silent",
            Level::Runtime => "runtime",
            Level::Decision => "decision",
        }
    }
}

pub struct Rule {
    pub id: &'static str,
    pub level: Level,
    pub title: &'static str,
    pub fix: &'static str,
    /// (label, output) for chrono, then for jiff.
    pub proof: fn() -> [(&'static str, String); 2],
}

fn try_run(f: impl FnOnce() -> String + std::panic::UnwindSafe) -> String {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let r = std::panic::catch_unwind(f);
    std::panic::set_hook(hook);
    r.unwrap_or_else(|p| {
        let msg = p
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default();
        format!("panics: {msg}")
    })
}

fn res<T: std::fmt::Display, E: std::fmt::Display>(r: Result<T, E>) -> String {
    match r {
        Ok(v) => v.to_string(),
        Err(e) => format!("error: {e}"),
    }
}

fn json<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap()
}

fn cu(s: &str) -> DateTime<Utc> {
    s.parse().unwrap()
}

fn ju(s: &str) -> Timestamp {
    s.parse().unwrap()
}

pub const RULES: &[Rule] = &[
    Rule {
        id: "format",
        level: Level::Silent,
        title: "this format string prints something else in jiff",
        fix: "use the respelled format string if one is shown; otherwise pin the output with a test before you migrate",
        proof: || {
            let s = "2024-03-10T14:07:08.007Z";
            [
                (r#"format("%c")"#, cu(s).format("%c").to_string()),
                (r#"strftime("%c")"#, ju(s).strftime("%c").to_string()),
            ]
        },
    },
    Rule {
        id: "format-unknown",
        level: Level::Silent,
        title: "jiff does not know this specifier and prints it as it stands",
        fix: "respell it. `strftime(..).to_string()` does not fail, it leaves the `%+` in your output; `strtime::format` returns an error instead",
        proof: || {
            let s = "2024-03-10T14:07:08.007Z";
            [
                (r#"format("%+")"#, cu(s).format("%+").to_string()),
                (r#"strftime("%+")"#, ju(s).strftime("%+").to_string()),
            ]
        },
    },
    Rule {
        id: "format-dynamic",
        level: Level::Decision,
        title: "the format string is not a literal, so it could not be compared",
        fix: "run `dechrono format '<string>'` on the values it can have. If users can set it, their settings may break",
        proof: || {
            let s = "2024-03-10T14:07:08.007Z";
            [
                (r#"format("%x")"#, cu(s).format("%x").to_string()),
                (r#"strftime("%x")"#, ju(s).strftime("%x").to_string()),
            ]
        },
    },
    Rule {
        id: "parse",
        level: Level::Silent,
        title: "this format string reads the same text as another value in jiff",
        fix: "`%f` counts nanoseconds in chrono and is a fraction in jiff: check which one your data means. `%y` turns 69 into 2069 in chrono and 1969 in jiff",
        proof: || {
            let (f, s) = ("%Y-%m-%d %H:%M:%S.%f", "2024-03-01 01:02:03.5");
            [
                (
                    r#"parse_from_str("…03.5", "….%f")"#,
                    res(NaiveDateTime::parse_from_str(s, f)),
                ),
                (
                    r#"strptime("….%f", "…03.5")"#,
                    res(civil::DateTime::strptime(f, s)),
                ),
            ]
        },
    },
    Rule {
        id: "parse-rejected",
        level: Level::Runtime,
        title: "jiff refuses text that chrono reads with this format string",
        fix: "`%z` takes +08:00 and +0800 in chrono; in jiff `%z` takes only +0800 and `%:z` only +08:00",
        proof: || {
            let (f, s) = ("%Y-%m-%d %H:%M:%S %z", "2024-03-01 01:02:03 +08:00");
            [
                (
                    r#"parse_from_str("… +08:00", "… %z")"#,
                    res(DateTime::parse_from_str(s, f)),
                ),
                (
                    r#"strptime("… %z", "… +08:00")"#,
                    res(ZonedDateTime::strptime(f, s)),
                ),
            ]
        },
    },
    Rule {
        id: "display",
        level: Level::Silent,
        title: "`{}` and `to_string()` print another format",
        fix: "if a person, a file name, a log parser or a database column sees this text, use an explicit format string",
        proof: || {
            let s = "2024-03-10T06:07:08.007Z";
            [
                ("DateTime<Utc>", cu(s).to_string()),
                ("Timestamp", ju(s).to_string()),
            ]
        },
    },
    Rule {
        id: "rfc3339",
        level: Level::Silent,
        title: "`to_rfc3339()` has no exact twin",
        fix: "Timestamp prints `Z` where chrono prints `+00:00`, and ZonedDateTime adds a `[zone]` suffix that most RFC 3339 parsers refuse. Use `timestamp.display_with_offset(offset)` to keep the offset without the suffix",
        proof: || {
            let s = "2024-03-10T06:07:08Z";
            [
                ("to_rfc3339()", cu(s).to_rfc3339()),
                ("to_string()", ju(s).to_string()),
            ]
        },
    },
    Rule {
        id: "rfc3339-parse",
        level: Level::Silent,
        title: "`parse_from_rfc3339` is strict, jiff's `parse()` is not",
        fix: "jiff also takes a missing seconds field, `+0800`, a `[zone]` suffix and offsets such as +25:59. It refuses more than nine fraction digits, turns second 60 into 59, and a Timestamp forgets the offset it was read with. If this checks untrusted input, check the shape yourself",
        proof: || {
            let s = "2024-03-01T01:02+25:59";
            [
                ("parse_from_rfc3339(\"2024-03-01T01:02+25:59\")", res(DateTime::parse_from_rfc3339(s))),
                ("parse::<Timestamp>()", res(s.parse::<Timestamp>())),
            ]
        },
    },
    Rule {
        id: "serde-output",
        level: Level::Silent,
        title: "this field is serialized differently",
        fix: "fractions lose their trailing zeros (.100 becomes .1). With an offset or a zone, jiff adds a `[zone]` suffix that chrono and most other readers refuse",
        proof: || {
            let s = "2024-03-10T06:07:08.100Z";
            [
                ("DateTime<Utc>", json(&cu(s))),
                ("Timestamp", json(&ju(s))),
            ]
        },
    },
    Rule {
        id: "serde-input",
        level: Level::Silent,
        title: "jiff accepts input here that chrono refused",
        fix: "civil types drop an offset and fill in a missing time instead of failing. If that input is a mistake, check for it yourself",
        proof: || {
            let s = r#""2024-03-01T01:02:03+08:00""#;
            [
                (
                    "NaiveDateTime",
                    res(serde_json::from_str::<NaiveDateTime>(s)),
                ),
                (
                    "civil::DateTime",
                    res(serde_json::from_str::<civil::DateTime>(s)),
                ),
            ]
        },
    },
    Rule {
        id: "fromstr",
        level: Level::Silent,
        title: "`parse()` follows other rules for what is valid",
        fix: "jiff takes `20240301` and ignores a time after a date, but refuses `2024-3-1`, a trailing space and the ` UTC` suffix that chrono itself prints",
        proof: || {
            let s = "2024-03-01T23:30:00";
            [
                ("NaiveDate", res(s.parse::<NaiveDate>())),
                ("civil::Date", res(s.parse::<civil::Date>())),
            ]
        },
    },
    Rule {
        id: "num-units",
        level: Level::Silent,
        title: "`num_*()` is a total, `Span::get_*()` is one component",
        fix: "between two Timestamps keep `b - a`: it is a SignedDuration and has totals, `as_hours()`, `as_secs()`, `as_millis()`. `until()` and `since()` give a Span, and so does `-` between zoned or civil values: use `duration_until()` there. For days, divide the hours by 24. A Timestamp refuses `until((Unit::Day, b))`",
        proof: || {
            let (a, b) = ("2024-01-01T00:00:00Z", "2024-01-04T00:05:00Z");
            [
                ("(b - a).num_days()", (cu(b) - cu(a)).num_days().to_string()),
                (
                    "a.until(b)?.get_days()",
                    ju(a).until(ju(b)).unwrap().get_days().to_string(),
                ),
            ]
        },
    },
    Rule {
        id: "timestamp-days",
        level: Level::Runtime,
        title: "a Timestamp cannot take days, weeks, months or years",
        fix: "use `SignedDuration::from_hours(24 * n)`, or convert to a ZonedDateTime first if you mean calendar days",
        proof: || {
            let s = "2024-01-01T00:00:00Z";
            [
                (
                    "utc + Duration::days(1)",
                    (cu(s) + Duration::days(1)).to_string(),
                ),
                (
                    "timestamp + 1.day()",
                    try_run(move || (ju(s) + 1.day()).to_string()),
                ),
            ]
        },
    },
    Rule {
        id: "zoned-days",
        level: Level::Silent,
        title: "`Duration::days(1)` is 24 hours, `1.day()` is a calendar day",
        fix: "they differ when the clocks change. Keep 24 hours with `SignedDuration::from_hours(24)`, or take the calendar day on purpose",
        proof: || {
            let c = chrono_tz::America::New_York
                .with_ymd_and_hms(2024, 3, 9, 21, 0, 0)
                .unwrap();
            let j = civil::date(2024, 3, 9)
                .at(21, 0, 0, 0)
                .in_tz("America/New_York")
                .unwrap();
            [
                (
                    "ny + Duration::days(1)",
                    (c + Duration::days(1)).to_rfc3339(),
                ),
                ("ny + 1.day()", (&j + 1.day()).to_string()),
            ]
        },
    },
    Rule {
        id: "before-1970",
        level: Level::Silent,
        title: "seconds and fractions before 1970 are split the other way",
        fix: "chrono rounds the seconds down and keeps the fraction positive; jiff rounds towards zero and gives a negative fraction. Only matters if times before 1970 can occur",
        proof: || {
            let c = DateTime::from_timestamp_millis(-1500).unwrap();
            let j = Timestamp::from_millisecond(-1500).unwrap();
            [
                (
                    "timestamp(), subsec_millis",
                    format!("{}, {}", c.timestamp(), c.timestamp_subsec_millis()),
                ),
                (
                    "as_second(), subsec_millisecond()",
                    format!("{}, {}", j.as_second(), j.subsec_millisecond()),
                ),
            ]
        },
    },
    Rule {
        id: "local-gap",
        level: Level::Silent,
        title: "a local time that is skipped or repeated is resolved instead of refused",
        fix: "chrono returns None or Ambiguous; jiff picks one. To keep refusing, use `tz.to_ambiguous_zoned_datetime(dt).unambiguous()`",
        proof: || {
            [
                (
                    "with_ymd_and_hms(…, 2, 30, 0).single()",
                    format!(
                        "{:?}",
                        chrono_tz::America::New_York
                            .with_ymd_and_hms(2024, 3, 10, 2, 30, 0)
                            .single()
                    ),
                ),
                (
                    "at(2, 30, 0, 0).in_tz(…)",
                    res(civil::date(2024, 3, 10)
                        .at(2, 30, 0, 0)
                        .in_tz("America/New_York")),
                ),
            ]
        },
    },
    Rule {
        id: "min-max",
        level: Level::Runtime,
        title: "jiff stops at year 9999",
        fix: "a stored chrono MIN or MAX, or any later year, does not fit. Map the old value when you read it",
        proof: || {
            [
                ("DateTime::<Utc>::MAX_UTC", DateTime::<Utc>::MAX_UTC.to_rfc3339()),
                (
                    "Timestamp::from_second(same)",
                    res(Timestamp::from_second(DateTime::<Utc>::MAX_UTC.timestamp())),
                ),
            ]
        },
    },
    Rule {
        id: "epoch-range",
        level: Level::Runtime,
        title: "a number that chrono turned into a date can be out of range in jiff",
        fix: "chrono goes to year 262142, jiff to 9999. Milliseconds read as seconds gave a strange date before and give an error now. Handle the error instead of falling back to a default",
        proof: || {
            let ms = 1_700_000_000_000;
            [
                (
                    "from_timestamp(1700000000000, 0)",
                    format!("{:?}", DateTime::from_timestamp(ms, 0)),
                ),
                ("from_second(1700000000000)", res(Timestamp::from_second(ms))),
            ]
        },
    },
    Rule {
        id: "duration-display",
        level: Level::Silent,
        title: "a duration prints differently",
        fix: "format it yourself if somebody reads or parses this text",
        proof: || {
            let d = 259_500;
            [
                ("TimeDelta", Duration::seconds(d).to_string()),
                ("SignedDuration", SignedDuration::from_secs(d).to_string()),
            ]
        },
    },
    Rule {
        id: "weekday-debug",
        level: Level::Silent,
        title: "`{:?}` of a weekday is the full name in jiff",
        fix: "jiff's Weekday has no Display. Use `strftime(\"%a\")` on the date for the short name",
        proof: || {
            [
                ("chrono::Weekday::Sun", format!("{:?}", chrono::Weekday::Sun)),
                (
                    "civil::Weekday::Sunday",
                    format!("{:?}", civil::Weekday::Sunday),
                ),
            ]
        },
    },
    Rule {
        id: "serde-with",
        level: Level::Decision,
        title: "`chrono::serde::*` modules have other names in jiff",
        fix: "ts_seconds is jiff::fmt::serde::timestamp::second::required, ts_seconds_option is …::second::optional, and the same for milli, micro and nano",
        proof: || {
            #[derive(serde::Serialize)]
            struct C(#[serde(with = "chrono::serde::ts_seconds")] DateTime<Utc>);
            #[derive(serde::Serialize)]
            struct J(#[serde(with = "jiff::fmt::serde::timestamp::second::required")] Timestamp);
            let s = "2024-03-10T06:07:08Z";
            [
                ("ts_seconds", json(&C(cu(s)))),
                ("timestamp::second::required", json(&J(ju(s)))),
            ]
        },
    },
    Rule {
        id: "public-api",
        level: Level::Decision,
        title: "a chrono type is part of your public API",
        fix: "changing it breaks the crates that depend on yours. Plan a major version, or offer both behind features",
        proof: || {
            [
                ("size of DateTime<Utc>", std::mem::size_of::<DateTime<Utc>>().to_string()),
                ("size of Timestamp", std::mem::size_of::<Timestamp>().to_string()),
            ]
        },
    },
    Rule {
        id: "dependency",
        level: Level::Decision,
        title: "another crate hands chrono types to you",
        fix: "see what that crate offers for jiff",
        proof: || [("-", String::new()), ("-", String::new())],
    },
    // The rules below read code that already uses jiff.
    Rule {
        id: "jiff-span-get",
        level: Level::Silent,
        title: "`get_*()` on this span is one component, not the total",
        fix: "use `a.duration_until(b)` and `as_hours()`, or ask for the unit: `a.until((Unit::Hour, b))?`. Only a zoned or civil datetime or a civil date can count in days or longer, a Timestamp returns an error",
        proof: || {
            let (a, b) = (ju("2024-01-01T00:00:00Z"), ju("2024-01-04T00:05:00Z"));
            [
                (
                    "a.until((Unit::Hour, b))?.get_hours()",
                    a.until((jiff::Unit::Hour, b)).unwrap().get_hours().to_string(),
                ),
                (
                    "a.until(b)?.get_hours()",
                    a.until(b).unwrap().get_hours().to_string(),
                ),
            ]
        },
    },
    Rule {
        id: "jiff-until-unit",
        level: Level::Runtime,
        title: "two Timestamps cannot be compared in days or longer units",
        fix: "use `a.duration_until(b).as_hours() / 24` for days of 24 hours. For calendar days, ask two ZonedDateTimes in the same time zone: `x.until((Unit::Day, &y))?`",
        proof: || {
            let (a, b) = (ju("2024-01-01T00:00:00Z"), ju("2024-01-04T00:05:00Z"));
            [
                (
                    "a.duration_until(b).as_hours() / 24",
                    (a.duration_until(b).as_hours() / 24).to_string(),
                ),
                (
                    "a.until((Unit::Day, b))",
                    res(a.until((jiff::Unit::Day, b))),
                ),
            ]
        },
    },
    Rule {
        id: "jiff-timestamp-days",
        level: Level::Runtime,
        title: "adding days or longer units to a Timestamp fails at run time",
        fix: "use `SignedDuration::from_hours(24 * n)`, or go through a ZonedDateTime",
        proof: || {
            let t = ju("2024-01-01T00:00:00Z");
            [
                (
                    "t + SignedDuration::from_hours(24)",
                    (t + SignedDuration::from_hours(24)).to_string(),
                ),
                ("t + 1.day()", try_run(move || (t + 1.day()).to_string())),
            ]
        },
    },
    Rule {
        id: "jiff-format",
        level: Level::Silent,
        title: "jiff does not know this format string",
        fix: "`strftime` prints an unknown specifier as it stands instead of failing, and `strptime` always returns an error",
        proof: || {
            let t = ju("2024-01-01T00:00:00Z");
            [
                ("strftime(\"%e-%b-%Y\")", t.strftime("%e-%b-%Y").to_string()),
                ("strftime(\"%v\")", t.strftime("%v").to_string()),
            ]
        },
    },
];

pub fn rule(id: &str) -> &'static Rule {
    RULES
        .iter()
        .find(|r| r.id == id)
        .unwrap_or_else(|| panic!("no rule named {id}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silent_and_runtime_rules_really_differ() {
        for r in RULES {
            let [(_, chrono), (_, jiff)] = (r.proof)();
            match r.level {
                Level::Silent => {
                    assert_ne!(chrono, jiff, "{}: the two sides agree now", r.id);
                    assert!(!jiff.starts_with("panics"), "{}: {jiff}", r.id);
                }
                Level::Runtime => assert!(
                    jiff.starts_with("panics") || jiff.starts_with("error"),
                    "{}: jiff works now: {jiff}",
                    r.id
                ),
                Level::Decision => {}
            }
        }
    }

    #[test]
    fn ids_are_unique() {
        let mut ids: Vec<_> = RULES.iter().map(|r| r.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), RULES.len());
    }
}
