//! The plugin's previewers and their documents.

use std::sync::{Arc, Mutex, PoisonError};

use ext::{InfoSection, PreviewDoc, Previewer, RenderRequest};
use plugin_abi::args::{Args, Fault, Pack, bad};
use plugin_abi::contract::{Call, DOCUMENT_RENDER, PREVIEWER_OPEN, PREVIEWER_SCORE};
use plugin_abi::link::{Object, Started};
use plugin_abi::provider::Proxy;

pub(crate) struct Preview(pub(crate) Arc<dyn Previewer>);

impl Object for Preview {
    fn call(
        &self,
        call: &'static Call,
        args: Args<'_>,
        answer: &mut Pack<'_>,
    ) -> Result<(), Fault> {
        if call.name != PREVIEWER_SCORE.name {
            return Err(Fault::UnknownCall);
        }
        let score = self.0.score(&args.entry("entry")?, args.bytes("sniff"));
        answer.uint("score", score.into());
        Ok(())
    }

    fn start(
        &self,
        call: &'static Call,
        mut args: Args<'_>,
        _: &mut Pack<'_>,
        started: Started,
    ) -> Result<(), Fault> {
        if call.name != PREVIEWER_OPEN.name {
            return Err(Fault::UnknownCall);
        }
        let at = args.location("at")?.clone();
        let cancel = started.cancel().clone();
        let rick = args.object("provider")?;
        let provider = Arc::new(Proxy::until(at.provider, rick, cancel.clone()));
        let previewer = Arc::clone(&self.0);
        let open = async move { previewer.open(&at, provider, cancel).await };
        // A cancelled one is not dropped: what it still does on another
        // thread takes the memory Rick counts it for. Only what it waits
        // for from Rick, a file on a server that is gone, ends at once.
        started.answer_to_the_end(open, |end, doc| {
            let mut told = Told::default();
            end.record("facts", |facts| told.tell(&*doc, facts));
            end.object("document", Arc::new(Document(Mutex::new((doc, told)))));
        });
        Ok(())
    }
}

/// An open document. Rick draws one page at a time.
struct Document(Mutex<(Box<dyn PreviewDoc>, Told)>);

impl Object for Document {
    fn call(
        &self,
        call: &'static Call,
        args: Args<'_>,
        answer: &mut Pack<'_>,
    ) -> Result<(), Fault> {
        if call.name != DOCUMENT_RENDER.name {
            return Err(Fault::UnknownCall);
        }
        let number = |name| args.uint(name).unwrap_or(0);
        let pixels = |name| u32::try_from(number(name)).map_err(|_| bad("too many pixels"));
        // Half of a double is what Rick had.
        #[allow(clippy::cast_possible_truncation)]
        let request = RenderRequest {
            width: pixels("width")?,
            height: pixels("height")?,
            scale: args.float("scale").unwrap_or(1.0) as f32,
            dark: args.bool("dark"),
        };
        let page = usize::try_from(number("page")).map_err(|_| bad("no such page"))?;
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (doc, told) = &mut *held;
        let frame = doc.render(page, request)?;
        answer.frame("frame", frame);
        answer.record("facts", |facts| told.tell(&**doc, facts));
        Ok(())
    }
}

/// What Rick knows of a document, so that only what changed is sent.
#[derive(Default)]
struct Told(Option<Facts>);

#[derive(PartialEq)]
struct Facts {
    pages: Option<usize>,
    /// How many pages of text, and bytes in them: what Rick, too, tells one
    /// text from another by.
    text: Option<(usize, usize)>,
    sections: Vec<InfoSection>,
    status: Vec<String>,
}

impl Told {
    fn tell(&mut self, doc: &dyn PreviewDoc, facts: &mut Pack<'_>) {
        let layer = doc.text_layer();
        let now = Facts {
            pages: doc.pages(),
            text: layer.map(|l| (l.pages.len(), l.pages.iter().map(String::len).sum())),
            sections: doc.sections(),
            status: doc.status(),
        };
        let was = self.0.as_ref();
        if was.is_none_or(|was| was.pages != now.pages) {
            match now.pages {
                Some(pages) => facts.uint("pages", pages as u64),
                None => facts.nothing("pages"),
            }
        }
        if was.is_none_or(|was| was.text != now.text) {
            match layer {
                Some(layer) => facts.texts("text", layer.pages.iter().cloned()),
                None => facts.nothing("text"),
            }
        }
        if was.is_none_or(|was| was.sections != now.sections) {
            facts.records("sections", &now.sections, |section, from| {
                section.text("id", from.id);
                section.text("title", from.title.0);
                section.named("icon", from.icon);
                section.records("rows", &from.rows, |row, (name, value)| {
                    row.text("name", name.clone());
                    row.text("value", value.clone());
                });
            });
        }
        if was.is_none_or(|was| was.status != now.status) {
            facts.texts("status", now.status.iter().cloned());
        }
        self.0 = Some(now);
    }
}
