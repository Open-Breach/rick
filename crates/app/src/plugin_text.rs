//! A plugin's name and description in the language in use.
//!
//! The manifest and the plugin list have both in English. A plugin with
//! other languages adds the messages `plugin-<id>-name` and
//! `plugin-<id>-description` to its translation files
//! (`plugin-preview-pdf-name`); those of the plugins in this repository are
//! known whether the plugin is loaded or not
//! ([`PLUGIN_LOCALES_DE`](crate::PLUGIN_LOCALES_DE)). Where there is none,
//! the text that was given stands.

use ext::{i18n, t};

/// The name of the plugin `id`, whose manifest says `said`.
#[must_use]
pub fn name(id: &str, said: &str) -> String {
    text(&format!("plugin-{id}-name"), said)
}

/// The description of the plugin `id`, whose manifest says `said`.
#[must_use]
pub fn description(id: &str, said: &str) -> String {
    text(&format!("plugin-{id}-description"), said)
}

/// The message `key`, or `said`: in English, whose text is the manifest's
/// own, and where there is no message, as a lookup answers with the key.
fn text(key: &str, said: &str) -> String {
    if i18n::language() == i18n::FALLBACK {
        return said.to_owned();
    }
    let found = t!(key);
    if found == key { said.to_owned() } else { found }
}
