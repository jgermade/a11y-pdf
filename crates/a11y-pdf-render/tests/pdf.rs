//! PDF output.
#![cfg(any(feature = "noto", feature = "dejavu"))]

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
    // Untagged output fails exactly the tagging and PDF/UA identification rules; fonts,
    // Unicode mapping and metadata already pass.
    let mut failed: Vec<&str> = report.failures().map(|r| r.rule).collect();
    failed.sort_unstable();
    assert_eq!(
        failed,
        [
            "ua1-5-1",
            "ua1-6.2-1",
            "ua1-7.1-10",
            "ua1-7.1-11",
            "ua1-7.1-3"
        ],
        "{}",
        report.to_text()
    );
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
        [("font.woff2".to_owned(), "WOFF2 is not supported")]
    );
    assert_eq!(out.missing_glyphs, ['中']);
}

#[test]
fn empty_documents_still_have_a_page() {
    let out = render("");
    assert_eq!(out.pages, 1);
    a11y_pdf_model::Document::load(out.pdf).expect("valid");
}
