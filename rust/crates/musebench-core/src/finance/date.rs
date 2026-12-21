//! UTC proleptic Gregorian calendar; no locale, clock or timezone access.
use super::FinanceError;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CalendarDate {
    pub year: u16,
    pub month: u8,
    pub day: u8,
}

pub(crate) fn invalid_date() -> FinanceError {
    FinanceError::new("Dates must be valid YYYY-MM-DD dates.")
}

pub(crate) fn days_in_month(year: u16, month: u8) -> u8 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(400) || (year.is_multiple_of(4) && !year.is_multiple_of(100)) => {
            29
        }
        2 => 28,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => 0,
    }
}

pub(crate) fn parse_date(text: &str) -> Result<CalendarDate, FinanceError> {
    let b = text.as_bytes();
    if b.len() != 10
        || b[4] != b'-'
        || b[7] != b'-'
        || !b
            .iter()
            .enumerate()
            .all(|(i, byte)| i == 4 || i == 7 || byte.is_ascii_digit())
    {
        return Err(invalid_date());
    }
    let part = |start, end| {
        b[start..end]
            .iter()
            .fold(0_u16, |n, b| n * 10 + u16::from(b - b'0'))
    };
    let date = CalendarDate {
        year: part(0, 4),
        month: part(5, 7) as u8,
        day: part(8, 10) as u8,
    };
    if date.day == 0 || date.day > days_in_month(date.year, date.month) {
        return Err(invalid_date());
    }
    Ok(date)
}

pub fn finance_date(value: &Value) -> Result<String, FinanceError> {
    let text = value.as_str().ok_or_else(invalid_date)?;
    parse_date(text)?;
    Ok(text.into())
}
