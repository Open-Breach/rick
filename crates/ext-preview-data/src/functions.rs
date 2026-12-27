//! The functions of `SQLite` that can take hours for one value.
//!
//! `SQLite` looks at whether a query is still wanted only where its program
//! jumps, so nothing stops a function before it is done, nor a row of many
//! of them. Most read their values once. Those here compare each part of
//! one with each part of another, which for two texts of a megabyte is a
//! million million steps, and a column can be made of them that is worked
//! out as soon as its table is shown. So each of them is put in place of
//! its own name with a look at the token and at the lengths before it. The
//! work itself is still done by `SQLite`, on a connection without a file.

use std::ffi::{c_int, c_uint};
use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::functions::FunctionFlags;
use rusqlite::types::{Assign, ToSql, ValueRef};
use rusqlite::{Connection, Error, Result, ffi, params_from_iter};
use types::CancelToken;

/// The most steps: one length times the other. It takes about a second.
const MOST: usize = 1 << 29;

/// The names and how many values they take. The first two are compared.
const COSTLY: [(&str, c_int); 11] = [
    ("instr", 2),
    ("replace", 3),
    ("trim", 2),
    ("ltrim", 2),
    ("rtrim", 2),
    ("unhex", 2),
    ("like", 2),
    ("like", 3),
    ("glob", 2),
    ("json_patch", 2),
    ("jsonb_patch", 2),
];

/// What marks a text as JSON for the functions around it: a `J`.
const JSON: c_uint = 74;

/// Puts the functions of `helper`, which has no file, in place of those of
/// `connection`. They stop once `cancel` fires.
pub(crate) fn replace(
    connection: &Connection,
    helper: Connection,
    cancel: &CancelToken,
) -> Result<()> {
    let helper = Arc::new(Mutex::new(helper));
    let flags = FunctionFlags::SQLITE_UTF8
        | FunctionFlags::SQLITE_DETERMINISTIC
        | FunctionFlags::SQLITE_INNOCUOUS
        | FunctionFlags::SQLITE_RESULT_SUBTYPE;
    for (name, count) in COSTLY {
        let places = if count == 2 { "?, ?" } else { "?, ?, ?" };
        let sql = format!("SELECT {name}({places})");
        let (helper, cancel) = (Arc::clone(&helper), cancel.clone());
        connection.create_scalar_function(name, count, flags, move |values| {
            if cancel.is_cancelled() {
                return Err(error(ffi::SQLITE_INTERRUPT));
            }
            let values: Vec<_> = (0..values.len()).map(|at| values.get_raw(at)).collect();
            if let [ValueRef::Text(first), ValueRef::Text(second)] = values[..]
                && let Some(answer) = quick(name, first, second)
            {
                return Ok((answer, None));
            }
            if length(values[0]).saturating_mul(length(values[1])) > MOST {
                return Err(error(ffi::SQLITE_TOOBIG));
            }
            let helper = helper.lock().unwrap_or_else(PoisonError::into_inner);
            let answer = helper
                .prepare(&sql)?
                .query_row(params_from_iter(values), |row| {
                    row.get_ref(0).map(Answer::of)
                })?;
            Ok((answer, (name == "json_patch").then_some(JSON)))
        })?;
    }
    Ok(())
}

/// The two that views put to every row of a long table, without the helper,
/// for two texts as they mostly are. `instr` passes over them only once here.
fn quick(name: &str, first: &[u8], second: &[u8]) -> Option<Answer> {
    let (first, second) = (str::from_utf8(first).ok()?, str::from_utf8(second).ok()?);
    match name {
        "instr" => {
            let at = first.find(second);
            let place = at.map_or(0, |at| first[..at].chars().count() + 1);
            Some(Answer::Integer(i64::try_from(place).ok()?))
        }
        // `SQLite` ends both at a zero. The rest is too much here as well.
        "like"
            if !first.contains('\0')
                && !second.contains('\0')
                && first.len().saturating_mul(second.len()) <= MOST =>
        {
            Some(Answer::Integer(is_like(first, second).into()))
        }
        _ => None,
    }
}

/// Whether `text` is like `pattern`: `%` stands for any letters, `_` for one,
/// and only the letters of ASCII are the same in both cases.
fn is_like(pattern: &str, text: &str) -> bool {
    let after = |at: usize| text[at..].chars().next().map_or(at, |c| at + c.len_utf8());
    let (letters, wanted) = (text.as_bytes(), pattern.as_bytes());
    let (mut at, mut next) = (0, 0);
    // Behind the last `%`, and where the text goes on after its letters.
    let mut any = None;
    while at < text.len() {
        match wanted.get(next) {
            Some(b'%') => {
                next += 1;
                any = Some((next, at));
            }
            Some(b'_') => (next, at) = (next + 1, after(at)),
            Some(letter) if letter.eq_ignore_ascii_case(&letters[at]) => {
                (next, at) = (next + 1, at + 1);
            }
            _ => {
                // The `%` takes one letter more.
                let Some((behind, from)) = any else {
                    return false;
                };
                (next, at) = (behind, after(from));
                any = Some((next, at));
            }
        }
    }
    wanted[next..].iter().all(|letter| *letter == b'%')
}

fn error(code: c_int) -> Error {
    Error::SqliteFailure(ffi::Error::new(code), None)
}

/// The bytes of a value; a number is as good as nothing.
fn length(value: ValueRef<'_>) -> usize {
    match value {
        ValueRef::Text(bytes) | ValueRef::Blob(bytes) => bytes.len(),
        _ => 0,
    }
}

/// What a function gave. A text can be in an old encoding, so it stays as
/// its bytes.
enum Answer {
    Null,
    Integer(i64),
    Real(f64),
    Text(Vec<u8>),
    Blob(Vec<u8>),
}

impl Answer {
    fn of(value: ValueRef<'_>) -> Self {
        match value {
            ValueRef::Null => Self::Null,
            ValueRef::Integer(value) => Self::Integer(value),
            ValueRef::Real(value) => Self::Real(value),
            ValueRef::Text(text) => Self::Text(text.to_vec()),
            ValueRef::Blob(bytes) => Self::Blob(bytes.to_vec()),
        }
    }
}

impl ToSql for Answer {
    fn to_sql(&self, to: Assign) -> Result<()> {
        match self {
            Self::Null => ValueRef::Null,
            Self::Integer(value) => ValueRef::Integer(*value),
            Self::Real(value) => ValueRef::Real(*value),
            Self::Text(text) => ValueRef::Text(text),
            Self::Blob(bytes) => ValueRef::Blob(bytes),
        }
        .to_sql(to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_functions_give_what_those_of_sqlite_give() {
        let open = || Connection::open_in_memory().unwrap_or_else(|e| panic!("{e}"));
        let (plain, guarded) = (open(), open());
        replace(&guarded, open(), &CancelToken::new()).unwrap_or_else(|e| panic!("{e}"));
        for call in [
            "instr('größer', 'er')",
            "instr(x'00ff10', x'10')",
            "instr(12.5, '.')",
            "instr(1e300, 'e')",
            "instr(NULL, 'a')",
            "instr('', '')",
            "instr('abc', '')",
            "instr('', 'a')",
            "replace('a-b-c', '-', '')",
            "replace('abc', '', 'x')",
            "replace(105, 0, 'x')",
            "hex(replace(CAST(x'61fc62' AS TEXT), 'b', 'c'))",
            "trim('xxäyx', 'xy')",
            "ltrim('xxäx', 'x')",
            "rtrim('  a ', ' ')",
            "trim('  a ')",
            "unhex('00 ff', ' ')",
            "'Größe' LIKE 'gr%E'",
            "'a_b' LIKE 'a!_%' ESCAPE '!'",
            "12 LIKE '1_'",
            "'' LIKE ''",
            "'' LIKE '%'",
            "'' LIKE '_'",
            "'aéb' LIKE '%__b'",
            "'éyxy' LIKE '%___y'",
            "'éyxy' LIKE '%____y'",
            "'abcabd' LIKE '%ab_%d%%'",
            "'abcabd' LIKE '%ab_%c'",
            "'É' LIKE 'é'",
            "CAST(x'6100ff' AS TEXT) LIKE 'a'",
            "CAST(x'610062' AS TEXT) LIKE 'a'",
            "x'6162' LIKE 'a%'",
            "NULL LIKE 'a'",
            "'abc' GLOB 'a[a-c]*'",
            "'abc' GLOB 'A*'",
            "json_patch('{\"a\":1}', '{\"b\":2}')",
            "json_array(json_patch('{}', '{\"b\":2}'))",
            "json(jsonb_patch('{}', '{\"b\":2}'))",
        ] {
            let sql = format!("SELECT quote({call}), typeof({call})");
            let ask = |connection: &Connection| {
                connection
                    .query_row(&sql, [], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })
                    .unwrap_or_else(|e| panic!("{call}: {e}"))
            };
            assert_eq!(ask(&guarded), ask(&plain), "{call}");
        }
    }
}
