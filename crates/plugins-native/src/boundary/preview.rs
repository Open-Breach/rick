//! A plugin's previewers.

use std::sync::Arc;

use ext::{
    ControlId, ControlValue, Frame, InfoSection, PreviewControl, PreviewDoc, Previewer, Provider,
    Reads, RenderRequest, Text, TextLayer, Transport, async_trait,
};
use plugin_abi::args::{Args, Fault};
use plugin_abi::contract::{DOCUMENT_RENDER, PREVIEWER_OPEN, PREVIEWER_SCORE};
use plugin_abi::link;
use plugin_abi::provider::Served;
use types::{CancelToken, Entry, Error, ExtId, Location};

use super::name;

/// A previewer of a plugin.
pub(super) struct Remote {
    id: ExtId,
    reads: Reads,
    object: link::Remote,
}

impl Remote {
    pub(super) fn read(id: ExtId, record: &mut Args<'_>) -> Result<Self, Fault> {
        Ok(Self {
            id,
            reads: record.named("reads")?,
            object: record.object("object")?,
        })
    }
}

#[async_trait]
impl Previewer for Remote {
    fn id(&self) -> ExtId {
        self.id
    }

    fn score(&self, entry: &Entry, sniff: &[u8]) -> u8 {
        let score = self.object.call(
            &PREVIEWER_SCORE,
            |args| {
                args.entries("entry", std::slice::from_ref(entry));
                args.raw_bytes("sniff", sniff);
            },
            |answer| Ok(answer.uint("score").unwrap_or(0)),
        );
        match score {
            Ok(score) => u8::try_from(score).unwrap_or(u8::MAX),
            Err(fault) => {
                tracing::warn!(plugin = self.id.0, %fault, "no score");
                0
            }
        }
    }

    fn reads(&self) -> Reads {
        self.reads
    }

    async fn open(
        &self,
        loc: &Location,
        provider: Arc<dyn Provider>,
        cancel: CancelToken,
    ) -> Result<Box<dyn PreviewDoc>, Error> {
        let opened = self.object.ask(
            &PREVIEWER_OPEN,
            |args| {
                args.location("at", loc);
                args.object("provider", Arc::new(Served(provider)));
            },
            |mut end| {
                let mut facts = Facts::default();
                facts.hear(end.record("facts")?)?;
                Ok((end.object("document")?, facts))
            },
        );
        tokio::select! {
            opened = opened => {
                let (remote, facts) = opened?;
                Ok(Box::new(Document { remote, facts }))
            }
            // The plugin is told by the call being dropped.
            () = cancel.cancelled() => Err(Error::Cancelled),
        }
    }
}

/// What a document said of itself last.
#[derive(Default)]
struct Facts {
    pages: Option<usize>,
    text: Option<TextLayer>,
    sections: Vec<InfoSection>,
    status: Vec<String>,
}

impl Facts {
    /// Takes over what is new.
    fn hear(&mut self, mut facts: Args<'_>) -> Result<(), Fault> {
        if facts.mentions("pages") {
            self.pages = facts.uint("pages").and_then(|n| usize::try_from(n).ok());
        }
        if facts.mentions("text") {
            self.text = facts.given("text").then(|| TextLayer {
                pages: owned(facts.texts("text")),
            });
        }
        if facts.mentions("status") {
            self.status = owned(facts.texts("status"));
        }
        if facts.mentions("sections") {
            let link = Arc::clone(facts.link());
            self.sections = facts
                .records("sections")
                .iter_mut()
                .map(|section| {
                    let row = |row: &Args<'_>| {
                        let name = row.some_text("name")?.to_owned();
                        Ok((name, row.some_text("value")?.to_owned()))
                    };
                    Ok(InfoSection {
                        id: name(&link, section.some_text("id")?)?,
                        title: Text(name(&link, section.some_text("title")?)?),
                        icon: section.named("icon")?,
                        rows: section
                            .records("rows")
                            .iter()
                            .map(row)
                            .collect::<Result<_, Fault>>()?,
                    })
                })
                .collect::<Result<_, Fault>>()?;
        }
        Ok(())
    }
}

fn owned(texts: Vec<&str>) -> Vec<String> {
    texts.into_iter().map(str::to_owned).collect()
}

/// An open document of a plugin.
struct Document {
    remote: link::Remote,
    facts: Facts,
}

impl PreviewDoc for Document {
    fn pages(&self) -> Option<usize> {
        self.facts.pages
    }

    fn render(&mut self, page: usize, req: RenderRequest) -> Result<Frame, Error> {
        let facts = &mut self.facts;
        let frame = self.remote.call(
            &DOCUMENT_RENDER,
            |args| {
                args.uint("page", page as u64);
                args.uint("width", req.width.into());
                args.uint("height", req.height.into());
                args.float("scale", req.scale.into());
                args.bool("dark", req.dark);
            },
            |mut answer| {
                facts.hear(answer.record("facts")?)?;
                answer.frame("frame")
            },
        );
        Ok(frame?)
    }

    fn text_layer(&self) -> Option<&TextLayer> {
        self.facts.text.as_ref()
    }

    fn sections(&self) -> Vec<InfoSection> {
        self.facts.sections.clone()
    }

    fn status(&self) -> Vec<String> {
        self.facts.status.clone()
    }

    fn controls(&self) -> Vec<PreviewControl> {
        Vec::new()
    }

    fn set_control(&mut self, _: ControlId, _: ControlValue) -> Result<(), Error> {
        Err(Error::Unsupported("the document has no controls"))
    }

    fn transport(&mut self) -> Option<&mut dyn Transport> {
        None
    }
}
