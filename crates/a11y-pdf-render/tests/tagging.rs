//! Tagged PDF output: the structure tree, artifacts, links, the outline and the
//! accessibility diagnostics.
#![cfg(any(feature = "noto", feature = "dejavu"))]

use a11y_pdf_model::structure::{ElemId, StructKid, StructTree};
use a11y_pdf_render::pdf::{RenderOptions, RenderOutput, render_html};
use a11y_pdf_render::tagging::Severity;

const PNG_1X1: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

fn render(body: &str) -> RenderOutput {
    let html = format!("<!doctype html><html lang=en><title>Test</title>{body}");
    render_html(&html, &RenderOptions::default()).expect("render")
}

/// The structure tree as indented lines: type, selected attributes, and the number of
/// marked-content (`#n`) and annotation (`+n`) kids.
fn dump(out: &RenderOutput) -> String {
    let doc = a11y_pdf_model::Document::load(out.pdf.clone()).expect("load");
    let tree = doc.structure().expect("structure tree");
    let mut s = String::new();
    for kid in &tree.top_level {
        if let StructKid::Elem(id) = kid {
            dump_elem(&tree, *id, 0, &mut s);
        }
    }
    s
}

fn dump_elem(tree: &StructTree, id: ElemId, depth: usize, out: &mut String) {
    let e = tree.elem(id);
    out.push_str(&"  ".repeat(depth));
    out.push_str(&e.raw_type);
    for (name, value) in [
        ("Alt", &e.alt),
        ("Lang", &e.lang),
        ("T", &e.title),
        ("E", &e.expansion),
        ("Scope", &e.table.scope),
    ] {
        if let Some(v) = value {
            out.push_str(&format!(" {name}={v:?}"));
        }
    }
    if !e.table.headers.is_empty() {
        let headers: Vec<String> = e
            .table
            .headers
            .iter()
            .map(|h| String::from_utf8_lossy(h).into_owned())
            .collect();
        out.push_str(&format!(" Headers={headers:?}"));
    }
    if e.has_bbox {
        out.push_str(" BBox");
    }
    let mcids = e
        .kids
        .iter()
        .filter(|k| matches!(k, StructKid::Mcid { .. }))
        .count();
    let objects = e
        .kids
        .iter()
        .filter(|k| matches!(k, StructKid::Object { .. }))
        .count();
    if mcids > 0 {
        out.push_str(&format!(" #{mcids}"));
    }
    if objects > 0 {
        out.push_str(&format!(" +{objects}"));
    }
    out.push('\n');
    for kid in &e.kids {
        if let StructKid::Elem(c) = kid {
            dump_elem(tree, *c, depth + 1, out);
        }
    }
}

fn check(out: &RenderOutput) -> Vec<&'static str> {
    let doc = a11y_pdf_model::Document::load(out.pdf.clone()).expect("load");
    let report = a11y_pdf_check::check(&doc);
    let mut failed: Vec<&str> = report.failures().map(|r| r.rule).collect();
    failed.sort_unstable();
    failed
}

#[track_caller]
fn assert_pdf_ua(out: &RenderOutput) {
    assert!(out.pdf_ua, "not PDF/UA: {:?}", out.accessibility);
    assert!(out.accessibility.is_empty(), "{:?}", out.accessibility);
    assert_eq!(check(out), Vec::<&str>::new(), "{}", dump(out));
}

#[test]
fn headings_paragraphs_and_sections() {
    let out = render(
        "<h1>Title</h1><section><h2>Part <em>one</em></h2><p>Text <b>bold</b>.</p>
         Loose text<p>More</p></section><article><blockquote>Quoted</blockquote>
         <pre><code>let x;</code></pre></article><div>In a div</div>",
    );
    assert_pdf_ua(&out);
    assert_eq!(
        dump(&out),
        "Document Lang=\"en\"
  H1 T=\"Title\" #1
  Sect
    H2 T=\"Part one\" #2
    P #3
    P #1
    P #1
  Art
    BlockQuote #1
    Code #1
  P #1
"
    );
}

#[test]
fn lists() {
    let out = render(
        "<ul><li>One</li><li>Two<ol type=i style='list-style-type: lower-roman'>
         <li>Nested</li></ol></li></ul><ul style='list-style: none'><li>Plain</li></ul>
         <dl><dt>Term</dt><dd>Definition</dd></dl>",
    );
    assert_pdf_ua(&out);
    assert_eq!(
        dump(&out),
        "Document Lang=\"en\"
  L
    LI
      Lbl #1
      LBody #1
    LI
      Lbl #1
      LBody #1
        L
          LI
            Lbl #1
            LBody #1
  L
    LI
      LBody #1
  Div
    P #1
    Div #1
"
    );
}

#[test]
fn images_and_figures() {
    let out = render(&format!(
        "<p>Icon <img src='{PNG_1X1}' alt='Logo' width=10> text</p>
         <figure><img src='{PNG_1X1}' alt='A dot' width=20><figcaption>Caption</figcaption>
         </figure><img src='{PNG_1X1}' alt='' width=10><img src='{PNG_1X1}' role=presentation
         alt='ignored' width=10><div role=img aria-label='Chart'>Bars</div>"
    ));
    assert_pdf_ua(&out);
    assert_eq!(
        dump(&out),
        "Document Lang=\"en\"
  P #2
    Figure Alt=\"Logo\" BBox #1
  Div
    Figure Alt=\"A dot\" BBox #1
    Caption #1
  Figure Alt=\"Chart\" BBox #1
"
    );
}

#[test]
fn links_have_annotations() {
    let out = render(
        "<h1 id=top>Top</h1><p>See <a href='https://example.com/'>the site</a> and
         <a href='#end' aria-label='The end'>jump</a>.</p><p id=end>End</p>",
    );
    assert_pdf_ua(&out);
    assert_eq!(
        dump(&out),
        "Document Lang=\"en\"
  H1 T=\"Top\" #1
  P #3
    Link #1 +1
    Link #1 +1
  P #1
"
    );
    let doc = a11y_pdf_model::Document::load(out.pdf.clone()).unwrap();
    let text = String::from_utf8_lossy(&out.pdf);
    assert!(text.contains("https://example.com/"), "URI action");
    assert_eq!(doc.pages().len(), 1);
}

#[test]
fn tables() {
    let out = render(
        "<table><caption>Prices</caption><thead><tr><th>Item</th><th id=p>Price</th></tr>
         </thead><tbody><tr><th>Tea</th><td headers='p missing'>2</td></tr></tbody></table>",
    );
    assert_pdf_ua(&out);
    assert_eq!(
        dump(&out),
        "Document Lang=\"en\"
  Table
    Caption #1
    THead
      TR
        TH Scope=\"Column\" #1
        TH Scope=\"Column\" #1
    TBody
      TR
        TH Scope=\"Row\" #1
        TD Headers=[\"Up\"] #1
"
    );
    // A table without header cells is reported; a layout table is not.
    let out = render(
        "<table><tr><td>a</td></tr></table>
         <table role=presentation><tr><td>b</td></tr></table>",
    );
    assert!(out.pdf_ua);
    assert_eq!(
        out.accessibility
            .iter()
            .map(|i| (i.rule, i.severity))
            .collect::<Vec<_>>(),
        [("ua1-7.5-1", Severity::Warning)]
    );
    assert_eq!(check(&out), Vec::<&str>::new());
}

#[test]
fn hidden_and_decorative_content_are_artifacts() {
    let out = render(
        "<p style='border: 1px solid; background: #eee; text-decoration: underline'>Real</p>
         <p aria-hidden=true>Hidden from assistive technology</p>
         <p style='visibility: hidden'>Invisible</p>
         <p role=presentation>Presentational</p><hr>",
    );
    assert_pdf_ua(&out);
    assert_eq!(
        dump(&out),
        "Document Lang=\"en\"
  P #1
  P #1
"
    );
}

#[test]
fn languages_and_abbreviations() {
    let out = render(
        "<p>Hello <span lang=fr>bonjour</span> <abbr title='World Wide Web'>WWW</abbr></p>
         <div lang=de><p>Hallo</p></div>",
    );
    assert_pdf_ua(&out);
    assert_eq!(
        dump(&out),
        "Document Lang=\"en\"
  P #2
    Span Lang=\"fr\" #1
    Span E=\"World Wide Web\" #1
  Div Lang=\"de\"
    P #1
"
    );
}

#[test]
fn aria_roles() {
    let out = render(
        "<div role=heading aria-level=1>Big</div><div role=list><div role=listitem>Item
         </div></div><span role=link>Not a real link</span><nav><p>Menu</p></nav>",
    );
    assert_pdf_ua(&out);
    assert_eq!(
        dump(&out),
        "Document Lang=\"en\"
  H1 T=\"Big\" #1
  L
    LI
      LBody #1
  P
    Link #1
  Sect
    P #1
"
    );
}

#[test]
fn accessibility_errors_prevent_pdf_ua() {
    let out = render_html(
        &format!("<h2>Skipped</h2><img src='{PNG_1X1}'><h4>Again</h4>"),
        &RenderOptions::default(),
    )
    .unwrap();
    assert!(!out.pdf_ua);
    let rules: Vec<&str> = out.accessibility.iter().map(|i| i.rule).collect();
    assert_eq!(
        rules,
        [
            "ua1-7.3-1",
            "ua1-7.1-9",
            "ua1-7.2-34",
            "ua1-7.4.2-1",
            "ua1-7.4.2-1"
        ]
    );
    assert!(
        out.accessibility
            .iter()
            .all(|i| i.severity == Severity::Error)
    );
    // Still a tagged PDF, without the PDF/UA identification.
    let failed = check(&out);
    assert!(failed.contains(&"ua1-5-1"), "{failed:?}");
    assert!(!failed.contains(&"ua1-7.1-3"), "{failed:?}");
    assert!(!failed.contains(&"ua1-7.1-11"), "{failed:?}");
}

#[test]
fn outline_follows_headings() {
    let out = render(
        "<h1>A</h1><h2>A.1</h2><h3>A.1.a</h3><h2>A.2</h2><h1>B</h1>
         <h2 style='page-break-before: always'>B.1</h2>",
    );
    assert_pdf_ua(&out);
    let text = String::from_utf8_lossy(&out.pdf);
    assert!(text.contains("/Outlines"), "outline");
    assert_eq!(out.pages, 2);
}

#[test]
fn table_spans_and_empty_cells() {
    let out = render(
        "<table><tr><td></td><th scope=col colspan=2>Contact</th></tr>
         <tr><th scope=row rowspan=2>Ana</th><td>Phone</td><td>555</td></tr>
         <tr><td>Email</td><td>a@b.c</td></tr></table>",
    );
    assert_pdf_ua(&out);
    let dump = dump(&out);
    assert!(
        dump.contains("        TD #1\n        TH Scope=\"Column\" #1\n"),
        "{dump}"
    );
    let doc = a11y_pdf_model::Document::load(out.pdf.clone()).unwrap();
    let tree = doc.structure().unwrap();
    let spans: Vec<(Option<i64>, Option<i64>)> = tree
        .elements
        .iter()
        .filter(|e| e.raw_type == "TH")
        .map(|e| (e.table.col_span, e.table.row_span))
        .collect();
    assert_eq!(spans, [(Some(2), None), (None, Some(2))]);
}

#[test]
fn repeated_table_headers_are_artifacts() {
    let rows: String = (0..40)
        .map(|i| format!("<tr><td>Row {i}</td></tr>"))
        .collect();
    let out = render(&format!(
        "<style>@page {{ size: 300px 300px }}</style><table><thead><tr><th>Head</th></tr>
         </thead><tfoot><tr><td>Foot</td></tr></tfoot><tbody>{rows}</tbody></table>"
    ));
    assert!(out.pages > 1, "{} pages", out.pages);
    assert_pdf_ua(&out);
    // The copies on later pages are not in the structure tree: one header row, one
    // footer row.
    let dump = dump(&out);
    assert_eq!(dump.matches("TH ").count(), 1, "{dump}");
    assert_eq!(
        dump.matches("TFoot\n      TR\n        TD #1\n").count(),
        1,
        "{dump}"
    );
    assert_eq!(dump.matches("TD #1").count(), 41, "{dump}");
    // Display order, although the source has the footer before the body.
    let at = |s: &str| dump.find(s).unwrap_or(usize::MAX);
    assert!(
        at("THead") < at("TBody") && at("TBody") < at("TFoot"),
        "{dump}"
    );
}

#[test]
fn flex_and_grid_follow_source_order() {
    let out = render(
        "<div style='display: flex; gap: 1em'><p>One</p><p>Two</p></div>
         <div style='display: grid; grid-template-columns: 1fr 1fr'><h1>Head</h1>
         <p>Body</p></div>",
    );
    assert_pdf_ua(&out);
    assert_eq!(
        dump(&out),
        "Document Lang=\"en\"
  P #1
  P #1
  H1 T=\"Head\" #1
  P #1
"
    );
    // Items shown in another order are reported; the PDF keeps the source order.
    let out = render(
        "<h1>Title</h1><div style='display: flex; flex-direction: row-reverse'><p>First</p>
         <p>Second</p></div><div style='display: grid'><p style='order: 1'>Late</p>
         <p>Early</p></div>",
    );
    assert!(out.pdf_ua);
    let issues: Vec<(&str, Severity)> = out
        .accessibility
        .iter()
        .map(|i| (i.rule, i.severity))
        .collect();
    assert_eq!(issues, [("wcag-1.3.2", Severity::Warning)]);
    assert!(out.accessibility[0].message.starts_with("2 flex"));
    assert_eq!(check(&out), Vec::<&str>::new());
}

/// The text of the document in reading order: the marked content of the structure tree,
/// visited depth first.
fn reading_text(out: &RenderOutput) -> Vec<String> {
    use a11y_pdf_model::content::ContentStream;
    let doc = a11y_pdf_model::Document::load(out.pdf.clone()).expect("load");
    let tree = doc.structure().expect("structure tree");
    let pages: Vec<_> = doc.pages().into_iter().map(|p| p.obj).collect();
    let contents = doc.page_contents();
    let mut texts = Vec::new();
    fn visit(
        tree: &StructTree,
        kid: &StructKid,
        pages: &[Option<a11y_pdf_model::ObjRef>],
        contents: &[a11y_pdf_model::content::PageContent],
        out: &mut Vec<String>,
    ) {
        match kid {
            StructKid::Elem(id) => {
                for k in &tree.elem(*id).kids {
                    visit(tree, k, pages, contents, out);
                }
            }
            StructKid::Mcid { mcid, page, stream } => {
                let index = pages.iter().position(|p| p == page).expect("page");
                let stream = stream.map_or(ContentStream::Page, ContentStream::Form);
                let text = contents[index]
                    .mcid(stream, *mcid)
                    .expect("mcid")
                    .stats
                    .text
                    .clone();
                out.push(text);
            }
            StructKid::Object { .. } => {}
        }
    }
    for kid in &tree.top_level {
        visit(&tree, kid, &pages, &contents, &mut texts);
    }
    texts
}

#[test]
fn floats_and_positioned_boxes_keep_source_order() {
    // Painted out of order (a right float, an absolute box drawn at the top left, a
    // relative offset), but the structure tree follows the source.
    let out = render(
        "<h1>Title</h1>
         <div style='position: relative'>
           <p style='float: right; width: 40%'>Aside</p>
           <p>Body text beside the float.</p>
           <p style='position: absolute; top: 0; left: 0'>Badge</p>
           <p style='position: relative; left: 10px'>Moved</p>
         </div>",
    );
    assert_pdf_ua(&out);
    assert_eq!(
        dump(&out),
        "Document Lang=\"en\"
  H1 T=\"Title\" #1
  P #1
  P #1
  P #1
  P #1
"
    );
    let text: Vec<String> = reading_text(&out)
        .iter()
        .map(|t| t.trim().to_owned())
        .collect();
    assert_eq!(
        text,
        [
            "Title",
            "Aside",
            "Body text beside the float.",
            "Badge",
            "Moved"
        ]
    );
}

#[test]
fn fixed_boxes_repeat_as_artifacts() {
    let paras: String = (0..30).map(|i| format!("<p>Paragraph {i}</p>")).collect();
    let out = render(&format!(
        "<style>@page {{ size: 300px 300px }}</style>
         <p style='position: fixed; top: 0; right: 0'>Fixed note</p>{paras}"
    ));
    assert!(out.pages > 1, "{} pages", out.pages);
    assert_pdf_ua(&out);
    // Drawn on every page, tagged once: the copies on the other pages are artifacts.
    let text = reading_text(&out);
    assert_eq!(
        text.iter().filter(|t| t.contains("Fixed note")).count(),
        1,
        "{text:?}"
    );
    assert_eq!(text.len(), 31, "{text:?}");
    let doc = a11y_pdf_model::Document::load(out.pdf.clone()).expect("load");
    let contents = doc.page_contents();
    assert_eq!(contents.len(), out.pages);
    for (i, page) in contents.iter().enumerate() {
        let tagged = page
            .marked
            .iter()
            .any(|m| m.stats.text.contains("Fixed note"));
        let artifact = page.artifacts.text.contains("Fixed note");
        assert!(
            tagged ^ artifact,
            "page {i}: tagged {tagged}, artifact {artifact}"
        );
        assert_eq!(tagged, i == 0, "page {i}");
    }
}

#[test]
fn margin_boxes_are_pagination_artifacts() {
    let paras: String = (0..30).map(|i| format!("<p>Paragraph {i}</p>")).collect();
    let out = render(&format!(
        "<style>@page {{ size: 300px 300px; margin: 40px;
           @top-center {{ content: 'Quarterly report' }}
           @bottom-right {{ content: 'Page ' counter(page) ' of ' counter(pages) }} }}</style>
         {paras}"
    ));
    assert!(out.pages > 1, "{} pages", out.pages);
    assert_pdf_ua(&out);
    // Painted on every page, never in the structure tree.
    let text = reading_text(&out);
    assert_eq!(text.len(), 30, "{text:?}");
    assert!(
        text.iter()
            .all(|t| !t.contains("Quarterly") && !t.contains("Page"))
    );
    let doc = a11y_pdf_model::Document::load(out.pdf.clone()).expect("load");
    for (i, page) in doc.page_contents().iter().enumerate() {
        let artifacts = &page.artifacts.text;
        assert!(
            artifacts.contains("Quarterly report"),
            "page {i}: {artifacts:?}"
        );
        let number = format!("Page {} of {}", i + 1, out.pages);
        assert!(artifacts.contains(&number), "page {i}: {artifacts:?}");
    }
}

#[test]
fn running_elements_are_tagged_once_in_source_order() {
    let paras: String = (0..30).map(|i| format!("<p>Paragraph {i}</p>")).collect();
    let out = render(&format!(
        "<style>@page {{ size: 300px 300px; margin: 40px; @top-left {{ content: element(top) }} }}
           header {{ position: running(top) }}</style>
         <p>Before</p><header>Running <b>title</b></header>{paras}"
    ));
    assert!(out.pages > 1, "{} pages", out.pages);
    assert_pdf_ua(&out);
    // In the structure tree once, where it is in the source.
    let text = reading_text(&out);
    assert_eq!(text[0], "Before", "{text:?}");
    assert!(text[1].starts_with("Running"), "{text:?}");
    assert_eq!(
        text.iter()
            .filter(|t| t.starts_with("Running") || *t == "title")
            .count(),
        2,
        "{text:?}"
    );
    // Painted on every page: tagged on the first, a pagination artifact on the others.
    let doc = a11y_pdf_model::Document::load(out.pdf.clone()).expect("load");
    for (i, page) in doc.page_contents().iter().enumerate() {
        let tagged = page.marked.iter().any(|m| m.stats.text.contains("Running"));
        let artifact = page.artifacts.text.contains("Running");
        assert_eq!((tagged, artifact), (i == 0, i > 0), "page {i}");
    }
}

#[test]
fn running_elements_never_shown_are_reported() {
    let out = render(
        "<style>header { position: running(top) }</style>
         <header>Lost header</header><p>Text</p>",
    );
    assert!(
        out.accessibility
            .iter()
            .any(|i| i.severity == Severity::Warning
                && i.rule == "wcag-1.3.1"
                && i.message.contains("Lost header")),
        "{:?}",
        out.accessibility
    );
}

#[test]
fn svg_images_and_inline_svg_are_figures() {
    let svg = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='40' \
               height='20'%3E%3Crect width='40' height='20' fill='red'/%3E%3C/svg%3E";
    let out = render(&format!(
        "<p><img src=\"{svg}\" alt='Red bar'></p>
         <svg width=30 height=30 aria-label='Square'><rect width=30 height=30 /></svg>
         <svg viewBox='0 0 10 10'><title>Dot</title><circle cx=5 cy=5 r=5 /></svg>
         <svg width=10 height=10 aria-hidden=true><rect width=10 height=10 /></svg>"
    ));
    assert!(out.unloaded_images.is_empty(), "{:?}", out.unloaded_images);
    assert_pdf_ua(&out);
    assert_eq!(
        dump(&out),
        "Document Lang=\"en\"
  P
    Figure Alt=\"Red bar\" BBox #1
  P #2
    Figure Alt=\"Square\" BBox #1
    Figure Alt=\"Dot\" BBox #1
"
    );
}

#[test]
fn inline_svg_without_a_name_is_reported() {
    let out = render("<svg width=10 height=10><rect width=10 height=10 /></svg>");
    assert!(!out.pdf_ua);
    assert!(
        out.accessibility.iter().any(|i| i.rule == "ua1-7.3-1"),
        "{:?}",
        out.accessibility
    );
}

#[test]
fn footnotes_are_notes() {
    let out = render(
        "<style>.fn { float: footnote }</style>
         <p>Text<span class=fn>A note.</span> more.</p>",
    );
    assert_pdf_ua(&out);
    assert_eq!(dump(&out), "Document Lang=\"en\"\n  P #3\n    Note #2\n");
}

#[test]
fn inline_tables_are_not_in_paragraphs() {
    let table = |style: &str, text: &str| {
        format!("<table style='display: {style}'><caption>{text}</caption><tr><th>a</table>")
    };
    let tagged = "Table\n    Caption #1\n    TBody\n      TR\n        TH Scope=\"Column\" #1\n";
    let (a, b) = (table("inline-table", "A"), table("inline-table", "B"));
    // Alone, side by side, in an inline box, and in an inline block.
    for (html, tables) in [
        (format!("<div>{a}</div>"), 1),
        (format!("<div>{a}\n{b}</div><p>End</p>"), 2),
        (format!("<div><span>{a} </span><br>{b}</div>"), 2),
        (format!("<div>{}</div>", table("inline-block", "A")), 1),
        (
            format!(
                "<div><div style='display: inline-block'>{}</div></div>",
                table("table", "A")
            ),
            1,
        ),
    ] {
        let out = render(&html);
        assert_pdf_ua(&out);
        let end = if html.ends_with("</p>") {
            "  P #1\n"
        } else {
            ""
        };
        assert_eq!(
            dump(&out),
            format!(
                "Document Lang=\"en\"\n{}{end}",
                format!("  {tagged}").repeat(tables)
            ),
            "{html}"
        );
    }
    // Text beside a table is a paragraph, and so is a layout table in a line.
    let out = render(&format!("<div>Text {a}</div>"));
    assert_eq!(
        dump(&out).lines().nth(1).map(str::trim),
        Some("P #1"),
        "{}",
        dump(&out)
    );
    let out = render(
        "<div><span style='display: inline-table'><span style='display: table-cell'>x</span>
         <span style='display: table-cell'>y</span></span></div>",
    );
    assert_eq!(dump(&out), "Document Lang=\"en\"\n  P #2\n");
    // Spaces are still content anywhere else.
    let out = render("<address>a<b> </b>c</address>");
    assert_eq!(reading_text(&out).concat(), "a c");
}

#[test]
fn form_controls_have_their_state_as_text() {
    let out = a11y_pdf_render::pdf::render_html(
        "<!doctype html><html lang=en><title>T</title>
         <p><label><input type=checkbox checked> Yes</label>
         <label><input type=checkbox style='appearance: none'> No</label>
         <label><input type=radio checked> One</label>
         <label>Level <input type=range value=70></label>
         <label>Days <select multiple><option selected>Mon<option>Tue</select></label>
         <label>Key <input type=password value=secret></label></p>",
        &Default::default(),
    )
    .expect("render");
    assert!(
        out.pdf_ua && out.accessibility.is_empty(),
        "{:?}",
        out.accessibility
    );
    // UTF-16 in hexadecimal, as krilla writes text that is not ASCII.
    let has = |text: &str| {
        let hex: String = text.encode_utf16().map(|u| format!("{u:04X}")).collect();
        let hex = format!("/ActualText<FEFF{hex}>");
        out.pdf.windows(hex.len()).any(|w| w == hex.as_bytes())
    };
    for state in [
        "\u{2611}",
        "\u{2610}",
        "\u{25C9}",
        "\u{2611} Mon ",
        "\u{2610} Tue ",
    ] {
        assert!(has(state), "{state}");
    }
    assert!(out.pdf.windows(4).any(|w| w == b"(70)"));
    assert!(!out.pdf.windows(6).any(|w| w == b"secret"));
    let doc = a11y_pdf_model::Document::load(out.pdf).expect("valid");
    let report = a11y_pdf_check::check(&doc);
    assert!(report.passed(), "{}", report.to_text());
}

#[test]
fn form_controls_without_a_label_are_reported() {
    let out = a11y_pdf_render::pdf::render_html(
        "<!doctype html><html lang=en><title>T</title>
         <p><input name=q><input type=hidden name=h><input name=ok aria-label=Fine>
         <span aria-hidden=true><input name=decorative></span></p>",
        &Default::default(),
    )
    .expect("render");
    assert!(out.pdf_ua);
    let messages: Vec<&str> = out.accessibility.iter().map(|i| &*i.message).collect();
    assert_eq!(
        messages,
        ["form control without a label: add a <label> or aria-label to <input name=\"q\">"]
    );
}
