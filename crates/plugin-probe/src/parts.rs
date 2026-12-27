//! What stands in for a document of several parts, sheets or chapters
//! (specs/plugin-boundary.md §5): each part has a text, a table and rows of
//! its own, and among them is one that takes its time, one that cannot be
//! read and one whose reading panics.

use std::sync::Arc;
use std::time::{Duration, Instant};

use ext::{
    Buffer, Content, ControlId, ControlValue, Frame, Grid, Icon, InfoSection, PreviewControl,
    PreviewDoc, Previewer, Provider, RenderRequest, Text, TextBlock, TextLayer, async_trait,
};
use types::{CancelToken, Entry, Error, ExtId, Location};

use crate::ID;
use crate::stand_in::ends_with;

/// The parts, in their order. The texts of the first two are equally long.
pub const NAMES: [&str; 5] = ["Dawn", "Dusk", "Slow", "Broken", "Panics"];

/// How long *Slow* is read when nobody cancels it.
pub const SLOW: Duration = Duration::from_secs(2);

/// The switcher of the parts.
pub const PART: ControlId = ControlId("probe.part");

/// Back to the first part. Nothing to press while it is shown.
pub const FIRST: ControlId = ControlId("probe.first");

/// The side of the picture for the Icons view.
pub const SIDE: u32 = 3;

/// Previews `*.parts` files.
#[derive(Debug)]
pub struct Parts;

#[async_trait]
impl Previewer for Parts {
    fn id(&self) -> ExtId {
        ID
    }

    fn score(&self, entry: &Entry, _: &[u8]) -> u8 {
        ends_with(entry, "parts")
    }

    async fn open(
        &self,
        _: &Location,
        _: Arc<dyn Provider>,
        _: CancelToken,
    ) -> Result<Box<dyn PreviewDoc>, Error> {
        Ok(Box::new(Book::new()))
    }
}

/// The document of [`Parts`].
pub struct Book {
    names: Arc<[String]>,
    current: usize,
    text: TextLayer,
    table: Arc<Rows>,
}

/// A row for every letter of the part's name.
struct Rows([String; 1]);

impl Grid for Rows {
    fn header(&self) -> &[String] {
        &self.0
    }

    fn rows(&self) -> usize {
        self.0[0].len()
    }

    fn cells(&self, range: std::ops::Range<usize>) -> Vec<Vec<String>> {
        let rows = range.start..range.end.min(self.rows());
        rows.map(|row| vec![format!("{} {row}", self.0[0])])
            .collect()
    }
}

impl Default for Book {
    fn default() -> Self {
        Self::new()
    }
}

impl Book {
    /// One that shows the first part.
    #[must_use]
    pub fn new() -> Self {
        let mut book = Self {
            names: NAMES.map(str::to_owned).into(),
            current: 0,
            text: TextLayer { pages: Vec::new() },
            table: Arc::new(Rows([String::new()])),
        };
        book.show(0);
        book
    }

    fn show(&mut self, part: usize) {
        self.current = part;
        self.text.pages = vec![format!("the text of {}", NAMES[part])];
        self.table = Arc::new(Rows([NAMES[part].to_owned()]));
    }

    fn read(&mut self, part: usize, cancel: &CancelToken) -> Result<(), Error> {
        let name = NAMES.get(part).ok_or(Error::NotFound)?;
        let until = Instant::now() + SLOW;
        while *name == "Slow" && Instant::now() < until && !cancel.is_cancelled() {
            std::thread::sleep(Duration::from_millis(1));
        }
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        assert_ne!(*name, "Panics", "the probe panics in a part");
        if *name == "Broken" {
            return Err(Error::Unsupported("the part is damaged"));
        }
        self.show(part);
        Ok(())
    }
}

impl PreviewDoc for Book {
    fn pages(&self) -> Option<usize> {
        None
    }

    fn render(&mut self, _: usize, _: RenderRequest) -> Result<Frame, Error> {
        Ok(Frame::Text(TextBlock {
            text: self.text.pages[0].clone(),
            language: None,
            spans: Vec::new(),
        }))
    }

    fn thumbnail(&mut self, req: RenderRequest) -> Result<Frame, Error> {
        if req.width < SIDE || req.height < SIDE {
            return Err(Error::Unsupported("no picture that small"));
        }
        let pixel = [u8::from(req.dark), 2, 3, 255];
        let data: Buffer = pixel.repeat((SIDE * SIDE) as usize).into();
        Ok(Frame::Rgba {
            width: SIDE,
            height: SIDE,
            data,
        })
    }

    fn text_layer(&self) -> Option<&TextLayer> {
        Some(&self.text)
    }

    fn content(&self) -> Option<Content> {
        Some(Content::Grid(Arc::clone(&self.table) as _))
    }

    fn sections(&self) -> Vec<InfoSection> {
        Vec::new()
    }

    fn status(&self) -> Vec<String> {
        vec![format!("part {}", self.current + 1)]
    }

    fn controls(&self) -> Vec<PreviewControl> {
        vec![
            PreviewControl::Choice {
                id: PART,
                label: Text("probe-part"),
                names: Arc::clone(&self.names),
                current: self.current,
            },
            PreviewControl::Button {
                id: FIRST,
                icon: Icon::Previous,
                label: "First",
                enabled: self.current > 0,
            },
        ]
    }

    fn set_control(&mut self, id: ControlId, value: ControlValue) -> Result<(), Error> {
        match (id, value) {
            (PART, ControlValue::Choice { index, cancel }) => self.read(index, &cancel),
            (FIRST, ControlValue::Pressed) => {
                self.show(0);
                Ok(())
            }
            _ => Err(Error::Unsupported("no such control")),
        }
    }
}
