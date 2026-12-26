//! The values of cells as text. A value reads the same whichever format it
//! comes from: numbers unrounded with a point, dates as `2026-12-25`, times
//! as `14:30:00`.

use calamine::ExcelDateTime;

/// The first day number after 9999-12-31, the last date a workbook knows.
const LAST_DAY: f64 = 2_958_466.0;

const MS_PER_DAY: f64 = 86_400_000.0;

/// A number as the file holds it, neither rounded nor grouped. Very large
/// and very small ones are written with an exponent.
#[must_use]
pub fn number(value: f64) -> String {
    let size = value.abs();
    if value == 0.0 {
        "0".to_owned()
    } else if size.is_finite() && !(1e-7..1e21).contains(&size) {
        format!("{value:E}")
    } else {
        value.to_string()
    }
}

/// `TRUE` or `FALSE`.
#[must_use]
pub fn boolean(value: bool) -> &'static str {
    if value { "TRUE" } else { "FALSE" }
}

/// Hours, minutes and seconds, with the milliseconds where there are any.
fn clock(hours: u64, minutes: u64, seconds: u64, ms: u64) -> String {
    let mut text = format!("{hours:02}:{minutes:02}:{seconds:02}");
    if ms > 0 {
        text.push_str(format!(".{ms:03}").trim_end_matches('0'));
    }
    text
}

/// A length of time, in days, as hours, minutes and seconds.
fn duration(days: f64) -> String {
    let ms = (days.abs() * MS_PER_DAY).round();
    // More than that is no length of time.
    if !ms.is_finite() || ms > LAST_DAY * MS_PER_DAY {
        return number(days);
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let ms = ms as u64;
    let sign = if days < 0.0 && ms > 0 { "-" } else { "" };
    let text = clock(ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000);
    format!("{sign}{text}")
}

/// A date or a time of an Excel workbook, which holds it as a number of
/// days: the date, the time where there is one, and the time alone for less
/// than a day. A number that is no date stays a number.
#[must_use]
pub fn excel_date(value: &ExcelDateTime) -> String {
    let days = value.as_f64();
    if value.is_duration() {
        return duration(days);
    }
    if !(0.0..LAST_DAY).contains(&days) {
        return number(days);
    }
    if days < 1.0 {
        return duration(days);
    }
    let (year, month, day, hours, minutes, seconds, ms) = value.to_ymd_hms_milli();
    let date = format!("{year:04}-{month:02}-{day:02}");
    if (hours, minutes, seconds, ms) == (0, 0, 0, 0) {
        date
    } else {
        let time = clock(hours.into(), minutes.into(), seconds.into(), ms.into());
        format!("{date} {time}")
    }
}

/// A date as ISO 8601 writes it, `2026-12-25T14:30:00`, in the form of
/// [`excel_date`].
#[must_use]
pub fn iso_date(text: &str) -> String {
    let Some((date, time)) = text.split_once('T') else {
        return text.to_owned();
    };
    let time = if time.contains('.') {
        time.trim_end_matches('0').trim_end_matches('.')
    } else {
        time
    };
    if time == "00:00:00" {
        date.to_owned()
    } else {
        format!("{date} {time}")
    }
}

/// A length of time as ISO 8601 writes it, `PT14H30M00S`, in the form of
/// [`excel_date`]; anything else as it is.
#[must_use]
pub fn iso_duration(text: &str) -> String {
    let days = || -> Option<f64> {
        let (negative, rest) = text
            .strip_prefix('-')
            .map_or((false, text), |rest| (true, rest));
        let mut rest = rest.strip_prefix('P')?;
        let mut in_time = false;
        let mut seconds = 0.0;
        while !rest.is_empty() {
            if let Some(time) = rest.strip_prefix('T') {
                in_time = true;
                rest = time;
                continue;
            }
            let end = rest.find(|c: char| !c.is_ascii_digit() && c != '.')?;
            let count: f64 = rest[..end].parse().ok()?;
            let unit = rest[end..].chars().next()?;
            seconds += count
                * match (unit, in_time) {
                    ('D', false) => 86_400.0,
                    ('H', true) => 3600.0,
                    ('M', true) => 60.0,
                    ('S', true) => 1.0,
                    _ => return None,
                };
            rest = &rest[end + unit.len_utf8()..];
        }
        let days = seconds / 86_400.0;
        Some(if negative { -days } else { days })
    };
    days().map_or_else(|| text.to_owned(), duration)
}

#[cfg(test)]
mod tests {
    use super::*;
    use calamine::ExcelDateTimeType;

    #[test]
    fn numbers_are_neither_rounded_nor_grouped() {
        for (value, text) in [
            (0.0, "0"),
            (-0.0, "0"),
            (1200.5, "1200.5"),
            (-3.0, "-3"),
            (12_345_678_901.0, "12345678901"),
            (0.1 + 0.2, "0.30000000000000004"),
            (1e-9, "1E-9"),
            (1.5e300, "1.5E300"),
        ] {
            assert_eq!(number(value), text);
        }
    }

    #[test]
    fn dates_show_as_dates_and_what_is_none_as_the_number() {
        let date = |days| {
            excel_date(&ExcelDateTime::new(
                days,
                ExcelDateTimeType::DateTime,
                false,
            ))
        };
        assert_eq!(date(46_381.0), "2026-12-25");
        assert_eq!(date(46_381.0 + 14.5 / 24.0), "2026-12-25 14:30:00");
        assert_eq!(date(0.5), "12:00:00");
        assert_eq!(date(0.5 + 0.25 / 86_400.0), "12:00:00.25");
        assert_eq!(date(-1.0), "-1");
        assert_eq!(date(1e30), "1E30");
        assert_eq!(date(f64::NAN), "NaN");
        let since_1904 = ExcelDateTime::new(1.0, ExcelDateTimeType::DateTime, true);
        assert_eq!(excel_date(&since_1904), "1904-01-02");
    }

    #[test]
    fn lengths_of_time_count_the_hours() {
        let length = |days| {
            excel_date(&ExcelDateTime::new(
                days,
                ExcelDateTimeType::TimeDelta,
                false,
            ))
        };
        assert_eq!(length(30.25 / 24.0), "30:15:00");
        assert_eq!(length(-0.5), "-12:00:00");
        assert_eq!(length(1e300), "1E300");
    }

    #[test]
    fn iso_dates_and_times_read_as_the_others_do() {
        assert_eq!(iso_date("2026-12-25"), "2026-12-25");
        assert_eq!(iso_date("2026-12-25T00:00:00"), "2026-12-25");
        assert_eq!(iso_date("2026-12-25T08:05:30"), "2026-12-25 08:05:30");
        assert_eq!(
            iso_date("2026-12-25T08:05:30.250000000"),
            "2026-12-25 08:05:30.25"
        );
        assert_eq!(iso_date("2026-12-25T10:00:00.000"), "2026-12-25 10:00:00");
        assert_eq!(iso_duration("PT14H30M00S"), "14:30:00");
        assert_eq!(iso_duration("PT30H15M00S"), "30:15:00");
        assert_eq!(iso_duration("P1DT1H"), "25:00:00");
        assert_eq!(iso_duration("-PT0H5M0.5S"), "-00:05:00.5");
        for odd in ["", "P", "PT", "soon", "PT5", "P5é", "PTéM", "-"] {
            let shown = iso_duration(odd);
            assert!(shown == odd || shown == "00:00:00", "{odd}: {shown}");
        }
    }
}
