//! Text: fonts, shaping and line breaking of inline formatting contexts.
//!
//! [`FontDb`] holds the fonts (bundled and `@font-face`). [`layout_paragraph`] takes a
//! block container of the box tree whose children are inline-level, shapes its text
//! with `parley` (HarfRust) and breaks it into lines at a width. Atomic inlines
//! (inline blocks, images) take part as boxes whose size the caller measures.

mod fonts;

use std::ops::Range;

use parley::fontique::Blob;
use parley::{
    Alignment, AlignmentOptions, FontFamily, FontFamilyName, FontStyle, FontWeight, GenericFamily,
    IndentOptions, InlineBox, Language, Layout, LayoutContext, LineHeight, OverflowWrap,
    PositionedLayoutItem, StyleProperty, TextWrapMode, VerticalAlign, WhiteSpaceCollapse,
    YieldData,
};

pub use a11y_pdf_fonts::Generic;
pub use fonts::{FontDb, FontFaceDiagnostics, FontLoadFn};

use crate::boxes::{BoxId, BoxKind, BoxTree};
use crate::dom::{Document, NodeData, NodeId};
use crate::style::properties::{self, ComputedStyle, TextAlign};

/// The object replacement character that stands for an atomic inline in the text.
const OBJECT: char = '\u{fffc}';

/// The size of an atomic inline, in pixels, as measured by block layout.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AtomicSize {
    /// Width of the margin box.
    pub width: f32,
    /// Height of the margin box.
    pub height: f32,
    /// Distance from the top of the margin box to its baseline; `None` for the bottom
    /// edge (replaced elements).
    pub baseline: Option<f32>,
}

/// A laid-out inline formatting context.
#[derive(Debug, Clone, Default)]
pub struct Paragraph {
    /// The text that was shaped: text boxes, `\n` for line breaks and U+FFFC for atomic
    /// inlines.
    pub text: String,
    /// The lines, top to bottom.
    pub lines: Vec<Line>,
    /// Total height of the lines.
    pub height: f32,
    /// Widest line, without trailing white space.
    pub width: f32,
    /// Narrowest width the content fits in without overflowing (the longest word).
    pub min_content_width: f32,
    /// Width of the content without any soft wrap.
    pub max_content_width: f32,
    /// Glyphs no font had (shaped as `.notdef`), with the characters they stand for.
    pub missing_glyphs: Vec<char>,
    /// Floats and absolutely positioned boxes among the inline content, with the byte
    /// offset in [`Self::text`] where they occur.
    pub out_of_flow: Vec<(usize, BoxId)>,
}

/// One line box.
#[derive(Debug, Clone, Default)]
pub struct Line {
    /// Top of the line box, from the top of the paragraph.
    pub top: f32,
    /// Height of the line box.
    pub height: f32,
    /// Baseline, from the top of the paragraph.
    pub baseline: f32,
    /// Horizontal offset of the content (alignment and indent).
    pub offset: f32,
    /// Advance of the content.
    pub width: f32,
    /// Range of [`Paragraph::text`] on this line.
    pub text_range: Range<usize>,
    /// Glyph runs and atomic inlines, in visual order.
    pub items: Vec<LineItem>,
    /// The fragments of inline boxes with a border, padding or background on this line,
    /// outer boxes first.
    pub inline_boxes: Vec<InlineFragment>,
}

/// The part of an inline box on one line: its border box, from the paragraph's left
/// edge and top.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InlineFragment {
    /// The inline box.
    pub id: BoxId,
    /// Left edge of the border box.
    pub x: f32,
    /// Top edge of the border box.
    pub y: f32,
    /// Width of the border box.
    pub width: f32,
    /// Height of the border box.
    pub height: f32,
    /// Whether the box starts on this line (it has its start border and padding).
    pub first: bool,
    /// Whether the box ends on this line (it has its end border and padding).
    pub last: bool,
}

/// Something placed on a line.
#[derive(Debug, Clone)]
pub enum LineItem {
    /// Glyphs of one font and style.
    Glyphs(GlyphRun),
    /// An atomic inline.
    Atomic {
        /// The box.
        id: BoxId,
        /// Left edge, from the paragraph's left edge.
        x: f32,
        /// Top edge, from the paragraph's top edge.
        y: f32,
        /// Width.
        width: f32,
        /// Height.
        height: f32,
    },
}

/// A run of glyphs in one font, size and style.
#[derive(Debug, Clone)]
pub struct GlyphRun {
    /// The text box (or marker) the text comes from.
    pub id: BoxId,
    /// The font file data.
    pub font: Blob<u8>,
    /// Index of the font in a collection file.
    pub font_index: u32,
    /// The axes of a variable font that are not at their default, as `wght` for its weight.
    pub variations: Vec<([u8; 4], f32)>,
    /// Font size in pixels.
    pub font_size: f32,
    /// Whether bold must be synthesized (the font is lighter than asked for).
    pub synthetic_bold: bool,
    /// Skew angle in degrees when italic must be synthesized.
    pub synthetic_skew: Option<f32>,
    /// Baseline, from the top of the paragraph.
    pub baseline: f32,
    /// The font's ascent and descent at this size (the content area of the text).
    pub ascent: f32,
    /// See [`Self::ascent`].
    pub descent: f32,
    /// The glyphs, positioned from the paragraph's left edge and the baseline.
    pub glyphs: Vec<Glyph>,
    /// Range of [`Paragraph::text`] the run covers.
    pub text_range: Range<usize>,
    /// Whether the run is right to left.
    pub rtl: bool,
    /// The text of [`Self::text_range`].
    pub text: String,
    /// Underline position (from the baseline, positive is down) and thickness, if the
    /// text is underlined.
    pub underline: Option<(f32, f32)>,
    /// Line-through position and thickness, if the text is struck through.
    pub strikethrough: Option<(f32, f32)>,
}

/// A positioned glyph.
#[derive(Debug, Clone, PartialEq)]
pub struct Glyph {
    /// Glyph id in the font; 0 is `.notdef`.
    pub id: u32,
    /// Left edge, from the paragraph's left edge.
    pub x: f32,
    /// Offset from the baseline (positive is down).
    pub y: f32,
    /// Advance width.
    pub advance: f32,
    /// The text the glyph stands for, as a byte range of [`GlyphRun::text`]. Every glyph
    /// of a cluster has the cluster's range; a ligature has the range of all its
    /// characters.
    pub cluster: Range<usize>,
}

/// The parley brush: the box a range of text belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Brush(usize);

/// Reusable state for laying out paragraphs.
pub struct TextContext {
    /// The fonts.
    pub fonts: FontDb,
    layout: LayoutContext<Brush>,
    /// Characters laid out so far that no font could lay out (no glyph run covers
    /// them): with no font at all, text has no runs and would vanish unreported.
    pub unfonted: Vec<char>,
}

impl std::fmt::Debug for TextContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextContext")
            .field("fonts", &self.fonts)
            .finish_non_exhaustive()
    }
}

impl TextContext {
    /// A context over a font database.
    pub fn new(fonts: FontDb) -> Self {
        Self {
            fonts,
            layout: LayoutContext::new(),
            unfonted: Vec::new(),
        }
    }
}

/// Whether a character of paragraph text needs a glyph (not white space, a control or
/// format character, or the placeholder of an atomic inline).
pub(crate) fn is_drawn_char(c: char) -> bool {
    !c.is_whitespace()
        && !c.is_control()
        && !matches!(c, OBJECT | '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}' | '\u{feff}')
}

/// A styled range of the paragraph text.
struct Span {
    range: Range<usize>,
    id: BoxId,
    decoration: properties::TextDecorationLine,
}

struct Collected {
    text: String,
    spans: Vec<Span>,
    atomics: Vec<(usize, BoxId)>,
    out_of_flow: Vec<(usize, BoxId)>,
    /// Leaders (they are also atomics, of no width).
    leaders: Vec<BoxId>,
    /// The space before and after inline boxes (margin, border and padding): byte
    /// offset, box, width, and whether it is the end.
    edges: Vec<(usize, BoxId, f32, bool)>,
    /// Inline boxes that have a border box to paint or edges, with their text range.
    inlines: Vec<(BoxId, Range<usize>)>,
}

/// The ids of the parley inline boxes that stand for the edges of inline boxes.
const EDGE: u64 = 1 << 40;

/// Margin, border and padding at the start and end of inline box `s` (left to right).
fn inline_edges(s: &ComputedStyle, cb_width: f32) -> (f32, f32) {
    let b = crate::layout::border_widths(s);
    let p = crate::layout::paddings(s, cb_width);
    let m = |v: &crate::style::values::LengthPercentageAuto| match v {
        crate::style::values::LengthPercentageAuto::Auto => 0.0,
        crate::style::values::LengthPercentageAuto::Value(l) => l.resolve(cb_width),
    };
    (
        m(&s.margin_left) + b.left + p.left,
        m(&s.margin_right) + b.right + p.right,
    )
}

/// Collects the inline content of a block container.
fn collect(tree: &BoxTree, block: BoxId, cb_width: f32) -> Collected {
    let mut out = Collected {
        text: String::new(),
        spans: Vec::new(),
        atomics: Vec::new(),
        out_of_flow: Vec::new(),
        leaders: Vec::new(),
        edges: Vec::new(),
        inlines: Vec::new(),
    };
    let decoration = properties::TextDecorationLine::default();
    for &child in &tree.get(block).children {
        collect_box(tree, child, decoration, cb_width, &mut out);
    }
    // A forced break that ends the block opens no line after it (as browsers do with a
    // preserved newline or a `<br>` at the end); alone, it makes one empty line.
    if !out.text.is_empty() && out.text.ends_with('\n') {
        let end = out.text.len() - 1;
        out.text.truncate(end);
        for span in &mut out.spans {
            span.range.start = span.range.start.min(end);
            span.range.end = span.range.end.min(end);
        }
        for e in &mut out.edges {
            e.0 = e.0.min(end);
        }
        for (_, r) in &mut out.inlines {
            r.start = r.start.min(end);
            r.end = r.end.min(end);
        }
    }
    insert_edges(&mut out);
    out
}

/// Puts the object replacement characters that parley needs for the edges of inline
/// boxes into the text, glued to the content of the box with word joiners so that they
/// add no break opportunity, and moves the offsets after them.
fn insert_edges(out: &mut Collected) {
    if out.edges.is_empty() {
        return;
    }
    const JOINER: char = '\u{2060}';
    let old = std::mem::take(&mut out.text);
    let mut text = String::with_capacity(old.len() + out.edges.len() * 9);
    // (old offset, bytes inserted there)
    let mut inserted: Vec<(usize, usize)> = Vec::new();
    let mut last = 0;
    for e in &mut out.edges {
        let at = e.0.min(old.len());
        text.push_str(&old[last..at]);
        last = at;
        let start = text.len();
        let glue_before = text.chars().next_back().is_some_and(|c| !c.is_whitespace());
        let glue_after = old[at..].chars().next().is_some_and(|c| !c.is_whitespace());
        if glue_before {
            text.push(JOINER);
        }
        e.0 = text.len();
        text.push(OBJECT);
        if glue_after {
            text.push(JOINER);
        }
        inserted.push((at, text.len() - start));
    }
    text.push_str(&old[last..]);
    // An offset moves by what was inserted before it (`at_too`: also at it).
    let map = |p: usize, at_too: bool| {
        p + inserted
            .iter()
            .filter(|&&(at, _)| at < p || at_too && at == p)
            .map(|&(_, n)| n)
            .sum::<usize>()
    };
    for span in &mut out.spans {
        span.range = map(span.range.start, true)..map(span.range.end, false);
    }
    for (p, _) in out.atomics.iter_mut().chain(out.out_of_flow.iter_mut()) {
        *p = map(*p, true);
    }
    for (_, r) in &mut out.inlines {
        *r = map(r.start, false)..map(r.end, true);
    }
    out.text = text;
}

fn collect_box(
    tree: &BoxTree,
    id: BoxId,
    inherited: properties::TextDecorationLine,
    cb_width: f32,
    out: &mut Collected,
) {
    let b = tree.get(id);
    if b.is_out_of_flow() {
        // Floats and positioned boxes are placed by block layout.
        out.out_of_flow.push((out.text.len(), id));
        return;
    }
    let start = out.text.len();
    match &b.kind {
        BoxKind::Text(text) => {
            out.text.push_str(text);
            out.spans.push(Span {
                range: start..out.text.len(),
                id,
                decoration: inherited,
            });
        }
        BoxKind::LineBreak => {
            out.text.push('\n');
            out.spans.push(Span {
                range: start..out.text.len(),
                id,
                decoration: inherited,
            });
        }
        // An outside marker is placed next to the first line by block layout.
        BoxKind::Marker { outside: true } => {}
        BoxKind::Inline | BoxKind::Marker { outside: false } => {
            // Decorations propagate to the text of descendants.
            let own = b.style.text_decoration_line;
            let decoration = properties::TextDecorationLine {
                underline: inherited.underline || own.underline,
                overline: inherited.overline || own.overline,
                line_through: inherited.line_through || own.line_through,
            };
            let (start_edge, end_edge) = if b.kind == BoxKind::Inline {
                inline_edges(&b.style, cb_width)
            } else {
                (0.0, 0.0)
            };
            if start_edge != 0.0 {
                out.edges.push((start, id, start_edge, false));
            }
            for &child in &b.children {
                collect_box(tree, child, decoration, cb_width, out);
            }
            if end_edge != 0.0 {
                out.edges.push((out.text.len(), id, end_edge, true));
            }
            let s = &b.style;
            let border = crate::layout::border_widths(s);
            let painted = s.background_color.a > 0.0
                || border.top + border.right + border.bottom + border.left > 0.0;
            // (Positioned ones too: they are the containing blocks of absolutely
            // positioned descendants.)
            let positioned = !matches!(s.position, crate::style::properties::Position::Static);
            if b.kind == BoxKind::Inline
                && (painted || positioned || start_edge != 0.0 || end_edge != 0.0)
            {
                out.inlines.push((id, start..out.text.len()));
            }
        }
        _ => {
            if matches!(b.kind, BoxKind::Leader(_)) {
                out.leaders.push(id);
            }
            out.text.push(OBJECT);
            out.atomics.push((start, id));
            out.spans.push(Span {
                range: start..out.text.len(),
                id,
                decoration: inherited,
            });
        }
    }
}

/// The font stack of a style: its families, then every bundled family as fallback.
fn font_stack(style: &ComputedStyle, fallback: &[String]) -> FontFamily<'static> {
    let mut stack: Vec<FontFamilyName<'static>> = style
        .font_family
        .iter()
        .map(|name| match GenericFamily::parse(name) {
            // Generic families are stored lowercased; quoted names keep their case.
            Some(g) if !name.bytes().any(|b| b.is_ascii_uppercase()) => FontFamilyName::Generic(g),
            _ => FontFamilyName::Named(name.clone().into()),
        })
        .collect();
    stack.extend(
        fallback
            .iter()
            .map(|f| FontFamilyName::Named(f.clone().into())),
    );
    FontFamily::List(stack.into())
}

fn font_style(style: &ComputedStyle) -> FontStyle {
    match style.font_style {
        properties::FontStyle::Normal => FontStyle::Normal,
        properties::FontStyle::Italic => FontStyle::Italic,
        properties::FontStyle::Oblique => FontStyle::Oblique(None),
    }
}

fn line_height(style: &ComputedStyle) -> LineHeight {
    match style.line_height {
        properties::LineHeight::Normal => LineHeight::MetricsRelative(1.0),
        properties::LineHeight::Number(n) => LineHeight::FontSizeRelative(n),
        properties::LineHeight::Length(l) => LineHeight::Absolute(l),
    }
}

/// How far content may exceed the available width (in px) and still fit on a line.
const LINE_FIT_TOLERANCE: f32 = 0.01;

fn vertical_align(style: &ComputedStyle) -> VerticalAlign {
    match style.vertical_align {
        properties::VerticalAlign::Keyword(k) => match k {
            "sub" => VerticalAlign::SUB,
            "super" => VerticalAlign::SUPER,
            "text-top" => VerticalAlign::TEXT_TOP,
            "text-bottom" => VerticalAlign::TEXT_BOTTOM,
            "middle" => VerticalAlign::MIDDLE,
            "top" => VerticalAlign::TOP,
            "bottom" => VerticalAlign::BOTTOM,
            _ => VerticalAlign::BASELINE,
        },
        properties::VerticalAlign::Length(lp) => VerticalAlign::new(
            parley::AlignmentBaseline::Baseline,
            parley::BaselineShift::Length(lp.resolve(style.line_height_px())),
        ),
    }
}

/// The language of a node: the nearest `lang` (or `xml:lang`) attribute.
fn language(doc: &Document, node: Option<NodeId>) -> Option<Language> {
    let mut cur = node;
    while let Some(id) = cur {
        let n = doc.node(id);
        if let NodeData::Element(e) = &n.data
            && let Some(lang) = e.attr("lang").or_else(|| {
                e.attrs
                    .iter()
                    .find(|a| {
                        &*a.name.local == "lang"
                            && &*a.name.ns == "http://www.w3.org/XML/1998/namespace"
                    })
                    .map(|a| &*a.value)
            })
        {
            return Language::parse(lang).ok();
        }
        cur = doc.flat_parent(id);
    }
    None
}

/// The space a line may take beside floats, in paragraph coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineBand {
    /// Left edge of the line, from the paragraph's left edge.
    pub x: f32,
    /// Width available to the line.
    pub width: f32,
    /// Top of the line: the position asked for, or lower when the line must go below
    /// floats.
    pub top: f32,
    /// Where the band changes next (the nearest bottom of a float beside it), if it
    /// does.
    pub next: Option<f32>,
}

/// Gives the band of a line from its top and its minimum height (paragraph
/// coordinates).
pub type LineSpaceFn<'a> = dyn FnMut(f32, f32) -> LineBand + 'a;

/// Lays out the inline content of `block` (a block container whose children are
/// inline-level) at `width` pixels. `measure` gives the size of each atomic inline.
pub fn layout_paragraph(
    cx: &mut TextContext,
    doc: &Document,
    tree: &BoxTree,
    block: BoxId,
    width: f32,
    measure: &mut dyn FnMut(BoxId) -> AtomicSize,
) -> Paragraph {
    layout_paragraph_in(cx, doc, tree, block, width, measure, None)
}

/// Like [`layout_paragraph`], but each line asks `space` for its band, so lines get
/// shorter (or move down) beside floats. `width` stays the paragraph's full width.
pub fn layout_paragraph_in(
    cx: &mut TextContext,
    doc: &Document,
    tree: &BoxTree,
    block: BoxId,
    width: f32,
    measure: &mut dyn FnMut(BoxId) -> AtomicSize,
    space: Option<&mut LineSpaceFn>,
) -> Paragraph {
    let collected = collect(tree, block, if width.is_finite() { width } else { 0.0 });
    let block_style = &tree.get(block).style;
    let mut layout = build(cx, doc, tree, block, &collected, measure);

    let wraps = block_style.white_space.wraps();
    // An unbounded width is used to measure content: it is no percentage basis and
    // leaves no room to align in.
    let bounded = width.is_finite();
    layout.set_text_indent(
        block_style
            .text_indent
            .resolve(if bounded { width } else { 0.0 }),
        IndentOptions::default(),
    );
    let alignment = match block_style.text_align {
        _ if !bounded => Alignment::Start,
        TextAlign::Start | TextAlign::MatchParent => Alignment::Start,
        TextAlign::End => Alignment::End,
        TextAlign::Left => Alignment::Left,
        TextAlign::Right => Alignment::Right,
        // (`ThCenter` is resolved by the cascade.)
        TextAlign::Center | TextAlign::ThCenter => Alignment::Center,
        TextAlign::Justify if wraps => Alignment::Justify,
        TextAlign::Justify => Alignment::Start,
    };
    layout.set_alignment(alignment, AlignmentOptions::default());
    // Widths computed from intrinsic sizes can land a rounding error below the
    // content width; that must not wrap the last word.
    match space {
        Some(space) if bounded => {
            break_in_bands(&mut layout, width, block_style.line_height_px(), space);
        }
        _ => layout.break_all_lines(Some(width + LINE_FIT_TOLERANCE)),
    }
    let content_widths = layout.calculate_content_widths();

    let mut paragraph = Paragraph {
        lines: Vec::with_capacity(layout.len()),
        height: layout.height(),
        width: layout.width(),
        min_content_width: content_widths.min,
        max_content_width: content_widths.max,
        ..Paragraph::default()
    };
    for line in layout.lines() {
        let m = line.metrics();
        let mut out = Line {
            top: m.block_min_coord,
            height: m.block_max_coord - m.block_min_coord,
            baseline: m.baseline,
            offset: m.inline_min_coord + m.offset,
            width: m.advance - m.hanging_advance,
            text_range: line.text_range(),
            items: Vec::new(),
            inline_boxes: Vec::new(),
        };
        let mut edges: Vec<(BoxId, bool, f32, f32)> = Vec::new();
        let mut groups: std::collections::HashMap<usize, usize> = Default::default();
        for item in line.items() {
            match item {
                PositionedLayoutItem::GlyphRun(run) => {
                    // Which glyph run of its shaping run this is.
                    let group = groups.entry(run.run().index()).or_insert(0);
                    let glyph_run =
                        glyph_run(&run, *group, &collected.text, &mut paragraph.missing_glyphs);
                    *group += 1;
                    out.items.push(LineItem::Glyphs(glyph_run));
                }
                PositionedLayoutItem::InlineBox(b) if b.id & EDGE != 0 => {
                    let id = BoxId(((b.id & !EDGE) >> 1) as usize);
                    edges.push((id, b.id & 1 == 1, b.x, b.width));
                }
                PositionedLayoutItem::InlineBox(b) => out.items.push(LineItem::Atomic {
                    id: BoxId(b.id as usize),
                    x: b.x,
                    y: b.y,
                    width: b.width,
                    height: b.height,
                }),
            }
        }
        out.inline_boxes = inline_fragments(tree, &collected, &out, &edges, width);
        paragraph.lines.push(out);
    }
    // Text that no glyph run covers had no font at all.
    let mut drawn: std::collections::HashMap<char, usize> = Default::default();
    for line in &paragraph.lines {
        for item in &line.items {
            if let LineItem::Glyphs(run) = item {
                for c in run.text.chars() {
                    *drawn.entry(c).or_default() += 1;
                }
            }
        }
    }
    for c in collected.text.chars() {
        match drawn.get_mut(&c) {
            Some(n) if *n > 0 => *n -= 1,
            _ if is_drawn_char(c) && !cx.unfonted.contains(&c) => cx.unfonted.push(c),
            _ => {}
        }
    }
    // Only the first and last fragments of a box have its start and end edges.
    let mut seen = std::collections::HashSet::new();
    for line in &mut paragraph.lines {
        for f in &mut line.inline_boxes {
            f.first = seen.insert(f.id);
        }
    }
    let mut seen = std::collections::HashSet::new();
    for line in paragraph.lines.iter_mut().rev() {
        for f in &mut line.inline_boxes {
            f.last = seen.insert(f.id);
        }
    }
    // The border box starts after the start margin and ends before the end margin.
    let cb_width = if width.is_finite() { width } else { 0.0 };
    for line in &mut paragraph.lines {
        for f in &mut line.inline_boxes {
            let s = &tree.get(f.id).style;
            let m = |v: &crate::style::values::LengthPercentageAuto| match v {
                crate::style::values::LengthPercentageAuto::Auto => 0.0,
                crate::style::values::LengthPercentageAuto::Value(l) => l.resolve(cb_width),
            };
            if f.first {
                let margin = m(&s.margin_left);
                f.x += margin;
                f.width -= margin;
            }
            if f.last {
                f.width -= m(&s.margin_right);
            }
            f.width = f.width.max(0.0);
        }
    }
    paragraph.text = collected.text;
    paragraph.out_of_flow = collected.out_of_flow;
    if bounded && !collected.leaders.is_empty() {
        fill_leaders(cx, tree, &mut paragraph, width);
    }
    paragraph
}

/// The fragments on `line` of the inline boxes that have edges or a border box to paint;
/// `edges` are the start and end spacers on the line: box, whether it is the end, x and
/// width. `first` and `last` are set later.
fn inline_fragments(
    tree: &BoxTree,
    collected: &Collected,
    line: &Line,
    edges: &[(BoxId, bool, f32, f32)],
    width: f32,
) -> Vec<InlineFragment> {
    let cb_width = if width.is_finite() { width } else { 0.0 };
    let inside = |b: BoxId, ancestor: BoxId| {
        let mut cur = Some(b);
        while let Some(c) = cur {
            if c == ancestor {
                return true;
            }
            cur = tree.get(c).parent;
        }
        false
    };
    let range = &line.text_range;
    let mut out = Vec::new();
    for (id, r) in &collected.inlines {
        let (mut left, mut right) = (f32::INFINITY, f32::NEG_INFINITY);
        let (mut asc, mut desc, mut baseline) = (0.0f32, 0.0f32, None);
        for item in &line.items {
            match item {
                LineItem::Glyphs(run) => {
                    let own = tree.get(run.id).parent == Some(*id);
                    if !inside(run.id, *id) {
                        continue;
                    }
                    for g in &run.glyphs {
                        let at = run.text_range.start + g.cluster.start;
                        if at >= r.start && at < r.end {
                            left = left.min(g.x);
                            right = right.max(g.x + g.advance);
                        }
                    }
                    if own || baseline.is_none() {
                        asc = asc.max(run.ascent);
                        desc = desc.max(run.descent);
                        baseline = Some(run.baseline);
                    }
                }
                LineItem::Atomic {
                    id: a, x, width, ..
                } => {
                    if inside(*a, *id) {
                        left = left.min(*x);
                        right = right.max(x + width);
                    }
                }
            }
        }
        for &(b, _, x, w) in edges {
            if inside(b, *id) {
                left = left.min(x);
                right = right.max(x + w);
            }
        }
        let mut on_line = r.start < range.end && r.end > range.start
            || r.start == r.end && r.start >= range.start && r.start <= range.end;
        // A box that starts with an out-of-flow box right where the line ends (after
        // its last break opportunity) starts on this line, with that box.
        if !left.is_finite()
            && r.start == range.end
            && r.start < r.end
            && collected
                .out_of_flow
                .iter()
                .any(|&(at, c)| at == r.start && inside(c, *id))
        {
            left = line.offset + line.width;
            right = left;
            on_line = true;
        }
        if !left.is_finite() || !on_line && !edges.iter().any(|e| e.0 == *id) {
            continue;
        }
        // (Not the white space that hangs at the end of the line.)
        right = right.min(line.offset + line.width).max(left);
        let s = &tree.get(*id).style;
        let baseline = baseline.unwrap_or(line.baseline);
        if asc == 0.0 && desc == 0.0 {
            asc = s.font_size * 0.8;
            desc = s.font_size * 0.2;
        }
        let b = crate::layout::border_widths(s);
        let p = crate::layout::paddings(s, cb_width);
        out.push(InlineFragment {
            id: *id,
            x: left,
            y: baseline - asc - p.top - b.top,
            width: right - left,
            height: asc + desc + p.top + p.bottom + b.top + b.bottom,
            first: false,
            last: false,
        });
    }
    out
}

/// Makes the leaders of each line fill its free space (CSS GCPM 3, section 6.2): the
/// content after a leader moves to the end of the line, and the leader becomes its pattern
/// repeated, aligned on a grid of the pattern's width so that leaders of consecutive lines
/// line up. Several leaders on a line share the space. Lines are taken as start-aligned and
/// as wide as the paragraph (beside a float, a leader may reach under it).
fn fill_leaders(cx: &mut TextContext, tree: &BoxTree, paragraph: &mut Paragraph, width: f32) {
    let mut patterns: std::collections::HashMap<BoxId, Option<(GlyphRun, f32)>> =
        Default::default();
    for line in &mut paragraph.lines {
        let leaders: Vec<(usize, BoxId, f32)> = line
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| match item {
                LineItem::Atomic { id, x, .. }
                    if matches!(tree.get(*id).kind, BoxKind::Leader(_)) =>
                {
                    Some((i, *id, *x))
                }
                _ => None,
            })
            .collect();
        if leaders.is_empty() {
            continue;
        }
        let free = width - (line.offset + line.width);
        let share = (free / leaders.len() as f32).max(0.0);
        // Everything after a leader moves by the shares of the leaders before it.
        let shift = |x: f32| leaders.iter().filter(|&&(_, _, lx)| lx <= x).count() as f32 * share;
        for item in &mut line.items {
            match item {
                LineItem::Glyphs(run) => {
                    for g in &mut run.glyphs {
                        g.x += shift(g.x);
                    }
                }
                LineItem::Atomic { x, .. } => *x += shift(*x + 0.001),
            }
        }
        line.width += share * leaders.len() as f32;
        for &(index, id, _) in leaders.iter().rev() {
            let LineItem::Atomic { x, .. } = line.items[index] else {
                continue;
            };
            // The leader's own start moved by the leaders before it.
            let start = x - share;
            let template = patterns
                .entry(id)
                .or_insert_with(|| shape_pattern(cx, tree, id))
                .clone();
            let Some((template, unit)) = template else {
                line.items.remove(index);
                continue;
            };
            let mut run = template;
            let pattern_text = run.text.clone();
            let glyphs = std::mem::take(&mut run.glyphs);
            run.text.clear();
            let mut pos = (start / unit).ceil() * unit;
            let mut copies = 0;
            while pos + unit <= start + share + 0.01 {
                for g in &glyphs {
                    let mut g = g.clone();
                    g.x += pos;
                    g.cluster = g.cluster.start + pattern_text.len() * copies
                        ..g.cluster.end + pattern_text.len() * copies;
                    run.glyphs.push(g);
                }
                run.text.push_str(&pattern_text);
                pos += unit;
                copies += 1;
            }
            run.baseline = line.baseline;
            run.text_range = line.text_range.start..line.text_range.start;
            if run.glyphs.is_empty() {
                line.items.remove(index);
            } else {
                line.items[index] = LineItem::Glyphs(run);
            }
        }
    }
}

/// The pattern of leader `id` shaped in its style: one copy of the glyphs (from x = 0)
/// and its advance; `None` when it has no width.
fn shape_pattern(cx: &mut TextContext, tree: &BoxTree, id: BoxId) -> Option<(GlyphRun, f32)> {
    let b = tree.get(id);
    let BoxKind::Leader(pattern) = &b.kind else {
        return None;
    };
    let fallback = cx.fonts.fallback_families().to_vec();
    let TextContext { fonts, layout, .. } = cx;
    let mut builder = layout.ranged_builder(&mut fonts.cx, pattern, 1.0, false);
    for property in text_properties(&b.style, &fallback, false) {
        builder.push_default(property);
    }
    builder.push_default(StyleProperty::Brush(Brush(id.0)));
    builder.push_default(StyleProperty::WhiteSpaceCollapse(
        WhiteSpaceCollapse::Preserve,
    ));
    let mut shaped = builder.build(pattern);
    shaped.break_all_lines(None);
    let line = shaped.lines().next()?;
    let mut missing = Vec::new();
    let mut run = line.items().find_map(|item| match item {
        PositionedLayoutItem::GlyphRun(run) => Some(glyph_run(&run, 0, pattern, &mut missing)),
        PositionedLayoutItem::InlineBox(_) => None,
    })?;
    let unit: f32 = run.glyphs.iter().map(|g| g.advance).sum();
    if unit <= 0.01 || !missing.is_empty() {
        return None;
    }
    let x0 = run.glyphs.first().map_or(0.0, |g| g.x);
    for g in &mut run.glyphs {
        g.x -= x0;
        g.y = 0.0;
    }
    run.id = id;
    run.underline = None;
    run.strikethrough = None;
    Some((run, unit))
}

/// Breaks lines one at a time, each in the band `space` gives for it. A line whose
/// content does not fit its band (a word wider than the room beside a float) is broken
/// again lower, where the band changes.
fn break_in_bands(layout: &mut Layout<Brush>, width: f32, strut: f32, space: &mut LineSpaceFn) {
    let full = width + LINE_FIT_TOLERANCE;
    let mut lines = layout.break_lines();
    lines.state_mut().set_layout_max_advance(full);
    lines.state_mut().set_line_max_advance(full);
    while !lines.is_done() {
        let mut band = space(lines.state().line_y() as f32, strut);
        let mut attempts = 0;
        let more = loop {
            let state = lines.state_mut();
            state.set_line_y(f64::from(band.top.max(state.line_y() as f32)));
            state.set_line_x(band.x);
            state.set_line_max_advance((band.width + LINE_FIT_TOLERANCE).clamp(0.0, full));
            match lines.break_next() {
                None => break false,
                Some(YieldData::LineBreak(data)) => {
                    let used = data.metrics.advance - data.metrics.hanging_advance;
                    let next = band.next.filter(|&n| n > band.top);
                    if used > band.width + LINE_FIT_TOLERANCE
                        && attempts < 64
                        && let Some(next) = next
                        && lines.revert()
                    {
                        attempts += 1;
                        band = space(next, strut);
                        continue;
                    }
                    break true;
                }
                Some(_) => break true,
            }
        };
        if !more {
            break;
        }
    }
    lines.finish();
}

fn build(
    cx: &mut TextContext,
    doc: &Document,
    tree: &BoxTree,
    block: BoxId,
    collected: &Collected,
    measure: &mut dyn FnMut(BoxId) -> AtomicSize,
) -> Layout<Brush> {
    let fallback = cx.fonts.fallback_families().to_vec();
    let block_box = tree.get(block);
    let TextContext { fonts, layout, .. } = cx;
    let mut builder = layout.ranged_builder(&mut fonts.cx, &collected.text, 1.0, false);

    // Defaults from the block container (for the strut and empty ranges).
    // `vertical-align` applies to inline boxes, not to the block container.
    for property in text_properties(&block_box.style, &fallback, false) {
        builder.push_default(property);
    }
    builder.push_default(StyleProperty::Brush(Brush(block.0)));
    // The text was already collapsed by the box tree.
    builder.push_default(StyleProperty::WhiteSpaceCollapse(
        WhiteSpaceCollapse::Preserve,
    ));
    if let Some(lang) = language(doc, block_box.node) {
        builder.push_default(StyleProperty::Locale(Some(lang)));
    }

    for span in &collected.spans {
        let b = tree.get(span.id);
        let range = span.range.clone();
        // Text boxes carry their parent's style: its `vertical-align` only counts when
        // the parent is an inline box.
        let aligned = match b.kind {
            BoxKind::Text(_) => b
                .parent
                .is_some_and(|p| tree.get(p).kind == BoxKind::Inline),
            _ => true,
        };
        for property in text_properties(&b.style, &fallback, aligned) {
            builder.push(property, range.clone());
        }
        builder.push(StyleProperty::Brush(Brush(span.id.0)), range.clone());
        builder.push(
            StyleProperty::Underline(span.decoration.underline),
            range.clone(),
        );
        builder.push(
            StyleProperty::Strikethrough(span.decoration.line_through),
            range.clone(),
        );
        if let Some(lang) = language(doc, b.node) {
            builder.push(StyleProperty::Locale(Some(lang)), range.clone());
        }
    }
    for &(index, id) in &collected.atomics {
        let size = measure(id);
        builder.push_inline_box(InlineBox {
            id: id.0 as u64,
            index,
            width: size.width,
            height: size.height,
            baseline: size.baseline,
            vertical_align: vertical_align(&tree.get(id).style),
        });
    }
    for &(index, id, width, end) in &collected.edges {
        builder.push_inline_box(InlineBox {
            id: EDGE | (id.0 as u64) << 1 | u64::from(end),
            index,
            width,
            height: 0.0,
            baseline: Some(0.0),
            vertical_align: VerticalAlign::BASELINE,
        });
    }
    builder.build(&collected.text)
}

/// The parley properties of a computed style.
fn text_properties(
    style: &ComputedStyle,
    fallback: &[String],
    vertical_align_applies: bool,
) -> Vec<StyleProperty<'static, Brush>> {
    vec![
        StyleProperty::FontFamily(font_stack(style, fallback)),
        StyleProperty::FontSize(style.font_size),
        StyleProperty::FontWeight(FontWeight::new(f32::from(style.font_weight))),
        StyleProperty::FontStyle(font_style(style)),
        StyleProperty::LineHeight(line_height(style)),
        StyleProperty::LetterSpacing(style.letter_spacing),
        StyleProperty::WordSpacing(style.word_spacing),
        StyleProperty::VerticalAlign(if vertical_align_applies {
            vertical_align(style)
        } else {
            VerticalAlign::BASELINE
        }),
        StyleProperty::OverflowWrap(match style.overflow_wrap {
            properties::OverflowWrap::Normal => OverflowWrap::Normal,
            properties::OverflowWrap::Anywhere => OverflowWrap::Anywhere,
            properties::OverflowWrap::BreakWord => OverflowWrap::BreakWord,
        }),
        StyleProperty::TextWrapMode(if style.white_space.wraps() {
            TextWrapMode::Wrap
        } else {
            TextWrapMode::NoWrap
        }),
    ]
}

fn glyph_run(
    run: &parley::GlyphRun<'_, Brush>,
    group: usize,
    text: &str,
    missing: &mut Vec<char>,
) -> GlyphRun {
    let r = run.run();
    let font = r.font();
    let synthesis = r.synthesis();

    // The clusters of this glyph run: the `group`-th sequence of consecutive clusters
    // of the shaping run with the same style.
    let mut groups: Vec<Vec<parley::Cluster<'_, Brush>>> = Vec::new();
    let mut last_style = None;
    for cluster in r.visual_clusters() {
        if last_style != Some(cluster.style_index()) {
            groups.push(Vec::new());
            last_style = Some(cluster.style_index());
        }
        if let Some(g) = groups.last_mut() {
            g.push(cluster);
        }
    }
    let clusters = groups.into_iter().nth(group).unwrap_or_default();
    let start = clusters.iter().map(|c| c.text_range().start).min();
    let end = clusters.iter().map(|c| c.text_range().end).max();
    let text_range = match (start, end) {
        (Some(s), Some(e)) => s..e,
        _ => r.text_range(),
    };
    // One text range per glyph; a cluster without glyphs (a ligature continuation)
    // extends the previous glyph's range.
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for c in &clusters {
        let range = c.text_range();
        let n = c.glyphs().count();
        if n == 0 {
            if let Some(last) = ranges.last_mut() {
                last.start = last.start.min(range.start);
                last.end = last.end.max(range.end);
            }
        } else {
            ranges.extend(std::iter::repeat_n(range, n));
        }
        if c.glyphs().any(|g| g.id == 0) {
            // Report the characters of clusters shaped as `.notdef`.
            missing.extend(
                text.get(c.text_range())
                    .unwrap_or_default()
                    .chars()
                    .filter(|ch| !ch.is_whitespace() && !ch.is_control() && *ch != OBJECT),
            );
        }
    }
    let positioned: Vec<parley::Glyph> = run.positioned_glyphs().collect();
    if ranges.len() != positioned.len() {
        // Unexpected cluster structure: map every glyph to the whole run.
        ranges = vec![text_range.clone(); positioned.len()];
    }
    let glyphs: Vec<Glyph> = positioned
        .into_iter()
        .zip(ranges)
        // The word joiners around the edges of inline boxes are no text.
        .filter(|(_, cluster)| text.get(cluster.clone()) != Some("\u{2060}"))
        .map(|(g, cluster)| Glyph {
            id: g.id,
            x: g.x,
            y: g.y - run.baseline(),
            advance: g.advance,
            cluster: cluster.start.saturating_sub(text_range.start)
                ..cluster.end.saturating_sub(text_range.start),
        })
        .collect();

    let metrics = r.font_metrics();
    let style = run.style();
    // Font metrics measure up from the baseline.
    let decoration = |d: &Option<parley::Decoration<Brush>>, offset: f32, size: f32| {
        d.as_ref()
            .map(|d| (-d.offset.unwrap_or(offset), d.size.unwrap_or(size).max(0.5)))
    };
    GlyphRun {
        id: BoxId(style.brush.0),
        font: font.data.clone(),
        font_index: font.index,
        variations: synthesis
            .variation_settings()
            .map(|(tag, value)| (tag.to_bytes(), value))
            .collect(),
        font_size: r.font_size(),
        synthetic_bold: synthesis.embolden(),
        synthetic_skew: synthesis.skew(),
        baseline: run.baseline(),
        ascent: metrics.ascent,
        descent: metrics.descent,
        glyphs,
        text: text.get(text_range.clone()).unwrap_or_default().to_owned(),
        text_range,
        rtl: r.is_rtl(),
        underline: decoration(
            &style.underline,
            metrics.underline_offset,
            metrics.underline_size,
        ),
        strikethrough: decoration(
            &style.strikethrough,
            metrics.strikethrough_offset,
            metrics.strikethrough_size,
        ),
    }
}
