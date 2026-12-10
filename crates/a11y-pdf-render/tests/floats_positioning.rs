//! Floats and positioning: float placement and clearance, line boxes beside floats,
//! block formatting contexts, relative offsets, absolutely positioned and fixed boxes.
#![cfg(any(feature = "noto", feature = "dejavu"))]

use a11y_pdf_render::boxes::{BoxTree, build_box_tree};
use a11y_pdf_render::dom::Document;
use a11y_pdf_render::layout::{
    Fragment, FragmentKind, LayoutOptions, PagedLayout, Rect, layout_document,
};
use a11y_pdf_render::style::{StyleOptions, StyledDocument, style_document};
use a11y_pdf_render::text::{FontDb, TextContext};

const PAGE: &str = "<!doctype html><style>@page { size: 400px 300px; margin: 20px }
    body { margin: 0; font: 10px/20px sans-serif } p { margin: 0 }</style>";

fn run(html: &str) -> (StyledDocument, BoxTree, PagedLayout) {
    let s = style_document(
        Document::parse(&format!("{PAGE}{html}")),
        &StyleOptions::default(),
    );
    let tree = build_box_tree(&s);
    let mut cx = TextContext::new(FontDb::new());
    let layout = layout_document(&s, &tree, &mut cx, &LayoutOptions::default());
    (s, tree, layout)
}

fn walk<'a>(
    f: &'a Fragment,
    page: usize,
    pred: &dyn Fn(&Fragment) -> bool,
    out: &mut Vec<(usize, &'a Fragment)>,
) {
    if pred(f) {
        out.push((page, f));
    }
    for c in &f.children {
        walk(c, page, pred, out);
    }
}

fn all<'a>(
    layout: &'a PagedLayout,
    pred: &dyn Fn(&Fragment) -> bool,
) -> Vec<(usize, &'a Fragment)> {
    let mut out = Vec::new();
    for (i, p) in layout.pages.iter().enumerate() {
        for f in &p.fragments {
            walk(f, i, pred, &mut out);
        }
    }
    out
}

/// Every box fragment of elements with this class: (page, fragment).
fn find<'a>(
    layout: &'a PagedLayout,
    s: &StyledDocument,
    tree: &BoxTree,
    class: &str,
) -> Vec<(usize, &'a Fragment)> {
    all(layout, &|f: &Fragment| {
        matches!(f.kind, FragmentKind::Box)
            && tree
                .get(f.id)
                .node
                .and_then(|n| s.document.element(n))
                .and_then(|e| e.attr("class"))
                .is_some_and(|c| c.split_whitespace().any(|c| c == class))
    })
}

fn rect(layout: &PagedLayout, s: &StyledDocument, tree: &BoxTree, class: &str) -> Rect {
    find(layout, s, tree, class)
        .first()
        .unwrap_or_else(|| panic!("no fragment for .{class}"))
        .1
        .rect
}

fn xywh(r: Rect) -> (f32, f32, f32, f32) {
    (r.x.round(), r.y.round(), r.width.round(), r.height.round())
}

/// The line fragments of the document: (page, rect, text).
fn lines(layout: &PagedLayout) -> Vec<(usize, Rect, String)> {
    all(layout, &|f: &Fragment| {
        matches!(f.kind, FragmentKind::Line { .. })
    })
    .into_iter()
    .map(|(p, f)| match &f.kind {
        FragmentKind::Line { text, .. } => (p, f.rect, text.clone()),
        _ => unreachable!(),
    })
    .collect()
}

/// The left edge of the first glyph of a line, from the page's left edge.
fn line_start(layout: &PagedLayout, text: &str) -> f32 {
    let (_, f) = all(layout, &|f: &Fragment| {
        matches!(&f.kind, FragmentKind::Line { text: t, .. } if t.starts_with(text))
    })
    .into_iter()
    .next()
    .unwrap_or_else(|| panic!("no line starting with {text:?}"));
    let FragmentKind::Line { line, .. } = &f.kind else {
        unreachable!()
    };
    f.rect.x + line.offset
}

#[test]
fn floats_go_left_and_right_and_stack() {
    let (s, tree, layout) = run(
        "<div class=l1 style='float: left; width: 50px; height: 40px'></div>
         <div class=l2 style='float: left; width: 60px; height: 20px'></div>
         <div class=r style='float: right; width: 70px; height: 30px; margin: 5px'></div>
         <div class=l3 style='float: left; width: 300px; height: 10px'></div>",
    );
    assert_eq!(
        xywh(rect(&layout, &s, &tree, "l1")),
        (20.0, 20.0, 50.0, 40.0)
    );
    // Next to the first float.
    assert_eq!(
        xywh(rect(&layout, &s, &tree, "l2")),
        (70.0, 20.0, 60.0, 20.0)
    );
    // Right float with its margins: margin box 80 wide at the right edge.
    assert_eq!(
        xywh(rect(&layout, &s, &tree, "r")),
        (305.0, 25.0, 70.0, 30.0)
    );
    // Too wide beside them: below the floats it overlaps (l2 ends at 40, r at 60,
    // l1 at 60).
    assert_eq!(
        xywh(rect(&layout, &s, &tree, "l3")),
        (20.0, 60.0, 300.0, 10.0)
    );
}

#[test]
fn lines_get_shorter_beside_floats() {
    let words = "word ".repeat(40);
    let (s, tree, layout) = run(&format!(
        "<div class=f style='float: left; width: 100px; height: 45px'></div><p>{words}</p>"
    ));
    assert_eq!(
        xywh(rect(&layout, &s, &tree, "f")),
        (20.0, 20.0, 100.0, 45.0)
    );
    let ls = lines(&layout);
    // The paragraph box is not moved, its first three lines (20px each, up to y=80
    // which crosses the float's bottom at 65) start right of the float; the rest use
    // the full width.
    for (i, (_, r, _)) in ls.iter().enumerate() {
        assert_eq!(r.x, 20.0);
        assert_eq!(r.y, 20.0 + 20.0 * i as f32);
    }
    let first = &ls[0].2;
    let starts: Vec<f32> = ls
        .iter()
        .map(|(_, r, t)| {
            let _ = t;
            r.x
        })
        .collect();
    assert!(starts.iter().all(|&x| x == 20.0));
    assert!(line_start(&layout, first) >= 120.0 - 0.5);
    let fourth = &ls[3].2;
    assert!((line_start(&layout, fourth) - 20.0).abs() < 0.5);
    // Lines beside the float are shorter.
    assert!(ls[0].2.len() < ls[3].2.len());
}

#[test]
fn float_inside_a_paragraph_and_right_aligned_text() {
    let words = "word ".repeat(30);
    let (s, tree, layout) = run(&format!(
        "<p style='text-align: right'><span>Start</span>
         <img class=f alt='' style='float: right; width: 80px; height: 30px'> {words}</p>"
    ));
    // The float goes to the top of the paragraph, on the right.
    assert_eq!(
        xywh(rect(&layout, &s, &tree, "f")),
        (300.0, 20.0, 80.0, 30.0)
    );
    // Right-aligned lines beside it end at its left edge.
    let all_lines = lines(&layout);
    let first = all_lines.first().unwrap();
    let FragmentKind::Line { line, .. } = &find_line(&layout, &first.2).kind else {
        unreachable!()
    };
    assert!((first.1.x + line.offset + line.width - 300.0).abs() < 1.0);
}

fn find_line<'a>(layout: &'a PagedLayout, text: &str) -> &'a Fragment {
    all(
        layout,
        &|f: &Fragment| matches!(&f.kind, FragmentKind::Line { text: t, .. } if t == text),
    )[0]
    .1
}

#[test]
fn clear_moves_below_floats() {
    let (s, tree, layout) = run("<div style='float: left; width: 50px; height: 40px'></div>
         <div style='float: right; width: 50px; height: 70px'></div>
         <div class=a style='clear: left; height: 10px; margin-top: 10px'></div>
         <div class=b style='clear: both; height: 10px'></div>
         <div class=c style='clear: right; height: 10px; margin-top: 30px'></div>");
    // Below the left float (40px), the margin absorbed by the clearance.
    assert_eq!(rect(&layout, &s, &tree, "a").y, 60.0);
    // Below both (the right one ends at 90).
    assert_eq!(rect(&layout, &s, &tree, "b").y, 90.0);
    // Already below the floats: the margin applies.
    assert_eq!(rect(&layout, &s, &tree, "c").y, 130.0);
}

#[test]
fn block_formatting_contexts_contain_and_avoid_floats() {
    let (s, tree, layout) = run(
        "<div class=root style='display: flow-root; border: 1px solid'>
           <div style='float: left; width: 50px; height: 60px'></div>
           <p>short</p>
         </div>
         <div class=plain><div style='float: left; width: 50px; height: 40px'></div></div>
         <div class=bfc style='display: flow-root; height: 10px'></div>
         <div class=t style='display: flex; height: 10px'></div>",
    );
    // A flow root grows to contain its float: 60 + 2 borders.
    assert_eq!(rect(&layout, &s, &tree, "root").height, 62.0);
    // A plain block does not.
    let plain = rect(&layout, &s, &tree, "plain");
    assert_eq!((plain.y, plain.height), (82.0, 0.0));
    // Block formatting context roots beside a float are narrowed next to it.
    assert_eq!(
        xywh(rect(&layout, &s, &tree, "bfc")),
        (70.0, 82.0, 310.0, 10.0)
    );
    assert_eq!(
        xywh(rect(&layout, &s, &tree, "t")),
        (70.0, 92.0, 310.0, 10.0)
    );
}

#[test]
fn a_float_that_does_not_fit_moves_to_the_next_page() {
    let (s, tree, layout) = run("<div style='height: 200px'></div>
         <div class=f style='float: left; width: 50px; height: 100px; break-inside: avoid'></div>
         <p class=after>after</p>");
    let f = find(&layout, &s, &tree, "f");
    assert_eq!(f.len(), 1);
    assert_eq!((f[0].0, f[0].1.rect.y), (1, 20.0));
    // The content after the float goes on where it was, on the first page
    // (CSS Fragmentation 3, section 4.1).
    assert_eq!(find(&layout, &s, &tree, "after")[0].0, 0);
}

#[test]
fn relative_offsets_move_fragments() {
    let (s, tree, layout) = run(
        "<div class=a style='position: relative; top: 5px; left: 10px; height: 20px'>
           <p class=inner>text</p></div>
         <div class=b style='position: relative; bottom: 5px; right: 10px; height: 20px'></div>
         <div class=c style='height: 20px'></div>",
    );
    assert_eq!(
        xywh(rect(&layout, &s, &tree, "a")),
        (30.0, 25.0, 360.0, 20.0)
    );
    // Descendants move with the box.
    assert_eq!(rect(&layout, &s, &tree, "inner").y, 25.0);
    assert_eq!(
        xywh(rect(&layout, &s, &tree, "b")),
        (10.0, 35.0, 360.0, 20.0)
    );
    // The flow is not affected.
    assert_eq!(rect(&layout, &s, &tree, "c").y, 60.0);
}

#[test]
fn absolute_boxes_use_their_containing_block() {
    let (s, tree, layout) = run("<div style='height: 30px'></div>
         <div class=cb style='position: relative; margin-left: 40px; width: 200px; height: 100px;
              border: 5px solid; padding: 10px'>
           <div class=tl style='position: absolute; top: 0; left: 0; width: 20px; height: 20px'></div>
           <div class=br style='position: absolute; right: 10px; bottom: 10px; width: 20px; height: 20px'></div>
           <div class=st style='position: absolute; left: 0; right: 0; top: 50%; height: 10px'></div>
           <div class=c style='position: absolute; left: 0; right: 0; width: 100px; margin: 0 auto; top: 0; height: 5px'></div>
           <p class=flow>in flow</p>
           <div class=static style='position: absolute'>static</div>
         </div>
         <div class=icb style='position: absolute; top: 10px; right: 10px; width: 30px; height: 30px'></div>");
    let cb = rect(&layout, &s, &tree, "cb");
    assert_eq!(xywh(cb), (60.0, 50.0, 230.0, 130.0));
    // Padding box: (65, 55) 220 x 120.
    assert_eq!(
        xywh(rect(&layout, &s, &tree, "tl")),
        (65.0, 55.0, 20.0, 20.0)
    );
    assert_eq!(
        xywh(rect(&layout, &s, &tree, "br")),
        (255.0, 145.0, 20.0, 20.0)
    );
    // Stretched between left and right; top is half the padding box height.
    assert_eq!(
        xywh(rect(&layout, &s, &tree, "st")),
        (65.0, 115.0, 220.0, 10.0)
    );
    // Centered by auto margins.
    assert_eq!(
        xywh(rect(&layout, &s, &tree, "c")),
        (125.0, 55.0, 100.0, 5.0)
    );
    // Out of flow: the paragraph starts at the content box top.
    assert_eq!(rect(&layout, &s, &tree, "flow").y, 65.0);
    // Static position: where it would have been in the flow, shrink-to-fit.
    let st = rect(&layout, &s, &tree, "static");
    assert_eq!((st.x, st.y), (75.0, 85.0));
    assert!(st.width < 100.0);
    // No positioned ancestor: the page area of the first page.
    assert_eq!(
        xywh(rect(&layout, &s, &tree, "icb")),
        (340.0, 30.0, 30.0, 30.0)
    );
}

#[test]
fn absolute_boxes_inside_inline_content_and_flex_containers() {
    let (s, tree, layout) = run("<div style='position: relative'>
           <p>first line<span class=a style='position: absolute; left: 0; width: 5px; height: 5px'></span></p>
           <div class=flex style='display: flex; height: 40px'>
             <div class=item style='width: 30px; height: 10px'></div>
             <div class=abs style='position: absolute; width: 10px; height: 10px'></div>
             <div class=item2 style='width: 30px; height: 10px'></div>
           </div>
         </div>");
    // At its line, at the left offset.
    assert_eq!(xywh(rect(&layout, &s, &tree, "a")), (20.0, 20.0, 5.0, 5.0));
    // Not a flex item: the two items are next to each other.
    assert_eq!(rect(&layout, &s, &tree, "item2").x, 50.0);
    // Static position at the container's content box.
    let abs = rect(&layout, &s, &tree, "abs");
    assert_eq!((abs.x, abs.y), (20.0, 40.0));
}

#[test]
fn fixed_boxes_repeat_on_every_page() {
    let (s, tree, layout) = run("<div style='height: 500px'></div>
         <div class=fx style='position: fixed; bottom: 0; left: 0; right: 0; height: 10px'></div>
         <div style='height: 100px'></div>");
    assert_eq!(layout.pages.len(), 3);
    let fx = find(&layout, &s, &tree, "fx");
    assert_eq!(fx.len(), 3);
    for (i, (page, f)) in fx.iter().enumerate() {
        assert_eq!(*page, i);
        assert_eq!(xywh(f.rect), (20.0, 270.0, 360.0, 10.0));
        // The copy on the page of its static position carries the content.
        assert_eq!(f.repeated, *page != 1);
    }
}

#[test]
fn nested_fixed_boxes_are_placed_once_per_page() {
    // Each fixed box is on every page once, however deep fixed boxes nest (placing
    // the inner ones again from every copy of the outer ones grew as pages^depth).
    let open = "<div style='position: fixed; top: 0'>".repeat(12);
    let close = "</div>".repeat(12);
    let (s, tree, layout) = run(&format!(
        "<div style='height: 500px'></div>{open}<div class=in style='height: 5px'></div>{close}\
         <div style='height: 100px'></div>"
    ));
    assert_eq!(layout.pages.len(), 3);
    let copies = find(&layout, &s, &tree, "in");
    let pages: Vec<usize> = copies.iter().map(|(page, _)| *page).collect();
    assert_eq!(pages, [0, 1, 2]);
}

#[test]
fn no_placeholders_remain() {
    let (_, _, layout) = run("<div style='position: absolute'>
           <div style='position: absolute'><span style='position: absolute'>x</span></div>
         </div><p>text <b style='position: fixed'>f</b></p>");
    assert!(
        all(&layout, &|f: &Fragment| matches!(
            f.kind,
            FragmentKind::Placeholder
        ))
        .is_empty()
    );
}

#[test]
fn a_cleared_flow_root_takes_the_full_width_below_the_floats() {
    let (_, _, l) = run(r#"<div style="float:left; width:100px; height:100px"></div>
<div style="float:left; width:100px; height:100px"></div>
<div id="r" style="display:flow-root; clear:both; height:10px"></div>"#);
    let root = l.pages[0].fragments[0].children[0].children[2].rect;
    assert_eq!((root.x, root.y, root.width), (20.0, 120.0, 360.0));
}

#[test]
fn float_percentage_heights_use_the_parent() {
    let (s, tree, layout) = run(
        "<div style='height: 120px; width: 400px; display: flow-root'>\
         <div class=a style='float: left; width: 150px; height: 100%'>\
         <div class=in style='height: 50%'></div></div>\
         <div class=b style='float: left; width: 150px; height: 100%; margin-left: 10px'></div>\
         </div>",
    );
    assert_eq!(
        xywh(rect(&layout, &s, &tree, "a")),
        (20.0, 20.0, 150.0, 120.0)
    );
    assert_eq!(
        xywh(rect(&layout, &s, &tree, "in")),
        (20.0, 20.0, 150.0, 60.0)
    );
    assert_eq!(
        xywh(rect(&layout, &s, &tree, "b")),
        (180.0, 20.0, 150.0, 120.0)
    );
}

#[test]
fn translations_move_fragments_by_their_own_size() {
    let (s, tree, layout) = run(
        "<div class=a style='transform: translate(10px, 50%); height: 20px'></div>
         <div class=c style='height: 20px'></div>",
    );
    assert_eq!(
        xywh(rect(&layout, &s, &tree, "a")),
        (30.0, 30.0, 360.0, 20.0)
    );
    // The flow is not affected.
    assert_eq!(rect(&layout, &s, &tree, "c").y, 40.0);
}
