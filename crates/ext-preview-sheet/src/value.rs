//! The values of cells as text. A value reads the same whichever format it
//! comes from: numbers unrounded with a point, dates as `2026-12-25`, times
//! as `14:30:00`.

/// The first day number after 9999-12-31, the last date a workbook knows.
pub(crate) const LAST_DAY: f64 = 2_958_466.0;

const MS_PER_DAY: f64 = 86_400_000.0;

/// How many days later the days start that are counted from 1904.
const DAYS_TO_1904: f64 = 1462.0;

/// 1970-01-01 as a day number.
const DAY_OF_1970: i64 = 25_569;

/// The longest time, in days, of a cell that shows times of day: 240,000
/// hours. As a date the number is one of 1927.
const LONGEST: f64 = 10_000.0;

/// What a number in a cell means, by the format of the cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    /// A number.
    #[default]
    Number,
    /// A date, with the time or without.
    Date,
    /// A time without a date: `hh:mm`.
    Time,
    /// A length of time for certain: `[h]:mm`.
    Length,
}

impl Kind {
    /// The kind a number format makes of a number: `yyyy-mm-dd` a date,
    /// `hh:mm` a time. The part for positive numbers counts, which is the
    /// first one.
    #[must_use]
    pub fn of(format: &str) -> Self {
        let mut chars = format.chars().peekable();
        let (mut date, mut month, mut time, mut length, mut days) = (false, false, false, false, 0);
        while let Some(c) = chars.next() {
            days = if matches!(c, 'a' | 'A') { days + 1 } else { 0 };
            match c.to_ascii_lowercase() {
                ';' => break,
                '"' => while chars.next().is_some_and(|c| c != '"') {},
                // One character as it is, its width, or repeated.
                '\\' | '_' | '*' => {
                    chars.next();
                }
                // `[h]` counts the hours; `[Red]` and `[$-409]` are none of
                // it.
                '[' => {
                    let inside: String = chars.by_ref().take_while(|c| *c != ']').collect();
                    let inside = inside.to_ascii_lowercase();
                    length |= ['h', 'm', 's']
                        .iter()
                        .any(|unit| !inside.is_empty() && inside.chars().all(|c| c == *unit));
                }
                'g' if chars
                    .clone()
                    .take(6)
                    .collect::<String>()
                    .eq_ignore_ascii_case("eneral") =>
                {
                    chars.nth(5);
                }
                // `0.00E+00` has an exponent, `e` alone is a year.
                'e' if matches!(chars.peek(), Some('+' | '-')) => {}
                // `aaa` is the day of the week, `AM/PM` has one.
                'a' if days == 3 => date = true,
                'y' | 'd' | 'b' | 'e' | 'g' => date = true,
                'h' | 's' => time = true,
                // Months, or minutes beside hours or seconds.
                'm' if days == 0 => month = true,
                _ => {}
            }
        }
        if length {
            Self::Length
        } else if date || month && !time {
            Self::Date
        } else if time {
            Self::Time
        } else {
            Self::Number
        }
    }

    /// The kind of a number format that has a number only, one of those
    /// every Excel knows.
    #[must_use]
    pub fn built_in(format: u32) -> Self {
        match format {
            18..=21 | 45 | 47 => Self::Time,
            46 => Self::Length,
            14..=17 | 22 | 27..=36 | 50..=58 => Self::Date,
            _ => Self::Number,
        }
    }

    /// The text of a number of this kind; `is_1904` for a workbook that
    /// counts the days from 1904.
    #[must_use]
    pub fn text(self, value: f64, is_1904: bool) -> String {
        match self {
            Self::Number => number(value),
            Self::Date => excel_date(value, is_1904),
            // The time of a date, such as that of the last calculation, of
            // which the cell shows the time only: it is shown whole.
            Self::Time if value > LONGEST => excel_date(value, is_1904),
            Self::Time | Self::Length => excel_time(value),
        }
    }
}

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

/// A time of day or a length of time, in days, as hours, minutes and
/// seconds.
fn excel_time(days: f64) -> String {
    if days.is_nan() || days.abs() > LAST_DAY {
        return number(days);
    }
    let ms = (days.abs() * MS_PER_DAY).round();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let ms = ms as u64;
    let sign = if days < 0.0 && ms > 0 { "-" } else { "" };
    format!("{sign}{}", clock_of(ms))
}

/// Milliseconds as [`clock`] writes them.
fn clock_of(ms: u64) -> String {
    clock(ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

/// A date or a time of an Excel workbook, which holds it as a number of
/// days: the date, the time where there is one, and the time alone for less
/// than a day. A number that is no date stays a number.
#[must_use]
pub fn excel_date(days: f64, is_1904: bool) -> String {
    let first = if is_1904 { DAYS_TO_1904 } else { 0.0 };
    if !(0.0..LAST_DAY - first).contains(&days) {
        return number(days);
    }
    if days < 1.0 {
        return excel_time(days);
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let ms = ((days + first) * MS_PER_DAY).round() as u64;
    let (day, ms) = (ms / 86_400_000, ms % 86_400_000);
    let date = date_of(i64::try_from(day).unwrap_or(0));
    if ms == 0 {
        date
    } else {
        format!("{date} {}", clock_of(ms))
    }
}

/// The date of a day number: 1 is 1900-01-01, and 60 the 29th of February
/// of that year, which there never was.
fn date_of(day: i64) -> String {
    if day == 60 {
        return "1900-02-29".to_owned();
    }
    let day = day - DAY_OF_1970 + i64::from(day < 60);
    // By years that begin in March and eras of 400 of them, each of which
    // has as many days.
    let from_era = day + 719_468;
    let era = from_era.div_euclid(146_097);
    let day = from_era.rem_euclid(146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// A date as ISO 8601 writes it, `2026-12-25T14:30:00`, in the form of
/// [`excel_date`] and rounded to milliseconds as there; anything else as it
/// is.
#[must_use]
pub fn iso_date(text: &str) -> String {
    let read = || -> Option<String> {
        let (date, time) = text.trim_end_matches('Z').split_once('T')?;
        let mut parts = time.split(':');
        let mut part = || parts.next()?.parse::<f64>().ok();
        let seconds = part()? * 3600.0 + part()? * 60.0 + part()?;
        if !(0.0..=86_400.0).contains(&seconds) {
            return None;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let ms = (seconds * 1000.0).round() as u64;
        Some(match ms {
            0 => date.to_owned(),
            86_400_000.. => next_day(date)?,
            _ => format!("{date} {}", clock_of(ms)),
        })
    };
    read().unwrap_or_else(|| text.to_owned())
}

/// The day after `date`, for a time that rounds up to midnight.
fn next_day(date: &str) -> Option<String> {
    let mut parts = date.split('-').map(|part| part.parse::<u32>().ok());
    let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
    let leap = year.is_multiple_of(4) && !year.is_multiple_of(100) || year.is_multiple_of(400);
    let length = match month {
        2 => 28 + u32::from(leap),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    let (year, month, day) = match (month, day) {
        (12, 31) => (year.checked_add(1)?, 1, 1),
        (month, day) if day >= length => (year, month.checked_add(1)?, 1),
        (month, day) => (year, month, day + 1),
    };
    Some(format!("{year:04}-{month:02}-{day:02}"))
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
    days().map_or_else(|| text.to_owned(), |days| Kind::Time.text(days, false))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let date = |days| excel_date(days, false);
        assert_eq!(date(46_381.0), "2026-12-25");
        assert_eq!(date(46_381.0 + 14.5 / 24.0), "2026-12-25 14:30:00");
        assert_eq!(date(0.5), "12:00:00");
        assert_eq!(date(0.5 + 0.25 / 86_400.0), "12:00:00.25");
        assert_eq!(date(-1.0), "-1");
        assert_eq!(date(1e30), "1E30");
        assert_eq!(date(f64::NAN), "NaN");
        for (day, text) in [
            (1.0, "1900-01-01"),
            (59.0, "1900-02-28"),
            (60.0, "1900-02-29"),
            (61.0, "1900-03-01"),
            (36_584.0, "2000-02-28"),
            (36_585.0, "2000-02-29"),
            (36_586.0, "2000-03-01"),
            (73_109.0, "2100-02-28"),
            (73_110.0, "2100-03-01"),
            (2_958_465.0, "9999-12-31"),
            (2_958_466.0, "2958466"),
            // Rounded up to the next day.
            (45_657.999_999_999_9, "2025-01-01"),
        ] {
            assert_eq!(date(day), text);
        }
        assert_eq!(excel_date(1.0, true), "1904-01-02");
        assert_eq!(excel_date(2_957_003.0, true), "9999-12-31");
        assert_eq!(excel_date(2_957_004.0, true), "2957004");
    }

    #[test]
    fn times_count_the_hours() {
        let text = |days| Kind::Time.text(days, false);
        assert_eq!(text(0.5), "12:00:00");
        assert_eq!(text(1.0), "24:00:00");
        assert_eq!(text(30.25 / 24.0), "30:15:00");
        assert_eq!(text(-0.5), "-12:00:00");
        assert_eq!(text(9000.0), "216000:00:00");
        assert_eq!(Kind::Length.text(12_000.0, false), "288000:00:00");
        // The time of a date.
        assert_eq!(text(46_381.5), "2026-12-25 12:00:00");
        assert_eq!(Kind::Time.text(44_919.0, true), "2026-12-25");
        assert_eq!(text(1e300), "1E300");
        assert_eq!(text(-1e300), "-1E300");
        assert_eq!(text(f64::INFINITY), "inf");
    }

    #[test]
    fn the_format_tells_dates_and_times_from_numbers() {
        for (format, kind) in [
            ("General", Kind::Number),
            ("", Kind::Number),
            ("0.00E+00", Kind::Number),
            ("#,##0.00 \"days\"", Kind::Number),
            ("[Red]#,##0;[Blue]-yyyy", Kind::Number),
            ("_d0*h\\s", Kind::Number),
            ("[$€-407] #,##0", Kind::Number),
            ("@", Kind::Number),
            ("yyyy-mm-dd", Kind::Date),
            ("[$-409]d-mmm-yy;@", Kind::Date),
            ("mmm", Kind::Date),
            ("aaa", Kind::Date),
            ("ge", Kind::Date),
            ("dd/mm/yyyy hh:mm", Kind::Date),
            ("hh:mm", Kind::Time),
            ("h:mm AM/PM", Kind::Time),
            ("[$-F400]h:mm:ss\\ AM/PM", Kind::Time),
            ("mm:ss.0", Kind::Time),
            ("[h]:mm:ss", Kind::Length),
            ("[mm]", Kind::Length),
        ] {
            assert_eq!(Kind::of(format), kind, "{format}");
        }
        assert_eq!(Kind::built_in(14), Kind::Date);
        assert_eq!(Kind::built_in(20), Kind::Time);
        assert_eq!(Kind::built_in(9), Kind::Number);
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
        assert_eq!(iso_date("2026-12-25T10:00:00Z"), "2026-12-25 10:00:00");
        // As fine as the other formats have it, which may be the next day.
        assert_eq!(
            iso_date("2026-12-25T00:00:10.12346"),
            "2026-12-25 00:00:10.123"
        );
        for (text, day) in [
            ("2026-12-25T23:59:59.99999", "2026-12-26"),
            ("2026-12-31T23:59:59.99999", "2027-01-01"),
            ("2026-02-28T23:59:59.99999", "2026-03-01"),
            ("2028-02-28T23:59:59.99999", "2028-02-29"),
        ] {
            assert_eq!(iso_date(text), day);
        }
        assert_eq!(iso_date("2026-12-25Tsoon"), "2026-12-25Tsoon");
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
