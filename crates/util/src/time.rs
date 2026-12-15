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

/// `YYYY-MM-DD` of a unix time, by the days-to-civil algorithm.
fn date(secs: i64) -> String {
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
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
    fn now_is_plausible() {
        // After 2024-01-01.
        assert!(now_millis() > 1_704_067_200_000);
        assert!(now_secs() > 1_704_067_200);
    }
}
