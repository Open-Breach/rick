//! Source code previews: the spec's language list, highlighted with syntect
//! into coloured spans the UI lays out, in a theme that follows the request.
//!
//! Scores above the text previewer for a known extension, name or shebang, so
//! code gets colour and prose stays plain. The text itself comes through the
//! same bounded window and encoding detection as plain text. JSON, XML and
//! HTML carry a Pretty print control: a view transformation that reformats
//! the shown text with one element per line, off for every newly opened
//! file; invalid input shows the raw text with the error's line in red.
//!
//! Markdown and HTML are highlighted as source here, like any other
//! language of the list: that is the view `ext-preview-markup` toggles to
//! from its rendered document (it builds on [`CodeDoc`] for it) and what
//! shows when that plugin is disabled (SPEC.md "Preview support").

#![forbid(unsafe_code)]

use std::sync::{Arc, LazyLock};

use ext::{
    API_VERSION, Capabilities, ControlId, ControlValue, Extension, Frame, Icon, InfoSection,
    Manifest, Platforms, Points, PreviewControl, PreviewDoc, Previewer, Provider, Reads, Registry,
    RenderRequest, Text, TextBlock, TextLayer, TextSpan, Transport, Version, async_trait, t,
};
use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, Theme, ThemeSet};
use syntect::parsing::{SyntaxReference, SyntaxSet};
use types::{CancelToken, Entry, Error, ExtId, Location};

/// The extension id.
pub const ID: ExtId = ExtId("preview-code");

/// How much of a file is read: large files show their top.
pub const WINDOW: usize = 1024 * 1024;

/// Extensions of the spec's code list, lower case, mapped to the syntect
/// token that names their syntax.
const LANGUAGES: &[(&str, &str)] = &[
    ("js", "js"),
    ("mjs", "js"),
    ("cjs", "js"),
    ("jsx", "js"),
    ("ts", "ts"),
    ("tsx", "tsx"),
    ("java", "java"),
    ("rs", "rs"),
    ("cs", "cs"),
    // By its name: the token `fs` is GLSL's, a shader language.
    ("fs", "F#"),
    ("fsx", "F#"),
    ("vb", "vb"),
    ("c", "c"),
    ("h", "c"),
    ("cpp", "cpp"),
    ("cc", "cpp"),
    ("cxx", "cpp"),
    ("hpp", "cpp"),
    ("hh", "cpp"),
    ("pl", "pl"),
    ("pm", "pl"),
    ("php", "php"),
    ("json", "json"),
    ("xml", "xml"),
    ("yaml", "yaml"),
    ("yml", "yaml"),
    ("html", "html"),
    ("htm", "html"),
    ("md", "md"),
    ("markdown", "md"),
    ("toml", "toml"),
    ("sh", "sh"),
    ("bash", "sh"),
    ("py", "py"),
    ("rb", "rb"),
    ("go", "go"),
    ("css", "css"),
    ("sql", "sql"),
    ("kt", "kt"),
    ("kts", "kt"),
    ("swift", "swift"),
    ("scss", "scss"),
    ("less", "less"),
    ("ini", "ini"),
    ("tf", "tf"),
    ("hcl", "tf"),
    ("cmake", "cmake"),
    ("vue", "vue"),
    ("svelte", "svelte"),
    ("dart", "dart"),
    ("zig", "zig"),
    ("nix", "nix"),
    ("graphql", "graphql"),
    ("proto", "proto"),
    ("jl", "jl"),
    ("ex", "ex"),
    ("exs", "ex"),
    ("lua", "lua"),
    ("r", "r"),
    ("scala", "scala"),
    ("groovy", "groovy"),
    ("hs", "hs"),
    ("tex", "tex"),
    ("bat", "bat"),
    ("cmd", "bat"),
    ("diff", "diff"),
    ("patch", "diff"),
];

/// Files known by their whole name, lower case, mapped like
/// [`LANGUAGES`].
const FILE_NAMES: &[(&str, &str)] = &[
    ("dockerfile", "dockerfile"),
    ("containerfile", "dockerfile"),
    ("makefile", "makefile"),
    ("cmakelists.txt", "cmake"),
];

/// The file name extensions the manifest claims: the keys of [`LANGUAGES`].
const PREVIEWS: &[&str] = &[
    "js", "mjs", "cjs", "jsx", "ts", "tsx", "java", "rs", "cs", "fs", "fsx", "vb", "c", "h", "cpp",
    "cc", "cxx", "hpp", "hh", "pl", "pm", "php", "json", "xml", "yaml", "yml", "html", "htm", "md",
    "markdown", "toml", "sh", "bash", "py", "rb", "go", "css", "sql", "kt", "kts", "swift", "scss",
    "less", "ini", "tf", "hcl", "cmake", "vue", "svelte", "dart", "zig", "nix", "graphql", "proto",
    "jl", "ex", "exs", "lua", "r", "scala", "groovy", "hs", "tex", "bat", "cmd", "diff", "patch",
];

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);
static THEMES: LazyLock<ThemeSet> = LazyLock::new(ThemeSet::load_defaults);

/// The plugin's translation files. A plugin that builds on [`CodeDoc`] adds
/// them to the lookup too: its document has these texts even where this
/// plugin is disabled.
pub const TRANSLATIONS: &[(&str, &str)] = &[
    ("en", include_str!("../locales/en.ftl")),
    ("de", include_str!("../locales/de.ftl")),
];

/// The Pretty print toggle's id.
pub const PRETTY: ControlId = ControlId("code.pretty");

/// The colour of the line a parse error points at.
const ERROR_RED: [u8; 4] = [0xD3, 0x2F, 0x2F, 0xFF];

/// The extension: registers [`CodePreviewer`].
#[derive(Debug)]
pub struct CodePreview {
    manifest: Manifest,
}

impl Default for CodePreview {
    fn default() -> Self {
        Self::new()
    }
}

impl CodePreview {
    /// The extension with its manifest.
    #[must_use]
    pub fn new() -> Self {
        Self {
            manifest: Manifest {
                id: ID,
                name: "Code preview",
                description: "Previews source code with syntax highlighting, and shows the source of Markdown and HTML files.",
                icon: "CODE",
                version: Version::new(0, 1, 0),
                api_version: API_VERSION,
                requires: Capabilities::empty(),
                points: Points::PREVIEWER,
                platforms: Platforms::ALL,
                previews: PREVIEWS,
                markers: &[],
                connections: &[],
                commands: &[],
            },
        }
    }
}

impl Extension for CodePreview {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn register(&self, reg: &mut Registry) -> Result<(), Error> {
        reg.translations(TRANSLATIONS);
        reg.previewer(Arc::new(CodePreviewer));
        Ok(())
    }
}

/// Previews source files with syntax colours.
#[derive(Debug, Default)]
pub struct CodePreviewer;

/// The syntect token for a file, by its whole name or its extension, from
/// the spec's list.
#[must_use]
pub fn language_for(name: &str) -> Option<&'static str> {
    let find = |list: &[(&str, &'static str)], key: &str| {
        list.iter()
            .find(|(known, _)| known.eq_ignore_ascii_case(key))
            .map(|(_, token)| *token)
    };
    find(FILE_NAMES, name).or_else(|| {
        let (stem, ext) = name.rsplit_once('.')?;
        if stem.is_empty() {
            return None;
        }
        find(LANGUAGES, ext)
    })
}

/// The syntax for a token or a first line, if syntect knows it.
fn syntax_for(token: Option<&str>, first_line: &str) -> Option<&'static SyntaxReference> {
    let set = &*SYNTAXES;
    token.and_then(|t| set.find_syntax_by_token(t)).or_else(|| {
        // Svelte's grammar claims the first line of every HTML page.
        match set.find_syntax_by_first_line(first_line) {
            Some(syntax) if syntax.name == "Svelte" => set.find_syntax_by_name("HTML"),
            found => found,
        }
    })
}

/// The theme for a light or dark UI.
fn theme(dark: bool) -> &'static Theme {
    let name = if dark {
        "base16-ocean.dark"
    } else {
        "InspiredGitHub"
    };
    THEMES
        .themes
        .get(name)
        .or_else(|| THEMES.themes.values().next())
        .unwrap_or_else(|| {
            // ThemeSet::load_defaults always carries themes; this is unreachable
            // but keeps the function total.
            static EMPTY: LazyLock<Theme> = LazyLock::new(Theme::default);
            &EMPTY
        })
}

/// Syntaxes whose time for a line grows with the square of its length: a
/// style sheet of 16 KB on one line would take seconds.
const SLOW_LINES: &[&str] = &["Elixir", "Less", "SCSS"];

/// A longer line of a [`SLOW_LINES`] syntax stays plain, in bytes.
const LONG_LINE: usize = 1024;

/// Highlights `text` with `syntax` into spans, in the theme for `dark`.
/// Lines over a kilobyte of a few languages, those slow on them, are left
/// without.
#[must_use]
pub fn highlight(text: &str, syntax: &SyntaxReference, dark: bool) -> Vec<TextSpan> {
    let mut highlighter = HighlightLines::new(syntax, theme(dark));
    let mut spans = Vec::new();
    let mut offset = 0;
    let slow = SLOW_LINES.contains(&syntax.name.as_str());
    for line in text.split_inclusive('\n') {
        if slow && line.len() > LONG_LINE {
            offset += line.len();
            continue;
        }
        let Ok(ranges) = highlighter.highlight_line(line, &SYNTAXES) else {
            break;
        };
        for (style, piece) in ranges {
            let start = offset;
            offset += piece.len();
            if piece.trim().is_empty() {
                continue;
            }
            spans.push(TextSpan {
                start,
                end: offset,
                color: [
                    style.foreground.r,
                    style.foreground.g,
                    style.foreground.b,
                    style.foreground.a,
                ],
                bold: style.font_style.contains(FontStyle::BOLD),
                italic: style.font_style.contains(FontStyle::ITALIC),
            });
        }
    }
    spans
}

/// Which pretty printer a syntax gets, if any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Formatter {
    /// `serde_json`, two-space indent, key order kept.
    Json,
    /// A tag-per-line indenter for XML and HTML.
    Markup,
}

/// The formatter for a syntect syntax name.
#[must_use]
pub fn formatter_for(language: &str) -> Option<Formatter> {
    match language {
        "JSON" => Some(Formatter::Json),
        "XML" | "HTML" | "HTML (Rails)" => Some(Formatter::Markup),
        _ => None,
    }
}

/// The result of pretty printing: the text to show and, when the input did
/// not parse, the message and the byte offset of the line it points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pretty {
    /// The reformatted text, or the raw text when it did not parse.
    pub text: String,
    /// The parse error and the byte offset of its line in `text`.
    pub error: Option<(String, usize)>,
}

/// Reformats `text` with `formatter`.
#[must_use]
pub fn pretty_print(text: &str, formatter: Formatter) -> Pretty {
    match formatter {
        Formatter::Json => match serde_json::from_str::<serde_json::Value>(text) {
            Ok(value) => Pretty {
                text: serde_json::to_string_pretty(&value).unwrap_or_else(|_| text.to_owned()),
                error: None,
            },
            Err(error) => {
                let line = error.line().max(1);
                let offset = text
                    .split_inclusive('\n')
                    .take(line - 1)
                    .map(str::len)
                    .sum();
                tracing::debug!(%error, "code: JSON not parsed");
                let reason = if error.is_eof() {
                    t!("preview-code-json-ends", line = line)
                } else {
                    t!(
                        "preview-code-json-syntax",
                        line = line,
                        column = error.column()
                    )
                };
                Pretty {
                    text: text.to_owned(),
                    error: Some((reason, offset)),
                }
            }
        },
        Formatter::Markup => Pretty {
            text: indent_markup(text),
            error: None,
        },
    }
}

/// Tags one per line, children indented two spaces: enough for minified XML
/// and HTML. Text between tags keeps its own line; void and self-closing
/// tags, comments, declarations and `<script>`/`<style>` bodies do not
/// change the depth.
#[must_use]
pub fn indent_markup(text: &str) -> String {
    const VOID: &[&str] = &[
        "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param",
        "source", "track", "wbr", "!doctype",
    ];
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    let mut depth: usize = 0;
    let mut rest = text;
    let mut raw_until: Option<&str> = None;
    let push = |depth: usize, piece: &str, out: &mut String| {
        if piece.is_empty() {
            return;
        }
        out.extend(std::iter::repeat_n("  ", depth));
        out.push_str(piece);
        out.push('\n');
    };
    while !rest.is_empty() {
        if let Some(closer) = raw_until {
            // Inside <script> or <style>: everything up to the closer is text.
            let end = rest.to_ascii_lowercase().find(closer).unwrap_or(rest.len());
            let (body, tail) = rest.split_at(end);
            for line in body.lines() {
                push(depth, line.trim(), &mut out);
            }
            rest = tail;
            raw_until = None;
            continue;
        }
        let Some(open) = rest.find('<') else {
            push(depth, rest.trim(), &mut out);
            break;
        };
        let (before, from_tag) = rest.split_at(open);
        push(depth, before.trim(), &mut out);
        let Some(close) = from_tag.find('>') else {
            push(depth, from_tag.trim(), &mut out);
            break;
        };
        let (tag, tail) = from_tag.split_at(close + 1);
        rest = tail;
        let inner = tag[1..tag.len() - 1].trim();
        let lower = inner.to_ascii_lowercase();
        let name = lower
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || c == '/' || c == '>')
            .next()
            .unwrap_or("");
        if inner.starts_with('/') {
            depth = depth.saturating_sub(1);
            push(depth, tag, &mut out);
        } else if inner.starts_with('!')
            || inner.starts_with('?')
            || inner.ends_with('/')
            || VOID.contains(&name)
        {
            push(depth, tag, &mut out);
        } else {
            push(depth, tag, &mut out);
            depth += 1;
            if name == "script" || name == "style" {
                raw_until = Some(if name == "script" {
                    "</script"
                } else {
                    "</style"
                });
            }
        }
    }
    if out.ends_with('\n') {
        out.pop();
    }
    out
}

/// An opened source file.
pub struct CodeDoc {
    text: String,
    layer: TextLayer,
    syntax: Option<&'static SyntaxReference>,
    language: Option<String>,
    encoding: &'static str,
    bom: bool,
    truncated: bool,
    bytes_read: usize,
    size: Option<u64>,
    formatter: Option<Formatter>,
    pretty: bool,
    /// The pretty-printed text, cached while the toggle is on.
    formatted: Option<Pretty>,
    cached: Option<(bool, bool, Vec<TextSpan>)>,
}

impl std::fmt::Debug for CodeDoc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodeDoc")
            .field("language", &self.language)
            .field("bytes", &self.text.len())
            .field("pretty", &self.pretty)
            .finish_non_exhaustive()
    }
}

impl CodeDoc {
    /// Builds the document from the bytes read for `name`; `size` is the
    /// file's size when known.
    #[must_use]
    pub fn new(name: &str, bytes: &[u8], truncated: bool, size: Option<u64>) -> Self {
        let (text, encoding, bom) = decode(bytes, truncated);
        let token = language_for(name);
        let first_line = text.lines().next().unwrap_or("");
        let syntax = syntax_for(token, first_line);
        let language = syntax.map(|s| s.name.clone());
        Self {
            layer: TextLayer {
                pages: vec![text.clone()],
            },
            formatter: language.as_deref().and_then(formatter_for),
            language,
            text,
            syntax,
            encoding,
            bom,
            truncated,
            bytes_read: bytes.len(),
            size,
            pretty: false,
            formatted: None,
            cached: None,
        }
    }

    /// The decoded text.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The syntax's name, when syntect knows the file's language.
    #[must_use]
    pub fn language(&self) -> Option<&str> {
        self.language.as_deref()
    }

    /// The text as shown: pretty printed when the toggle is on and the
    /// formatter is happy, raw otherwise.
    fn shown(&mut self) -> (String, Option<(String, usize)>) {
        match (self.pretty, self.formatter) {
            (true, Some(formatter)) => {
                let pretty = self
                    .formatted
                    .get_or_insert_with(|| pretty_print(&self.text, formatter));
                (pretty.text.clone(), pretty.error.clone())
            }
            _ => (self.text.clone(), None),
        }
    }
}

/// Decodes bytes the way the text previewer does: BOM-marked UTF-8 and
/// UTF-16, then UTF-8, then Windows-1252, a multi-byte sequence cut at the
/// end accepted when the window was `truncated`; the flag says whether a
/// byte order mark led them.
#[must_use]
pub fn decode(bytes: &[u8], truncated: bool) -> (String, &'static str, bool) {
    if let Some((encoding, bom_len)) = encoding_rs::Encoding::for_bom(bytes) {
        let (text, _, _) = encoding.decode(&bytes[bom_len..]);
        return (text.into_owned(), encoding.name(), true);
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => (text.to_owned(), "UTF-8", false),
        Err(error)
            if truncated
                && bytes.len() - error.valid_up_to() <= 3
                && error.error_len().is_none() =>
        {
            let (text, _) = bytes.split_at(error.valid_up_to());
            (String::from_utf8_lossy(text).into_owned(), "UTF-8", false)
        }
        Err(_) => {
            let (text, _, _) = encoding_rs::WINDOWS_1252.decode(bytes);
            (text.into_owned(), "windows-1252", false)
        }
    }
}

/// The line ending convention of `text`.
fn line_ending(text: &str) -> &'static str {
    let crlf = text.matches("\r\n").count();
    let lf = text.matches('\n').count() - crlf;
    let cr = text.matches('\r').count() - crlf;
    match (crlf > 0, lf > 0, cr > 0) {
        (false, false, false) => "None",
        (true, false, false) => "CRLF",
        (false, true, false) => "LF",
        (false, false, true) => "CR",
        _ => "Mixed",
    }
}

/// A line ending convention as the user reads it.
fn line_ending_name(ending: &str) -> String {
    match ending {
        "None" => t!("preview-code-line-ending-none"),
        "Mixed" => t!("preview-code-line-ending-mixed"),
        name => name.to_owned(),
    }
}

/// A byte count as `n B`, `n.n KiB` or `n.n MiB`.
fn format_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    // Sizes shown to one decimal; the precision loss is immaterial.
    #[allow(clippy::cast_precision_loss)]
    let value = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if value < KIB * KIB {
        format!("{:.1} KiB", value / KIB)
    } else if value < KIB * KIB * KIB {
        format!("{:.1} MiB", value / (KIB * KIB))
    } else {
        format!("{:.2} GiB", value / (KIB * KIB * KIB))
    }
}

impl PreviewDoc for CodeDoc {
    fn pages(&self) -> Option<usize> {
        None
    }

    fn render(&mut self, page: usize, req: RenderRequest) -> Result<Frame, Error> {
        if page != 0 {
            return Err(Error::NotFound);
        }
        let (text, error) = self.shown();
        let pretty = self.pretty && error.is_none();
        let mut spans = match (&self.cached, self.syntax) {
            (Some((dark, was_pretty, spans)), _) if *dark == req.dark && *was_pretty == pretty => {
                spans.clone()
            }
            (_, Some(syntax)) => {
                let spans = highlight(&text, syntax, req.dark);
                self.cached = Some((req.dark, pretty, spans.clone()));
                spans
            }
            (_, None) => Vec::new(),
        };
        if let Some((_, offset)) = error {
            // The raw text with the error's line in red, over any colours.
            let end = text[offset..].find('\n').map_or(text.len(), |n| offset + n);
            spans.retain(|s| s.end <= offset || s.start >= end);
            if end > offset {
                spans.push(TextSpan {
                    start: offset,
                    end,
                    color: ERROR_RED,
                    bold: true,
                    italic: false,
                });
                spans.sort_by_key(|s| s.start);
            }
        }
        Ok(Frame::Text(TextBlock {
            text,
            language: self.language.clone(),
            spans,
        }))
    }

    fn text_layer(&self) -> Option<&TextLayer> {
        Some(&self.layer)
    }

    fn sections(&self) -> Vec<InfoSection> {
        let size = self.size.unwrap_or(self.bytes_read as u64);
        let mut rows = vec![
            (
                t!("preview-code-language"),
                self.language
                    .clone()
                    .unwrap_or_else(|| t!("preview-code-plain-text")),
            ),
            (t!("preview-code-size"), format_size(size)),
            (t!("preview-code-encoding"), self.encoding.to_owned()),
            (
                t!("preview-code-line-ending"),
                line_ending_name(line_ending(&self.text)),
            ),
            (
                "BOM".to_owned(),
                if self.bom {
                    t!("preview-code-yes")
                } else {
                    t!("preview-code-no")
                },
            ),
            (
                t!("preview-code-lines"),
                self.text.lines().count().to_string(),
            ),
        ];
        if self.truncated {
            rows.push((
                t!("preview-code-shown"),
                t!(
                    "preview-code-first",
                    size = format!("{} KiB", self.bytes_read / 1024)
                ),
            ));
        }
        if let Some(Pretty {
            error: Some((message, _)),
            ..
        }) = &self.formatted
            && self.pretty
        {
            rows.push((t!("preview-code-pretty-print"), message.clone()));
        }
        vec![InfoSection {
            id: "file",
            title: Text("preview-code-file-info"),
            icon: Icon::Info,
            rows,
        }]
    }

    fn status(&self) -> Vec<String> {
        vec![
            self.language
                .clone()
                .unwrap_or_else(|| t!("preview-code-plain-text")),
            self.encoding.to_owned(),
            t!(
                "preview-code-line-count",
                count = self.text.lines().count(),
                more = if self.truncated { "+" } else { "" }
            ),
        ]
    }

    fn controls(&self) -> Vec<PreviewControl> {
        let mut controls = Vec::new();
        if self.formatter.is_some() {
            controls.push(PreviewControl::Toggle {
                id: PRETTY,
                icon: Icon::PrettyPrint,
                label: ext::i18n::label(t!("preview-code-pretty-print")),
                on: self.pretty,
            });
        }
        controls
    }

    fn set_control(&mut self, id: ControlId, value: ControlValue) -> Result<(), Error> {
        match (id, value, self.formatter) {
            (PRETTY, ControlValue::Bool(on), Some(_)) => {
                self.pretty = on;
                Ok(())
            }
            (PRETTY, _, None) => Err(Error::Unsupported("this format has no pretty printer")),
            _ => Err(Error::Unsupported("no such control")),
        }
    }

    fn transport(&mut self) -> Option<&mut dyn Transport> {
        None
    }
}

#[async_trait]
impl Previewer for CodePreviewer {
    fn id(&self) -> ExtId {
        ID
    }

    /// The start of a file is enough: a remote file is served as a prefix
    /// with *Load more*.
    fn reads(&self) -> Reads {
        Reads::Prefix
    }

    fn score(&self, entry: &Entry, sniff: &[u8]) -> u8 {
        if entry.kind != types::EntryKind::File || sniff.contains(&0) {
            return 0;
        }
        if language_for(&entry.name).is_some() {
            return 120;
        }
        let first_line = std::str::from_utf8(sniff)
            .ok()
            .and_then(|s| s.lines().next())
            .unwrap_or("");
        if first_line.starts_with("#!") && SYNTAXES.find_syntax_by_first_line(first_line).is_some()
        {
            return 100;
        }
        0
    }

    async fn open(
        &self,
        loc: &Location,
        provider: Arc<dyn Provider>,
        cancel: CancelToken,
    ) -> Result<Box<dyn PreviewDoc>, Error> {
        let size = provider.stat(loc).await.ok().and_then(|e| e.size);
        let bytes = ext::read_bytes(&*provider, loc, Some(WINDOW + 1), &cancel).await?;
        let truncated = bytes.len() > WINDOW;
        let shown = &bytes[..bytes.len().min(WINDOW)];
        let name = loc
            .path
            .file_name()
            .map_or_default(|n| String::from_utf8_lossy(n).into_owned());
        Ok(Box::new(CodeDoc::new(&name, shown, truncated, size)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use types::{Attrs, EntryId, EntryKind, ProviderId};

    /// Without its messages a lookup answers with the key.
    fn english() {
        ext::i18n::add_bundled("en", include_str!("../locales/en.ftl"));
    }

    fn entry(name: &str) -> Entry {
        Entry {
            id: EntryId::new(ProviderId("t"), 1),
            name: name.to_owned(),
            path: format!("/{name}").into(),
            kind: EntryKind::File,
            size: Some(1),
            created: None,
            modified: None,
            accessed: None,
            attrs: Attrs::empty(),
            mime: None,
        }
    }

    fn req(dark: bool) -> RenderRequest {
        RenderRequest {
            width: 100,
            height: 100,
            scale: 1.0,
            dark,
        }
    }

    /// The syntax's name for a file name.
    fn syntax_name(name: &str) -> Option<&'static str> {
        syntax_for(language_for(name), "").map(|s| s.name.as_str())
    }

    /// The set has no Visual Basic; its files render plain (Q35).
    #[test]
    fn every_language_in_the_list_has_a_syntax_or_a_known_gap() {
        let missing: Vec<&str> = LANGUAGES
            .iter()
            .chain(FILE_NAMES)
            .filter(|(_, token)| syntax_for(Some(token), "").is_none())
            .map(|(ext, _)| *ext)
            .collect();
        assert_eq!(missing, ["vb"], "unexpected gaps: {missing:?}");
        let listed: Vec<&str> = LANGUAGES.iter().map(|(ext, _)| *ext).collect();
        assert_eq!(listed, PREVIEWS, "the manifest claims the list");
    }

    /// A line or two of each language the set of issue 400 brought, or the
    /// list left out before: the right syntax, and colours to the end.
    #[test]
    fn each_language_is_coloured_by_its_own_syntax() {
        for (name, syntax, source) in [
            ("a.js", "JavaScript", "const a = \"b\"; // c\n"),
            ("a.ts", "TypeScript", "const a: string = \"b\"; // c\n"),
            (
                "a.tsx",
                "TypeScriptReact",
                "const a = <b c=\"d\">{e}</b>;\n",
            ),
            ("a.toml", "TOML", "# a\n[b]\nc = \"d\"\n"),
            ("a.fs", "F#", "// a\nlet b = \"c\"\n"),
            ("a.fsx", "F#", "// a\nlet b = \"c\"\n"),
            ("a.h", "C", "#include <a.h>\nint b; // c\n"),
            ("a.kt", "Kotlin", "fun a() = \"b\" // c\n"),
            ("a.kts", "Kotlin", "val a = \"b\" // c\n"),
            ("a.swift", "Swift", "let a = \"b\" // c\n"),
            ("a.scss", "SCSS", "$a: 1px; // b\n.c { d { width: $a; } }\n"),
            ("a.less", "Less", "@a: 1px; // b\n.c { width: @a; }\n"),
            ("a.ini", "INI", "; a\n[b]\nc = \"d\"\n"),
            (
                "a.tf",
                "Terraform",
                "# a\nresource \"b\" \"c\" {\n  d = 1\n}\n",
            ),
            ("a.hcl", "Terraform", "# a\nb = \"c\"\n"),
            ("a.cmake", "CMake", "# a\nset(B \"c\")\n"),
            (
                "a.vue",
                "Vue Component",
                "<template><p class=\"a\">b</p></template>\n<script>\nlet c = 1;\n</script>\n",
            ),
            (
                "a.svelte",
                "Svelte",
                "<script>\nlet a = 1;\n</script>\n<p class=\"b\">{a}</p>\n",
            ),
            ("a.dart", "Dart", "// a\nvar b = 'c';\n"),
            ("a.zig", "Zig", "// a\nconst b = \"c\";\n"),
            ("a.nix", "Nix", "# a\n{ b = \"c\"; }\n"),
            ("a.graphql", "GraphQL", "# a\ntype B { c: Int }\n"),
            (
                "a.proto",
                "Protocol Buffer",
                "// a\nmessage B { int32 c = 1; }\n",
            ),
            ("a.jl", "Julia", "# a\nb = \"c\"\n"),
            ("a.ex", "Elixir", "# a\ndef b, do: \"c\"\n"),
            ("a.exs", "Elixir", "# a\nb = \"c\"\n"),
            ("a.lua", "Lua", "-- a\nlocal b = \"c\"\n"),
            ("a.R", "R", "# a\nb <- \"c\"\n"),
            ("a.scala", "Scala", "// a\nval b = \"c\"\n"),
            ("a.groovy", "Groovy", "// a\ndef b = \"c\"\n"),
            ("a.hs", "Haskell", "-- a\nb = \"c\"\n"),
            ("a.tex", "LaTeX", "% a\n\\section{b}\n"),
            ("a.bat", "Batch File", "rem a\nset b=%c%\n"),
            ("a.cmd", "Batch File", "rem a\nset b=%c%\n"),
            ("a.diff", "Diff", "--- a\n+++ b\n@@ -1 +1 @@\n-c\n+d\n"),
            ("a.patch", "Diff", "--- a\n+++ b\n@@ -1 +1 @@\n-c\n+d\n"),
            ("Dockerfile", "Dockerfile", "# a\nFROM b\nRUN c \"d\"\n"),
            ("Containerfile", "Dockerfile", "# a\nFROM b\nRUN c \"d\"\n"),
            ("Makefile", "Makefile", "# a\nb: c\n\techo $(D)\n"),
            ("CMakeLists.txt", "CMake", "# a\nproject(b)\n"),
        ] {
            assert_eq!(syntax_name(name), Some(syntax), "{name}");
            assert_eq!(CodePreviewer.score(&entry(name), source.as_bytes()), 120);
            let mut doc = CodeDoc::new(name, source.as_bytes(), false, None);
            for dark in [false, true] {
                let Ok(Frame::Text(block)) = doc.render(0, req(dark)) else {
                    panic!("{name}: not text")
                };
                let colours: std::collections::BTreeSet<_> =
                    block.spans.iter().map(|s| s.color).collect();
                assert!(colours.len() > 1, "{name}: one colour, dark {dark}");
                let end = block.spans.last().map_or(0, |s| s.end);
                assert!(end >= source.trim_end().len(), "{name}: stops early");
            }
        }
    }

    /// A style sheet on one line shows at once, without colours; the lines
    /// around it keep theirs, and other languages have no such limit.
    #[test]
    fn a_very_long_line_of_a_slow_syntax_stays_plain() {
        for name in SLOW_LINES {
            assert!(SYNTAXES.find_syntax_by_name(name).is_some(), "{name}");
        }
        let long = ".a{color:red}".repeat(LONG_LINE / 13 + 1) + "\n";
        let first = ".b { color: red; }\n";
        let text = format!("{first}{long}.c {{ color: red; }}\n");
        let (from, to) = (first.len(), first.len() + long.len());
        let spans = |name: &str| {
            let syntax = syntax_for(language_for(name), "").unwrap_or_else(|| panic!("{name}"));
            highlight(&text, syntax, true)
        };
        let scss = spans("a.scss");
        assert!(scss.iter().any(|s| s.end <= from), "the line before");
        assert!(scss.iter().any(|s| s.start >= to), "the line after");
        assert!(!scss.iter().any(|s| s.end > from && s.start < to));
        let css = spans("a.css");
        assert!(css.iter().any(|s| s.end > from && s.start < to));
    }

    /// Whatever the set, the names the formatters and the first lines go by
    /// stay, and an HTML page without a known name is HTML, not Svelte.
    #[test]
    fn a_first_line_names_the_language_where_the_name_does_not() {
        for (line, syntax) in [
            ("#!/bin/sh", "Bourne Again Shell (bash)"),
            ("#!/usr/bin/env python3", "Python"),
            ("<?xml version=\"1.0\"?>", "XML"),
            ("<!DOCTYPE html>", "HTML"),
            ("<!doctype html>", "HTML"),
            ("<html lang=\"en\">", "HTML"),
        ] {
            let found = syntax_for(None, line).map(|s| s.name.as_str());
            assert_eq!(found, Some(syntax), "{line}");
        }
        for name in ["a.json", "a.xml", "a.html"] {
            let language = syntax_name(name).unwrap_or_default();
            assert!(formatter_for(language).is_some(), "{name}: {language}");
        }
    }

    /// The licence of every grammar in the set stands in the list of what
    /// Rick ships, for the version it ships.
    #[test]
    fn the_licences_of_the_grammars_are_in_the_bundled_list() {
        /// The words alone: the list keeps its own line ends.
        fn words(text: &str) -> String {
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        }
        let list = include_str!("../../../about/bundled.toml");
        let entry = list
            .split("[[component]]")
            .find(|entry| entry.contains("name = \"Syntax grammars of bat\""))
            .unwrap_or_else(|| panic!("no entry for the grammars"));
        let version = entry
            .lines()
            .find_map(|line| line.strip_prefix("version = \"")?.strip_suffix('"'))
            .unwrap_or_default();
        assert!(
            two_face::acknowledgement::url().contains(&format!("/v{version}/")),
            "the list has the licences of {version}, the build has {}",
            two_face::acknowledgement::url()
        );
        let entry = words(entry);
        for license in two_face::acknowledgement::listing().for_syntaxes() {
            assert!(
                entry.contains(&words(&license.text)),
                "the licence of {} is not in about/bundled.toml",
                license.rel_path.display()
            );
        }
    }

    #[test]
    fn scores_code_by_extension_or_shebang_above_plain_text() {
        let p = CodePreviewer;
        assert_eq!(p.score(&entry("main.rs"), b"fn main() {}"), 120);
        assert_eq!(p.score(&entry("Main.JAVA"), b"class Main {}"), 120);
        assert_eq!(p.score(&entry("run"), b"#!/bin/bash\necho hi\n"), 100);
        assert_eq!(p.score(&entry("notes.txt"), b"hello"), 0);
        assert_eq!(p.score(&entry("blob.rs"), b"\x00\x01"), 0);
    }

    #[test]
    fn rust_source_gets_coloured_spans_in_both_themes() {
        let mut doc = CodeDoc::new("lib.rs", b"fn main() {\n    let x = 1;\n}\n", false, None);
        assert_eq!(doc.language.as_deref(), Some("Rust"));
        let Frame::Text(block) = doc.render(0, req(true)).unwrap_or_else(|e| panic!("{e}")) else {
            panic!("not text")
        };
        assert_ne!(block.spans.len(), 0);
        assert!(
            block
                .spans
                .iter()
                .all(|s| s.start < s.end && s.end <= block.text.len())
        );
        assert!(
            block.spans.windows(2).all(|w| w[0].end <= w[1].start),
            "spans overlap"
        );
        let fn_span = block
            .spans
            .iter()
            .find(|s| &block.text[s.start..s.end] == "fn")
            .unwrap_or_else(|| panic!("fn keyword"));
        let Frame::Text(light) = doc.render(0, req(false)).unwrap_or_else(|e| panic!("{e}")) else {
            panic!("not text")
        };
        let fn_light = light
            .spans
            .iter()
            .find(|s| &light.text[s.start..s.end] == "fn")
            .unwrap_or_else(|| panic!("fn keyword"));
        assert_ne!(fn_span.color, fn_light.color, "themes differ");
        assert_eq!(block.language.as_deref(), Some("Rust"));
    }

    #[test]
    fn unknown_extensions_render_plain() {
        english();
        let mut doc = CodeDoc::new("data.unknownext", b"just words\n", false, None);
        let Frame::Text(block) = doc.render(0, req(false)).unwrap_or_else(|e| panic!("{e}")) else {
            panic!("not text")
        };
        assert_eq!(block.spans, Vec::new());
        assert_eq!(block.language, None);
        assert!(
            doc.sections()[0]
                .rows
                .iter()
                .any(|(k, v)| k == "Language" && v == "Plain text")
        );
        assert_eq!(doc.status()[0], "Plain text");
        assert_eq!(doc.controls().len(), 0, "no pretty printer for prose");
    }

    #[test]
    fn sections_and_status_describe_the_file() {
        english();
        let doc = CodeDoc::new("a.rs", b"fn a() {}\r\nfn b() {}\r\n", false, Some(2048));
        let sections = doc.sections();
        assert_eq!(sections.len(), 1);
        assert_eq!(
            (sections[0].id, sections[0].title.key()),
            ("file", "preview-code-file-info")
        );
        let row = |key: &str| {
            sections[0]
                .rows
                .iter()
                .find(|(k, _)| k == key)
                .map_or_else(|| panic!("no row {key}"), |(_, v)| v.as_str())
        };
        assert_eq!(row("Language"), "Rust");
        assert_eq!(row("Size"), "2.0 KiB");
        assert_eq!(row("Encoding"), "UTF-8");
        assert_eq!(row("Line ending"), "CRLF");
        assert_eq!(row("BOM"), "No");
        assert_eq!(row("Lines"), "2");
        assert_eq!(doc.status(), ["Rust", "UTF-8", "2 lines"]);
    }

    #[test]
    fn json_gets_a_pretty_print_toggle_that_starts_off_and_reformats() {
        english();
        let mut doc = CodeDoc::new("d.json", br#"{"a":[1,2],"b":{"c":true}}"#, false, None);
        assert_eq!(
            doc.controls(),
            [PreviewControl::Toggle {
                id: PRETTY,
                icon: Icon::PrettyPrint,
                label: "Pretty print",
                on: false,
            }]
        );
        let Frame::Text(raw) = doc.render(0, req(false)).unwrap_or_else(|e| panic!("{e}")) else {
            panic!("not text")
        };
        assert_eq!(raw.text, r#"{"a":[1,2],"b":{"c":true}}"#);
        doc.set_control(PRETTY, ControlValue::Bool(true))
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(matches!(
            doc.controls()[0],
            PreviewControl::Toggle { on: true, .. }
        ));
        let Frame::Text(pretty) = doc.render(0, req(false)).unwrap_or_else(|e| panic!("{e}"))
        else {
            panic!("not text")
        };
        assert_eq!(
            pretty.text,
            "{\n  \"a\": [\n    1,\n    2\n  ],\n  \"b\": {\n    \"c\": true\n  }\n}"
        );
        assert!(!pretty.spans.is_empty(), "the pretty text is highlighted");
        assert!(
            pretty.spans.iter().all(|s| s.end <= pretty.text.len()),
            "spans fit the pretty text"
        );
        // The file itself and the text layer stay as they were.
        assert_eq!(
            doc.text_layer().map(|l| l.pages[0].as_str()),
            Some(r#"{"a":[1,2],"b":{"c":true}}"#)
        );
        doc.set_control(PRETTY, ControlValue::Bool(false))
            .unwrap_or_else(|e| panic!("{e}"));
        let Frame::Text(back) = doc.render(0, req(false)).unwrap_or_else(|e| panic!("{e}")) else {
            panic!("not text")
        };
        assert_eq!(back.text, raw.text);
        assert!(
            doc.set_control(ControlId("nope"), ControlValue::Pressed)
                .is_err()
        );
    }

    #[test]
    fn invalid_json_stays_raw_with_the_error_line_in_red() {
        english();
        let mut doc = CodeDoc::new("bad.json", b"{\n  \"a\": 1,\n  oops\n}\n", false, None);
        doc.set_control(PRETTY, ControlValue::Bool(true))
            .unwrap_or_else(|e| panic!("{e}"));
        let Frame::Text(block) = doc.render(0, req(false)).unwrap_or_else(|e| panic!("{e}")) else {
            panic!("not text")
        };
        assert_eq!(block.text, "{\n  \"a\": 1,\n  oops\n}\n", "raw");
        let red = block
            .spans
            .iter()
            .find(|s| s.color == ERROR_RED)
            .unwrap_or_else(|| panic!("no red span: {:?}", block.spans));
        assert_eq!(&block.text[red.start..red.end], "  oops");
        assert!(
            doc.sections()[0]
                .rows
                .iter()
                .any(|(k, v)| k == "Pretty print" && v.contains("line 3")),
            "{:?}",
            doc.sections()[0].rows
        );
    }

    #[test]
    fn markup_is_indented_one_tag_per_line() {
        let html = "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>Hi</title></head><body><p>a<br>b</p><script>if (a<b) {x()}</script></body></html>";
        assert_eq!(
            indent_markup(html),
            "<!DOCTYPE html>\n<html>\n  <head>\n    <meta charset=\"utf-8\">\n    <title>\n      Hi\n    </title>\n  </head>\n  <body>\n    <p>\n      a\n      <br>\n      b\n    </p>\n    <script>\n      if (a<b) {x()}\n    </script>\n  </body>\n</html>"
        );
        assert_eq!(
            indent_markup("<a><b/><c>x</c></a>"),
            "<a>\n  <b/>\n  <c>\n    x\n  </c>\n</a>"
        );
        assert_eq!(formatter_for("XML"), Some(Formatter::Markup));
        assert_eq!(formatter_for("HTML"), Some(Formatter::Markup));
        assert_eq!(formatter_for("JSON"), Some(Formatter::Json));
        assert_eq!(formatter_for("Rust"), None);
        let doc = CodeDoc::new("x.xml", b"<a><b/></a>", false, None);
        assert_eq!(doc.controls().len(), 1);
    }
}
