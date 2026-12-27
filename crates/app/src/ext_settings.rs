//! The settings extensions declare ([`SettingsSchema`]): their values,
//! one TOML file per extension in the config directory, `<id>.toml`, as
//! the spec's Configuration section asks. The Settings screen renders the
//! schemas and changes land here; an extension reads and writes its own
//! through the same store, which the registry lends it as the
//! [`SettingsStore`] (issue 50), so a value a plugin wrote back (the path
//! of the library it found) is what the Settings screen shows.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use ext::i18n::label;
use ext::{FieldKind, SettingsSchema, SettingsStore, Value, t};
use tracing::warn;
use types::{Error, ExtId};

/// The values of every declared setting, by extension id and key; shared
/// between the application and the extensions.
#[derive(Debug, Default)]
pub struct ExtSettings {
    dir: PathBuf,
    held: Mutex<Held>,
}

/// What the store holds, by extension id and key.
#[derive(Debug, Default)]
struct Held {
    values: BTreeMap<String, BTreeMap<String, Value>>,
    /// The options of the choices: a file holds the text of the chosen one,
    /// so that it keeps its meaning when the options are put in another
    /// order.
    options: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    /// What was loaded, to read a file again that the user edited.
    schemas: Vec<SettingsSchema>,
}

/// The file of an extension's settings.
#[must_use]
pub fn file_of(dir: &Path, ext: &str) -> PathBuf {
    dir.join(format!("{ext}.toml"))
}

/// The value of `kind` that a TOML value holds, if it fits.
fn value_of(kind: &FieldKind, value: &toml::Value) -> Option<Value> {
    match (kind, value) {
        (FieldKind::Check { .. }, toml::Value::Boolean(b)) => Some(Value::Check(*b)),
        (FieldKind::Text { .. }, toml::Value::String(s)) => Some(Value::Text(s.clone())),
        (FieldKind::Integer { min, max, .. }, toml::Value::Integer(i)) => {
            // Not `clamp`, which panics on bounds a plugin has the wrong way
            // round.
            Some(Value::Integer((*i).min(*max).max(*min)))
        }
        (FieldKind::Choice { options, .. }, toml::Value::String(s)) => {
            options.iter().position(|o| o == s).map(Value::Choice)
        }
        _ => None,
    }
}

/// A setting's value as TOML writes it; `None` for a choice that is none
/// of `options`.
fn toml_of(value: &Value, options: &[String]) -> Option<toml::Value> {
    Some(match value {
        Value::Check(b) => toml::Value::Boolean(*b),
        Value::Text(s) => toml::Value::String(s.clone()),
        Value::Integer(i) => toml::Value::Integer(*i),
        Value::Choice(index) => toml::Value::String(options.get(*index)?.clone()),
    })
}

fn read_table(path: &Path) -> Result<toml::Table, Error> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(toml::Table::new()),
        Err(error) => return Err(Error::from_io(error)),
    };
    text.parse::<toml::Table>().map_err(|error| {
        Error::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            error.to_string(),
        ))
    })
}

impl ExtSettings {
    /// An empty store over `dir`, before any schema is known: what the
    /// registry lends the extensions while they register; [`load`](Self::load)
    /// fills it once every schema is in.
    #[must_use]
    pub fn new(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            held: Mutex::new(Held::default()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads every schema's file under the store's directory; a missing
    /// file, a missing key or a value of the wrong type means the schema's
    /// default. Values set before the load are kept.
    pub fn load(&self, schemas: &[SettingsSchema]) {
        let dir = self.dir.clone();
        let mut held = self.lock();
        held.schemas.extend_from_slice(schemas);
        let Held {
            values, options, ..
        } = &mut *held;
        for schema in schemas {
            let path = file_of(&dir, schema.ext.0);
            let table = match read_table(&path) {
                Ok(table) => table,
                Err(error) => {
                    warn!(%error, path = %path.display(), "extension settings not read");
                    toml::Table::new()
                }
            };
            let fields = values.entry(schema.ext.0.to_owned()).or_default();
            let choices = options.entry(schema.ext.0.to_owned()).or_default();
            for field in &schema.fields {
                if let FieldKind::Choice { options, .. } = &field.kind {
                    choices.insert(field.key.to_owned(), options.clone());
                }
                if fields.contains_key(field.key) {
                    continue;
                }
                let value = table
                    .get(field.key)
                    .and_then(|v| value_of(&field.kind, v))
                    .unwrap_or_else(|| field.kind.default());
                fields.insert(field.key.to_owned(), value);
            }
        }
    }

    /// Reads the files again that `changed` says of their name, after the
    /// user edited one. A key that is gone reads as the schema's default; a
    /// file that does not parse changes nothing.
    pub fn reload(&self, changed: impl Fn(&str) -> bool) {
        // Held while a file is read, so that no value older than one that
        // is set meanwhile lands after it.
        let mut held = self.lock();
        let Held {
            values, schemas, ..
        } = &mut *held;
        for schema in schemas {
            let path = file_of(&self.dir, schema.ext.0);
            let name = path.file_name().and_then(|name| name.to_str());
            if !name.is_some_and(&changed) {
                continue;
            }
            let table = match read_table(&path) {
                Ok(table) => table,
                Err(error) => {
                    warn!(%error, path = %path.display(), "extension settings not read again");
                    continue;
                }
            };
            let fields = values.entry(schema.ext.0.to_owned()).or_default();
            for field in &schema.fields {
                let value = table.get(field.key);
                let value = value.and_then(|v| value_of(&field.kind, v));
                let value = value.unwrap_or_else(|| field.kind.default());
                fields.insert(field.key.to_owned(), value);
            }
        }
    }

    /// The value of a setting; `None` when no schema declares it.
    #[must_use]
    pub fn get(&self, ext: &str, key: &str) -> Option<Value> {
        self.lock().values.get(ext)?.get(key).cloned()
    }

    /// Stores a value and writes the extension's file, keeping the keys the
    /// file holds that no schema names.
    ///
    /// # Errors
    ///
    /// The I/O error from reading or writing the file;
    /// `Error::Unsupported` for a choice that is none of the options the
    /// schema gives `key`, and before that schema is loaded.
    pub fn set(&self, ext: &str, key: &str, value: Value) -> Result<(), Error> {
        let written = {
            let held = self.lock();
            let options = held.options.get(ext).and_then(|keys| keys.get(key));
            toml_of(&value, options.map_or(&[], Vec::as_slice))
        }
        .ok_or_else(|| Error::Unsupported(label(t!("ext-settings-no-such-choice"))))?;
        let path = file_of(&self.dir, ext);
        let mut table = read_table(&path)?;
        table.insert(key.to_owned(), written);
        let text = toml::to_string_pretty(&table)
            .map_err(|error| Error::Io(std::io::Error::other(error.to_string())))?;
        crate::session::write_atomically(&path, &text)?;
        self.lock()
            .values
            .entry(ext.to_owned())
            .or_default()
            .insert(key.to_owned(), value);
        Ok(())
    }
}

impl SettingsStore for ExtSettings {
    fn get(&self, ext: ExtId, key: &str) -> Option<Value> {
        Self::get(self, ext.0, key)
    }

    fn set(&self, ext: ExtId, key: &str, value: Value) -> Result<(), Error> {
        Self::set(self, ext.0, key, value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ext::{Field, Text};
    use types::ExtId;

    fn schema() -> SettingsSchema {
        SettingsSchema {
            ext: ExtId("demo"),
            fields: vec![
                Field::choice(
                    "console",
                    Text("Console"),
                    vec!["embedded".into(), "system".into()],
                    0,
                ),
                Field::integer("limit", Text("Limit"), 5, 1, 10),
            ],
        }
    }

    #[test]
    fn values_default_then_round_trip_through_the_file() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let settings = ExtSettings::new(dir.path());
        settings.load(&[schema()]);
        assert_eq!(settings.get("demo", "console"), Some(Value::Choice(0)));
        assert_eq!(settings.get("demo", "limit"), Some(Value::Integer(5)));
        assert_eq!(settings.get("demo", "missing"), None);
        settings
            .set("demo", "console", Value::Choice(1))
            .unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(
            file_of(dir.path(), "demo"),
            format!(
                "{}limit = 99\nextra = \"kept\"\n",
                std::fs::read_to_string(file_of(dir.path(), "demo")).unwrap_or_default()
            ),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let again = ExtSettings::new(dir.path());
        again.load(&[schema()]);
        assert_eq!(again.get("demo", "console"), Some(Value::Choice(1)));
        // Out of range clamps; an unknown choice falls back to the default.
        assert_eq!(again.get("demo", "limit"), Some(Value::Integer(10)));
        let text = std::fs::read_to_string(file_of(dir.path(), "demo")).unwrap_or_default();
        assert!(text.contains("extra = \"kept\""));
    }

    #[test]
    fn a_file_the_user_edited_is_read_again() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let write = |text: &str| {
            std::fs::write(file_of(dir.path(), "demo"), text).unwrap_or_else(|e| panic!("{e}"));
        };
        let settings = ExtSettings::new(dir.path());
        settings.load(&[schema()]);
        write("limit = 7\nconsole = \"system\"\n");
        settings.reload(|file| file == "other.toml");
        assert_eq!(settings.get("demo", "limit"), Some(Value::Integer(5)));
        settings.reload(|file| file == "demo.toml");
        assert_eq!(settings.get("demo", "limit"), Some(Value::Integer(7)));
        assert_eq!(settings.get("demo", "console"), Some(Value::Choice(1)));
        // Half written: what was read stays.
        write("limit = ");
        settings.reload(|_| true);
        assert_eq!(settings.get("demo", "limit"), Some(Value::Integer(7)));
        write("console = \"system\"\n");
        settings.reload(|_| true);
        assert_eq!(settings.get("demo", "limit"), Some(Value::Integer(5)));
    }

    #[test]
    fn bounds_the_wrong_way_round_do_no_harm() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(file_of(dir.path(), "demo"), "limit = 5\n")
            .unwrap_or_else(|e| panic!("{e}"));
        let settings = ExtSettings::new(dir.path());
        settings.load(&[SettingsSchema {
            ext: ExtId("demo"),
            fields: vec![Field::integer("limit", Text("Limit"), 5, 10, 1)],
        }]);
        assert_eq!(settings.get("demo", "limit"), Some(Value::Integer(10)));
    }

    #[test]
    fn a_choice_is_kept_by_its_text() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let file = file_of(dir.path(), "demo");
        let settings = ExtSettings::new(dir.path());
        // Before the schema is known there is no text to write.
        assert!(settings.set("demo", "console", Value::Choice(1)).is_err());
        settings.load(&[schema()]);
        assert!(settings.set("demo", "console", Value::Choice(2)).is_err());
        assert!(settings.set("demo", "limit", Value::Choice(0)).is_err());
        assert_eq!(settings.get("demo", "console"), Some(Value::Choice(0)));
        assert!(!file.exists());
        settings
            .set("demo", "console", Value::Choice(1))
            .unwrap_or_else(|e| panic!("{e}"));
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        assert_eq!(text, "console = \"system\"\n");
        // The options in another order: the same one is chosen.
        let mut turned = schema();
        if let FieldKind::Choice { options, .. } = &mut turned.fields[0].kind {
            options.reverse();
        }
        let again = ExtSettings::new(dir.path());
        again.load(&[turned]);
        assert_eq!(again.get("demo", "console"), Some(Value::Choice(0)));
        // An option that is gone falls back to the default.
        std::fs::write(&file, "console = \"gone\"\n").unwrap_or_else(|e| panic!("{e}"));
        let fallen = ExtSettings::new(dir.path());
        fallen.load(&[schema()]);
        assert_eq!(fallen.get("demo", "console"), Some(Value::Choice(0)));
    }
}
