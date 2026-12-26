//! The triangle budget: declared as the extension's one setting, which the
//! Settings screen renders and Rick keeps in the extension's own TOML file in
//! the config directory, `preview-3d.toml`. It is asked for at every open, so
//! a change takes effect for the next file (QUESTIONS.md 143).

use ext::{Field, SettingsSchema, SettingsStore, Text, Value};

/// The key of the triangle budget in that file.
pub const KEY: &str = "triangle_budget";
/// The budget when none is set.
pub const DEFAULT_BUDGET: usize = 2_000_000;
/// The smallest budget the Settings screen accepts.
pub const MIN_BUDGET: i64 = 1_000;
/// The largest budget the Settings screen accepts.
pub const MAX_BUDGET: i64 = 20_000_000;

/// The schema the extension registers.
#[must_use]
pub fn schema() -> SettingsSchema {
    SettingsSchema {
        ext: crate::ID,
        fields: vec![Field::integer(
            KEY,
            Text("preview-3d-triangle-budget-for-previews"),
            i64::try_from(DEFAULT_BUDGET).unwrap_or(i64::MAX),
            MIN_BUDGET,
            MAX_BUDGET,
        )],
    }
}

/// The triangle budget the `settings` hold, within the bounds; the default
/// without them.
#[must_use]
pub fn triangle_budget(settings: Option<&dyn SettingsStore>) -> usize {
    match settings.and_then(|settings| settings.get(crate::ID, KEY)) {
        Some(Value::Integer(budget)) => {
            usize::try_from(budget.clamp(MIN_BUDGET, MAX_BUDGET)).unwrap_or(DEFAULT_BUDGET)
        }
        _ => DEFAULT_BUDGET,
    }
}
