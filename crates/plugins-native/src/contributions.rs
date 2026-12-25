//! What a plugin contributes, as `plugin.toml` lists it: everything Rick
//! needs to show for it before its library is loaded
//! (specs/plugin-boundary.md §7).
//!
//! `cargo xtask bundle` writes the list from what the plugin registers, one
//! `[[contributions]]` table each, told apart by its `kind`:
//!
//! ```toml
//! [[contributions]]
//! kind = "action"
//! id = "terminal.console"
//! label = "terminal-open-console"
//! icon = "TERMINAL_WINDOW"
//! place = "folder"
//! role = "console"
//! shortcut = "Mod+`"
//! ```
//!
//! Labels are translation keys; their texts lie beside the file, in
//! `locales/<language>.ftl`. A table of a kind this host does not know, or
//! of one it knows and cannot read, is kept as
//! [`Contribution::Unknown`], so the file of a newer plugin still says what
//! else it brings.

use ext::{Action, ActionGroup, ColumnDef, Field, FieldKind, Registry, Value};
use serde::{Deserialize, Serialize};

/// One `[[contributions]]` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Contribution {
    /// A provider of locations.
    Provider {
        /// Its id, the scheme of its locations: `s3`.
        id: String,
        /// The side panel's section that lists what it has at its root,
        /// `network` or `cloud`; absent for none.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        section: String,
    },
    /// A virtual location, `rick://<name>`.
    Location {
        /// Its name.
        name: String,
    },
    /// A decorator.
    Decorator {
        /// The columns it can fill.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        columns: Vec<ColumnToml>,
    },
    /// An action.
    Action(ActionToml),
    /// The plugin's previewers.
    Previewer {
        /// The file name extensions they claim, lower case without the dot;
        /// absent for one that claims no file by its name.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        extensions: Vec<String>,
    },
    /// A search index.
    SearchIndex,
    /// A subcommand of the `rick` command line.
    Command {
        /// The subcommand, as typed after `rick`.
        name: String,
    },
    /// The settings the plugin has in the Settings screen.
    Settings {
        /// The settings, in display order.
        fields: Vec<SettingToml>,
    },
    /// A kind this host does not know, or a table of a known one it cannot
    /// read. Only its kind is kept.
    #[serde(untagged)]
    Unknown {
        /// What the file calls the kind.
        kind: String,
    },
}

/// A column a decorator can fill, from its [`ColumnDef`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnToml {
    /// The column's id.
    pub id: String,
    /// The header: a translation key.
    pub label: String,
}

impl From<&ColumnDef> for ColumnToml {
    fn from(column: &ColumnDef) -> Self {
        Self {
            id: column.id.0.to_owned(),
            label: column.label.key().to_owned(),
        }
    }
}

/// What the menus, the command palette and the Keyboard shortcuts dialogue
/// show of an [`Action`]. What does not apply is absent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionToml {
    /// The action's id.
    pub id: String,
    /// Its label: a translation key.
    pub label: String,
    /// Its icon, by its name in the Phosphor set.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
    /// The label of the submenu it is in: a translation key.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
    /// That submenu's icon.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group_icon: String,
    /// Its place among Rick's own entries of the context menu:
    /// [`MenuPlace::name`](ext::MenuPlace::name).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub place: String,
    /// What Rick hands over to it:
    /// [`ActionRole::name`](ext::ActionRole::name).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub role: String,
    /// Whether the application menu lists it as well.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub app_menu: bool,
    /// The shortcut it has unless the user binds another: `Mod+Shift+C`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub shortcut: String,
}

impl From<&dyn Action> for ActionToml {
    fn from(action: &dyn Action) -> Self {
        let (group, group_icon) = match action.group() {
            ActionGroup::Core => ("", ""),
            ActionGroup::Extension { label, icon } => (label.key(), icon),
        };
        // The place is not asked of an action with a submenu of its own.
        let place = match action.group() {
            ActionGroup::Core => action.menu_place(),
            ActionGroup::Extension { .. } => None,
        };
        Self {
            id: action.id().0.to_owned(),
            label: action.label().key().to_owned(),
            icon: action.icon().to_owned(),
            group: group.to_owned(),
            group_icon: group_icon.to_owned(),
            place: place.map_or("", ext::MenuPlace::name).to_owned(),
            role: action.role().map_or("", ext::ActionRole::name).to_owned(),
            app_menu: action.app_menu(),
            shortcut: action
                .default_shortcut()
                .map_or_else(String::new, |shortcut| shortcut.text()),
        }
    }
}

/// A setting, from its [`Field`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingToml {
    /// Its key in the plugin's settings file.
    pub key: String,
    /// Its label: a translation key.
    pub label: String,
    /// How it is edited: `bool`, `text`, `integer` or `choice`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The value it has when the settings file names none.
    pub default: SettingDefault,
    /// The smallest value of an integer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<i64>,
    /// The largest value of an integer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<i64>,
    /// The options of a choice, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
}

/// The default of a setting, as TOML has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SettingDefault {
    /// Of a checkbox.
    Bool(bool),
    /// Of a whole number.
    Integer(i64),
    /// Of a text, and the chosen option of a choice.
    Text(String),
}

impl SettingToml {
    /// The setting `field` describes; `None` for a kind no setting is of,
    /// which the registry refuses.
    #[must_use]
    pub fn of(field: &Field) -> Option<Self> {
        let (kind, bounds) = match &field.kind {
            FieldKind::Check { .. } => ("bool", None),
            FieldKind::Text { .. } => ("text", None),
            FieldKind::Integer { min, max, .. } => ("integer", Some((*min, *max))),
            FieldKind::Choice { .. } => ("choice", None),
            _ => return None,
        };
        let options = field.kind.options();
        Some(Self {
            key: field.key.to_owned(),
            label: field.label.source().to_owned(),
            kind: kind.to_owned(),
            default: match field.kind.default() {
                Value::Check(on) => SettingDefault::Bool(on),
                Value::Integer(number) => SettingDefault::Integer(number),
                Value::Text(text) => SettingDefault::Text(text),
                Value::Choice(index) => {
                    SettingDefault::Text(options.get(index).cloned().unwrap_or_default())
                }
            },
            min: bounds.map(|(min, _)| min),
            max: bounds.map(|(_, max)| max),
            options: options.to_vec(),
        })
    }
}

/// What the one plugin that `registry` holds has registered, in the order of
/// [`ext::CONTRIBUTION_KINDS`].
#[must_use]
pub fn of(registry: &Registry) -> Vec<Contribution> {
    let mut list = Vec::new();
    for provider in registry.providers() {
        let id = provider.id();
        let section = registry.section_of(id);
        list.push(Contribution::Provider {
            id: id.0.to_owned(),
            section: section.map_or("", ext::ConnectionSection::name).to_owned(),
        });
    }
    list.extend(
        registry
            .views()
            .iter()
            .map(|(name, _)| Contribution::Location { name: name.clone() }),
    );
    list.extend(
        registry
            .decorators()
            .iter()
            .map(|decorator| Contribution::Decorator {
                columns: decorator.columns().iter().map(ColumnToml::from).collect(),
            }),
    );
    list.extend(
        registry
            .actions()
            .iter()
            .map(|action| Contribution::Action(ActionToml::from(action.as_ref()))),
    );
    if !registry.previewers().is_empty() {
        list.push(Contribution::Previewer {
            extensions: registry
                .manifests()
                .iter()
                .flat_map(|manifest| manifest.previews)
                .map(|extension| (*extension).to_owned())
                .collect(),
        });
    }
    list.extend(
        registry
            .search_indexes()
            .iter()
            .map(|_| Contribution::SearchIndex),
    );
    list.extend(
        registry
            .commands()
            .iter()
            .map(|command| Contribution::Command {
                name: command.name().to_owned(),
            }),
    );
    list.extend(
        registry
            .settings_schemas()
            .iter()
            .map(|schema| Contribution::Settings {
                fields: schema.fields.iter().filter_map(SettingToml::of).collect(),
            }),
    );
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct File {
        contributions: Vec<Contribution>,
    }

    fn parse(text: &str) -> Vec<Contribution> {
        toml::from_str::<File>(text)
            .unwrap_or_else(|e| panic!("{e}"))
            .contributions
    }

    fn one_of_each() -> Vec<Contribution> {
        let setting = |key: &str, kind: &str, default| SettingToml {
            key: key.to_owned(),
            label: format!("{key}-label"),
            kind: kind.to_owned(),
            default,
            min: None,
            max: None,
            options: Vec::new(),
        };
        vec![
            Contribution::Provider {
                id: "s3".to_owned(),
                section: "cloud".to_owned(),
            },
            Contribution::Location {
                name: "apps".to_owned(),
            },
            Contribution::Decorator {
                columns: vec![ColumnToml {
                    id: "git.status".to_owned(),
                    label: "git-status".to_owned(),
                }],
            },
            Contribution::Action(ActionToml {
                id: "git.commit".to_owned(),
                label: "git-commit".to_owned(),
                group: "git-menu".to_owned(),
                group_icon: "GIT_BRANCH".to_owned(),
                app_menu: true,
                shortcut: "Mod+Shift+C".to_owned(),
                ..ActionToml::default()
            }),
            Contribution::Previewer {
                extensions: vec!["pdf".to_owned()],
            },
            Contribution::SearchIndex,
            Contribution::Command {
                name: "install".to_owned(),
            },
            Contribution::Settings {
                fields: vec![
                    setting("on", "bool", SettingDefault::Bool(true)),
                    SettingToml {
                        min: Some(1),
                        max: Some(9),
                        ..setting("size", "integer", SettingDefault::Integer(4))
                    },
                    SettingToml {
                        options: vec!["a".to_owned(), "b".to_owned()],
                        ..setting("which", "choice", SettingDefault::Text("a".to_owned()))
                    },
                ],
            },
        ]
    }

    #[test]
    fn a_setting_reads_as_its_field_says() {
        let options = || vec!["embedded".to_owned(), "system".to_owned()];
        let fields = [
            Field::choice("console", ext::Text("console-label"), options(), 1),
            Field::integer("limit", ext::Text("limit-label"), 5, 1, 10),
            Field::check("on", ext::Text("on-label"), true),
            // A label of words is written as the words.
            Field::text("path", "The path", "/opt", "a hint"),
            // No setting is of this kind.
            Field::secret("token", "Token"),
        ];
        let list = vec![Contribution::Settings {
            fields: fields.iter().filter_map(SettingToml::of).collect(),
        }];
        let text = toml::to_string(&File {
            contributions: list,
        })
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            text,
            r#"[[contributions]]
kind = "settings"

[[contributions.fields]]
key = "console"
label = "console-label"
type = "choice"
default = "system"
options = ["embedded", "system"]

[[contributions.fields]]
key = "limit"
label = "limit-label"
type = "integer"
default = 5
min = 1
max = 10

[[contributions.fields]]
key = "on"
label = "on-label"
type = "bool"
default = true

[[contributions.fields]]
key = "path"
label = "The path"
type = "text"
default = "/opt"
"#
        );
    }

    #[test]
    fn one_of_each_kind_round_trips_under_the_names_ext_lists() {
        let contributions = one_of_each();
        let text = toml::to_string_pretty(&File {
            contributions: contributions.clone(),
        })
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(parse(&text), contributions, "{text}");
        let kinds: Vec<&str> = text
            .lines()
            .filter_map(|line| line.strip_prefix("kind = \"")?.strip_suffix('"'))
            .collect();
        assert_eq!(kinds, ext::CONTRIBUTION_KINDS);
        // What does not apply is not written.
        assert!(!text.contains("place"), "{text}");
        assert!(!text.contains("\nicon"), "{text}");
    }

    /// A newer plugin may bring a kind this host does not know, say more
    /// about a known one, or say it in another way. None of them stops the
    /// file from being read.
    #[test]
    fn what_a_newer_plugin_lists_is_read_as_far_as_it_is_known() {
        let list = parse(
            r#"
[[contributions]]
kind = "widget"
where = { edge = "left", size = 3 }

[[contributions]]
kind = "action"
id = "a.b"
label = "a-b"
place = "somewhere-new"
badge = 7

[[contributions]]
kind = "action"
id = 12
"#,
        );
        assert_eq!(
            list,
            [
                Contribution::Unknown {
                    kind: "widget".to_owned()
                },
                Contribution::Action(ActionToml {
                    id: "a.b".to_owned(),
                    label: "a-b".to_owned(),
                    place: "somewhere-new".to_owned(),
                    ..ActionToml::default()
                }),
                Contribution::Unknown {
                    kind: "action".to_owned()
                },
            ]
        );
    }
}
