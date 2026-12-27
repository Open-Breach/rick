use std::sync::Arc;

use ext::{Block, Content, ControlValue, Frame, Image, Inline, PreviewControl, Style};
use types::{Attrs, EntryId, EntryKind, ProviderId};

use super::*;

/// The English messages of the plugin and of the source view: without them
/// a lookup answers with the key.
pub(crate) fn english() {
    ext::i18n::add_bundled("en", include_str!("../locales/en.ftl"));
    for (language, source) in ext_preview_code::TRANSLATIONS {
        if *language == "en" {
            ext::i18n::add_bundled(language, source);
        }
    }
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

fn req() -> RenderRequest {
    RenderRequest {
        width: 100,
        height: 100,
        scale: 1.0,
        dark: false,
    }
}

const ALL_MARKDOWN: &str = "# Title\n\nA paragraph with *emphasis*, **strong**, ~~struck~~, `code` and a [link](https://example.org/page).  \nHard break above. Soft\nbreak here.\n\n## Lists\n\n- one\n- two\n  - nested\n\n3. third\n4. fourth\n\n- [x] done\n- [ ] open\n\n> A quote\n> with two lines\n\n```rust\nfn main() {}\n```\n\n    indented code\n\n| A | B |\n|---|---|\n| 1 | 2 |\n| 3 | 4 |\n\n![Alt text](picture.png)\n\nInline ![icon](icon%20one.png) here and <b>raw html</b>.\n\n---\n\n### The end\n";

#[test]
fn the_three_previewers_score_their_extensions_above_the_code_previewer() {
    let code = ext_preview_code::CodePreviewer;
    for (name, previewer) in [
        ("README.md", &MarkdownPreviewer as &dyn Previewer),
        ("notes.MARKDOWN", &MarkdownPreviewer),
        ("page.html", &HtmlPreviewer),
        ("page.htm", &HtmlPreviewer),
        ("data.csv", &CsvPreviewer),
        ("data.tsv", &CsvPreviewer),
    ] {
        let score = previewer.score(&entry(name), b"text");
        assert_eq!(score, SCORE, "{name}");
        assert!(score > code.score(&entry(name), b"text"), "{name}");
        assert_eq!(previewer.id(), ID, "{name}");
        assert_eq!(previewer.reads(), Reads::Prefix, "{name}");
        assert_eq!(
            previewer.score(&entry(name), b"\x00\x01"),
            0,
            "{name}: binary"
        );
        let mut dir = entry(name);
        dir.kind = EntryKind::Dir;
        assert_eq!(previewer.score(&dir, b""), 0, "{name}: a folder");
    }
    assert_eq!(MarkdownPreviewer.score(&entry("page.html"), b"x"), 0);
    assert_eq!(HtmlPreviewer.score(&entry("README.md"), b"x"), 0);
    assert_eq!(CsvPreviewer.score(&entry("README.md"), b"x"), 0);
    assert_eq!(MarkdownPreviewer.score(&entry("main.rs"), b"fn"), 0);
    for ext in EXTENSIONS {
        assert_eq!(
            [
                &MarkdownPreviewer as &dyn Previewer,
                &HtmlPreviewer,
                &CsvPreviewer
            ]
            .iter()
            .filter(|p| p.score(&entry(&format!("f.{ext}")), b"x") == SCORE)
            .count(),
            1,
            "exactly one previewer claims .{ext}"
        );
    }
    assert_eq!(Markup::for_name("a.md"), Some(Markup::Markdown));
    assert_eq!(Markup::for_name("a.HTM"), Some(Markup::Html));
    assert_eq!(Markup::for_name("a.csv"), None);
    assert_eq!(Markup::for_name(".md"), None);
}

#[test]
fn markdown_renders_every_element() {
    let doc = markdown::render(ALL_MARKDOWN);
    let blocks = &doc.blocks;
    assert!(
        matches!(&blocks[0], Block::Heading { level: 1, text } if text == &[Inline::Text { text: "Title".into(), style: Style::empty() }]),
        "{:?}",
        blocks[0]
    );
    let Block::Paragraph(inlines) = &blocks[1] else {
        panic!("{:?}", blocks[1]);
    };
    assert!(inlines.iter().any(|i| matches!(i, Inline::Text { text, style } if text == "emphasis" && *style == Style::ITALIC)));
    assert!(inlines.iter().any(
        |i| matches!(i, Inline::Text { text, style } if text == "strong" && *style == Style::BOLD)
    ));
    assert!(inlines.iter().any(|i| matches!(i, Inline::Text { text, style } if text == "struck" && *style == Style::STRIKETHROUGH)));
    assert!(inlines.iter().any(
        |i| matches!(i, Inline::Text { text, style } if text == "code" && *style == Style::CODE)
    ));
    assert!(inlines.iter().any(|i| matches!(i, Inline::Link { text, href } if text == "link" && href == "https://example.org/page")));
    assert!(inlines.iter().any(|i| matches!(i, Inline::Break)));
    assert!(
        inlines
            .iter()
            .any(|i| matches!(i, Inline::Text { text, .. } if text.contains("Soft break here"))),
        "{inlines:?}"
    );
    assert!(matches!(&blocks[2], Block::Heading { level: 2, .. }));
    let Block::List {
        ordered: false,
        items,
        ..
    } = &blocks[3]
    else {
        panic!("{:?}", blocks[3]);
    };
    assert_eq!(items.len(), 2);
    assert!(
        items[1]
            .iter()
            .any(|b| matches!(b, Block::List { ordered: false, items, .. } if items.len() == 1)),
        "nested: {:?}",
        items[1]
    );
    assert!(
        matches!(&blocks[4], Block::List { ordered: true, start: 3, items } if items.len() == 2),
        "{:?}",
        blocks[4]
    );
    let Block::List { items, .. } = &blocks[5] else {
        panic!("{:?}", blocks[5]);
    };
    assert!(
        matches!(&items[0][0], Block::Paragraph(p) if matches!(&p[0], Inline::Text { text, .. } if text == "[x] done")),
        "{:?}",
        items[0]
    );
    assert!(
        matches!(&blocks[6], Block::Quote(inner) if inner.len() == 1),
        "{:?}",
        blocks[6]
    );
    assert!(
        matches!(&blocks[7], Block::Code { language: Some(l), text } if l == "rust" && text == "fn main() {}"),
        "{:?}",
        blocks[7]
    );
    assert!(
        matches!(&blocks[8], Block::Code { language: None, text } if text == "indented code"),
        "{:?}",
        blocks[8]
    );
    let Block::Table { header, rows } = &blocks[9] else {
        panic!("{:?}", blocks[9]);
    };
    assert_eq!(header.len(), 2);
    assert_eq!(rows.len(), 2);
    assert!(matches!(&rows[1][1][0], Inline::Text { text, .. } if text == "4"));
    assert!(
        matches!(&blocks[10], Block::Image(image) if image.alt == "Alt text" && image.source == "picture.png" && image.data.is_none()),
        "{:?}",
        blocks[10]
    );
    let Block::Paragraph(inlines) = &blocks[11] else {
        panic!("{:?}", blocks[11]);
    };
    assert!(
        inlines
            .iter()
            .any(|i| matches!(i, Inline::Image(image) if image.alt == "icon")),
        "{inlines:?}"
    );
    assert!(
        inlines
            .iter()
            .any(|i| matches!(i, Inline::Text { text, .. } if text.contains("<b>"))),
        "raw html stays text: {inlines:?}"
    );
    assert!(matches!(&blocks[12], Block::Rule));
    assert!(matches!(&blocks[13], Block::Heading { level: 3, .. }));
    assert_eq!(blocks.len(), 14, "{blocks:?}");
}

#[test]
fn odd_markup_renders_without_panics() {
    for text in [
        "",
        "#",
        "- ",
        "1.",
        "> > >",
        "| a |\n|",
        "```\nunterminated",
        "![]()",
        "[]()",
        "***",
        "<div><p>unclosed",
        "</p></li></ul></table>",
        "<table><td>cell without row</td></table>",
        "<ul>text outside items<li>a<ul><li>b</ul></ul>",
        "<pre><code class=\"language-rs\">let x = 1;</code>",
        "<a href=\"javascript:alert(1)\">x</a><img src=\"\"><img alt=\"only alt\">",
        "<!-- open comment",
        "<b><i>crossed</b></i>",
        "a < b && c > d",
        "<script>never</script>after<style>.x{}</style>",
    ] {
        let md = markdown::render(text);
        let html = html::render(text);
        assert!(md.blocks.len() < 100 && html.blocks.len() < 100, "{text}");
    }
}

const SAMPLE_HTML: &str = "<!DOCTYPE html><html><head><title>Nope</title><style>p{color:red}</style><script>alert(1)</script></head><body><h1>Heading &amp; more</h1><p>First <b>bold</b> and <em>italic</em> with a <a href=\"docs/a.html\">link</a> and <a href=\"javascript:x\">unsafe</a>.<br>Second line</p><ul><li>one</li><li>two<ol start=\"5\"><li>five</li></ol></li></ul><blockquote><p>quoted</p></blockquote><pre><code class=\"language-rust\">fn x() {}\n</code></pre><table><tr><th>H1</th><th>H2</th></tr><tr><td>a</td><td>b &lt; c</td></tr></table><div><img src=\"pic%20one.png\" alt=\"A picture\"></div><p>Text <img src=\"http://x/y.png\" alt=\"remote\"> inline</p><hr><section>Loose text</section></body></html>";

#[test]
fn html_renders_sanitised() {
    let doc = html::render(SAMPLE_HTML);
    let blocks = &doc.blocks;
    assert!(
        matches!(&blocks[0], Block::Heading { level: 1, text } if matches!(&text[0], Inline::Text { text, .. } if text == "Heading & more")),
        "{:?}",
        blocks[0]
    );
    let Block::Paragraph(inlines) = &blocks[1] else {
        panic!("{:?}", blocks[1]);
    };
    assert!(inlines.iter().any(
        |i| matches!(i, Inline::Text { text, style } if text == "bold" && *style == Style::BOLD)
    ));
    assert!(inlines.iter().any(
        |i| matches!(i, Inline::Text { text, style } if text == "italic" && *style == Style::ITALIC)
    ));
    assert!(inlines.iter().any(
        |i| matches!(i, Inline::Link { text, href } if text == "link" && href == "docs/a.html")
    ));
    assert!(
        inlines
            .iter()
            .any(|i| matches!(i, Inline::Text { text, .. } if text.contains("unsafe"))),
        "unsafe link kept as text: {inlines:?}"
    );
    assert!(
        !inlines
            .iter()
            .any(|i| matches!(i, Inline::Link { href, .. } if href.starts_with("javascript")))
    );
    assert!(inlines.iter().any(|i| matches!(i, Inline::Break)));
    let Block::List {
        ordered: false,
        items,
        ..
    } = &blocks[2]
    else {
        panic!("{:?}", blocks[2]);
    };
    assert_eq!(items.len(), 2);
    assert!(
        items[1].iter().any(|b| matches!(
            b,
            Block::List {
                ordered: true,
                start: 5,
                ..
            }
        )),
        "{:?}",
        items[1]
    );
    assert!(matches!(&blocks[3], Block::Quote(_)));
    assert!(
        matches!(&blocks[4], Block::Code { language: Some(l), text } if l == "rust" && text == "fn x() {}"),
        "{:?}",
        blocks[4]
    );
    let Block::Table { header, rows } = &blocks[5] else {
        panic!("{:?}", blocks[5]);
    };
    assert_eq!(header.len(), 2);
    assert_eq!(rows.len(), 1);
    assert!(
        matches!(&rows[0][1][0], Inline::Text { text, .. } if text == "b < c"),
        "{:?}",
        rows[0]
    );
    assert!(
        matches!(&blocks[6], Block::Image(image) if image.alt == "A picture" && image.source == "pic%20one.png"),
        "{:?}",
        blocks[6]
    );
    let Block::Paragraph(inlines) = &blocks[7] else {
        panic!("{:?}", blocks[7]);
    };
    assert!(
        inlines
            .iter()
            .any(|i| matches!(i, Inline::Image(image) if image.source == "http://x/y.png"))
    );
    assert!(matches!(&blocks[8], Block::Rule));
    assert!(
        matches!(&blocks[9], Block::Paragraph(p) if matches!(&p[0], Inline::Text { text, .. } if text == "Loose text")),
        "{:?}",
        blocks[9]
    );
    assert_eq!(blocks.len(), 10, "{blocks:?}");
    let flat = format!("{doc:?}");
    assert!(
        !flat.contains("alert") && !flat.contains("color:red") && !flat.contains("Nope"),
        "{flat}"
    );
}

#[test]
fn relative_sources_stay_inside_the_folder() {
    assert_eq!(
        relative_source("pic%20one.png?x=1#top").as_deref(),
        Some("pic one.png")
    );
    assert_eq!(
        relative_source("sub/pic.png").as_deref(),
        Some("sub/pic.png")
    );
    assert_eq!(relative_source("./pic.png").as_deref(), Some("./pic.png"));
    assert_eq!(relative_source("../pic.png"), None);
    assert_eq!(relative_source("/etc/passwd"), None);
    assert_eq!(relative_source("https://x/y.png"), None);
    assert_eq!(relative_source("data:image/png;base64,AAAA"), None);
    assert_eq!(relative_source(""), None);
    assert_eq!(percent_decode("a%2Fb%zz"), "a/b%zz");
}

#[test]
fn markdown_renders_by_default_and_the_toggle_shows_the_highlighted_source() {
    english();
    let mut doc = MarkupDoc::new("README.md", b"# Hi\n\nText\n", false, Some(12))
        .unwrap_or_else(|| panic!("a Markdown document"));
    assert_eq!(doc.markup(), Markup::Markdown);
    assert_eq!(doc.text(), "# Hi\n\nText\n");
    assert!(doc.rendered(), "on for a newly shown file");
    assert_eq!(doc.controls(), [rendered_control(true)]);
    let Some(Content::Document(rendered)) = doc.content() else {
        panic!("no content");
    };
    assert!(matches!(
        &rendered.blocks[0],
        Block::Heading { level: 1, .. }
    ));
    assert_eq!(doc.document().blocks.len(), 2);
    // The source is always there for the pane that shows no documents:
    // highlighted by the code previewer's syntax for Markdown.
    let Frame::Text(block) = doc.render(0, req()).unwrap_or_else(|e| panic!("{e}")) else {
        panic!("not text");
    };
    assert_eq!(block.text, "# Hi\n\nText\n");
    assert_eq!(block.language.as_deref(), Some("Markdown"));
    assert!(!block.spans.is_empty(), "the source is highlighted");
    // The text layer carries the raw source for Copy and find.
    assert_eq!(
        doc.text_layer().map(|l| l.pages[0].as_str()),
        Some("# Hi\n\nText\n")
    );
    // Off: no content, the pane shows the source.
    doc.set_control(RENDERED, ControlValue::Bool(false))
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(!doc.rendered());
    assert!(doc.content().is_none());
    assert_eq!(doc.controls(), [rendered_control(false)]);
    doc.set_control(RENDERED, ControlValue::Bool(true))
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(matches!(doc.content(), Some(Content::Document(_))));
    assert!(doc.set_control(RENDERED, ControlValue::Pressed).is_err());
    assert!(
        doc.set_control(ControlId("nope"), ControlValue::Pressed)
            .is_err()
    );
    assert!(doc.transport().is_none());
    assert_eq!(doc.pages(), None);
    // Sections and status name the format.
    let sections = doc.sections();
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].title.key(), "preview-markup-file-info");
    assert_eq!(
        sections[0].rows[0],
        ("Format".to_owned(), "Markdown".to_owned())
    );
    assert!(
        sections[0]
            .rows
            .iter()
            .any(|(k, v)| k == "Blocks" && v == "2")
    );
    assert!(
        sections[0]
            .rows
            .iter()
            .any(|(k, v)| k == "Size" && v == "12 B")
    );
    assert_eq!(doc.status(), ["Markdown", "UTF-8", "3 lines"]);
    assert!(format!("{doc:?}").contains("Markdown"));
    assert!(MarkupDoc::new("main.rs", b"fn main() {}", false, None).is_none());
}

#[test]
fn html_renders_by_default_and_offers_pretty_print_on_the_source() {
    let mut doc = MarkupDoc::new("page.html", b"<p>x</p><p>y</p>", false, None)
        .unwrap_or_else(|| panic!("an HTML document"));
    assert_eq!(doc.markup(), Markup::Html);
    assert!(matches!(doc.content(), Some(Content::Document(d)) if d.blocks.len() == 2));
    assert_eq!(
        doc.controls(),
        [rendered_control(true)],
        "only the Rendered toggle while rendered"
    );
    doc.set_control(RENDERED, ControlValue::Bool(false))
        .unwrap_or_else(|e| panic!("{e}"));
    let controls = doc.controls();
    assert_eq!(controls.len(), 2, "{controls:?}");
    assert!(matches!(
        &controls[1],
        PreviewControl::Toggle {
            id: ext_preview_code::PRETTY,
            on: false,
            ..
        }
    ));
    doc.set_control(ext_preview_code::PRETTY, ControlValue::Bool(true))
        .unwrap_or_else(|e| panic!("{e}"));
    let Frame::Text(block) = doc.render(0, req()).unwrap_or_else(|e| panic!("{e}")) else {
        panic!("not text");
    };
    assert_eq!(block.text, "<p>\n  x\n</p>\n<p>\n  y\n</p>");
    assert_eq!(doc.status()[0], "HTML");
}

#[test]
fn open_reads_the_images_of_the_folder_and_nothing_else() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    std::fs::create_dir(dir.path().join("img")).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(dir.path().join("img").join("a b.png"), b"\x89PNG fake")
        .unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(dir.path().join("secret.txt"), b"outside").unwrap_or_else(|e| panic!("{e}"));
    let sub = dir.path().join("docs");
    std::fs::create_dir(&sub).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(sub.join("local.png"), b"\x89PNG local").unwrap_or_else(|e| panic!("{e}"));
    let md = sub.join("page.md");
    std::fs::write(
        &md,
        "![local](local.png)\n\n![up](../img/a%20b.png)\n\n![missing](nope.png)\n\n![web](https://example.org/x.png)\n",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(platform::Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let provider: Arc<dyn Provider> = Arc::new(vfs_local::LocalProvider::new(fake));
    let loc = Location::new(vfs_local::PROVIDER_ID, platform::paths::from_path(&md));
    let doc = runtime::block_on(MarkdownPreviewer.open(&loc, provider, CancelToken::new()))
        .unwrap_or_else(|e| panic!("{e}"));
    let Some(Content::Document(document)) = doc.content() else {
        panic!("no document");
    };
    let images: Vec<&Image> = document
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Image(image) => Some(image),
            _ => None,
        })
        .collect();
    assert_eq!(images.len(), 4, "{:?}", document.blocks);
    assert_eq!(
        images[0].data.as_deref(),
        Some(&b"\x89PNG local"[..]),
        "a file next to the document"
    );
    assert!(images[1].data.is_none(), "no parent steps");
    assert!(images[2].data.is_none(), "missing files stay empty");
    assert!(images[3].data.is_none(), "no network");
    assert_eq!(doc.status()[0], "Markdown");
}

#[test]
fn open_refuses_a_name_that_is_no_markup_and_html_opens_too() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let html = dir.path().join("page.html");
    std::fs::write(&html, "<h1>Hi</h1>").unwrap_or_else(|e| panic!("{e}"));
    let other = dir.path().join("notes.txt");
    std::fs::write(&other, "plain").unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(platform::Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let provider: Arc<dyn Provider> = Arc::new(vfs_local::LocalProvider::new(fake));
    let at = |path: &std::path::Path| {
        Location::new(vfs_local::PROVIDER_ID, platform::paths::from_path(path))
    };
    let doc = runtime::block_on(HtmlPreviewer.open(
        &at(&html),
        Arc::clone(&provider),
        CancelToken::new(),
    ))
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(matches!(doc.content(), Some(Content::Document(d)) if d.blocks.len() == 1));
    assert!(
        runtime::block_on(HtmlPreviewer.open(&at(&other), provider, CancelToken::new())).is_err()
    );
}

#[test]
fn the_extension_registers_three_previewers_under_one_id() {
    let mut registry = Registry::new();
    registry
        .load(&MarkupPreview::new())
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(registry.previewers().len(), 3);
    assert!(registry.previewers().iter().all(|p| p.id() == ID));
    assert_eq!(registry.extensions(), &[ID]);
    assert_eq!(MarkupPreview::default().manifest().name, "Markup preview");
}

/// The text of a run of inlines, a break as `|`, a picture as `[source]`.
fn plain(inlines: &[Inline]) -> String {
    inlines
        .iter()
        .map(|inline| match inline {
            Inline::Text { text, .. } => text.clone(),
            Inline::Link { text, href } => format!("<{text}>({href})"),
            Inline::Image(image) => format!("[{}]", image.source),
            Inline::Break => "|".to_owned(),
        })
        .collect()
}

/// The blocks on one line each, for comparing.
fn outline(blocks: &[Block]) -> Vec<String> {
    blocks
        .iter()
        .map(|block| match block {
            Block::Heading { level, text } => format!("h{level} {}", plain(text)),
            Block::Paragraph(text) => format!("p {}", plain(text)),
            Block::List { items, .. } => {
                let items: Vec<String> = items.iter().map(|i| outline(i).join("; ")).collect();
                format!("list {}", items.join(" / "))
            }
            Block::Code { text, .. } => format!("code {text}"),
            Block::Quote(blocks) => format!("quote {}", outline(blocks).join("; ")),
            Block::Table { header, rows } => {
                let row = |row: &Vec<Vec<Inline>>| {
                    let cells: Vec<String> = row.iter().map(|cell| plain(cell)).collect();
                    cells.join(" , ")
                };
                let rows: Vec<String> = rows.iter().map(row).collect();
                format!("table {} : {}", row(header), rows.join(" / "))
            }
            Block::Image(image) => format!("image {}", image.source),
            Block::Rule => "rule".to_owned(),
        })
        .collect()
}

/// What of a page of HTML shows, block by block.
fn shown(text: &str) -> Vec<String> {
    outline(&html::render(text).blocks)
}

#[test]
fn a_table_with_text_or_blocks_of_its_own_ends_and_loses_nothing() {
    // Each of these filled the memory or dropped what is in it.
    assert_eq!(shown("<table>stray"), ["p stray"]);
    assert_eq!(
        shown("<table><caption>Sizes</caption><tr><td>a</td></tr></table><p>after</p>"),
        ["p Sizes", "table  : a", "p after"]
    );
    assert_eq!(
        shown(
            "<table><tr><td>a<ul><li>x</li><li>y</li></ul></td>\n<td> <p>b</p> <p>c</p> </td></tr></table>after"
        ),
        ["table  : a|• x|• y , b|c", "p after"]
    );
    assert_eq!(
        shown(
            "<table><tr><td><table><tr><td>in</td><td>ner</td></tr></table></td><td>b</td></tr></table>after"
        ),
        ["table  : in|ner , b", "p after"]
    );
    assert_eq!(
        shown("<table><tr><td><h2>T</h2><hr><pre>x\ny</pre><blockquote>q</blockquote>"),
        ["table  : T|x|y|q"]
    );
}

#[test]
fn an_end_without_a_start_loses_nothing() {
    assert_eq!(shown("a</ul>b"), ["p a", "p b"]);
    assert_eq!(
        shown("a</table>b</blockquote>c</li>d"),
        ["p ab", "p c", "p d"]
    );
    assert_eq!(
        shown("<ul><li>a<li>b<ul><li>c</ul></ul>d"),
        ["list p a / p b; list p c", "p d"]
    );
    assert_eq!(
        shown("<ul><li>a</li><ul><li>b</li></ul></ul>"),
        ["list p a; list p b"]
    );
}

#[test]
fn a_tag_that_is_its_own_end_ends() {
    assert_eq!(
        shown("<p>one</p><video src=\"a\"/><p>two</p><script src='x'/>three"),
        ["p one", "p two", "p three"]
    );
    let document = html::render("<i/>x<a id=\"p1\"/>y");
    let Some(Block::Paragraph(text)) = document.blocks.first() else {
        panic!("{document:?}");
    };
    assert!(
        matches!(&text[..], [Inline::Text { text, style }] if text == "xy" && style.is_empty()),
        "{text:?}"
    );
    assert_eq!(shown("<a href=docs/>d</a>"), ["p <d>(docs/)"]);
}

#[test]
fn a_picture_in_a_link_or_a_drawing_shows() {
    assert_eq!(
        shown("<a href=\"big.jpg\"><img src=\"small.jpg\" alt=\"s\"/></a>"),
        ["image small.jpg"]
    );
    assert_eq!(
        shown("<a href=\"b\">see <img src=\"s.jpg\"> here</a>"),
        ["p <see >(b)[s.jpg]< here>(b)"]
    );
    // One on the web is not read, so the link keeps its text.
    assert_eq!(
        shown("<a href=\"b\"><img src=\"https://x.example/s.svg\" alt=\"badge\"></a>"),
        ["p <badge>(b)"]
    );
    assert_eq!(
        shown(
            "<svg viewBox=\"0 0 1 1\"><text>no</text><image xlink:href=\"c.jpg\"/></svg><p>a</p>"
        ),
        ["image c.jpg", "p a"]
    );
}

#[test]
fn no_file_nests_or_breaks_without_end() {
    /// The deepest nesting of the blocks.
    fn depth(blocks: &[Block]) -> usize {
        blocks
            .iter()
            .map(|block| match block {
                Block::Quote(blocks) => 1 + depth(blocks),
                Block::List { items, .. } => {
                    1 + items.iter().map(|item| depth(item)).max().unwrap_or(0)
                }
                _ => 0,
            })
            .max()
            .unwrap_or(0)
    }
    let deep = |tag: &str| {
        html::render(&format!(
            "{}x{}<p>after",
            format!("<{tag}>").repeat(50_000),
            format!("</{tag}>").repeat(50_000)
        ))
    };
    for tag in ["blockquote", "ul", "table", "td"] {
        let document = deep(tag);
        assert!(depth(&document.blocks) <= 40, "{tag}");
        assert_eq!(
            outline(&document.blocks).last().map(String::as_str),
            Some("p after"),
            "{tag}"
        );
    }
    assert!(depth(&deep("li").blocks) <= 40);
    let quoted = markdown::render(&format!("{} x", ">".repeat(5000)));
    assert!(depth(&quoted.blocks) <= 40);
    // This took minutes.
    assert_eq!(shown(&format!("{}x", "<br>".repeat(250_000))), ["p x"]);
}

#[test]
fn the_address_of_a_link_is_not_written_without_end() {
    // Twenty gigabytes, if each picture had the address again.
    let long = format!(
        "<p><a href=\"{}\">{}</a></p>",
        "h".repeat(500_000),
        "<img src=a>x".repeat(40_000)
    );
    let document = html::render(&long);
    assert!(!format!("{document:?}").contains("hhh"));
    let many = format!(
        "<p><a href=\"{}\">{}</a></p>",
        "h".repeat(2000),
        "<img src=a alt=b>x".repeat(40_000)
    );
    let document = html::render(&many);
    assert_eq!(document.text().len(), 80_000);
    assert!(format!("{document:?}").len() < 8_000_000);
}

#[test]
fn a_head_without_an_end_leaves_the_page() {
    let body = "<body><h1>One</h1><p>two</p>";
    for head in [
        "<head><meta charset=utf-8><link rel=x href=y><title>No</title><style>p{}</style>",
        "<head><title>No</title><script>'<p>no</p>'</script></head>",
        "<html><head/>",
        "<HEAD>",
    ] {
        assert_eq!(shown(&format!("{head}{body}")), ["h1 One", "p two"]);
    }
    // Nor does one that goes on without a body.
    let rest = "<head><base href=x><title>No</title><p>one<head><title>No</title></head><p>two";
    assert_eq!(shown(rest), ["p one", "p two"]);
    // The body of a mail that is quoted does not end the head of the answer.
    let quoted = "<head><style>p{}</style><div>a</div><blockquote><body><p>b</blockquote>";
    assert_eq!(shown(quoted), ["p a", "quote p b"]);
    // What a head holds that no reader knows, or that is broken, stays out.
    for head in [
        "<title>I <3 Rust</title>",
        "<title>If a < b</title>",
        "<title>No",
        "<noscript><link href=x>",
        "<xml><w:View>Normal</w:View></xml>",
    ] {
        for end in ["</head><body>", "<body>", "</head>"] {
            assert_eq!(shown(&format!("<head>{head}{end}<p>two")), ["p two"]);
        }
    }
}

#[test]
fn a_link_with_nothing_to_show_shows_no_address() {
    let long = "https://track.example/ls?u=AAAA";
    for nothing in [
        "",
        " ",
        "<img src=\"https://x.example/p.gif\">",
        "<img alt=\"\">",
    ] {
        let html = format!("<p>a <a href=\"{long}\">{nothing}</a>b</p>");
        assert_eq!(
            shown(&html),
            [if nothing == " " { "p a  b" } else { "p a b" }]
        );
        let list = format!("<ul><a href=\"{long}\">{nothing}</a></ul>");
        assert_eq!(shown(&list), [""; 0]);
        let cell = format!("<table><tr><td><a href=\"{long}\">{nothing}</a><td>b</table>");
        assert_eq!(table(&cell), ["", "|b"]);
    }
    // Two words stay two.
    assert_eq!(shown("a<a href=b> </a>c"), ["p a c"]);
    let markdown = |text: &str| outline(&super::markdown::render(text).blocks);
    assert_eq!(markdown("[](b)"), [""; 0]);
    assert_eq!(markdown("[![](//x.example/i.png)](b)"), [""; 0]);
    for picture in ["i.png", "attachment:i.png"] {
        let text = format!("[![]({picture})](b)");
        assert_eq!(markdown(&text), [format!("image {picture}")]);
    }
    assert_eq!(shown("<a href=b>c</a>"), ["p <c>(b)"]);
    // Neither does the line, the item or the quotation it stood in alone.
    let link = "<a href=b><img src=\"https://x.example/i.png\"></a>";
    for (html, expected) in [
        ("a<br>{}<br> {} <br>b", vec!["p a|b"]),
        ("a<br> {} b", vec!["p a|b"]),
        ("a<br><br>{}b", vec!["p a||b"]),
        ("a<br>{}<br><br>b", vec!["p a||b"]),
        ("a<ul><li>{}</li><li><div>{}</div></li></ul>", vec!["p a"]),
        ("<ul><li>{}<li>a<li></ul>", vec!["list p a / "]),
        ("<ol><li>{}<li>a</ol>", vec!["list  / p a"]),
        ("<blockquote><ul><li>{}</ul></blockquote>", vec![]),
        ("<blockquote>{}<p>a</blockquote>", vec!["quote p a"]),
        ("{} <img src=x.png>", vec!["image x.png"]),
        (
            "<ul><li><blockquote><div><br></div></blockquote></ul>",
            vec![],
        ),
        (
            "<a href=b><ul><li><img src=//x/y.png><li>two</ul></a>",
            vec!["list p <two>(b)"],
        ),
    ] {
        assert_eq!(shown(&html.replace("{}", link)), expected, "{html}");
    }
}

#[test]
fn a_link_around_a_block_is_the_link_of_its_text() {
    assert_eq!(
        shown("<a href=b><h2>Read</h2></a><p>c"),
        ["h2 <Read>(b)", "p c"]
    );
    assert_eq!(
        shown("a <a href=b> <div><p>Read</p>more</div></a>"),
        ["p a", "p <Read>(b)", "p more"]
    );
    assert_eq!(
        shown("<ul><li><a href=b><p>c</p></a></ul>"),
        ["list p <c>(b)"]
    );
    let cell = "<table><tr><td><a href=b><p>Read</p></a><td>c</table>";
    assert_eq!(table(cell), ["", "<Read>(b)|c"]);
    let after = "<a href=b><pre>c</a></pre><p>d";
    assert_eq!(shown(after), ["code c", "p d"]);
    let around = "<a href=b><table><tr><td>Read</td><td>c</td></tr></table></a>";
    assert_eq!(table(around), ["", "<Read>(b)|c"]);
    // Nor does a cell with nothing to show end it.
    for spacer in ["<td></td>", "<td><img src=//x/y.png></td></tr><tr>"] {
        let around = format!("<a href=b><table><tr>{spacer}<td>Read</table></a>");
        assert!(table(&around).concat().ends_with("<Read>(b)"), "{around}");
    }
    let own = "<table><tr><td><a href=b></td><td>c</table>";
    assert_eq!(table(own), ["", "|c"]);
    let list = "<table><tr><td><a href=b><ul><li><p>Read</p></ul></a></table>";
    assert_eq!(table(list), ["", "• |<Read>(b)"]);
}

#[test]
fn many_links_with_nothing_to_show_after_a_long_space_are_fast() {
    let half = 256 * 1024;
    let spaces = " ".repeat(half);
    let links = "<a href=x>".repeat(half / 10);
    let started = std::time::Instant::now();
    let html = format!("a<br><img alt=\"{spaces}b\">{links}");
    assert_eq!(super::html::render(&html).blocks.len(), 1);
    let text = format!("a\\\n`{spaces}b`{}", "[](x)".repeat(half / 5));
    assert_eq!(super::markdown::render(&text).blocks.len(), 1);
    let took = started.elapsed();
    assert!(took < std::time::Duration::from_secs(5), "{took:?}");
}

/// The rows of the only table in `html`, its header first.
fn table(html: &str) -> Vec<String> {
    let mut document = super::html::render(html);
    let Some(Block::Table { header, rows }) = document.blocks.pop() else {
        panic!("no table: {html}")
    };
    let row = |cells: &Vec<Vec<Inline>>| {
        let cells: Vec<String> = cells.iter().map(|cell| plain(cell)).collect();
        cells.join("|")
    };
    std::iter::once(&header).chain(&rows).map(row).collect()
}

#[test]
fn every_cell_of_a_table_stands_in_its_column() {
    // An index of two levels, as pandas writes it.
    assert_eq!(
        table(
            r#"<style>a > b { c: "d }</style><table border="1"><thead><tr><th></th><th></th><th>sales</th></tr><tr><th>region</th><th>year</th><th></th></tr></thead>
            <tbody><tr><th rowspan="2" valign="top">N</th><th>2024</th><td>1</td></tr>
            <tr><th>2025</th><td>2</td></tr><tr><th>S</th><th>2024</th><td>3</td></tr></tbody></table>"#
        ),
        ["||sales", "region|year|", "N|2024|1", "|2025|2", "S|2024|3"]
    );
    // Columns of two levels.
    assert_eq!(
        table(
            "<table><thead><tr><th></th><th colspan='2'>sales</th><th COLSPAN=2>cost</th></tr><tr><th>year</th><th>1</th><th>2</th><th>1</th><th>2</th></tr></thead></table>"
        ),
        ["|sales||cost", "year|1|2|1|2"]
    );
    // Both at once, rows without end tags, and nothing after the last cell.
    assert_eq!(
        table(
            "<table><tr><th>a<th>b<th>c<th>d<tr><td>1<td rowspan=2 colspan=2>2<td>3<tr><td>4<td>5<tr><td colspan='100%'>6<tr><td>7<td>8"
        ),
        ["a|b|c|d", "1|2||3", "4|||5", "6", "7|8"]
    );
    // A row all of whose places are taken counts; a cell may reach to the
    // end of its part of the table, and none further.
    assert_eq!(
        table(
            "<table><thead><tr><th rowspan=9>a<th>b</thead><tbody><tr><td rowspan=3>1<td>2<tr></tr><tr><td>3<tr><td>4<td>5</tbody><tr><td rowspan=0>6<td>7<tr><td>8<tr><td>9<tfoot><tr><td>10</table>"
        ),
        ["a|b", "1|2", "|3", "4|5", "6|7", "|8", "|9", "10"]
    );
    // Two cells over the same place: the one that reaches further counts.
    assert_eq!(
        table(
            "<table><tr><td>a<td rowspan=5>b<tr><td colspan=2 rowspan=2>c<td>d<tr><td>e<tr><td>f<td>g</table>"
        ),
        ["", "a|b", "c||d", "||e", "f||g"]
    );
    // Only the columns that a cell begins in are there.
    assert_eq!(
        table(
            "<table><tr><td colspan=11>a<td>b<tr><td colspan=6>c<td colspan=6>d<tr><td colspan=12>e"
        ),
        ["", "a||b", "c|d", "e"]
    );
    assert_eq!(
        table("<table><tr><th colspan=12>a<th colspan=12>b<tr><td colspan=12>c<td>d"),
        ["a|b", "c|d"]
    );
    // A table in a cell has no columns, and neither has a comment.
    assert_eq!(
        table(
            "<table><tr><td data-colspan=2 title='colspan'>1<table><tr><td rowspan=2 colspan=3>x</table><td>2<!-- <td colspan=4>' --><tr><td>3"
        ),
        ["", "1|x|2", "3"]
    );
}

#[test]
fn a_file_does_not_decide_how_many_empty_cells_a_table_gets() {
    let count = |html: &str| {
        let document = super::html::render(html);
        let cells = document.blocks.iter().map(|block| match block {
            Block::Table { header, rows } => {
                let rows = std::iter::once(header).chain(rows).flatten();
                rows.filter(|cell| cell.is_empty()).count()
            }
            _ => 0,
        });
        cells.sum::<usize>()
    };
    let row = "<tr><td colspan=1000000000 rowspan=99999999999999999999>a<td>b";
    assert_eq!(count(&format!("<table>{row}")), 0);
    // A thousand columns that are taken in every row.
    let wide = format!(
        "<table><tr><td colspan=999 rowspan=0>a{}",
        "<tr><td>b".repeat(200_000)
    );
    assert!(count(&wide) <= 50_000);
    let deep = format!(
        "<table>{}",
        "<tr><td rowspan=9 colspan=9>a<td>b".repeat(50_000)
    );
    assert!(count(&deep) <= 50_000);
    // Nor do many small ones, each rendered by itself, get much.
    let small = format!(
        "<table><tr><td rowspan=0 colspan=999>a{}",
        "<tr><td>b".repeat(50)
    );
    assert!(count(&small) <= small.len());
    let many = "<table><tr><td>a<td colspan=900>b<td>c</table>".repeat(1000);
    assert!(count(&many) <= 50_000);
}
