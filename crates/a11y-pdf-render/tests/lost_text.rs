//! Text that layout leaves out of the pages is reported.
#![cfg(any(feature = "noto", feature = "dejavu"))]

use a11y_pdf_render::boxes::{BoxTree, build_box_tree};
use a11y_pdf_render::dom::Document;
use a11y_pdf_render::layout::{
    Fragment, FragmentKind, LayoutOptions, PagedLayout, layout_document,
};
use a11y_pdf_render::lost_text::lost_text;
use a11y_pdf_render::pdf::{PdfOptions, RenderOptions, render_html, write_pdf};
use a11y_pdf_render::style::{StyleOptions, StyledDocument, style_document};
use a11y_pdf_render::text::{FontDb, TextContext};

const INVOICE: &str = "<!doctype html><html lang=en><title>Invoice</title><h1>Invoice</h1>
    <table><thead><tr><th>Concept<th>Price</thead><tr><td>Paper<td>100</table><p>Thank you</p>";

fn run(html: &str) -> (StyledDocument, BoxTree, PagedLayout) {
    let s = style_document(Document::parse(html), &StyleOptions::default());
    let tree = build_box_tree(&s);
    let mut cx = TextContext::new(FontDb::new());
    let layout = layout_document(&s, &tree, &mut cx, &LayoutOptions::default());
    (s, tree, layout)
}

/// Drops from the layout the fragments that `lose` picks, as a layout bug would.
fn drop_fragments(layout: &mut PagedLayout, lose: &dyn Fn(&Fragment) -> bool) {
    fn walk(list: &mut Vec<Fragment>, lose: &dyn Fn(&Fragment) -> bool) {
        list.retain(|f| !lose(f));
        for f in list {
            walk(&mut f.children, lose);
        }
    }
    for page in &mut layout.pages {
        walk(&mut page.fragments, lose);
    }
}

#[test]
fn a_lost_table_is_an_error() {
    let (s, tree, mut layout) = run(INVOICE);
    assert_eq!(lost_text(&s, &tree, &layout), [""; 0]);
    let is_table = |f: &Fragment| {
        let element = tree.get(f.id).node.and_then(|n| s.document.element(n));
        matches!(f.kind, FragmentKind::Box) && element.is_some_and(|e| &*e.name.local == "table")
    };
    drop_fragments(&mut layout, &is_table);
    assert_eq!(
        lost_text(&s, &tree, &layout),
        ["Concept", "Price", "Paper", "100"]
    );
    let options = PdfOptions {
        pdf_ua: true,
        ..PdfOptions::default()
    };
    let out = write_pdf(&s, &tree, &layout, &options).unwrap();
    assert!(!out.pdf_ua, "a PDF without the table is not PDF/UA");
    assert!(
        out.issues.iter().any(|i| i.message.contains("\"Concept\"")),
        "{:?}",
        out.issues
    );
}

#[test]
fn a_lost_line_is_reported_alone() {
    let (s, tree, mut layout) = run(
        "<!doctype html><style>@page { size: 200px 400px; margin: 0 }</style>
         <p>first<br>second <b>bold</b><br>third</p>",
    );
    let second = |f: &Fragment| matches!(&f.kind, FragmentKind::Line { text, .. } if text.contains("second"));
    drop_fragments(&mut layout, &second);
    assert_eq!(lost_text(&s, &tree, &layout), ["second", "bold"]);
}

#[test]
fn a_repeated_header_does_not_make_up_for_the_lost_one() {
    let rows = "<tr><td>row<td>1".repeat(60);
    let (s, tree, mut layout) = run(&format!(
        "<!doctype html><style>@page {{ size: 400px 300px; margin: 20px }}</style>
         <table><thead><tr><th>Name<th>Number</thead>{rows}</table>"
    ));
    assert!(layout.pages.len() > 1);
    assert_eq!(lost_text(&s, &tree, &layout), [""; 0]);
    layout.pages[0].fragments.clear();
    let lost = lost_text(&s, &tree, &layout);
    assert_eq!(lost[..2], ["Name", "Number"]);
}

#[test]
fn a_node_without_a_box_is_reported() {
    let (s, mut tree, layout) = run(INVOICE);
    tree.root = None;
    let lost = lost_text(&s, &tree, &layout);
    assert_eq!(
        lost,
        ["Invoice", "Concept", "Price", "Paper", "100", "Thank you"]
    );
}

#[test]
fn text_not_shown_on_purpose_is_not_lost() {
    let html = "<!doctype html><html lang=en><title>Report</title>
        <style>
            @page { size: 300px 200px; margin: 30px; @top-center { content: element(head) }
                    @bottom-center { content: 'Page ' counter(page) } }
            header { position: running(head) } .unused { position: running(other) }
            .columns { columns: 2; height: 40px; overflow: hidden }
            .off { position: absolute; left: -9999px } .up { text-transform: uppercase }
            p::first-letter { font-size: 2em } .column { display: table-column }
        </style>
        <header>Header</header><div class=unused>Nowhere</div><h1>Stra\u{df}e</h1>
        <p>A para\u{ad}graph with a\u{200b}break, <span hidden>hidden</span>
           <span style='visibility: hidden'>invisible</span> and <q>a quote</q>.</p>
        <p class=up>stra\u{df}e \u{fb01}</p><div class=off>For screen readers</div>
        <div class=columns>one<p>two<p>three<p>four<p>five<p>six<p>seven</div>
        <select><option>Small<option>Large</select> <select multiple><option>A<option>B</select>
        <textarea>area</textarea> <button>Send</button> <video>fallback</video>
        <div class=column>column</div><ol><li>item</ol>
        <p>Call<span style='float: footnote'>The note</span></p>
        <svg width=20 height=20><text y=10>svg</text></svg>";
    let out = render_html(html, &RenderOptions::default()).unwrap();
    assert_eq!(out.lost_text, [""; 0]);
}
