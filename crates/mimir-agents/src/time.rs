//! The times in a session file.

/// The moment that a time in the form of RFC 3339 names, in milliseconds
/// since the Unix epoch: `2026-09-15T10:00:00Z`, with or without a fraction
/// of the second, with `Z` or with an offset like `+02:00`. `None` for
/// anything else and for a moment before the epoch.
///
/// Written by hand because this is the one form Claude Code writes and the
/// crate has no library for dates. More digits of the fraction than three
/// are cut off, not rounded.
pub(crate) fn rfc3339_ms(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    let year = number(bytes.get(0..4)?)?;
    let month = number(bytes.get(5..7)?)?;
    let day = number(bytes.get(8..10)?)?;
    let hour = number(bytes.get(11..13)?)?;
    let minute = number(bytes.get(14..16)?)?;
    let second = number(bytes.get(17..19)?)?;
    let between = [
        *bytes.get(4)?,
        *bytes.get(7)?,
        *bytes.get(10)?,
        *bytes.get(13)?,
        *bytes.get(16)?,
    ];
    if !matches!(between, [b'-', b'-', b'T' | b't' | b' ', b':', b':']) {
        return None;
    }
    let (millis, zone) = fraction(bytes.get(19..)?)?;
    let offset_minutes = zone_offset(zone)?;

    let in_range = (1..=12).contains(&month)
        && (1..=days_in(year, month)).contains(&day)
        && hour <= 23
        && minute <= 59
        // A leap second is written as second 60.
        && second <= 60;
    if !in_range {
        return None;
    }
    let seconds = days_since_epoch(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second
        - offset_minutes * 60;
    u64::try_from(seconds * 1_000 + millis).ok()
}

/// The number that ASCII digits write; `None` if anything else is among
/// them or there are none. For the few digits of a date: no check for a
/// number too large.
fn number(digits: &[u8]) -> Option<i64> {
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(
        digits
            .iter()
            .fold(0, |value, digit| value * 10 + i64::from(digit - b'0')),
    )
}

/// The milliseconds of the fraction of a second at the start of `rest`, and
/// what follows the fraction. Without a point there is no fraction; a point
/// without a digit after it is no time.
fn fraction(rest: &[u8]) -> Option<(i64, &[u8])> {
    if rest.first() != Some(&b'.') {
        return Some((0, rest));
    }
    let after_point = &rest[1..];
    let digits = after_point
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digits == 0 {
        return None;
    }
    let mut millis = 0;
    let mut worth = 100;
    for digit in after_point.iter().take(digits.min(3)) {
        millis += i64::from(digit - b'0') * worth;
        worth /= 10;
    }
    Some((millis, &after_point[digits..]))
}

/// How many minutes a zone is ahead of UTC: `Z`, or a sign with hours and
/// minutes. `None` if anything else stands there or follows.
fn zone_offset(zone: &[u8]) -> Option<i64> {
    if matches!(zone, [b'Z' | b'z']) {
        return Some(0);
    }
    // A sign, two digits, a colon, two digits.
    if zone.len() != 6 || zone[3] != b':' {
        return None;
    }
    let hours = number(&zone[1..3])?;
    let minutes = number(&zone[4..6])?;
    if hours > 23 || minutes > 59 {
        return None;
    }
    let offset = hours * 60 + minutes;
    match zone[0] {
        b'+' => Some(offset),
        b'-' => Some(-offset),
        _ => None,
    }
}

/// The days of a month.
fn days_in(year: i64, month: i64) -> i64 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 31,
    }
}

/// The days from 1 January 1970 to a day of the calendar; negative before
/// it. The calendar is counted from 1 March of the year 0, so that the day
/// a leap year adds is the last of a year, in eras of 400 years, which all
/// have the same length.
fn days_since_epoch(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let month_from_march = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month_from_march + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}
