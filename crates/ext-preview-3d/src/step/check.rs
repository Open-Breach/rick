//! Whether the mesh of a face can be right.
//!
//! The reader now and then trims a face to the wrong side of its outline
//! or folds it over itself, and says nothing. Two things give that away,
//! both told from a comparison with `OpenCASCADE` over 13,000 faces, and
//! each is asked only of the surfaces it was seen on, as on others the same
//! may be right:
//!
//! - **A slice of a ring reaches far beyond its outline.** The thread of a
//!   screw became the whole ring it is a slice of. That was on rings that
//!   cross themselves, thicker than they are wide; only those are asked, as
//!   an ordinary one with a small hole reaches far beyond that hole.
//! - **A free-form face has far more area than room.** Folded ones came to
//!   more than three times the square of their diagonal. A strip that is
//!   rolled up or pleated does too, but no more than the net of its control
//!   points has.

use std::collections::{HashMap, HashSet};

use oxideav_step::geom::Geo;
use oxideav_step::schema::Entity;
use oxideav_step::units::ContextUnits;
use oxideav_step::{GeometryLimits, Shape, StepFile};

/// The most a face may reach beyond the box of its outline, in diagonals
/// of that box.
const REACH: f64 = 1.0;
/// The most area a face may have, in squares of its diagonal.
const FOLDS: f64 = 3.0;
/// The most area a folded face may have, in areas of the net of its control
/// points, before it is told from one that is rolled up or pleated.
const SLACK: f64 = 1.5;
/// The points an edge is followed by.
const SAMPLES: u32 = 16;

/// A box around points, and the area of the triangles in it.
#[derive(Debug, Clone, Copy)]
struct Extent {
    min: [f64; 3],
    max: [f64; 3],
    area: f64,
}

impl Extent {
    const EMPTY: Self = Self {
        min: [f64::INFINITY; 3],
        max: [f64::NEG_INFINITY; 3],
        area: 0.0,
    };

    fn include(&mut self, p: [f64; 3]) {
        for (axis, value) in p.iter().enumerate() {
            self.min[axis] = self.min[axis].min(*value);
            self.max[axis] = self.max[axis].max(*value);
        }
    }

    /// The square of the diagonal; nothing for an empty box.
    fn diagonal_squared(&self) -> f64 {
        (0..3)
            .map(|axis| (self.max[axis] - self.min[axis]).max(0.0).powi(2))
            .sum()
    }

    /// How far this box reaches out of `other`.
    fn beyond(&self, other: &Self) -> f64 {
        (0..3)
            .map(|axis| (other.min[axis] - self.min[axis]).max(self.max[axis] - other.max[axis]))
            .fold(0.0, f64::max)
    }
}

/// The faces of `shape` whose mesh is nonsense. The mesh is in `unit`
/// metres, the file's own numbers in `units`.
pub fn refused(step: &StepFile, shape: &Shape, units: &ContextUnits, unit: f64) -> HashSet<u64> {
    let scale = units.length_metres / unit;
    // The outline alone is followed, so the tolerances play no part.
    let mut geo = Geo::new(step, units, 1.0, 1.0, GeometryLimits::default());
    extents(shape)
        .into_iter()
        .filter(|(face, extent)| {
            // Not a face for the triangles of a tessellated body, which are
            // the file's own.
            let Some((face, surface)) = Entity::get(step, *face).and_then(|face| {
                let surface = Entity::get(step, face.reference("face_geometry")?)?;
                Some((face, surface))
            }) else {
                return false;
            };
            if surface.is_a("B_SPLINE_SURFACE") {
                let room = extent.diagonal_squared();
                let folded = extent.area > FOLDS * room
                    && room > 0.0
                    && net(&geo, surface)
                        .is_none_or(|net| extent.area > SLACK * net * scale * scale);
                if folded {
                    tracing::debug!(face = face.inst.id, area = extent.area, room, "STEP fold");
                }
                return folded;
            }
            let radius = |name| surface.number(name);
            if !surface.is_a("TOROIDAL_SURFACE") || radius("minor_radius") < radius("major_radius")
            {
                return false;
            }
            let Some(outline) = outline(&mut geo, step, face, scale) else {
                return false;
            };
            let reach = extent.beyond(&outline);
            let far = reach > REACH * outline.diagonal_squared().sqrt();
            if far {
                tracing::debug!(face = face.inst.id, reach, "STEP face beyond its outline");
            }
            far
        })
        .map(|(face, _)| face)
        .collect()
}

/// The area of the net of control points that `surface` hangs from, which
/// the surface itself hardly exceeds.
fn net(geo: &Geo<'_>, surface: Entity<'_>) -> Option<f64> {
    let rows: Vec<Vec<[f64; 3]>> = surface
        .list("control_points_list")?
        .iter()
        .map(|row| {
            let row = row.as_list()?.iter();
            row.map(|point| geo.point(point.as_reference()?).ok())
                .collect()
        })
        .collect::<Option<_>>()?;
    let quads = rows.windows(2).flat_map(|pair| {
        let ends = pair[0].windows(2).zip(pair[1].windows(2));
        ends.map(|(a, b)| area([a[0], a[1], b[1]]) + area([a[0], b[1], b[0]]))
    });
    Some(quads.sum())
}

/// The box and the area of each face in the mesh.
fn extents(shape: &Shape) -> HashMap<u64, Extent> {
    let mut extents: HashMap<u64, Extent> = HashMap::new();
    for (triangle, face) in shape.mesh.triangles.iter().zip(&shape.triangle_faces) {
        let extent = extents.entry(*face).or_insert(Extent::EMPTY);
        let corners = triangle.map(|vertex| {
            usize::try_from(vertex)
                .ok()
                .and_then(|vertex| shape.mesh.positions.get(vertex))
                .copied()
        });
        let [Some(a), Some(b), Some(c)] = corners else {
            continue;
        };
        let corners = [a, b, c];
        for p in corners {
            extent.include(p);
        }
        extent.area += area(corners);
    }
    extents
}

/// The area of a triangle.
fn area([from, one, other]: [[f64; 3]; 3]) -> f64 {
    let [u, v] = [one, other].map(|p| [p[0] - from[0], p[1] - from[1], p[2] - from[2]]);
    let cross = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    cross.iter().map(|x| x * x).sum::<f64>().sqrt() / 2.0
}

/// The box around the edges of `face`; `None` where it says nothing: the
/// face has more than one outline or none, or an edge cannot be followed.
fn outline(geo: &mut Geo<'_>, step: &StepFile, face: Entity<'_>, scale: f64) -> Option<Extent> {
    let [bound] = face.list("bounds")? else {
        return None;
    };
    let bound = Entity::get(step, bound.as_reference()?)?;
    let edges = Entity::get(step, bound.reference("bound")?)?;
    let mut extent = Extent::EMPTY;
    for edge in edges.list("edge_list")? {
        let edge = Entity::get(step, edge.as_reference()?)?;
        for p in follow(geo, step, edge)? {
            extent.include(p.map(|v| v * scale));
        }
    }
    (extent.diagonal_squared() > 0.0).then_some(extent)
}

/// Points along an edge, its ends included; `None` where the reader cannot
/// follow it.
fn follow(geo: &mut Geo<'_>, step: &StepFile, edge: Entity<'_>) -> Option<Vec<[f64; 3]>> {
    let edge = match edge.reference("edge_element") {
        Some(element) => Entity::get(step, element)?,
        None => edge,
    };
    let end = |name| {
        let vertex = Entity::get(step, edge.reference(name)?)?;
        geo.point(vertex.reference("vertex_geometry")?).ok()
    };
    let (mut from, mut to) = (end("edge_start")?, end("edge_end")?);
    let curve = geo.curve(edge.reference("edge_geometry")?).ok()?;
    let closed = edge.reference("edge_start") == edge.reference("edge_end");
    if edge.logical("same_sense") == Some(false) {
        std::mem::swap(&mut from, &mut to);
    }
    let mut first = curve.param_of(from);
    let mut last = curve.param_of(to);
    match (curve.period(), curve.domain()) {
        (Some(period), _) if closed => last = first + period,
        (Some(period), _) if last <= first => last += period,
        (None, Some(domain)) if closed => (first, last) = domain,
        _ => {}
    }
    Some(
        (0..=SAMPLES)
            .map(|i| curve.eval(first + (last - first) * f64::from(i) / f64::from(SAMPLES)))
            .chain([from, to])
            .collect(),
    )
}
