//! Paginated block and inline layout.
#![cfg(any(feature = "noto", feature = "dejavu"))]

use a11y_pdf_render::boxes::build_box_tree;
use a11y_pdf_render::dom::Document;
use a11y_pdf_render::layout::{
    Fragment, FragmentKind, LayoutOptions, PagedLayout, layout_document,
};
use a11y_pdf_render::style::{StyleOptions, StyledDocument, style_document};
use a11y_pdf_render::text::{FontDb, TextContext};

fn run(html: &str) -> (StyledDocument, a11y_pdf_render::boxes::BoxTree, PagedLayout) {
    let s = style_document(Document::parse(html), &StyleOptions::default());
    let tree = build_box_tree(&s);
    let mut cx = TextContext::new(FontDb::new());
    let image_size = |src: &str| (src == "known.png").then_some((200.0, 100.0));
    let options = LayoutOptions {
        image_size: Some(&image_size),
    };
    let layout = layout_document(&s, &tree, &mut cx, &options);
    (s, tree, layout)
}

fn dump(html: &str) -> String {
    let (s, tree, layout) = run(html);
    layout.dump(&s, &tree)
}

/// Every fragment of the element with this tag name, in page order, with the page.
fn find<'a>(
    layout: &'a PagedLayout,
    s: &StyledDocument,
    tree: &a11y_pdf_render::boxes::BoxTree,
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

fn lines(f: &Fragment) -> Vec<&Fragment> {
    f.children
        .iter()
        .filter(|c| matches!(c.kind, FragmentKind::Line { .. }))
        .collect()
}

const PAGE: &str = "<style>@page { size: 400px 300px; margin: 50px }
    body { margin: 0; font: 10px/20px sans-serif }
    p { margin: 0 }</style>";

#[test]
fn blocks_margins_and_widths() {
    let out = dump(
        "<style>@page { size: 500px 400px; margin: 20px }
         body { margin: 8px; font: 10px/20px serif }
         .a { margin: 10px 0 30px; padding: 5px; border: 2px solid; height: 40px }
         .b { margin-top: 20px; width: 100px; margin-left: auto; margin-right: auto }
         .c { width: 50%; box-sizing: border-box; padding: 0 10px }
         p { margin: 16px 0 }</style>
         <div class=a></div><div class=b><p>x</p></div><div class=c>y</div>",
    );
    let expected = "\
page 1 500x400
  Block html 20,20 460x158
    Block body 28,30 444x140
      Block div 28,30 444x54
      Block div 200,114 100x20
        Block p 200,114 100x20
          Line \"x\" 200,114 100x20
      Block div 28,150 222x20
        Line \"y\" 38,150 202x20
";
    // The root does not collapse margins with its children. `.a`'s top margin collapses
    // with body's (10 > 8); `.b`'s 20px top margin with `.a`'s 30px bottom margin and
    // `p`'s 16px top margin; `p`'s bottom margin collapses through `.b`.
    assert_eq!(out, expected, "\n{out}");
}

#[test]
fn paragraphs_break_across_pages_with_orphans_and_widows() {
    // 200px of page area holds 10 lines of 20px.
    let html = format!(
        "{PAGE}<p style='height: 180px'></p><p id=x>{}</p>",
        "word ".repeat(120)
    );
    let (s, tree, layout) = run(&html);
    let ps = find(&layout, &s, &tree, "p");
    // The first page has room for one line only: with orphans: 2 the paragraph starts
    // on page 2.
    let second = &ps[1..];
    assert_eq!(second[0].0, 1, "{}", layout.dump(&s, &tree));
    assert!(!second[0].1.continues_before);
    let total: usize = second.iter().map(|(_, f)| lines(f).len()).sum();
    assert!(total > 10, "{total} lines");
    // Every fragment but the last continues; the last page keeps at least 2 lines.
    for (i, (_, f)) in second.iter().enumerate() {
        assert_eq!(f.continues_after, i + 1 < second.len());
        assert_eq!(f.continues_before, i > 0);
    }
    assert!(lines(second.last().unwrap().1).len() >= 2);
    // Lines start at the top of each page area.
    for (_, f) in &second[1..] {
        assert_eq!(f.rect.y, 50.0);
    }
}

#[test]
fn widows_pull_lines_to_the_next_page() {
    // 11 lines: 10 fit on the first page, which would leave a widow.
    let html = format!(
        "{PAGE}<p style='width: 25px'>{}</p>",
        (0..11)
            .map(|i| format!("w{i}"))
            .collect::<Vec<_>>()
            .join(" ")
    );
    let (s, tree, layout) = run(&html);
    let ps = find(&layout, &s, &tree, "p");
    let counts: Vec<usize> = ps.iter().map(|(_, f)| lines(f).len()).collect();
    assert_eq!(counts, [9, 2], "{}", layout.dump(&s, &tree));
}

#[test]
fn forced_and_avoided_breaks() {
    let html = format!(
        "{PAGE}<p>a</p><p style='break-before: page'>b</p>\
         <p style='break-after: left'>c</p><p>d</p>\
         <p style='height: 150px'></p><h2 style='margin:0; font-size:10px'>title</h2><p>after</p>"
    );
    let (s, tree, layout) = run(&html);
    let out = layout.dump(&s, &tree);
    let pages: Vec<&str> = out.split("page ").skip(1).collect();
    assert!(
        pages[0].contains("\"a\"") && !pages[0].contains("\"b\""),
        "{out}"
    );
    assert!(
        pages[1].contains("\"b\"") && pages[1].contains("\"c\""),
        "{out}"
    );
    // Page 3 is a right page: a blank page is inserted so "d" starts on a left page.
    assert!(
        pages[2].contains("blank") && !pages[2].contains("\"d\""),
        "{out}"
    );
    assert!(pages[3].contains("\"d\""), "{out}");
    // The heading would be last on page 4: break-after: avoid moves it to page 5.
    assert!(
        pages[4].contains("\"title\"") && pages[4].contains("\"after\""),
        "{out}"
    );
}

#[test]
fn margins_are_truncated_at_unforced_breaks() {
    let html = format!(
        "{PAGE}<p style='height: 190px'></p><p style='margin-top: 30px; height: 20px'></p>"
    );
    let (s, tree, layout) = run(&html);
    let ps = find(&layout, &s, &tree, "p");
    assert_eq!(ps[1].0, 1);
    assert_eq!(ps[1].1.rect.y, 50.0, "{}", layout.dump(&s, &tree));
}

#[test]
fn tall_boxes_are_sliced() {
    let html = format!("{PAGE}<div style='border: 5px solid; height: 450px'></div>");
    let (s, tree, layout) = run(&html);
    let divs = find(&layout, &s, &tree, "div");
    let heights: Vec<f32> = divs.iter().map(|(_, f)| f.rect.height).collect();
    assert_eq!(layout.pages.len(), 3, "{}", layout.dump(&s, &tree));
    assert_eq!(heights, [200.0, 200.0, 60.0]);
}

#[test]
fn list_markers_and_inline_blocks() {
    let html = format!(
        "{PAGE}<ul style='margin:0; padding-left: 40px'><li>item</li></ul>\
         <p>a <span style='display:inline-block; border: 1px solid; padding: 4px'>box</span> \
         <img src=known.png width=50> <img src=unknown.png></p>"
    );
    let (s, tree, layout) = run(&html);
    let out = layout.dump(&s, &tree);
    let li = find(&layout, &s, &tree, "li")[0].1;
    let marker = li
        .children
        .iter()
        .find(|c| matches!(&c.kind, FragmentKind::Line { text, .. } if text == "•"))
        .expect(&out);
    let first = lines(li)[1];
    assert!(matches!(&first.kind, FragmentKind::Line { text, .. } if text == "item"));
    assert!(
        marker.rect.x + marker.rect.width <= first.rect.x + 0.01,
        "{:?} {:?}",
        marker.rect,
        first.rect
    );
    let span = find(&layout, &s, &tree, "span")[0].1;
    assert!(span.rect.width > 20.0 && span.rect.width < 60.0, "{out}");
    let imgs = find(&layout, &s, &tree, "img");
    assert_eq!((imgs[0].1.rect.width, imgs[0].1.rect.height), (50.0, 25.0));
    assert_eq!((imgs[1].1.rect.width, imgs[1].1.rect.height), (0.0, 0.0));
    // The image's 25px height makes its line taller than 20px.
    let p = find(&layout, &s, &tree, "p")[0].1;
    assert!(lines(p)[0].rect.height >= 25.0, "{out}");
}

#[test]
fn floats_and_unsupported_containers_keep_their_content() {
    let out = dump(&format!(
        "{PAGE}<p>text <span style='float:left'>floated</span> more</p>\
         <table><tr><td>cell</td></tr></table>\
         <div style='display:flex'><div>flex item</div></div>"
    ));
    for text in ["floated", "cell", "flex item"] {
        assert!(out.contains(&format!("\"{text}\"")), "{text}\n{out}");
    }
}

#[test]
fn benchmark_style_pages_lay_out() {
    let html = format!(
        "<h1>Title</h1>{}",
        "<h2>Section</h2><p>Paragraph text that wraps over a few lines of the page \
         area to fill pages.</p><ul><li>one<li>two</ul>"
            .repeat(60)
    );
    let (s, tree, layout) = run(&html);
    assert!(layout.pages.len() > 3);
    // No fragment starts below its page area.
    for page in &layout.pages {
        let bottom = page.geometry.height - page.geometry.margin_bottom;
        for f in &page.fragments {
            fn check(f: &Fragment, bottom: f32) {
                assert!(f.rect.y <= bottom + 0.5, "{f:?}");
                for c in &f.children {
                    check(c, bottom);
                }
            }
            check(f, bottom);
        }
    }
    let _ = (s, tree);
}

#[test]
fn cloned_boxes_repeat_their_edges_on_every_page() {
    // 200px pages. Each fragment has the 5px border and 10px padding at both ends, so
    // 170px of the 20 lines (400px) fit on a page: 8 lines, 8 and 4.
    let lines: String = (0..20).map(|i| format!("<p>line {i}</p>")).collect();
    let html = format!(
        "{PAGE}<div style='box-decoration-break: clone; border: 5px solid; padding: 10px'>{lines}</div>"
    );
    let (s, tree, layout) = run(&html);
    let divs = find(&layout, &s, &tree, "div");
    let boxes: Vec<(usize, f32, f32)> = divs
        .iter()
        .map(|(p, f)| (*p, f.rect.y, f.rect.height))
        .collect();
    assert_eq!(
        boxes,
        [(0, 50.0, 200.0), (1, 50.0, 200.0), (2, 50.0, 110.0)],
        "{}",
        layout.dump(&s, &tree)
    );
    // The content of each page starts below the repeated top edge.
    let p = find(&layout, &s, &tree, "p");
    let firsts: Vec<f32> = (0..3)
        .map(|i| p.iter().find(|(page, _)| *page == i).unwrap().1.rect.y)
        .collect();
    assert_eq!(firsts, [65.0, 65.0, 65.0]);
}

#[test]
fn avoided_breaks_between_siblings_look_ahead() {
    // The second box fits after the spacer, but the third does not and must stay with
    // it: both move to the next page.
    let html = format!(
        "{PAGE}<p style='margin:0; height: 150px'></p><div style='height: 30px'></div>\
         <div style='break-before: avoid; break-inside: avoid; height: 40px'></div>"
    );
    let (s, tree, layout) = run(&html);
    let divs = find(&layout, &s, &tree, "div");
    let pages: Vec<usize> = divs.iter().map(|(p, _)| *p).collect();
    assert_eq!(pages, [1, 1], "{}", layout.dump(&s, &tree));
}

#[test]
fn trailing_margins_are_truncated_at_the_break() {
    let html = format!(
        "{PAGE}<section style='border: 1px solid'><p style='margin: 0 0 100px; height: 150px'></p>\
         <p style='margin:0; height: 20px'></p></section>"
    );
    let (s, tree, layout) = run(&html);
    let ps = find(&layout, &s, &tree, "p");
    assert_eq!(ps[1].0, 1, "{}", layout.dump(&s, &tree));
    let sections = find(&layout, &s, &tree, "section");
    // The first fragment ends at the page end, not past it.
    assert!(
        sections[0].1.rect.height <= 200.0,
        "{}",
        layout.dump(&s, &tree)
    );
}

#[test]
fn floats_are_fragmented_across_pages() {
    let html = format!(
        "{PAGE}<div style='float: left; width: 40px'>{}</div><p>after</p>",
        (0..30)
            .map(|i| format!("w{i}"))
            .collect::<Vec<_>>()
            .join(" ")
    );
    let (s, tree, layout) = run(&html);
    let divs = find(&layout, &s, &tree, "div");
    let pages: Vec<usize> = divs.iter().map(|(p, _)| *p).collect();
    assert_eq!(pages, [0, 1, 2], "{}", layout.dump(&s, &tree));
    assert!(divs[0].1.continues_after && divs[1].1.continues_before);
    // The rest starts at the top of the next page; the paragraph stays on the first.
    assert_eq!(divs[1].1.rect.y, 50.0);
    assert_eq!(find(&layout, &s, &tree, "p")[0].0, 0);
}
