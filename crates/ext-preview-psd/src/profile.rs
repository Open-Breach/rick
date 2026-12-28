//! Whether the colours of a file look right without its colour profile, which
//! is not applied: whether the profile says what is assumed without one.

/// A colour of 8 bits may be off by about this much.
const CLOSE: f32 = 4.0 / 255.0;

/// The red, green and blue of sRGB as profiles have them, for the white D50.
const PRIMARIES: [([u8; 4], [f32; 3]); 3] = [
    (*b"rXYZ", [0.4361, 0.2225, 0.0139]),
    (*b"gXYZ", [0.3851, 0.7169, 0.0971]),
    (*b"bXYZ", [0.1431, 0.0606, 0.7141]),
];

/// Whether an ICC profile is that of sRGB, or for `grey` one with the steps
/// of sRGB between black and white; where `linear`, the steps are amounts of
/// light. One that cannot be read is not.
pub(crate) fn is_usual(profile: &[u8], grey: bool, linear: bool) -> bool {
    let curves: &[[u8; 4]] = if grey {
        &[*b"kTRC"]
    } else {
        &[*b"rTRC", *b"gTRC", *b"bTRC"]
    };
    let steps = curves.iter().all(|name| {
        [0.25, 0.5, 0.75].into_iter().all(|value| {
            let light = tag(profile, *name).and_then(|curve| light(curve, value));
            light.is_some_and(|light| {
                let shown = if linear { light } else { encoded(light) };
                (shown - value).abs() < CLOSE
            })
        })
    });
    let colours = grey
        || PRIMARIES.iter().all(|(name, expected)| {
            tag(profile, *name).is_some_and(|xyz| {
                (0..3).all(|at| {
                    fixed(xyz, 8 + at * 4).is_some_and(|v| (v - expected[at]).abs() < 0.01)
                })
            })
        });
    steps && colours
}

/// The data of a tag. The list of them comes after 128 bytes of header: how
/// many there are, and of each the name, the place and the length.
fn tag(profile: &[u8], name: [u8; 4]) -> Option<&[u8]> {
    let count = number(profile, 128)?;
    let list = profile.get(132..)?.as_chunks::<12>().0;
    let entry = list
        .iter()
        .take(count)
        .find(|entry| entry.starts_with(&name))?;
    let from = number(entry, 4)?;
    profile.get(from..from.checked_add(number(entry, 8)?)?)
}

/// The amount of light a curve gives a value, both 0 to 1.
#[allow(clippy::many_single_char_names)] // the names the formula has
fn light(curve: &[u8], value: f32) -> Option<f32> {
    if curve.starts_with(b"curv") {
        let short = |at: usize| {
            let bytes = curve.get(12 + at * 2..)?.first_chunk()?;
            Some(f32::from(u16::from_be_bytes(*bytes)))
        };
        return match number(curve, 8)? {
            0 => Some(value),
            1 => Some(value.powf(short(0)? / 256.0)),
            // As many values as fit the data, evenly from black to white.
            count => {
                #[allow(clippy::cast_precision_loss)]
                let at = value * (count - 1) as f32;
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let below = at as usize;
                let (low, high) = (short(below)?, short(below + 1)?);
                Some((low + (high - low) * at.fract()) / f32::from(u16::MAX))
            }
        };
    }
    if !curve.starts_with(b"para") {
        return None;
    }
    // A formula with one to seven numbers: `(a * value + b) ^ g + e`, and
    // `c * value + f` below `d`.
    let of = |at: usize| fixed(curve, 12 + at * 4);
    let g = of(0)?;
    let [a, b, c, d, e, f] = match curve.get(8..10)? {
        [0, 0] => [1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        [0, 1] => [of(1)?, of(2)?, 0.0, -of(2)? / of(1)?, 0.0, 0.0],
        [0, 2] => [of(1)?, of(2)?, 0.0, -of(2)? / of(1)?, of(3)?, of(3)?],
        [0, 3] => [of(1)?, of(2)?, of(3)?, of(4)?, 0.0, 0.0],
        [0, 4] => [of(1)?, of(2)?, of(3)?, of(4)?, of(5)?, of(6)?],
        _ => return None,
    };
    Some(if value >= d {
        (a * value + b).powf(g) + e
    } else {
        c * value + f
    })
}

/// The step of sRGB for an amount of light, both 0 to 1.
pub(crate) fn encoded(light: f32) -> f32 {
    if light <= 0.003_130_8 {
        light * 12.92
    } else {
        1.055 * light.powf(1.0 / 2.4) - 0.055
    }
}

fn number(bytes: &[u8], at: usize) -> Option<usize> {
    let bytes = bytes.get(at..)?.first_chunk()?;
    usize::try_from(u32::from_be_bytes(*bytes)).ok()
}

/// A number with 16 bits before and after the point.
fn fixed(bytes: &[u8], at: usize) -> Option<f32> {
    let bytes = bytes.get(at..)?.first_chunk()?;
    #[allow(clippy::cast_precision_loss)]
    let value = i32::from_be_bytes(*bytes) as f32;
    Some(value / 65536.0)
}
