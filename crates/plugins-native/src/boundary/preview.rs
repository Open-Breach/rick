//! A plugin's previewers.

use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use ext::{
    Content, ControlId, ControlValue, DialogFilter, Frame, Gesture, Grid, Icon, InfoSection,
    Listing, MissingLibrary, PreviewControl, PreviewDoc, Previewer, Provider, Reads, RenderRequest,
    Text, TextLayer, Transport, async_trait,
};
use plugin_abi::args::{Args, Fault, Pack, bad};
use plugin_abi::contract::{
    Call, DOCUMENT_CANCEL, DOCUMENT_CHOOSE, DOCUMENT_FACTS, DOCUMENT_RENDER, DOCUMENT_SET_CONTROL,
    DOCUMENT_THUMBNAIL, GRID_CELLS, PLAYBACK_SET, PLAYBACK_STATE, PLAYBACK_STEP, PREVIEWER_OPEN,
    PREVIEWER_SCORE,
};
use plugin_abi::convert::Named;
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
        // Cancelled, it still waits for the plugin to let go: until then the
        // work takes the memory this one is counted for.
        let opened = self.object.ask_to_the_end(
            &PREVIEWER_OPEN,
            &cancel,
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
        let (remote, facts) = opened.await?;
        Ok(Box::new(Document::new(remote, facts, cancel)))
    }
}

/// What a document said of itself last.
#[derive(Clone, Default)]
struct Facts {
    pages: Option<usize>,
    text: Option<TextLayer>,
    sections: Vec<InfoSection>,
    status: Vec<String>,
    controls: Vec<PreviewControl>,
    content: Option<Content>,
    playback: Option<Arc<Playback>>,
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
        if facts.mentions("controls") {
            let link = Arc::clone(facts.link());
            let controls = facts.records("controls");
            let known = controls.iter().map(|c| control(&link, c));
            // One that this Rick does not know is left out.
            self.controls = known
                .filter_map(Result::transpose)
                .collect::<Result<_, Fault>>()?;
        }
        if facts.mentions("content") {
            self.content = match facts.record("content") {
                Ok(record) => content(record)?,
                Err(_) => None,
            };
        }
        if facts.mentions("playback") {
            let given = facts.given("playback");
            let playback = given.then(|| facts.object("playback")).transpose()?;
            self.playback = playback.map(|remote| Arc::new(Playback(remote)));
        }
        Ok(())
    }
}

/// A control of the toolbar or over the content; `None` for a kind or a
/// gesture this Rick does not know.
fn control(link: &link::Link, record: &Args<'_>) -> Result<Option<PreviewControl>, Fault> {
    let id = || Ok::<_, Fault>(ControlId(name(link, record.some_text("id")?)?));
    let label = || name(link, record.some_text("label")?);
    // One that is missing is read like an unknown one.
    let icon = || {
        let icon = record.text("icon").and_then(<Icon as Named>::named);
        icon.unwrap_or(Icon::Info)
    };
    Ok(match record.text("kind") {
        Some("toggle") => Some(PreviewControl::Toggle {
            id: id()?,
            icon: icon(),
            label: label()?,
            on: record.bool("on"),
        }),
        Some("button") => Some(PreviewControl::Button {
            id: id()?,
            icon: icon(),
            label: label()?,
            enabled: record.bool("enabled"),
        }),
        Some("choice") => Some(PreviewControl::Choice {
            id: id()?,
            label: Text(label()?),
            names: owned(record.texts("names")).into(),
            current: record
                .uint("current")
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(|| bad("a choice without a current part"))?,
        }),
        Some("pointer") => match record.text("gesture").and_then(<Gesture as Named>::named) {
            Some(gesture) => Some(PreviewControl::Pointer {
                id: id()?,
                gesture,
                label: label()?,
            }),
            None => None,
        },
        _ => None,
    })
}

/// What the pane lays out itself; `None` for what this Rick does not know,
/// which it shows as the text that is drawn.
fn content(mut record: Args<'_>) -> Result<Option<Content>, Fault> {
    let Some(kind) = record.first() else {
        return Ok(None);
    };
    let mut of = record.record(kind)?;
    let link = Arc::clone(of.link());
    let text = |of: &Args<'_>, key| of.some_text(key).map(str::to_owned);
    Ok(Some(match kind {
        "listing" => Content::Listing(Arc::new(Listing {
            entries: of.listed_entries("entries")?,
            stats: text(&of, "stats")?,
            truncated: of.bool("truncated"),
        })),
        "grid" => Content::Grid(Arc::new(Table {
            header: owned(of.texts("header")),
            rows: usize::try_from(of.uint("rows").unwrap_or(0))
                .map_err(|_| bad("too many rows"))?,
            remote: of.object("object")?,
        })),
        "document" => Content::Document(Arc::new(of.document("blocks", "pictures")?)),
        "missing_library" => Content::MissingLibrary(Arc::new(MissingLibrary {
            name: text(&of, "name")?,
            install: text(&of, "install")?,
            setting: (
                ExtId(name(&link, of.some_text("extension")?)?),
                name(&link, of.some_text("setting")?)?,
            ),
            filters: of
                .records("filters")
                .iter()
                .map(|filter| {
                    let extensions = link.names(&filter.texts("extensions"));
                    Ok(DialogFilter {
                        name: name(&link, filter.some_text("name")?)?,
                        extensions: extensions.ok_or_else(|| bad("a name too many"))?,
                    })
                })
                .collect::<Result<_, Fault>>()?,
            detail: text(&of, "detail")?,
        })),
        _ => return Ok(None),
    }))
}

/// A table of a plugin, which gives the rows in view.
struct Table {
    header: Vec<String>,
    rows: usize,
    remote: link::Remote,
}

impl Grid for Table {
    fn header(&self) -> &[String] {
        &self.header
    }

    fn rows(&self) -> usize {
        self.rows
    }

    fn cells(&self, range: Range<usize>) -> Vec<Vec<String>> {
        let end = range.end.min(self.rows);
        if range.start >= end {
            return Vec::new();
        }
        let rows = self.remote.call(
            &GRID_CELLS,
            |args| {
                args.uint("start", range.start as u64);
                args.uint("end", end as u64);
            },
            |answer| answer.table_rows("rows"),
        );
        let mut rows = rows.unwrap_or_else(|fault| {
            tracing::warn!(%fault, "no rows of a table");
            Vec::new()
        });
        // A row that is missing is empty: none takes another's place.
        rows.resize(end - range.start, Vec::new());
        rows
    }
}

/// The playback of a plugin's document.
struct Playback(link::Remote);

/// Where it stood when it was asked.
struct State {
    playing: bool,
    position: Duration,
    duration: Option<Duration>,
    volume: f32,
    speed: f32,
    looping: bool,
}

impl Playback {
    /// `None` when the plugin does not answer: it then neither plays nor
    /// moves.
    fn state(&self) -> Option<State> {
        let state = self.0.call(
            &PLAYBACK_STATE,
            |_| {},
            |answer| {
                // Half of a double is what the plugin had.
                #[allow(clippy::cast_possible_truncation)]
                let factor = |name| answer.float(name).unwrap_or(1.0) as f32;
                Ok(State {
                    playing: answer.bool("playing"),
                    position: Duration::from_nanos(answer.uint("position").unwrap_or(0)),
                    duration: answer.uint("duration").map(Duration::from_nanos),
                    volume: factor("volume"),
                    speed: factor("speed"),
                    looping: answer.bool("looping"),
                })
            },
        );
        let state = state.inspect_err(|fault| tracing::warn!(%fault, "a playback does not answer"));
        state.ok()
    }

    fn set(&self, pack: impl FnOnce(&mut Pack<'_>)) {
        let set = self.0.call(&PLAYBACK_SET, pack, |_| Ok(()));
        if let Err(fault) = set {
            tracing::warn!(%fault, "a playback was not changed");
        }
    }
}

impl Transport for Playback {
    fn play(&self) {
        self.set(|args| args.bool("playing", true));
    }

    fn pause(&self) {
        self.set(|args| args.bool("playing", false));
    }

    fn seek(&self, to: Duration) {
        let to = u64::try_from(to.as_nanos()).unwrap_or(u64::MAX);
        self.set(|args| args.uint("position", to));
    }

    fn position(&self) -> Duration {
        self.state().map_or_default(|state| state.position)
    }

    fn duration(&self) -> Option<Duration> {
        self.state()?.duration
    }

    fn playing(&self) -> bool {
        self.state().is_some_and(|state| state.playing)
    }

    fn volume(&self) -> f32 {
        self.state().map_or(1.0, |state| state.volume)
    }

    fn set_volume(&self, volume: f32) {
        self.set(|args| args.float("volume", volume.into()));
    }

    fn speed(&self) -> f32 {
        self.state().map_or(1.0, |state| state.speed)
    }

    fn set_speed(&self, speed: f32) {
        self.set(|args| args.float("speed", speed.into()));
    }

    fn step(&self) {
        let _ = self.0.call(&PLAYBACK_STEP, |_| {}, |_| Ok(()));
    }

    fn looping(&self) -> bool {
        self.state().is_some_and(|state| state.looping)
    }

    fn set_looping(&self, on: bool) {
        self.set(|args| args.bool("looping", on));
    }
}

fn owned(texts: Vec<&str>) -> Vec<String> {
    texts.into_iter().map(str::to_owned).collect()
}

/// An open document of a plugin.
struct Document {
    remote: Arc<link::Remote>,
    facts: Facts,
    cancel: CancelToken,
    /// Tells the plugin of a cancel while the document is there.
    watch: tokio::task::AbortHandle,
}

impl Drop for Document {
    fn drop(&mut self) {
        self.watch.abort();
    }
}

/// Tells the plugin that the preview was cancelled.
fn call_off(document: &link::Remote) {
    if let Err(fault) = document.call(&DOCUMENT_CANCEL, |_| {}, |_| Ok(())) {
        tracing::debug!(%fault, "a document does not hear of a cancel");
    }
}

impl Document {
    fn new(remote: link::Remote, facts: Facts, cancel: CancelToken) -> Self {
        let remote = Arc::new(remote);
        let cancelled = cancel.cancelled();
        // Without holding the document, which may be gone by then.
        let document = Arc::downgrade(&remote);
        let watch = ext::runtime::handle().spawn(async move {
            cancelled.await;
            if let Some(document) = document.upgrade() {
                call_off(&document);
            }
        });
        Self {
            remote,
            facts,
            cancel,
            watch: watch.abort_handle(),
        }
    }

    /// Has the plugin draw with `call`, which takes the size besides what
    /// `more` packs.
    fn draw(
        &mut self,
        call: &'static Call,
        req: RenderRequest,
        more: impl FnOnce(&mut Pack<'_>),
    ) -> Result<Frame, Fault> {
        // Who watches may not have come to it yet.
        if self.cancel.is_cancelled() {
            call_off(&self.remote);
        }
        let facts = &mut self.facts;
        self.remote.call(
            call,
            |args| {
                more(args);
                args.uint("width", req.width.into());
                args.uint("height", req.height.into());
                args.float("scale", req.scale.into());
                args.bool("dark", req.dark);
            },
            |mut answer| {
                facts.hear(answer.record("facts")?)?;
                answer.frame("frame")
            },
        )
    }

    /// Has the plugin read another part. Waits for it, on the worker thread
    /// this is called on, and when `cancel` fires until the plugin has let
    /// go of the document.
    fn choose(&mut self, id: ControlId, index: usize, cancel: &CancelToken) -> Result<(), Error> {
        let mut facts = self.facts.clone();
        let chosen = self.remote.ask_to_the_end(
            &DOCUMENT_CHOOSE,
            cancel,
            |args| {
                args.text("id", id.0);
                args.uint("index", index as u64);
            },
            move |mut end| {
                facts.hear(end.record("facts")?)?;
                Ok(facts)
            },
        );
        self.facts = futures::executor::block_on(chosen).map_err(|fault| self.failed(fault))?;
        Ok(())
    }

    /// The error of a call that failed. When the document itself did, it may
    /// say something else of itself now, which the answer did not bring.
    fn failed(&mut self, fault: Fault) -> Error {
        if matches!(fault, Fault::Failed(_)) {
            let facts = &mut self.facts;
            let heard = self.remote.call(
                &DOCUMENT_FACTS,
                |_| {},
                |mut answer| facts.hear(answer.record("facts")?),
            );
            if let Err(fault) = heard {
                tracing::debug!(%fault, "nothing new of a document");
            }
        }
        fault.into()
    }
}

impl PreviewDoc for Document {
    fn pages(&self) -> Option<usize> {
        self.facts.pages
    }

    fn render(&mut self, page: usize, req: RenderRequest) -> Result<Frame, Error> {
        self.draw(&DOCUMENT_RENDER, req, |args| args.uint("page", page as u64))
            .map_err(|fault| self.failed(fault))
    }

    fn thumbnail(&mut self, req: RenderRequest) -> Result<Frame, Error> {
        match self.draw(&DOCUMENT_THUMBNAIL, req, |_| {}) {
            Err(Fault::UnknownCall) => self.render(0, req),
            drawn => drawn.map_err(|fault| self.failed(fault)),
        }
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
        self.facts.controls.clone()
    }

    fn set_control(&mut self, id: ControlId, value: ControlValue) -> Result<(), Error> {
        if let ControlValue::Choice { index, cancel } = value {
            return self.choose(id, index, &cancel);
        }
        let facts = &mut self.facts;
        let set = self.remote.call(
            &DOCUMENT_SET_CONTROL,
            |args| {
                args.text("id", id.0);
                match value {
                    ControlValue::Bool(on) => args.bool("on", on),
                    ControlValue::Delta { x, y } => {
                        args.float("x", x.into());
                        args.float("y", y.into());
                    }
                    ControlValue::Pressed | ControlValue::Choice { .. } => {}
                }
            },
            |mut answer| facts.hear(answer.record("facts")?),
        );
        set.map_err(|fault| self.failed(fault))
    }

    fn content(&self) -> Option<Content> {
        self.facts.content.clone()
    }

    fn transport(&self) -> Option<Arc<dyn Transport>> {
        let playback = Arc::clone(self.facts.playback.as_ref()?);
        Some(playback)
    }
}
