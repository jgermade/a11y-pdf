//! Table layout: grid, column widths, row heights, borders, captions and pagination.
#![cfg(any(feature = "noto", feature = "dejavu"))]

use a11y_pdf_render::boxes::{BoxTree, build_box_tree};
use a11y_pdf_render::dom::Document;
use a11y_pdf_render::layout::{
    Fragment, FragmentKind, LayoutOptions, PagedLayout, Rect, layout_document,
};
use a11y_pdf_render::style::{StyleOptions, StyledDocument, style_document};
use a11y_pdf_render::text::{FontDb, TextContext};

const PAGE: &str = "<!doctype html><style>@page { size: 400px 300px; margin: 20px }
    body { margin: 0; font: 10px/20px sans-serif } td, th { padding: 0 }
    table { border-spacing: 0 } .b { height: 20px }</style>";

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

/// Every box fragment of elements with this tag name: (page, fragment).
fn find<'a>(
    layout: &'a PagedLayout,
    s: &StyledDocument,
    tree: &BoxTree,
    tag: &str,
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
                .is_some_and(|e| &*e.name.local == tag)
    };
    let mut out = Vec::new();
    for (i, p) in layout.pages.iter().enumerate() {
        for f in &p.fragments {
            walk(f, i, &pred, &mut out);
        }
    }
    out
}

fn rects(layout: &PagedLayout, s: &StyledDocument, tree: &BoxTree, tag: &str) -> Vec<Rect> {
    find(layout, s, tree, tag)
        .into_iter()
        .map(|(_, f)| f.rect)
        .collect()
}

fn xw(r: &Rect) -> (f32, f32) {
    (r.x, r.width)
}

/// A block of a given width, as cell content with known intrinsic widths.
fn w(px: u32) -> String {
    format!("<div class=b style='width: {px}px'></div>")
}

#[test]
fn auto_widths_follow_content() {
    let (s, tree, layout) = run(&format!(
        "<table><tr><td>{}</td><td>{}</td></tr><tr><td>{}</td><td>{}</td></tr></table>",
        w(50),
        w(30),
        w(70),
        w(10)
    ));
    let td: Vec<(f32, f32)> = rects(&layout, &s, &tree, "td").iter().map(xw).collect();
    assert_eq!(td, [(20.0, 70.0), (90.0, 30.0), (20.0, 70.0), (90.0, 30.0)]);
    let table = rects(&layout, &s, &tree, "table")[0];
    assert_eq!((table.width, table.height), (100.0, 40.0));
}

#[test]
fn widths_with_spacing_spans_and_percentages() {
    // Separate borders: spacing around every column, borders and padding in the cell.
    let (s, tree, layout) = run(&format!(
        "<table style='border-spacing: 4px 6px; border: 2px solid'>
         <tr><td style='border: 1px solid; padding: 3px'>{}</td><td>{}</td></tr>
         <tr><td colspan=2>{}</td></tr></table>",
        w(20),
        w(20),
        w(100)
    ));
    let td: Vec<(f32, f32)> = rects(&layout, &s, &tree, "td").iter().map(xw).collect();
    // The spanning cell (100) needs more than 28 + 4 + 20: the extra 48 goes to the
    // columns in proportion to their widths (28 and 20).
    assert_eq!(td[0].0, 26.0);
    assert!((td[0].1 - 56.0).abs() < 0.01, "{td:?}");
    assert!((td[1].1 - 40.0).abs() < 0.01, "{td:?}");
    assert!((td[2].1 - 100.0).abs() < 0.01, "{td:?}");
    let table = rects(&layout, &s, &tree, "table")[0];
    assert!((table.width - 112.0).abs() < 0.01, "{table:?}");
    // 2 + 6 + 28 (row 1: 20 + padding + border) + 6 + 20 + 6 + 2.
    assert!((table.height - 70.0).abs() < 0.01, "{table:?}");

    // A table width is shared by the columns; percentages are of the table.
    let (s, tree, layout) = run(&format!(
        "<table style='width: 300px'><tr><td style='width: 50%'>{}</td><td>{}</td>
         <td>{}</td></tr></table>",
        w(10),
        w(10),
        w(30)
    ));
    let td: Vec<(f32, f32)> = rects(&layout, &s, &tree, "td").iter().map(xw).collect();
    // The other columns share the rest in proportion to their content (10 and 30).
    assert_eq!(td, [(20.0, 150.0), (170.0, 37.5), (207.5, 112.5)]);
}

#[test]
fn fixed_layout() {
    let (s, tree, layout) = run(&format!(
        "<table style='table-layout: fixed; width: 300px'><col style='width: 40px'>
         <tr><td>{}</td><td style='width: 100px'>x</td><td></td><td></td></tr></table>",
        w(200)
    ));
    let td: Vec<(f32, f32)> = rects(&layout, &s, &tree, "td").iter().map(xw).collect();
    assert_eq!(
        td,
        [(20.0, 40.0), (60.0, 100.0), (160.0, 80.0), (240.0, 80.0)]
    );
}

#[test]
fn collapsed_borders_share_lines() {
    let (s, tree, layout) = run(&format!(
        "<table style='border-collapse: collapse; border: 3px solid'>
         <tr><td style='border: 1px solid'>{}</td><td style='border: 1px solid'>{}</td></tr>
         </table>",
        w(20),
        w(30)
    ));
    let td = rects(&layout, &s, &tree, "td");
    // Lines: 3 (table), 1 (shared), 3 (table). Cells cover their lines.
    assert_eq!(xw(&td[0]), (20.0, 24.0));
    assert_eq!(xw(&td[1]), (43.0, 34.0));
    let table = rects(&layout, &s, &tree, "table")[0];
    assert_eq!((table.width, table.height), (57.0, 26.0));
}

#[test]
fn rows_heights_and_vertical_alignment() {
    let (s, tree, layout) = run("<table><tr><td><div style='height: 60px'></div></td>
         <td style='vertical-align: top'><p style='margin:0'>a</p></td>
         <td style='vertical-align: middle'><p style='margin:0'>b</p></td>
         <td style='vertical-align: bottom'><p style='margin:0'>c</p></td>
         <td rowspan=2><div style='height: 100px'></div></td></tr>
         <tr style='height: 10px'><td>d</td></tr></table>");
    let td = rects(&layout, &s, &tree, "td");
    assert_eq!(td[0].height, 60.0);
    let p = rects(&layout, &s, &tree, "p");
    assert_eq!(p[0].y, 20.0);
    assert_eq!(p[1].y, 40.0);
    assert_eq!(p[2].y, 60.0);
    // The second row grows to hold the row-spanning cell: 100 - 60.
    let tr = rects(&layout, &s, &tree, "tr");
    assert!((tr[1].height - 40.0).abs() < 0.01, "{:?}", tr[1]);
    assert_eq!(td[4].height, 100.0);
}

#[test]
fn captions_and_row_group_order() {
    let (s, tree, layout) = run(
        "<table><caption>Top</caption><tfoot><tr><td>f</td></tr></tfoot>
         <tbody><tr><td>b</td></tr></tbody><thead><tr><td>h</td></tr></thead>
         <caption style='caption-side: bottom'>Bottom</caption></table>",
    );
    let captions = rects(&layout, &s, &tree, "caption");
    let rows = rects(&layout, &s, &tree, "tr");
    let table = rects(&layout, &s, &tree, "table")[0];
    assert_eq!(captions[0].y, 20.0);
    assert_eq!(table.y, 40.0);
    // Rows in display order: thead, tbody, tfoot (the source has tfoot first).
    let order: Vec<f32> = rows.iter().map(|r| r.y).collect();
    assert_eq!(order, [40.0, 60.0, 80.0]);
    let groups: Vec<String> = find(&layout, &s, &tree, "tr")
        .iter()
        .map(|(_, f)| {
            let group = tree.get(f.id).parent.expect("row group");
            let node = tree.get(group).node.and_then(|n| s.document.element(n));
            node.map_or(String::new(), |e| e.name.local.to_string())
        })
        .collect();
    assert_eq!(groups, ["thead", "tbody", "tfoot"]);
    assert_eq!(captions[1].y, 100.0);
}

#[test]
fn headers_and_footers_repeat_on_every_page() {
    let body: String = (0..20)
        .map(|i| format!("<tr><td>row {i}</td></tr>"))
        .collect();
    let (s, tree, layout) = run(&format!(
        "<table><thead><tr><th>Head</th></tr></thead><tfoot><tr><th>Foot</th></tr>
         </tfoot><tbody>{body}</tbody></table>"
    ));
    // 260px of page area: header + 11 rows + footer per page.
    assert_eq!(layout.pages.len(), 2);
    let th = find(&layout, &s, &tree, "tr");
    let pages: Vec<(usize, bool)> = th
        .iter()
        .filter(|(_, f)| {
            f.children.first().is_some_and(|c| {
                tree.get(c.id)
                    .node
                    .and_then(|n| s.document.element(n))
                    .is_some_and(|e| &*e.name.local == "th")
            })
        })
        .map(|(p, f)| (*p, f.repeated))
        .collect();
    // Header (original), footer (copy) on page 1; header (copy), footer (original) on
    // page 2.
    assert_eq!(pages, [(0, false), (0, true), (1, true), (1, false)]);
    let rows: Vec<usize> = th
        .iter()
        .filter(|(_, f)| !f.repeated)
        .map(|(p, _)| *p)
        .collect();
    assert_eq!(rows.iter().filter(|&&p| p == 0).count(), 12);
}

#[test]
fn rows_taller_than_a_page_are_split() {
    let lines: String = (0..30)
        .map(|i| format!("<p style='margin:0'>line {i}</p>"))
        .collect();
    let (s, tree, layout) = run(&format!(
        "<p style='margin:0'>before</p><table><tr><td>a</td><td>{lines}</td></tr></table>"
    ));
    // 30 lines of 20px: 12 fit after "before" on the first page, 13 on the second,
    // 5 on the third.
    assert_eq!(layout.pages.len(), 3);
    let p = find(&layout, &s, &tree, "p");
    let per_page: Vec<usize> = (0..3)
        .map(|i| p.iter().filter(|(page, _)| *page == i).count())
        .collect();
    assert_eq!(per_page, [13, 13, 5]);
    let td = find(&layout, &s, &tree, "td");
    assert!(td.iter().any(|(_, f)| f.continues_after));
    assert!(td.iter().any(|(_, f)| f.continues_before));
    // Every line keeps its place inside the page area.
    for (_, f) in &p {
        assert!(
            f.rect.y >= 20.0 && f.rect.y + f.rect.height <= 280.01,
            "{:?}",
            f.rect
        );
    }
}

#[test]
fn tables_shrink_inside_inline_blocks() {
    let (s, tree, layout) = run(&format!(
        "<div style='display: inline-block'><table><tr><td>{}</td></tr></table></div>",
        w(40)
    ));
    let div = rects(&layout, &s, &tree, "div")[0];
    assert_eq!(div.width, 40.0);
}

#[test]
fn percentage_widths_of_inline_blocks_do_not_widen_auto_tables() {
    // MJML columns: inline blocks of `width: 100%` in auto-width tables. When the table
    // measures its cells the percentage behaves as `auto`, so the table keeps the
    // width of its container.
    let (s, tree, layout) = run(
        "<div style='width: 300px'><table><tr><td><div style='display: inline-block; \
         width: 100%'>Some text</div></td></tr></table></div>",
    );
    let table = rects(&layout, &s, &tree, "table");
    assert!(table[0].width <= 300.0, "{:?}", table[0]);
    let div = rects(&layout, &s, &tree, "div");
    assert!((div[1].width - table[0].width).abs() < 0.01, "{div:?}");
}

#[test]
fn rows_that_fit_a_page_split_inside_unless_they_avoid_it() {
    // 260px of page area: "before" takes 200px, so 3 of the cell's 6 lines fit.
    let lines: String = (0..6)
        .map(|i| format!("<p style='margin:0'>line {i}</p>"))
        .collect();
    let html = |tr: &str| {
        format!(
            "<div style='height: 200px'></div><table><tr{tr}><td>a</td><td>{lines}</td></tr></table>"
        )
    };
    let (s, tree, layout) = run(&html(""));
    let p = find(&layout, &s, &tree, "p");
    let per_page: Vec<usize> = (0..2)
        .map(|i| p.iter().filter(|(page, _)| *page == i).count())
        .collect();
    assert_eq!(per_page, [3, 3]);
    // The continuation starts at the top of the page area.
    assert_eq!(p[3].1.rect.y, 20.0);
    // With `break-inside: avoid`, the row moves to the next page whole.
    let (s, tree, layout) = run(&html(" style='break-inside: avoid'"));
    let p = find(&layout, &s, &tree, "p");
    assert!(p.iter().all(|(page, _)| *page == 1));
}

#[test]
fn content_moved_by_a_break_does_not_push_the_cells_beside_it() {
    // 60px are left on the first page. The first cell's 70px block avoids breaks and
    // moves to the next page; the second cell's paragraphs split where they are.
    let lines: String = (0..4)
        .map(|i| format!("<p style='margin:0'>line {i}</p>"))
        .collect();
    let (s, tree, layout) = run(&format!(
        "<div style='height: 200px'></div><table><tr><td><div class=m style='height: 70px;
         break-inside: avoid'></div></td><td>{lines}</td></tr></table>"
    ));
    let p = find(&layout, &s, &tree, "p");
    let per_page: Vec<usize> = (0..2)
        .map(|i| p.iter().filter(|(page, _)| *page == i).count())
        .collect();
    assert_eq!(per_page, [3, 1]);
    assert_eq!(p[3].1.rect.y, 20.0);
    let m = find(&layout, &s, &tree, "div");
    let m: Vec<_> = m.iter().filter(|(_, f)| f.rect.height == 70.0).collect();
    assert_eq!(m.len(), 1);
    assert_eq!((m[0].0, m[0].1.rect.y), (1, 20.0));
}

/// Every line of text in the layout, with its top.
fn lines(layout: &PagedLayout) -> Vec<(String, f32)> {
    fn walk(f: &Fragment, out: &mut Vec<(String, f32)>) {
        if let FragmentKind::Line { text, .. } = &f.kind {
            out.push((text.replace('\u{fffc}', "").trim().to_owned(), f.rect.y));
        }
        for c in &f.children {
            walk(c, out);
        }
    }
    let mut out = Vec::new();
    for f in layout.pages.iter().flat_map(|p| &p.fragments) {
        walk(f, &mut out);
    }
    out
}

/// The top of the line with this text.
fn top_of(layout: &PagedLayout, text: &str) -> f32 {
    lines(layout)
        .iter()
        .find(|(t, _)| t == text)
        .unwrap_or_else(|| panic!("no line {text:?}: {:?}", lines(layout)))
        .1
}

#[test]
fn captions_and_tables_stay_together_wherever_the_table_is() {
    let contexts = [
        ("", "display: inline-table"),
        ("", "float: left"),
        ("", "position: absolute; top: 20px"),
        ("", "position: fixed; top: 20px"),
        ("display: flex", ""),
        ("display: flex; flex-direction: column", ""),
        ("display: grid", ""),
        ("display: grid-lanes", ""),
        ("display: flex", "width: 50%; box-sizing: content-box"),
    ];
    for (parent, table) in contexts {
        for side in ["top", "bottom"] {
            let (_, _, l) = run(&format!(
                "<div style='{parent}'><table style='{table}; caption-side: {side}'>
                 <caption>title</caption><tr><td>cell</table></div>"
            ));
            let (title, cell) = (top_of(&l, "title"), top_of(&l, "cell"));
            let expected = if side == "top" { 20.0 } else { -20.0 };
            assert_eq!(cell - title, expected, "{parent} / {table} / {side}");
        }
    }
}

#[test]
fn tables_fill_the_width_their_container_gives_them() {
    let widths = |html: &str| -> Vec<f32> {
        let (s, tree, l) = run(html);
        rects(&l, &s, &tree, "table")
            .iter()
            .map(|r| r.width.round())
            .collect()
    };
    let cell = "<tr><td>a</table>";
    // The page area is 360px wide.
    for caption in ["", "<caption>c</caption>"] {
        for (parent, table, width) in [
            ("display: flex", "flex: 1", 360.0),
            ("display: flex; flex-direction: column", "", 360.0),
            ("display: grid; grid-template-columns: 1fr 1fr", "", 180.0),
            ("", "float: left; width: 50%", 180.0),
            ("", "float: left; min-width: 200px", 200.0),
            ("", "width: 100%; max-width: 100px", 100.0),
            ("", "min-width: 200px", 200.0),
        ] {
            assert_eq!(
                widths(&format!(
                    "<div style='{parent}'><table style='{table}'>{caption}{cell}</div>"
                )),
                [width],
                "{parent} / {table} / {caption}"
            );
        }
    }
}

#[test]
fn a_caption_does_not_change_the_width_of_a_table() {
    for (collapse, sizing, width) in [
        ("separate", "border-box", 200.0),
        ("separate", "content-box", 232.0),
        // Collapsed borders are part of the grid, and there is no padding.
        ("collapse", "border-box", 200.0),
        ("collapse", "content-box", 200.0),
    ] {
        for size in ["width: 200px", "min-width: 200px"] {
            for caption in ["", "<caption>c</caption>"] {
                let (s, tree, l) = run(&format!(
                    "<table style='float: left; {size}; border: 10px solid; padding: 6px;
                     border-collapse: {collapse}; box-sizing: {sizing}'>{caption}<tr><td>a</table>"
                ));
                assert_eq!(
                    rects(&l, &s, &tree, "table")[0].width,
                    width,
                    "{collapse} / {sizing} / {size} / {caption}"
                );
            }
        }
    }
}

#[test]
fn a_cell_height_is_a_minimum_and_its_content_is_aligned() {
    let (s, tree, l) = run(
        "<table><tr><td style='height: 60px; vertical-align: top'>top
        <td style='height: 60px; vertical-align: middle'>middle
        <td style='height: 60px; vertical-align: bottom'>bottom</table>
        <table><tr><td style='height: 10px'>one<br>two</table>",
    );
    let first = top_of(&l, "top");
    assert_eq!(top_of(&l, "middle") - first, 20.0);
    assert_eq!(top_of(&l, "bottom") - first, 40.0);
    assert_eq!(rects(&l, &s, &tree, "table")[1].height, 40.0);
}

#[test]
fn baselines_of_atomic_inlines() {
    // How far the text of the line is below the top of the box beside it.
    let shift = |style: &str, content: &str| -> f32 {
        let (s, tree, l) = run(&format!("<p><i style='{style}'>{content}</i>x</p>"));
        let boxes = rects(&l, &s, &tree, "i");
        fn baseline(f: &Fragment) -> Option<f32> {
            match &f.kind {
                FragmentKind::Line { line, .. } => Some(f.rect.y + line.baseline),
                _ => f.children.iter().find_map(baseline),
            }
        }
        let outer = l.pages[0].fragments.iter().find_map(baseline).unwrap();
        outer - boxes[0].y
    };
    let cells = |style: &str| {
        format!(
            "<b style='display: table-row'><b style='display: table-cell; {style}'>1</b></b>
             <b style='display: table-row'><b style='display: table-cell'>2</b></b>"
        )
    };
    // The first row or item, not the last line.
    let first = shift("display: inline-block", "1");
    assert_eq!(shift("display: inline-table", &cells("")), first);
    let items = "<b>1</b><b>2</b>";
    assert_eq!(
        shift("display: inline-flex; flex-direction: column", items),
        first
    );
    assert_eq!(shift("display: inline-grid", items), first);
    assert_eq!(shift("display: inline-block", "1<br>2"), first + 20.0);
    // The bottom content edge of a row with no cell on the baseline.
    let bottom = cells("vertical-align: bottom; height: 50px; padding-bottom: 5px");
    assert_eq!(shift("display: inline-table", &bottom), 50.0);
    // The bottom margin edge of a box that clips its content.
    assert_eq!(
        shift(
            "display: inline-block; overflow: hidden; margin-bottom: 7px",
            "1<br>2"
        ),
        47.0
    );
}

#[test]
fn boxes_shrunk_to_fit_make_room_for_floats_beside_text() {
    let float = "<b style='float: left; width: 30px; height: 10px'></b>";
    let width = |content: &str| {
        let (s, tree, l) = run(&format!("<i style='float: left'>{content}</i>"));
        rects(&l, &s, &tree, "i")[0].width
    };
    let text = "<b style='display: inline-block; width: 50px'></b>";
    assert_eq!(width(&format!("{float}{text}")), 80.0);
    assert_eq!(width(&format!("{float}{float}{text}")), 110.0);
    // On different lines, and with a block after them.
    assert_eq!(width(&format!("{float}<br>{float}")), 30.0);
    assert_eq!(
        width(&format!(
            "{float}<div style='display: flow-root; width: 50px'></div>"
        )),
        80.0
    );
}
