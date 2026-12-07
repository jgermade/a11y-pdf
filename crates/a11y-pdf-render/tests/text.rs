//! Fonts, shaping and line breaking. Needs at least one bundled font family.
#![cfg(any(feature = "noto", feature = "dejavu"))]

use a11y_pdf_render::boxes::{BoxId, BoxKind, BoxTree, build_box_tree};
use a11y_pdf_render::dom::Document;
use a11y_pdf_render::style::{StyleOptions, StyledDocument, style_document};
use a11y_pdf_render::text::{
    AtomicSize, FontDb, LineItem, Paragraph, TextContext, layout_paragraph,
};

const MONO: &[u8] = include_bytes!("../../a11y-pdf-fonts/fonts/noto/NotoSansMono-Regular.ttf");

fn styled(html: &str) -> (StyledDocument, BoxTree) {
    let s = style_document(Document::parse(html), &StyleOptions::default());
    let tree = build_box_tree(&s);
    (s, tree)
}

/// The first block container with inline content.
fn first_paragraph(tree: &BoxTree) -> BoxId {
    tree.descendants(tree.root.unwrap())
        .into_iter()
        .find(|&b| {
            let bx = tree.get(b);
            matches!(bx.kind, BoxKind::Block)
                && !bx.children.is_empty()
                && bx.children.iter().all(|&c| tree.get(c).is_inline_level())
        })
        .expect("a paragraph")
}

fn layout_with(cx: &mut TextContext, html: &str, width: f32) -> Paragraph {
    let (s, tree) = styled(html);
    let p = first_paragraph(&tree);
    layout_paragraph(cx, &s.document, &tree, p, width, &mut |_| AtomicSize {
        width: 100.0,
        height: 50.0,
        baseline: None,
    })
}

fn layout(html: &str, width: f32) -> Paragraph {
    layout_with(&mut TextContext::new(FontDb::new()), html, width)
}

fn runs(p: &Paragraph) -> Vec<&a11y_pdf_render::text::GlyphRun> {
    p.lines
        .iter()
        .flat_map(|l| &l.items)
        .filter_map(|i| match i {
            LineItem::Glyphs(g) => Some(g),
            LineItem::Atomic { .. } => None,
        })
        .collect()
}

#[test]
#[cfg(feature = "noto")]
fn bundled_families_are_registered() {
    let mut db = FontDb::new();
    let names = db.family_names();
    for family in ["Noto Serif", "Noto Sans", "Noto Sans Mono"] {
        assert!(names.iter().any(|n| n == family), "{family} in {names:?}");
    }
    assert_eq!(db.fallback_families()[0], "Noto Serif");
}

#[test]
fn lines_wrap_at_the_width() {
    let text = "<p>The quick brown fox jumps over the lazy dog. ".to_owned() + &"word ".repeat(40);
    let wide = layout(&text, 10_000.0);
    let narrow = layout(&text, 200.0);
    assert_eq!(wide.lines.len(), 1);
    assert!(narrow.lines.len() > 5, "{} lines", narrow.lines.len());
    assert!(narrow.width <= 200.0);
    // Lines stack without gaps.
    for pair in narrow.lines.windows(2) {
        assert!((pair[0].top + pair[0].height - pair[1].top).abs() < 0.01);
    }
    assert!((narrow.height - narrow.lines.iter().map(|l| l.height).sum::<f32>()).abs() < 0.1);
    assert!(narrow.min_content_width < narrow.max_content_width);
    assert!(narrow.missing_glyphs.is_empty());
}

#[test]
fn line_height_and_breaks() {
    let p = layout(
        "<p style='font-size: 10px; line-height: 2'>a<br>b<br>c</p>",
        500.0,
    );
    assert_eq!(p.lines.len(), 3);
    for line in &p.lines {
        assert!((line.height - 20.0).abs() < 0.01, "{}", line.height);
    }
    let p = layout(
        "<p style='line-height: 30px; white-space: nowrap'>a b c d e f g</p>",
        5.0,
    );
    assert_eq!(p.lines.len(), 1);
    assert!((p.height - 30.0).abs() < 0.01);
    let p = layout("<pre>one\ntwo\n\nfour</pre>", 500.0);
    assert_eq!(p.lines.len(), 4);
}

#[test]
fn fonts_follow_the_style() {
    let p = layout(
        "<p>serif <b>bold</b> <i>italic</i> <code>mono</code> \
         <span style='font-family: sans-serif'>sans</span></p>",
        2000.0,
    );
    let runs = runs(&p);
    let font_of = |word: &str| {
        let at = p.text.find(word).unwrap();
        let run = runs
            .iter()
            .find(|r| r.text_range.contains(&at))
            .unwrap_or_else(|| panic!("run for {word}"));
        (run.font.id(), run.synthetic_bold, run.synthetic_skew)
    };
    let fonts: Vec<_> = ["serif", "bold", "italic", "mono", "sans"]
        .iter()
        .map(|w| font_of(w))
        .collect();
    // Five different faces, none synthesized.
    for (i, a) in fonts.iter().enumerate() {
        assert!(!a.1 && a.2.is_none(), "{a:?}");
        for b in &fonts[i + 1..] {
            assert_ne!(a.0, b.0);
        }
    }
    // Monospace glyphs share one advance.
    let at = p.text.find("mono").unwrap();
    let mono = runs.iter().find(|r| r.text_range.contains(&at)).unwrap();
    let advances: Vec<f32> = mono.glyphs.iter().map(|g| g.advance).collect();
    assert!(
        advances.windows(2).all(|w| (w[0] - w[1]).abs() < 0.01),
        "{advances:?}"
    );
}

#[test]
fn coverage_and_missing_glyphs() {
    let p = layout("<p>Ελληνικά, кириллица, Latin ñ ç ß</p>", 2000.0);
    assert!(p.missing_glyphs.is_empty(), "{:?}", p.missing_glyphs);
    let p = layout("<p>中文 text</p>", 2000.0);
    assert_eq!(p.missing_glyphs, ['中', '文']);
}

#[test]
fn atomic_inlines_are_placed() {
    let p = layout("<p>before <img src=x.png alt=x> after</p>", 2000.0);
    assert_eq!(p.lines.len(), 1);
    let atomic = p.lines[0]
        .items
        .iter()
        .find_map(|i| match i {
            LineItem::Atomic {
                x, width, height, ..
            } => Some((*x, *width, *height)),
            LineItem::Glyphs(_) => None,
        })
        .expect("the image");
    assert!(atomic.0 > 0.0);
    assert_eq!((atomic.1, atomic.2), (100.0, 50.0));
    assert!(p.lines[0].height >= 50.0);
}

#[test]
fn text_align_and_indent() {
    let centered = layout("<p style='text-align: center'>x</p>", 1000.0);
    let line = &centered.lines[0];
    assert!((line.offset - (1000.0 - line.width) / 2.0).abs() < 0.5);
    let indented = layout("<p style='text-indent: 40px'>x</p>", 1000.0);
    let LineItem::Glyphs(run) = &indented.lines[0].items[0] else {
        panic!()
    };
    assert!((run.glyphs[0].x - 40.0).abs() < 0.5, "{}", run.glyphs[0].x);
}

const MONO_WOFF: &[u8] = include_bytes!("fixtures/mono-subset.woff");
const MONO_WOFF2: &[u8] = include_bytes!("fixtures/mono-subset.woff2");

#[test]
fn woff_and_woff2_fonts_load() {
    for (name, data) in [("m.woff", MONO_WOFF), ("m.woff2", MONO_WOFF2)] {
        let html = format!(
            "<style>@font-face {{ font-family: Packed; src: url({name}) }} \
             p {{ font-family: Packed, serif }}</style><p>iiiWWW</p>"
        );
        let (s, tree) = styled(&html);
        let mut db = FontDb::new();
        let diagnostics =
            db.add_font_faces(&s.font_faces, &|url| (url == name).then(|| data.to_vec()));
        assert!(
            diagnostics.unloaded.is_empty(),
            "{name}: {:?}",
            diagnostics.unloaded
        );
        assert!(db.family_names().iter().any(|n| n == "Packed"), "{name}");
        let mut cx = TextContext::new(db);
        let p = layout_paragraph(
            &mut cx,
            &s.document,
            &tree,
            first_paragraph(&tree),
            1000.0,
            &mut |_| AtomicSize::default(),
        );
        let glyphs = &runs(&p)[0].glyphs;
        // The monospace face is used: `i` and `W` have the same advance.
        assert!(
            (glyphs[0].advance - glyphs[5].advance).abs() < 0.01,
            "{name}"
        );
    }
}

#[test]
fn invalid_or_oversized_woff_fonts_are_reported() {
    // A WOFF2 header declaring a 1 GiB font (`totalSfntSize` at offset 16) is refused before decoding.
    let mut huge = MONO_WOFF2.to_vec();
    huge[16..20].copy_from_slice(&(1u32 << 30).to_be_bytes());
    let mut truncated = MONO_WOFF.to_vec();
    truncated.truncate(100);
    let html = "<style>@font-face { font-family: A; src: url(huge.woff2) } \
                @font-face { font-family: B; src: url(cut.woff) } \
                @font-face { font-family: C; src: url(junk.woff2) }</style><p>x</p>";
    let (s, _) = styled(html);
    let mut db = FontDb::new();
    let diagnostics = db.add_font_faces(&s.font_faces, &|url| match url {
        "huge.woff2" => Some(huge.clone()),
        "cut.woff" => Some(truncated.clone()),
        "junk.woff2" => Some(b"wOF2 and more".to_vec()),
        _ => None,
    });
    assert_eq!(
        diagnostics.unloaded,
        [
            ("huge.woff2".to_owned(), "invalid WOFF2 font"),
            ("cut.woff".to_owned(), "invalid WOFF font"),
            ("junk.woff2".to_owned(), "invalid WOFF2 font"),
        ]
    );
}

#[test]
fn font_face_rules_load_fonts() {
    let html = "<style>@font-face { font-family: 'Fancy Face'; src: url(missing.woff2), \
                url(f.ttf) format('truetype') } \
                @font-face { font-family: Broken; src: url(gone.ttf) } \
                p { font-family: 'Fancy Face', serif }</style><p>iiiWWW</p>";
    let (s, tree) = styled(html);
    let mut db = FontDb::new();
    let diagnostics = db.add_font_faces(&s.font_faces, &|url| match url {
        "f.ttf" => Some(MONO.to_vec()),
        "missing.woff2" => Some(b"wOF2....".to_vec()),
        _ => None,
    });
    assert_eq!(diagnostics.invalid_rules, 0);
    assert_eq!(
        diagnostics.unloaded,
        [("gone.ttf".to_owned(), "not found")],
        "the failure of the first source is not reported once a later one loads"
    );
    assert!(db.family_names().iter().any(|n| n == "Fancy Face"));
    let mut cx = TextContext::new(db);
    let p = layout_paragraph(
        &mut cx,
        &s.document,
        &tree,
        first_paragraph(&tree),
        1000.0,
        &mut |_| AtomicSize::default(),
    );
    let glyphs = &runs(&p)[0].glyphs;
    // The monospace face is used: `i` and `W` have the same advance.
    assert!((glyphs[0].advance - glyphs[5].advance).abs() < 0.01);
}

#[test]
fn inline_boxes_take_their_edges_and_have_a_fragment_per_line() {
    let html = "<p style='font: 20px/1 sans-serif'>ab<span style='padding: 0 10px; \
                border-left: 5px solid; background: #eee'>cd ef gh</span>ij</p>";
    let wide = layout(html, 1000.0);
    let narrow_plain = layout(
        "<p style='font: 20px/1 sans-serif'>abcd ef ghij</p>",
        1000.0,
    );
    // Start edge 15px, end edge 10px.
    let extra = wide.lines[0].width - narrow_plain.lines[0].width;
    assert!((extra - 25.0).abs() < 0.5, "{extra}");
    let f = &wide.lines[0].inline_boxes;
    assert_eq!(f.len(), 1);
    assert!(f[0].first && f[0].last);
    // The edges glue to the text: no break between "ab" and the span, nor before "ij".
    // The word joiners that glue them have no glyphs.
    for r in runs(&wide) {
        for g in &r.glyphs {
            assert_ne!(&r.text[g.cluster.clone()], "\u{2060}", "{r:?}");
        }
    }

    let narrow = layout(html, 80.0);
    let parts: Vec<(bool, bool)> = narrow
        .lines
        .iter()
        .flat_map(|l| &l.inline_boxes)
        .map(|f| (f.first, f.last))
        .collect();
    assert!(parts.len() > 1, "{parts:?}");
    assert_eq!(parts.first(), Some(&(true, false)));
    assert_eq!(parts.last(), Some(&(false, true)));
    let first_line: String = narrow.lines[0]
        .items
        .iter()
        .filter_map(|i| match i {
            LineItem::Glyphs(g) => Some(g.text.as_str()),
            LineItem::Atomic { .. } => None,
        })
        .collect();
    assert!(
        first_line.replace('\u{2060}', "").starts_with("abcd"),
        "{first_line:?}"
    );
}
