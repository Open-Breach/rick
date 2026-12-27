//! Connections across the boundary: what a connector is asked and answers,
//! and the questions a connection asks the user.
//!
//! A typed secret crosses as a text with the mark *secret*, in the values of
//! a test and in the answer to a question. Nothing here logs a value, and an
//! error names the argument that was wrong and never what was in it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ext::{
    CheckOutcome, Connection, ConnectionCheck, ConnectionForm, ConnectionReaction,
    ConnectionSchema, ConnectionSpec, ConnectionTest, Text,
};
use types::{Answer, ProviderId, QuestionKind};

use crate::args::{Args, Fault, Pack, bad};
use crate::contract::QUESTION_KIND;
use crate::convert::Named;
use crate::form::name;

/// The texts of fields by their keys, the keys kept for good as those of a
/// [`ConnectionReaction`] are.
type ByField = Vec<(&'static str, String)>;

impl<'a> Pack<'a> {
    /// The texts of fields, by their keys.
    pub fn field_texts<K: AsRef<str> + ?Sized + 'a>(
        &mut self,
        name: &str,
        texts: impl IntoIterator<Item = (&'a K, &'a String)>,
    ) {
        self.records(name, texts, |record, (key, text)| {
            record.text("key", key.as_ref());
            record.text("text", text.as_str());
        });
    }

    /// The kinds of connection of a manifest.
    pub fn connection_kinds(&mut self, name: &str, kinds: &'static [ConnectionSpec]) {
        self.records(name, kinds, |record, kind| {
            record.text("provider", kind.provider.0);
            record.named("section", kind.section);
            record.text("title", kind.title);
        });
    }

    /// The fields of a dialogue, as the answer to a
    /// [`CONNECTOR_SCHEMA`](crate::contract::CONNECTOR_SCHEMA).
    pub fn connection_schema(&mut self, schema: &ConnectionSchema) {
        self.text("title", schema.title.key());
        self.records("fields", &schema.fields, |record, field| {
            record.field(field);
        });
    }

    /// The connections Rick keeps.
    pub fn connections(&mut self, name: &str, connections: &'a [Connection]) {
        self.records(name, connections, |record, connection| {
            record.text("name", connection.name.as_str());
            record.field_texts("settings", &connection.settings);
        });
    }

    /// A form as it stands, as the arguments of a
    /// [`CONNECTOR_REACT`](crate::contract::CONNECTOR_REACT).
    pub fn connection_form(&mut self, form: &ConnectionForm<'a>) {
        self.field_texts("values", form.values);
        self.texts("edited", form.edited.iter().map(String::as_str));
        if let Some(changed) = form.changed {
            self.text("changed", changed);
        }
        self.bool("settled", form.settled);
    }

    /// What the form does then.
    pub fn connection_reaction(&mut self, reaction: ConnectionReaction) {
        for (name, texts) in [
            ("fill", reaction.fill),
            ("rewrite", reaction.rewrite),
            ("notes", reaction.notes),
        ] {
            self.records(name, texts, |record, (key, text)| {
                record.text("key", key);
                record.text("text", text);
            });
        }
    }

    /// What a test found, as the end of a
    /// [`CONNECTOR_TEST`](crate::contract::CONNECTOR_TEST).
    pub fn connection_test(&mut self, test: ConnectionTest) {
        self.records("checks", test.checks, |record, check| {
            record.text("label", check.label);
            record.named("outcome", check.outcome);
            record.text("detail", check.detail);
        });
        self.bool("good", test.good);
    }

    /// A question, as the arguments of a
    /// [`PROMPTS_ASK`](crate::contract::PROMPTS_ASK).
    pub fn question(&mut self, asked: Asked) {
        self.text("title", asked.title);
        self.text("text", asked.text);
        match asked.kind {
            QuestionKind::Choice { options, default } => {
                self.name("kind", "choice");
                self.texts("options", options);
                self.uint("default", default as u64);
            }
            QuestionKind::Secret { remember } => {
                self.name("kind", "secret");
                if let Some(remember) = remember {
                    self.bool("remember", remember);
                }
            }
        }
        self.bool("warning", asked.warning);
    }

    /// What the user answered.
    pub fn answer(&mut self, answer: Answer) {
        match answer {
            Answer::Choice(index) => self.uint("choice", index as u64),
            Answer::Secret { secret, remember } => {
                self.text("secret", secret);
                self.bool("remember", remember);
            }
            Answer::Cancelled => {}
        }
    }
}

/// A question without its number, which is of the side that shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    /// The dialogue's heading.
    pub title: String,
    /// The body.
    pub text: String,
    /// What kind of answer it wants.
    pub kind: QuestionKind,
    /// Whether it is a warning.
    pub warning: bool,
}

impl Args<'_> {
    /// The texts of fields by their keys. A value without a text is left
    /// out.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] for one without a key.
    pub fn field_texts(&mut self, name: &str) -> Result<BTreeMap<String, String>, Fault> {
        let mut texts = BTreeMap::new();
        for one in self.records(name) {
            let key = one.some_text("key")?;
            if let Some(text) = one.text("text") {
                texts.insert(key.to_owned(), text.to_owned());
            }
        }
        Ok(texts)
    }

    /// The same, with keys that are kept.
    fn by_field(&mut self, of: &str) -> Result<ByField, Fault> {
        let mut texts = ByField::new();
        for one in self.records(of) {
            let key = name(one.link(), one.some_text("key")?)?;
            if let Some(text) = one.text("text") {
                texts.push((key, text.to_owned()));
            }
        }
        Ok(texts)
    }

    /// The kinds of connection of a manifest, less those for a section
    /// nobody here knows.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] for one without a provider or a title.
    pub fn connection_kinds(&mut self, of: &str) -> Result<Vec<ConnectionSpec>, Fault> {
        let mut kinds = Vec::new();
        for one in self.records(of) {
            let provider = ProviderId(name(one.link(), one.some_text("provider")?)?);
            let title = name(one.link(), one.some_text("title")?)?;
            let section = one.text("section").and_then(Named::named);
            if let Some(section) = section {
                kinds.push(ConnectionSpec {
                    provider,
                    section,
                    title,
                });
            }
        }
        Ok(kinds)
    }

    /// The fields of a dialogue.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when it has no title or one of its fields cannot be
    /// read: a form with a field less would save another connection.
    pub fn connection_schema(&mut self) -> Result<ConnectionSchema, Fault> {
        let title = Text(name(&Arc::clone(self.link()), self.some_text("title")?)?);
        let fields = self.records("fields");
        Ok(ConnectionSchema {
            title,
            fields: fields
                .into_iter()
                .map(|mut field| field.field())
                .collect::<Result<_, _>>()?,
        })
    }

    /// The connections Rick keeps.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] for one without a name.
    pub fn connections(&mut self, name: &str) -> Result<Vec<Connection>, Fault> {
        let connections = self.records(name).into_iter().map(|mut one| {
            Ok(Connection {
                name: one.some_text("name")?.to_owned(),
                settings: one.field_texts("settings")?,
            })
        });
        connections.collect()
    }

    /// Reads a form as it stands and has `with` look at it.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] for a value without a key.
    pub fn connection_form<R>(
        &mut self,
        with: impl FnOnce(&ConnectionForm<'_>) -> R,
    ) -> Result<R, Fault> {
        let values = self.field_texts("values")?;
        let edited: BTreeSet<String> = self
            .texts("edited")
            .into_iter()
            .map(str::to_owned)
            .collect();
        Ok(with(&ConnectionForm {
            values: &values,
            edited: &edited,
            changed: self.text("changed"),
            settled: self.bool("settled"),
        }))
    }

    /// What the form does then.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] for a text without a key, or with one that is no name.
    pub fn connection_reaction(&mut self) -> Result<ConnectionReaction, Fault> {
        Ok(ConnectionReaction {
            fill: self.by_field("fill")?,
            rewrite: self.by_field("rewrite")?,
            notes: self.by_field("notes")?,
        })
    }

    /// What a test found.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] for a check without a label.
    pub fn connection_test(&mut self) -> Result<ConnectionTest, Fault> {
        let checks = self.records("checks").into_iter().map(|check| {
            Ok(ConnectionCheck {
                label: check.some_text("label")?.to_owned(),
                outcome: check.named::<CheckOutcome>("outcome")?,
                detail: check.text("detail").unwrap_or_default().to_owned(),
            })
        });
        Ok(ConnectionTest {
            checks: checks.collect::<Result<_, Fault>>()?,
            good: self.bool("good"),
        })
    }

    /// A question.
    ///
    /// # Errors
    ///
    /// *Unsupported* for one of a kind nobody here knows, [`Fault::Bad`] for
    /// a choice of nothing.
    pub fn question(&self) -> Result<Asked, Fault> {
        let kind = if self.name("kind", &QUESTION_KIND)? == "secret" {
            QuestionKind::Secret {
                remember: self.given("remember").then(|| self.bool("remember")),
            }
        } else {
            let options = self.texts("options");
            let last = options.len().checked_sub(1);
            let last = last.ok_or_else(|| bad("a choice without options"))?;
            let default = self.uint("default").unwrap_or(0);
            QuestionKind::Choice {
                options: options.into_iter().map(str::to_owned).collect(),
                default: usize::try_from(default).map_or(last, |at| at.min(last)),
            }
        };
        Ok(Asked {
            title: self.some_text("title")?.to_owned(),
            text: self.some_text("text")?.to_owned(),
            kind,
            warning: self.bool("warning"),
        })
    }

    /// What the user answered; dismissed when it does not say.
    #[must_use]
    pub fn answer(&self) -> Answer {
        if let Some(secret) = self.text("secret") {
            Answer::Secret {
                secret: secret.to_owned(),
                remember: self.bool("remember"),
            }
        } else {
            let choice = self.uint("choice");
            let choice = choice.and_then(|at| usize::try_from(at).ok());
            choice.map_or(Answer::Cancelled, Answer::Choice)
        }
    }
}
