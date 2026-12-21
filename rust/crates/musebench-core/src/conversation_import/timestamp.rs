//! JavaScript epoch seconds and unambiguous exported date strings.
//! Local wall times without an offset cannot be recovered in this portable reader.
use crate::finance::money::js_whitespace;
use chrono::{DateTime, Datelike, NaiveDate, Timelike, Utc};
use regex::Regex;
use serde_json::Value;
use std::sync::OnceLock;

const MAX_MS: i64 = 8_640_000_000_000_000;
const DAY_MS: i64 = 86_400_000;
const ERA_MS: i64 = 146_097 * DAY_MS;

pub(super) fn date(value: &Value) -> Option<String> {
    let ms = if let Some(seconds) = value.as_f64() {
        let ms = seconds * 1_000.0;
        if !ms.is_finite() || ms.abs() > MAX_MS as f64 {
            return None;
        }
        ms.trunc() as i64
    } else {
        let text = value.as_str()?.trim_matches(js_whitespace);
        iso_millis(text).or_else(|| {
            DateTime::parse_from_rfc2822(text).ok().map(|date| date.timestamp_millis())
        })?
    };
    if !(-MAX_MS..=MAX_MS).contains(&ms) {
        return None;
    }
    // Gregorian dates repeat every 400 years. Fold into chrono's range so
    // Date.toISOString's signed six-digit years work up to either JS boundary.
    let date = DateTime::<Utc>::from_timestamp_millis(ms.rem_euclid(ERA_MS))?;
    let year = i64::from(date.year()) + ms.div_euclid(ERA_MS) * 400;
    let year = if (0..=9999).contains(&year) {
        format!("{year:04}")
    } else {
        format!("{year:+07}")
    };
    Some(format!(
        "{year}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        date.month(), date.day(), date.hour(), date.minute(), date.second(),
        date.timestamp_subsec_millis()
    ))
}

fn iso_millis(text: &str) -> Option<i64> {
    static ISO: OnceLock<Regex> = OnceLock::new();
    let iso = ISO.get_or_init(|| {
        Regex::new(concat!(
            r"^([0-9]{4}|[+-][0-9]{6})(?:-([0-9]{2})(?:-([0-9]{2}))?)?",
            r"(?:[Tt ]([0-9]{2}):([0-9]{2})(?::([0-9]{2})(?:\.([0-9]+))?)?",
            r"([zZ]|[+-][0-9]{2}:?[0-9]{2})|[zZ])?$"
        ))
        .expect("static ISO date pattern")
    });
    let parts = iso.captures(text)?;
    if &parts[1] == "-000000" {
        return None;
    }
    let year = parts[1].parse::<i32>().ok()?;
    let number = |i: usize, fallback: i64| {
        parts.get(i).map_or(Some(fallback), |v| v.as_str().parse::<i64>().ok())
    };
    let month = number(2, 1)?;
    let day = number(3, 1)?;
    let hour = number(4, 0)?;
    let minute = number(5, 0)?;
    let second = number(6, 0)?;
    let fraction = parts.get(7).map_or("", |digits| digits.as_str());
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 24
        || minute > 59
        || second > 59
        || (hour == 24 && (minute != 0 || second != 0 || fraction.bytes().any(|b| b != b'0')))
    {
        return None;
    }
    let millis = fraction.bytes().chain([b'0'; 3]).take(3)
        .fold(0i64, |n, b| n * 10 + i64::from(b - b'0'));
    let offset_minutes = match parts.get(8).map(|m| m.as_str()) {
        None | Some("Z" | "z") => 0,
        Some(zone) => {
            let hours = zone[1..3].parse::<i64>().ok()?;
            let minutes = zone[zone.len() - 2..].parse::<i64>().ok()?;
            if hours > 23 || minutes > 59 {
                return None;
            }
            let sign = if zone.starts_with('-') { -1 } else { 1 };
            sign * (60 * hours + minutes)
        }
    };
    // Date.parse permits the 29th through 31st to overflow short months.
    let era = (year - 2000).div_euclid(400);
    let first = NaiveDate::from_ymd_opt(year - era * 400, month as u32, 1)?
        .and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis();
    Some(first + i64::from(era) * ERA_MS + (day - 1) * DAY_MS
        + ((hour * 60 + minute - offset_minutes) * 60 + second) * 1000 + millis)
}
