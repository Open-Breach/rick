//! Curves and surfaces that are made of others without end.
//!
//! A curve may lie on a surface that is swept from a curve, and so on. The
//! reader follows this by calling itself. It counts how deep it is, but
//! from nothing again wherever a curve leads to a surface or back, and at
//! the exact curve of a `SURFACE_CURVE`. A curve that leads to itself
//! there, or a chain of thousands, would overflow its stack, which ends
//! the whole process. So what never comes to an end is taken out of the
//! file before the reader sees it. The faces on it are missing then, and
//! counted as any other that cannot be read.

use std::collections::HashMap;

use oxideav_step::StepFile;
use oxideav_step::schema::Entity;

/// How deep curves and surfaces may be nested; a real file has a handful.
const MAX_NESTING: usize = 64;

/// The attributes that lead from a curve or a surface to the one it is
/// made of.
const MADE_OF: [&str; 4] = ["curve_3d", "basis_surface", "basis_curve", "swept_curve"];

/// Takes the curves and surfaces out of `step` that are nested without end
/// or deeper than any real one.
pub fn cut(step: &mut StepFile) {
    let mut nested: HashMap<u64, Vec<u64>> = step
        .instances
        .values()
        .map(|inst| (inst.id, made_of(step, Entity { inst })))
        .filter(|(_, parts)| !parts.is_empty())
        .collect();
    settle(&mut nested);
    // A curve in space often names the same curve on its surfaces too, and
    // the surface may be swept from that very curve. It is whole without
    // them, so they go first.
    let on_surfaces: Vec<u64> = nested
        .keys()
        .copied()
        .filter(|id| Entity::get(step, *id).is_some_and(|entity| entity.is_a("PCURVE")))
        .collect();
    for id in &on_surfaces {
        nested.remove(id);
    }
    settle(&mut nested);
    let endless = on_surfaces.len() + nested.len();
    if endless > 0 {
        tracing::debug!(endless, "STEP curves and surfaces without end left out");
    }
    for id in on_surfaces.iter().chain(nested.keys()) {
        step.instances.remove(id);
    }
}

/// Takes out of `nested` what comes to an end within [`MAX_NESTING`]
/// levels: first what is made of nothing in it, then what was made of that
/// alone, and so on.
fn settle(nested: &mut HashMap<u64, Vec<u64>>) {
    let mut users: HashMap<u64, Vec<u64>> = HashMap::new();
    // How many of its parts are still in `nested`.
    let mut open: HashMap<u64, usize> = HashMap::new();
    for (id, parts) in &*nested {
        let parts = parts.iter().filter(|part| nested.contains_key(part));
        open.insert(*id, parts.clone().count());
        for part in parts {
            users.entry(*part).or_default().push(*id);
        }
    }
    let mut ends: Vec<u64> = open
        .iter()
        .filter(|(_, parts)| **parts == 0)
        .map(|(id, _)| *id)
        .collect();
    for _ in 0..MAX_NESTING {
        for id in std::mem::take(&mut ends) {
            nested.remove(&id);
            for user in users.remove(&id).unwrap_or_default() {
                if let Some(parts) = open.get_mut(&user) {
                    *parts -= 1;
                    if *parts == 0 {
                        ends.push(user);
                    }
                }
            }
        }
    }
}

/// The curves and surfaces the reader goes on to from `entity`.
fn made_of(step: &StepFile, entity: Entity<'_>) -> Vec<u64> {
    if !entity.is_a("CURVE") && !entity.is_a("SURFACE") {
        return Vec::new();
    }
    let references = |entity: Entity<'_>, list| {
        let values = entity.list(list).unwrap_or_default().iter();
        values
            .filter_map(oxideav_ifc::Value::as_reference)
            .collect::<Vec<u64>>()
    };
    let mut parts: Vec<u64> = MADE_OF
        .into_iter()
        .filter_map(|name| entity.reference(name))
        .collect();
    parts.extend(references(entity, "associated_geometry"));
    // The curve in the plane of a surface's parameters is an item of a
    // representation, and the curves of a composite one are in segments.
    let plane = entity.reference("reference_to_curve");
    if let Some(plane) = plane.and_then(|id| Entity::get(step, id)) {
        parts.extend(references(plane, "items"));
    }
    parts.extend(
        references(entity, "segments")
            .into_iter()
            .filter_map(|id| Entity::get(step, id)?.reference("parent_curve")),
    );
    parts
}
