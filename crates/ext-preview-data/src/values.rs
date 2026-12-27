//! The values of a Parquet file as text.

use std::fmt::Write as _;

use parquet::basic::{ConvertedType, LogicalType, TimeUnit, Type as Physical};
use parquet::data_type::{ByteArray, Decimal, Int96};
use parquet::schema::types::Type;

use crate::records::MAX_NESTED;
use crate::table::{MAX_CELL, format_size};

/// The day the calendar of `INT96` calls 1 January 1970.
const EPOCH: i64 = 2_440_588;

const DAY: i128 = 86_400;

/// The most digits a decimal is written with, and the bytes that hold them.
const MAX_DIGITS: i32 = 76;
const MAX_DECIMAL: usize = 32;

/// A value as it is stored.
#[derive(Debug, Clone)]
pub(crate) enum Value {
    Bool(bool),
    Int(i32),
    Long(i64),
    Int96(Int96),
    Float(f32),
    Double(f64),
    Bytes(ByteArray),
}

/// What the values of a column mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Meaning {
    /// Nothing but what they are stored as.
    Plain,
    Unsigned,
    Text,
    Decimal {
        precision: i32,
        scale: i32,
    },
    Date,
    /// How many of the unit make a second.
    Time(u32),
    /// The same, and whether it is in universal time.
    Timestamp(u32, bool),
    Uuid,
    Half,
}

impl Meaning {
    /// What the values of a column of type `column` mean.
    pub(crate) fn of(column: &Type) -> Self {
        let info = column.get_basic_info();
        let per_second = |unit: &TimeUnit| match unit {
            TimeUnit::MILLIS => 1000,
            TimeUnit::MICROS => 1_000_000,
            TimeUnit::NANOS => 1_000_000_000,
        };
        match info.logical_type_ref() {
            Some(LogicalType::Time(time)) => return Self::Time(per_second(&time.unit)),
            Some(LogicalType::Timestamp(time)) => {
                return Self::Timestamp(per_second(&time.unit), time.is_adjusted_to_u_t_c);
            }
            Some(LogicalType::Uuid) => return Self::Uuid,
            Some(LogicalType::Float16) => return Self::Half,
            _ => {}
        }
        match info.converted_type() {
            ConvertedType::UTF8 | ConvertedType::ENUM | ConvertedType::JSON => Self::Text,
            ConvertedType::DECIMAL => Self::Decimal {
                precision: column.get_precision(),
                scale: column.get_scale(),
            },
            ConvertedType::DATE => Self::Date,
            ConvertedType::TIME_MILLIS => Self::Time(1000),
            ConvertedType::TIME_MICROS => Self::Time(1_000_000),
            ConvertedType::TIMESTAMP_MILLIS => Self::Timestamp(1000, true),
            ConvertedType::TIMESTAMP_MICROS => Self::Timestamp(1_000_000, true),
            ConvertedType::UINT_8
            | ConvertedType::UINT_16
            | ConvertedType::UINT_32
            | ConvertedType::UINT_64 => Self::Unsigned,
            _ => Self::Plain,
        }
    }

    /// The name of the type, for the schema in File info.
    pub(crate) fn name(self, stored: Physical) -> String {
        let unit = |per_second: u32| match per_second {
            1000 => "ms",
            1_000_000 => "us",
            _ => "ns",
        };
        match self {
            Self::Plain => match stored {
                Physical::BOOLEAN => "boolean",
                Physical::INT32 => "int32",
                Physical::INT64 => "int64",
                Physical::INT96 => "timestamp(ns)",
                Physical::FLOAT => "float",
                Physical::DOUBLE => "double",
                Physical::BYTE_ARRAY | Physical::FIXED_LEN_BYTE_ARRAY => "binary",
            }
            .to_owned(),
            Self::Unsigned if stored == Physical::INT32 => "uint32".to_owned(),
            Self::Unsigned => "uint64".to_owned(),
            Self::Text => "string".to_owned(),
            Self::Decimal { precision, scale } => format!("decimal({precision}, {scale})"),
            Self::Date => "date".to_owned(),
            Self::Time(per_second) => format!("time({})", unit(per_second)),
            Self::Timestamp(per_second, false) => format!("timestamp({})", unit(per_second)),
            Self::Timestamp(per_second, true) => format!("timestamp({}, UTC)", unit(per_second)),
            Self::Uuid => "uuid".to_owned(),
            Self::Half => "float16".to_owned(),
        }
    }

    /// Writes `value`. `quoted`: within a list or a group, where a text
    /// stands in quotation marks.
    pub(crate) fn write(self, value: &Value, quoted: bool, out: &mut String) {
        // Writing to a string never fails.
        let _ = match (self, value) {
            (_, Value::Bool(value)) => write!(out, "{value}"),
            (_, Value::Float(value)) => write!(out, "{value:?}"),
            (_, Value::Double(value)) => write!(out, "{value:?}"),
            (_, Value::Int96(value)) => {
                write_int96(value, out);
                Ok(())
            }
            (Self::Decimal { precision, scale }, value) => {
                let decimal = match value {
                    Value::Int(value) => Decimal::from_i32(*value, precision, scale),
                    Value::Long(value) => Decimal::from_i64(*value, precision, scale),
                    Value::Bytes(value) => Decimal::from_bytes(value.clone(), precision, scale),
                    _ => return,
                };
                let shown = decimal.data().len() <= MAX_DECIMAL
                    && (0..=MAX_DIGITS).contains(&scale)
                    && precision >= scale;
                if shown {
                    // Without places after it the point stays.
                    let text = parquet::record::Field::Decimal(decimal).to_string();
                    out.push_str(text.trim_end_matches('.'));
                    Ok(())
                } else {
                    out.push_str(&format_size(decimal.data().len() as u64));
                    Ok(())
                }
            }
            (_, Value::Int(value)) => {
                self.write_number(i64::from(*value), u64::from(value.cast_unsigned()), out);
                Ok(())
            }
            (_, Value::Long(value)) => {
                self.write_number(*value, value.cast_unsigned(), out);
                Ok(())
            }
            (_, Value::Bytes(value)) => {
                self.write_bytes(value.data(), quoted, out);
                Ok(())
            }
        };
    }

    fn write_number(self, value: i64, unsigned: u64, out: &mut String) {
        let wide = i128::from(value);
        let _ = match self {
            Self::Unsigned => write!(out, "{unsigned}"),
            Self::Date => {
                write_date(value, out);
                Ok(())
            }
            Self::Time(per_second) if (0..DAY * i128::from(per_second)).contains(&wide) => {
                write_time(wide, per_second, out);
                Ok(())
            }
            Self::Timestamp(per_second, utc) => {
                write_moment(wide, per_second, out);
                if utc {
                    out.push('Z');
                }
                Ok(())
            }
            _ => write!(out, "{value}"),
        };
    }

    fn write_bytes(self, bytes: &[u8], quoted: bool, out: &mut String) {
        match (self, bytes) {
            // What is longer than the whole cell is cut there anyway.
            (Self::Text, _) if quoted => {
                let start = &bytes[..bytes.len().min(MAX_NESTED)];
                write_quoted(&String::from_utf8_lossy(start), out);
            }
            (Self::Text, _) if bytes.len() <= MAX_CELL => {
                out.push_str(&String::from_utf8_lossy(bytes));
            }
            (Self::Uuid, _) if bytes.len() == 16 => {
                for (index, byte) in bytes.iter().enumerate() {
                    if matches!(index, 4 | 6 | 8 | 10) {
                        out.push('-');
                    }
                    let _ = write!(out, "{byte:02x}");
                }
            }
            (Self::Half, &[low, high]) => {
                let _ = write!(out, "{:?}", half(u16::from_le_bytes([low, high])));
            }
            _ => out.push_str(&format_size(bytes.len() as u64)),
        }
    }
}

/// A text in quotation marks, as JSON writes it.
pub(crate) fn write_quoted(text: &str, out: &mut String) {
    out.push('"');
    for letter in text.chars() {
        match letter {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            letter if letter.is_control() => {
                let _ = write!(out, "\\u{:04x}", u32::from(letter));
            }
            letter => out.push(letter),
        }
    }
    out.push('"');
}

/// A number of 16 bits: a sign, 5 bits of exponent, 10 of fraction.
fn half(bits: u16) -> f32 {
    let (exponent, fraction) = (i32::from(bits >> 10 & 31), f32::from(bits & 1023));
    let size = match exponent {
        0 => fraction / 1024.0 * 2f32.powi(-14),
        31 if fraction == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        _ => (1.0 + fraction / 1024.0) * 2f32.powi(exponent - 15),
    };
    if bits >> 15 == 1 { -size } else { size }
}

/// A day, counted from 1 January 1970, as year, month and day.
fn write_date(days: i64, out: &mut String) {
    // Howard Hinnant's `civil_from_days`, in years that begin in March.
    let days = days.saturating_add(719_468);
    let era = days.div_euclid(146_097);
    let day = days.rem_euclid(146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + i64::from(month <= 2);
    let _ = write!(out, "{year:04}-{month:02}-{day:02}");
}

/// A time of the day, with the parts of a second where it has some.
fn write_time(time: i128, per_second: u32, out: &mut String) {
    let per_second = i128::from(per_second);
    let (seconds, part) = (time / per_second, time % per_second);
    let (hours, minutes) = (seconds / 3600, seconds / 60 % 60);
    let _ = write!(out, "{hours:02}:{minutes:02}:{:02}", seconds % 60);
    if part > 0 {
        let digits = match per_second {
            1000 => 3,
            1_000_000 => 6,
            _ => 9,
        };
        let _ = write!(out, ".{part:0digits$}");
    }
}

/// A moment, counted from the beginning of 1970.
fn write_moment(moment: i128, per_second: u32, out: &mut String) {
    let day = DAY * i128::from(per_second);
    write_date(
        i64::try_from(moment.div_euclid(day)).unwrap_or(i64::MAX),
        out,
    );
    out.push(' ');
    write_time(moment.rem_euclid(day), per_second, out);
}

/// A moment as Impala and old versions of Spark write it: nanoseconds of the
/// day, then the day.
fn write_int96(value: &Int96, out: &mut String) {
    if let &[low, high, day] = value.data() {
        let time = u64::from(high) << 32 | u64::from(low);
        let day = i128::from(i64::from(day) - EPOCH);
        let moment = day * DAY * 1_000_000_000 + i128::from(time.cast_signed());
        write_moment(moment, 1_000_000_000, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(meaning: Meaning, value: &Value) -> String {
        let mut out = String::new();
        meaning.write(value, false, &mut out);
        out
    }

    #[test]
    fn dates_and_times_are_written_out() {
        for (days, date) in [
            (0, "1970-01-01"),
            (-1, "1969-12-31"),
            (11_016, "2000-02-29"),
            (20_764, "2026-11-07"),
            (-719_529, "-001-12-31"),
        ] {
            assert_eq!(shown(Meaning::Date, &Value::Int(days)), date);
        }
        for (meaning, value, text) in [
            (
                Meaning::Timestamp(1000, true),
                -1,
                "1969-12-31 23:59:59.999Z",
            ),
            (
                Meaning::Timestamp(1_000_000, false),
                1_500_000,
                "1970-01-01 00:00:01.500000",
            ),
            (Meaning::Time(1000), 86_399_000, "23:59:59"),
            // No time of a day.
            (Meaning::Time(1000), 86_400_000, "86400000"),
            (Meaning::Unsigned, -1, "18446744073709551615"),
        ] {
            assert_eq!(shown(meaning, &Value::Long(value)), text);
        }
        // The farthest there is still comes out.
        for value in [i64::MIN, i64::MAX] {
            assert_ne!(
                shown(Meaning::Timestamp(1000, false), &Value::Long(value)),
                ""
            );
            assert_ne!(shown(Meaning::Date, &Value::Long(value)), "");
        }
        let mut moment = Int96::new();
        moment.set_data(1_000_000_000, 0, 2_440_589);
        assert_eq!(
            shown(Meaning::Plain, &Value::Int96(moment)),
            "1970-01-02 00:00:01"
        );
    }

    #[test]
    fn decimals_keep_their_digits() {
        let decimal = |precision, scale| Meaning::Decimal { precision, scale };
        assert_eq!(shown(decimal(9, 2), &Value::Int(-5)), "-0.05");
        assert_eq!(shown(decimal(18, 0), &Value::Long(1204)), "1204");
        let bytes = Value::Bytes(ByteArray::from(vec![0xff, 0x00]));
        assert_eq!(shown(decimal(5, 1), &bytes), "-25.6");
        // A scale nobody could read, and a number of a thousand bytes.
        assert_eq!(shown(decimal(i32::MAX, i32::MAX), &bytes), "2 B");
        let long = Value::Bytes(ByteArray::from(vec![1; 1024]));
        assert_eq!(shown(decimal(9, 2), &long), "1.0 KiB");
    }

    #[test]
    fn bytes_are_text_a_number_or_their_size() {
        let bytes = |bytes: &[u8]| Value::Bytes(ByteArray::from(bytes));
        assert_eq!(shown(Meaning::Text, &bytes(b"a\xffb")), "a\u{fffd}b");
        assert_eq!(shown(Meaning::Plain, &bytes(b"abc")), "3 B");
        assert_eq!(shown(Meaning::Half, &bytes(&[0, 0xc0])), "-2.0");
        assert_eq!(shown(Meaning::Half, &bytes(&[1, 0])), "5.9604645e-8");
        assert_eq!(
            shown(Meaning::Uuid, &bytes(&[0xab; 16])),
            "abababab-abab-abab-abab-abababababab"
        );
        let mut out = String::new();
        Meaning::Text.write(&bytes(b"\"\\\n\x01"), true, &mut out);
        assert_eq!(out, r#""\"\\\n\u0001""#);
    }
}
