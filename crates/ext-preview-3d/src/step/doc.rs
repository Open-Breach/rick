//! The document of a STEP file: the model, and its source one toggle away.

use ext::{
    ControlId, ControlValue, Frame, Icon, InfoSection, PreviewControl, PreviewDoc, RenderRequest,
    Text, TextBlock, TextLayer, Transport, t,
};
use types::Error;

use super::StepError;
use crate::Doc3d;

/// The Rendered toggle's id: the model rather than the source.
pub const RENDERED: ControlId = ControlId("3d.rendered");
/// How much of the source is shown.
pub const WINDOW: usize = 1024 * 1024;

/// An opened STEP file. A file that is not drawn falls to its source with
/// the reason in the footer.
#[derive(Debug)]
pub struct StepDoc {
    /// The model, or why it is not drawn.
    model: Result<Doc3d, StepError>,
    /// The start of the file.
    source: TextLayer,
    /// The source is longer than what is shown.
    cut: bool,
    size: Option<u64>,
    rendered: bool,
}

impl StepDoc {
    /// The document of a file of `size` bytes that starts with `bytes` and
    /// gave `model`.
    #[must_use]
    pub fn new(model: Result<Doc3d, StepError>, source: Source, size: Option<u64>) -> Self {
        Self {
            model,
            source: TextLayer {
                pages: vec![source.text],
            },
            cut: source.cut,
            size,
            rendered: true,
        }
    }

    /// The model, when it is drawn.
    #[must_use]
    pub fn model(&self) -> Option<&Doc3d> {
        self.model.as_ref().ok()
    }

    /// Whether the pane shows the model rather than the source.
    fn drawn(&self) -> bool {
        self.rendered && self.model.is_ok()
    }
}

/// Why the pane shows the source and no model.
fn not_rendered(error: &StepError) -> String {
    t!("preview-3d-not-rendered", reason = error.to_string())
}

/// The start of a STEP file as text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    text: String,
    cut: bool,
}

/// `shown` without the character it breaks off in, if it does.
fn whole(shown: &[u8]) -> &[u8] {
    match std::str::from_utf8(shown) {
        Err(error) if error.error_len().is_none() => &shown[..error.valid_up_to()],
        _ => shown,
    }
}

impl Source {
    /// The first [`WINDOW`] bytes of `bytes`, up to the end of a line.
    #[must_use]
    pub fn of(bytes: &[u8]) -> Self {
        let cut = bytes.len() > WINDOW;
        let shown = if cut {
            let window = &bytes[..WINDOW];
            let end = window
                .iter()
                .rposition(|b| *b == b'\n')
                .map_or(WINDOW, |at| at + 1);
            &window[..end]
        } else {
            bytes
        };
        // As the text previewer: a byte order mark, UTF-8, Windows-1252.
        let text = match encoding_rs::Encoding::for_bom(shown) {
            Some((encoding, mark)) => encoding.decode(&shown[mark..]).0,
            None => std::str::from_utf8(whole(shown)).map_or_else(
                |_| encoding_rs::WINDOWS_1252.decode(shown).0,
                std::borrow::Cow::Borrowed,
            ),
        };
        Self {
            text: text.into_owned(),
            cut,
        }
    }
}

impl PreviewDoc for StepDoc {
    fn pages(&self) -> Option<usize> {
        None
    }

    fn render(&mut self, page: usize, req: RenderRequest) -> Result<Frame, Error> {
        if page != 0 {
            return Err(Error::NotFound);
        }
        if self.rendered
            && let Ok(model) = &mut self.model
        {
            return model.render(page, req);
        }
        Ok(Frame::Text(TextBlock {
            text: self.source.pages.concat(),
            language: None,
            spans: Vec::new(),
        }))
    }

    fn text_layer(&self) -> Option<&TextLayer> {
        Some(&self.source)
    }

    fn sections(&self) -> Vec<InfoSection> {
        match &self.model {
            Ok(model) => model.sections(),
            Err(error) => {
                let mut rows = vec![(t!("preview-3d-format"), "STEP".to_owned())];
                if let Some(size) = self.size {
                    rows.push((t!("preview-3d-size"), crate::format_size(size)));
                }
                rows.push((t!("preview-3d-rendering"), not_rendered(error)));
                vec![InfoSection {
                    id: "file",
                    title: Text("preview-3d-file-info"),
                    icon: Icon::Info,
                    rows,
                }]
            }
        }
    }

    fn status(&self) -> Vec<String> {
        let mut facts = match &self.model {
            Ok(model) => model.status(),
            Err(error) => vec!["STEP".to_owned(), not_rendered(error)],
        };
        if self.cut && !self.drawn() {
            facts.push(t!(
                "preview-3d-first-shown",
                size = crate::format_size(WINDOW as u64)
            ));
        }
        facts
    }

    /// The Rendered toggle first; the pointer turns the model only while it
    /// is shown, and selects in the source otherwise.
    fn controls(&self) -> Vec<PreviewControl> {
        let mut controls = vec![PreviewControl::Toggle {
            id: RENDERED,
            icon: Icon::Rendered,
            label: ext::i18n::label(t!("preview-3d-rendered")),
            on: self.rendered,
        }];
        if self.drawn()
            && let Ok(model) = &self.model
        {
            controls.extend(model.controls());
        }
        controls
    }

    fn set_control(&mut self, id: ControlId, value: ControlValue) -> Result<(), Error> {
        match (id, value) {
            (RENDERED, ControlValue::Bool(on)) => {
                self.rendered = on;
                Ok(())
            }
            (RENDERED, _) => Err(Error::Unsupported("the Rendered toggle takes on or off")),
            (id, value) => match &mut self.model {
                Ok(model) => model.set_control(id, value),
                Err(_) => Err(Error::Unsupported("no such control")),
            },
        }
    }

    fn transport(&mut self) -> Option<&mut dyn Transport> {
        None
    }
}
