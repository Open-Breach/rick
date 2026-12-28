//! STEP files (ISO 10303-21, `.stp` and `.step`) through `oxideav-step`.
//!
//! STL, OBJ and 3MF hold triangles; STEP holds the exact surfaces of a
//! part, which the reader turns into triangles at a fineness that suits a
//! preview. [`parse`] places every part of an assembly, converts the file's
//! unit to millimetres and colours each face as the file says.
//!
//! The reader is young, and what it cannot do is counted rather than
//! hidden: a body or a face it leaves out (`census`), a face whose mesh is
//! nonsense (`check`) and a part whose place it cannot tell are missing
//! from the picture, and [`Faces::missing`] says how many faces that is.
//! When half of the faces are missing the model is refused. Curves and
//! surfaces nested without end are taken out before the reader follows them
//! (`nesting`), and the faces on them are missing.
//!
//! The reader follows the nesting of the file, so it runs on a thread of
//! its own with a large stack, and it cannot be stopped, so files take
//! turns (`turn`): one is read at a time, in the order they came. A file
//! nobody waits for any more ends its call at once and its reader's result
//! is dropped; one that takes longer than [`LIMIT`] is given up.

mod census;
mod check;
mod colours;
mod doc;
mod nesting;
#[cfg(test)]
mod tests;
mod turn;

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use ext::t;
use oxideav_step::schema::Entity;
use oxideav_step::{
    ApSchema, GeometryLimits, Occurrence, OccurrenceColour, ReadOptions, Rgba, Shape, StepFile,
    StepLimits, StepModel, Tolerance, Transform,
};
use types::CancelToken;

use crate::mesh::{self, Mesh};
use census::Census;
use turn::TURNS;

pub use doc::{RENDERED, Source, StepDoc, WINDOW};

/// Files above this are not read: the reader takes some nine times the
/// size of the file in memory.
pub const MAX_BYTES: usize = 64 * 1024 * 1024;
/// The most triangles a model may come to with every part in its place.
pub const MAX_TRIANGLES: usize = 8_000_000;
/// How long a file may take to read, for the ones that wait behind it.
pub const LIMIT: Duration = Duration::from_secs(30);
/// The most placed parts, so that an assembly of assemblies stays finite.
const MAX_PLACEMENTS: usize = 250_000;
/// The deepest assembly, which the reader does not go beyond either.
const MAX_DEPTH: usize = 256;
/// Files above this are meshed coarsely, for the time it takes.
const LARGE: usize = 4 * 1024 * 1024;
/// The stack of the thread the reader runs on.
const STACK: usize = 64 * 1024 * 1024;
/// How often a waiting file looks whether anybody still wants it.
const WAIT: Duration = Duration::from_millis(20);

/// The faces of a model, each counted as often as its part is placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Faces {
    /// All of them.
    pub total: usize,
    /// Those that are not in the picture.
    pub missing: usize,
}

/// What a STEP file gives.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    /// The triangles in millimetres, coloured by part and face.
    pub mesh: Mesh,
    /// How many faces the model has, and how many could not be drawn.
    pub faces: Faces,
    /// The schema, the parts, the author and the program, for the File
    /// info section.
    pub metadata: Vec<(String, String)>,
}

/// Why a STEP file is not drawn, in words for the pane.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StepError {
    /// The selection moved on before the reader was free.
    #[error("{}", t!("preview-3d-step-cancelled"))]
    Cancelled,
    /// The file breaks the syntax of an exchange file.
    #[error("{}", t!("preview-3d-step-damaged"))]
    Damaged,
    /// The header, which says what the file is, breaks its own rules.
    #[error("{}", t!("preview-3d-step-header"))]
    Header,
    /// Nothing in it has a surface.
    #[error("{}", t!("preview-3d-step-empty"))]
    Empty,
    /// Too many of the faces could not be read.
    #[error("{}", t!("preview-3d-step-broken", missing = *.missing, total = *.total))]
    Broken {
        /// The faces that could not be read.
        missing: usize,
        /// All of them.
        total: usize,
    },
    /// The file, or the model it describes, is over a limit.
    #[error("{}", t!("preview-3d-step-too-large"))]
    TooLarge,
    /// The reader is not done within [`LIMIT`].
    #[error("{}", t!("preview-3d-step-too-slow"))]
    TooSlow,
    /// Readers of files before this one never came to an end.
    #[error("{}", t!("preview-3d-step-busy"))]
    Busy,
    /// The reader failed on the file.
    #[error("{}", t!("preview-3d-step-failed"))]
    Failed,
}

/// Whether `sniff`, the first bytes of a file, opens a STEP exchange file.
#[must_use]
pub fn is_step(sniff: &[u8]) -> bool {
    sniff
        .strip_prefix(b"\xEF\xBB\xBF")
        .unwrap_or(sniff)
        .trim_ascii_start()
        .starts_with(b"ISO-10303-21")
}

/// Reads `bytes` when it is the file's turn, and returns early when
/// `cancel` fires or the reader takes longer than [`LIMIT`]; what the
/// reader then still gives is dropped.
///
/// # Errors
///
/// [`StepError`], whose text says why there is nothing to draw.
pub fn parse(bytes: Vec<u8>, cancel: &CancelToken) -> Result<Step, StepError> {
    parse_within(bytes, cancel, LIMIT)
}

fn parse_within(bytes: Vec<u8>, cancel: &CancelToken, limit: Duration) -> Result<Step, StepError> {
    if bytes.len() > MAX_BYTES {
        return Err(StepError::TooLarge);
    }
    let turn = TURNS.wait(cancel, limit)?;
    let id = turn.id();
    let given_up = CancelToken::new();
    let (give, answer) = channel();
    let reader = {
        let given_up = given_up.clone();
        move || {
            // Held to the reader's very end, a panic included.
            let _turn = turn;
            // Nobody may be waiting for the answer any more.
            let _ = give.send(read(&bytes, &given_up));
        }
    };
    if let Err(error) = std::thread::Builder::new()
        .name("rick-step".to_owned())
        .stack_size(STACK)
        .spawn(reader)
    {
        tracing::warn!(%error, "no thread for the STEP reader");
        return Err(StepError::Failed);
    }
    let started = Instant::now();
    loop {
        match answer.recv_timeout(WAIT.min(limit.saturating_sub(started.elapsed()))) {
            Ok(result) => return result,
            Err(RecvTimeoutError::Disconnected) => {
                tracing::warn!("the STEP reader panicked");
                return Err(StepError::Failed);
            }
            Err(RecvTimeoutError::Timeout) if cancel.is_cancelled() => {
                given_up.cancel();
                // It keeps its turn, but no longer than anybody else.
                TURNS.give_up(id, limit.saturating_sub(started.elapsed()));
                return Err(StepError::Cancelled);
            }
            Err(RecvTimeoutError::Timeout) if started.elapsed() >= limit => {
                tracing::warn!("the STEP reader takes too long");
                given_up.cancel();
                TURNS.give_up(id, Duration::ZERO);
                return Err(StepError::TooSlow);
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

/// How finely the surfaces are meshed: circles of twenty sides and more,
/// and coarser in a large file.
fn tolerance(size: usize) -> Tolerance {
    let (sides, relative) = if size > LARGE {
        (16.0, 0.005)
    } else {
        (20.0, 0.002)
    };
    Tolerance::default()
        .with_max_angle(std::f64::consts::TAU / sides)
        .with_relative(relative)
}

/// The words for an error of the reader, whose own go to the log.
fn explain(error: &oxideav_step::Error) -> StepError {
    tracing::debug!(%error, "STEP file not read");
    match error {
        oxideav_step::Error::Parse(oxideav_ifc::Error::Header(_)) => StepError::Header,
        oxideav_step::Error::Parse(_) => StepError::Damaged,
        oxideav_step::Error::LimitExceeded(_) => StepError::TooLarge,
        oxideav_step::Error::NoGeometry(_) => StepError::Empty,
        _ => StepError::Failed,
    }
}

/// The part of `bytes` that is an exchange file: what follows its end, a
/// signature or padding, is none of the reader's business.
fn exchange(bytes: &[u8]) -> &[u8] {
    const END: &[u8] = b"END-ISO-10303-21;";
    bytes
        .windows(END.len())
        .rposition(|window| window == END)
        .map_or(bytes, |at| &bytes[..at + END.len()])
}

/// Reads the file, checks the faces and places the parts, unless
/// `given_up` fires on the way.
fn read(bytes: &[u8], given_up: &CancelToken) -> Result<Step, StepError> {
    let limits = StepLimits::default().with_max_input_len(MAX_BYTES);
    let mut step = oxideav_ifc::parse_step_with_limits(exchange(bytes), &limits)
        .map_err(|e| explain(&e.into()))?;
    nesting::cut(&mut step);
    let census = Census::of(&step)?;
    let options = ReadOptions::default()
        .with_tolerance(tolerance(bytes.len()))
        .with_geometry_limits(GeometryLimits::default().with_max_triangles(MAX_TRIANGLES));
    let model = oxideav_step::model_from_file(&step, &options).map_err(|e| explain(&e))?;
    let notes = Notes::of(&model.warnings);
    if notes.over_limit {
        return Err(StepError::TooLarge);
    }

    let twice = twice(&step, &model, &census);
    let shapes: Vec<Vec<Drawn<'_>>> = model
        .parts
        .iter()
        .map(|part| {
            part.shapes
                .iter()
                .filter(|shape| !twice.contains(&shape.item))
                .map(|shape| Drawn::new(&step, shape, &census, &notes, model.length_unit_metres))
                .collect()
        })
        .collect();
    let (lost, mut loose) = census.lost(&model);

    let mut placer = Placer::new(&model, &census, &shapes, &lost, &notes, given_up);
    for root in &model.roots {
        placer.place(root, &Transform::IDENTITY, true)?;
    }
    let Placer {
        mesh,
        mut faces,
        parts,
        used,
        ..
    } = placer;
    // The reader leaves a product without anything to draw out of the model.
    loose += lost
        .iter()
        .enumerate()
        .filter(|(part, _)| !used.contains(part))
        .map(|(_, lost)| lost)
        .sum::<usize>();
    faces.missing += loose;
    faces.total += loose;
    if faces.missing * 2 >= faces.total && faces.missing > 0 {
        return Err(StepError::Broken {
            missing: faces.missing,
            total: faces.total,
        });
    }
    if mesh.triangles() == 0 {
        return Err(StepError::Empty);
    }
    Ok(Step {
        mesh,
        faces,
        metadata: metadata(&model, parts, used.len()),
    })
}

/// What the reader says of its own accord and only in words. Its version
/// is pinned, so the words are too, and the tests know them.
#[derive(Debug, Default)]
struct Notes {
    /// Faces drawn without one of their loops: a hole is filled, or the
    /// face is the hole.
    without_loop: HashSet<u64>,
    /// Occurrences whose place could not be read; they stand at the origin.
    misplaced: HashSet<u64>,
    /// The reader stopped at the limit of triangles.
    over_limit: bool,
}

impl Notes {
    fn of(warnings: &[String]) -> Self {
        let mut notes = Self::default();
        for warning in warnings {
            tracing::debug!(warning, "STEP");
            if let Some((face, _)) = warning
                .strip_prefix("face #")
                .and_then(|rest| rest.split_once(": loop #"))
            {
                notes.without_loop.extend(face.parse::<u64>());
            } else if let Some((usage, _)) = warning
                .strip_prefix("assembly usage #")
                .and_then(|rest| rest.split_once(": transformation not resolved"))
            {
                notes.misplaced.extend(usage.parse::<u64>());
            } else if warning.starts_with("triangle budget exhausted") {
                notes.over_limit = true;
            }
        }
        notes
    }
}

/// The tessellated bodies of `model` that stand for an exact one that is
/// drawn as well: AP242 files may hold a body in both forms.
fn twice(step: &StepFile, model: &StepModel, census: &Census<'_>) -> HashSet<u64> {
    let shapes = || model.parts.iter().flat_map(|part| &part.shapes);
    let mut drawn = HashSet::new();
    for shape in shapes() {
        drawn.insert(shape.item);
        drawn.extend(&shape.triangle_faces);
    }
    let drawn = census.with_shells(drawn);
    shapes()
        .filter(|shape| {
            let faces: HashSet<&u64> = shape.triangle_faces.iter().collect();
            std::iter::once(&shape.item)
                .chain(faces)
                .filter_map(|id| Entity::get(step, *id))
                .any(|entity| census::link(entity).any(|exact| drawn.contains(&exact)))
        })
        .map(|shape| shape.item)
        .collect()
}

/// A shape of a part and which of its faces are drawn.
struct Drawn<'a> {
    shape: &'a Shape,
    /// Faces whose mesh is nonsense.
    refused: HashSet<u64>,
    /// Its faces, drawn or not.
    faces: Faces,
    /// Its colour where nothing else is said.
    colour: Option<Rgba>,
    /// The colours of the shells of a body that has none of its own.
    shells: HashMap<u64, Rgba>,
}

impl<'a> Drawn<'a> {
    fn new(
        step: &StepFile,
        shape: &'a Shape,
        census: &Census<'_>,
        notes: &Notes,
        unit: f64,
    ) -> Self {
        let mut drawn: HashSet<u64> = shape.triangle_faces.iter().copied().collect();
        let mut refused = check::refused(step, shape, &census.units(shape.item), unit);
        refused.extend(drawn.intersection(&notes.without_loop));
        drawn.retain(|face| !refused.contains(face));
        // A tessellated body has no exact faces, and is known by those the
        // reader drew: it gives up on the whole body or on none of it.
        let of_shape = census.faces_of(shape.item);
        let missing = refused.len()
            + of_shape
                .iter()
                .filter(|face| !drawn.contains(face) && !refused.contains(face))
                .count();
        Self {
            shape,
            faces: Faces {
                total: drawn.len() + missing,
                missing,
            },
            refused,
            colour: if census.colours().corrected.contains(&shape.item) {
                census.colours().styles.colour_of.get(&shape.item).copied()
            } else {
                shape.colour
            },
            shells: shells(step, shape.item, census),
        }
    }
}

/// The colour of each face of `item` that its shell has a colour for, when
/// the body has none: the reader knows one colour for the whole body.
fn shells(step: &StepFile, item: u64, census: &Census<'_>) -> HashMap<u64, Rgba> {
    let colours = &census.colours().styles.colour_of;
    Entity::get(step, item)
        .filter(|_| !colours.contains_key(&item))
        .into_iter()
        .flat_map(census::below)
        .filter_map(|shell| Some((shell, *colours.get(&shell)?)))
        .flat_map(|(shell, colour)| {
            let faces = census.faces_of(shell);
            faces.into_iter().map(move |face| (face, colour))
        })
        .collect()
}

/// The colours of one occurrence.
#[derive(Debug, Default)]
struct Here {
    /// By the body or face they are for, in this place.
    items: HashMap<u64, Rgba>,
    /// Of the occurrence as such, when it is one body and nothing else.
    whole: Option<Rgba>,
    /// Of an assembly around it, by the body: for one that has none.
    around: HashMap<u64, Rgba>,
    /// The same for every body, of the nearest mapped item with a colour.
    otherwise: Option<Rgba>,
}

/// Puts every part where the assembly has it.
struct Placer<'a> {
    model: &'a StepModel,
    shapes: &'a [Vec<Drawn<'a>>],
    /// The faces of each part that the reader gave up on.
    lost: &'a [usize],
    notes: &'a Notes,
    given_up: &'a CancelToken,
    census: &'a Census<'a>,
    /// The colours that hold for one occurrence only, by every step of the
    /// path that names it.
    colours: HashMap<u64, Vec<&'a OccurrenceColour>>,
    /// From the model's unit to millimetres.
    scale: f64,
    mesh: Mesh,
    faces: Faces,
    /// The parts with a body, as often as they are placed.
    parts: usize,
    /// The same, each once.
    used: HashSet<usize>,
    placements: usize,
    /// The parts entered on the way down, against an assembly in itself.
    inside: Vec<usize>,
    /// The occurrences on the way down, by the two ids that can name one.
    path: Vec<[u64; 2]>,
}

impl<'a> Placer<'a> {
    fn new(
        model: &'a StepModel,
        census: &'a Census<'a>,
        shapes: &'a [Vec<Drawn<'a>>],
        lost: &'a [usize],
        notes: &'a Notes,
        given_up: &'a CancelToken,
    ) -> Self {
        let mut colours: HashMap<u64, Vec<&OccurrenceColour>> = HashMap::new();
        for colour in &model.occurrence_colours {
            for step in &colour.path {
                colours.entry(*step).or_default().push(colour);
            }
        }
        let scale = model.length_unit_metres * 1000.0;
        Self {
            model,
            shapes,
            lost,
            notes,
            given_up,
            census,
            colours,
            scale: if scale.is_finite() && scale > 0.0 {
                scale
            } else {
                1.0
            },
            mesh: Mesh::default(),
            faces: Faces::default(),
            parts: 0,
            used: HashSet::new(),
            placements: 0,
            inside: Vec::new(),
            path: Vec::new(),
        }
    }

    /// Adds the part of `occurrence`, and those inside it, `parent` being
    /// where the assembly around it stands. What is not to be `drawn`, as
    /// its place is not known, is counted as missing.
    fn place(
        &mut self,
        occurrence: &Occurrence,
        parent: &Transform,
        drawn: bool,
    ) -> Result<(), StepError> {
        if self.given_up.is_cancelled() {
            return Err(StepError::Cancelled);
        }
        if self.inside.contains(&occurrence.part) {
            return Ok(());
        }
        let Some(part) = self.model.parts.get(occurrence.part) else {
            return Ok(());
        };
        self.placements += 1;
        if self.placements > MAX_PLACEMENTS || self.inside.len() >= MAX_DEPTH {
            return Err(StepError::TooLarge);
        }
        let named = occurrence.placed_by.or(occurrence.id);
        if let Some(by) = named {
            self.path.push([by, occurrence.id.unwrap_or(by)]);
        }
        self.inside.push(occurrence.part);
        let transform = parent.compose(&occurrence.transform);
        let known = occurrence
            .id
            .is_none_or(|id| !self.notes.misplaced.contains(&id))
            || occurrence
                .placed_by
                .is_some_and(|relation| self.census.at_the_origin(relation));
        let drawn = drawn && known;

        let shapes = self
            .shapes
            .get(occurrence.part)
            .map_or(&[][..], Vec::as_slice);
        let lost = self.lost.get(occurrence.part).copied().unwrap_or(0);
        self.faces.total += lost;
        self.faces.missing += lost;
        if lost > 0 || !shapes.is_empty() {
            self.parts += 1;
            self.used.insert(occurrence.part);
        }
        if !shapes.is_empty() {
            let one = shapes.len() == 1 && part.children.is_empty();
            let here = self.colours_here(one);
            for shape in shapes {
                self.faces.total += shape.faces.total;
                if drawn {
                    self.faces.missing += shape.faces.missing;
                    self.add(shape, &transform, &here)?;
                } else {
                    self.faces.missing += shape.faces.total;
                }
            }
        }
        for child in &part.children {
            self.place(child, &transform, drawn)?;
        }

        self.inside.pop();
        if named.is_some() {
            self.path.pop();
        }
        Ok(())
    }

    /// The colours the file gives the occurrence on `path` alone, which is
    /// one body or not.
    fn colours_here(&self, one: bool) -> Here {
        let Some(last) = self.path.last() else {
            return Here::default();
        };
        // A colour may name the last steps alone, when it is given inside
        // an assembly that is itself placed somewhere; the one that names
        // the most of them holds.
        let mut colours: Vec<&OccurrenceColour> = last
            .iter()
            .filter_map(|id| self.colours.get(id))
            .flatten()
            .filter(|colour| {
                self.path
                    .len()
                    .checked_sub(colour.path.len())
                    .is_some_and(|from| {
                        self.path[from..]
                            .iter()
                            .all(|level| colour.path.iter().any(|id| level.contains(id)))
                    })
            })
            .copied()
            .collect();
        colours.sort_by_key(|colour| colour.path.len());
        let known = self.census.colours();
        let placed = |level: &[u64; 2]| {
            let named = level.iter().filter_map(|id| known.placed.get(id));
            named.flatten().copied().collect::<Vec<_>>()
        };
        let own = |level: &[u64; 2]| {
            let mut ids = level.iter();
            ids.find_map(|id| known.styles.colour_of.get(id).copied())
        };
        let mut items: HashMap<u64, Rgba> = placed(last).into_iter().collect();
        items.extend(colours.into_iter().map(|c| (c.item, c.colour)));
        Here {
            items,
            whole: own(last).filter(|_| one),
            // The nearest one comes last and stays.
            around: self.path.iter().flat_map(placed).collect(),
            otherwise: self.path.iter().rev().find_map(own),
        }
    }

    /// Adds the triangles of one shape at `transform`.
    fn add(
        &mut self,
        drawn: &Drawn<'_>,
        transform: &Transform,
        here: &Here,
    ) -> Result<(), StepError> {
        let shape = drawn.shape;
        if self.mesh.triangles() + shape.mesh.triangles.len() > MAX_TRIANGLES {
            return Err(StepError::TooLarge);
        }
        let of_body = here.items.get(&shape.item).copied().or(here.whole);
        let otherwise = drawn
            .colour
            .or_else(|| here.around.get(&shape.item).copied())
            .or(here.otherwise);
        let of_faces = &self.census.colours().styles.colour_of;
        let colour_of = |face: Option<u64>| {
            face.and_then(|face| {
                let named = here.items.get(&face).or_else(|| of_faces.get(&face));
                named.or_else(|| drawn.shells.get(&face)).copied()
            })
            .or(of_body)
            .or(otherwise)
            .map_or(mesh::NEUTRAL, opaque)
        };
        // The triangles of a face follow each other.
        let mut last = (None, mesh::pack(colour_of(None)));
        let mut far = HashSet::new();
        for (index, triangle) in shape.mesh.triangles.iter().enumerate() {
            let face = shape.triangle_faces.get(index).copied();
            if face.is_some_and(|face| drawn.refused.contains(&face)) {
                continue;
            }
            let corners = triangle.map(|vertex| {
                usize::try_from(vertex)
                    .ok()
                    .and_then(|vertex| shape.mesh.positions.get(vertex))
                    // Millimetres in single precision, as the GPU has them.
                    .map(|p| {
                        #[allow(clippy::cast_possible_truncation)]
                        transform.apply(*p).map(|v| (v * self.scale) as f32)
                    })
                    .filter(|p| p.iter().all(|v| v.is_finite()))
            });
            let [Some(a), Some(b), Some(c)] = corners else {
                far.extend(face);
                continue;
            };
            if last.0 != face {
                last = (face, mesh::pack(colour_of(face)));
            }
            self.mesh.push([a, b, c], last.1);
        }
        // Coordinates beyond single precision are damage, not a place.
        self.faces.missing += far.len();
        Ok(())
    }
}

/// A colour of the file as bytes; the renderer has no transparency.
fn opaque(colour: Rgba) -> [u8; 4] {
    // Clamped into a byte before the cast.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    [byte(colour[0]), byte(colour[1]), byte(colour[2]), 0xFF]
}

/// The File info rows a STEP file adds.
fn metadata(model: &StepModel, parts: usize, different: usize) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let mut row = |label: String, value: String| {
        let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
        if !value.is_empty() {
            rows.push((label, value));
        }
    };
    row(
        t!("preview-3d-step-schema"),
        match &model.schema {
            // The second edition of AP203 is still AP203, and the first
            // conformance class of AP214 has a name of its own.
            ApSchema::Ap203e2 => "AP203".to_owned(),
            ApSchema::Other(name) if name.starts_with("AUTOMOTIVE_DESIGN") => "AP214".to_owned(),
            schema => schema.label().to_owned(),
        },
    );
    row(
        t!("preview-3d-step-parts"),
        if parts == different {
            crate::count(parts)
        } else {
            t!(
                "preview-3d-step-different-parts",
                parts = crate::count(parts),
                different = crate::count(different)
            )
        },
    );
    let name = &model.header.file_name;
    let authors: Vec<&str> = name
        .author
        .iter()
        .map(|author| author.trim())
        .filter(|author| !author.is_empty())
        .collect();
    row(t!("preview-3d-step-author"), authors.join(", "));
    row(
        t!("preview-3d-step-program"),
        if name.originating_system.trim().is_empty() {
            name.preprocessor_version.clone()
        } else {
            name.originating_system.clone()
        },
    );
    rows
}
