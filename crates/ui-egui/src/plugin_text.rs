//! What a plugin's manifest and the plugin host say in English, in the
//! language in use.
//!
//! A plugin's name and description are the application's to word
//! ([`app::plugin_text`]). The kind of connection a plugin adds has the
//! message `plugin-<id>-connection` where its title is no proper name.
//!
//! The host words the reason it refused a plugin with in English, for
//! `rick --list-plugins` and a bug report, and before a language is chosen;
//! [`refusal`] says it in the window.

pub use app::plugin_text::{description, name};
use ext::{i18n, t};

/// The title of the kind of connection the plugin `id` adds to
/// *Connect…*, which its manifest calls `said`: *SSH server*.
#[must_use]
pub fn connection(id: &str, said: &str) -> String {
    let key = format!("plugin-{id}-connection");
    let found = t!(&key);
    // A lookup without a message answers with the key.
    if found == key { said.to_owned() } else { found }
}

/// The sentences the plugin host refuses a plugin with (`host.rs`, `load.rs`
/// and `manifest.rs` of `plugins-native`), a gap `{}` for each part that
/// varies, with the message for each and what it calls those parts. Those
/// that only the author of a plugin meets are not here.
const REFUSALS: &[(&str, &str, &[&str])] = &[
    (
        "Built for Rick {}", // i18n: ok
        "extensions-refused-for-rick",
        &["version"],
    ),
    (
        "Built for an unknown Rick", // i18n: ok
        "extensions-refused-unknown-rick",
        &[],
    ),
    (
        "Built for an older Rick", // i18n: ok
        "extensions-refused-older-rick",
        &[],
    ),
    (
        "Needs a newer Rick", // i18n: ok
        "extensions-refused-newer-rick",
        &[],
    ),
    (
        "shadowed by the plugin with the same id at {}", // i18n: ok
        "extensions-refused-shadowed",
        &["path"],
    ),
    (
        "compiled into this binary", // i18n: ok
        "extensions-refused-compiled-in",
        &[],
    ),
    (
        "built for {}, not {}", // i18n: ok
        "extensions-refused-platform",
        &["platforms", "current"],
    ),
    (
        "extension API version {}; this host speaks {}", // i18n: ok
        "extensions-refused-api",
        &["plugin", "host"],
    ),
    (
        "built with `{}`; this host with `{}`", // i18n: ok
        "extensions-refused-toolchain",
        &["plugin", "host"],
    ),
    (
        "no library named for {}", // i18n: ok
        "extensions-refused-no-library",
        &["os"],
    ),
    (
        "library missing: {}", // i18n: ok
        "extensions-refused-library-missing",
        &["file"],
    ),
    (
        "the library could not be loaded: {}", // i18n: ok
        "extensions-refused-not-loaded",
        &["error"],
    ),
    (
        "no reason given", // i18n: ok
        "extensions-refused-no-reason",
        &[],
    ),
    (
        "no plugin.toml", // i18n: ok
        "extensions-refused-no-manifest",
        &[],
    ),
];

/// Why the plugin host refused a plugin, from the reason it gave
/// ([`app::PluginStatus::Refused`]): *Built for Rick 0.5.0*. A reason that
/// is none of its known sentences stands as it is.
#[must_use]
pub fn refusal(reason: &str) -> String {
    let said = REFUSALS.iter().find_map(|(sentence, key, names)| {
        let parts = parts_of(reason, sentence)?;
        let values = parts.into_iter().map(i18n::Value::from);
        let args: Vec<_> = names.iter().copied().zip(values).collect();
        Some(i18n::lookup(key, &args))
    });
    said.unwrap_or_else(|| reason.to_owned())
}

/// What `reason` has in the gaps `{}` of `sentence`; `None` when it is
/// another sentence.
fn parts_of<'a>(reason: &'a str, sentence: &str) -> Option<Vec<&'a str>> {
    let mut between = sentence.split("{}");
    let mut rest = reason.strip_prefix(between.next()?)?;
    let mut parts = Vec::new();
    let mut between = between.peekable();
    while let Some(words) = between.next() {
        if between.peek().is_some() {
            let (part, after) = rest.split_once(words)?;
            parts.push(part);
            rest = after;
        } else {
            parts.push(rest.strip_suffix(words)?);
            rest = "";
        }
    }
    rest.is_empty().then_some(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reasons as `plugins-native` makes them, and what the window says for each in German.
    const REASONS: &[(&str, &str)] = &[
        ("Built for Rick 0.5.0", "Für Rick 0.5.0 gebaut"),
        (
            "Built for an unknown Rick",
            "Für ein unbekanntes Rick gebaut",
        ),
        ("Built for an older Rick", "Für ein älteres Rick gebaut"),
        ("Needs a newer Rick", "Braucht ein neueres Rick"),
        (
            "shadowed by the plugin with the same id at /home/me/plugins/git",
            "verdrängt vom Plugin mit derselben ID unter /home/me/plugins/git",
        ),
        ("compiled into this binary", "in diesem Rick fest eingebaut"),
        (
            "built for linux, macos, not windows",
            "für linux, macos gebaut, nicht für windows",
        ),
        (
            "extension API version 28; this host speaks 29",
            "Version 28 der Erweiterungsschnittstelle; dieses Rick verwendet Version 29",
        ),
        (
            "built with `rustc 1.90.0 (abc)`; this host with `rustc 1.91.0 (def)`",
            "gebaut mit „rustc 1.90.0 (abc)“, dieses Rick mit „rustc 1.91.0 (def)“",
        ),
        (
            "no library named for linux",
            "keine Bibliothek für linux angegeben",
        ),
        (
            "library missing: libext_git.so",
            "Bibliothek fehlt: libext_git.so",
        ),
        (
            "the library could not be loaded: libgmp.so.10: cannot open",
            "die Bibliothek ließ sich nicht laden: libgmp.so.10: cannot open",
        ),
        ("no reason given", "kein Grund angegeben"),
        ("no plugin.toml", "keine plugin.toml vorhanden"),
        // One that only the author of a plugin meets.
        (
            "the entry point registered 2 extensions instead of one",
            "the entry point registered 2 extensions instead of one",
        ),
    ];

    #[test]
    fn a_refusal_is_the_hosts_own_sentence_in_english() {
        crate::english();
        for (reason, _) in REASONS {
            assert_eq!(refusal(reason), *reason);
        }
    }

    #[test]
    fn the_hosts_and_the_manifests_english_is_said_in_german() {
        if !crate::german(
            "plugin_text::tests::the_hosts_and_the_manifests_english_is_said_in_german",
        ) {
            return;
        }
        for (reason, german) in REASONS {
            assert_eq!(refusal(reason), *german);
        }
        // A plugin that is not loaded: its messages are bundled.
        assert_eq!(name("preview-pdf", "PDF preview"), "PDF-Vorschau");
        assert_eq!(connection("ssh", "SSH server"), "SSH-Server");
        // A proper name has no message, and the manifest's text stands.
        assert_eq!(connection("vfs-s3", "Amazon S3"), "Amazon S3");
    }
}
