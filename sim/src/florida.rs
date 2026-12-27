//! Florida civil time for the ship clock, watches, and night.
//!
//! America/New_York is UTC−5 in Eastern Standard Time and UTC−4 in Eastern
//! Daylight Time. Daylight saving runs from 07:00 UTC on the second Sunday in
//! March until 06:00 UTC on the first Sunday in November.

use chrono::{Datelike, TimeZone, Utc};

/// People aboard, crew and passengers together.
pub const POPULATION: usize = 10_000;
/// Named working crew kept from the original roster.
pub const CREW_COUNT: usize = 80;
/// Shared cabin occupancy. 2,724 berths × 4 covers 10,000 sleepers.
pub const SLEEPERS_PER_BERTH: usize = 4;
/// Night starts at 22:00 Florida time.
pub const NIGHT_START_MIN: u32 = 22 * 60;
/// Night ends at 06:00 Florida time.
pub const NIGHT_END_MIN: u32 = 6 * 60;

const EST_OFFSET_SECS: i32 = -5 * 3600;
const EDT_OFFSET_SECS: i32 = -4 * 3600;

/// Seconds to add to UTC to get Florida local time.
pub fn florida_offset_seconds(unix: i64) -> i32 {
    if in_eastern_daylight(unix) {
        EDT_OFFSET_SECS
    } else {
        EST_OFFSET_SECS
    }
}

/// Minute of the Florida civil day, 0 at local midnight.
pub fn florida_minute_of_day(unix: i64) -> u32 {
    let local = unix + i64::from(florida_offset_seconds(unix));
    u32::try_from(local.div_euclid(60).rem_euclid(1440)).unwrap_or(0)
}

/// True from 22:00 inclusive to 06:00 exclusive, Florida time.
pub fn is_florida_night(unix: i64) -> bool {
    is_night_minute(florida_minute_of_day(unix))
}

pub fn is_night_minute(minute_of_day: u32) -> bool {
    !(NIGHT_END_MIN..NIGHT_START_MIN).contains(&minute_of_day)
}

/// HUD and snapshot clock. Example: `2026-12-26 13:16:00 EST`.
pub fn format_unix_florida(unix: i64) -> String {
    let offset = florida_offset_seconds(unix);
    let Some(utc) = chrono::DateTime::from_timestamp(unix, 0) else {
        return format!("unix {unix}");
    };
    let local = utc + chrono::Duration::seconds(i64::from(offset));
    let zone = if offset == EDT_OFFSET_SECS {
        "EDT"
    } else {
        "EST"
    };
    format!("{} {zone}", local.format("%Y-%m-%d %H:%M:%S"))
}

/// 0 at night, 1 in full daylight. Dawn and dusk ramp across one hour.
pub fn florida_daylight(unix: i64) -> f32 {
    let minute = florida_minute_of_day(unix) as f32;
    let hour = minute / 60.0;
    if !(6.0..20.0).contains(&hour) {
        0.0
    } else if hour < 7.0 {
        hour - 6.0
    } else if hour >= 19.0 {
        20.0 - hour
    } else {
        1.0
    }
}

/// Sun elevation in degrees for a Florida day. Negative at night.
pub fn florida_sun_elevation_deg(unix: i64) -> f32 {
    let minute = florida_minute_of_day(unix) as f32;
    let hour = minute / 60.0;
    // Sunrise 06:00, noon peak, sunset 20:00. Matches the daylight ramp.
    let day_frac = ((hour - 6.0) / 14.0).clamp(0.0, 1.0);
    if !(6.0..20.0).contains(&hour) {
        -12.0
    } else {
        (day_frac * std::f32::consts::PI).sin() * 62.0
    }
}

/// Sun azimuth in degrees, 90 at sunrise in the east, 270 at sunset.
pub fn florida_sun_azimuth_deg(unix: i64) -> f32 {
    let minute = florida_minute_of_day(unix) as f32;
    let hour = minute / 60.0;
    let t = ((hour - 6.0) / 14.0).clamp(0.0, 1.0);
    90.0 + t * 180.0
}

fn in_eastern_daylight(unix: i64) -> bool {
    let Some(utc) = Utc.timestamp_opt(unix, 0).single() else {
        return false;
    };
    let year = utc.year();
    let Some(start) = dst_start_utc(year) else {
        return false;
    };
    let Some(end) = dst_end_utc(year) else {
        return false;
    };
    unix >= start && unix < end
}

fn dst_start_utc(year: i32) -> Option<i64> {
    let day = nth_weekday(year, 3, chrono::Weekday::Sun, 2)?;
    Utc.with_ymd_and_hms(year, 3, day, 7, 0, 0)
        .single()
        .map(|dt| dt.timestamp())
}

fn dst_end_utc(year: i32) -> Option<i64> {
    let day = nth_weekday(year, 11, chrono::Weekday::Sun, 1)?;
    Utc.with_ymd_and_hms(year, 11, day, 6, 0, 0)
        .single()
        .map(|dt| dt.timestamp())
}

fn nth_weekday(year: i32, month: u32, weekday: chrono::Weekday, nth: u32) -> Option<u32> {
    let first = chrono::NaiveDate::from_ymd_opt(year, month, 1)?;
    let first_wd = first.weekday().num_days_from_sunday();
    let target = weekday.num_days_from_sunday();
    let delta = (target + 7 - first_wd) % 7;
    let day = 1 + delta + (nth - 1) * 7;
    chrono::NaiveDate::from_ymd_opt(year, month, day).map(|date| date.day())
}

/// Florida civil day index. Unix day 0 is 1970-01-01 in UTC; this is the local date.
pub fn florida_civil_day(unix: i64) -> i64 {
    let local = unix + i64::from(florida_offset_seconds(unix));
    local.div_euclid(86_400)
}

/// 0 = Monday through 6 = Sunday, Florida civil time. 1970-01-01 was a Thursday.
pub fn florida_weekday_monday0(unix: i64) -> u32 {
    (florida_civil_day(unix) + 3).rem_euclid(7) as u32
}

/// Florida civil day index of the Monday that starts this local week.
pub fn florida_week_monday(unix: i64) -> i64 {
    let day = florida_civil_day(unix);
    day - i64::from(florida_weekday_monday0(unix))
}

/// Unix seconds at a Florida civil minute. Used by tests that need local midnight.
pub fn unix_at_florida_minute(year: i32, month: u32, day: u32, minute_of_day: u32) -> Option<i64> {
    let hour = minute_of_day / 60;
    let minute = minute_of_day % 60;
    let naive = chrono::NaiveDate::from_ymd_opt(year, month, day)?.and_hms_opt(hour, minute, 0)?;
    // Probe EST first, then correct if that instant is actually EDT.
    let guess = Utc.from_utc_datetime(&naive).timestamp() - i64::from(EST_OFFSET_SECS);
    let offset = florida_offset_seconds(guess);
    Some(Utc.from_utc_datetime(&naive).timestamp() - i64::from(offset))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn winter_is_eastern_standard() {
        let unix = unix_at_florida_minute(2026, 1, 15, 12 * 60).expect("noon");
        assert_eq!(florida_offset_seconds(unix), EST_OFFSET_SECS);
        assert_eq!(florida_minute_of_day(unix), 12 * 60);
        assert!(format_unix_florida(unix).ends_with(" EST"));
        assert!(!is_florida_night(unix));
    }

    #[test]
    fn summer_is_eastern_daylight() {
        let unix = unix_at_florida_minute(2026, 7, 15, 12 * 60).expect("noon");
        assert_eq!(florida_offset_seconds(unix), EDT_OFFSET_SECS);
        assert_eq!(florida_minute_of_day(unix), 12 * 60);
        assert!(format_unix_florida(unix).ends_with(" EDT"));
    }

    #[test]
    fn dst_starts_second_sunday_in_march() {
        // 2026-03-08 is the second Sunday. 07:00 UTC is 03:00 EDT.
        let before = Utc
            .with_ymd_and_hms(2026, 3, 8, 6, 59, 0)
            .single()
            .unwrap()
            .timestamp();
        let after = Utc
            .with_ymd_and_hms(2026, 3, 8, 7, 0, 0)
            .single()
            .unwrap()
            .timestamp();
        assert_eq!(florida_offset_seconds(before), EST_OFFSET_SECS);
        assert_eq!(florida_offset_seconds(after), EDT_OFFSET_SECS);
    }

    #[test]
    fn dst_ends_first_sunday_in_november() {
        // 2026-11-01 is the first Sunday. 06:00 UTC is 01:00 EST.
        let before = Utc
            .with_ymd_and_hms(2026, 11, 1, 5, 59, 0)
            .single()
            .unwrap()
            .timestamp();
        let after = Utc
            .with_ymd_and_hms(2026, 11, 1, 6, 0, 0)
            .single()
            .unwrap()
            .timestamp();
        assert_eq!(florida_offset_seconds(before), EDT_OFFSET_SECS);
        assert_eq!(florida_offset_seconds(after), EST_OFFSET_SECS);
    }

    #[test]
    fn night_covers_florida_late_evening_and_early_morning() {
        let late = unix_at_florida_minute(2026, 12, 26, 22 * 60).expect("22:00");
        let dawn = unix_at_florida_minute(2026, 12, 26, 5 * 60 + 59).expect("05:59");
        let morning = unix_at_florida_minute(2026, 12, 26, 6 * 60).expect("06:00");
        assert!(is_florida_night(late));
        assert!(is_florida_night(dawn));
        assert!(!is_florida_night(morning));
        assert_eq!(florida_daylight(late), 0.0);
        assert!(florida_daylight(morning) < 0.1);
        let noon = unix_at_florida_minute(2026, 12, 26, 12 * 60).expect("noon");
        assert_eq!(florida_daylight(noon), 1.0);
        assert!(florida_sun_elevation_deg(noon) > 50.0);
        assert!(florida_sun_elevation_deg(late) < 0.0);
    }

    #[test]
    fn florida_week_starts_on_monday() {
        let monday = unix_at_florida_minute(2026, 12, 28, 8 * 60).expect("monday");
        let sunday = unix_at_florida_minute(2026, 12, 27, 23 * 60).expect("sunday");
        assert_eq!(florida_weekday_monday0(monday), 0);
        assert_eq!(florida_weekday_monday0(sunday), 6);
        assert_eq!(florida_week_monday(monday), florida_civil_day(monday));
        assert_eq!(florida_week_monday(sunday), florida_civil_day(monday) - 7);
    }
}
