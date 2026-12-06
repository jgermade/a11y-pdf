//! Named pages (`page`, `@page name`) and running elements (`position: running(name)`,
//! `content: element(name)`).
#![cfg(any(feature = "noto", feature = "dejavu"))]

use a11y_pdf_render::boxes::{BoxTree, build_box_tree};
use a11y_pdf_render::dom::Document;
use a11y_pdf_render::layout::{
    Fragment, FragmentKind, LayoutOptions, PagedLayout, layout_document, layout_margin_boxes,
};
use a11y_pdf_render::style::properties::Position;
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
    let g = layout.pages[0].geometry.clone();
    assert_eq!((g.margin_top, g.margin_left), (10.0, 10.0));
    assert_eq!(first_line_y(&layout, 0, "Title"), 10.0);
    assert_eq!(first_line_y(&layout, 1, "Body 0"), 40.0);
    let g = layout.pages[2].geometry.clone();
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

#[test]
fn named_strings_take_their_values_and_policies() {
    let css = "body { counter-reset: ch }
        h1 { counter-increment: ch; string-set: chapter 'Ch. ' counter(ch, upper-roman) ': ' content() }
        h2 { string-set: section content(first-letter) '-' attr(data-k), other 'x' }
        h2::before { content: '#' }
        p.b { string-set: before content(before) }
        p.b::before { content: 'B' attr(class) }
        @page { @top-left { content: string(chapter) }
                @top-center { content: string(section, start) }
                @top-right { content: string(section, last) }
                @bottom-left { content: '[' string(section, first-except) ']' }
                @bottom-right { content: string(before) string(never) } }";
    let body = format!(
        "<p class=b>p</p><h1>One   intro</h1><h2 data-k=1>Alpha</h2>{}<h2 data-k=2>Beta</h2>\
         <h2 data-k=3>Gamma</h2>{}<h1>Two</h1>{}",
        paras("A", 8),
        paras("B", 12),
        paras("C", 3)
    );
    let (tree, layout) = run(css, &body);
    assert_eq!(layout.pages.len(), 3);
    let text = |page, name| margin_text(&tree, &layout, page, name).unwrap_or_default();
    let row = |page| {
        [
            text(page, "top-left"),
            text(page, "top-center"),
            text(page, "top-right"),
            text(page, "bottom-left"),
            text(page, "bottom-right"),
        ]
    };
    // Page 1 holds 11 lines up to A 7: Beta and Gamma are on page 2, Two on page 3.
    assert_eq!(row(0), ["Ch. I: One intro", "A-1", "A-1", "[]", "Bb"]);
    assert_eq!(row(1), ["Ch. I: One intro", "A-1", "G-3", "[]", "Bb"]);
    assert_eq!(row(2), ["Ch. II: Two", "G-3", "G-3", "[G-3]", "Bb"]);
}

#[test]
fn target_counters_resolve_after_layout() {
    use a11y_pdf_render::pdf::{RenderOptions, render_html};
    let html = format!(
        "<!doctype html><html lang=en><title>T</title><style>
           @page {{ size: 400px 300px; margin: 40px }}
           body {{ font: 10px/20px sans-serif; margin: 0; counter-reset: fig }}
           figure {{ counter-increment: fig; margin: 0 }}
           a::after {{ content: ' p.' target-counter(attr(href), page) }}
           a.f::after {{ content: ' fig. ' target-counter(attr(href), fig, lower-roman)
                                 ' \"' target-text(attr(href)) '\"' }}
           a.u::after {{ content: ' p.' target-counter(url(#late), page) }}
         </style>
         <h1>Doc</h1><p><a href='#late'>Late</a> <a class=f href='#f2'>Fig</a>
         <a class=u href='#none'>U</a></p>{}<figure id=f1>One</figure>
         <figure id=f2>Two figure</figure><p id=late>Late section</p>",
        paras("P", 25)
    );
    let out = render_html(&html, &RenderOptions::default()).expect("render");
    assert!(out.pages >= 3, "{} pages", out.pages);
    let doc = a11y_pdf_model::Document::load(out.pdf.clone()).expect("load");
    let page_text: Vec<String> = doc
        .page_contents()
        .iter()
        .map(|p| {
            p.marked
                .iter()
                .map(|m| m.stats.text.clone())
                .collect::<Vec<_>>()
                .join("|")
        })
        .collect();
    let late = page_text
        .iter()
        .position(|t| t.contains("Late section"))
        .expect("late page")
        + 1;
    let first = &page_text[0];
    assert!(first.contains(&format!(" p.{late}")), "{first}");
    assert!(first.contains(" fig. ii \"Two figure\""), "{first}");
    assert!(out.accessibility.is_empty(), "{:?}", out.accessibility);
}

#[test]
fn page_counter_follows_page_rules_and_element_resets() {
    let css = "@page { @bottom-center { content: counter(page) ' of ' counter(pages) } }
               @page :first { counter-increment: page 0 }
               section { break-before: page }
               .appendix { counter-reset: page 1 }";
    let body = format!(
        "<section><p>Cover</p></section><section>{}</section><section class=appendix>{}</section>",
        paras("A", 15),
        paras("B", 3)
    );
    let (tree, layout) = run(css, &body);
    let numbers: Vec<i32> = layout.pages.iter().map(|p| p.number).collect();
    // The cover is not counted (0), the chapter goes on 1, 2 and the appendix restarts at 1.
    assert_eq!(numbers, [0, 1, 2, 1]);
    let footers: Vec<String> = (0..layout.pages.len())
        .map(|i| margin_text(&tree, &layout, i, "bottom-center").unwrap_or_default())
        .collect();
    // `counter(pages)` stays the number of pages.
    assert_eq!(footers, ["0 of 4", "1 of 4", "2 of 4", "1 of 4"]);
}

#[test]
fn page_counter_set_and_increment_in_page_rules() {
    let (_, layout) = run(
        "@page { counter-increment: page 2 } @page :first { counter-set: page 10 }",
        &paras("P", 30),
    );
    let numbers: Vec<i32> = layout.pages.iter().map(|p| p.number).collect();
    assert_eq!(numbers, [10, 12, 14]);
}

#[test]
fn restarted_numbering_reaches_target_counters_and_page_labels() {
    use a11y_pdf_render::pdf::{RenderOptions, render_html};
    let html = format!(
        "<!doctype html><html lang=en><title>T</title><style>
           @page {{ size: 400px 300px; margin: 40px }}
           @page :first {{ counter-increment: page 0 }}
           body {{ font: 10px/20px sans-serif; margin: 0 }}
           section {{ break-before: page }}
           a::after {{ content: ' p.' target-counter(attr(href), page) }}
         </style>
         <h1>Contents</h1><p><a href='#two'>Two</a></p>
         <section><h2>One</h2>{}</section><section id=two><h2>Two</h2></section>",
        paras("P", 15)
    );
    let out = render_html(&html, &RenderOptions::default()).expect("render");
    let doc = a11y_pdf_model::Document::load(out.pdf.clone()).expect("load");
    let texts: Vec<String> = doc
        .page_contents()
        .iter()
        .map(|p| p.marked.iter().map(|m| m.stats.text.clone()).collect())
        .collect();
    // The page that starts with the heading "Two": its 0-based index is its number, since
    // the contents page is not counted.
    let two = texts
        .iter()
        .rposition(|t| t.starts_with("Two"))
        .expect("page of Two");
    assert!(two >= 2, "{texts:?}");
    assert!(texts[0].contains(&format!(" p.{two}")), "{}", texts[0]);
    assert!(
        out.pdf
            .windows(b"/PageLabels".len())
            .any(|w| w == b"/PageLabels"),
        "page labels are written when the numbering is not the page index"
    );
    assert!(out.accessibility.is_empty(), "{:?}", out.accessibility);

    let plain = render_html(
        "<!doctype html><html lang=en><title>T</title><p>x</p>",
        &RenderOptions::default(),
    )
    .expect("render");
    assert!(
        !plain
            .pdf
            .windows(b"/PageLabels".len())
            .any(|w| w == b"/PageLabels")
    );
}

#[test]
fn leaders_fill_the_line_and_push_what_follows_to_its_end() {
    use a11y_pdf_render::text::LineItem;
    let (tree, layout) = run(
        "a::after { content: leader(dotted) '7' } b::after { content: leader('-') 'x' }",
        "<p><a>Intro</a></p><p><a>Chapter</a></p><p><b>Solid</b></p>",
    );
    let mut ends = Vec::new();
    let mut leader_starts = Vec::new();
    fn lines<'a>(f: &'a Fragment, out: &mut Vec<&'a Fragment>) {
        if matches!(f.kind, FragmentKind::Line { .. }) {
            out.push(f);
        }
        for c in &f.children {
            lines(c, out);
        }
    }
    let mut found = Vec::new();
    for f in &layout.pages[0].fragments {
        lines(f, &mut found);
    }
    assert_eq!(found.len(), 3);
    for f in &found {
        let FragmentKind::Line { line, text } = &f.kind else {
            unreachable!()
        };
        // The leader is not in the line's text.
        assert!(!text.contains('.') && !text.contains('-'), "{text}");
        let mut runs = line.items.iter().filter_map(|i| match i {
            LineItem::Glyphs(r) => Some(r),
            LineItem::Atomic { .. } => None,
        });
        let runs: Vec<_> = runs.by_ref().collect();
        let leader = runs
            .iter()
            .find(|r| {
                matches!(
                    tree.get(r.id).kind,
                    a11y_pdf_render::boxes::BoxKind::Leader(_)
                )
            })
            .expect("a leader run");
        assert!(leader.glyphs.len() > 10, "the pattern repeats");
        leader_starts.push(leader.glyphs[0].x);
        let end = runs
            .iter()
            .flat_map(|r| r.glyphs.iter())
            .map(|g| g.x + g.advance)
            .fold(0.0, f32::max);
        ends.push(end);
    }
    // What follows each leader ends at the right edge of the 320px content box.
    for end in ends {
        assert!((end - 320.0).abs() < 0.5, "{end}");
    }
    // Dotted leaders of different lines are on one grid: they start a whole number of
    // patterns apart.
    let dot = found
        .iter()
        .find_map(|f| match &f.kind {
            FragmentKind::Line { line, .. } => line.items.iter().find_map(|i| match i {
                LineItem::Glyphs(r)
                    if matches!(
                        tree.get(r.id).kind,
                        a11y_pdf_render::boxes::BoxKind::Leader(_)
                    ) =>
                {
                    Some(r.glyphs.iter().take(2).map(|g| g.advance).sum::<f32>())
                }
                _ => None,
            }),
            _ => None,
        })
        .expect("dotted pattern width");
    let apart = (leader_starts[1] - leader_starts[0]) / dot;
    assert!((apart - apart.round()).abs() < 0.01, "{apart}");
}

#[test]
fn leaders_are_artifacts() {
    use a11y_pdf_render::pdf::{RenderOptions, render_html};
    let out = render_html(
        "<!doctype html><html lang=en><title>T</title><style>
           a::after { content: leader(dotted) '2' }</style><p><a href='#x'>Intro</a></p>
         <p id=x>x</p>",
        &RenderOptions::default(),
    )
    .expect("render");
    let doc = a11y_pdf_model::Document::load(out.pdf.clone()).expect("load");
    let tagged: String = doc.page_contents()[0]
        .marked
        .iter()
        .map(|m| m.stats.text.clone())
        .collect();
    assert!(tagged.contains("Intro") && tagged.contains('2'), "{tagged}");
    assert!(
        !tagged.contains(". ."),
        "the dots are not tagged text: {tagged}"
    );
    let report = a11y_pdf_check::check(&doc);
    assert!(report.passed(), "{}", report.to_text());
    assert!(out.accessibility.is_empty(), "{:?}", out.accessibility);
}

#[test]
fn content_moves_to_the_left_margin_of_each_page() {
    // Mirrored margins: left pages (the even ones, 0-based odd) have a wider inner margin.
    let (_, layout) = run(
        "@page :left { margin-left: 80px; margin-right: 0 }",
        &paras("P", 30),
    );
    assert!(layout.pages.len() >= 3);
    fn first_line_x(f: &Fragment) -> Option<f32> {
        match &f.kind {
            FragmentKind::Line { .. } => Some(f.rect.x),
            _ => f.children.iter().find_map(first_line_x),
        }
    }
    let xs: Vec<f32> = layout
        .pages
        .iter()
        .map(|p| p.fragments.iter().find_map(first_line_x).expect("a line"))
        .collect();
    assert_eq!(&xs[..3], &[40.0, 80.0, 40.0]);
}

/// The lines of a page with their top, in the flow (not in margin boxes).
fn lines_at(tree: &BoxTree, layout: &PagedLayout, page: usize) -> Vec<(String, f32)> {
    fn walk(f: &Fragment, out: &mut Vec<(String, f32)>) {
        if let FragmentKind::Line { text, .. } = &f.kind {
            out.push((text.clone(), f.rect.y));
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

const NOTE: &str = ".fn { float: footnote; line-height: 20px }";

#[test]
fn footnotes_go_to_the_bottom_of_the_page_of_their_call() {
    let (tree, layout) = run(
        NOTE,
        "<p>One<span class=fn>First note</span> two</p><p>Three<span class=fn>Second note</span></p>",
    );
    assert_eq!(layout.pages.len(), 1);
    let lines = lines_at(&tree, &layout, 0);
    let texts: Vec<&str> = lines.iter().map(|(t, _)| t.as_str()).collect();
    // The calls stay in the text, numbered across paragraphs; the notes start with their
    // marker.
    assert_eq!(
        texts,
        ["One1 two", "Three2", "1. First note", "2. Second note"]
    );
    // The notes end at the bottom of the page area (300 - 40), one below the other.
    assert_eq!(lines[2].1, 220.0);
    assert_eq!(lines[3].1, 240.0);
}

#[test]
fn a_line_moves_to_the_next_page_when_its_footnote_does_not_fit() {
    // 11 lines fit on a page; the 10th line calls a note of 2 lines (40px): it and its
    // note go to the next page, and the page before keeps 9 lines.
    let mut body = paras("P", 9);
    body.push_str("<p>Call<span class=fn>Long note<br>second line</span></p><p>After</p>");
    let (tree, layout) = run(NOTE, &body);
    assert_eq!(layout.pages.len(), 2);
    assert_eq!(flow_lines(&tree, &layout, 0).len(), 9);
    let second: Vec<String> = flow_lines(&tree, &layout, 1);
    assert_eq!(second, ["Call1", "After", "1. Long note", "second line"]);
    // Content of the page stops above the notes.
    let lines = lines_at(&tree, &layout, 1);
    assert_eq!(lines[2].1, 260.0 - 40.0);
}

#[test]
fn footnote_counter_and_pseudo_elements_can_be_styled() {
    let (tree, layout) = run(
        ".fn { float: footnote } .fn::footnote-call { content: '[' counter(footnote, lower-alpha) ']' }
         .fn::footnote-marker { content: counter(footnote, lower-alpha) ') ' }
         .again { counter-reset: footnote 9 }",
        "<p>A<span class=fn>x</span></p><p class=again>B<span class=fn>y</span></p>",
    );
    let texts = flow_lines(&tree, &layout, 0);
    assert_eq!(texts, ["A[a]", "B[j]", "a) x", "j) y"]);
}

#[test]
fn the_footnote_area_has_a_separator_above_the_notes() {
    let (tree, layout) = run(
        &format!(
            "{NOTE} @page {{ @footnote {{ margin-top: 5px; border-top: 2px solid; padding-top: 3px }} }}"
        ),
        "<p>One<span class=fn>Note</span></p>",
    );
    let lines = lines_at(&tree, &layout, 0);
    // The note ends at the bottom of the page area; the area's border box holds the
    // border, the padding and the note.
    assert_eq!(lines[1].1, 240.0);
    let area = layout.pages[0].footnote_area.expect("footnote area");
    assert_eq!(
        (area.x, area.y, area.width, area.height),
        (40.0, 235.0, 320.0, 25.0)
    );
    // A page without notes has no area.
    let (_, layout) = run(NOTE, "<p>No notes</p>");
    assert!(layout.pages[0].footnote_area.is_none());
}

#[test]
fn notes_beyond_the_max_height_wait_for_the_next_page() {
    let (tree, layout) = run(
        &format!("{NOTE} @page {{ @footnote {{ max-height: 30px }} }}"),
        "<p>A<span class=fn>first</span> B<span class=fn>second</span> C<span class=fn>third</span></p>",
    );
    // One 20px note fits in 30px: the others wait, in order, for pages of their own.
    assert_eq!(layout.pages.len(), 3);
    assert_eq!(flow_lines(&tree, &layout, 0), ["A1 B2 C3", "1. first"]);
    assert_eq!(flow_lines(&tree, &layout, 1), ["2. second"]);
    assert_eq!(flow_lines(&tree, &layout, 2), ["3. third"]);
}

#[test]
fn page_rules_can_number_footnotes_per_page() {
    use a11y_pdf_render::boxes::build_box_tree_with;
    use a11y_pdf_render::layout::targets;
    let html = format!(
        "<!doctype html><style>@page {{ size: 400px 300px; margin: 40px; counter-reset: footnote }}
         body {{ margin: 0; font: 10px/20px sans-serif }} p {{ margin: 0 }} {NOTE}
         .break {{ break-before: page }}</style>
         <p>A<span class=fn>a</span> B<span class=fn>b</span></p>
         <p class=break>C<span class=fn>c</span></p>"
    );
    let s = style_document(Document::parse(&html), &StyleOptions::default());
    let tree = build_box_tree(&s);
    let mut cx = TextContext::new(FontDb::new());
    let options = LayoutOptions::default();
    let layout = layout_document(&s, &tree, &mut cx, &options);
    let found = targets(&s, &tree, &layout);
    let tree = build_box_tree_with(&s, &found);
    let layout = layout_document(&s, &tree, &mut cx, &options);
    assert_eq!(flow_lines(&tree, &layout, 0), ["A1 B2", "1. a", "2. b"]);
    assert_eq!(flow_lines(&tree, &layout, 1), ["C1", "1. c"]);
}

#[test]
fn content_takes_the_width_of_each_page() {
    // The first page has 120px of content width, the others 320px.
    let words = "word ".repeat(150);
    let (tree, layout) = run(
        "@page :first { size: 200px 300px }",
        &format!("<p id=p>{words}</p><div id=d style='width:50%; height:10px'></div>"),
    );
    assert!(layout.pages.len() >= 2);
    let widest = |page: usize| {
        fn walk(f: &Fragment, out: &mut f32) {
            if let FragmentKind::Line { line, .. } = &f.kind {
                *out = out.max(line.width);
            }
            f.children.iter().for_each(|c| walk(c, out));
        }
        let mut w = 0.0f32;
        layout.pages[page]
            .fragments
            .iter()
            .for_each(|f| walk(f, &mut w));
        w
    };
    assert!(widest(0) <= 120.5, "{}", widest(0));
    assert!(widest(1) > 200.0, "{}", widest(1));
    // No word is lost or repeated at the break.
    let total: usize = (0..layout.pages.len())
        .flat_map(|p| flow_lines(&tree, &layout, p))
        .map(|l| l.split_whitespace().count())
        .sum();
    assert_eq!(total, 150);
    // Boxes take the width of the page they are on: the paragraph continued on the
    // second page, and the div (50%) after it.
    let body = |page: usize| &layout.pages[page].fragments[0].children[0];
    assert_eq!(body(0).rect.width, 120.0);
    assert_eq!(body(1).children[0].rect.width, 320.0);
    let last = body(layout.pages.len() - 1);
    assert_eq!(last.children.last().unwrap().rect.width, 160.0);
}

#[test]
fn page_names_propagate_from_first_children() {
    // The second div starts with a descendant on page `a`: no break before it.
    let (tree, layout) = run(
        "",
        r#"<div style="page: a"><p>one</p></div>
           <div style="page: b"><div style="page: c"><p style="page: a">two</p></div></div>
           <div style="page: b"><p>three</p></div>"#,
    );
    assert_eq!(layout.pages.len(), 2);
    assert_eq!(flow_lines(&tree, &layout, 0), ["one", "two"]);
    assert_eq!(layout.pages[1].name.as_deref(), Some("b"));
}

#[test]
fn positioned_boxes_continue_on_added_pages() {
    // 220px of page area: a 500px box from the top fills three pages.
    let (tree, layout) = run(
        "",
        r#"<p>flow</p><div id=abs style="position: absolute; top: 0; height: 500px"></div>"#,
    );
    assert_eq!(layout.pages.len(), 3);
    let abs = (0..tree.len())
        .map(a11y_pdf_render::boxes::BoxId)
        .find(|&i| tree.get(i).style.position == Position::Absolute)
        .unwrap();
    let heights: Vec<f32> = layout
        .pages
        .iter()
        .flat_map(|p| p.fragments.iter().filter(|f| f.id == abs))
        .map(|f| f.rect.height)
        .collect();
    assert_eq!(heights.len(), 3);
    assert!(
        (heights.iter().sum::<f32>() - 500.0).abs() < 0.5,
        "{heights:?}"
    );
}

#[test]
fn percentage_heights_resolve_against_the_page_area() {
    let (tree, layout) = run(
        "html { height: 100%; box-sizing: border-box; border: 10px solid } body { height: 50% }",
        "<p>x</p>",
    );
    let root = layout.pages[0].fragments[0].clone();
    assert_eq!(root.id, tree.root.unwrap());
    assert!((root.rect.height - 220.0).abs() < 0.01, "{:?}", root.rect);
    assert!((root.children[0].rect.height - 100.0).abs() < 0.01);
}

#[test]
fn boxes_without_height_do_not_end_a_named_page() {
    let (tree, layout) = run(
        "",
        r#"<p style="page: a">a</p><div style="page: b; height: 0">b</div>
           <div style="page: c; height: 0">c</div><p style="page: d">d</p><p style="page: e">e</p>"#,
    );
    assert_eq!(layout.pages.len(), 3);
    assert_eq!(flow_lines(&tree, &layout, 1), ["b", "c", "d"]);
}

#[test]
fn auto_page_margins_center_a_page_area_of_given_size() {
    let (_, layout) = run(
        "@page { size: 400px 300px; width: 200px; height: 100px; margin: auto }",
        "<p>x</p>",
    );
    let g = layout.pages[0].geometry.clone();
    assert_eq!((g.width, g.height), (400.0, 300.0));
    assert_eq!((g.margin_left, g.margin_right), (100.0, 100.0));
    assert_eq!((g.margin_top, g.margin_bottom), (100.0, 100.0));
}

#[test]
fn page_width_and_height_percentages_refer_to_the_page_size() {
    let (_, layout) = run(
        "@page { size: 500px; margin: 10%; width: 40%; height: 60% }",
        "<p>x</p>",
    );
    let g = layout.pages[0].geometry.clone();
    assert_eq!((g.width, g.height), (300.0, 400.0));
}

#[test]
fn a_forced_break_in_an_absolute_box_starts_a_page() {
    let (tree, layout) = run(
        "",
        "<div style='position: absolute'><p>one</p><p style='break-before: page'>two</p></div>",
    );
    assert_eq!(flow_lines(&tree, &layout, 0), ["one"]);
    assert_eq!(flow_lines(&tree, &layout, 1), ["two"]);
}

#[test]
fn a_margin_box_of_max_content_height_is_as_tall_as_its_content() {
    let (tree, layout) = run(
        "@page { @top-center { content: 'x'; height: max-content; font: 10px/20px sans-serif } }",
        "<p>x</p>",
    );
    let f = layout.pages[0]
        .fragments
        .iter()
        .find(|f| tree.margin_box(f.id) == Some("top-center"))
        .unwrap();
    assert_eq!(f.rect.height, 20.0);
}

/// The slices on a page (outside margin boxes): (y, height, repeated) and what they hold
/// (line text, or "box" for a box).
fn slices(layout: &PagedLayout, page: usize) -> Vec<(f32, f32, bool, String)> {
    fn walk(f: &Fragment, out: &mut Vec<(f32, f32, bool, String)>) {
        if let FragmentKind::Slice = f.kind {
            let what = match &f.children[0].kind {
                FragmentKind::Line { text, .. } => text.clone(),
                _ => "box".to_owned(),
            };
            out.push((f.rect.y, f.rect.height, f.repeated, what));
            return;
        }
        for c in &f.children {
            walk(c, out);
        }
    }
    let mut out = Vec::new();
    for f in &layout.pages[page].fragments {
        walk(f, &mut out);
    }
    out
}

/// The top of the line with `text` on a page.
fn line_top(layout: &PagedLayout, page: usize, text: &str) -> Option<f32> {
    fn walk(f: &Fragment, text: &str) -> Option<f32> {
        if let FragmentKind::Line { text: t, .. } = &f.kind
            && t == text
        {
            return Some(f.rect.y);
        }
        f.children.iter().find_map(|c| walk(c, text))
    }
    layout.pages[page]
        .fragments
        .iter()
        .find_map(|f| walk(f, text))
}

#[test]
fn lines_taller_than_a_page_are_sliced() {
    // A 500px line: 220px on the first page, 220 on the second, 60 on the third, where
    // the next line follows it.
    let (_, layout) = run("", "<p style='line-height: 500px'>tall</p><p>after</p>");
    assert_eq!(layout.pages.len(), 3);
    assert_eq!(slices(&layout, 0), [(40.0, 220.0, false, "tall".into())]);
    assert_eq!(slices(&layout, 1), [(40.0, 220.0, true, "tall".into())]);
    assert_eq!(slices(&layout, 2), [(40.0, 60.0, true, "tall".into())]);
    assert_eq!(line_top(&layout, 2, "after"), Some(100.0));
}

#[test]
fn images_taller_than_a_page_are_sliced() {
    // After a line, the image starts on a new page and runs on to the next one.
    let (_, layout) = run(
        "",
        "<p>before</p><img style='display: block' width=50 height=300><p>after</p>",
    );
    assert_eq!(layout.pages.len(), 3);
    assert_eq!(slices(&layout, 1), [(40.0, 220.0, false, "box".into())]);
    assert_eq!(slices(&layout, 2), [(40.0, 80.0, true, "box".into())]);
    assert_eq!(line_top(&layout, 2, "after"), Some(120.0));
}

#[test]
fn relatively_positioned_inline_boxes_move_their_text() {
    let glyph_start = |body: &str| {
        let (_, layout) = run("", body);
        fn walk(f: &Fragment) -> Option<(f32, f32)> {
            if let FragmentKind::Line { line, .. } = &f.kind {
                return line.items.iter().find_map(|i| match i {
                    a11y_pdf_render::text::LineItem::Glyphs(r) => {
                        Some((f.rect.x + r.glyphs[0].x, f.rect.y + r.baseline))
                    }
                    _ => None,
                });
            }
            f.children.iter().find_map(walk)
        }
        layout.pages[0]
            .fragments
            .iter()
            .find_map(walk)
            .expect("a line")
    };
    let (x, y) = glyph_start("<p><span>x</span></p>");
    let (rx, ry) =
        glyph_start("<p><span style='position: relative; left: 30px; top: 5px'>x</span></p>");
    assert_eq!((rx - x, ry - y), (30.0, 5.0));
}
