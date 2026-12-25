//! The one field model: how an extension describes a field, wherever Rick
//! asks for its value.
//!
//! A setting ([`SettingsSchema`](crate::SettingsSchema)), a field of a
//! connection's dialogue ([`ConnectionSchema`](crate::ConnectionSchema))
//! and a field of an action's [`Form`](crate::Form) are each a [`Field`]: a
//! key, a [`Label`], and a [`FieldKind`] with the value it starts with. What
//! the three differ in is what becomes of the value, and which kinds they
//! draw:
//!
//! | Kind | Settings | Connection dialogue | Action's form |
//! | --- | --- | --- | --- |
//! | [`Text`](FieldKind::Text) | a line | a line | a line |
//! | [`Integer`](FieldKind::Integer) | a line, within the bounds | the same | the same |
//! | [`Check`](FieldKind::Check) | a switch | a checkbox | a switch |
//! | [`Choice`](FieldKind::Choice) | a dropdown | a dropdown | a dropdown |
//! | [`Segmented`](FieldKind::Segmented) | refused | a dropdown | a segmented control |
//! | [`Secret`](FieldKind::Secret) | refused: the file is plain text | masked, kept in the keychain | masked |
//! | [`Folder`](FieldKind::Folder), [`File`](FieldKind::File) | refused | a line in monospace | a line with a button |
//! | [`Section`](FieldKind::Section), [`Disclosure`](FieldKind::Disclosure), [`Preview`](FieldKind::Preview) | refused | left out | drawn |
//! | kept as | a TOML value, a choice as its option's text | text, a choice as its option's text | [`Values`](crate::Values), for the action alone |
//!
//! *Refused* means that [`Registry::load`](crate::Registry::load) refuses
//! the extension and says which setting it was. Of the rest of a field, the
//! connection dialogue marks a [`required`](Field::required) one with a
//! star, the form shows its [`warning`](Field::warning), and the clipboard
//! rule ([`Field::from_clipboard`]) is the form's alone. The Settings
//! window shows no placeholder, sets no value in monospace and lets a
//! line of text be empty.
//!
//! # Worked example
//!
//! The same field, once as a setting and once in a form.
//!
//! ```
//! use ext::{Field, FieldKind, Form, SettingsSchema, Text, Value};
//! use types::ExtId;
//!
//! let limit = Field::integer("limit", Text("demo-limit"), 5, 1, 10);
//! assert_eq!(limit.kind, FieldKind::Integer { value: 5, min: 1, max: 10 });
//! assert_eq!(limit.kind.default(), Value::Integer(5));
//!
//! let settings = SettingsSchema { ext: ExtId("demo"), fields: vec![limit.clone()] };
//! let form = Form::new("Demo", "OK").field(limit);
//! assert_eq!(form.defaults().integer("limit"), 5);
//! assert_eq!(settings.fields, form.fields);
//! ```

use std::fmt;

use crate::Text;

/// What a field is called: a translation key, or words the extension has
/// put together already.
///
/// A setting and a connection's field are described once and shown for as
/// long as Rick runs, so theirs is a key, which reads right after a change
/// of the language. A form lives for one question and often names what it is
/// about, so its labels may be words.
///
/// ```
/// use ext::{Label, Text};
///
/// assert_eq!(Label::from("Open 3 items with").get(), "Open 3 items with");
/// assert_eq!(Label::from(Text("demo-limit")).source(), "demo-limit");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Label {
    /// A Fluent key, read live.
    Key(Text),
    /// Words, in the language in use when they were made.
    Words(String),
}

impl Label {
    /// The label as it is shown now.
    #[must_use]
    pub fn get(&self) -> String {
        match self {
            Self::Key(text) => text.get(),
            Self::Words(words) => words.clone(),
        }
    }

    /// The key, or the words where there is no key: what `plugin.toml`
    /// carries. Looked up as a key, words come back as they are.
    #[must_use]
    pub fn source(&self) -> &str {
        match self {
            Self::Key(text) => text.key(),
            Self::Words(words) => words,
        }
    }
}

impl fmt::Display for Label {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Key(text) => text.fmt(f),
            Self::Words(words) => f.write_str(words),
        }
    }
}

impl From<Text> for Label {
    fn from(text: Text) -> Self {
        Self::Key(text)
    }
}

impl From<String> for Label {
    fn from(words: String) -> Self {
        Self::Words(words)
    }
}

impl From<&str> for Label {
    fn from(words: &str) -> Self {
        Self::Words(words.to_owned())
    }
}

/// One field: of a settings page, a connection's dialogue or a form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// The key the value is read back by: in the extension's settings file,
    /// in [`Connection::settings`](crate::Connection::settings) and
    /// `rick.toml`, as the last part of a secret's keychain key, or in a
    /// form's [`Values`](crate::Values).
    pub key: &'static str,
    /// The label beside the field.
    pub label: Label,
    /// What kind of field, with its initial value.
    pub kind: FieldKind,
    /// The value is set in the monospace font: a path, an id, a hash.
    pub mono: bool,
    /// The field must not be left empty: the dialogue does not go on while
    /// it is.
    pub required: bool,
    /// What a form shows under a required field while it is empty, in
    /// `status/warning`.
    pub warning: Option<String>,
    /// The clipboard rule, if the field has one: a regular expression
    /// ([`from_clipboard`](Self::from_clipboard)).
    pub clipboard: Option<String>,
}

impl Field {
    /// Sets the value in the monospace font.
    #[must_use]
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    /// Requires a value.
    #[must_use]
    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    /// Requires a value, with the warning a form shows while there is none.
    #[must_use]
    pub fn warning(mut self, warning: impl Into<String>) -> Self {
        self.required = true;
        self.warning = Some(warning.into());
        self
    }

    /// Lets the field take its value from the clipboard (SPEC.md *A form
    /// field can take its value from the clipboard*). `rule` is a regular
    /// expression. When the form opens, the UI reads the clipboard's text
    /// once and searches the trimmed text for the rule: where it matches,
    /// the field opens with the match — the first capture group where the
    /// rule has one, the whole match otherwise — in place of its written
    /// value. A rule that is to take the whole text anchors itself
    /// (`^…$`). Without a match, without text on the clipboard or without
    /// a clipboard the field opens as written, and so it does where the
    /// rule is no regular expression. One rule per field; it fills this
    /// field and no other, and only a field whose value is text — a line
    /// of text, a folder, a file.
    ///
    /// ```
    /// use ext::Field;
    ///
    /// // An issue's number, from "#123" or from a whole link to it.
    /// let field = Field::text("issue", "Issue", "", "A number")
    ///     .from_clipboard(r"(?:#|/issues/)(\d+)$");
    /// assert_eq!(field.clipboard.as_deref(), Some(r"(?:#|/issues/)(\d+)$"));
    /// ```
    #[must_use]
    pub fn from_clipboard(mut self, rule: impl Into<String>) -> Self {
        self.clipboard = Some(rule.into());
        self
    }

    /// A disclosure that counts the ticked checkboxes inside it in a pill
    /// (*3 of 7*) and offers *Select all*.
    #[must_use]
    pub fn counted(mut self) -> Self {
        if let FieldKind::Disclosure { counted, .. } = &mut self.kind {
            *counted = true;
        }
        self
    }

    fn of(key: &'static str, label: impl Into<Label>, kind: FieldKind) -> Self {
        Self {
            key,
            label: label.into(),
            kind,
            mono: false,
            required: false,
            warning: None,
            clipboard: None,
        }
    }
}

/// The kinds of field.
impl Field {
    /// A line of text with a placeholder shown while it is empty.
    #[must_use]
    pub fn text(
        key: &'static str,
        label: impl Into<Label>,
        value: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self::of(
            key,
            label,
            FieldKind::Text {
                value: value.into(),
                hint: hint.into(),
            },
        )
    }

    /// A whole number from `min` to `max`.
    #[must_use]
    pub fn integer(
        key: &'static str,
        label: impl Into<Label>,
        value: i64,
        min: i64,
        max: i64,
    ) -> Self {
        Self::of(key, label, FieldKind::Integer { value, min, max })
    }

    /// A checkbox.
    #[must_use]
    pub fn check(key: &'static str, label: impl Into<Label>, on: bool) -> Self {
        Self::of(key, label, FieldKind::Check { on })
    }

    /// One of a list.
    #[must_use]
    pub fn choice(
        key: &'static str,
        label: impl Into<Label>,
        options: Vec<String>,
        selected: usize,
    ) -> Self {
        Self::of(key, label, FieldKind::Choice { options, selected })
    }

    /// One of a few options as a segmented control.
    #[must_use]
    pub fn segmented(
        key: &'static str,
        label: impl Into<Label>,
        options: Vec<String>,
        selected: usize,
    ) -> Self {
        Self::of(key, label, FieldKind::Segmented { options, selected })
    }

    /// A password, key or token: typed masked, and empty at first.
    #[must_use]
    pub fn secret(key: &'static str, label: impl Into<Label>) -> Self {
        Self::of(key, label, FieldKind::Secret)
    }

    /// A folder path, typed or picked with the platform's dialogue.
    #[must_use]
    pub fn folder(key: &'static str, label: impl Into<Label>, value: impl Into<String>) -> Self {
        Self::of(
            key,
            label,
            FieldKind::Folder {
                value: value.into(),
            },
        )
    }

    /// A file path, typed or picked with the platform's dialogue, limited
    /// to `filters`: each a name and its extensions.
    #[must_use]
    pub fn file(
        key: &'static str,
        label: impl Into<Label>,
        value: impl Into<String>,
        filters: Vec<(&'static str, &'static [&'static str])>,
    ) -> Self {
        Self::of(
            key,
            label,
            FieldKind::File {
                value: value.into(),
                filters,
            },
        )
    }

    /// A section of the fields that follow, up to the next section: with a
    /// title in small capitals over it, and as a `bg/card` card when
    /// `card`. `key` is unused and the field holds no value.
    #[must_use]
    pub fn section(title: Option<String>, card: bool) -> Self {
        Self::of("", "", FieldKind::Section { title, card })
    }

    /// A disclosure card: `label` in medium weight with `summary` under it
    /// while collapsed, the fields up to the next section inside it when
    /// expanded. Its value is whether it is open.
    #[must_use]
    pub fn disclosure(
        key: &'static str,
        label: impl Into<Label>,
        summary: impl Into<String>,
        open: bool,
    ) -> Self {
        Self::of(
            key,
            label,
            FieldKind::Disclosure {
                summary: summary.into(),
                open,
                counted: false,
            },
        )
    }

    /// Where the preview's card sits among the fields.
    #[must_use]
    pub fn preview_here() -> Self {
        Self::of("", "", FieldKind::Preview)
    }
}

/// What kind of field, with its initial value. The [module](self) says
/// where each is drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldKind {
    /// A line of text.
    Text {
        /// The initial text.
        value: String,
        /// Shown greyed while the field is empty.
        hint: String,
    },
    /// A whole number within bounds.
    Integer {
        /// The initial number.
        value: i64,
        /// The smallest accepted number.
        min: i64,
        /// The largest accepted number.
        max: i64,
    },
    /// A checkbox.
    Check {
        /// The initial state.
        on: bool,
    },
    /// One of a list. In a setting and a connection the option's text is
    /// what is kept, so an option there keeps its text from one version of
    /// the extension to the next; an empty option of a connection's reads
    /// *None*.
    Choice {
        /// The options, in display order.
        options: Vec<String>,
        /// The index selected at first.
        selected: usize,
    },
    /// One of a few options as a segmented control.
    Segmented {
        /// The options, in display order.
        options: Vec<String>,
        /// The index selected at first.
        selected: usize,
    },
    /// A password, key or token: typed masked. A connection's is kept in
    /// the platform keychain under [`secret_key`](crate::secret_key), never
    /// in a file.
    Secret,
    /// A folder path, with a button that opens the platform's folder
    /// dialogue beside the text.
    Folder {
        /// The initial path.
        value: String,
    },
    /// A file path, with a *Choose…* button that opens the platform's file
    /// dialogue limited to `filters`.
    File {
        /// The initial path.
        value: String,
        /// The file dialogue's filters: a name and its extensions.
        filters: Vec<(&'static str, &'static [&'static str])>,
    },
    /// A section of the fields that follow (SPEC.md *Dialogues*): a caps
    /// title over them, a `bg/card` card around them when `card`. Holds no
    /// value.
    Section {
        /// The title in small capitals, if any.
        title: Option<String>,
        /// Whether the fields sit in a card with hairlines between rows.
        card: bool,
    },
    /// A disclosure card holding the fields up to the next section: the
    /// label with `summary` under it while collapsed. Its value is whether
    /// it is open.
    Disclosure {
        /// One line of what the card holds, shown while collapsed.
        summary: String,
        /// Whether it opens expanded.
        open: bool,
        /// Whether a pill counts the ticked checkboxes inside (*3 of 7*)
        /// with a *Select all* link.
        counted: bool,
    },
    /// Where the preview's card is drawn among the fields; without this
    /// marker it follows the last field. Holds no value.
    Preview,
}

impl FieldKind {
    /// The value the field opens with, and the one a setting has while its
    /// file names none. An index past the options is the first of them, a
    /// number past its bounds the nearest one within.
    #[must_use]
    pub fn default(&self) -> Value {
        match self {
            Self::Text { value, .. } | Self::Folder { value } | Self::File { value, .. } => {
                Value::Text(value.clone())
            }
            Self::Secret => Value::Text(String::new()),
            Self::Integer { value, min, max } => Value::Integer((*value).min(*max).max(*min)),
            Self::Check { on } => Value::Check(*on),
            Self::Choice { options, selected } | Self::Segmented { options, selected } => {
                Value::Choice(if *selected < options.len() {
                    *selected
                } else {
                    0
                })
            }
            Self::Section { .. } | Self::Preview => Value::Check(false),
            Self::Disclosure { open, .. } => Value::Check(*open),
        }
    }

    /// The options of a choice, empty for any other kind.
    #[must_use]
    pub fn options(&self) -> &[String] {
        match self {
            Self::Choice { options, .. } | Self::Segmented { options, .. } => options,
            _ => &[],
        }
    }

    /// Whether a setting may be of this kind: a text, a number, a checkbox
    /// or a choice.
    #[must_use]
    pub const fn is_setting(&self) -> bool {
        matches!(
            self,
            Self::Text { .. } | Self::Integer { .. } | Self::Check { .. } | Self::Choice { .. }
        )
    }

    /// Whether the field only arranges the ones around it: a section, a
    /// disclosure, the preview's place.
    #[must_use]
    pub const fn is_layout(&self) -> bool {
        matches!(
            self,
            Self::Section { .. } | Self::Disclosure { .. } | Self::Preview
        )
    }
}

/// The value of one field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    /// Of a line of text, a secret, a folder or a file; and of a number in
    /// a form while what is typed is none within its bounds.
    Text(String),
    /// Of a whole number.
    Integer(i64),
    /// Of a checkbox.
    Check(bool),
    /// The index of the chosen option.
    Choice(usize),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_opens_within_its_bounds() {
        let number = |value| Field::integer("n", "N", value, 1, 10).kind.default();
        assert_eq!(number(5), Value::Integer(5));
        assert_eq!(number(0), Value::Integer(1));
        assert_eq!(number(11), Value::Integer(10));
        let two = || vec!["a".to_owned(), "b".to_owned()];
        assert_eq!(
            Field::choice("c", "C", two(), 1).kind.default(),
            Value::Choice(1)
        );
        assert_eq!(
            Field::segmented("c", "C", two(), 2).kind.default(),
            Value::Choice(0)
        );
    }

    #[test]
    fn a_warning_makes_a_field_required() {
        let field = Field::text("name", "Name", "", "");
        assert!(!field.required);
        assert!(field.clone().required().required);
        let warned = field.warning("Type it.");
        assert!(warned.required);
        assert_eq!(warned.warning.as_deref(), Some("Type it."));
    }
}
