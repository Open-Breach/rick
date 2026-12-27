//! Vorbis comments: the tags of FLAC, Ogg Vorbis, Opus and Theora.

use ext::{Text, t};

use super::le32;

/// The row a total number of tracks is added to.
const TRACK: Text = Text("preview-media-tag-track");

/// The key and value of one comment, if the text is one.
fn split(comment: &[u8]) -> Option<(String, String)> {
    let at = comment.iter().position(|&b| b == b'=')?;
    let key = std::str::from_utf8(&comment[..at]).ok()?;
    let value = String::from_utf8_lossy(&comment[at + 1..])
        .trim()
        .to_owned();
    (!value.is_empty()).then(|| (key.to_ascii_uppercase(), value))
}

/// Reads a comment header — the vendor, a count, then `KEY=value` items —
/// into tag rows. A key given several times, such as two artists, makes
/// one row. A header cut short gives the comments before the cut.
pub fn comments(body: &[u8], tags: &mut Vec<(Text, String)>) {
    /// The comment block at `at`: its length in 32 bits, then its bytes.
    fn item(body: &[u8], at: usize) -> Option<(&[u8], usize)> {
        let start = at + 4;
        let end = start.checked_add(usize::try_from(le32(body, at)?).ok()?)?;
        Some((body.get(start..end)?, end))
    }

    let Some((_vendor, at)) = item(body, 0) else {
        return;
    };
    let count = le32(body, at).unwrap_or(0);
    let mut at = at + 4;
    let mut total = None;
    for _ in 0..count {
        let Some((comment, end)) = item(body, at) else {
            break;
        };
        at = end;
        let Some((key, value)) = split(comment) else {
            continue;
        };
        let label = match key.as_str() {
            "TITLE" => Text("preview-media-tag-title"),
            "ARTIST" => Text("preview-media-tag-artist"),
            "ALBUM" => Text("preview-media-tag-album"),
            "ALBUMARTIST" => Text("preview-media-tag-album-artist"),
            "DATE" => Text("preview-media-tag-date"),
            "TRACKNUMBER" => TRACK,
            "GENRE" => Text("preview-media-tag-genre"),
            "COMPOSER" => Text("preview-media-tag-composer"),
            "COMMENT" => Text("preview-media-tag-comment"),
            "DESCRIPTION" => Text("preview-media-tag-description"),
            "COPYRIGHT" => Text("preview-media-tag-copyright"),
            "TRACKTOTAL" | "TOTALTRACKS" => {
                total = Some(value);
                continue;
            }
            _ => continue,
        };
        match tags.iter_mut().find(|(k, _)| *k == label) {
            Some((_, row)) => {
                row.push_str(", ");
                row.push_str(&value);
            }
            None => tags.push((label, value)),
        }
    }
    if let Some(total) = total
        && let Some((_, track)) = tags.iter_mut().find(|(k, _)| *k == TRACK)
    {
        *track = t!(
            "preview-media-tag-track-of",
            track = track.as_str(),
            total = total
        );
    }
}
