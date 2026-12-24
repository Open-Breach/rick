//! Looking for a text in the bytes of a file: read in pieces, whatever the
//! case, and not at all in a binary one.

use std::io::{self, Read};

use types::CancelToken;

/// Files larger than this are not looked into: they are images, films and
/// databases, and a text of that size takes seconds to read.
pub const MAX_SIZE: u64 = 32 * 1024 * 1024;

/// A file with a zero byte in its first bytes, this many, is binary.
const SNIFF: usize = 8 * 1024;
/// Read at a time; the token is looked at between two pieces.
const PIECE: usize = 64 * 1024;

/// A text to find, prepared: for every character the ways its bytes may
/// read, as it is, in lower and in upper case.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Needle {
    chars: Vec<Vec<Vec<u8>>>,
    /// The most bytes a match takes.
    longest: usize,
}

impl Needle {
    /// Prepares `text`.
    #[must_use]
    pub fn new(text: &str) -> Self {
        let chars: Vec<Vec<Vec<u8>>> = text
            .chars()
            .map(|c| {
                let mut ways = vec![
                    c.to_string().into_bytes(),
                    c.to_lowercase().to_string().into_bytes(),
                    c.to_uppercase().to_string().into_bytes(),
                ];
                ways.sort();
                ways.dedup();
                ways
            })
            .collect();
        let longest = chars
            .iter()
            .map(|ways| ways.iter().map(Vec::len).max().unwrap_or(0))
            .sum();
        Self { chars, longest }
    }

    /// Whether `hay` begins with the text.
    fn begins(&self, mut hay: &[u8]) -> bool {
        self.chars.iter().all(|ways| {
            ways.iter()
                .find_map(|way| hay.strip_prefix(way.as_slice()))
                .map(|rest| hay = rest)
                .is_some()
        })
    }

    /// Whether the text is anywhere in `hay`.
    fn is_in(&self, hay: &[u8]) -> bool {
        let Some(first) = self.chars.first() else {
            return false;
        };
        let mut starts = [false; 256];
        for way in first {
            if let Some(byte) = way.first() {
                starts[usize::from(*byte)] = true;
            }
        }
        hay.iter()
            .enumerate()
            .any(|(at, byte)| starts[usize::from(*byte)] && self.begins(&hay[at..]))
    }

    /// Whether the text is in what `reader` gives: `false` for a binary
    /// file, for nothing past [`MAX_SIZE`], and once `cancel` fires.
    ///
    /// # Errors
    ///
    /// The I/O error from reading.
    pub fn is_in_file(&self, reader: impl Read, cancel: &CancelToken) -> io::Result<bool> {
        let mut reader = reader.take(MAX_SIZE);
        let mut hay = Vec::with_capacity(PIECE + self.longest);
        let mut sniffed = false;
        while !cancel.is_cancelled() {
            let read = reader.by_ref().take(PIECE as u64).read_to_end(&mut hay)?;
            if read == 0 {
                break;
            }
            if !sniffed && hay[..hay.len().min(SNIFF)].contains(&0) {
                return Ok(false);
            }
            sniffed = true;
            if self.is_in(&hay) {
                return Ok(true);
            }
            // A match may begin at the end of this piece.
            let keep = self.longest.saturating_sub(1).min(hay.len());
            hay.drain(..hay.len() - keep);
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str, hay: &[u8]) -> bool {
        Needle::new(text)
            .is_in_file(hay, &CancelToken::new())
            .unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn the_case_does_not_matter_in_any_script() {
        assert!(found("LEASE", b"the lease ends"));
        assert!(found("lease", "THE LEASE".as_bytes()));
        assert!(found("k\u{fc}ndigung", "Die K\u{dc}NDIGUNG".as_bytes()));
        assert!(found(
            "\u{41c}\u{418}\u{420}",
            "\u{43c}\u{438}\u{440}".as_bytes()
        ));
        assert!(!found("leases", b"the lease ends"));
        assert!(!found("", b"anything"));
        assert!(!found("x", b""));
    }

    #[test]
    fn a_match_across_two_pieces_is_found() {
        for at in PIECE - 6..=PIECE + 1 {
            let mut hay = vec![b'-'; at];
            hay.extend_from_slice(b"needle");
            hay.resize(3 * PIECE, b'-');
            assert!(found("Needle", &hay), "at {at}");
        }
    }

    #[test]
    fn a_binary_file_is_not_looked_into_and_a_cancelled_one_not_read() {
        assert!(!found("needle", b"\0\x01needle"));
        let cancel = CancelToken::new();
        cancel.cancel();
        let outcome = Needle::new("needle").is_in_file(&b"needle"[..], &cancel);
        assert!(matches!(outcome, Ok(false)));
    }
}
