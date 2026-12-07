//! Multi-column layout and fragmentation in columns.
#![cfg(any(feature = "noto", feature = "dejavu"))]

use a11y_pdf_render::boxes::{BoxTree, build_box_tree};
use a11y_pdf_render::dom::Document;
use a11y_pdf_render::layout::{
    Fragment, FragmentKind, LayoutOptions, PagedLayout, layout_document,
};
use a11y_pdf_render::style::{StyleOptions, StyledDocument, style_document};
use a11y_pdf_render::text::{FontDb, TextContext};

const PAGE: &str = "<style>@page { size: 400px 300px; margin: 50px }
    body { margin: 0; font: 10px/20px sans-serif }
    p { margin: 0 }</style>";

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

/// The page and border box of every fragment of the elements with this id prefix.
fn boxes(html: &str, prefix: &str) -> Vec<(String, usize, f32, f32, f32, f32)> {
    let (s, tree, layout) = run(html);
    fn walk(
        f: &Fragment,
        page: usize,
        s: &StyledDocument,
        tree: &BoxTree,
        prefix: &str,
        out: &mut Vec<(String, usize, f32, f32, f32, f32)>,
    ) {
        if matches!(f.kind, FragmentKind::Box)
            && let Some(id) = tree
                .get(f.id)
                .node
                .and_then(|n| s.document.element(n))
                .and_then(|e| e.attr("id"))
            && id.starts_with(prefix)
        {
            let r = f.rect;
            out.push((id.to_string(), page, r.x, r.y, r.width, r.height));
        }
        for c in &f.children {
            walk(c, page, s, tree, prefix, out);
        }
    }
    let mut out = Vec::new();
    for (i, p) in layout.pages.iter().enumerate() {
        for f in &p.fragments {
            walk(f, i, &s, &tree, prefix, &mut out);
        }
    }
    out
}

fn column_rules(layout: &PagedLayout) -> usize {
    fn count(f: &Fragment) -> usize {
        usize::from(matches!(f.kind, FragmentKind::ColumnRule { .. }))
            + f.children.iter().map(count).sum::<usize>()
    }
    layout
        .pages
        .iter()
        .flat_map(|p| &p.fragments)
        .map(count)
        .sum()
}

#[test]
fn content_is_balanced_between_the_columns() {
    let html = r#"<div id="m" style="columns: 2; column-gap: 0; width: 200px">
        <p id="p1">x</p><p id="p2">x</p><p id="p3">x</p><p id="p4">x</p></div>"#;
    let p = boxes(html, "p");
    let at: Vec<(f32, f32)> = p.iter().map(|b| (b.2, b.3)).collect();
    assert_eq!(
        at,
        [(50.0, 50.0), (50.0, 70.0), (150.0, 50.0), (150.0, 70.0)]
    );
    let m = boxes(html, "m");
    assert_eq!(m[0].5, 40.0, "{m:?}");
}

#[test]
fn column_count_width_and_gap() {
    // Columns of at least 90px with a 10px gap in 300px: three of 93.33px.
    let html = r#"<div style="column-width: 90px; column-gap: 10px; width: 300px">
        <p id="p1">x</p><p id="p2">x</p><p id="p3">x</p></div>"#;
    let p = boxes(html, "p");
    let x: Vec<f32> = p.iter().map(|b| b.2.round()).collect();
    assert_eq!(x, [50.0, 153.0, 257.0]);
    assert!(p.iter().all(|b| (b.4 - 93.33).abs() < 0.01), "{p:?}");
}

#[test]
fn column_fill_auto_fills_columns_in_turn() {
    let html = r#"<div style="columns: 2; column-gap: 0; column-fill: auto; height: 60px; width: 200px">
        <p id="p1">x</p><p id="p2">x</p><p id="p3">x</p><p id="p4">x</p></div>"#;
    let x: Vec<f32> = boxes(html, "p").iter().map(|b| b.2).collect();
    assert_eq!(x, [50.0, 50.0, 50.0, 150.0]);
}

#[test]
fn columns_continue_on_the_next_page() {
    // A page area 200px tall: 10 paragraphs a column, 20 a page.
    let ps: String = (0..25).map(|i| format!(r#"<p id="p{i}">x</p>"#)).collect();
    let html = format!(r#"<div style="columns: 2; column-gap: 0; width: 200px">{ps}</div>"#);
    let p = boxes(&html, "p");
    assert_eq!((p[9].1, p[9].2, p[9].3), (0, 50.0, 230.0));
    assert_eq!((p[10].1, p[10].2, p[10].3), (0, 150.0, 50.0));
    assert_eq!((p[20].1, p[20].2, p[20].3), (1, 50.0, 50.0));
    // The last row is balanced: three and two.
    assert_eq!((p[23].1, p[23].2, p[23].3), (1, 150.0, 50.0));
}

#[test]
fn rules_go_between_columns_with_content() {
    let html = r#"<div style="columns: 3; column-rule: 2px solid black; width: 300px">
        <p>x</p><p>x</p></div>"#;
    let (_, _, layout) = run(html);
    assert_eq!(column_rules(&layout), 1);
}

#[test]
fn balancing_honors_widows() {
    // Two paragraphs of two lines, widows: 2 — not one line a column.
    let html = r#"<div id="m" style="columns: 4; column-gap: 0; width: 200px; widows: 2; orphans: 1">
        <div id="a">X<br>X</div><div id="b">X<br>X</div></div>"#;
    let x: Vec<f32> = boxes(html, "a")
        .iter()
        .chain(boxes(html, "b").iter())
        .map(|b| b.2)
        .collect();
    assert_eq!(x, [50.0, 100.0]);
}

#[test]
fn a_forced_column_break_in_a_table_cell_moves_the_table() {
    let html = r#"<div style="columns: 2; column-fill: auto; gap: 0; width: 100px; height: 200px">
        <div id="a" style="height: 100px"></div>
        <div id="t" style="height: 100px; width: 100%; display: table">
          <div style="display: table-cell"></div>
          <div style="display: table-cell; break-before: column"></div>
        </div></div>"#;
    let t = boxes(html, "t");
    assert_eq!((t[0].2, t[0].3, t[0].5), (100.0, 50.0, 100.0), "{t:?}");
}

#[test]
fn a_forced_column_break_on_a_flex_item_starts_a_column() {
    let html = r#"<div style="columns: 2; column-fill: auto; gap: 0; width: 100px; height: 300px">
        <div style="display: flex; flex-wrap: wrap">
          <div id="i1" style="width: 50px; height: 100px"></div>
          <div id="i2" style="width: 50px; height: 100px; break-before: column"></div>
        </div></div>"#;
    let i = boxes(html, "i");
    assert_eq!((i[1].2, i[1].3), (100.0, 50.0), "{i:?}");
}

#[test]
fn an_absolute_box_continues_in_the_next_column() {
    let html = r#"<div style="columns: 2; column-fill: auto; gap: 0; width: 100px; height: 100px">
        <div style="position: relative; height: 50px">
          <div id="abs" style="position: absolute; top: 0; width: 50px; height: 150px"></div>
        </div></div>"#;
    let a = boxes(html, "abs");
    let parts: Vec<(f32, f32, f32)> = a.iter().map(|b| (b.2, b.3, b.5)).collect();
    assert_eq!(parts, [(50.0, 50.0, 100.0), (100.0, 50.0, 50.0)]);
}

#[test]
fn an_absolute_box_overflows_into_columns_beside_the_last() {
    // Two columns of 100px; the box starts in the second and goes on in a third, as
    // tall, beside it.
    let html = r#"<div style="columns: 2; column-fill: auto; gap: 0; width: 100px; height: 100px">
        <div style="position: relative">
          <div id="abs" style="position: absolute; top: 150px; width: 50px; height: 150px"></div>
        </div></div>"#;
    let a = boxes(html, "abs");
    let parts: Vec<(f32, f32, f32)> = a.iter().map(|b| (b.2, b.3, b.5)).collect();
    assert_eq!(parts, [(100.0, 100.0, 50.0), (150.0, 50.0, 100.0)]);
}

#[test]
fn a_fragmented_containing_block_is_as_tall_as_its_fragments() {
    // `bottom: 0` is against the end of the 150px box, in the second column.
    let html = r#"<div style="columns: 2; column-fill: auto; gap: 0; width: 100px; height: 100px">
        <div style="position: relative; height: 150px">
          <div id="abs" style="position: absolute; bottom: 0; width: 50px; height: 20px"></div>
        </div></div>"#;
    let a = boxes(html, "abs");
    assert_eq!((a[0].2, a[0].3), (100.0, 80.0), "{a:?}");
}

#[test]
fn a_fixed_box_in_a_transform_is_positioned_in_it() {
    let html = r#"<div style="height: 20px"></div>
        <div style="transform: translateX(0); height: 50px">
          <div id="fixed" style="position: fixed; top: 10px; width: 10px; height: 10px"></div>
        </div><div style="break-before: page"></div>"#;
    let f = boxes(html, "fixed");
    // Once, below the top of the transformed box, not on every page.
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!((f[0].1, f[0].3), (0, 80.0));
}

#[test]
fn a_box_of_fixed_height_ends_in_its_column() {
    // The content overflows the 50px box: its fragments stop where its height ends.
    let html = r#"<div style="columns: 3; column-fill: auto; gap: 0; width: 150px; height: 100px">
        <div style="height: 80px"></div>
        <div id="box" style="height: 50px"><div style="height: 200px"></div></div></div>"#;
    let b = boxes(html, "box");
    let heights: Vec<f32> = b.iter().map(|b| b.5).collect();
    assert_eq!(heights, [20.0, 30.0, 0.0], "{b:?}");
}

#[test]
fn a_table_is_at_least_as_tall_as_its_height() {
    let html = r#"<div id="t" style="display: table; height: 100px; border: 5px solid">
        <div style="display: table-cell">x</div></div>"#;
    let t = boxes(html, "t");
    // `box-sizing: content-box`: the height of the content, without the borders.
    assert_eq!(t[0].5, 110.0, "{t:?}");
}

#[test]
fn a_spanner_splits_the_columns_in_two_sets() {
    let html = r#"<div style="columns: 2; column-gap: 0; width: 200px">
        <p id="p1">x</p><p id="p2">x</p>
        <h2 id="s" style="column-span: all; margin: 0; height: 30px"></h2>
        <p id="p3">x</p><p id="p4">x</p></div>"#;
    let s = boxes(html, "s");
    assert_eq!((s[0].2, s[0].3, s[0].4), (50.0, 70.0, 200.0), "{s:?}");
    let at: Vec<(f32, f32)> = boxes(html, "p").iter().map(|b| (b.2, b.3)).collect();
    assert_eq!(
        at,
        [(50.0, 50.0), (150.0, 50.0), (50.0, 100.0), (150.0, 100.0)]
    );
}

#[test]
fn a_box_around_a_spanner_is_split_around_it() {
    let html = r#"<div style="columns: 2; column-gap: 0; width: 200px">
        <section id="w" style="border: 5px solid">
          <p>x</p><p>x</p>
          <h2 id="s" style="column-span: all; margin: 0; height: 30px"></h2>
          <p>x</p><p>x</p>
        </section></div>"#;
    let s = boxes(html, "s");
    assert_eq!((s[0].2, s[0].4), (50.0, 200.0), "{s:?}");
    // The section: one fragment per column on each side of the spanner; the first ones
    // have the top border, the last ones the bottom border.
    let w = boxes(html, "w");
    assert_eq!(w.len(), 4, "{w:?}");
    assert!(w[3].3 > s[0].3, "{w:?}");
}

#[test]
fn column_height_wraps_rows_inside_the_container() {
    let html = r#"<div id="m" style="columns: 2; column-gap: 0; row-gap: 10px; column-height: 40px;
        column-fill: auto; width: 200px">
        <p id="p1">x</p><p id="p2">x</p><p id="p3">x</p><p id="p4">x</p><p id="p5">x</p></div>"#;
    let at: Vec<(f32, f32)> = boxes(html, "p").iter().map(|b| (b.2, b.3)).collect();
    assert_eq!(
        at,
        [
            (50.0, 50.0),
            (50.0, 70.0),
            (150.0, 50.0),
            (150.0, 70.0),
            (50.0, 100.0)
        ]
    );
    assert_eq!(boxes(html, "m")[0].5, 90.0);
}

#[test]
fn overflow_hidden_contains_floats() {
    let html = r#"<div id="o" style="overflow: hidden">
        <div style="float: left; width: 10px; height: 50px"></div></div>"#;
    assert_eq!(boxes(html, "o")[0].5, 50.0);
}

#[test]
fn a_float_pushed_to_the_next_column_lets_the_content_after_it_stay() {
    let html = r#"<div style="columns: 2; column-fill: auto; gap: 0; width: 200px; height: 100px">
        <div style="height: 60px"></div>
        <div id="f" style="float: left; width: 50px; height: 80px; break-inside: avoid"></div>
        <div id="after" style="height: 20px"></div></div>"#;
    let f = boxes(html, "f");
    // (The page margin is 50px.)
    assert_eq!((f[0].2, f[0].3), (150.0, 50.0), "{f:?}");
    let a = boxes(html, "after");
    assert_eq!((a[0].2, a[0].3), (50.0, 110.0), "{a:?}");
}

#[test]
fn the_overflow_of_a_box_of_fixed_height_continues_in_the_next_column() {
    // The 50px box fits in the first column; what overflows it goes on in the second.
    let html = r#"<div style="columns: 2; column-fill: auto; gap: 0; width: 200px; height: 100px">
        <div style="height: 30px"></div>
        <div id="box" style="height: 50px"><div id="in" style="height: 150px"></div></div></div>"#;
    let b: Vec<(f32, f32, f32)> = boxes(html, "in").iter().map(|b| (b.2, b.3, b.5)).collect();
    // (The page margin is 50px.)
    assert_eq!(b, [(50.0, 80.0, 70.0), (150.0, 50.0, 80.0)], "{b:?}");
}

#[test]
fn a_row_that_avoids_a_break_before_it_moves_with_the_row_before() {
    let html = r#"<div style="columns: 2; column-fill: auto; gap: 0; width: 200px; height: 100px">
        <table style="border-spacing: 0">
          <tr id="r1" style="height: 40px"><td></td></tr>
          <tr id="r2" style="height: 40px"><td></td></tr>
          <tr id="r3" style="height: 40px; break-before: avoid"><td></td></tr></table></div>"#;
    let r: Vec<(String, f32)> = boxes(html, "r")
        .iter()
        .map(|b| (b.0.clone(), b.2))
        .collect();
    // (The page margin is 50px: the second column starts at 150px.)
    assert_eq!(r[1], ("r2".to_string(), 150.0), "{r:?}");
}

#[test]
fn a_line_break_alone_makes_one_line() {
    let html = r#"<div id="b"><br></div>"#;
    let one = boxes(r#"<div id="b">x</div>"#, "b")[0].5;
    assert_eq!(boxes(html, "b")[0].5, one);
}

#[test]
fn forced_breaks_beyond_the_column_count_overflow_to_the_side() {
    // Three columns of content in two: the third overflows beside them, in one row.
    let html = r#"<div style="columns: 2; gap: 0; width: 100px">
        <div id="a" style="height: 100px"></div>
        <div id="b" style="break-before: column; height: 90px"></div>
        <div id="c" style="break-before: column; height: 10px"></div></div>"#;
    let at: Vec<(usize, f32, f32)> = boxes(html, "").iter().map(|b| (b.1, b.2, b.3)).collect();
    // (The page margin is 50px.)
    assert_eq!(at, [(0, 50.0, 50.0), (0, 100.0, 50.0), (0, 150.0, 50.0)]);
}

#[test]
fn the_last_column_set_gets_the_height_left_in_the_container() {
    // 200px: 100 for the first set, 50 for the spanner, 50 left for the last set.
    let html = r#"<div style="columns: 2; gap: 0; width: 200px; height: 200px">
        <div style="height: 200px"></div>
        <div style="column-span: all; height: 50px"></div>
        <div id="b" style="height: 200px"></div></div>"#;
    let b: Vec<(f32, f32)> = boxes(html, "b").iter().map(|b| (b.2, b.5)).collect();
    assert_eq!(
        b,
        [(50.0, 50.0), (150.0, 50.0), (250.0, 50.0), (350.0, 50.0)]
    );
}

#[test]
fn a_box_split_around_a_spanner_spreads_its_height_over_its_parts() {
    let html = r#"<div style="columns: 2; gap: 0; width: 200px">
        <div id="box" style="height: 250px">
          <div style="height: 200px"></div>
          <div style="column-span: all; height: 50px"></div>
          <div style="height: 20px"></div></div></div>"#;
    // 200 before the spanner (two columns of 100), 50 after it.
    let total: f32 = boxes(html, "box").iter().map(|b| b.5).sum();
    assert_eq!(total, 250.0);
}

#[test]
fn a_marker_before_blocks_goes_on_their_first_line() {
    let item = |html: &str| boxes(html, "li")[0].5;
    assert_eq!(
        item(r#"<ul><li id="li"><p style="margin: 0">one</p></li></ul>"#),
        item(r#"<ul><li id="li">one</li></ul>"#)
    );
}

#[test]
fn an_empty_table_of_fixed_height_spreads_over_the_columns() {
    let html = r#"<div style="columns: 4; gap: 0; column-fill: auto; width: 100px; height: 100px">
        <div id="t" style="display: table; height: 400px; width: 100%"></div></div>"#;
    let h: Vec<f32> = boxes(html, "t").iter().map(|b| b.5).collect();
    assert_eq!(h, [100.0, 100.0, 100.0, 100.0]);
}

#[test]
fn a_stretched_grid_item_grows_with_its_row_after_a_break() {
    // The second item's 100px line moves to the next column: the row grows by 20px,
    // and the empty item stretched to it too.
    let html = r#"<div style="columns: 2; gap: 0; column-fill: auto; width: 100px; height: 100px">
        <div style="display: grid; grid-template-columns: 25px 25px">
          <div id="a"></div>
          <div style="line-height: 0">
            <div style="display: inline-block; width: 25px; height: 80px"></div>
            <div style="display: inline-block; width: 25px; height: 100px"></div>
          </div></div></div>"#;
    let total: f32 = boxes(html, "a").iter().map(|b| b.5).sum();
    assert_eq!(total, 200.0);
}

#[test]
fn the_rows_of_a_grid_of_fixed_height_do_not_grow_after_a_break() {
    let html = r#"<div style="columns: 2; gap: 0; column-fill: auto; width: 100px; height: 100px">
        <div style="display: grid; height: 200px; grid-template-rows: minmax(0, auto)">
          <div id="i" style="line-height: 0">
            <div style="display: inline-block; width: 50px; height: 50px"></div>
            <div style="display: inline-block; width: 50px; height: 100px"></div>
            <div style="display: inline-block; width: 50px; height: 100px"></div>
          </div></div></div>"#;
    let total: f32 = boxes(html, "i").iter().map(|b| b.5).sum();
    assert_eq!(total, 200.0);
}

#[test]
fn monolithic_overflow_that_starts_in_a_column_stays_there() {
    // The 25px box ends at the column end; its first 50px monolithic child starts in
    // the column and overflows it; the next one starts at the top of the next column.
    let html = r#"<div style="columns: 2; gap: 0; column-fill: auto; width: 100px; height: 75px">
        <div style="height: 50px"></div>
        <div style="height: 25px">
          <div id="m1" style="contain: size; height: 50px"></div>
          <div id="m2" style="contain: size; height: 100px"></div></div></div>"#;
    let m: Vec<(f32, f32)> = boxes(html, "m").iter().map(|b| (b.2, b.3)).collect();
    // (The page margin is 50px.)
    assert_eq!(m, [(50.0, 100.0), (100.0, 50.0)]);
}

#[test]
fn an_absolute_box_after_a_trailing_line_break_is_below_the_last_line() {
    let html = r#"<div style="line-height: 25px"><br><br>
        <div id="a" style="position: absolute; height: 10px"></div></div>"#;
    // (The page margin is 50px: two lines of 25px above it.)
    assert_eq!(boxes(html, "a")[0].3, 100.0);
}

#[test]
fn balancing_makes_room_for_absolute_boxes() {
    // The empty relative box holds an absolute box 200px tall: the two balanced
    // columns are 100px tall, and the box continues in the second.
    let html = r#"<div id="m" style="columns: 2; column-gap: 0; width: 200px">
        <div style="position: relative">
          <div id="abs" style="position: absolute; width: 50px; height: 200px"></div>
        </div></div>"#;
    let m = boxes(html, "m");
    assert_eq!(m[0].5, 100.0, "{m:?}");
    let a: Vec<(f32, f32, f32)> = boxes(html, "abs").iter().map(|b| (b.2, b.3, b.5)).collect();
    assert_eq!(a, [(50.0, 50.0, 100.0), (150.0, 50.0, 100.0)]);
}

#[test]
fn an_absolute_box_in_an_overflow_column_has_its_containing_block_there() {
    // The outer absolute box overflows into a third column; the inner one, at the top
    // of it, starts in that column too.
    let html = r#"<div style="columns: 2; column-gap: 0; column-fill: auto; height: 50px; width: 100px">
        <div style="height: 100px"></div>
        <div style="position: relative">
          <div id="outer" style="position: absolute; width: 50px; height: 100px">
            <div style="height: 100px"></div>
            <div id="inner" style="position: absolute; top: 0; width: 50px; height: 10px"></div>
          </div>
        </div></div>"#;
    let o = boxes(html, "outer");
    let i = boxes(html, "inner");
    assert_eq!((i[0].2, i[0].3), (o[0].2, o[0].3), "{o:?} {i:?}");
}

#[test]
fn balancing_does_not_split_a_box_that_avoids_breaks() {
    // An unbreakable 100px box in four balanced columns: they are 100px tall.
    let html = r#"<div id="m" style="columns: 4; width: 200px">
        <div id="a" style="break-inside: avoid; height: 100px"></div></div>"#;
    assert_eq!(boxes(html, "m")[0].5, 100.0);
    assert_eq!(boxes(html, "a").len(), 1);
}

#[test]
fn min_height_wins_over_height_and_max_height() {
    let html = r#"<div id="m" style="columns: 2; column-gap: 0; width: 100px; height: 20px;
        max-height: 40px; min-height: 100px">
        <div id="a" style="height: 200px"></div></div>"#;
    let a: Vec<(f32, f32)> = boxes(html, "a").iter().map(|b| (b.2, b.5)).collect();
    assert_eq!(a, [(50.0, 100.0), (100.0, 100.0)]);
}

#[test]
fn column_rules_stop_at_the_end_of_the_outer_column() {
    // The inner container is 300px tall in outer columns of 100px.
    let html = r#"<div style="columns: 4; column-fill: auto; height: 100px; width: 300px">
        <div style="columns: 2; column-rule: 2px solid; height: 300px"><p>x</p><p>y</p></div>
        </div>"#;
    let (_, _, layout) = run(html);
    fn rules(f: &Fragment, out: &mut Vec<f32>) {
        if matches!(f.kind, FragmentKind::ColumnRule { .. }) {
            out.push(f.rect.height);
        }
        for c in &f.children {
            rules(c, out);
        }
    }
    let mut heights = Vec::new();
    for f in layout.pages.iter().flat_map(|p| &p.fragments) {
        rules(f, &mut heights);
    }
    assert_eq!(heights, [100.0]);
}

#[test]
fn overflow_past_a_clipping_box_takes_no_columns() {
    // The box ends in the second column; what overflows it is clipped, so the columns
    // after it stay empty and get no rules.
    let html = r#"<div style="columns: 4; column-gap: 0; column-fill: auto; column-rule: 2px solid;
        height: 50px; width: 200px">
        <div id="c" style="overflow: clip"><div style="height: 100px"><div style="height: 300px"></div></div></div>
        </div>"#;
    let c = boxes(html, "c");
    assert_eq!(c.len(), 2, "{c:?}");
    let (_, _, layout) = run(html);
    assert_eq!(column_rules(&layout), 1);
}
