use std::time::{SystemTime, UNIX_EPOCH};

/// Milliseconds since the unix epoch; 0 if the clock is before it.
pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Seconds since the unix epoch; 0 if the clock is before it.
pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// How long before `now` the unix time `then` was: `just now`, `5m ago`,
/// `3h ago`, `12d ago`, and the UTC date from 30 days on.
pub fn ago(then: i64, now: i64) -> String {
    match now.saturating_sub(then) {
        s if s < 60 => "just now".to_string(),
        s if s < 3_600 => format!("{}m ago", s / 60),
        s if s < 86_400 => format!("{}h ago", s / 3_600),
        s if s < 30 * 86_400 => format!("{}d ago", s / 86_400),
        _ => date(then),
    }
}

/// A UTC calendar date and time of day.
struct Civil {
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
}

/// Splits a unix time into UTC civil fields by the days-to-civil algorithm.
fn civil(secs: i64) -> Civil {
    let rem = secs.rem_euclid(86_400);
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    Civil {
        year,
        month,
        day,
        hour: rem / 3_600,
        minute: rem % 3_600 / 60,
    }
}

/// `YYYY-MM-DD` (UTC) of a unix time.
pub fn date(secs: i64) -> String {
    let c = civil(secs);
    format!("{:04}-{:02}-{:02}", c.year, c.month, c.day)
}

/// `YYYY-MM-DD HH:MM` (UTC) of a unix time.
pub fn date_time(secs: i64) -> String {
    let c = civil(secs);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        c.year, c.month, c.day, c.hour, c.minute
    )
}

/// `Mar 07 2024` (UTC) of a unix time.
pub fn date_short(secs: i64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let c = civil(secs);
    format!("{} {:02} {}", MONTHS[(c.month - 1) as usize], c.day, c.year)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages_turn_into_dates_after_thirty_days() {
        let now = 1_709_769_600;
        for (back, label) in [
            (-5, "just now"),
            (59, "just now"),
            (60, "1m ago"),
            (7_200, "2h ago"),
            (29 * 86_400, "29d ago"),
            (30 * 86_400, "2024-02-06"),
        ] {
            assert_eq!(ago(now - back, now), label);
        }
    }

    #[test]
    fn formats_share_one_civil_conversion() {
        // 2024-03-07 13:05:09 UTC.
        let t = 1_709_816_709;
        assert_eq!(date(t), "2024-03-07");
        assert_eq!(date_time(t), "2024-03-07 13:05");
        assert_eq!(date_short(t), "Mar 07 2024");
        // Leap day, and the epoch itself.
        assert_eq!(date(1_709_164_800), "2024-02-29");
        assert_eq!(date_time(0), "1970-01-01 00:00");
        assert_eq!(date_short(-86_400), "Dec 31 1969");
    }

    #[test]
    fn now_is_plausible() {
        // After 2024-01-01.
        assert!(now_millis() > 1_704_067_200_000);
        assert!(now_secs() > 1_704_067_200);
    }
}
