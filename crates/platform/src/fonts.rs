//! The fonts the desktop sets its own windows in, for the interface (SPEC.md
//! *Look and feel*, Typography): the system's UI font and its monospace
//! font as files, found the way each operating system names them. Nothing
//! here parses a font; the caller validates the bytes before it uses them
//! and falls back to its bundled fonts for whatever is missing.
//!
//! No UI font has every script, so the fonts for the characters it lacks —
//! Chinese, Japanese, Korean, Thai and the rest — are named here as well
//! ([`fallbacks`]): by fontconfig on Linux, from the files every macOS and
//! every Windows ships elsewhere.

use std::path::Path;

use crate::traits::{FontFile, FontSource, Fonts};

/// The system's UI and monospace fonts, each when this operating system
/// can name one: fontconfig's `sans-serif` and `monospace` matches on
/// Linux, the San Francisco files (Helvetica Neue and Menlo before them as
/// fallbacks) on macOS, Segoe UI and Consolas on Windows.
///
/// The UI font's medium weight is fontconfig's medium match on Linux, where
/// it is of the same family, and Segoe UI Semibold on Windows, whose Segoe
/// UI has no weight nearer to it. San Francisco has every weight in the one
/// file, so macOS names none.
#[must_use]
pub fn system() -> Fonts {
    #[cfg(target_os = "linux")]
    {
        // Each question is a program that is started and waited for, a good
        // part of Rick's start: the three are asked at once.
        let [ui, medium, mono] = ["sans-serif", "sans-serif:medium", "monospace"].map(fc_ask);
        let [ui, medium, mono] = [ui, medium, mono].map(|asked| fc_answer(asked?));
        let ui = ui.and_then(|ui| ui.read());
        Fonts {
            medium: medium.and_then(|medium| medium_of(ui.as_ref()?, &medium)),
            mono: mono.and_then(|mono| mono.read()),
            ui,
        }
    }
    #[cfg(target_os = "macos")]
    {
        Fonts {
            ui: first_of(&[
                ("San Francisco", "/System/Library/Fonts/SFNS.ttf"),
                ("San Francisco", "/System/Library/Fonts/SFNSText.ttf"),
                ("Helvetica Neue", "/System/Library/Fonts/HelveticaNeue.ttc"),
            ]),
            medium: None,
            mono: first_of(&[
                ("SF Mono", "/System/Library/Fonts/SFNSMono.ttf"),
                ("Menlo", "/System/Library/Fonts/Menlo.ttc"),
                ("Monaco", "/System/Library/Fonts/Monaco.ttf"),
            ]),
        }
    }
    #[cfg(windows)]
    {
        let dir = windows_fonts();
        let file = |name: &str| dir.join(name).display().to_string();
        let ui = first_of(&[("Segoe UI", &file("segoeui.ttf"))]);
        Fonts {
            medium: ui
                .as_ref()
                .and_then(|ui| read(&ui.family, &dir.join("seguisb.ttf"), 0)),
            ui,
            mono: first_of(&[
                ("Cascadia Mono", &file("CascadiaMono.ttf")),
                ("Consolas", &file("consola.ttf")),
            ]),
        }
    }
}

/// The font fontconfig names for the medium weight, read, when it is one of
/// `ui`: another file of the same family.
#[cfg(target_os = "linux")]
fn medium_of(ui: &FontFile, medium: &FontSource) -> Option<FontFile> {
    if medium.family != ui.family {
        return None;
    }
    // The upper half names an instance of a variable font.
    read(&medium.family, &medium.path, medium.index & 0xFFFF).filter(|font| font != ui)
}

/// The folder of the fonts Windows ships.
#[cfg(windows)]
fn windows_fonts() -> std::path::PathBuf {
    std::env::var_os("WINDIR")
        .map_or_else(|| std::path::PathBuf::from(r"C:\Windows"), Into::into)
        .join("Fonts")
}

impl FontSource {
    /// Reads the file; nothing when it is gone or is not a font.
    #[must_use]
    pub fn read(&self) -> Option<FontFile> {
        read(&self.family, &self.path, self.index)
    }
}

/// Reads a font file when it exists and starts like a font.
fn read(family: &str, path: &Path, index: u32) -> Option<FontFile> {
    let bytes = std::fs::read(path).ok()?;
    looks_like_font(&bytes).then(|| FontFile {
        family: family.to_owned(),
        bytes,
        index,
        hinted: cfg!(not(target_os = "macos")),
    })
}

/// The first of the candidates that is on disk.
#[cfg(any(target_os = "macos", windows))]
fn first_of(candidates: &[(&str, &str)]) -> Option<FontFile> {
    candidates
        .iter()
        .find_map(|(family, path)| read(family, Path::new(path), 0))
}

/// fontconfig's best match for a pattern: the file, the face index in it
/// and the family, through `fc-match`, which every desktop with fontconfig
/// has; nothing without it.
#[cfg(target_os = "linux")]
fn fc_find(pattern: &str) -> Option<FontSource> {
    fc_answer(fc_ask(pattern)?)
}

/// Starts `fc-match` for a pattern; [`fc_answer`] waits for it.
#[cfg(target_os = "linux")]
fn fc_ask(pattern: &str) -> Option<std::process::Child> {
    std::process::Command::new("fc-match")
        .arg("-f")
        .arg("%{file}\t%{index}\t%{family}")
        .arg(pattern)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()
}

/// What a started `fc-match` names, once it has ended.
#[cfg(target_os = "linux")]
fn fc_answer(asked: std::process::Child) -> Option<FontSource> {
    let output = asked.wait_with_output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let mut parts = text.trim_end().splitn(3, '\t');
    let file = parts.next().filter(|file| !file.is_empty())?;
    let index = parts.next()?.trim().parse().unwrap_or(0);
    // fontconfig lists every name of the family, comma-separated; the
    // first is the one the desktop shows.
    let family = parts
        .next()
        .unwrap_or_default()
        .split(',')
        .next()
        .unwrap_or_default()
        .trim();
    Some(FontSource {
        family: family.to_owned(),
        path: file.into(),
        index,
    })
}

/// The fonts to try for characters the fonts in use lack, the best first
/// ([`SystemFonts::fallback_fonts`](crate::SystemFonts::fallback_fonts)).
///
/// On Linux it is the one font fontconfig finds to have the most of them;
/// it knows the user's language from the locale. macOS and Windows ship a
/// known set of fonts, so there it is the list of those files for the
/// scripts of the text, less what is not installed.
#[must_use]
pub fn fallbacks(missing: &str, language: &str) -> Vec<FontSource> {
    if missing.is_empty() {
        return Vec::new();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = language;
        let found = fc_find(&charset_pattern(missing)).map(|font| FontSource {
            // The upper half names an instance of a variable font; the face
            // is the lower one.
            index: font.index & 0xFFFF,
            ..font
        });
        found.into_iter().collect()
    }
    #[cfg(target_os = "macos")]
    {
        shipped(MACOS, missing, language)
            .into_iter()
            .map(|(family, file)| (family, Path::new("/System/Library").join(file)))
            .filter(|(_, path)| path.is_file())
            .map(|(family, path)| FontSource {
                family: family.to_owned(),
                path,
                index: 0,
            })
            .collect()
    }
    #[cfg(windows)]
    {
        let dir = windows_fonts();
        shipped(WINDOWS, missing, language)
            .into_iter()
            .map(|(family, file)| (family, dir.join(file)))
            .filter(|(_, path)| path.is_file())
            .map(|(family, path)| FontSource {
                family: family.to_owned(),
                path,
                index: 0,
            })
            .collect()
    }
}

/// How many characters one question to fontconfig names: a listing in
/// another script has a few hundred, and a command line has an end. The
/// caller asks again for the rest.
#[cfg(target_os = "linux")]
const CHARSET_MAX: usize = 4096;

/// The pattern of the font with the most of `missing`: fontconfig weighs
/// the character set before the family, so `sans-serif` only decides
/// between fonts that have as many. A bitmap or a colour font is of no use,
/// the interface draws outlines.
#[cfg(target_os = "linux")]
fn charset_pattern(missing: &str) -> String {
    use std::fmt::Write as _;

    let mut pattern = "sans-serif:scalable=true:color=false:charset=".to_owned();
    for (i, c) in missing.chars().take(CHARSET_MAX).enumerate() {
        let gap = if i == 0 { "" } else { " " };
        // Writing to a string does not fail.
        let _ = write!(pattern, "{gap}{:x}", u32::from(c));
    }
    pattern
}

/// The scripts the shipped fonts are chosen by.
#[cfg(any(target_os = "macos", windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Script {
    /// Hiragana and Katakana: only Japanese has them.
    Kana,
    /// Korean's letters and syllables.
    Hangul,
    /// The ideographs and the punctuation Chinese, Japanese and Korean
    /// share.
    Han,
    /// Everything else.
    Other,
}

#[cfg(any(target_os = "macos", windows, test))]
impl Script {
    fn of(c: char) -> Self {
        match u32::from(c) {
            0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F => Self::Kana,
            0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7FF => Self::Hangul,
            0x2E80..=0x9FFF
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFFEF
            | 0x2_0000..=0x3_FFFF => Self::Han,
            _ => Self::Other,
        }
    }
}

/// A font a system ships: its family and its file, under the system's
/// folder of fonts.
#[cfg(any(target_os = "macos", windows, test))]
type Shipped = (&'static str, &'static str);

/// The fonts a system ships beside its UI font.
#[cfg(any(target_os = "macos", windows, test))]
struct ShippedFonts {
    japanese: &'static [Shipped],
    korean: &'static [Shipped],
    simplified: &'static [Shipped],
    traditional: &'static [Shipped],
    /// The rare ideographs, tried after all of the above.
    rare: &'static [Shipped],
    /// The other scripts and the symbols.
    other: &'static [Shipped],
}

/// What macOS ships, under `/System/Library`. `PingFang` moved in macOS 15,
/// to a file whose outlines not every renderer reads, so Hiragino Sans GB
/// follows it.
#[cfg(any(target_os = "macos", test))]
const MACOS: &ShippedFonts = &ShippedFonts {
    japanese: &[
        ("Hiragino Sans", "Fonts/ヒラギノ角ゴシック W3.ttc"),
        ("Hiragino Sans GB", "Fonts/Hiragino Sans GB.ttc"),
    ],
    korean: &[
        ("Apple SD Gothic Neo", "Fonts/AppleSDGothicNeo.ttc"),
        ("AppleGothic", "Fonts/Supplemental/AppleGothic.ttf"),
    ],
    simplified: &[
        ("PingFang", "Fonts/PingFang.ttc"),
        ("Hiragino Sans GB", "Fonts/Hiragino Sans GB.ttc"),
        ("Heiti", "Fonts/STHeiti Light.ttc"),
    ],
    traditional: &[
        ("PingFang", "Fonts/PingFang.ttc"),
        ("Heiti", "Fonts/STHeiti Light.ttc"),
    ],
    rare: &[("Songti", "Fonts/Supplemental/Songti.ttc")],
    other: &[
        ("Thonburi", "Fonts/ThonburiUI.ttc"),
        ("Thonburi", "Fonts/Supplemental/Thonburi.ttc"),
        ("Apple Symbols", "Fonts/Apple Symbols.ttf"),
        ("Arial Unicode MS", "Fonts/Supplemental/Arial Unicode.ttf"),
    ],
};

/// What Windows ships, under its `Fonts` folder; the fonts of a language
/// that is not installed may be missing.
#[cfg(any(windows, test))]
const WINDOWS: &ShippedFonts = &ShippedFonts {
    japanese: &[
        ("Yu Gothic", "YuGothR.ttc"),
        ("Meiryo", "meiryo.ttc"),
        ("MS Gothic", "msgothic.ttc"),
    ],
    korean: &[("Malgun Gothic", "malgun.ttf"), ("Gulim", "gulim.ttc")],
    simplified: &[("Microsoft YaHei", "msyh.ttc"), ("SimSun", "simsun.ttc")],
    traditional: &[
        ("Microsoft JhengHei", "msjh.ttc"),
        ("MingLiU", "mingliu.ttc"),
    ],
    rare: &[
        ("SimSun-ExtB", "simsunb.ttf"),
        ("SimSun-ExtG", "SimsunExtG.ttf"),
    ],
    other: &[
        ("Segoe UI Symbol", "seguisym.ttf"),
        ("Leelawadee UI", "LeelawUI.ttf"),
        ("Nirmala UI", "Nirmala.ttc"),
        ("Nirmala UI", "Nirmala.ttf"),
        ("Ebrima", "ebrima.ttf"),
        ("Gadugi", "gadugi.ttf"),
        ("Myanmar Text", "mmrtext.ttf"),
        ("Microsoft Himalaya", "himalaya.ttf"),
        ("Microsoft Yi Baiti", "msyi.ttf"),
        ("Segoe UI Historic", "seguihis.ttf"),
    ],
};

/// The shipped fonts to try for a text, the best first, each once. A text
/// with Kana is Japanese and one with Hangul is Korean, whatever the user's
/// language; ideographs alone do not say, and take the forms of the user's
/// language, Simplified Chinese when it is none of the four.
#[cfg(any(target_os = "macos", windows, test))]
fn shipped(fonts: &ShippedFonts, missing: &str, language: &str) -> Vec<Shipped> {
    let has = |script| missing.chars().any(|c| Script::of(c) == script);
    let mut groups: Vec<&[Shipped]> = Vec::new();
    if has(Script::Kana) {
        groups.push(fonts.japanese);
    }
    if has(Script::Hangul) {
        groups.push(fonts.korean);
    }
    if has(Script::Han) {
        groups.push(own(fonts, language));
        groups.extend([
            fonts.simplified,
            fonts.traditional,
            fonts.japanese,
            fonts.korean,
            fonts.rare,
        ]);
    }
    if has(Script::Other) {
        groups.push(fonts.other);
    }
    let mut out: Vec<Shipped> = Vec::new();
    for font in groups.into_iter().flatten() {
        if !out.contains(font) {
            out.push(*font);
        }
    }
    out
}

/// The fonts with the ideographs as the user's language writes them.
#[cfg(any(target_os = "macos", windows, test))]
fn own(fonts: &ShippedFonts, language: &str) -> &'static [Shipped] {
    let language = language.to_lowercase().replace('_', "-");
    let mut parts = language.split(['-', '.']);
    match parts.next() {
        Some("ja") => fonts.japanese,
        Some("ko") => fonts.korean,
        Some("zh") if parts.any(|part| matches!(part, "hant" | "tw" | "hk" | "mo")) => {
            fonts.traditional
        }
        _ => fonts.simplified,
    }
}

/// Whether the bytes start as a TrueType, OpenType or collection file does;
/// a cheap check before the caller parses them for real.
#[must_use]
pub fn looks_like_font(bytes: &[u8]) -> bool {
    matches!(
        bytes.get(..4),
        Some([0x00, 0x01, 0x00, 0x00] | b"OTTO" | b"true" | b"ttcf")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_magic_numbers_of_the_font_formats_pass_and_text_does_not() {
        assert!(looks_like_font(&[0, 1, 0, 0, 9, 9]));
        assert!(looks_like_font(b"OTTO...."));
        assert!(looks_like_font(b"true...."));
        assert!(looks_like_font(b"ttcf...."));
        assert!(!looks_like_font(b"<svg"));
        assert!(!looks_like_font(b"\x00\x01"));
        assert!(!looks_like_font(b""));
    }

    #[test]
    fn what_the_system_names_is_a_font_file_or_nothing() {
        let fonts = system();
        for file in [fonts.ui, fonts.medium, fonts.mono].into_iter().flatten() {
            assert!(looks_like_font(&file.bytes), "{}", file.family);
            assert_ne!(file.family, "");
        }
    }

    #[test]
    fn the_medium_weight_is_another_file_of_the_same_family() {
        let fonts = system();
        if let (Some(ui), Some(medium)) = (fonts.ui, fonts.medium) {
            assert_eq!(medium.family, ui.family);
            assert_ne!(medium, ui);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_medium_weight_of_another_family_is_not_taken() {
        let (Some(own), Some(mut source)) = (fc_find("sans-serif"), fc_find("monospace")) else {
            return;
        };
        let Some(ui) = own.read() else {
            return;
        };
        source.family = "Nowhere".to_owned();
        assert_eq!(medium_of(&ui, &source), None);
        // Nor the UI font itself, which fontconfig names where the family
        // has no medium weight.
        assert_eq!(medium_of(&ui, &own), None);
    }

    /// Every machine with fontconfig has some font, so it always answers;
    /// that the font has the characters is the caller's to see.
    #[test]
    fn the_fallbacks_are_font_files() {
        assert_eq!(fallbacks("", "en"), []);
        for text in ["日本語", "한국어", "ไทย"] {
            for font in fallbacks(text, "en") {
                assert!(font.index < 0x1_0000, "a face: {font:?}");
                assert!(font.read().is_some(), "{font:?}");
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn fontconfig_is_asked_for_the_characters() {
        assert_eq!(
            charset_pattern("日本𠀋"),
            "sans-serif:scalable=true:color=false:charset=65e5 672c 2000b"
        );
        let many: String = std::iter::repeat_n('日', CHARSET_MAX + 10).collect();
        assert_eq!(charset_pattern(&many).matches("65e5").count(), CHARSET_MAX);
    }

    #[test]
    fn the_shipped_fonts_follow_the_script_and_then_the_language() {
        let first = |fonts, text, language| {
            shipped(fonts, text, language)
                .first()
                .map(|(family, _)| *family)
        };
        for (text, language, windows, macos) in [
            ("日本語ファイル", "en-US", "Yu Gothic", "Hiragino Sans"),
            ("한국어", "en-US", "Malgun Gothic", "Apple SD Gothic Neo"),
            ("中文文件", "en-US", "Microsoft YaHei", "PingFang"),
            ("中文文件", "zh-CN", "Microsoft YaHei", "PingFang"),
            ("中文文件", "zh_TW.UTF-8", "Microsoft JhengHei", "PingFang"),
            ("中文文件", "zh-Hant-HK", "Microsoft JhengHei", "PingFang"),
            // Ideographs alone take the forms of the user's language.
            ("日本語", "ja-JP", "Yu Gothic", "Hiragino Sans"),
            ("ไทย", "en-US", "Segoe UI Symbol", "Thonburi"),
        ] {
            assert_eq!(first(WINDOWS, text, language), Some(windows), "{text}");
            assert_eq!(first(MACOS, text, language), Some(macos), "{text}");
        }
        // Each file once, the others of the ideographs behind the first.
        for fonts in [WINDOWS, MACOS] {
            let all = shipped(fonts, "日本語のファイル 한국어 ไทย", "ja");
            let mut files: Vec<_> = all.iter().map(|(_, file)| *file).collect();
            files.sort_unstable();
            files.dedup();
            assert_eq!(files.len(), all.len());
            // Korean alone does not read the large Chinese fonts.
            assert_eq!(shipped(fonts, "한국어", "en").len(), fonts.korean.len());
        }
    }

    #[test]
    fn a_missing_file_is_none() {
        assert!(read("Nowhere", Path::new("/nowhere/at/all.ttf"), 0).is_none());
    }
}
