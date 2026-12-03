//! Dates and times, without a calendar library.
//!
//! The server sends Unix timestamps; a device knows its UTC offset. All
//! functions take both and return the strings the interface shows.

/// A civil date and time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DateTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl DateTime {
    /// The civil time `seconds` after the Unix epoch, shifted by
    /// `offset_minutes`.
    pub fn from_unix(seconds: i64, offset_minutes: i32) -> DateTime {
        let local = seconds + offset_minutes as i64 * 60;
        let days = local.div_euclid(86_400);
        let rest = local.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        DateTime {
            year,
            month,
            day,
            hour: (rest / 3600) as u32,
            minute: ((rest % 3600) / 60) as u32,
            second: (rest % 60) as u32,
        }
    }

    /// The Unix timestamp of this civil time.
    pub fn to_unix(&self, offset_minutes: i32) -> i64 {
        days_from_civil(self.year, self.month, self.day) * 86_400
            + self.hour as i64 * 3600
            + self.minute as i64 * 60
            + self.second as i64
            - offset_minutes as i64 * 60
    }

    /// The number of days since the Unix epoch.
    pub fn day_number(&self) -> i64 {
        days_from_civil(self.year, self.month, self.day)
    }
}

/// The civil date of a day count since the Unix epoch (Howard Hinnant's
/// `civil_from_days`).
pub fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (if month <= 2 { year + 1 } else { year } as i32, month as u32, day as u32)
}

/// The day count since the Unix epoch of a civil date.
pub fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year } as i64;
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let mp = if month > 2 { month - 3 } else { month + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The number of the local day of `unix`.
pub fn day_number(unix: i64, offset_minutes: i32) -> i64 {
    DateTime::from_unix(unix, offset_minutes).day_number()
}

/// `HH:MM`.
pub fn format_clock(unix: i64, offset_minutes: i32) -> String {
    let at = DateTime::from_unix(unix, offset_minutes);
    format!("{:02}:{:02}", at.hour, at.minute)
}

/// `DD.MM.YYYY`.
pub fn format_date(unix: i64, offset_minutes: i32) -> String {
    let at = DateTime::from_unix(unix, offset_minutes);
    format!("{:02}.{:02}.{:04}", at.day, at.month, at.year)
}

/// The short label of a day in a list: the time for today, `Yesterday`,
/// the weekday for the last week, the date for anything older.
pub fn format_day_label(unix: i64, now: i64, offset_minutes: i32) -> String {
    let day = day_number(unix, offset_minutes);
    let today = day_number(now, offset_minutes);
    if day == today {
        format_clock(unix, offset_minutes)
    } else if day == today - 1 {
        "Yesterday".to_string()
    } else if day < today && day > today - 7 {
        let weekday = (day + 4).rem_euclid(7) as usize;
        WEEKDAYS[weekday].to_string()
    } else {
        let at = DateTime::from_unix(unix, offset_minutes);
        format!("{:02}.{:02}.{:02}", at.day, at.month, at.year.rem_euclid(100))
    }
}

/// The separator between messages of different days.
pub fn format_day_separator(unix: i64, now: i64, offset_minutes: i32) -> String {
    let day = day_number(unix, offset_minutes);
    let today = day_number(now, offset_minutes);
    if day == today {
        "Today".to_string()
    } else if day == today - 1 {
        "Yesterday".to_string()
    } else {
        let at = DateTime::from_unix(unix, offset_minutes);
        format!("{} {} {}", at.day, MONTHS[(at.month - 1) as usize], at.year)
    }
}

/// `last seen ...` for a user who is offline.
pub fn format_last_seen(last_seen: i64, now: i64, offset_minutes: i32) -> String {
    let delta = now - last_seen;
    if delta < 60 {
        "last seen just now".to_string()
    } else if delta < 300 {
        "last seen recently".to_string()
    } else {
        format!("last seen {}", format_day_label(last_seen, now, offset_minutes))
    }
}

/// `m:ss` or `h:mm:ss`.
pub fn format_duration(seconds: u32) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let seconds = seconds % 60;
    if hours > 0 {
        format!("{}:{:02}:{:02}", hours, minutes, seconds)
    } else {
        format!("{}:{:02}", minutes, seconds)
    }
}

/// `1.2 MB` and the like.
pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} {}", bytes, UNITS[0])
    } else {
        format!("{:.1} {}", value, UNITS[unit])
    }
}
