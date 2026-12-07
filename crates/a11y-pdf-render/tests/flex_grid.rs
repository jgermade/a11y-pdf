//! Flex and grid layout: sizes and positions from taffy, item content, intrinsic sizes,
//! the grid properties and pagination between rows.
#![cfg(any(feature = "noto", feature = "dejavu"))]

use a11y_pdf_render::boxes::{BoxTree, build_box_tree};
use a11y_pdf_render::dom::Document;
use a11y_pdf_render::layout::{
    Fragment, FragmentKind, LayoutOptions, PagedLayout, Rect, layout_document,
};
use a11y_pdf_render::style::{StyleOptions, StyledDocument, style_document};
use a11y_pdf_render::text::{FontDb, TextContext};

const PAGE: &str = "<!doctype html><style>@page { size: 400px 300px; margin: 20px }
    body { margin: 0; font: 10px/20px sans-serif } p { margin: 0 }
    .blk { height: 20px }</style>";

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

/// Every box fragment of elements with this class: (page, fragment), in document order
/// of the fragments.
fn find<'a>(
    layout: &'a PagedLayout,
    s: &StyledDocument,
    tree: &BoxTree,
    class: &str,
) -> Vec<(usize, &'a Fragment)> {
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
    let pred = |f: &Fragment| {
        matches!(f.kind, FragmentKind::Box)
            && tree
                .get(f.id)
                .node
                .and_then(|n| s.document.element(n))
                .and_then(|e| e.attr("class"))
                .is_some_and(|c| c.split_whitespace().any(|c| c == class))
    };
    let mut out = Vec::new();
    for (i, p) in layout.pages.iter().enumerate() {
        for f in &p.fragments {
            walk(f, i, &pred, &mut out);
        }
    }
    out
}

fn rects(layout: &PagedLayout, s: &StyledDocument, tree: &BoxTree, class: &str) -> Vec<Rect> {
    let mut r: Vec<Rect> = find(layout, s, tree, class)
        .into_iter()
        .map(|(_, f)| f.rect)
        .collect();
    r.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
    r
}

fn xywh(r: &Rect) -> (f32, f32, f32, f32) {
    (r.x, r.y, r.width, r.height)
}

/// A block of a given width and height, with known intrinsic widths.
fn w(px: u32, class: &str) -> String {
    format!("<div class='blk {class}' style='width: {px}px'></div>")
}

#[test]
fn flex_rows_grow_shrink_and_align() {
    let (s, tree, layout) = run(&format!(
        "<div class=c style='display: flex; gap: 10px; align-items: center; height: 60px'>
         {}<div class='blk i' style='flex: 1'></div>{}</div>",
        w(50, "i"),
        w(30, "i")
    ));
    let items: Vec<_> = rects(&layout, &s, &tree, "i").iter().map(xywh).collect();
    // 360 - 50 - 30 - 2 gaps = 260 for the growing item; centered in 60px.
    assert_eq!(
        items,
        [
            (20.0, 40.0, 50.0, 20.0),
            (80.0, 40.0, 260.0, 20.0),
            (350.0, 40.0, 30.0, 20.0)
        ]
    );

    // Too wide: items shrink in proportion to their base sizes.
    let (s, tree, layout) = run(&format!(
        "<div style='display: flex; width: 100px'>{}{}</div>",
        w(100, "i"),
        w(100, "i")
    ));
    let widths: Vec<f32> = rects(&layout, &s, &tree, "i")
        .iter()
        .map(|r| r.width)
        .collect();
    assert_eq!(widths, [50.0, 50.0]);

    // justify-content and stretch with a percentage and calc() basis.
    let (s, tree, layout) = run(
        "<div style='display: flex; justify-content: space-between; height: 40px'>
         <div class=i style='width: 25%'></div><div class=i style='width: calc(50% - 80px)'>
         </div></div>",
    );
    let items: Vec<_> = rects(&layout, &s, &tree, "i").iter().map(xywh).collect();
    assert_eq!(
        items,
        [(20.0, 20.0, 90.0, 40.0), (280.0, 20.0, 100.0, 40.0)]
    );
}

#[test]
fn flex_columns_order_and_text_items() {
    let (s, tree, layout) = run(
        "<div style='display: flex; flex-direction: column; align-items: flex-end'>
         <p class='i two' style='order: 2'>Second</p><p class='i one'>First</p>
         Loose text</div>",
    );
    let one = rects(&layout, &s, &tree, "one")[0];
    let two = rects(&layout, &s, &tree, "two")[0];
    assert_eq!(one.y, 20.0);
    // The loose text is an anonymous item (order 0), between the two.
    assert_eq!(two.y, 60.0);
    assert!((one.x + one.width - 380.0).abs() < 0.01, "{one:?}");
    assert!(one.width < 60.0, "shrinks to its text: {one:?}");
}

#[test]
fn flex_lines_break_between_pages() {
    let items: String = (0..14)
        .map(|_| "<div class=i style='width: 100px; height: 50px'></div>")
        .collect();
    let (s, tree, layout) = run(&format!(
        "<p>before</p><div class=c style='display: flex; flex-wrap: wrap;
         gap: 10px 20px; border: 2px solid; padding: 5px'>{items}</div><p class=after>x</p>"
    ));
    assert_eq!(layout.pages.len(), 2);
    let pages: Vec<usize> = find(&layout, &s, &tree, "i")
        .iter()
        .map(|(p, _)| *p)
        .collect();
    // Four lines of three on the first page: from y 47, 50px lines and 10px gaps, the
    // last ending at 277.
    assert_eq!(pages.iter().filter(|&&p| p == 0).count(), 12);
    let second: Vec<f32> = find(&layout, &s, &tree, "i")
        .iter()
        .filter(|(p, _)| *p == 1)
        .map(|(_, f)| f.rect.y)
        .collect();
    // The gap before the first line of the page is dropped.
    assert_eq!(second, [20.0, 20.0]);
    let c = find(&layout, &s, &tree, "c");
    assert!(c[0].1.continues_after && c[1].1.continues_before);
    // The line, then the padding and border below it.
    assert_eq!(c[1].1.rect.height, 57.0);
    assert_eq!(rects(&layout, &s, &tree, "after")[0].y, 77.0);
}

#[test]
fn grid_tracks_areas_and_placement() {
    let (s, tree, layout) = run(
        "<div style='display: grid; grid-template-columns: [left] 100px repeat(2, 1fr)
         [right]; grid-auto-rows: minmax(30px, auto); gap: 10px'>
         <div class='i a' style='grid-column: span 2'></div><div class='i b'></div>
         <div class='i c' style='grid-column: left / right'></div>
         <div class='i d' style='grid-row: 4; grid-column: -2'></div></div>",
    );
    // Columns: 100, 120, 120 (360 - 100 - 2 gaps, shared).
    let get = |c: &str| xywh(&rects(&layout, &s, &tree, c)[0]);
    assert_eq!(get("a"), (20.0, 20.0, 230.0, 30.0));
    assert_eq!(get("b"), (260.0, 20.0, 120.0, 30.0));
    assert_eq!(get("c"), (20.0, 60.0, 360.0, 30.0));
    // An empty implicit row (row 3) stays at its minimum.
    assert_eq!(get("d"), (260.0, 140.0, 120.0, 30.0));

    let (s, tree, layout) = run(
        "<div style='display: grid; grid-template: \"head head\" 40px \"nav main\" 1fr
         / 80px auto; height: 200px'>
         <p class=m style='grid-area: main'>Main</p><p class=h style='grid-area: head'>
         Head</p><p class=n style='grid-area: nav'>Nav</p></div>",
    );
    let get = |c: &str| xywh(&rects(&layout, &s, &tree, c)[0]);
    assert_eq!(get("h"), (20.0, 20.0, 360.0, 40.0));
    assert_eq!(get("n"), (20.0, 60.0, 80.0, 160.0));
    assert_eq!(get("m"), (100.0, 60.0, 280.0, 160.0));
}

#[test]
fn grid_rows_split_across_pages() {
    let lines: String = (0..20)
        .map(|i| format!("<p class=l>line {i}</p>"))
        .collect();
    let (s, tree, layout) = run(&format!(
        "<p>before</p><div style='display: grid; grid-template-columns: 1fr 1fr'>
         <div>side</div><div>{lines}</div></div>"
    ));
    assert_eq!(layout.pages.len(), 2);
    let per_page: Vec<usize> = (0..2)
        .map(|p| {
            find(&layout, &s, &tree, "l")
                .iter()
                .filter(|(q, _)| *q == p)
                .count()
        })
        .collect();
    // 12 lines fit after "before" (240px), the rest go on.
    assert_eq!(per_page, [12, 8]);
    for (_, f) in find(&layout, &s, &tree, "l") {
        assert!(
            f.rect.y >= 20.0 && f.rect.y + f.rect.height <= 280.01,
            "{:?}",
            f.rect
        );
    }
}

#[test]
fn intrinsic_sizes_of_containers() {
    // An inline flex container shrinks to its items, and sits on the line.
    let (s, tree, layout) = run(&format!(
        "<p>Text <span class=c style='display: inline-flex; gap: 4px'>{}{}</span> end</p>",
        w(20, "").replace("div", "span"),
        w(30, "").replace("div", "span")
    ));
    let c = rects(&layout, &s, &tree, "c")[0];
    assert_eq!(c.width, 54.0);
    assert!(c.x > 20.0);

    // A grid inside an inline block: the block takes the grid's max-content width.
    let (s, tree, layout) = run(&format!(
        "<div class=o style='display: inline-block'><div style='display: grid;
         grid-template-columns: auto auto; column-gap: 5px'>{}{}</div></div>",
        w(40, ""),
        w(25, "")
    ));
    assert_eq!(rects(&layout, &s, &tree, "o")[0].width, 70.0);
}

#[test]
fn grid_style_values() {
    use a11y_pdf_render::style::grid::{GridLine, TrackBreadth, TrackListItem, TrackSize};
    use a11y_pdf_render::style::properties::ItemAlign;
    let s = style_document(
        Document::parse(
            "<div id=a style='grid-area: x / 2 / span 3; grid-template-columns: [a] 1fr
             repeat(auto-fill, minmax(10em, 1fr)) fit-content(50%); place-items: center end;
             grid-auto-flow: column dense'></div>",
        ),
        &StyleOptions::default(),
    );
    let tree = build_box_tree(&s);
    let b = (0..tree.len())
        .map(|i| tree.get(a11y_pdf_render::boxes::BoxId(i)))
        .find(|b| {
            b.node
                .and_then(|n| s.document.element(n))
                .is_some_and(|e| e.attr("id") == Some("a"))
        })
        .expect("box");
    let st = &b.style;
    assert_eq!(st.grid_row_start, GridLine::Named("x".into(), 0));
    assert_eq!(st.grid_column_start, GridLine::Line(2));
    assert_eq!(st.grid_row_end, GridLine::Span(3));
    // An omitted end copies its start only when that is a lone name.
    assert_eq!(st.grid_column_end, GridLine::Auto);
    let cols = &st.grid_template_columns;
    assert_eq!(cols.names[0], ["a"]);
    assert_eq!(
        cols.items[0],
        TrackListItem::Track(TrackSize::Breadth(TrackBreadth::Fr(1.0)))
    );
    assert!(
        matches!(&cols.items[1], TrackListItem::Repeat { tracks, .. }
        if matches!(tracks[0], TrackSize::MinMax(TrackBreadth::Length(l), TrackBreadth::Fr(_))
            if l.px == 160.0))
    );
    assert!(matches!(
        cols.items[2],
        TrackListItem::Track(TrackSize::FitContent(_))
    ));
    assert!(st.grid_auto_flow.column && st.grid_auto_flow.dense);
    assert_eq!(st.align_items, ItemAlign::Center);
    assert_eq!(st.justify_items, ItemAlign::End);
}

#[test]
fn flex_items_split_inside_and_their_overflow_continues() {
    let (s, tree, layout) = run(
        "<div style='height: 200px'></div><div style='display: flex'>
         <div class=i style='width: 50px; height: 10px'><div class=o style='height: 100px'></div></div>
         <div class=j style='width: 50px; height: 100px'></div></div>",
    );
    // 60px are left on the first page: the 100px item splits there, and the content
    // overflowing the 10px item continues on the next page.
    let j = find(&layout, &s, &tree, "j");
    assert_eq!(j.len(), 2);
    assert_eq!((j[0].0, j[0].1.rect.height), (0, 60.0));
    assert_eq!((j[1].0, j[1].1.rect.height), (1, 40.0));
    let o = find(&layout, &s, &tree, "o");
    assert_eq!(o.len(), 2);
    assert_eq!((o[1].0, o[1].1.rect.y, o[1].1.rect.height), (1, 20.0, 40.0));
}

#[test]
fn size_containment_makes_boxes_monolithic() {
    let (s, tree, layout) = run(
        "<div style='height: 200px'></div><div class=m style='contain: size; height: 100px'>
         <p>text</p></div><div class=e style='contain: size'><p>gone</p></div>",
    );
    // It does not fit the 60px left: it moves to the next page whole.
    let m = find(&layout, &s, &tree, "m");
    assert_eq!(m.len(), 1);
    assert_eq!(
        (m[0].0, m[0].1.rect.y, m[0].1.rect.height),
        (1, 20.0, 100.0)
    );
    // Sized as if empty.
    assert_eq!(rects(&layout, &s, &tree, "e")[0].height, 0.0);
}

#[test]
fn grid_rows_keep_their_tracks_across_pages() {
    // Rows of 200px, 100px (empty) and 60px with a 20px gap; 260px pages. The item
    // aligned to the end of the first row stays there, and the empty row splits.
    let (s, tree, layout) = run(
        "<div style='display: grid; grid-template-rows: 200px 100px 60px; row-gap: 20px'>
         <div class=a style='height: 50px; align-self: end'></div>
         <div class=c style='grid-row: 3'></div></div>",
    );
    let a = find(&layout, &s, &tree, "a");
    assert_eq!((a[0].0, a[0].1.rect.y), (0, 170.0));
    // Row 2 runs from 240 to 340: 40px on the first page, 60px on the second (20 to
    // 80); then the gap, and row 3.
    let c = find(&layout, &s, &tree, "c");
    assert_eq!((c[0].0, c[0].1.rect.y), (1, 100.0));
}

#[test]
fn each_line_of_a_column_flex_container_breaks_on_its_own() {
    // Two lines of a column flex container in columns of 100px: a forced break moves
    // the rest of its line only; an item that cannot be split moves whole.
    let (s, tree, layout) = run(
        "<div style='columns: 4; column-fill: auto; gap: 0; width: 160px; height: 100px'>
         <div style='display: flex; flex-flow: column wrap; height: 200px'>
           <div class=a style='width: 20px; height: 50px'></div>
           <div class=a style='width: 20px; height: 50px; break-before: column'></div>
           <div class=a style='width: 20px; height: 100px'></div>
           <div class=b style='width: 20px; height: 80px'></div>
           <div class=b style='width: 20px; height: 40px; break-inside: avoid'></div>
         </div></div>",
    );
    let place = |class: &str| -> Vec<(f32, f32, f32)> {
        rects(&layout, &s, &tree, class)
            .iter()
            .map(|r| (r.x, r.y, r.height))
            .collect()
    };
    // Line 1 (columns at x 20, 60, 100): 50, then 50 at the top of the second column
    // and 100 after it, across the second and third (sorted by y, then x).
    assert_eq!(
        place("a"),
        [
            (20.0, 20.0, 50.0),
            (60.0, 20.0, 50.0),
            (100.0, 20.0, 50.0),
            (60.0, 70.0, 50.0)
        ]
    );
    // Line 2, 20px to the right: 80, then 40 moved whole to the second column.
    assert_eq!(place("b"), [(40.0, 20.0, 80.0), (80.0, 20.0, 40.0)]);
}

#[test]
fn an_avoided_break_before_a_first_child_keeps_the_box_before_with_it() {
    // The break-before: avoid of the flex container's first item's first child applies
    // between the container and the block before it.
    let (s, tree, layout) = run(
        "<div style='columns: 2; column-fill: auto; gap: 0; width: 100px; height: 100px'>
         <div style='height: 50px'></div><div class=x style='height: 50px'></div>
         <div style='display: flex'><div><div style='height: 25px; break-before: avoid'>
         </div></div></div></div>",
    );
    assert_eq!(
        xywh(&rects(&layout, &s, &tree, "x")[0]),
        (70.0, 20.0, 50.0, 50.0)
    );
}

#[test]
fn the_overflow_of_an_item_that_fits_continues_in_the_next_column() {
    let (s, tree, layout) = run(
        "<div style='columns: 2; column-fill: auto; gap: 0; width: 100px; height: 100px'>
         <div style='display: flex; flex-direction: column; width: 50px'>
           <div style='height: 10px'><div class=o style='height: 150px'></div></div>
           <div class=n style='height: 10px'></div></div></div>",
    );
    let o: Vec<_> = rects(&layout, &s, &tree, "o").iter().map(xywh).collect();
    assert_eq!(o, [(20.0, 20.0, 50.0, 100.0), (70.0, 20.0, 50.0, 50.0)]);
    // The next item follows the 10px item, not its overflow.
    assert_eq!(
        xywh(&rects(&layout, &s, &tree, "n")[0]),
        (20.0, 30.0, 50.0, 10.0)
    );
}

#[test]
fn the_last_item_does_not_break_away_from_the_bottom_border() {
    let (s, tree, layout) = run(
        "<div style='columns: 2; column-fill: auto; gap: 0; width: 100px; height: 100px'>
         <div style='height: 20px'></div>
         <div style='display: flex; flex-direction: column; border-bottom: 20px solid'>
           <div style='height: 40px; break-inside: avoid'></div>
           <div class=b style='height: 40px; break-inside: avoid'></div></div></div>",
    );
    assert_eq!(
        xywh(&rects(&layout, &s, &tree, "b")[0]),
        (70.0, 20.0, 50.0, 40.0)
    );
}

#[test]
fn percentages_in_a_flexed_item_refer_to_its_size() {
    let (s, tree, layout) = run(
        "<div style='display: flex; flex-direction: column; height: 200px'>
         <div style='flex: 1'><div class=p style='height: 50%'></div></div></div>",
    );
    assert_eq!(rects(&layout, &s, &tree, "p")[0].height, 100.0);
}

#[test]
fn grid_lanes_stack_items_in_the_shortest_lane() {
    // Three 50px column lanes with 10px gaps: auto items go where they start the
    // earliest (the first such lane), explicit ones in their lanes, spanning ones
    // below the lanes they span.
    let (s, tree, layout) = run(
        "<div class=c style='display: grid-lanes; grid-template-columns: repeat(3, 50px);
         gap: 10px; width: 170px'>
         <div class=a style='height: 40px'></div>
         <div class=b style='height: 20px'></div>
         <div class=d style='height: 30px; grid-column: 3'></div>
         <div class=e style='height: 10px'></div>
         <div class=f style='height: 10px; grid-column: span 2'></div>
         </div>",
    );
    let at = |class| xywh(&rects(&layout, &s, &tree, class)[0]);
    assert_eq!(at("a"), (20.0, 20.0, 50.0, 40.0));
    assert_eq!(at("b"), (80.0, 20.0, 50.0, 20.0));
    assert_eq!(at("d"), (140.0, 20.0, 50.0, 30.0));
    // Lane 2 ends first (at 40 + 10 gap).
    assert_eq!(at("e"), (80.0, 50.0, 50.0, 10.0));
    // Spanning two lanes: lanes 2 and 3 are free from 70, lanes 1 and 2 from 70 too;
    // the first wins.
    assert_eq!(at("f"), (20.0, 70.0, 110.0, 10.0));
    // The container is as tall as its tallest lane.
    assert_eq!(at("c"), (20.0, 20.0, 170.0, 60.0));
}

#[test]
fn grid_lanes_in_rows_place_items_side_by_side() {
    let (s, tree, layout) = run(
        "<div class=c style='display: grid-lanes; grid-template-rows: 30px 20px;
         column-gap: 5px; row-gap: 0; width: 200px'>
         <div class=a style='width: 40px'></div>
         <div class=b style='width: 10px'></div>
         <div class=d style='width: 20px'></div>
         </div>",
    );
    let at = |class| xywh(&rects(&layout, &s, &tree, class)[0]);
    // Items stretch to their lane's height.
    assert_eq!(at("a"), (20.0, 20.0, 40.0, 30.0));
    assert_eq!(at("b"), (20.0, 50.0, 10.0, 20.0));
    assert_eq!(at("d"), (35.0, 50.0, 20.0, 20.0));
    assert_eq!(at("c"), (20.0, 20.0, 200.0, 50.0));
}
