//! E-mail messages: a saved EML file as the message it is instead of as the
//! text it is made of (SPEC.md, *Preview support*).
//!
//! The document has the subject, the sender, the recipients and the date on
//! top, then the text, then a table of the attachments with name, type and
//! size. A message with its text in HTML shows that through the reader of
//! an HTML file ([`ext_preview_markup::html`]), with the pictures the
//! message holds. The *Rendered* toggle ([`RENDERED`]) leads to the source,
//! as for Markdown, and the text layer is the source too, so the pane's
//! *Copy* gives that.
//!
//! A message comes from anyone and says what it likes. Nothing is read
//! outside the file, on the disk or on the web, so the pictures that tell a
//! sender that a message was opened do not; no script runs. The address of
//! a person stands beside the name, and marks that would make a line show
//! as another one are left out of the headers. What is read of a message is
//! bounded. A signed or an encrypted message says so; nothing is checked or
//! decrypted.
//!
//! This crate is a plugin: it builds as a `cdylib` the host loads from
//! `plugins/preview-mail/` through the entry point [`ext::plugin!`]
//! declares, and as an `rlib` for the binary's opt-in `preview-mail`
//! feature and the tests.

// `deny`, not `forbid`: the entry point's export carries its own
// allowance (QUESTIONS.md 82).
#![deny(unsafe_code)]

mod error;
mod message;
mod pictures;
mod text;

use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use ext::i18n::number;
use ext::{
    API_VERSION, Capabilities, Content, ControlId, ControlValue, Document, Extension, Frame, Icon,
    InfoSection, Manifest, Platforms, Points, PreviewControl, PreviewDoc, Previewer, Provider,
    Registry, RenderRequest, Text, TextLayer, Version, async_trait, t,
};
use ext_preview_code::CodeDoc;
use types::{CancelToken, Entry, EntryKind, Error, ExtId, Location};

pub use error::MailError;
use message::Mail;

/// The extension id.
pub const ID: ExtId = ExtId("preview-mail");

/// The Rendered toggle's id: the message rather than its source.
pub const RENDERED: ControlId = ControlId("mail.rendered");

/// Files above this are not opened: a message is read as a whole.
pub const MAX_BYTES: usize = 128 * 1024 * 1024;

/// How much of the source is shown, as of a Markdown file.
const WINDOW: usize = ext_preview_code::WINDOW;

/// The file name extensions the previewer claims.
const PREVIEWS: &[&str] = &["eml"];

/// The score for a message: above the 40 the text previewer claims it with.
const SCORE: u8 = 150;

/// The extension: registers [`MailPreviewer`].
#[derive(Debug)]
pub struct MailPreview {
    manifest: Manifest,
}

impl Default for MailPreview {
    fn default() -> Self {
        Self::new()
    }
}

impl MailPreview {
    /// The extension with its manifest.
    #[must_use]
    pub fn new() -> Self {
        Self {
            manifest: Manifest {
                id: ID,
                name: "E-mail preview",
                description: "Previews saved e-mail messages (EML): the headers, the text with its pictures and a list of the attachments. Nothing is loaded from the web.",
                icon: "FILE_TEXT",
                version: Version::parse(env!("CARGO_PKG_VERSION"))
                    .unwrap_or_else(|_| Version::new(0, 0, 0)),
                api_version: API_VERSION,
                requires: Capabilities::empty(),
                points: Points::PREVIEWER,
                platforms: Platforms::ALL,
                previews: PREVIEWS,
                markers: &[],
                permissions: &[],
                connections: &[],
                commands: &[],
            },
        }
    }
}

impl Extension for MailPreview {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn register(&self, reg: &mut Registry) -> Result<(), Error> {
        reg.translations(&[
            ("en", include_str!("../locales/en.ftl")),
            ("de", include_str!("../locales/de.ftl")),
        ]);
        reg.previewer(Arc::new(MailPreviewer));
        Ok(())
    }
}

#[cfg(not(feature = "boundary"))]
ext::plugin!(|| Arc::new(MailPreview::new()) as Arc<dyn Extension>);
#[cfg(feature = "boundary")]
plugin_sdk::plugin!(
    || Arc::new(MailPreview::new()) as Arc<dyn Extension>,
    protocol_min = 2
);

/// Previews saved messages.
#[derive(Debug, Default)]
pub struct MailPreviewer;

#[async_trait]
impl Previewer for MailPreviewer {
    fn id(&self) -> ExtId {
        ID
    }

    /// By the name and the headers at the start: many files have a line with
    /// a colon first. One too large to be read as a whole is left to those
    /// who show its start.
    fn score(&self, entry: &Entry, sniff: &[u8]) -> u8 {
        let named = entry
            .name
            .rsplit_once('.')
            .is_some_and(|(_, ext)| PREVIEWS.iter().any(|known| ext.eq_ignore_ascii_case(known)));
        let size = entry.size;
        let fits = size.is_none_or(|size| size <= MAX_BYTES as u64);
        // Asked by the name alone, there is no content, and neither is there
        // in an empty file.
        let is_mail = (sniff.is_empty() && size != Some(0)) || message::is_mail(sniff);
        if entry.kind == EntryKind::File && named && fits && is_mail {
            SCORE
        } else {
            0
        }
    }

    async fn open(
        &self,
        loc: &Location,
        provider: Arc<dyn Provider>,
        cancel: CancelToken,
    ) -> Result<Box<dyn PreviewDoc>, Error> {
        let bytes = ext::read_bytes(&*provider, loc, Some(MAX_BYTES + 1), &cancel).await?;
        let doc = ext::blocking(move || MailDoc::open(&bytes, &cancel)).await?;
        tracing::debug!(
            path = %loc.path.to_string_lossy(),
            attachments = doc.mail.attachments,
            blocks = doc.document.blocks.len(),
            "mail: opened"
        );
        Ok(Box::new(doc))
    }
}

/// An opened message and, behind the Rendered toggle, its source.
pub struct MailDoc {
    mail: Mail,
    document: Arc<Document>,
    source: CodeDoc,
    rendered: bool,
    file_size: usize,
}

impl std::fmt::Debug for MailDoc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MailDoc")
            .field("blocks", &self.document.blocks.len())
            .field("attachments", &self.mail.attachments)
            .field("rendered", &self.rendered)
            .finish_non_exhaustive()
    }
}

impl MailDoc {
    /// Reads the message in `bytes`, the whole file. Decodes, so it belongs
    /// on a worker thread.
    ///
    /// # Errors
    ///
    /// `Error::Cancelled` once `cancel` fires, and otherwise a [`MailError`]
    /// in an `Error::Extension`.
    pub fn open(bytes: &[u8], cancel: &CancelToken) -> Result<Self, Error> {
        let mut mail = guarded(|| {
            if bytes.len() > MAX_BYTES {
                return Err(MailError::TooLarge);
            }
            message::read(bytes, cancel)
        })?;
        let start = &bytes[..bytes.len().min(WINDOW)];
        // Without the name, which means no language: the first line tells.
        let source = CodeDoc::new("", start, bytes.len() > WINDOW, Some(bytes.len() as u64));
        Ok(Self {
            document: Arc::new(std::mem::take(&mut mail.document)),
            mail,
            source,
            rendered: true,
            file_size: bytes.len(),
        })
    }

    /// The message as it is shown.
    #[must_use]
    pub fn document(&self) -> &Arc<Document> {
        &self.document
    }

    /// The names of what protects the message, if anything does.
    fn protection(&self) -> Option<String> {
        let protection = self.mail.protection;
        if protection.encrypted {
            Some(t!("preview-mail-encrypted"))
        } else if protection.signed {
            Some(t!("preview-mail-signed"))
        } else {
            None
        }
    }
}

/// Runs a reader over a file from anywhere: should it panic on one, the file
/// is one that cannot be read, and the plugin stays.
fn guarded<T>(work: impl FnOnce() -> Result<T, MailError>) -> Result<T, Error> {
    std::panic::catch_unwind(AssertUnwindSafe(work))
        .unwrap_or(Err(MailError::Unread))
        .map_err(|error| match error {
            MailError::Cancelled => Error::Cancelled,
            other => Error::Extension {
                ext: ID,
                source: other.into(),
            },
        })
}

/// A byte count as `n B`, `n.n KiB` or `n.n MiB`.
fn format_size(bytes: usize) -> String {
    const KIB: f64 = 1024.0;
    // Sizes shown to one decimal; the precision loss is immaterial.
    #[allow(clippy::cast_precision_loss)]
    let value = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if value < KIB * KIB {
        format!("{} KiB", number(value / KIB, 1))
    } else {
        format!("{} MiB", number(value / (KIB * KIB), 1))
    }
}

impl PreviewDoc for MailDoc {
    fn pages(&self) -> Option<usize> {
        None
    }

    /// The source, whatever the toggle: the view when it is off, and for a
    /// pane that lays out no documents.
    fn render(&mut self, page: usize, req: RenderRequest) -> Result<Frame, Error> {
        self.source.render(page, req)
    }

    fn text_layer(&self) -> Option<&TextLayer> {
        self.source.text_layer()
    }

    fn content(&self) -> Option<Content> {
        self.rendered
            .then(|| Content::Document(Arc::clone(&self.document)))
    }

    /// *File info*: the headers that tell one message from another.
    fn sections(&self) -> Vec<InfoSection> {
        let some = |text: &String| Some(text.clone()).filter(|text| !text.is_empty());
        let mail = &self.mail;
        let rows = [
            ("preview-mail-subject", some(&mail.subject)),
            ("preview-mail-from", some(&mail.from)),
            ("preview-mail-date", some(&mail.date)),
            (
                "preview-mail-attachments",
                Some(mail.attachments.to_string()),
            ),
            ("preview-mail-protection", self.protection()),
            ("preview-mail-size", Some(format_size(self.file_size))),
        ];
        vec![InfoSection {
            id: "file",
            title: Text("preview-mail-file-info"),
            icon: Icon::Info,
            rows: rows
                .into_iter()
                .filter_map(|(key, value)| Some((t!(key), value?)))
                .collect(),
        }]
    }

    /// `E-mail · 2 attachments · 1.2 MiB`.
    fn status(&self) -> Vec<String> {
        let mail = &self.mail;
        let mut status = vec![t!("preview-mail-format")];
        if mail.attachments > 0 {
            status.push(t!(
                "preview-mail-attachment-count",
                count = mail.attachments
            ));
        }
        status.extend(self.protection());
        status.push(format_size(self.file_size));
        if mail.cut {
            status.push(t!("preview-mail-cut"));
        }
        if mail.web > 0 {
            status.push(t!("preview-mail-web", count = mail.web));
        }
        status
    }

    fn controls(&self) -> Vec<PreviewControl> {
        vec![PreviewControl::Toggle {
            id: RENDERED,
            icon: Icon::Rendered,
            label: ext::i18n::label(t!("preview-mail-rendered")),
            on: self.rendered,
        }]
    }

    fn set_control(&mut self, id: ControlId, value: ControlValue) -> Result<(), Error> {
        match (id, value) {
            (RENDERED, ControlValue::Bool(on)) => {
                self.rendered = on;
                Ok(())
            }
            _ => Err(Error::Unsupported("no such control")),
        }
    }
}

#[cfg(test)]
mod tests;
