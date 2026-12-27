use std::path::Path;
use std::time::{Duration, Instant};

use ext::Inline;
use serde_json::{Value, json};
use types::{Attrs, EntryId, ProviderId, VPath};

use super::*;

/// A PNG of one pixel.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

/// Puts the plugin's own texts in, as loading it does.
fn texts() {
    Registry::new()
        .load(&NotebookPreview::new())
        .unwrap_or_else(|e| panic!("{e}"));
}

fn open_bytes(bytes: Vec<u8>) -> NotebookDoc {
    texts();
    NotebookDoc::open(bytes, None, &CancelToken::new()).unwrap_or_else(|e| panic!("{e}"))
}

/// A notebook of version 4 with these cells.
fn notebook(cells: &Value) -> Value {
    json!({
        "cells": cells,
        "metadata": {
            "kernelspec": {"display_name": "Python 3 (ipykernel)", "language": "python", "name": "python3"},
            "language_info": {"name": "python", "version": "3.11.4", "codemirror_mode": {"name": "ipython"}}
        },
        "nbformat": 4,
        "nbformat_minor": 5
    })
}

fn open(cells: &Value) -> NotebookDoc {
    open_bytes(notebook(cells).to_string().into_bytes())
}

fn blocks(doc: &NotebookDoc) -> &[Block] {
    match doc.document() {
        Some(document) => &document.blocks,
        None => panic!("{:?}", doc.failure()),
    }
}

fn code(outputs: &Value) -> Value {
    json!([{"cell_type": "code", "execution_count": 1, "metadata": {}, "outputs": outputs, "source": "x"}])
}

/// The blocks of the results of a notebook of one cell.
fn results(outputs: &Value) -> Vec<Block> {
    let doc = open(&code(outputs));
    match blocks(&doc) {
        [_, _] => Vec::new(),
        [_, _, Block::Quote(results)] => results.clone(),
        other => panic!("{other:?}"),
    }
}

/// The text of the one result with this data.
fn result(data: &Value) -> String {
    let blocks = results(&json!([{"output_type": "display_data", "data": data, "metadata": {}}]));
    Document { blocks }.text()
}

/// The pictures of a document: alt text, source, and whether the bytes are
/// there.
fn pictures(doc: &NotebookDoc) -> Vec<(String, String, bool)> {
    let mut document = Document {
        blocks: blocks(doc).to_vec(),
    };
    ext_preview_markup::document::images_mut(&mut document)
        .iter()
        .map(|image| {
            (
                image.alt.clone(),
                image.source.clone(),
                image.data.is_some(),
            )
        })
        .collect()
}

/// A notebook with one of everything.
fn everything() -> Value {
    json!([
        {"cell_type": "markdown", "metadata": {}, "source": ["# The *tide*\n", "\n", "With $a_1 b_1$ and **bold**."]},
        {"cell_type": "code", "execution_count": 3, "metadata": {}, "source": ["import math\n", "print(1)"], "outputs": [
            {"output_type": "stream", "name": "stdout", "text": ["1\n", "2\n"]},
            {"output_type": "display_data", "metadata": {}, "data": {"image/png": format!("{}\n{}\n", &PNG[..40], &PNG[40..]), "text/plain": ["<Figure size 640x480 with 1 Axes>"]}},
            {"output_type": "execute_result", "execution_count": 3, "metadata": {}, "data": {
                "text/html": ["<div>\n", "<style scoped>.a { b: c }</style>\n<table border=\"1\"><thead><tr><th></th><th>port</th></tr></thead><tbody><tr><th>0</th><td>Oban</td></tr></tbody></table></div>"],
                "text/plain": "  port\n0 Oban"}}
        ]},
        {"cell_type": "code", "execution_count": null, "metadata": {}, "source": "1/0", "outputs": [
            {"output_type": "error", "ename": "ZeroDivisionError", "evalue": "division by zero", "traceback": ["\u{1b}[0;31m-----\u{1b}[0m", "\u{1b}[0;31mZeroDivisionError\u{1b}[0m: division by zero"]}
        ]},
        {"cell_type": "raw", "metadata": {}, "source": "raw *text*"}
    ])
}

#[test]
fn a_notebook_shows_its_cells_and_results_in_order() {
    let doc = open(&everything());
    let [heading, text, number, source, results, bare, _, error, raw] = blocks(&doc) else {
        panic!("{:?}", blocks(&doc));
    };
    let text_of = |block: &Block| {
        Document {
            blocks: vec![block.clone()],
        }
        .text()
    };
    assert!(matches!(heading, Block::Heading { level: 1, .. }));
    assert_eq!(text_of(text), "With $a_1 b_1$ and bold.");
    assert_eq!(text_of(number), "In [3]");
    assert_eq!(
        source,
        &Block::Code {
            language: Some("python".to_owned()),
            text: "import math\nprint(1)".to_owned()
        }
    );
    let Block::Quote(results) = results else {
        panic!("{results:?}")
    };
    let printed = Block::Code {
        language: None,
        text: "1\n2".to_owned(),
    };
    assert!(
        matches!(&results[..], [first, Block::Image(picture), Block::Table { header, rows }]
            if *first == printed && picture.data.as_ref().is_some_and(|data| data.starts_with(b"\x89PNG"))
                && header.len() == 2 && rows.len() == 1),
        "{results:?}"
    );
    assert_eq!(text_of(bare), "In [ ]");
    assert_eq!(text_of(error), "-----\nZeroDivisionError: division by zero");
    assert_eq!(text_of(raw), "raw *text*");
    assert_eq!(
        doc.status()[..3],
        ["Notebook", "Python 3", "4 cells"].map(str::to_owned)
    );
    assert_eq!(doc.status().len(), 4);
    let rows = doc.sections().remove(0).rows;
    for (key, value) in [
        ("Format", "Jupyter Notebook 4.5"),
        ("Title", "The tide"),
        ("Kernel", "Python 3 (ipykernel)"),
        ("Language", "python 3.11.4"),
        ("Cells", "4"),
    ] {
        assert!(
            rows.contains(&(key.to_owned(), value.to_owned())),
            "{key}: {rows:?}"
        );
    }
}

#[test]
fn a_notebook_without_results_or_facts_shows_its_cells() {
    let bare = |cells: &Value| open_bytes(json!({ "cells": cells }).to_string().into_bytes());
    let doc = bare(&json!([
        {"cell_type": "code", "source": "a"},
        {"cell_type": "code", "source": "b", "outputs": [], "execution_count": 7},
        {"cell_type": "code", "source": [], "outputs": []}
    ]));
    let text = Document {
        blocks: blocks(&doc).to_vec(),
    }
    .text();
    assert_eq!(text, "In [ ]\n\na\n\nIn [7]\n\nb");
    assert!(matches!(
        &blocks(&doc)[1],
        Block::Code { language: None, .. }
    ));
    assert_eq!(doc.status()[..2], ["Notebook", "3 cells"]);
    let doc = bare(&json!([]));
    assert!(matches!(blocks(&doc), [Block::Paragraph(_)]));
    assert_eq!(doc.status()[1], "0 cells");
}

#[test]
fn a_result_shows_in_the_type_that_shows_it_best() {
    let table = "<table><tr><td>a</td></tr></table>";
    let widget = "interactive output, not shown";
    let object = "<IPython.core.display.HTML object>";
    for (data, shown) in [
        // Colab adds a type of its own to every value.
        (
            json!({"text/plain": "'a'", "application/vnd.google.colaboratory.intrinsic+json": {"type": "string"}}),
            "'a'",
        ),
        (
            json!({"text/html": format!("{table}<script>x()</script>"), "text/plain": "a b", "application/vnd.dataresource+json": {}}),
            "a",
        ),
        // A grid with a table in it is still a table.
        (
            json!({"text/html": table, "application/vnd.x+json": {}}),
            "a",
        ),
        (
            json!({"application/vnd.plotly.v1+json": {"data": [1]}, "text/html": "<div id='a'></div><script>plot()</script>"}),
            widget,
        ),
        (
            json!({"application/vnd.jupyter.widget-view+json": {"model_id": "a"}, "text/plain": "IntSlider(value=3)"}),
            widget,
        ),
        (
            json!({"text/html": "<div><script>draw()</script></div>"}),
            widget,
        ),
        (
            json!({"text/html": "Trust the notebook <iframe src='x'></iframe>", "text/plain": "<folium.Map at 0x1>"}),
            widget,
        ),
        (
            json!({"application/javascript": "x()", "text/plain": object}),
            widget,
        ),
        // An estimator draws itself, and has a text that says the same.
        (
            json!({"text/html": "<style>a</style><script>b</script><pre>Ridge()</pre>", "text/plain": "Ridge()"}),
            "Ridge()",
        ),
        (
            json!({"text/html": "<b>note</b>", "text/plain": object}),
            "note",
        ),
        (
            json!({"text/html": "<b>note</b>", "text/plain": "note()"}),
            "note()",
        ),
        (json!({"text/html": "<b>a</b> < b"}), "a < b"),
        (
            json!({"text/markdown": "**so** $x_1*y*$", "text/plain": object}),
            "so $x_1*y*$",
        ),
        (
            json!({"text/latex": ["$\\displaystyle x_1^{2}$"], "text/plain": "x_1**2"}),
            "$\\displaystyle x_1^{2}$",
        ),
        (
            json!({"image/svg+xml": ["<svg/>"], "text/plain": "<graphviz.Digraph at 0x1>"}),
            "output of the type SVG, not shown",
        ),
        (
            json!({"application/pdf": "JVBERi0="}),
            "output of the type application/pdf, not shown",
        ),
        (
            json!({"image/png": "no picture", "text/plain": object}),
            "picture, not shown",
        ),
        (
            json!({"image/png": PNG, "text/html": table, "text/plain": "<Figure>\nmore"}),
            "<Figure>",
        ),
        (json!({"image/jpeg": "/9j/4AAQ", "text/plain": "a"}), "a"),
        (json!({}), ""),
        (json!([1, {"text/plain": 1}]), ""),
    ] {
        assert_eq!(result(&data), shown, "{data}");
    }
}

/// A name says nothing about an object, and a view for a page with scripts
/// and styles little.
#[test]
fn what_is_not_shown_is_named_unless_a_text_says_more() {
    let table = "<table><tr><td>a</td></tr></table>";
    let object = "<IPython.core.display.HTML object>";
    let long = "a".repeat(300 * 1024);
    for (data, shown) in [
        (
            json!({"text/html": format!("<div><pre>Ridge()</pre><b>Trust the notebook.</b><details><summary>Parameters</summary>{table}</details></div>"), "text/plain": "Ridge()"}),
            "Ridge()",
        ),
        (
            json!({"text/html": format!("<details>{table}</details>"), "text/plain": object}),
            "a",
        ),
        // A map whose page is longer than what is read of it.
        (
            json!({"text/html": format!("<span>Trust the notebook</span><iframe srcdoc=\"{long}\"></iframe>"), "text/plain": "<folium.Map at 0x1>"}),
            "interactive output, not shown",
        ),
        (
            json!({"text/html": format!("<b title='{long}'>a</b>"), "text/plain": object}),
            "output of the type HTML, not shown",
        ),
        (
            json!({"application/json": {"a": 1}, "text/plain": "<IPython.core.display.JSON object>"}),
            "output of the type application/json, not shown",
        ),
        (json!({"application/json": [1], "text/plain": "[1]"}), "[1]"),
        (
            json!({"image/gif": "R0lGODlh", "text/plain": "<IPython.core.display.Image object>"}),
            "picture, not shown",
        ),
        // What only says more about the value is no result.
        (
            json!({"application/vnd.google.colaboratory.intrinsic+json": {}, "text/plain": "<a.B at 0x1>"}),
            "<a.B at 0x1>",
        ),
    ] {
        assert_eq!(result(&data), shown, "{shown}");
    }
}

#[test]
fn a_table_with_an_index_of_levels_keeps_its_columns() {
    let html = r#"<table><thead><tr><th></th><th></th><th>sales</th></tr><tr><th>region</th><th>year</th><th></th></tr></thead>
        <tbody><tr><th rowspan="2" valign="top">N</th><th>2024</th><td>1</td></tr><tr><th>2025</th><td>2</td></tr></tbody></table>"#;
    let shown = result(&json!({"text/html": html, "text/plain": "a"}));
    assert_eq!(shown, "\t\tsales\nregion\tyear\t\nN\t2024\t1\n\t2025\t2");
}

#[test]
fn printed_text_is_one_and_without_codes() {
    let blocks = results(&json!([
        {"output_type": "stream", "name": "stderr", "text": "  0%|   |\r"},
        {"output_type": "stream", "name": "stderr", "text": [" 50%|#  |\r", "100%|###|\n"]},
        {"output_type": "stream", "name": "stdout", "text": "\u{1b}[1mdone\u{1b}[0m\r\n"},
        {"output_type": "error", "ename": "E", "evalue": "why", "traceback": []},
        {"output_type": "error", "ename": null, "evalue": 1, "traceback": null},
        {"output_type": "later"},
        "no object"
    ]));
    let texts: Vec<String> = blocks
        .into_iter()
        .map(|block| {
            Document {
                blocks: vec![block],
            }
            .text()
        })
        .collect();
    assert_eq!(texts, ["100%|###|", "done", "E: why"]);
}

#[test]
fn pictures_in_the_text_come_from_the_notebook() {
    let doc = open(&json!([{
        "cell_type": "markdown",
        "attachments": {"a b.png": {"image/png": PNG}, "e%20f.png": {"image/png": PNG}, "c.png": {"image/png": "***"}},
        "source": format!("![one](attachment:a%20b.png) and ![two](attachment:c.png) ![e](attachment:e%20f.png) ![three](attachment:d.png)\n\n![four](data:image/png;base64,{PNG})\n\n![web](https://example.org/spy.png)")
    }]));
    let shown = |alt: &str, source: &str, read| (alt.to_owned(), source.to_owned(), read);
    assert_eq!(
        pictures(&doc),
        [
            shown("one", "", true),
            shown("two", "", false),
            shown("e", "", true),
            shown("three", "", false),
            shown("four", "", true),
            shown("web", "https://example.org/spy.png", false),
        ]
    );
    assert_eq!(
        doc.status().last().map(String::as_str),
        Some("2 pictures not shown")
    );
}

#[test]
fn a_picture_in_the_text_takes_none_of_the_room_for_text() {
    let png = |size: usize| {
        let bytes = [b"\x89PNG\r\n\x1a\n".to_vec(), vec![1; size]].concat();
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes)
    };
    // As Google Colab writes one that was pasted.
    let markdown = |size| json!({"cell_type": "markdown", "source": ["Before\n", "\n", format!("![a.png](data:image/png;base64,{})\n", png(size)), "\nafter"]});
    let doc = open(&json!([markdown(300 * 1024)]));
    let shown = doc.document().map(|d| d.text()).unwrap_or_default();
    assert_eq!(shown, "Before\n\na.png\n\nafter");
    assert_eq!(pictures(&doc), [("a.png".to_owned(), String::new(), true)]);
    let doc = open(&Value::Array(vec![markdown(200 * 1024); 10]));
    assert_eq!(pictures(&doc).iter().filter(|p| p.2).count(), 10);
    assert_eq!(doc.status().len(), 4);

    // In HTML, with line breaks as older programs write them, and one that is
    // too large.
    let lines = png(300 * 1024)
        .as_bytes()
        .chunks(76)
        .fold(String::new(), |all, line| {
            all + &String::from_utf8_lossy(line) + "\n"
        });
    let html = |base64: &str| {
        let html = format!("<img src=\"data:image/png;base64,\n{base64}\"/><p>after</p>");
        open(&code(
            &json!([{"data": {"text/html": html, "text/plain": "<a.B object>"}}]),
        ))
    };
    let doc = html(&lines);
    assert_eq!(pictures(&doc), [(String::new(), String::new(), true)]);
    let doc = html(&"A".repeat(25 * 1024 * 1024));
    let shown = doc.document().map(|d| d.text()).unwrap_or_default();
    assert!(shown.ends_with("picture, not shown\n\nafter"), "{shown}");
    assert_eq!(doc.status()[4], "1 picture not shown");

    // HTML in Markdown is shown as it is written, code in full.
    let tag = format!("<img src=\"data:image/png;base64,{PNG}\" width=\"9\">");
    let doc = open(&json!([
        {"cell_type": "markdown", "source": format!("{tag}\n\n![b][1] `data:image/x`\n\n[1]: <data:image/png;base64,{PNG}>")},
        {"cell_type": "code", "source": tag}
    ]));
    let shown = doc.document().map(|d| d.text()).unwrap_or_default();
    assert_eq!(
        shown,
        format!(
            "<img src=\"data:image/png;base64,…\" width=\"9\">\n\nb data:image/x\n\nIn [ ]\n\n{tag}"
        )
    );
    assert_eq!(pictures(&doc), [("b".to_owned(), String::new(), true)]);
}

/// What the footer says of a file that shows its source.
fn refused(text: &str) -> String {
    let doc = open_bytes(text.as_bytes().to_vec());
    assert!(
        doc.document().is_none() && doc.content().is_none(),
        "{text}"
    );
    // The source is there, and nothing to switch to.
    assert_eq!(
        doc.text_layer().map(|l| l.pages.concat()).as_deref(),
        Some(text)
    );
    assert!(
        !doc.controls()
            .iter()
            .any(|c| matches!(c, PreviewControl::Toggle { id, .. } if *id == RENDERED))
    );
    let rows = doc.sections().remove(0).rows;
    assert_eq!(rows[1].1, doc.status()[1]);
    doc.status()[1].clone()
}

#[test]
fn an_old_and_a_damaged_notebook_say_so_and_show_their_source() {
    let old = r#"{"metadata": {"name": ""}, "nbformat": 3, "nbformat_minor": 0, "worksheets": [{"cells": [{"cell_type": "code", "input": "1", "outputs": []}]}]}"#;
    assert_eq!(
        refused(old),
        "source only, the notebook has the old format 3"
    );
    assert!(refused(r#"{"nbformat": 2, "worksheets": []}"#).ends_with("format 2"));
    assert!(refused(r#"{"worksheets": []}"#).ends_with("format 3"));
    let whole = serde_json::to_string_pretty(&notebook(&everything())).unwrap_or_default();
    let cut = refused(&whole[..whole.len() / 2]);
    assert!(
        cut.starts_with(
            "source only, the notebook is damaged or incomplete (it breaks off in line "
        ),
        "{cut}"
    );
    for (text, reason) in [
        ("", "it breaks off in line 1"),
        ("[]", "it has no cells"),
        ("4", "it has no cells"),
        (r#"{"nbformat": 4}"#, "it has no cells"),
        ("{\n<<<<<<< HEAD\n\"cells\": []}", "line 2, column 1"),
        (r#"{"cells": []} {}"#, "line 1, column 15"),
    ] {
        assert!(
            refused(text).ends_with(&format!("({reason})")),
            "{text}: {}",
            refused(text)
        );
    }
}

#[test]
fn json_as_python_and_careless_programs_write_it() {
    // Numbers that are none in JSON, half a character, a mark at the start.
    let text = r#"{"cells": [{"cell_type": "code", "source": "a\ud83d", "source": "b\ud83d", "outputs": [{"data": {"application/json": {"x": NaN, "y": [-Infinity, Infinity]}, "text/plain": "NaN"}}]}], "cells": 3, "metadata": null, "nbformat": 4, "cells": [{"source": "b\ud83d", "cell_type": "code", "outputs": [{"data": {"x/y": NaN, "text/plain": "NaN"}}]}]}"#;
    let doc = open_bytes([b"\xEF\xBB\xBF", text.as_bytes()].concat());
    let shown = doc.document().map(|d| d.text()).unwrap_or_default();
    assert_eq!(shown, "In [ ]\n\nb\u{FFFD}\n\nNaN");
    // Values of another kind than the format has.
    let doc = open_bytes(
        br#"{"nbformat": "4", "metadata": [1], "cells": [null, 1, "a", [2], {"cell_type": 5, "source": {"a": 1}}, {"cell_type": "code", "source": ["a", 2, ["b", null], true, 1.5], "outputs": {"a": 1}, "execution_count": -3, "attachments": "x"}]}"#
            .to_vec(),
    );
    let shown = doc.document().map(|d| d.text()).unwrap_or_default();
    assert!(shown.ends_with("In [ ]\n\nab"), "{shown}");
    assert_eq!(doc.status()[1], "6 cells");
}

#[test]
fn no_damage_makes_it_panic() {
    texts();
    let whole = notebook(&everything()).to_string().into_bytes();
    let survives = |bytes: Vec<u8>| {
        let doc = open_bytes(bytes);
        // A panic that was caught is one as well.
        let failure = doc.failure().map(ToString::to_string).unwrap_or_default();
        assert!(!failure.contains("reading it failed"), "{failure}");
        assert!(!doc.status().is_empty() && !doc.sections().is_empty());
    };
    for at in 0..whole.len() {
        if at % 5 == 0 {
            survives(whole[..at].to_vec());
        }
        let mut damaged = whole.clone();
        damaged[at] ^= 0x15;
        survives(damaged);
    }
    // Several places at once, from a fixed sequence of numbers.
    let mut seed = 409u64;
    let mut random = move |below: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        usize::try_from(seed >> 33).unwrap_or_default() % below
    };
    let signs = br#"[]{}",:\$`_*<>-0 "#;
    for _ in 0..1000 {
        let mut damaged = whole.clone();
        for _ in 0..=random(6) {
            let (at, sign) = (random(damaged.len()), signs[random(signs.len())]);
            match random(3) {
                0 => damaged[at] = sign,
                1 => damaged.insert(at, sign),
                _ => {
                    let end = damaged.len().min(at + random(40));
                    damaged.drain(at..end);
                }
            }
        }
        survives(damaged);
    }
}

/// How many parts the pane lays out.
fn parts(blocks: &[Block]) -> usize {
    let line = |text: &[Inline]| text.len();
    blocks
        .iter()
        .map(|block| match block {
            Block::Heading { text, .. } | Block::Paragraph(text) => 1 + line(text),
            Block::List { items, .. } => {
                1 + items.iter().map(|item| 1 + parts(item)).sum::<usize>()
            }
            Block::Quote(blocks) => 1 + parts(blocks),
            Block::Table { header, rows } => {
                let cells =
                    |row: &Vec<Vec<Inline>>| row.iter().map(|cell| 1 + line(cell)).sum::<usize>();
                1 + cells(header) + rows.iter().map(|row| 1 + cells(row)).sum::<usize>()
            }
            Block::Code { .. } | Block::Image(_) | Block::Rule => 1,
        })
        .sum()
}

#[test]
fn what_is_shown_is_bounded_and_says_so() {
    let start = Instant::now();
    let cut = "Cut off here, it goes on in the file.";
    let size = 20 * 1024 * 1024;
    let row = "<tr><th>1</th><td>0.25</td></tr>";
    for data in [
        json!({"text/plain": "a line of it\n".repeat(size / 13)}),
        json!({"text/plain": "a".repeat(size)}),
        json!({"text/html": format!("<table>{}</table>", row.repeat(size / row.len()))}),
        json!({"text/html": "<br>a".repeat(size / 5)}),
        json!({"text/html": format!("<table><thead><tr>{}", "<th>a".repeat(size / 5))}),
        json!({"text/html": format!("<table><tr>{}", "<td colspan=999999999 rowspan=9>a".repeat(size / 33))}),
        json!({"text/markdown": format!("|{}\n|{}\n", "a|".repeat(50_000), "-|".repeat(50_000)).repeat(200)}),
        json!({"text/markdown": "![a](data:image/png;base64,AAAA)".repeat(size / 32)}),
        json!({"text/markdown": "- a\n\n".repeat(size / 5)}),
        json!({"text/markdown": "> ".repeat(size / 2)}),
        json!({"text/latex": "$".repeat(size)}),
        json!({"text/markdown": "[".repeat(size)}),
        json!({"text/markdown": "*a _b ".repeat(size / 6)}),
        json!({"text/markdown": "![a](attachment:b) ".repeat(size / 19)}),
        json!({"text/markdown": "[a](b$x$)<c>&amp;".repeat(size / 17)}),
        json!({"text/html": "<math alttext='a'></math><td>".repeat(size / 29)}),
        json!({"text/html": "<div><li><ul>a".repeat(size / 14)}),
    ] {
        let doc = open(&code(
            &json!([{"data": data}, {"data": {"text/plain": "after"}}]),
        ));
        let document = doc.document().map(|d| d.text()).unwrap_or_default();
        let kind = data.to_string().chars().take(40).collect::<String>();
        assert!(document.contains(cut), "{kind}");
        assert!(document.ends_with("after"), "{kind}");
        assert!(document.len() < 300 * 1024, "{kind}: {}", document.len());
        assert!(
            parts(blocks(&doc)) < 7000,
            "{kind}: {}",
            parts(blocks(&doc))
        );
        assert_eq!(
            doc.sections()[0].rows.last().map(|(_, v)| v.as_str()),
            Some("the first 1 MiB shown")
        );
    }
    in_time(start);
}

/// More cells, more results, more text and more pictures than are shown.
#[test]
fn how_much_is_shown_is_bounded_and_says_so() {
    let start = Instant::now();
    let size = 20 * 1024 * 1024;
    let doc = open(&Value::Array(vec![
        json!({"cell_type": "code", "source": "a"});
        5000
    ]));
    assert_eq!(doc.status()[2], "5000 cells");
    assert_eq!(doc.status()[4], "first 1000 cells shown");
    let shown = doc.document().map(|d| d.text()).unwrap_or_default();
    assert!(shown.ends_with("The notebook goes on: 1000 of its 5000 cells are shown."));
    // Results of a line each.
    let small = vec![json!({"data": {"application/javascript": "a"}}); 100];
    let cell = json!({"cell_type": "code", "source": "a", "outputs": small});
    let doc = open(&Value::Array(vec![cell; 1000]));
    assert_eq!(doc.status()[4], "first 197 cells shown");
    let many = results(&Value::Array(vec![
        json!({"data": {"text/plain": "a"}});
        150
    ]));
    assert_eq!(many.len(), 101);
    assert!(
        Document { blocks: many }
            .text()
            .ends_with("50 more results, not shown")
    );
    let long = "word ".repeat(40 * 1024);
    let doc = open(&Value::Array(vec![
        json!({"cell_type": "markdown", "source": long});
        50
    ]));
    assert_eq!(doc.status()[4], "first 6 cells shown");
    let doc = open(&Value::Array(vec![
        json!({"cell_type": "markdown", "source": "a\n\n".repeat(1500)});
        50
    ]));
    assert!(parts(blocks(&doc)) < 21_000);
    assert!(doc.status()[4].starts_with("first "));
    let doc = open(&code(
        &json!([{"data": {"image/png": "A".repeat(25 * 1024 * 1024)}}]),
    ));
    assert_eq!(doc.status()[4], "1 picture not shown");
    let picture =
        json!({"cell_type": "code", "source": "a", "outputs": [{"data": {"image/png": PNG}}]});
    let doc = open(&Value::Array(vec![picture; 210]));
    assert_eq!(doc.status()[4], "10 pictures not shown");

    // One that is none, named again and again.
    let cell = json!({
        "cell_type": "markdown",
        "attachments": {"a": {"image/png": "A".repeat(20 * 1024 * 1024)}},
        "source": "![a](attachment:a) ".repeat(1400)
    });
    let doc = open(&json!([cell]));
    assert_eq!(doc.status()[4], "1400 pictures not shown");

    // Lists in lists: too deep for JSON where they are read, and passed over
    // elsewhere.
    let deep = "[".repeat(size);
    assert!(refused_long(&format!(r#"{{"cells": {deep}"#)).contains("damaged"));
    assert!(refused_long(&format!(r#"{{"other": {deep}"#)).contains("damaged"));
    // Small values, of which a file holds millions.
    let many = "{},".repeat(size / 3);
    let doc = open_bytes(
        format!(r#"{{"cells": [{many}{{}}], "metadata": {{"x": [{many}{{}}]}}}}"#).into_bytes(),
    );
    assert!(doc.document().is_some());

    in_time(start);
}

/// An unoptimised build on a busy machine; the limits, not the time, are what
/// the tests are for.
fn in_time(start: Instant) {
    assert!(
        start.elapsed() < Duration::from_secs(90),
        "{:?}",
        start.elapsed()
    );
}

/// As [`refused`], for a file whose source is not shown to its end.
fn refused_long(text: &str) -> String {
    let doc = open_bytes(text.as_bytes().to_vec());
    assert!(doc.document().is_none());
    doc.status()[1].clone()
}

#[test]
fn the_source_is_one_toggle_away() {
    let text = notebook(&everything()).to_string();
    let mut doc = open_bytes(text.clone().into_bytes());
    assert!(matches!(doc.content(), Some(Content::Document(_))));
    assert!(matches!(
        doc.controls()[..],
        [PreviewControl::Toggle {
            id: RENDERED,
            on: true,
            label: "Rendered",
            ..
        }]
    ));
    // *Copy* takes the file where there is a text layer.
    assert_eq!(
        doc.text_layer().map(|l| &l.pages[..]),
        Some(&[text.clone()][..])
    );
    let status = doc.status();
    doc.set_control(RENDERED, ControlValue::Bool(false))
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(doc.content().is_none());
    // The source has the controls of a JSON file.
    assert_eq!(doc.controls().len(), 2);
    let asked = RenderRequest {
        width: 100,
        height: 100,
        scale: 1.0,
        dark: false,
    };
    let Ok(Frame::Text(shown)) = doc.render(0, asked) else {
        panic!("no source")
    };
    assert_eq!(shown.text, text);
    assert_ne!(shown.spans.len(), 0);
    assert_eq!(doc.status(), status);
    doc.set_control(RENDERED, ControlValue::Bool(true))
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(doc.content().is_some());
    assert!(doc.set_control(RENDERED, ControlValue::Pressed).is_err());
}

#[test]
fn a_cancelled_and_a_huge_notebook_stop() {
    let cancel = CancelToken::new();
    cancel.cancel();
    let bytes = notebook(&everything()).to_string().into_bytes();
    assert!(matches!(
        NotebookDoc::open(bytes, None, &cancel),
        Err(Error::Cancelled)
    ));
    texts();
    let doc = NotebookDoc::open(
        b"{\"cells\": [".to_vec(),
        Some(1 << 30),
        &CancelToken::new(),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        doc.status()[1..],
        [
            "source only, the notebook is larger than 128 MiB",
            "1024.0 MiB"
        ]
    );
}

#[test]
fn a_notebook_is_known_by_name_and_content() {
    let entry = |name: &str, kind| Entry {
        id: EntryId::new(ProviderId("t"), 1),
        name: name.to_owned(),
        path: format!("/{name}").into(),
        kind,
        size: Some(1),
        created: None,
        modified: None,
        accessed: None,
        attrs: Attrs::empty(),
        mime: None,
    };
    let score =
        |name: &str, sniff: &[u8]| NotebookPreviewer.score(&entry(name, EntryKind::File), sniff);
    assert_eq!(score("a.ipynb", b"{\n \"cells\": ["), SCORE);
    assert_eq!(score("a.IPYNB", b"\xEF\xBB\xBF {\"nbformat\":4,"), SCORE);
    assert_eq!(score("a.ipynb", b""), SCORE);
    assert_eq!(score("a.ipynb", b"{}"), 0);
    assert_eq!(score("a.ipynb", b"version https://git-lfs \"cells\""), 0);
    assert_eq!(score("a.json", b"{\"cells\": ["), 0);
    assert_eq!(score("ipynb", b"{\"cells\": ["), 0);
    assert_eq!(
        NotebookPreviewer.score(&entry("a.ipynb", EntryKind::Dir), b""),
        0
    );
}

/// Opens a file as the pane does.
fn open_file(path: &Path) -> Box<dyn PreviewDoc> {
    texts();
    let platform = Arc::new(platform::Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let provider: Arc<dyn Provider> = Arc::new(vfs_local::LocalProvider::new(platform));
    let path = VPath::from(path.to_string_lossy().as_ref());
    let loc = Location::new(ProviderId::LOCAL, path);
    runtime::block_on(NotebookPreviewer.open(&loc, provider, CancelToken::new()))
        .unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn a_file_opens_with_the_pictures_beside_it() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let folder = dir.path().join("work");
    std::fs::create_dir(&folder).unwrap_or_else(|e| panic!("{e}"));
    let write = |path: &Path, bytes: &[u8]| {
        std::fs::write(path, bytes).unwrap_or_else(|e| panic!("{e}"));
    };
    write(&folder.join("map.png"), b"beside it");
    write(&dir.path().join("secret.png"), b"above it");
    let cells =
        json!([{"cell_type": "markdown", "source": "![map](map.png) ![no](../secret.png)"}]);
    let path = folder.join("a.ipynb");
    write(&path, notebook(&cells).to_string().as_bytes());
    let doc = open_file(&path);
    let Some(Content::Document(document)) = doc.content() else {
        panic!("no document")
    };
    let mut document = (*document).clone();
    let read: Vec<bool> = ext_preview_markup::document::images_mut(&mut document)
        .iter()
        .map(|image| image.data.is_some())
        .collect();
    assert_eq!(read, [true, false]);
    let there = std::fs::read_dir(&folder).map(Iterator::count);
    assert_eq!(there.ok(), Some(2), "nothing is written");
}
