//! STEP files (ISO 10303-21, `.stp` and `.step`) through `oxideav-step`.
//!
//! STL, OBJ and 3MF hold triangles; STEP holds the exact surfaces of a
//! part, which the reader turns into triangles at a fineness that suits a
//! preview. [`parse`] places every part of an assembly, converts the file's
//! unit to millimetres and colours each face as the file says.
//!
//! The reader is young, and what it cannot do is counted rather than
//! hidden: a face it leaves out, and a face whose mesh is nonsense
//! ([`check`]), are missing from the picture and [`Faces::missing`] says
//! how many. When half of the faces are missing the model is refused.
//!
//! The reader runs on a thread of its own with a large stack, since it
//! follows the nesting of the file, and one at a time ([`parse`]): it
//! cannot be stopped, so a second file waits for it, or gives up when the
//! selection moves on.

mod check;
mod doc;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, PoisonError, TryLockError};
use std::time::Duration;

use oxideav_step::schema::Entity;
use oxideav_step::style::Styles;
use oxideav_step::units::context_units;
use oxideav_step::{
    ApSchema, GeometryLimits, Occurrence, OccurrenceColour, ReadOptions, Rgba, Shape, StepFile,
    StepLimits, StepModel, Tolerance, Transform,
};
use types::CancelToken;

use crate::mesh::{self, Mesh};

pub use doc::{RENDERED, Source, StepDoc, WINDOW};

/// Files above this are not read: the reader takes some nine times the
/// size of the file in memory.
pub const MAX_BYTES: usize = 64 * 1024 * 1024;
/// The most triangles a model may come to with every part in its place.
pub const MAX_TRIANGLES: usize = 8_000_000;
/// The most placed parts, so that an assembly of assemblies stays finite.
const MAX_PLACEMENTS: usize = 250_000;
/// Files above this are meshed coarsely, for the time it takes.
const LARGE: usize = 4 * 1024 * 1024;
/// The stack of the thread the reader runs on.
const STACK: usize = 64 * 1024 * 1024;
/// How often a waiting file looks whether the reader is free.
const WAIT: Duration = Duration::from_millis(20);

/// Held while the reader runs.
static READER: Mutex<()> = Mutex::new(());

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
    #[error("cancelled")]
    Cancelled,
    /// The file breaks the syntax of an exchange file.
    #[error("the file is damaged or cut short")]
    Damaged,
    /// Nothing in it has a surface.
    #[error("the file has no surfaces to draw")]
    Empty,
    /// Too many of the faces could not be read.
    #[error("{missing} of {total} faces could not be read")]
    Broken {
        /// The faces that could not be read.
        missing: usize,
        /// All of them.
        total: usize,
    },
    /// The file, or the model it describes, is over a limit.
    #[error("the model is too large for a preview")]
    TooLarge,
    /// The reader failed on the file.
    #[error("the file could not be read")]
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

/// Reads `bytes`, one file at a time: a second call waits until the first
/// is done or `cancel` fires. The reader itself cannot be stopped; what it
/// gives for a cancelled file is dropped.
///
/// # Errors
///
/// [`StepError`], whose text says why there is nothing to draw.
pub fn parse(bytes: &[u8], cancel: &CancelToken) -> Result<Step, StepError> {
    if bytes.len() > MAX_BYTES {
        return Err(StepError::TooLarge);
    }
    let _reading = loop {
        if cancel.is_cancelled() {
            return Err(StepError::Cancelled);
        }
        match READER.try_lock() {
            Ok(guard) => break guard,
            Err(TryLockError::Poisoned(poisoned)) => break PoisonError::into_inner(poisoned),
            Err(TryLockError::WouldBlock) => std::thread::sleep(WAIT),
        }
    };
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("rick-step".to_owned())
            .stack_size(STACK)
            .spawn_scoped(scope, || read(bytes))
            .map_err(|error| {
                tracing::warn!(%error, "no thread for the STEP reader");
                StepError::Failed
            })?
            .join()
            .unwrap_or_else(|_| {
                tracing::warn!("the STEP reader panicked");
                Err(StepError::Failed)
            })
    })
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
        oxideav_step::Error::Parse(_) => StepError::Damaged,
        oxideav_step::Error::LimitExceeded(_) => StepError::TooLarge,
        oxideav_step::Error::NoGeometry(_) => StepError::Empty,
        _ => StepError::Failed,
    }
}

/// Reads the file, checks the faces and places the parts.
fn read(bytes: &[u8]) -> Result<Step, StepError> {
    let limits = StepLimits::default().with_max_input_len(MAX_BYTES);
    let step =
        oxideav_ifc::parse_step_with_limits(bytes, &limits).map_err(|e| explain(&e.into()))?;
    let options = ReadOptions::default()
        .with_tolerance(tolerance(bytes.len()))
        .with_geometry_limits(GeometryLimits::default().with_max_triangles(MAX_TRIANGLES));
    let model = oxideav_step::model_from_file(&step, &options).map_err(|e| explain(&e))?;
    for warning in &model.warnings {
        tracing::debug!(warning, "STEP");
    }

    let census = Census::of(&step);
    let mut seen = HashSet::new();
    let shapes: Vec<Vec<Drawn<'_>>> = model
        .parts
        .iter()
        .map(|part| {
            part.shapes
                .iter()
                .map(|shape| Drawn::new(&step, shape, &census, model.length_unit_metres, &mut seen))
                .collect()
        })
        .collect();

    let mut placer = Placer::new(&model, &shapes);
    for root in &model.roots {
        placer.place(root, &Transform::IDENTITY)?;
    }
    let Placer {
        mesh,
        mut faces,
        parts,
        used,
        ..
    } = placer;
    // What belongs to no shape that was drawn: a body the reader gave up on.
    let lost = census.faces.iter().filter(|f| !seen.contains(*f)).count();
    faces.missing += lost;
    faces.total += lost;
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

/// What the file holds, gathered once: its faces, less those it hides, and
/// the context that gives each body its unit.
struct Census {
    /// The faces to draw.
    faces: HashSet<u64>,
    /// The representation context of each item of a representation.
    contexts: HashMap<u64, u64>,
}

impl Census {
    fn of(step: &StepFile) -> Self {
        let mut faces = HashSet::new();
        let mut contexts = HashMap::new();
        for inst in step.instances.values() {
            let entity = Entity { inst };
            // An oriented face is another one seen from its other side.
            if entity.is_a("FACE") && !entity.is_a("ORIENTED_FACE") {
                faces.insert(inst.id);
            } else if entity.is_a("REPRESENTATION")
                && let Some(context) = entity.reference("context_of_items")
            {
                for item in entity.list("items").unwrap_or_default() {
                    if let Some(item) = item.as_reference() {
                        contexts.insert(item, context);
                    }
                }
            }
        }
        for hidden in faces_under(step, Styles::collect(step).hidden, &faces) {
            faces.remove(&hidden);
        }
        Self { faces, contexts }
    }
}

/// Those of `faces` that are among `roots` or anywhere below them.
fn faces_under(
    step: &StepFile,
    roots: impl IntoIterator<Item = u64>,
    faces: &HashSet<u64>,
) -> Vec<u64> {
    let mut found = Vec::new();
    let mut stack: Vec<u64> = roots.into_iter().collect();
    let mut visited: HashSet<u64> = stack.iter().copied().collect();
    while let Some(id) = stack.pop() {
        if faces.contains(&id) {
            // What a face refers to is its geometry, never another face.
            found.push(id);
            continue;
        }
        stack.extend(
            step.references_of(id)
                .into_iter()
                .filter(|next| visited.insert(*next)),
        );
    }
    found
}

/// A shape of a part and which of its faces are drawn.
struct Drawn<'a> {
    shape: &'a Shape,
    /// Faces whose mesh is nonsense.
    refused: HashSet<u64>,
    /// Its faces, drawn or not.
    faces: Faces,
}

impl<'a> Drawn<'a> {
    fn new(
        step: &StepFile,
        shape: &'a Shape,
        census: &Census,
        unit: f64,
        seen: &mut HashSet<u64>,
    ) -> Self {
        let units = census
            .contexts
            .get(&shape.item)
            .map(|context| context_units(step, *context))
            .unwrap_or_default();
        let refused = check::refused(step, shape, &units, unit);
        let mut drawn: HashSet<u64> = shape.triangle_faces.iter().copied().collect();
        drawn.retain(|face| !refused.contains(face));
        let of_shape = faces_under(step, [shape.item], &census.faces);
        // The faces of a tessellated body are no `FACE`s, so they are
        // known from its triangles alone.
        let missing = refused.len()
            + of_shape
                .iter()
                .filter(|face| !drawn.contains(face) && !refused.contains(face))
                .count();
        seen.extend(of_shape);
        Self {
            shape,
            faces: Faces {
                total: drawn.len() + missing,
                missing,
            },
            refused,
        }
    }
}

/// Puts every part where the assembly has it.
struct Placer<'a> {
    model: &'a StepModel,
    shapes: &'a [Vec<Drawn<'a>>],
    /// The colours that hold for one occurrence only, by every step of the
    /// path that names it.
    colours: HashMap<u64, Vec<&'a OccurrenceColour>>,
    /// From the model's unit to millimetres.
    scale: f64,
    mesh: Mesh,
    faces: Faces,
    /// The parts with a shape, as often as they are placed.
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
    fn new(model: &'a StepModel, shapes: &'a [Vec<Drawn<'a>>]) -> Self {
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
    /// where the assembly around it stands.
    fn place(&mut self, occurrence: &Occurrence, parent: &Transform) -> Result<(), StepError> {
        if self.inside.contains(&occurrence.part) {
            return Ok(());
        }
        let Some(part) = self.model.parts.get(occurrence.part) else {
            return Ok(());
        };
        self.placements += 1;
        if self.placements > MAX_PLACEMENTS {
            return Err(StepError::TooLarge);
        }
        let named = occurrence.placed_by.or(occurrence.id);
        if let Some(by) = named {
            self.path.push([by, occurrence.id.unwrap_or(by)]);
        }
        self.inside.push(occurrence.part);
        let transform = parent.compose(&occurrence.transform);

        let shapes = self
            .shapes
            .get(occurrence.part)
            .map_or(&[][..], Vec::as_slice);
        if !shapes.is_empty() {
            self.parts += 1;
            self.used.insert(occurrence.part);
            let here = self.colours_here();
            for drawn in shapes {
                self.add(drawn, &transform, &here)?;
            }
        }
        for child in &part.children {
            self.place(child, &transform)?;
        }

        self.inside.pop();
        if named.is_some() {
            self.path.pop();
        }
        Ok(())
    }

    /// The colours the file gives the occurrence on `path` alone, by the
    /// body or face they are for.
    fn colours_here(&self) -> HashMap<u64, Rgba> {
        let Some(last) = self.path.last() else {
            return HashMap::new();
        };
        last.iter()
            .filter_map(|id| self.colours.get(id))
            .flatten()
            .filter(|colour| {
                colour.path.len() == self.path.len()
                    && self
                        .path
                        .iter()
                        .all(|level| colour.path.iter().any(|id| level.contains(id)))
            })
            .map(|colour| (colour.item, colour.colour))
            .collect()
    }

    /// Adds the triangles of one shape at `transform`.
    fn add(
        &mut self,
        drawn: &Drawn<'_>,
        transform: &Transform,
        here: &HashMap<u64, Rgba>,
    ) -> Result<(), StepError> {
        let shape = drawn.shape;
        self.faces.total += drawn.faces.total;
        self.faces.missing += drawn.faces.missing;
        if self.mesh.triangles() + shape.mesh.triangles.len() > MAX_TRIANGLES {
            return Err(StepError::TooLarge);
        }
        let whole = here.get(&shape.item).copied();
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
                continue;
            };
            let colour = face
                .and_then(|face| here.get(&face).copied())
                .or(whole)
                .or_else(|| shape.triangle_colours.get(index).copied().flatten())
                .or(shape.colour);
            self.mesh
                .push([a, b, c], mesh::pack(colour.map_or(mesh::NEUTRAL, opaque)));
        }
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
    let mut row = |key: &str, value: String| {
        let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
        if !value.is_empty() {
            rows.push((key.to_owned(), value));
        }
    };
    row(
        "Schema",
        match &model.schema {
            // The second edition of AP203 is still AP203, and the first
            // conformance class of AP214 has a name of its own.
            ApSchema::Ap203e2 => "AP203".to_owned(),
            ApSchema::Other(name) if name.starts_with("AUTOMOTIVE_DESIGN") => "AP214".to_owned(),
            schema => schema.label().to_owned(),
        },
    );
    row(
        "Parts",
        if parts == different {
            crate::count(parts)
        } else {
            format!(
                "{}, {} different",
                crate::count(parts),
                crate::count(different)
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
    row("Author", authors.join(", "));
    row(
        "Program",
        if name.originating_system.trim().is_empty() {
            name.preprocessor_version.clone()
        } else {
            name.originating_system.clone()
        },
    );
    rows
}
