//! Page-margin boxes: generation per page, page counters, sizing and placement in the
//! page margins, alignment, and the cascade of `@page` rules.
#![cfg(any(feature = "noto", feature = "dejavu"))]

use a11y_pdf_render::boxes::{BoxTree, build_box_tree};
use a11y_pdf_render::dom::Document;
use a11y_pdf_render::layout::{
    Fragment, FragmentKind, LayoutOptions, PagedLayout, Rect, layout_document, layout_margin_boxes,
};
use a11y_pdf_render::style::{StyleOptions, style_document};
use a11y_pdf_render::text::{FontDb, TextContext};

/// Lays out `html` with margin boxes: pages are 400×300 with 40px margins, and the body
/// has a paragraph per item of `paragraphs`, 20px each.
fn run(page_css: &str, paragraphs: usize) -> (BoxTree, PagedLayout) {
    let body: String = (0..paragraphs)
        .map(|i| format!("<p>Para {i}</p>"))
        .collect();
    let html = format!(
        "<!doctype html><style>@page {{ size: 400px 300px; margin: 40px }} {page_css}
         body {{ margin: 0; font: 10px/20px sans-serif }} p {{ margin: 0 }}</style>{body}"
    );
    let s = style_document(Document::parse(&html), &StyleOptions::default());
    let mut tree = build_box_tree(&s);
    let mut cx = TextContext::new(FontDb::new());
    let options = LayoutOptions::default();
    let mut layout = layout_document(&s, &tree, &mut cx, &options);
    layout_margin_boxes(&s, &mut tree, &mut layout, &mut cx, &options);
    (tree, layout)
}

/// The margin boxes of a page: name, rectangle, and the text and rectangle of each line.
fn margin_boxes<'a>(
    tree: &BoxTree,
    layout: &'a PagedLayout,
    page: usize,
) -> Vec<(&'static str, &'a Fragment)> {
    layout.pages[page]
        .fragments
        .iter()
        .filter_map(|f| tree.margin_box(f.id).map(|name| (name, f)))
        .collect()
}

fn find<'a>(boxes: &[(&str, &'a Fragment)], name: &str) -> &'a Fragment {
    boxes
        .iter()
        .find(|(n, _)| *n == name)
        .unwrap_or_else(|| panic!("no {name} in {:?}", names(boxes)))
        .1
}

fn names(boxes: &[(&str, &Fragment)]) -> Vec<String> {
    boxes.iter().map(|(n, _)| n.to_string()).collect()
}

fn line(f: &Fragment) -> (String, Rect) {
    let l = f
        .children
        .iter()
        .find(|c| matches!(c.kind, FragmentKind::Line { .. }))
        .expect("a line");
    match &l.kind {
        FragmentKind::Line { text, .. } => (text.clone(), l.rect),
        _ => unreachable!(),
    }
}

/// The horizontal extent of the content of the first line of `f`, from the page's edge.
fn ink(f: &Fragment) -> (f32, f32) {
    let l = f
        .children
        .iter()
        .find(|c| matches!(c.kind, FragmentKind::Line { .. }))
        .expect("a line");
    let FragmentKind::Line { line, .. } = &l.kind else {
        unreachable!()
    };
    let x0 = l.rect.x + line.offset;
    (x0, x0 + line.width)
}

fn xywh(r: Rect) -> (f32, f32, f32, f32) {
    (r.x, r.y, r.width, r.height)
}

#[test]
fn page_counters_on_every_page() {
    let (tree, layout) = run(
        "@page { @top-center { content: 'Report' } \
         @bottom-center { content: 'Page ' counter(page) ' of ' counter(pages) } }",
        20,
    );
    assert_eq!(layout.pages.len(), 2);
    for (i, page) in ["Page 1 of 2", "Page 2 of 2"].iter().enumerate() {
        let boxes = margin_boxes(&tree, &layout, i);
        assert_eq!(names(&boxes), ["top-center", "bottom-center"]);
        assert_eq!(line(find(&boxes, "top-center")).0, "Report");
        assert_eq!(line(find(&boxes, "bottom-center")).0, *page);
        assert!(boxes.iter().all(|(_, f)| f.repeated));
    }
}

#[test]
fn top_and_bottom_boxes_fill_the_margin_bands() {
    let (tree, layout) = run(
        "@page { @top-center { content: 'Title' } @bottom-left { content: 'Left' } \
         @bottom-right { content: 'Right' } @top-left-corner { content: 'C' } }",
        1,
    );
    let boxes = margin_boxes(&tree, &layout, 0);
    // Alone on its edge, the center box takes the whole width between the corners.
    let top = find(&boxes, "top-center");
    assert_eq!(xywh(top.rect), (40.0, 0.0, 320.0, 40.0));
    // Centered text, centered vertically in the band.
    let (x0, x1) = ink(top);
    assert!(((x0 + x1) / 2.0 - 200.0).abs() < 0.5, "{x0}..{x1}");
    let (_, l) = line(top);
    assert!(((l.y + l.height / 2.0) - 20.0).abs() < 0.5, "{l:?}");
    // Two side boxes share the width in proportion to their content.
    let left = find(&boxes, "bottom-left");
    let right = find(&boxes, "bottom-right");
    assert_eq!(
        (left.rect.x, left.rect.y, left.rect.height),
        (40.0, 260.0, 40.0)
    );
    assert!((left.rect.width + right.rect.width - 320.0).abs() < 0.01);
    assert!((right.rect.x + right.rect.width - 360.0).abs() < 0.01);
    // Left-aligned and right-aligned text by default.
    assert!((ink(left).0 - 40.0).abs() < 0.5, "{:?}", ink(left));
    assert!((ink(right).1 - 360.0).abs() < 0.5, "{:?}", ink(right));
    // Corners take the corner of the page margins.
    assert_eq!(
        xywh(find(&boxes, "top-left-corner").rect),
        (0.0, 0.0, 40.0, 40.0)
    );
}

#[test]
fn center_box_stays_centered_beside_side_boxes() {
    let (tree, layout) = run(
        "@page { @top-left { content: 'A long left header' } @top-center { content: 'Mid' } \
         @top-right { content: 'R' } }",
        1,
    );
    let boxes = margin_boxes(&tree, &layout, 0);
    let center = find(&boxes, "top-center");
    let middle = center.rect.x + center.rect.width / 2.0;
    assert!((middle - 200.0).abs() < 0.01, "{:?}", center.rect);
    let left = find(&boxes, "top-left");
    let right = find(&boxes, "top-right");
    assert!((left.rect.width - right.rect.width).abs() < 0.01);
    assert!((left.rect.x + left.rect.width - center.rect.x).abs() < 0.01);
}

#[test]
fn side_boxes_and_styles() {
    let (tree, layout) = run(
        "@page { @left-middle { content: 'L'; vertical-align: top } \
         @right-bottom { content: 'R'; color: red; font-size: 8px; padding: 2px; \
         border-bottom: 1px solid } }",
        1,
    );
    let boxes = margin_boxes(&tree, &layout, 0);
    let left = find(&boxes, "left-middle");
    assert_eq!(xywh(left.rect), (0.0, 40.0, 40.0, 220.0));
    // `vertical-align: top` puts the line at the top of the box.
    assert!((line(left).1.y - 40.0).abs() < 0.01, "{:?}", line(left).1);
    let right = find(&boxes, "right-bottom");
    assert_eq!((right.rect.x, right.rect.width), (360.0, 40.0));
    // Only one box on the edge: it gets the whole height; its line sits at the bottom,
    // above the padding and the border.
    assert_eq!((right.rect.y, right.rect.height), (40.0, 220.0));
    let (_, l) = line(right);
    assert!((l.y + l.height - (260.0 - 3.0)).abs() < 0.01, "{l:?}");
    let style = &tree.get(right.id).style;
    assert_eq!(style.font_size, 8.0);
    assert_eq!(style.border_bottom_width, 1.0);
}

#[test]
fn page_selectors_cascade_and_none_suppresses() {
    let (tree, layout) = run(
        "@page { @top-right { content: 'Page ' counter(page, lower-roman) } } \
         @page :first { @top-right { content: none } } \
         @page :left { @top-right { content: 'Even ' counter(page) } }",
        30,
    );
    assert_eq!(layout.pages.len(), 3);
    assert!(margin_boxes(&tree, &layout, 0).is_empty());
    let text = |page| line(find(&margin_boxes(&tree, &layout, page), "top-right")).0;
    assert_eq!(text(1), "Even 2");
    assert_eq!(text(2), "Page iii");
}

#[test]
fn no_margin_boxes_without_content() {
    let (tree, layout) = run(
        "@page { @top-center { color: red } @bottom-center { content: normal } }",
        1,
    );
    assert!(margin_boxes(&tree, &layout, 0).is_empty());
}

#[test]
fn sized_margin_boxes_center_with_auto_margins_and_hug_the_page_area() {
    let (tree, layout) = run(
        "@page {
            @top-left-corner { content: ''; width: 10px; height: 10px; margin: auto }
            @top-left { content: ''; width: 20px; height: 10px; margin: auto }
            @bottom-right-corner { content: ''; width: 10px; height: 10px; margin: 3px }
            @left-top { content: ''; width: 10px; height: 20px; margin: 3px }
        }",
        1,
    );
    let boxes = margin_boxes(&tree, &layout, 0);
    // Centered in the 40×40 corner, and in the 40px tall margin.
    let corner = find(&boxes, "top-left-corner").rect;
    assert_eq!((corner.x, corner.y, corner.width), (15.0, 15.0, 10.0));
    assert_eq!(find(&boxes, "top-left").rect.y, 15.0);
    // Over-constrained: the margins facing away from the page area give way.
    let corner = find(&boxes, "bottom-right-corner").rect;
    assert_eq!((corner.x, corner.y), (363.0, 263.0));
    let side = find(&boxes, "left-top").rect;
    assert_eq!((side.x, side.y), (27.0, 43.0));
}

#[test]
fn margin_boxes_show_images_and_page_rules_take_custom_properties() {
    let html = "<!doctype html><style>:root { --m: 50px }
        @page { size: 400px 300px; margin: var(--m); @top-left { content: 'Logo ' url(logo.png) } }
        </style><p>x</p>";
    let s = style_document(Document::parse(html), &StyleOptions::default());
    let mut tree = build_box_tree(&s);
    let mut cx = TextContext::new(FontDb::new());
    let size = |src: &str| (src == "logo.png").then_some((30.0, 12.0));
    let options = LayoutOptions {
        image_size: Some(&size),
    };
    let mut layout = layout_document(&s, &tree, &mut cx, &options);
    layout_margin_boxes(&s, &mut tree, &mut layout, &mut cx, &options);
    assert_eq!(layout.pages[0].geometry.margin_top, 50.0);
    let boxes = margin_boxes(&tree, &layout, 0);
    let top_left = find(&boxes, "top-left");
    fn image(f: &Fragment) -> Option<Rect> {
        if matches!(f.kind, FragmentKind::Box) && f.children.is_empty() && f.rect.width == 30.0 {
            return Some(f.rect);
        }
        f.children.iter().find_map(image)
    }
    let img = image(top_left).expect("the image is laid out");
    assert_eq!(img.height, 12.0);
}
