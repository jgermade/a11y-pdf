//! Named pages (`page`, `@page name`) and running elements (`position: running(name)`,
//! `content: element(name)`).
#![cfg(any(feature = "noto", feature = "dejavu"))]

use a11y_pdf_render::boxes::{BoxTree, build_box_tree};
use a11y_pdf_render::dom::Document;
use a11y_pdf_render::layout::{
    Fragment, FragmentKind, LayoutOptions, PagedLayout, layout_document, layout_margin_boxes,
};
use a11y_pdf_render::style::{StyleOptions, style_document};
use a11y_pdf_render::text::{FontDb, TextContext};

/// Pages are 400×300 with 40px margins (220px of content: 11 lines of 20px).
fn run(css: &str, body: &str) -> (BoxTree, PagedLayout) {
    let html = format!(
        "<!doctype html><style>@page {{ size: 400px 300px; margin: 40px }} {css}
         body {{ margin: 0; font: 10px/20px sans-serif }} p, h1, h2 {{ margin: 0; font-size: 10px }}
         </style>{body}"
    );
    let s = style_document(Document::parse(&html), &StyleOptions::default());
    let mut tree = build_box_tree(&s);
    let mut cx = TextContext::new(FontDb::new());
    let options = LayoutOptions::default();
    let mut layout = layout_document(&s, &tree, &mut cx, &options);
    layout_margin_boxes(&s, &mut tree, &mut layout, &mut cx, &options);
    (tree, layout)
}

fn paras(prefix: &str, n: usize) -> String {
    (0..n).map(|i| format!("<p>{prefix} {i}</p>")).collect()
}

/// The text of the lines of a page, in the flow (not in margin boxes).
fn flow_lines(tree: &BoxTree, layout: &PagedLayout, page: usize) -> Vec<String> {
    fn walk(f: &Fragment, out: &mut Vec<String>) {
        if let FragmentKind::Line { text, .. } = &f.kind {
            out.push(text.clone());
        }
        for c in &f.children {
            walk(c, out);
        }
    }
    let mut out = Vec::new();
    for f in &layout.pages[page].fragments {
        if tree.margin_box(f.id).is_none() {
            walk(f, &mut out);
        }
    }
    out
}

/// The text of a margin box on a page, if it is there.
fn margin_text(tree: &BoxTree, layout: &PagedLayout, page: usize, name: &str) -> Option<String> {
    fn walk(f: &Fragment, out: &mut String) {
        if let FragmentKind::Line { text, .. } = &f.kind {
            out.push_str(text);
        }
        for c in &f.children {
            walk(c, out);
        }
    }
    let f = layout.pages[page]
        .fragments
        .iter()
        .find(|f| tree.margin_box(f.id) == Some(name))?;
    let mut out = String::new();
    walk(f, &mut out);
    Some(out)
}

fn first_line_y(layout: &PagedLayout, page: usize, text: &str) -> f32 {
    fn walk(f: &Fragment, text: &str) -> Option<f32> {
        match &f.kind {
            FragmentKind::Line { text: t, .. } if t == text => Some(f.rect.y),
            _ => f.children.iter().find_map(|c| walk(c, text)),
        }
    }
    layout.pages[page]
        .fragments
        .iter()
        .find_map(|f| walk(f, text))
        .unwrap_or_else(|| panic!("no line {text:?} on page {page}"))
}

#[test]
fn named_pages_break_and_take_their_rules() {
    let (tree, layout) = run(
        "@page cover { margin: 10px; @bottom-center { content: 'Cover' } }
         @page wide { size: 300px 400px }
         .cover { page: cover } .wide { page: wide }",
        &format!(
            "<section class=cover><h1>Title</h1></section>{}<div class=wide><p>Wide 1</p>\
             <p>Wide 2</p></div><div class=wide><p>Wide 3</p></div><p>After</p>",
            paras("Body", 3)
        ),
    );
    let names: Vec<Option<&str>> = layout.pages.iter().map(|p| p.name.as_deref()).collect();
    // The first page takes the start page name: no blank page before the cover. A
    // change of name breaks the page; consecutive boxes with one name share pages.
    assert_eq!(names, [Some("cover"), None, Some("wide"), None]);
    assert_eq!(flow_lines(&tree, &layout, 0), ["Title"]);
    assert_eq!(
        flow_lines(&tree, &layout, 1),
        ["Body 0", "Body 1", "Body 2"]
    );
    assert_eq!(
        flow_lines(&tree, &layout, 2),
        ["Wide 1", "Wide 2", "Wide 3"]
    );
    assert_eq!(flow_lines(&tree, &layout, 3), ["After"]);
    // Geometry and margin boxes of the named rules.
    let g = layout.pages[0].geometry;
    assert_eq!((g.margin_top, g.margin_left), (10.0, 10.0));
    assert_eq!(first_line_y(&layout, 0, "Title"), 10.0);
    assert_eq!(first_line_y(&layout, 1, "Body 0"), 40.0);
    let g = layout.pages[2].geometry;
    assert_eq!((g.width, g.height), (300.0, 400.0));
    assert_eq!(
        margin_text(&tree, &layout, 0, "bottom-center").as_deref(),
        Some("Cover")
    );
    assert_eq!(margin_text(&tree, &layout, 1, "bottom-center"), None);
}

#[test]
fn named_page_selectors_combine_with_pseudo_classes() {
    let (tree, layout) = run(
        "@page { @top-center { content: 'Any' } }
         @page chapter { @top-center { content: 'Chapter' } }
         @page chapter:left { @top-center { content: 'Chapter, left' } }
         .ch { page: chapter }",
        &format!("<p>Intro</p><div class=ch>{}</div>", paras("Text", 15)),
    );
    let texts: Vec<String> = (0..layout.pages.len())
        .map(|i| margin_text(&tree, &layout, i, "top-center").unwrap_or_default())
        .collect();
    assert_eq!(texts, ["Any", "Chapter, left", "Chapter"]);
}

#[test]
fn running_elements_leave_the_flow_and_repeat_in_margins() {
    let (tree, layout) = run(
        "header { position: running(top) }
         @page { @top-left { content: element(top) } }",
        &format!("<header>Company <b>name</b></header>{}", paras("Text", 15)),
    );
    assert_eq!(layout.pages.len(), 2);
    // Out of the flow: the first paragraph is at the top of the page area.
    assert_eq!(first_line_y(&layout, 0, "Text 0"), 40.0);
    assert!(
        !flow_lines(&tree, &layout, 0)
            .iter()
            .any(|l| l.contains("Company"))
    );
    for page in 0..2 {
        assert_eq!(
            margin_text(&tree, &layout, page, "top-left").as_deref(),
            Some("Company name"),
            "page {page}"
        );
    }
    // The first copy carries the content, the second one is an artifact.
    let repeated: Vec<bool> = layout
        .pages
        .iter()
        .map(|p| {
            p.fragments
                .iter()
                .find(|f| tree.margin_box(f.id).is_some())
                .expect("margin box")
                .repeated
        })
        .collect();
    assert_eq!(repeated, [false, true]);
}

#[test]
fn element_policies_pick_the_running_element_of_each_page() {
    // One chapter title on page 1 (11 lines), two on page 2, none on page 3.
    let body = format!(
        "<h2>One</h2>{}{}<h2>Two</h2>{}<h2>Three</h2>{}",
        paras("A", 10),
        paras("B", 2),
        paras("C", 1),
        paras("D", 15)
    );
    let css = "h2 { position: running(title) }
        @page { @top-left { content: element(title) }
                @top-center { content: element(title, start) }
                @top-right { content: element(title, last) }
                @bottom-center { content: element(title, first-except) } }";
    let (tree, layout) = run(css, &body);
    assert_eq!(layout.pages.len(), 3);
    let text = |page, name| margin_text(&tree, &layout, page, name);
    let row = |page| {
        [
            text(page, "top-left"),
            text(page, "top-center"),
            text(page, "top-right"),
            text(page, "bottom-center"),
        ]
    };
    let s = |v: &str| Some(v.to_owned());
    assert_eq!(row(0), [s("One"), s("One"), s("One"), None]);
    assert_eq!(row(1), [s("Two"), s("One"), s("Three"), None]);
    assert_eq!(row(2), [s("Three"), s("Three"), s("Three"), s("Three")]);
}
