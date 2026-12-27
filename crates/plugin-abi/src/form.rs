//! Forms: what an action asks the user, the values that come back, and the
//! preview that follows them. A setting is a field like any other.

use std::sync::Arc;

use ext::{
    Field, FieldKind, Form, Header, HeaderIcon, Label, Preview, PreviewRow, Text, Value, Values,
};

use crate::args::{Args, Fault, Pack, bad, missing};
use crate::content::each;
use crate::contract::{Call, FIELD_KIND, FORM_PREVIEW, preview_row};
use crate::convert::lossy;
use crate::link::{Link, Object, Remote};
use crate::raw::{RickBytes, RickPreviewRow};

/// `text` as a name that is kept for good.
pub(crate) fn name(link: &Link, text: &str) -> Result<&'static str, Fault> {
    link.name(text)
        .ok_or_else(|| bad("a name that is too long, or one too many"))
}

fn index(number: Option<u64>) -> usize {
    number.map_or(0, |n| usize::try_from(n).unwrap_or(usize::MAX))
}

// ---------------------------------------------------------------------------
// Values

impl Pack<'_> {
    /// One value, as the only one of a field or a setting.
    pub fn value(&mut self, value: &Value) {
        match value {
            Value::Text(text) => self.text("text", text.clone()),
            Value::Integer(number) => self.int("number", *number),
            Value::Check(on) => self.bool("on", *on),
            Value::Choice(selected) => self.uint("selected", *selected as u64),
        }
    }

    /// The values of a form.
    pub fn values(&mut self, name: &str, values: &Values) {
        self.records(name, &values.0, |record, (key, value)| {
            record.text("key", *key);
            record.value(value);
        });
    }
}

impl Args<'_> {
    /// The value of a field or a setting; none when it has none.
    #[must_use]
    pub fn value(&self) -> Option<Value> {
        if let Some(text) = self.text("text") {
            Some(Value::Text(text.to_owned()))
        } else if let Some(number) = self.int("number") {
            Some(Value::Integer(number))
        } else if self.given("on") {
            Some(Value::Check(self.bool("on")))
        } else {
            self.given("selected")
                .then(|| Value::Choice(index(self.uint("selected"))))
        }
    }

    /// The values of a form; none for a form the user closed.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] for a key that is no name.
    pub fn values(&mut self, name_of: &str) -> Result<Option<Values>, Fault> {
        if !self.given(name_of) {
            return Ok(None);
        }
        let mut values = Values::default();
        for one in self.records(name_of) {
            let key = name(one.link(), one.some_text("key")?)?;
            // One of a kind nobody here knows counts as not given. The
            // fields that only arrange others share a key.
            if let Some(value) = one.value() {
                values.0.push((key, value));
            }
        }
        Ok(Some(values))
    }
}

// ---------------------------------------------------------------------------
// Fields

impl Pack<'_> {
    /// The field this record is.
    pub fn field(&mut self, field: &Field) {
        self.text("key", field.key);
        match &field.label {
            Label::Key(text) => self.text("label_key", text.key()),
            Label::Words(words) => self.text("label", words.clone()),
        }
        let kind = match &field.kind {
            FieldKind::Text { value, hint } => {
                self.text("text", value.clone());
                self.text("hint", hint.clone());
                "text"
            }
            FieldKind::Integer { value, min, max } => {
                self.int("number", *value);
                self.int("min", *min);
                self.int("max", *max);
                "integer"
            }
            FieldKind::Check { on } => {
                self.bool("on", *on);
                "check"
            }
            FieldKind::Choice { options, selected } => {
                self.options(options, *selected);
                "choice"
            }
            FieldKind::Segmented { options, selected } => {
                self.options(options, *selected);
                "segmented"
            }
            FieldKind::Secret => "secret",
            FieldKind::Folder { value } => {
                self.text("text", value.clone());
                "folder"
            }
            FieldKind::File { value, filters } => {
                self.text("text", value.clone());
                self.records("filters", filters, |filter, (name, extensions)| {
                    filter.text("name", *name);
                    filter.texts("extensions", extensions.iter().copied());
                });
                "file"
            }
            FieldKind::Section { title, card } => {
                if let Some(title) = title {
                    self.text("title", title.clone());
                }
                self.bool("card", *card);
                "section"
            }
            FieldKind::Disclosure {
                summary,
                open,
                counted,
            } => {
                self.text("hint", summary.clone());
                self.bool("on", *open);
                self.bool("counted", *counted);
                "disclosure"
            }
            FieldKind::Preview => "preview",
        };
        self.name("kind", kind);
        self.bool("mono", field.mono);
        self.bool("required", field.required);
        if let Some(warning) = &field.warning {
            self.text("warning", warning.clone());
        }
        if let Some(rule) = &field.clipboard {
            self.text("clipboard", rule.clone());
        }
    }

    fn options(&mut self, options: &[String], selected: usize) {
        self.texts("options", options.iter().cloned());
        self.uint("selected", selected as u64);
    }
}

impl Args<'_> {
    /// The field this record is.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when it has no key or no kind.
    pub fn field(&mut self) -> Result<Field, Fault> {
        let link = Arc::clone(self.link());
        let own = |text: Option<&str>| text.unwrap_or_default().to_owned();
        let value = own(self.text("text"));
        let options = || self.texts("options").into_iter().map(str::to_owned);
        let selected = index(self.uint("selected"));
        let kind = match self.name("kind", &FIELD_KIND)? {
            "integer" => {
                let (min, max) = (self.int("min"), self.int("max"));
                FieldKind::Integer {
                    value: self.int("number").unwrap_or(0),
                    min: min.unwrap_or(i64::MIN),
                    max: max.unwrap_or(i64::MAX),
                }
            }
            "check" => FieldKind::Check {
                on: self.bool("on"),
            },
            "choice" => FieldKind::Choice {
                options: options().collect(),
                selected,
            },
            "segmented" => FieldKind::Segmented {
                options: options().collect(),
                selected,
            },
            "secret" => FieldKind::Secret,
            "folder" => FieldKind::Folder { value },
            "file" => FieldKind::File {
                value,
                filters: self
                    .records("filters")
                    .iter()
                    .map(|filter| {
                        let extensions = link.names(&filter.texts("extensions"));
                        Ok((
                            name(&link, filter.some_text("name")?)?,
                            extensions.ok_or_else(|| bad("a name too many"))?,
                        ))
                    })
                    .collect::<Result<_, Fault>>()?,
            },
            "section" => FieldKind::Section {
                title: self.text("title").map(str::to_owned),
                card: self.bool("card"),
            },
            "disclosure" => FieldKind::Disclosure {
                summary: own(self.text("hint")),
                open: self.bool("on"),
                counted: self.bool("counted"),
            },
            "preview" => FieldKind::Preview,
            _ => FieldKind::Text {
                value,
                hint: own(self.text("hint")),
            },
        };
        let label = match self.text("label_key") {
            Some(key) => Label::Key(Text(name(&link, key)?)),
            None => Label::Words(own(self.text("label"))),
        };
        Ok(Field {
            key: name(&link, self.some_text("key")?)?,
            label,
            kind,
            mono: self.bool("mono"),
            required: self.bool("required"),
            warning: self.text("warning").map(str::to_owned),
            clipboard: self.text("clipboard").map(str::to_owned),
        })
    }
}

// ---------------------------------------------------------------------------
// Forms

/// A form's preview, for the side that shows the form.
struct Rows(Preview);

impl Object for Rows {
    fn call(
        &self,
        call: &'static Call,
        mut args: Args<'_>,
        answer: &mut Pack<'_>,
    ) -> Result<(), Fault> {
        if call.name != FORM_PREVIEW.name {
            return Err(Fault::UnknownCall);
        }
        let values = args.values("values")?.ok_or_else(|| missing("values"))?;
        answer.preview_rows("rows", (self.0)(&values));
        Ok(())
    }
}

impl Pack<'_> {
    /// A form.
    pub fn form(&mut self, name: &str, form: Form) {
        self.record(name, |record| {
            record.text("title", form.title);
            record.text("ok", form.ok);
            record.records("fields", &form.fields, Pack::field);
            if let Some(header) = form.header {
                record.record("header", |record| record.header(header));
            }
            if let Some(note) = form.note {
                record.text("note", note);
            }
            if let Some(title) = form.preview_title {
                record.text("preview_title", title);
            }
            if let Some(preview) = form.preview {
                record.object("preview", Arc::new(Rows(preview)));
            }
        });
    }

    fn header(&mut self, header: Header) {
        match header.icon {
            HeaderIcon::Glyph(name) => self.text("glyph", name),
            HeaderIcon::Monogram { letter, seed } => {
                self.text("letter", letter.to_string());
                self.text("seed", seed);
            }
            HeaderIcon::Image { bytes, svg } => {
                self.raw_bytes("image", Arc::unwrap_or_clone(bytes));
                self.bool("svg", svg);
            }
        }
        for (key, text) in [
            ("title", header.title),
            ("pill", header.pill),
            ("subtitle", header.subtitle),
        ] {
            if let Some(text) = text {
                self.text(key, text);
            }
        }
    }

    fn preview_rows(&mut self, name: &str, rows: Vec<PreviewRow>) {
        self.structures(name, &rows, |_, row| {
            let mut flags = 0;
            if row.problem.is_some() {
                flags |= preview_row::PROBLEM;
            }
            if row.overridable {
                flags |= preview_row::OVERRIDABLE;
            }
            RickPreviewRow {
                from: RickBytes::of(row.from.as_bytes()),
                to: RickBytes::of(row.to.as_bytes()),
                problem: RickBytes::of(row.problem.as_deref().unwrap_or_default().as_bytes()),
                flags,
                reserved: 0,
            }
        });
        self.keep(rows);
    }
}

impl Args<'_> {
    /// A form. Its preview asks the other side.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when it is not there or not whole.
    pub fn form(&mut self, name: &str) -> Result<Form, Fault> {
        let mut record = self.record(name)?;
        let text = |key| record.text(key).map(str::to_owned);
        let (note, preview_title) = (text("note"), text("preview_title"));
        let (title, ok) = (record.some_text("title")?, record.some_text("ok")?);
        let mut form = Form::new(title, ok);
        form.note = note;
        form.preview_title = preview_title;
        if record.given("header") {
            form.header = record.record("header")?.header()?;
        }
        if record.given("preview") {
            form.preview = Some(asking(record.object("preview")?));
        }
        for mut field in record.records("fields") {
            form.fields.push(field.field()?);
        }
        Ok(form)
    }

    /// None for one with an icon nobody here can draw.
    fn header(&self) -> Result<Option<Header>, Fault> {
        let text = |key| self.text(key).map(str::to_owned);
        let icon = if let Some(glyph) = self.text("glyph") {
            HeaderIcon::Glyph(name(self.link(), glyph)?)
        } else if let Some(letter) = self.text("letter").and_then(|t| t.chars().next()) {
            HeaderIcon::Monogram {
                letter,
                seed: text("seed").unwrap_or_default(),
            }
        } else if self.given("image") {
            HeaderIcon::Image {
                bytes: Arc::new(self.bytes("image").to_vec()),
                svg: self.bool("svg"),
            }
        } else {
            return Ok(None);
        };
        Ok(Some(Header {
            icon,
            title: text("title"),
            pill: text("pill"),
            subtitle: text("subtitle"),
        }))
    }

    fn preview_rows(&self, name: &str) -> Result<Vec<PreviewRow>, Fault> {
        let array = self.array::<RickPreviewRow>(name)?;
        // SAFETY: an array of rows, lent while these arguments are, and so
        // is what they point to.
        let rows = unsafe { each::<RickPreviewRow>(array) };
        Ok(rows
            .map(|row| {
                // SAFETY: as above.
                let text = |bytes| unsafe { lossy(bytes) };
                let problem = row.flags & preview_row::PROBLEM != 0;
                PreviewRow {
                    from: text(row.from),
                    to: text(row.to),
                    problem: problem.then(|| text(row.problem)),
                    overridable: row.flags & preview_row::OVERRIDABLE != 0,
                }
            })
            .collect())
    }
}

/// The preview `rows` computes. When it does not, a row says why, and holds
/// the form back: what the user would confirm is not known.
fn asking(rows: Remote) -> Preview {
    Arc::new(move |values| {
        rows.call(
            &FORM_PREVIEW,
            |args| args.values("values", values),
            |answer| answer.preview_rows("rows"),
        )
        .unwrap_or_else(|fault| {
            tracing::warn!(%fault, "a form of a plugin has no preview");
            vec![PreviewRow {
                problem: Some(fault.to_string()),
                ..PreviewRow::default()
            }]
        })
    })
}
