//! PDF output.
#![cfg(any(feature = "noto", feature = "dejavu"))]

use a11y_pdf_render::archival::PdfA;
use a11y_pdf_render::pdf::{RenderOptions, render_html};

const PNG_1X1: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

fn render(html: &str) -> a11y_pdf_render::pdf::RenderOutput {
    render_html(html, &RenderOptions::default()).expect("render")
}

#[test]
fn renders_a_readable_pdf() {
    let html = format!(
        "<!doctype html><html lang=en><title>  Sample
         title </title><style>@page {{ size: a5 }} .box {{ border: 2px dashed red;
         background: #eef; padding: 4px; text-decoration: underline }}</style>
         <h1>Heading</h1><p class=box>Some <b>bold</b>, <i>italic</i> and \
         <span style='font-family: monospace'>mono</span> text.</p>
         <ul><li>one</li></ul><img src='{PNG_1X1}' width=20 alt='dot'>
         {}",
        "<p>Paragraph text that wraps over lines and fills pages.</p>".repeat(80)
    );
    let out = render(&html);
    assert!(out.pdf.starts_with(b"%PDF-"));
    assert!(out.pages > 1);
    assert!(out.unloaded_images.is_empty(), "{:?}", out.unloaded_images);
    assert!(out.missing_glyphs.is_empty());

    let doc = a11y_pdf_model::Document::load(out.pdf).expect("our model reads it");
    assert_eq!(doc.pages().len(), out.pages);
    let report = a11y_pdf_check::check(&doc);
    assert!(out.pdf_ua, "{:?}", out.accessibility);
    assert!(out.accessibility.is_empty(), "{:?}", out.accessibility);
    assert!(report.passed(), "{}", report.to_text());
}

#[test]
fn content_with_opacity_is_an_accessibility_error() {
    let html = |body: &str| format!("<!doctype html><html lang=en><title>T</title>{body}");
    let check = |out: &a11y_pdf_render::pdf::RenderOutput| {
        let doc = a11y_pdf_model::Document::load(out.pdf.clone()).unwrap();
        a11y_pdf_check::check(&doc)
    };
    let errors = |out: &a11y_pdf_render::pdf::RenderOutput| -> Vec<String> {
        out.accessibility
            .iter()
            .map(|i| format!("{}: {}", i.rule, i.message))
            .collect()
    };
    // One error for each element, however much content it has.
    let out = render(&html(
        "<p>Plain</p><div style='opacity: .5'><p>Faded</p><p>text</p></div>",
    ));
    assert!(!out.pdf_ua);
    let found = errors(&out);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].starts_with("ua1-7.1-3: the content of <div> (\"Fadedtext\")"),
        "{found:?}"
    );
    // The PDF does not say it is PDF/UA-1. The rule it fails is the one of the error: when
    // this no longer fails, `krilla` links the content and the check can go.
    let report = check(&out);
    let outcome = |rule: &str| report.result(rule).unwrap().outcome;
    assert_eq!(outcome("ua1-5-1"), a11y_pdf_check::Outcome::Fail);
    assert_eq!(outcome("ua1-7.1-3"), a11y_pdf_check::Outcome::Fail);

    // Images too, and content that is transparent.
    for body in [
        format!("<img src='{PNG_1X1}' width=20 alt=dot style='opacity: .5'>"),
        "<p style='opacity: 0'>Hidden</p>".to_owned(),
    ] {
        let out = render(&html(&body));
        assert!(!out.pdf_ua, "{body}");
        assert_eq!(errors(&out).len(), 1, "{body}: {:?}", errors(&out));
    }

    // Decoration, colors with alpha and cells with nothing to lose are fine.
    for body in [
        "<table><tr><th scope=col>A<th scope=col>B<tr><td>x<td style='opacity: .5'></table>",
        "<div style='opacity: .5; height: 9px; background: red'></div><p>Text</p>",
        "<p aria-hidden=true style='opacity: .5'>Decoration</p><p>Text</p>",
        "<p style='color: rgb(0 0 0 / 50%)'>Text</p>",
        "<p>Text <span style='opacity: .5'>in a line</span></p>",
        "<p style='opacity: 1'>Text</p>",
    ] {
        let out = render(&html(body));
        assert!(out.pdf_ua, "{body}: {:?}", out.accessibility);
        let report = check(&out);
        assert!(report.passed(), "{body}\n{}", report.to_text());
    }
}

#[test]
fn reports_what_it_could_not_use() {
    let load = |url: &str| match url {
        "font.woff2" => Some(b"wOF2 and more".to_vec()),
        _ => None,
    };
    let out = render_html(
        "<link rel=stylesheet href=missing.css><style>@font-face { font-family: F;
         src: url(font.woff2) }</style><p>中 <img src=missing.png></p>",
        &RenderOptions {
            load: Some(&load),
            ..RenderOptions::default()
        },
    )
    .expect("render");
    assert_eq!(out.unloaded_stylesheets, ["missing.css"]);
    assert_eq!(out.unloaded_images, ["missing.png"]);
    assert_eq!(
        out.fonts.unloaded,
        [("font.woff2".to_owned(), "invalid WOFF2 font")]
    );
    assert_eq!(out.missing_glyphs, ['中']);
}

#[test]
fn empty_documents_still_have_a_page() {
    let out = render("");
    assert_eq!(out.pages, 1);
    a11y_pdf_model::Document::load(out.pdf).expect("valid");
}

#[test]
fn text_of_zero_size_is_not_drawn() {
    // MJML hides whitespace with `font-size: 0`: it must not produce invalid operators.
    let out = render(
        "<!doctype html><html lang=en><title>T</title><div style='font-size: 0'>  \
         <span style='font-size: 12px'>Visible</span>  </div>",
    );
    let doc = a11y_pdf_model::Document::load(out.pdf.clone()).expect("load");
    let text: String = doc.page_contents()[0]
        .marked
        .iter()
        .map(|m| m.stats.text.clone())
        .collect();
    assert_eq!(text.trim(), "Visible");
}

#[test]
fn background_images_and_gradients_are_artifacts() {
    let html = format!(
        "<!doctype html><html lang=en><title>Backgrounds</title><style>
         @page {{ background: url({PNG_1X1}) repeat-x; @top-center {{ content: 'Top';
           background: linear-gradient(to right, white, #eee) }} }}
         body {{ background: url({PNG_1X1}) no-repeat }}
         .box {{ height: 400px; background: linear-gradient(45deg, #fff, #ddd 30%, #fff)
           center / 50% auto no-repeat, red; }}
         p::before {{ content: linear-gradient(#fff, #eee); display: block; width: 20px;
           height: 20px }}
         </style><div class=box>Box</div><p>Text</p>{}",
        "<p>More text.</p>".repeat(60)
    );
    let out = render(&html);
    assert!(out.unloaded_images.is_empty(), "{:?}", out.unloaded_images);
    assert!(out.pages > 1);
    let doc = a11y_pdf_model::Document::load(out.pdf).expect("our model reads it");
    let report = a11y_pdf_check::check(&doc);
    assert!(out.pdf_ua, "{:?}", out.accessibility);
    assert!(report.passed(), "{}", report.to_text());
}

#[test]
fn sliced_content_is_tagged_once() {
    let html = format!(
        "<!doctype html><html lang=en><title>Slices</title><style>@page {{ size: 300px 200px;
         margin: 20px }}</style><p>Before</p><img src='{PNG_1X1}' alt='A tall dot'
         style='display: block; width: 50px; height: 500px'>
         <p style='line-height: 400px'>Tall line</p><p>After</p>"
    );
    let out = render(&html);
    assert!(out.pages >= 5, "{}", out.pages);
    let doc = a11y_pdf_model::Document::load(out.pdf).expect("our model reads it");
    let report = a11y_pdf_check::check(&doc);
    assert!(out.pdf_ua, "{:?}", out.accessibility);
    assert!(out.accessibility.is_empty(), "{:?}", out.accessibility);
    assert!(report.passed(), "{}", report.to_text());
}

#[test]
fn transforms_that_compose_out_of_range_do_not_break_the_render() {
    // Each scale is finite; sixty of them nested overflow, and clipping under the
    // composed transform used to panic in the PDF writer.
    let open = "<div style='transform: scale(10); overflow: hidden'>".repeat(60);
    let close = "</div>".repeat(60);
    let out = render(&format!(
        "<!doctype html><html lang=en><title>T</title>{open}<p>deep</p>{close}"
    ));
    assert_eq!(out.pages, 1);
}

#[test]
fn text_without_any_font_is_reported() {
    // A build without bundled fonts and none added: the text cannot be drawn, and the
    // PDF must not claim PDF/UA.
    let out = render_html(
        "<!doctype html><html lang=en><title>T</title><p>Text</p>",
        &RenderOptions {
            fonts: Some(a11y_pdf_render::text::FontDb::empty()),
            ..RenderOptions::default()
        },
    )
    .expect("render");
    assert_eq!(out.missing_glyphs, ['T', 'e', 'x', 't']);
    assert!(!out.pdf_ua);
}

/// Renders as PDF/A-2a with a fixed date.
fn render_pdf_a(html: &str) -> a11y_pdf_render::pdf::RenderOutput {
    render_html(
        html,
        &RenderOptions {
            pdf_a: Some(PdfA::A2a),
            date: Some("2026-12-22T10:30:00+01:00".parse().unwrap()),
            ..RenderOptions::default()
        },
    )
    .expect("render")
}

fn contains(pdf: &[u8], text: &str) -> bool {
    pdf.windows(text.len()).any(|w| w == text.as_bytes())
}

#[test]
fn variable_fonts_are_drawn_at_the_weight_asked_for() {
    const FONT: &[u8] = include_bytes!("fixtures/mono-variable.woff2");
    // As Google Fonts does: a rule for each weight, with the same file.
    let load = |url: &str| (url == "v.woff2").then(|| FONT.to_vec());
    let options = RenderOptions {
        load: Some(&load),
        ..RenderOptions::default()
    };
    let render = |body: &str| {
        let html = format!(
            "<!doctype html><html lang=en><title>T</title><style>
             @font-face {{ font-family: V; font-weight: 400; src: url(v.woff2) }}
             @font-face {{ font-family: V; font-weight: 700; src: url(v.woff2) }}
             body {{ font-family: V }}</style>{body}"
        );
        let out = render_html(&html, &options).expect("render");
        assert!(out.fonts.unloaded.is_empty(), "{:?}", out.fonts.unloaded);
        let doc = a11y_pdf_model::Document::load(out.pdf.clone()).expect("our model reads it");
        let report = a11y_pdf_check::check(&doc);
        assert!(report.passed(), "{}", report.to_text());
        out.pdf
    };
    let embedded = |pdf: &[u8]| {
        pdf.windows(11)
            .filter(|w| *w == b"/FontFile2 " || *w == b"/FontFile3 ")
            .count()
    };
    assert_eq!(embedded(&render("<p>iW ab</p><p>iW ab</p>")), 1);
    assert_eq!(embedded(&render("<p>iW ab</p><p><b>iW ab</b></p>")), 2);
}

const TABLE: &str = "<!doctype html><html lang=en><title>T</title><h1>H</h1>
    <table><tr><th>A<th>B<tr><td>1<td>2</table>";

#[test]
fn pdf_a_and_pdf_ua_together() {
    // An enlarged image, transparency, a gradient and a link: each has rules in PDF/A.
    let html = format!(
        "{TABLE}<p style='color: rgba(0, 0, 0, 0.5)'><a href='https://example.com'>link</a></p>
         <div style='background: linear-gradient(red, rgba(0, 0, 255, 0.2)); height: 20px'>
         </div><img src='{PNG_1X1}' width=20 alt='dot'>"
    );
    for level in PdfA::ALL {
        let options = RenderOptions {
            pdf_a: Some(level),
            date: Some("2026-12-22T10:30:00+01:00".parse().unwrap()),
            ..RenderOptions::default()
        };
        let out = render_html(&html, &options).expect("render");
        assert_eq!(out.pdf_a, Some(level), "{:?}", out.archival_issues);
        assert!(out.pdf_ua, "{:?}", out.accessibility);
        assert!(contains(&out.pdf, "<pdfuaid:part>1<"));
        let part = format!("<pdfaid:part>{}<", &level.level()[..1]);
        assert!(contains(&out.pdf, &part), "{level}");
        assert!(contains(&out.pdf, "2026-12-22T10:30:00+01:00"));
        let again = render_html(&html, &options).expect("render");
        assert!(out.pdf == again.pdf, "the same input gives the same file");
        let doc = a11y_pdf_model::Document::load(out.pdf).expect("valid");
        assert!(a11y_pdf_check::check(&doc).passed());
    }
}

#[test]
fn pdf_a_only_when_asked_for() {
    let out = render(TABLE);
    assert_eq!(out.pdf_a, None);
    assert!(out.archival_issues.is_empty());
    assert!(!contains(&out.pdf, "pdfaid"));
    assert!(!contains(&out.pdf, "CreationDate"));
}

#[test]
fn pdf_a_needs_a_date() {
    let out = render_html(
        TABLE,
        &RenderOptions {
            pdf_a: Some(PdfA::A2b),
            ..RenderOptions::default()
        },
    )
    .expect("render");
    assert_eq!(out.pdf_a, None);
    assert_eq!(out.archival_issues, ["the document has no date"]);
    // What fails in PDF/A does not count against PDF/UA.
    assert!(out.pdf_ua && out.accessibility.is_empty());
    assert!(!contains(&out.pdf, "pdfaid"));
}

#[test]
fn pdf_a_without_pdf_ua() {
    // No title: PDF/UA needs one and PDF/A does not.
    let out = render_pdf_a("<!doctype html><html lang=en><p>Text</p>");
    assert!(!out.pdf_ua);
    assert_eq!(out.pdf_a, Some(PdfA::A2a), "{:?}", out.archival_issues);
    assert!(!contains(&out.pdf, "pdfuaid:part"));
}

#[test]
fn neither_pdf_a_nor_pdf_ua() {
    // PDF/A-2a needs the language too.
    let out = render_pdf_a("<!doctype html><title>T</title><p>Text</p>");
    assert!(!out.pdf_ua);
    assert_eq!(out.pdf_a, None);
    assert_eq!(out.archival_issues, ["the document has no language"]);
}

#[test]
fn attached_files() {
    use a11y_pdf_render::attachments::{Attachment, Relationship};
    let html = "<!doctype html><html lang=en><title>T</title>
        <link rel=attachment href='data/sales.csv?v=2' title='Sales data' data-relationship=data>
        <link rel=attachment href='data:text/plain,hi' download='../../sales.csv' title='Same name'>
        <link rel=attachment href=gone.csv title=Gone>
        <link rel=stylesheet href='data:text/css,p{}'>
        <p>Text</p>";
    let load = |url: &str| (url == "data/sales.csv?v=2").then(|| b"a,b\n1,2\n".to_vec());
    let options = |pdf_a| RenderOptions {
        load: Some(&load),
        pdf_a,
        date: Some("2026-12-22".parse().unwrap()),
        attachments: vec![Attachment {
            name: "invoice.xml".to_owned(),
            data: b"<invoice/>".to_vec(),
            description: Some("The invoice".to_owned()),
            relationship: Relationship::Source,
            ..Attachment::default()
        }],
        ..RenderOptions::default()
    };
    for level in [None, Some(PdfA::A3a), Some(PdfA::A3b), Some(PdfA::A3u)] {
        let out = render_html(html, &options(level)).expect("render");
        assert!(out.pdf_ua, "{:?}", out.accessibility);
        assert!(out.accessibility.is_empty(), "{:?}", out.accessibility);
        assert_eq!(out.pdf_a, level, "{:?}", out.archival_issues);
        assert_eq!(out.unloaded_attachments, ["gone.csv"]);
        for text in [
            "(sales.csv)",
            "(sales-2.csv)",
            "(invoice.xml)",
            "(Sales data)",
            "(The invoice)",
            "/text#2Fcsv",
            "/text#2Fplain",
            "/text#2Fxml",
        ] {
            assert!(contains(&out.pdf, text), "{level:?}: {text}");
        }
        assert!(!contains(&out.pdf, ".."));
        assert_eq!(
            contains(&out.pdf, "/AFRelationship/Source"),
            level.is_some()
        );
        // Embedded files have rules of their own (ISO 14289-1, 7.11).
        let doc = a11y_pdf_model::Document::load(out.pdf).expect("valid");
        let report = a11y_pdf_check::check(&doc);
        assert!(report.passed(), "{}", report.to_text());
        assert_eq!(report.result("ua1-7.11-1").unwrap().checked, 3);
    }
    let out = render_html(html, &options(Some(PdfA::A2a))).expect("render");
    assert!(out.pdf_ua && out.pdf_a.is_none());
    assert_eq!(
        out.archival_issues,
        ["PDF/A-2 does not allow attachments (PDF/A-3 does: 3a, 3b or 3u)"]
    );
}

#[test]
fn an_attachment_without_description_is_a_warning() {
    let out = render(
        "<!doctype html><html lang=en><title>T</title><p>Text</p>
         <link rel=attachment href='data:text/plain,hi' download=a.txt>",
    );
    assert!(out.pdf_ua);
    let messages: Vec<&str> = out.accessibility.iter().map(|i| &*i.message).collect();
    assert_eq!(
        messages,
        ["the attachment \"a.txt\" has no description: add a title to its <link>"]
    );
}

#[test]
fn level_a_of_pdf_a_needs_the_structure_of_all_the_content() {
    let html = "<!doctype html><html lang=en><title>T</title><p style='opacity: .5'>Faded</p>";
    let out = render_pdf_a(html);
    assert!(!out.pdf_ua && out.pdf_a.is_none());
    assert_eq!(out.archival_issues.len(), 1, "{:?}", out.archival_issues);
    assert!(out.archival_issues[0].contains("PDF/A-2a"));
    assert!(!contains(&out.pdf, "pdfaid"));
    // Level b does not need any structure.
    let options = RenderOptions {
        pdf_a: Some(PdfA::A2b),
        date: Some("2026-12-22".parse().unwrap()),
        ..RenderOptions::default()
    };
    let out = render_html(html, &options).expect("render");
    assert_eq!(out.pdf_a, Some(PdfA::A2b), "{:?}", out.archival_issues);
    assert!(!out.pdf_ua);
}
