// Read by tests/scan.rs. `//~ rule` marks what must be reported on that line,
// and a line without a mark must stay quiet. It is never compiled.
use chrono::prelude::*;
use chrono::{Duration as Span, TimeDelta};
use serde::{Deserialize, Serialize};
use std::time::Duration;

mod other;

pub type Stamp = DateTime<Utc>;
const FILE_NAME: &str = "%c";
const ISO: &str = "%Y-%m-%d";

#[derive(Serialize, Deserialize)]
struct Event {
    at: DateTime<Utc>, //~ serde-output
    local: Option<DateTime<Local>>, //~ serde-output
    day: NaiveDate, //~ serde-input
    #[serde(with = "chrono::serde::ts_seconds")]
    epoch: DateTime<Utc>, //~ serde-with
    #[serde(with = "my_format")]
    custom: DateTime<Utc>,
    timeout: Duration,
}

pub struct Public {
    pub made: Stamp, //~ public-api
    private: Stamp,
}

pub fn age(since: DateTime<Utc>) -> i64 { //~ public-api
    let d = Utc::now() - since;
    d.num_seconds() + d.num_days() //~ num-units
}

fn formats(now: DateTime<Local>, naive: NaiveDateTime, user: &str) {
    let _ = now.format("%Y-%m-%d %H:%M:%S").to_string();
    let _ = now.format(ISO).to_string();
    let _ = now.format(FILE_NAME).to_string(); //~ format
    let _ = now.format("%+").to_string(); //~ format-unknown
    let _ = naive.format("%x"); //~ format
    let _ = now.format(user); //~ format-dynamic
    println!("{} {now} {:?}", 1, naive); //~ display
    println!("{}", naive.date());
    println!("{}", now.weekday());
    println!("{:?}", now.weekday()); //~ weekday-debug
    let _ = naive.to_string(); //~ display
    let _ = now.to_rfc3339(); //~ rfc3339
}

fn parses(s: &str) -> Option<()> {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?;
    NaiveDate::parse_from_str(s, "%d/%m/%y").ok()?; //~ parse
    NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S.%f").ok()?; //~ parse
    DateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S %z").ok()?; //~ parse-rejected
    DateTime::parse_from_rfc3339(s).ok()?; //~ rfc3339-parse
    let _: NaiveDate = s.parse().ok()?; //~ fromstr
    let _ = s.parse::<DateTime<Utc>>().ok()?; //~ fromstr
    let _: u32 = s.parse().ok()?;
    None
}

fn arithmetic(t: DateTime<Utc>, l: DateTime<Local>, n: i64) {
    let _ = t + Span::days(1); //~ timestamp-days
    let _ = l - TimeDelta::weeks(n); //~ zoned-days
    let _ = t + Span::hours(24);
    let _ = l + Duration::from_secs(5);
    let _ = t.timestamp_subsec_millis(); //~ before-1970
    let _ = Local.with_ymd_and_hms(2024, 1, 2, 3, 4, 5).unwrap(); //~ local-gap
    let _ = Utc.with_ymd_and_hms(2024, 1, 2, 3, 4, 5).unwrap();
    let _ = DateTime::from_timestamp(n, 0); //~ epoch-range
    let _ = DateTime::from_timestamp(0, 0);
    let _ = DateTime::<Utc>::MAX_UTC; //~ min-max
    println!("{}", Span::seconds(n)); //~ duration-display
    let _ = l.to_rfc3339(); // dechrono: ok
    // dechrono: ok, nobody reads this
    let _ = l.to_rfc3339();
}

fn totals(a: DateTime<Utc>, b: DateTime<Utc>, l: DateTime<Local>, n: NaiveDateTime, d: NaiveDate, keep: TimeDelta) {
    // `-` gives a Span for these, and `get_…()` is one component of it.
    let _ = (Local::now() - l).num_milliseconds(); //~ num-units
    let _ = (Local::now() - l).abs().num_microseconds(); //~ num-units
    let _ = l.signed_duration_since(row.unknown).num_nanoseconds(); //~ num-units
    let _ = (row.unknown - l).num_seconds(); //~ num-units
    let _ = (row.unknown - n).num_seconds(); //~ num-units
    let _ = (n.time() - NaiveTime::MIN).num_microseconds(); //~ num-units
    let took: TimeDelta = n - b.naive_utc();
    let _ = took.num_seconds(); //~ num-units
    let _ = (Local::now().date_naive() - d).num_weeks(); //~ num-units
    // The largest unit of that Span is a total.
    let _ = (n.time() - NaiveTime::MIN).num_hours();
    let _ = (n - b.naive_utc()).num_days();
    let _ = (Local::now().date_naive() - d).num_days();
    // `-` between two Timestamps gives a SignedDuration.
    let _ = (b - a).num_seconds();
    let _ = row.unknown.signed_duration_since(Local::now()).num_seconds();
    // As Timestamps, both of these are 0 with `until()` and `get_hours()`.
    let _ = (Local::now() - l).num_hours(); //~ num-units
    let _ = row.unknown.signed_duration_since(Local::now()).num_hours(); //~ num-units
    let _ = (b - a).num_milliseconds();
    let _ = (row.unknown - row.other).num_milliseconds();
    // Not a difference.
    let _ = Span::minutes(5).num_milliseconds();
    let _ = Span::try_days(7).unwrap().num_microseconds().unwrap();
    let _ = (keep - Span::seconds(1)).num_seconds();
}

fn shadowing(now: DateTime<Utc>) {
    for now in [1, 2] {
        println!("{now}");
    }
    let now = "text";
    println!("{now}");
}

#[cfg(test)]
mod tests {
    use super::*;
    fn in_a_test() {
        let _ = Utc::now().to_rfc3339();
    }
}
