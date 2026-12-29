//! Times and spans in the words the user interfaces use, in local time.

use std::time::{Duration, SystemTime};

use chrono::{DateTime, Days, Local, NaiveDate};

pub fn date(at: SystemTime) -> NaiveDate {
    DateTime::<Local>::from(at).date_naive()
}

/// `14:05:09`
pub fn time(at: SystemTime) -> String {
    DateTime::<Local>::from(at).format("%H:%M:%S").to_string()
}

/// `2026-12-29 14:05:09`
pub fn stamp(at: SystemTime) -> String {
    let at = DateTime::<Local>::from(at);
    at.format("%Y-%m-%d %H:%M:%S").to_string()
}

/// `today`, `yesterday` or `on 27 December`
pub fn day(at: SystemTime, now: SystemTime) -> String {
    let (date, today) = (date(at), date(now));
    if date == today {
        "today".into()
    } else if Some(date) == today.checked_sub_days(Days::new(1)) {
        "yesterday".into()
    } else {
        date.format("on %-d %B").to_string()
    }
}

/// Like `day`, with the time of day for today.
pub fn when(at: SystemTime, now: SystemTime) -> String {
    if date(at) == date(now) {
        DateTime::<Local>::from(at)
            .format("today at %H:%M")
            .to_string()
    } else {
        day(at, now)
    }
}

/// `40 s`, `12 min` or `1 h 12 min`
pub fn span(duration: Duration) -> String {
    let seconds = duration.as_secs();
    match (seconds / 3600, seconds / 60 % 60) {
        (0, 0) => format!("{seconds} s"),
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(day: u32, hour: u32) -> SystemTime {
        let time = Local.with_ymd_and_hms(2026, 12, day, hour, 5, 9);
        time.unwrap().into()
    }

    #[test]
    fn names_days_by_the_calendar() {
        assert_eq!(when(at(29, 14), at(29, 23)), "today at 14:05");
        // Three hours apart, but on the other side of midnight.
        assert_eq!(when(at(28, 22), at(29, 1)), "yesterday");
        assert_eq!(when(at(7, 14), at(29, 14)), "on 7 December");
        assert_eq!(stamp(at(29, 14)), "2026-12-29 14:05:09");
    }

    #[test]
    fn rounds_spans_down() {
        for (seconds, text) in [
            (40, "40 s"),
            (779, "12 min"),
            (3600, "1 h"),
            (4350, "1 h 12 min"),
        ] {
            assert_eq!(span(Duration::from_secs(seconds)), text);
        }
    }
}
