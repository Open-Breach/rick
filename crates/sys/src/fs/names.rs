//! What the file systems refuse in a name, as far as it can be told before
//! they are asked.

use std::path::Path;

use super::imp;

/// The longest name the file systems of Windows and of macOS take, in
/// UTF-16 units.
const LONGEST: usize = 255;

/// The names Windows keeps for devices, with whatever extension.
const DEVICES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];

/// Why a file system refuses a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameProblem {
    /// It is longer than the file system stores.
    TooLong,
    /// It holds this character.
    Character(char),
    /// It ends with a dot or a space, which Windows would drop.
    Ending,
    /// Windows keeps it for a device: `CON`, `nul.txt`.
    Reserved,
}

/// The longest name.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Longest {
    Bytes(u64),
    /// 255 units, so that a name of many bytes may still fit.
    Utf16,
    /// Not known.
    Unknown,
}

/// What the file system of one folder takes for a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NameRules {
    /// The file system is one of Windows' own: FAT, exFAT or NTFS.
    pub(super) windows: bool,
    pub(super) longest: Longest,
}

impl NameRules {
    /// The rules of the file system `folder` is on. On Linux and macOS that
    /// is a look at the mounted file system: one that Windows reads as well
    /// gets the rules of Windows, also where the driver would take more.
    #[must_use]
    pub fn of(folder: &Path) -> Self {
        imp::name_rules(folder)
    }

    /// Why `name`, one name and not a path, would be refused; `None` when
    /// nothing speaks against it, which is no promise.
    #[must_use]
    pub fn problem(&self, name: &str) -> Option<NameProblem> {
        let too_long = match self.longest {
            Longest::Bytes(most) => name.len() as u64 > most,
            Longest::Utf16 => name.encode_utf16().count() > LONGEST,
            Longest::Unknown => false,
        };
        if too_long {
            return Some(NameProblem::TooLong);
        }
        if name.contains('\0') {
            return Some(NameProblem::Character('\0'));
        }
        if !self.windows {
            return None;
        }
        let refused = |c: &char| *c < ' ' || "<>:\"|?*".contains(*c);
        if let Some(c) = name.chars().find(refused) {
            return Some(NameProblem::Character(c));
        }
        if name.ends_with(['.', ' ']) {
            return Some(NameProblem::Ending);
        }
        is_device(name).then_some(NameProblem::Reserved)
    }
}

/// Whether Windows takes `name` for a device: by what is before its first
/// dot, the spaces at the end of it aside.
fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    if DEVICES.iter().any(|d| d.eq_ignore_ascii_case(stem)) {
        return true;
    }
    // COM1 to COM9 and LPT1 to LPT9, the superscript digits included.
    let Some((port, digit)) = stem.char_indices().nth(3).map(|(at, _)| stem.split_at(at)) else {
        return false;
    };
    ["COM", "LPT"].iter().any(|p| p.eq_ignore_ascii_case(port))
        && matches!(
            digit,
            "¹" | "²" | "³" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOWS: NameRules = NameRules {
        windows: true,
        longest: Longest::Utf16,
    };
    const EXT4: NameRules = NameRules {
        windows: false,
        longest: Longest::Bytes(255),
    };

    #[test]
    fn a_name_too_long_for_the_file_system_is_told() {
        let (fits, long) = ("x".repeat(255), "x".repeat(256));
        for rules in [WINDOWS, EXT4] {
            assert_eq!(rules.problem(&fits), None);
            assert_eq!(rules.problem(&long), Some(NameProblem::TooLong));
        }
        // Bytes on ext4, UTF-16 units on the file systems of Windows.
        let umlauts = "ü".repeat(200);
        assert_eq!(EXT4.problem(&umlauts), Some(NameProblem::TooLong));
        assert_eq!(WINDOWS.problem(&umlauts), None);
    }

    #[test]
    fn what_windows_refuses_is_refused_on_its_file_systems_only() {
        for (name, problem) in [
            ("a:b", NameProblem::Character(':')),
            ("what?", NameProblem::Character('?')),
            ("tab\tbed", NameProblem::Character('\t')),
            ("end.", NameProblem::Ending),
            ("end ", NameProblem::Ending),
            ("con", NameProblem::Reserved),
            ("Nul.tar.gz", NameProblem::Reserved),
            ("COM1", NameProblem::Reserved),
            ("lpt³.txt", NameProblem::Reserved),
            ("aux .c", NameProblem::Reserved),
        ] {
            assert_eq!(WINDOWS.problem(name), Some(problem), "{name:?}");
            assert_eq!(EXT4.problem(name), None, "{name:?}");
        }
        for name in [
            "console", "COM0", "COM10", "comü", "a con", ".con", "ä", "a.b c",
        ] {
            assert_eq!(WINDOWS.problem(name), None, "{name:?}");
        }
        assert_eq!(EXT4.problem("a\0"), Some(NameProblem::Character('\0')));
    }

    /// A name the rules let through is taken, one they call too long is not.
    #[test]
    fn the_rules_of_this_disk_hold() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let rules = NameRules::of(dir.path());
        let create = |name: &str| std::fs::write(dir.path().join(name), "").is_ok();
        let long = "x".repeat(300);
        assert_eq!(rules.problem(&long), Some(NameProblem::TooLong));
        assert!(!create(&long));
        assert_eq!(rules.problem("short"), None);
        assert!(create("short"));
    }
}
