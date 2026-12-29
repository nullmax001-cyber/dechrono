// Code that already uses jiff.
use jiff::{civil::Date, SignedDuration, Timestamp, ToSpan, Unit, ZonedDateTime};

fn spans(a: Timestamp, b: Timestamp, x: &ZonedDateTime, y: &ZonedDateTime, d: Date, e: Date) {
    let _ = a.until(b).unwrap().get_days(); //~ jiff-span-get
    let _ = a.until(b).unwrap().get_seconds();
    let _ = a.until((Unit::Hour, b)).unwrap().get_hours();
    let _ = a.until((Unit::Day, b)).unwrap().get_days(); //~ jiff-until-unit
    let _ = b.since((jiff::Unit::Week, a)); //~ jiff-until-unit
    let _ = x.until((Unit::Day, y)).unwrap().get_days();
    let _ = d.until((Unit::Year, e));
    let _ = (y - x).get_days(); //~ jiff-span-get
    let _ = (y - x).get_hours();
    let _ = (e - d).get_days();
    let _ = (e - d).get_months(); //~ jiff-span-get
    let _ = a + 1.day(); //~ jiff-timestamp-days
    let _ = a + 24.hours();
    let _ = a + SignedDuration::from_hours(24);
    let _ = x + 1.day();
    let _ = a.checked_add(2.weeks()); //~ jiff-timestamp-days
    let _ = a.strftime("%F %T");
    let _ = a.strftime("%v"); //~ jiff-format
    let _ = Date::strptime("%Y-%m-%d", "2024-01-01");
    let _ = Timestamp::strptime("%+", "2024-01-01T00:00:00Z"); //~ jiff-format
}
