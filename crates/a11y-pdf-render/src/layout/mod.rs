//! Paginated layout of the box tree: block formatting contexts, line boxes and page
//! fragmentation (CSS 2.1 section 10, CSS Fragmentation 3, CSS Paged Media 3).
//!
//! Layout is pagination-native: content flows straight into page boxes. A block that
//! does not fit is split into one fragment per page (`box-decoration-break: slice`),
//! paragraphs break between lines honoring `orphans` and `widows`, margins next to a
//! break are truncated, and `break-before`/`break-after`/`break-inside` are applied.
//!
//! Tables are laid out by the table algorithm ([`table`]), flex and grid containers with
//! taffy ([`flex`]); both paginate between rows ([`pieces`]).
//!
//! Floats (CSS 2.1 section 9.5) are placed in the flow as monolithic boxes: they go to the
//! next page when they do not fit, and line boxes beside them get shorter. Positioned
//! boxes are handled after the flow ([`positioned`]): relative offsets move fragments,
//! absolutely positioned boxes leave a placeholder at their static position and are laid
//! out against their containing block, and fixed boxes repeat on every page.
//!
//! Named pages (CSS Paged Media 3, section 4.4): a box whose used `page` differs from the
//! current page's name starts a new page, and each page takes the geometry of the `@page`
//! rules that match its name. Page-margin boxes are added after layout ([`margin`]).

mod flex;
mod margin;
mod multicol;
mod page;
mod pieces;
mod positioned;
mod table;

use std::collections::HashMap;
use std::fmt::Write as _;

pub use margin::{MARGIN_BOXES, layout_margin_boxes, targets};
pub use page::{
    FootnoteArea, PageBorder, PageGeometry, page_context, page_geometry, page_geometry_named,
};

use crate::boxes::{BoxId, BoxKind, BoxTree, Replaced, inline_svg_key};
use crate::css::PageRule;
use crate::style::properties::{
    BorderCollapse, BorderStyle, BoxDecorationBreak, BoxSizing, BreakBetween, BreakInside, Clear,
    Display, FlexDirection, FlexWrap, Float, Position,
};
use crate::style::values::{LengthPercentageAuto, MaxSize, Rgba};
use crate::style::{ComputedStyle, StyledDocument};
use crate::text::{
    AtomicSize, Line, LineBand, LineItem, TextContext, layout_paragraph, layout_paragraph_in,
};

/// Gives the natural size of an image by its `src`, in CSS pixels.
pub type ImageSizeFn<'a> = dyn Fn(&str) -> Option<(f32, f32)> + 'a;

/// Inputs to layout besides the document.
#[derive(Default)]
pub struct LayoutOptions<'a> {
    /// Natural image sizes; images without one and without a CSS or attribute size
    /// are laid out empty.
    pub image_size: Option<&'a ImageSizeFn<'a>>,
}

/// A rectangle in CSS pixels, from the top-left corner of the page.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
}

/// What a fragment holds.
#[derive(Debug, Clone)]
pub enum FragmentKind {
    /// (A piece of) a box; its children are fragments of its child boxes.
    Box,
    /// A line box of a block container. Positions inside [`Line`] are relative to the
    /// fragment's rectangle; atomic inlines on the line are the fragment's children.
    Line {
        /// The line, with its top at 0.
        line: Line,
        /// The text on the line.
        text: String,
    },
    /// The static position of an absolutely positioned or fixed box, replaced by the
    /// box's fragments once layout is done (never present in a finished layout).
    Placeholder,
    /// A slice of content taller than a page (CSS Fragmentation 3, section 4.4): its
    /// children are drawn where they would be unbroken, clipped to the rectangle. The
    /// slices after the first are repeated copies.
    Slice,
    /// A column rule of a multi-column container (`column-rule`): a vertical line down
    /// the middle of the rectangle.
    ColumnRule {
        /// Its color.
        color: Rgba,
        /// Its style.
        style: BorderStyle,
    },
}

/// A piece of a box on one page.
#[derive(Debug)]
pub struct Fragment {
    /// The box.
    pub id: BoxId,
    /// The border box (for a line, the line box).
    pub rect: Rect,
    /// What it holds.
    pub kind: FragmentKind,
    /// Child fragments, in order.
    pub children: Vec<Fragment>,
    /// Whether the box continues from the previous page.
    pub continues_before: bool,
    /// Whether the box continues on the next page.
    pub continues_after: bool,
    /// Whether this is a repeated copy (a table header or footer on another page): it
    /// is painted as an artifact, since the original carries the content.
    pub repeated: bool,
}

// Written out rather than derived: a fragment tree is as deep as the boxes, and a
// derived clone recurses on the current stack, which can run out on a deep page.
impl Clone for Fragment {
    fn clone(&self) -> Self {
        crate::with_stack(|| Fragment {
            id: self.id,
            rect: self.rect,
            kind: self.kind.clone(),
            children: self.children.clone(),
            continues_before: self.continues_before,
            continues_after: self.continues_after,
            repeated: self.repeated,
        })
    }
}

impl Fragment {
    fn translate(&mut self, dx: f32, dy: f32) {
        self.rect.x += dx;
        self.rect.y += dy;
        for c in &mut self.children {
            c.translate(dx, dy);
        }
    }
}

/// One page.
#[derive(Debug, Clone)]
pub struct Page {
    /// Size and margins.
    pub geometry: PageGeometry,
    /// Whether the page was inserted blank to honor a `left`/`right` break.
    pub blank: bool,
    /// The page's name (the `page` property of the content that starts it), if any.
    pub name: Option<String>,
    /// The value of the `page` counter on the page (`counter(page)`): its 1-based index
    /// unless `counter-reset`, `counter-increment` or `counter-set` change the numbering.
    pub number: i32,
    /// The fragments on the page (normally one, for the root box).
    pub fragments: Vec<Fragment>,
    /// The border box of the footnote area, when the page has footnotes.
    pub footnote_area: Option<Rect>,
}

/// The laid-out document.
#[derive(Debug, Clone, Default)]
pub struct PagedLayout {
    /// The pages, in order.
    pub pages: Vec<Page>,
    /// Running elements (`position: running(name)`), by the page where they occur in
    /// the flow, in document order.
    pub running: Vec<(usize, BoxId)>,
    /// Footnotes (their boxes) by the page of their call, in document order.
    pub footnote_calls: Vec<(usize, BoxId)>,
    /// The column groups, columns and row groups over each table cell, in that order,
    /// with their rectangles from the table's border box as laid out in one piece:
    /// their backgrounds are painted in the cell (CSS 2.1, section 17.5.1).
    pub cell_layers: HashMap<BoxId, Vec<(BoxId, Rect)>>,
    /// Characters that no font could lay out (none was added, or none matched): they
    /// are not drawn. Set from [`crate::text::TextContext`] by the caller.
    pub unfonted: Vec<char>,
}

/// The trial layouts that balancing columns may make in a document (see
/// `Engine::balance_trials`).
pub(crate) const BALANCE_TRIALS: usize = 2_000;

/// See `Engine::box_layouts`: some seconds of layout. A document lays out each of its
/// boxes a few times (more inside tables, flex and grid containers): a 460-page report
/// with tables and flex rows takes about 47,000.
pub(crate) const BOX_LAYOUTS: usize = 1_000_000;

/// Lays out a styled document and its box tree into pages.
pub fn layout_document(
    doc: &StyledDocument,
    tree: &BoxTree,
    text: &mut TextContext,
    options: &LayoutOptions,
) -> PagedLayout {
    crate::with_phase_stack(|| {
        let mut layout = layout_document_in(doc, tree, text, options);
        for page in &mut layout.pages {
            for f in &mut page.fragments {
                center_controls(doc, tree, f);
            }
        }
        layout
    })
}

/// Centers the content of the form controls in a fragment (see [`center_control`]).
fn center_controls(doc: &StyledDocument, tree: &BoxTree, f: &mut Fragment) {
    crate::with_stack(|| {
        center_control(doc, tree, f);
        for c in &mut f.children {
            center_controls(doc, tree, c);
        }
    });
}

/// Centers the content of a text field, menu or button that is taller than it, as browsers
/// do. Doing it again changes nothing.
fn center_control(doc: &StyledDocument, tree: &BoxTree, f: &mut Fragment) {
    let b = tree.get(f.id);
    let is_control = matches!(b.kind, BoxKind::Block | BoxKind::InlineBlock)
        && b.pseudo.is_none()
        && b.node
            .and_then(|n| doc.document.element(n))
            .is_some_and(crate::forms::centers_content);
    if !is_control || f.continues_before || f.continues_after {
        return;
    }
    let mut extent: Option<(f32, f32)> = None;
    for c in &f.children {
        if matches!(c.kind, FragmentKind::Box | FragmentKind::Line { .. }) {
            let (top, bottom) = (c.rect.y, c.rect.y + c.rect.height);
            let (t, b) = extent.unwrap_or((top, bottom));
            extent = Some((t.min(top), b.max(bottom)));
        }
    }
    let border = border_widths(&b.style);
    let padding = paddings(&b.style, f.rect.width);
    let top = f.rect.y + border.top + padding.top;
    let bottom = f.rect.y + f.rect.height - border.bottom - padding.bottom;
    if let Some((first, last)) = extent
        && bottom - top > last - first
    {
        let dy = (top + bottom - first - last) / 2.0;
        for c in &mut f.children {
            c.translate(0.0, dy);
        }
    }
}

fn layout_document_in(
    doc: &StyledDocument,
    tree: &BoxTree,
    text: &mut TextContext,
    options: &LayoutOptions,
) -> PagedLayout {
    let mut engine = Engine {
        doc,
        tree,
        text,
        options,
        page_rules: &doc.page_rules,
        forced_width: HashMap::new(),
        intrinsic: HashMap::new(),
        balance_trials: BALANCE_TRIALS,
        box_layouts: BOX_LAYOUTS,
        spent_cells: HashMap::new(),
        forced_basis: HashMap::new(),
        positioned_basis: HashMap::new(),
        stashed_regions: HashMap::new(),
        cell_content: HashMap::new(),
        flex_static: HashMap::new(),
        grid_areas: HashMap::new(),
        cell_layers: HashMap::new(),
        slices: HashMap::new(),
        pending_marker: None,
        slice_used: HashMap::new(),
        slice_consumed: HashMap::new(),
        icb_height: 0.0,
    };
    // The first page takes the start page name of the root (section 4.4).
    let name = tree.root.and_then(|r| start_page_name(tree, r));
    let root_style = tree.root.map(|r| (*tree.get(r).style).clone());
    let geometry = page_context(
        &doc.page_rules,
        0,
        false,
        name.as_deref(),
        root_style.as_ref(),
    )
    .0;
    engine.icb_height = geometry.content_height();
    let mut flow = Flow::new(geometry.clone(), true);
    flow.tree = Some(tree);
    flow.root_style = root_style;
    flow.name = name.clone();
    flow.next_name = name;
    if let Some(root) = tree.root {
        let x = geometry.area_left();
        engine.layout_block(&mut flow, root, x, geometry.content_width(), true, None);
    }
    // Notes still waiting get pages of their own.
    let mut guard = 0;
    while (!flow.deferred.is_empty() || !flow.float_rests.is_empty()) && guard < 1000 {
        guard += 1;
        flow.page_break(&doc.page_rules);
    }
    let footnote_calls = std::mem::take(&mut flow.footnote_calls);
    let mut regions = std::mem::take(&mut flow.regions);
    let mut pages = flow.finish();
    // The flow is laid out at the first page's left margin: content on a page whose left
    // margin differs (mirrored `:left` / `:right` margins) moves to it. Positioned boxes
    // are placed afterwards, from the moved content.
    let x0 = geometry.area_left();
    for page in &mut pages {
        let dx = page.geometry.area_left() - x0;
        if dx != 0.0 {
            for f in &mut page.fragments {
                f.translate(dx, 0.0);
            }
            if let Some(area) = &mut page.footnote_area {
                area.x += dx;
            }
        }
    }
    for region in &mut regions {
        if let Some(page) = pages.get(region.page) {
            region.rect.x += page.geometry.area_left() - x0;
        }
    }
    let mut layout = PagedLayout {
        pages,
        running: Vec::new(),
        footnote_calls,
        cell_layers: std::mem::take(&mut engine.cell_layers),
        unfonted: engine.text.unfonted.clone(),
    };
    // The columns of containers laid out apart, where the containers are now.
    let stashed = std::mem::take(&mut engine.stashed_regions);
    let mut stashed: Vec<_> = stashed.into_iter().collect();
    stashed.sort_by_key(|(c, _)| *c);
    for (container, (at, list)) in stashed {
        if regions.iter().any(|g| g.container == container) {
            continue;
        }
        let Some((page, rect)) = positioned::find_fragment(&layout, container) else {
            continue;
        };
        let (dx, dy) = (rect.x - at.x, rect.y - at.y);
        regions.extend(list.into_iter().map(|mut g| {
            g.page = page;
            g.rect.x += dx;
            g.rect.y += dy;
            g
        }));
    }
    engine.place_positioned(&mut layout, &regions);
    number_pages(doc, tree, &mut layout);
    layout
}

/// Sets the `page` counter of every page: see [`page::page_numbers`].
fn number_pages(doc: &StyledDocument, tree: &BoxTree, layout: &mut PagedLayout) {
    // `counter-reset: page N` or `counter-set: page N` on an element: the page where it
    // starts shows N (the last such element on a page wins).
    let page_of = box_pages(layout);
    let mut starts: Vec<(BoxId, usize)> = page_of
        .iter()
        .filter(|(id, _)| {
            let b = tree.get(**id);
            b.node.is_some() && b.pseudo.is_none() && !b.anonymous
        })
        .map(|(id, page)| (*id, *page))
        .collect();
    starts.sort();
    let mut values = HashMap::new();
    let mut seen = std::collections::HashSet::new();
    for (id, page) in starts {
        let b = tree.get(id);
        // Only the element's first box counts (an element may have several).
        if !seen.insert(b.node) {
            continue;
        }
        let named = |list: &[(String, i32)]| {
            list.iter()
                .rev()
                .find(|(n, _)| n == "page")
                .map(|&(_, v)| v)
        };
        if let Some(v) = named(&b.style.counter_set).or_else(|| named(&b.style.counter_reset)) {
            values.insert(page, v);
        }
    }
    let pages: Vec<(Option<String>, bool)> = layout
        .pages
        .iter()
        .map(|p| (p.name.clone(), p.blank))
        .collect();
    for (page, number) in
        layout
            .pages
            .iter_mut()
            .zip(page::page_numbers(&doc.page_rules, &pages, &values))
    {
        page.number = number;
    }
}

/// The page of the first fragment of each box (running elements: where they occur).
pub(crate) fn box_pages(layout: &PagedLayout) -> HashMap<BoxId, usize> {
    fn walk(f: &Fragment, page: usize, out: &mut HashMap<BoxId, usize>) {
        if f.repeated {
            return;
        }
        out.entry(f.id).or_insert(page);
        for c in &f.children {
            walk(c, page, out);
        }
    }
    let mut out = HashMap::new();
    for (i, page) in layout.pages.iter().enumerate() {
        for f in &page.fragments {
            walk(f, i, &mut out);
        }
    }
    for &(page, id) in &layout.running {
        out.entry(id).or_insert(page);
    }
    out
}

/// The start page name of a box: its `page` value, or else that of its first in-flow
/// child (CSS Paged Media 3, section 4.4).
fn start_page_name(tree: &BoxTree, id: BoxId) -> Option<String> {
    let mut id = id;
    loop {
        let b = tree.get(id);
        if let Some(name) = &b.style.page {
            return Some(name.clone());
        }
        id = *b
            .children
            .iter()
            .find(|&&c| tree.get(c).is_in_flow_block_level())?;
    }
}

/// Whether a block-level box establishes a block formatting context (and so does not
/// overlap floats).
fn is_bfc_root(b: &crate::boxes::LayoutBox) -> bool {
    matches!(
        b.kind,
        BoxKind::Table | BoxKind::Flex | BoxKind::Grid | BoxKind::TableCell
    ) || b.style.display == Display::FlowRoot
        || multicol::is_multicol(&b.style)
        || b.style.overflow_x.scrolls()
        || b.style.contain.layout
        || b.style.contain.paint
}

/// The used page name of a box: its `page` value, or its parent's (`auto`).
fn used_page_name(tree: &BoxTree, id: BoxId) -> Option<String> {
    let mut id = Some(id);
    while let Some(b) = id.map(|i| tree.get(i)) {
        if let Some(name) = &b.style.page {
            return Some(name.clone());
        }
        id = b.parent;
    }
    None
}

/// The start page value of a box (CSS Paged Media 3, section 4.4.1): that of its first
/// in-flow child, or its used page value when it has none. Names propagate up from
/// descendants, so a box whose first descendant goes on page `a` starts on page `a`.
/// Only block containers propagate: flex, grid and table items keep their names inside.
fn start_page_value(tree: &BoxTree, id: BoxId) -> Option<String> {
    let mut id = id;
    while let Some(&c) = (!matches!(
        tree.get(id).kind,
        BoxKind::Table | BoxKind::Flex | BoxKind::Grid
    ))
    .then_some(())
    .and_then(|()| {
        tree.get(id)
            .children
            .iter()
            .find(|&&c| tree.get(c).is_in_flow_block_level())
    }) {
        id = c;
    }
    used_page_name(tree, id)
}

/// Collapsing margins: the largest positive and the most negative.
#[derive(Debug, Clone, Copy, Default)]
struct Margin {
    positive: f32,
    negative: f32,
}

impl Margin {
    fn add(&mut self, m: f32) {
        if m > 0.0 {
            self.positive = self.positive.max(m);
        } else {
            self.negative = self.negative.min(m);
        }
    }

    fn collapsed(&self) -> f32 {
        self.positive + self.negative
    }
}

/// A float placed in a block formatting context, by its margin box.
#[derive(Debug, Clone, Copy)]
struct PlacedFloat {
    left: bool,
    x0: f32,
    x1: f32,
    top: f32,
    bottom: f32,
    /// The block formatting context it belongs to.
    bfc: u32,
}

/// The parts of a float below a break, waiting for the next fragmentainers: the
/// fragments of each (from 0), its side and horizontal extent, its block formatting
/// context, and the depth of the open box it belongs to.
struct FloatRest {
    parts: std::collections::VecDeque<Vec<Fragment>>,
    /// Whether a part taller than the room where it continues breaks there.
    split: bool,
    /// Whether it is a float, which content wraps around; otherwise overflow, which
    /// takes no room.
    exclusion: bool,
    /// Whether the whole float moved to the next fragmentainer: the floats after it
    /// follow it there.
    pushed: bool,
    left: bool,
    x0: f32,
    x1: f32,
    bfc: u32,
    depth: usize,
}

/// A box being laid out.
struct Open {
    id: BoxId,
    x: f32,
    width: f32,
    /// Top of the fragment on the current page; `None` until in-flow content or an
    /// edge fixes it (its top margin may still collapse with its first child's).
    start: Option<f32>,
    /// Content-box height placed on previous pages.
    consumed: f32,
    continues_before: bool,
    children: Vec<Fragment>,
    /// How the box's width follows the page area, for a block box whose width is
    /// resolved again on a page with another width; `None` keeps its width.
    resize: Option<Resize>,
    /// With `box-decoration-break: clone`, its top and bottom edges (border and
    /// padding), repeated on every fragment.
    clone: Option<(f32, f32)>,
    /// How many times the box broke.
    breaks: u32,
    /// With a fixed height, its content-box height: content past it overflows, and
    /// the box's fragments end there.
    cap: Option<f32>,
    /// Its top border and padding on its first fragment.
    top_edge: f32,
    /// Whether the room kept for its cloned bottom edge was given back: a box of fixed
    /// height that ends in this fragmentainer, which content overflowing it may fill.
    released: bool,
    /// With `box-decoration-break: clone` and a fixed height, its content-box height.
    clone_cap: Option<f32>,
}

/// A footnote of a line: the text offset of its call, its fragments and its height.
type LineNote = (usize, (Vec<Fragment>, f32));

/// The containing block a block box was resolved against, and its content box (x
/// relative to the first page's page area).
#[derive(Debug, Clone, Copy)]
struct Resize {
    cb_x: f32,
    cb_width: f32,
    shrink: bool,
    content_x: f32,
    content_width: f32,
}

/// The most pages (or columns) a flow breaks into: past it, content that would need
/// more (boxes millions of pixels tall) stays on the last one.
const MAX_FRAGMENTAINERS: usize = 5000;

/// The fragmentainer state: pages being filled.
struct Flow<'t> {
    /// The box tree, for splitting the floats that continue in a fragmentainer.
    tree: Option<&'t BoxTree>,
    fragmentable: bool,
    pages: Vec<Page>,
    geometry: PageGeometry,
    blank: bool,
    /// The name of the current page.
    name: Option<String>,
    /// The page name of the content being laid out: the name of the next page.
    next_name: Option<String>,
    /// Bottom of the page area (infinite when not fragmentable).
    limit: f32,
    /// Space kept at the bottom of the page for the bottom edges of open boxes with
    /// `box-decoration-break: clone` (already taken from `limit`).
    reserved: f32,
    /// Current block position, from the page top.
    y: f32,
    margin: Margin,
    stack: Vec<Open>,
    roots: Vec<Fragment>,
    /// Whether in-flow content was placed on this page.
    placed: bool,
    /// A forced break waiting for the next content.
    pending_break: Option<BreakBetween>,
    /// In an unfragmented trial of a box laid out in one piece across fragmentainers:
    /// where the first fragmentainer ends, the height of the next ones, and whether
    /// they are columns. Forced breaks move the content to the next of them.
    trial_breaks: Option<(f32, f32, bool)>,
    /// Floats on the current page.
    floats: Vec<PlacedFloat>,
    /// The parts of floats that continue on the next page (or column).
    float_rests: Vec<FloatRest>,
    /// The current block formatting context.
    bfc: u32,
    /// The last block formatting context number handed out.
    bfcs: u32,
    /// The footnotes of the current page, in order: their fragments (with the top of
    /// the note at 0) and their height.
    footnotes: Vec<(Vec<Fragment>, f32)>,
    /// Left edge and width of the footnote area.
    footnote_x: f32,
    /// Footnotes waiting for the next page (the footnote area was full).
    deferred: Vec<(Vec<Fragment>, f32)>,
    /// The footnote area placed on the current page.
    footnote_area: Option<Rect>,
    /// Footnotes by the page of their call.
    footnote_calls: Vec<(usize, BoxId)>,
    /// The root element's style, which the page context inherits.
    root_style: Option<ComputedStyle>,
    /// The page area width the open boxes are resolved against.
    resolved_width: f32,
    /// For the flow of a multi-column container: its columns are its pages.
    columns: Option<multicol::Columns>,
    /// Breaks that had to violate `orphans` or `widows` because nothing else fit.
    violations: u32,
    /// The column boxes of the multi-column containers in the flow.
    regions: Vec<multicol::Region>,
}

impl Flow<'_> {
    /// The page area height of the page after the current one.
    fn next_page_height(&self, page_rules: &[PageRule]) -> f32 {
        if let Some(c) = &self.columns {
            return c.rest;
        }
        page_context(
            page_rules,
            self.pages.len() + 1,
            false,
            self.next_name.as_deref(),
            self.root_style.as_ref(),
        )
        .0
        .content_height()
    }

    /// The page area width of the page after the current one.
    fn next_page_width(&self, page_rules: &[PageRule]) -> f32 {
        if let Some(c) = &self.columns {
            return c.width;
        }
        page_context(
            page_rules,
            self.pages.len() + 1,
            false,
            self.next_name.as_deref(),
            self.root_style.as_ref(),
        )
        .0
        .content_width()
    }

    /// The geometry of page `index` with the current page name.
    fn page_geometry(&self, page_rules: &[PageRule], index: usize, blank: bool) -> PageGeometry {
        if let Some(c) = &self.columns {
            return c.geometry(index);
        }
        page_context(
            page_rules,
            index,
            blank,
            self.name.as_deref(),
            self.root_style.as_ref(),
        )
        .0
    }

    fn new(geometry: PageGeometry, fragmentable: bool) -> Self {
        let limit = if fragmentable {
            geometry.area_top() + geometry.content_height()
        } else {
            f32::INFINITY
        };
        let y = geometry.area_top();
        let footnote_x = geometry.area_left();
        let resolved_width = geometry.content_width();
        Flow {
            tree: None,
            fragmentable,
            pages: Vec::new(),
            geometry,
            blank: false,
            name: None,
            next_name: None,
            limit,
            reserved: 0.0,
            y,
            margin: Margin::default(),
            stack: Vec::new(),
            roots: Vec::new(),
            placed: false,
            pending_break: None,
            trial_breaks: None,
            floats: Vec::new(),
            float_rests: Vec::new(),
            bfc: 0,
            bfcs: 0,
            footnotes: Vec::new(),
            footnote_x,
            deferred: Vec::new(),
            footnote_area: None,
            footnote_calls: Vec::new(),
            root_style: None,
            resolved_width,
            columns: None,
            violations: 0,
            regions: Vec::new(),
        }
    }

    /// Bottom of the page area.
    fn area_bottom(&self) -> f32 {
        self.geometry.area_top() + self.geometry.content_height()
    }

    /// Height of the footnote area of the current page, with its top margin (none
    /// without notes).
    fn footnote_height(&self) -> f32 {
        if self.footnotes.is_empty() {
            return 0.0;
        }
        self.geometry.footnote.head() + self.footnotes.iter().map(|(_, h)| h).sum::<f32>()
    }

    /// How much the footnote area grows with notes of `heights` added to those of the
    /// page and to `pending` (the notes of lines being fitted), up to its `max-height`.
    fn footnote_cost(&self, pending: f32, heights: f32) -> f32 {
        if heights <= 0.0 {
            return 0.0;
        }
        let area = &self.geometry.footnote;
        let notes: f32 = self.footnotes.iter().map(|(_, h)| h).sum::<f32>() + pending;
        let size = |notes: f32| {
            if notes <= 0.0 {
                return 0.0;
            }
            let h = area.head() + notes;
            match area.max_height {
                Some(max) => h.min(area.margin_top + max),
                None => h,
            }
        };
        (size(notes + heights) - size(notes)).max(0.0)
    }

    /// Adds a footnote to the current page: the page area left to the flow shrinks. A
    /// note that would take the footnote area past its `max-height` waits for the next
    /// page (CSS GCPM 3, section 2.4), unless the area is empty; later notes wait too, so
    /// notes keep their order.
    fn add_footnote(&mut self, fragments: Vec<Fragment>, height: f32) {
        if let Some(f) = fragments.first() {
            self.footnote_calls.push((self.pages.len(), f.id));
        }
        self.place_note(fragments, height);
    }

    /// Puts a footnote in the current page's footnote area, or among those waiting.
    fn place_note(&mut self, fragments: Vec<Fragment>, height: f32) {
        let before = self.footnote_height();
        let area = self.geometry.footnote;
        let full = area.max_height.is_some_and(|max| {
            !self.footnotes.is_empty()
                && before.max(area.head()) + height - area.margin_top > max + 0.01
        });
        if !self.deferred.is_empty() || full {
            self.deferred.push((fragments, height));
            return;
        }
        self.footnotes.push((fragments, height));
        self.limit -= self.footnote_height() - before;
    }

    /// Places the footnotes of the current page at the bottom of its page area (CSS
    /// GCPM 3, section 2.3), one below the other, in the footnote area.
    fn place_footnotes(&mut self) {
        let height = self.footnote_height();
        if height <= 0.0 {
            return;
        }
        let area = self.geometry.footnote;
        let top = self.area_bottom() - height + area.margin_top;
        self.footnote_area = Some(Rect {
            x: self.footnote_x,
            y: top,
            width: self.geometry.content_width(),
            height: height - area.margin_top,
        });
        let mut y = top + area.border_top.width + area.padding_top;
        for (fragments, h) in std::mem::take(&mut self.footnotes) {
            for mut f in fragments {
                f.translate(self.footnote_x, y);
                self.roots.push(f);
            }
            y += h;
        }
    }

    /// Moves the notes waiting for a page to the current one.
    fn take_deferred(&mut self) {
        let deferred = std::mem::take(&mut self.deferred);
        for (fragments, h) in deferred {
            self.place_note(fragments, h);
        }
    }

    /// Starts a block formatting context; returns the enclosing one.
    fn enter_bfc(&mut self) -> u32 {
        let outer = self.bfc;
        self.bfcs += 1;
        self.bfc = self.bfcs;
        outer
    }

    /// Ends the current block formatting context and its floats.
    fn exit_bfc(&mut self, outer: u32) {
        let inner = self.bfc;
        self.floats.retain(|f| f.bfc != inner);
        self.bfc = outer;
    }

    /// The floats of the current block formatting context.
    fn active_floats(&self) -> impl Iterator<Item = &PlacedFloat> {
        self.floats.iter().filter(move |f| f.bfc == self.bfc)
    }

    /// The free space between `x0` and `x1` beside the floats that overlap the band
    /// from `top` to `top + height`: its left and right edges, and the nearest bottom
    /// of those floats (where the space changes).
    fn band(&self, top: f32, height: f32, x0: f32, x1: f32) -> (f32, f32, Option<f32>) {
        let (mut left, mut right, mut next) = (x0, x1, None::<f32>);
        let bottom = top + height.max(0.01);
        for f in self.active_floats() {
            if f.top >= bottom || f.bottom <= top {
                continue;
            }
            if f.left {
                left = left.max(f.x1);
            } else {
                right = right.min(f.x0);
            }
            next = Some(next.map_or(f.bottom, |n| n.min(f.bottom)));
        }
        (left, right.max(left), next)
    }

    /// Whether floats of the current block formatting context reach below `y`.
    fn floats_below(&self, y: f32) -> bool {
        self.active_floats().any(|f| f.bottom > y)
    }

    /// The bottom of the floats `clear` applies to, if any.
    fn clearance(&self, clear: Clear) -> Option<f32> {
        self.active_floats()
            .filter(|f| match clear {
                Clear::None => false,
                Clear::Left => f.left,
                Clear::Right => !f.left,
                Clear::Both => true,
            })
            .map(|f| f.bottom)
            .reduce(f32::max)
    }

    /// The left edge and width left to a block formatting context root (a table, a
    /// flex container) beside the floats at the next block position, below the floats
    /// it clears.
    fn beside_floats(&self, x: f32, width: f32, clear: Clear) -> (f32, f32) {
        let mut y = self.y + self.margin.collapsed();
        if let Some(c) = self.clearance(clear) {
            y = y.max(c);
        }
        if !self.floats_below(y) {
            return (x, width);
        }
        let (left, right, _) = self.band(y, 1.0, x, x + width);
        (left, right - left)
    }

    /// Records the static position of an absolutely positioned box.
    fn push_placeholder(&mut self, id: BoxId, x: f32, y: f32) {
        self.push_fragment(Fragment {
            id,
            rect: Rect {
                x,
                y,
                width: 0.0,
                height: 0.0,
            },
            kind: FragmentKind::Placeholder,
            children: Vec::new(),
            continues_before: false,
            continues_after: false,
            repeated: false,
        });
    }

    /// A flow for monolithic content (inline blocks, measuring), with its origin at 0.
    fn unfragmented() -> Self {
        let geometry = PageGeometry {
            margin_top: 0.0,
            margin_left: 0.0,
            ..PageGeometry::default()
        };
        Flow::new(geometry, false)
    }

    /// Adds the pending margin to the position and fixes the top of open boxes.
    fn resolve_margin(&mut self) {
        self.y += self.margin.collapsed();
        self.margin = Margin::default();
        let y = self.y;
        for open in self.stack.iter_mut().rev() {
            if open.start.is_some() {
                break;
            }
            open.start = Some(y);
        }
    }

    /// Breaks the page when the pending margin alone reaches past the page area (the
    /// margin is then truncated).
    fn break_if_margin_overflows(&mut self, page_rules: &[PageRule]) {
        if self.fragmentable && self.placed && self.y + self.margin.collapsed() >= self.limit {
            self.page_break(page_rules);
        }
    }

    fn remaining(&self) -> f32 {
        self.limit - self.y
    }

    /// The height of the next, taller, row of columns when this column (not the first)
    /// of a nested multicol is cut short by the outer fragmentainer: content that does
    /// not fit here can move on to it.
    fn taller_row(&self) -> Option<f32> {
        self.columns
            .as_ref()
            .filter(|c| c.inset && !self.pages.is_empty() && self.pages.len() < c.count)
            .map(|c| c.rest)
            .filter(|&rest| self.geometry.content_height() < rest - 0.01)
    }

    /// Ends the page: closes every open box (continuing after) and reopens them on a
    /// new page.
    fn page_break(&mut self, page_rules: &[PageRule]) {
        // A box that breaks extends to the end of the fragmentainer (CSS Fragmentation
        // 3, section 5.4).
        let y = if self.limit.is_finite() {
            self.y.max(self.limit)
        } else {
            self.y
        };
        let mut y = y;
        let old_y = self.y;
        // A box of which only its top border and padding were placed, below the top of
        // the page, starts on the next page with them: a break between its top edge
        // and its first content is not a valid one.
        let area_top = self.geometry.area_top();
        let mut moved_edge = None;
        if self.fragmentable
            && let Some(open) = self.stack.last_mut()
            && let Some(start) = open.start
            && open
                .children
                .iter()
                .all(|c| c.rect.height <= 0.01 && c.children.is_empty())
            && !open.continues_before
            && open.clone.is_none()
            && start > area_top + 0.01
            && old_y <= start + open.top_edge + 0.01
        {
            open.start = None;
            moved_edge = Some(open.top_edge);
        }
        let mut closed: Option<Fragment> = None;
        for open in self.stack.iter_mut().rev() {
            // A box with nothing placed yet starts on the next page.
            let Some(start) = open.start else {
                continue;
            };
            let mut children = std::mem::take(&mut open.children);
            children.extend(closed.take());
            // Monolithic content at the start of the box's fragment that overflows the
            // fragmentainer (it could not move on) extends the fragment to its end.
            let head = start
                + if open.continues_before {
                    open.clone.map_or(0.0, |c| c.0)
                } else {
                    open.top_edge
                }
                + 0.01;
            y = children
                .iter()
                .filter(|c| {
                    matches!(c.kind, FragmentKind::Box) && !c.continues_after && c.rect.y <= head
                })
                .map(|c| c.rect.y + c.rect.height)
                .fold(y, f32::max);
            // A cloned box ends with its bottom edge, below its content.
            let (clone_top, clone_bottom) = open.clone.unwrap_or_default();
            let end = y + clone_bottom;
            // A box of fixed height ends there, even if its content goes on.
            let content_top = start
                + if open.continues_before {
                    clone_top
                } else {
                    open.top_edge
                };
            let placed = match open.cap {
                Some(cap) => {
                    let used = if open.breaks > 0 {
                        (open.consumed - open.top_edge).max(0.0)
                    } else {
                        0.0
                    };
                    (y - content_top).min((cap - used).max(0.0))
                }
                // (A cloned box of fixed height ends with its content box.)
                None => match open.clone_cap {
                    Some(c) => (y - start - clone_top).min((c - open.consumed).max(0.0)),
                    None => y - start - clone_top,
                },
            };
            let bottom = match (open.cap, open.clone_cap) {
                (Some(_), _) => content_top + placed.max(0.0),
                (None, Some(_)) => start + clone_top + placed.max(0.0) + clone_bottom,
                (None, None) => end,
            };
            closed = Some(Fragment {
                id: open.id,
                rect: Rect {
                    x: open.x,
                    y: start,
                    width: open.width,
                    height: (bottom - start).max(0.0),
                },
                kind: FragmentKind::Box,
                children,
                continues_before: open.continues_before,
                continues_after: true,
                repeated: false,
            });
            // (Only a cloned box knows its top edge on the first page.)
            // (Counted from the top of the fragment, as the box's end expects.)
            open.consumed += match open.cap {
                Some(_) => placed.max(0.0) + (content_top - start - clone_top),
                None => placed.max(0.0),
            };
            open.breaks += 1;
            y = end;
        }
        self.roots.extend(closed);
        self.place_footnotes();
        let index = self.pages.len();
        self.pages.push(Page {
            geometry: self.geometry.clone(),
            blank: self.blank,
            name: self.name.clone(),
            number: 0,
            fragments: std::mem::take(&mut self.roots),
            footnote_area: self.footnote_area.take(),
        });

        self.name = self.next_name.clone();
        self.geometry = self.page_geometry(page_rules, index + 1, false);
        self.blank = false;
        self.limit = if self.pages.len() < MAX_FRAGMENTAINERS {
            self.geometry.area_top() + self.geometry.content_height() - self.reserved
        } else {
            // Enough pages: the rest of the content goes on this one.
            f32::INFINITY
        };
        self.y = self.geometry.area_top();
        self.margin = Margin::default();
        self.placed = false;
        // Floats are monolithic: they stay on the page they were placed on.
        self.floats.clear();
        self.take_deferred();
        for open in &mut self.stack {
            if open.start.is_none() {
                // What a box with nothing placed yet holds (placeholders of absolutely
                // positioned boxes) moves with it to the new page.
                for c in &mut open.children {
                    if matches!(c.kind, FragmentKind::Placeholder) {
                        c.translate(0.0, self.y - old_y);
                    }
                }
            }
            if open.start.is_some() {
                open.start = Some(self.y);
                open.continues_before = true;
                // A cloned box starts with its top edge again (unless its content box
                // ended: only content overflowing it goes on).
                let ended = open.clone_cap.is_some_and(|c| open.consumed >= c - 0.01);
                if let Some((top, _)) = open.clone
                    && !ended
                {
                    self.y += top;
                }
            }
        }
        if let Some(edge) = moved_edge
            && let Some(open) = self.stack.last_mut()
        {
            open.start = Some(self.y);
            self.y += edge;
            self.placed = true;
        }
        self.release_fitting();
        // Floats split at the break continue at the top of the new fragmentainer.
        // (Those placed here: the depth of their container, their sides and bottom.)
        let mut placed_rests: Vec<(usize, f32, f32, f32)> = Vec::new();
        for mut rest in std::mem::take(&mut self.float_rests) {
            let Some(mut part) = rest.parts.pop_front() else {
                continue;
            };
            // A float pushed whole goes below the floats already placed beside it.
            let top = if rest.pushed {
                self.floats
                    .iter()
                    .filter(|f| f.bfc == rest.bfc && f.x0 < rest.x1 - 0.01 && f.x1 > rest.x0 + 0.01)
                    .map(|f| f.bottom)
                    .fold(self.y, f32::max)
            } else {
                self.y
            };
            // A part that does not fit breaks: its rest goes on in the next one.
            let room = self.limit - top;
            // (One that avoids breaks inside breaks all the same when it is taller than
            // a whole fragmentainer.)
            let too_tall = pieces::bottom_of(&part) > self.geometry.content_height() + 0.01;
            if (rest.split || too_tall)
                && let Some(tree) = self.tree
                && self.fragmentable
                && room > 0.0
                && room.is_finite()
                && pieces::bottom_of(&part) > room + 0.01
            {
                let sp = pieces::Splitter {
                    lanes: false,
                    tree,
                    page: room,
                    full: self.geometry.content_height(),
                    strict: true,
                    slice_tall: self.columns.is_none(),
                    at_top: true,
                };
                let (a, b) = sp.split(part, room);
                if !b.is_empty() {
                    let mut b = b;
                    for f in &mut b {
                        f.translate(0.0, -room);
                    }
                    rest.parts.push_front(b);
                }
                part = a;
            }
            for f in &mut part {
                f.translate(0.0, top);
            }
            let bottom = pieces::bottom_of(&part).max(top);
            if rest.exclusion {
                placed_rests.push((rest.depth, rest.x0, rest.x1, bottom));
            }
            if rest.exclusion {
                self.floats.push(PlacedFloat {
                    left: rest.left,
                    x0: rest.x0,
                    x1: rest.x1,
                    top,
                    bottom,
                    bfc: rest.bfc,
                });
                self.placed = true;
            }
            match rest
                .depth
                .checked_sub(1)
                .and_then(|d| self.stack.get_mut(d))
            {
                Some(open) => open.children.extend(part),
                None => self.roots.extend(part),
            }
            if !rest.parts.is_empty() {
                rest.pushed = false;
                self.float_rests.push(rest);
            }
        }
        // A block formatting context root that continues here does not overlap the
        // floats of the context it is in: it goes on below them (and past this
        // fragmentainer when they fill it).
        if !placed_rests.is_empty()
            && let Some(tree) = self.tree
        {
            let below = self.stack.iter().enumerate().find_map(|(j, open)| {
                open.start?;
                if !is_bfc_root(tree.get(open.id)) {
                    return None;
                }
                placed_rests
                    .iter()
                    .filter(|&&(depth, x0, x1, _)| {
                        j >= depth && x0 < open.x + open.width - 0.01 && x1 > open.x + 0.01
                    })
                    .map(|r| r.3)
                    .reduce(f32::max)
                    .map(|b| (j, b))
            });
            if let Some((j, bottom)) = below
                && bottom > self.y
            {
                self.y = bottom;
                for open in &mut self.stack[j..] {
                    if open.start.is_some() {
                        open.start = Some(bottom);
                    }
                }
                if self.fragmentable && self.y >= self.limit - 0.01 {
                    self.page_break(page_rules);
                }
            }
        }
    }

    /// Opens a box: a cloned one keeps room for its bottom edge on every page.
    fn push_open(&mut self, open: Open) {
        if let Some((_, bottom)) = open.clone
            && self.fragmentable
        {
            self.limit -= bottom;
            self.reserved += bottom;
        }
        self.stack.push(open);
        self.release_fitting();
    }

    /// Gives back the room kept for the cloned bottom edges of boxes of fixed height
    /// that end in this fragmentainer: what overflows them may reach its end.
    fn release_fitting(&mut self) {
        if !self.fragmentable {
            return;
        }
        let y = self.y;
        let mut freed = 0.0;
        for open in &mut self.stack {
            let (Some((top, bottom)), Some(cap)) = (open.clone, open.clone_cap) else {
                continue;
            };
            if open.released {
                continue;
            }
            let (done, edge) = if open.start.is_some() && open.breaks > 0 {
                (open.consumed, 0.0)
            } else if open.start.is_none() && open.breaks == 0 {
                (0.0, top)
            } else {
                continue;
            };
            if y + edge + (cap - done).max(0.0) + bottom <= self.limit + freed + bottom + 0.01 {
                open.released = true;
                freed += bottom;
            }
        }
        self.limit += freed;
        self.reserved -= freed;
    }

    /// Closes the innermost open box.
    fn pop_open(&mut self) -> Open {
        let open = self.stack.pop().expect("open box");
        if let Some((_, bottom)) = open.clone
            && self.fragmentable
            && !open.released
        {
            self.limit += bottom;
            self.reserved -= bottom;
        }
        open
    }

    /// Whether a `break-before`/`break-after` value forces a break in this flow: page
    /// breaks always, column breaks between columns.
    fn forces(&self, value: BreakBetween) -> bool {
        match value {
            BreakBetween::Page
            | BreakBetween::Left
            | BreakBetween::Right
            | BreakBetween::Recto
            | BreakBetween::Verso => true,
            BreakBetween::Column => {
                self.columns.is_some() || self.trial_breaks.is_some_and(|(_, _, c)| c)
            }
            _ => false,
        }
    }

    /// Applies a forced break waiting for content, if any.
    fn apply_pending_break(&mut self, page_rules: &[PageRule]) {
        let Some(kind) = self.pending_break.take() else {
            return;
        };
        if !self.fragmentable {
            if let Some((first, page, _)) = self.trial_breaks
                && self.placed
                && page > 0.0
            {
                let mut boundary = first;
                while boundary < self.y - 0.01 {
                    boundary += page;
                }
                self.margin = Margin::default();
                self.y = boundary;
            }
            return;
        }
        if self.placed {
            self.page_break(page_rules);
        }
        // Pages are 0-based; the first page is a right page.
        let index = self.pages.len();
        let wrong_side = self.columns.is_none()
            && match kind {
                BreakBetween::Left | BreakBetween::Verso => index.is_multiple_of(2),
                BreakBetween::Right | BreakBetween::Recto => !index.is_multiple_of(2),
                _ => false,
            };
        if wrong_side {
            self.blank = true;
            self.geometry = self.page_geometry(page_rules, index, true);
            self.page_break(page_rules);
        }
    }

    /// Makes room for monolithic content of height `h`, breaking the page if it does
    /// not fit and the page already has content; returns its top.
    fn place_monolithic(&mut self, h: f32, page_rules: &[PageRule]) -> f32 {
        if self.fragmentable && self.placed && self.y + self.margin.collapsed() + h > self.limit {
            self.page_break(page_rules);
        }
        self.resolve_margin();
        self.placed = true;
        let top = self.y;
        self.y += h;
        top
    }

    fn push_fragment(&mut self, fragment: Fragment) {
        match self.stack.last_mut() {
            Some(open) => open.children.push(fragment),
            None => self.roots.push(fragment),
        }
    }

    fn finish(mut self) -> Vec<Page> {
        self.place_footnotes();
        if !self.roots.is_empty() || self.pages.is_empty() {
            self.pages.push(Page {
                geometry: self.geometry,
                blank: self.blank,
                name: self.name.clone(),
                number: 0,
                fragments: std::mem::take(&mut self.roots),
                footnote_area: self.footnote_area.take(),
            });
        }
        self.pages
    }

    /// Sets the page name of the content that follows (CSS Paged Media 3, section 4.4):
    /// a name other than the current page's forces a page break before the content; a
    /// page with no content yet takes the name (and the geometry that goes with it).
    fn set_page_name(&mut self, name: Option<String>, page_rules: &[PageRule]) {
        // Columns have no page names (the multi-column container is on one page).
        if !self.fragmentable || self.columns.is_some() {
            return;
        }
        if name == self.name {
            self.next_name = name;
            return;
        }
        self.next_name = name.clone();
        if self.placed {
            // Content that takes no room (boxes with zero height) does not make the page
            // end: there is no progress to break after.
            if self.y > self.geometry.area_top() + 0.01 {
                self.pending_break.get_or_insert(BreakBetween::Page);
            }
            return;
        }
        let index = self.pages.len();
        let old_top = self.geometry.area_top();
        self.name = name;
        self.geometry = self.page_geometry(page_rules, index, self.blank);
        self.limit = self.area_bottom() - self.footnote_height() - self.reserved;
        let dy = self.geometry.area_top() - old_top;
        self.y += dy;
        for open in &mut self.stack {
            if let Some(start) = &mut open.start {
                *start += dy;
            }
        }
    }
}

/// Used box metrics, in pixels.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Edges {
    pub(crate) top: f32,
    pub(crate) right: f32,
    pub(crate) bottom: f32,
    pub(crate) left: f32,
}

pub(crate) fn border_widths(s: &ComputedStyle) -> Edges {
    let w = |style: BorderStyle, width: f32| {
        if matches!(style, BorderStyle::None | BorderStyle::Hidden) {
            0.0
        } else {
            width
        }
    };
    Edges {
        top: w(s.border_top_style, s.border_top_width),
        right: w(s.border_right_style, s.border_right_width),
        bottom: w(s.border_bottom_style, s.border_bottom_width),
        left: w(s.border_left_style, s.border_left_width),
    }
}

pub(crate) fn paddings(s: &ComputedStyle, cb_width: f32) -> Edges {
    Edges {
        top: s.padding_top.resolve(cb_width),
        right: s.padding_right.resolve(cb_width),
        bottom: s.padding_bottom.resolve(cb_width),
        left: s.padding_left.resolve(cb_width),
    }
}

fn lpa(v: &LengthPercentageAuto, reference: f32) -> Option<f32> {
    match v {
        LengthPercentageAuto::Auto => None,
        LengthPercentageAuto::Value(l) => Some(l.resolve(reference)),
    }
}

/// A length that does not depend on a percentage of an unknown height.
fn definite_height(v: &LengthPercentageAuto) -> Option<f32> {
    match v {
        LengthPercentageAuto::Value(l) if !l.has_percentage() => Some(l.px),
        _ => None,
    }
}

fn max_size(v: &MaxSize, reference: f32) -> f32 {
    match v {
        MaxSize::None => f32::INFINITY,
        MaxSize::Value(l) => l.resolve(reference),
    }
}

/// The max-content widths of floats side by side.
#[derive(Default)]
struct FloatRun {
    /// Of the floats since the last one that clears others.
    last: f32,
    /// The widest.
    widest: f32,
}

impl FloatRun {
    fn add(&mut self, width: f32, clears: bool) {
        self.last = if clears { width } else { self.last + width };
        self.widest = self.widest.max(self.last);
    }
}

/// The used horizontal metrics of a block-level box.
struct Horizontal {
    margin_left: f32,
    margin_right: f32,
    border: Edges,
    padding: Edges,
    /// Content-box width.
    content: f32,
}

/// The top and bottom edges (border and padding) a box with `box-decoration-break:
/// clone` repeats on every fragment.
fn cloned_edges(s: &ComputedStyle, h: &Horizontal) -> Option<(f32, f32)> {
    (s.box_decoration_break == BoxDecorationBreak::Clone).then_some((
        h.border.top + h.padding.top,
        h.border.bottom + h.padding.bottom,
    ))
}

impl Horizontal {
    fn border_box(&self) -> f32 {
        self.content + self.border.left + self.border.right + self.padding.left + self.padding.right
    }
}

struct Engine<'a> {
    doc: &'a StyledDocument,
    tree: &'a BoxTree,
    text: &'a mut TextContext,
    options: &'a LayoutOptions<'a>,
    page_rules: &'a [PageRule],
    /// Border-box widths imposed on boxes (table cells get their column widths).
    forced_width: HashMap<BoxId, f32>,
    /// The intrinsic content sizes of boxes, once measured: measuring lays out inline
    /// blocks, which measure their own content, so without this nested inline blocks
    /// and similar cost time exponential in their depth.
    intrinsic: HashMap<BoxId, (f32, f32)>,
    /// How many more trial layouts multi-column containers may make to balance their
    /// columns. Each balancing bisects (some 20 trials), so nested containers multiply
    /// them; once spent, columns are filled in order, unbalanced.
    balance_trials: usize,
    /// How many more block layouts may be made. Table cells and flex and grid items are
    /// laid out apart from the flow at each width they are measured at, each time with
    /// their whole subtree, so nested containers cost time exponential in their depth.
    /// Once spent, such a box is laid out once more and that layout is reused, whatever
    /// the width asked: the document still renders, sized less exactly.
    box_layouts: usize,
    /// Those layouts, once `box_layouts` is spent.
    spent_cells: HashMap<BoxId, Fragment>,
    /// Content heights of boxes sized from outside (flexed and stretched flex items):
    /// the height percentages of their children refer to them.
    forced_basis: HashMap<BoxId, f32>,
    /// The height of the containing block of absolutely positioned boxes being placed,
    /// for their percentage heights.
    positioned_basis: HashMap<BoxId, f32>,
    /// The column boxes of multi-column containers laid out apart from the page flow
    /// (in flex items, table cells, inline blocks), by container: with the container's
    /// border box there, to move them to where the container ends up.
    stashed_regions: HashMap<BoxId, (Rect, Vec<multicol::Region>)>,
    /// The height the content of a table cell with a `height` takes, which can be less
    /// (or more) than its content box's.
    cell_content: HashMap<BoxId, f32>,
    /// The content box size of the flex container of each absolutely positioned child,
    /// to align its static position as if it were the sole flex item (CSS Flexbox 1,
    /// section 4.1).
    flex_static: HashMap<BoxId, (f32, f32)>,
    /// The grid area of each absolutely positioned child of a grid container whose
    /// grid lines are not all `auto`, from the container's border box (CSS Grid Layout
    /// 1, section 9.1): its containing block when the container is.
    grid_areas: HashMap<BoxId, Rect>,
    /// See [`PagedLayout::cell_layers`].
    cell_layers: HashMap<BoxId, Vec<(BoxId, Rect)>>,
    /// Boxes split around spanners, in the column set being laid out.
    slices: HashMap<BoxId, multicol::Slice>,
    /// An outside list marker with no line of its own (its list item starts with a
    /// block): its list item, the marker, and the block container whose first line
    /// took it.
    pending_marker: Option<(BoxId, Fragment, Option<BoxId>)>,
    /// The content height a box split around spanners took in the part just laid
    /// out, and in all its parts so far.
    slice_used: HashMap<BoxId, f32>,
    slice_consumed: HashMap<BoxId, f32>,
    /// The height of the initial containing block: the first page area.
    icb_height: f32,
}

impl Engine<'_> {
    /// Whether the break between a box and the box after it is avoided (`break-after`
    /// of the first, `break-before` of the second).
    /// The start of box `n` kept on the same page as the box before it when the break
    /// between them is avoided: its first line, or all of it when it does not break
    /// inside.
    fn next_start(&mut self, n: BoxId, cb_width: f32) -> f32 {
        let ns = &self.tree.get(n).style;
        if ns.monolithic()
            || !matches!(ns.break_inside, BreakInside::Auto)
            || matches!(self.tree.get(n).kind, BoxKind::Replaced(_))
        {
            self.measure_height(n, cb_width)
        } else {
            ns.line_height_px()
        }
    }

    /// Whether block `id` passes an avoided break after it on to its last child, with
    /// a break between siblings somewhere in the chain of last children.
    fn break_inside_before_end(&self, id: BoxId, cb_width: f32) -> bool {
        let b = self.tree.get(id);
        let s = &b.style;
        if b.kind != BoxKind::Block
            || s.monolithic()
            || !matches!(s.break_inside, BreakInside::Auto)
            || is_bfc_root(b)
            || !matches!(s.height, LengthPercentageAuto::Auto)
            || border_widths(s).bottom + s.padding_bottom.resolve(cb_width) > 0.0
            || self.has_inline_content(id)
        {
            return false;
        }
        let children: Vec<BoxId> = b
            .children
            .iter()
            .copied()
            .filter(|&c| !self.tree.get(c).is_out_of_flow())
            .collect();
        match children.as_slice() {
            [] => false,
            [only] => self.break_inside_before_end(*only, cb_width),
            _ => true,
        }
    }

    fn avoids_break_between(&self, before: BoxId, after: BoxId) -> bool {
        let avoid = |v: BreakBetween| matches!(v, BreakBetween::Avoid | BreakBetween::AvoidPage);
        // A forced break on either side wins.
        let soft = |v: BreakBetween| {
            avoid(v) || matches!(v, BreakBetween::Auto | BreakBetween::AvoidColumn)
        };
        // The values on each side: the box's own and those its last (first) in-flow
        // child propagates to it (CSS Fragmentation 3, section 3.1); in a single-line
        // row flex container, every item is in its first and last line (CSS Flexbox 1,
        // section 12).
        let values = |id: BoxId, after_side: bool| {
            let mut out = Vec::new();
            let mut todo = vec![id];
            while let Some(i) = todo.pop() {
                let b = self.tree.get(i);
                let s = &b.style;
                out.push(if after_side {
                    s.break_after
                } else {
                    s.break_before
                });
                let mut children = b.children.iter().copied().filter(|&c| {
                    let k = self.tree.get(c);
                    !k.is_out_of_flow() && !k.is_inline_level()
                });
                let one_row = b.kind == BoxKind::Flex
                    && matches!(
                        s.flex_direction,
                        FlexDirection::Row | FlexDirection::RowReverse
                    )
                    && matches!(s.flex_wrap, FlexWrap::Nowrap);
                // In a multi-line column flex container, every line starts and ends
                // with the container: which items those are is known only after
                // layout, so all count.
                let columns = b.kind == BoxKind::Flex
                    && matches!(
                        s.flex_direction,
                        FlexDirection::Column | FlexDirection::ColumnReverse
                    )
                    && !matches!(s.flex_wrap, FlexWrap::Nowrap);
                if one_row || columns {
                    todo.extend(children);
                } else if let Some(c) = if after_side {
                    children.next_back()
                } else {
                    children.next()
                } {
                    todo.push(c);
                }
            }
            out
        };
        let (a, b) = (values(before, true), values(after, false));
        a.iter().chain(&b).any(|&v| avoid(v)) && a.iter().chain(&b).all(|&v| soft(v))
    }

    /// The used value of a `height` or `min-height` of an in-flow box: a length, or a
    /// percentage of the definite height of its containing block (CSS 2.1 section
    /// 10.5); `None` for `auto` and percentages of an automatic height.
    fn used_height(&self, id: BoxId, v: &LengthPercentageAuto) -> Option<f32> {
        match v {
            LengthPercentageAuto::Auto => None,
            LengthPercentageAuto::Value(l) if !l.has_percentage() => Some(l.px),
            LengthPercentageAuto::Value(l) => self.percent_basis(id).map(|b| l.resolve(b)),
        }
    }

    /// The height percentages of box `id` refer to: the content height of its parent
    /// when definite, or the page area for the root (the initial containing block).
    fn percent_basis(&self, id: BoxId) -> Option<f32> {
        let Some(parent) = self.tree.get(id).parent else {
            return Some(self.icb_height);
        };
        // Positioned boxes resolve theirs against their containing block
        // ([`positioned`]).
        // (Floats resolve theirs against their parent, as boxes in flow do.)
        let positioned = |b: BoxId| {
            self.tree.get(b).is_out_of_flow() && self.tree.get(b).style.float == Float::None
        };
        if positioned(id) {
            return self.positioned_basis.get(&id).copied();
        }
        if positioned(parent) && !self.positioned_basis.contains_key(&parent) {
            return None;
        }
        if let Some(&b) = self.forced_basis.get(&parent) {
            return Some(b);
        }
        let s = &self.tree.get(parent).style;
        let px = self.used_height(parent, &s.height)?;
        Some(match s.box_sizing {
            BoxSizing::ContentBox => px,
            BoxSizing::BorderBox => {
                let (b, p) = (border_widths(s), paddings(s, 0.0));
                (px - b.top - b.bottom - p.top - p.bottom).max(0.0)
            }
        })
    }

    /// CSS 2.1 section 10.3.3: the width and horizontal margins of a block-level box
    /// in normal flow. With `shrink`, an `auto` width shrinks to fit the content.
    fn horizontal(&mut self, id: BoxId, cb_width: f32, shrink: bool) -> Horizontal {
        let s = self.tree.get(id).style.clone();
        let (border, padding) = self.edges(id, cb_width);
        let extra = border.left + border.right + padding.left + padding.right;
        if let Some(&w) = self.forced_width.get(&id) {
            return Horizontal {
                margin_left: 0.0,
                margin_right: 0.0,
                border,
                padding,
                content: (w - extra).max(0.0),
            };
        }
        let to_content = |w: f32| match s.box_sizing {
            BoxSizing::ContentBox => w,
            BoxSizing::BorderBox => (w - extra).max(0.0),
        };
        let mut margin_left = lpa(&s.margin_left, cb_width);
        let mut margin_right = lpa(&s.margin_right, cb_width);
        let width = lpa(&s.width, cb_width).map(to_content);
        let min = lpa(&s.min_width, cb_width).map_or(0.0, to_content);
        let max = to_content(max_size(&s.max_width, cb_width));
        let replaced = matches!(self.tree.get(id).kind, BoxKind::Replaced(_));

        let mut content = match width {
            Some(w) => w,
            None if replaced => self.replaced_size(id, cb_width).0,
            None => {
                let available =
                    cb_width - margin_left.unwrap_or(0.0) - margin_right.unwrap_or(0.0) - extra;
                if shrink {
                    let (min_c, max_c) = self.intrinsic_content(id);
                    min_c.max(available.min(max_c))
                } else {
                    available
                }
            }
        };
        content = content.min(max).max(min).max(self.table_min(id));

        let used = content + extra;
        let is_auto_width = width.is_none() && !replaced && !shrink;
        if !is_auto_width && !shrink {
            let free = cb_width - used;
            match (margin_left, margin_right) {
                (None, None) => {
                    margin_left = Some((free / 2.0).max(0.0));
                    margin_right = Some(free - margin_left.unwrap_or(0.0));
                }
                (None, Some(r)) => margin_left = Some(free - r),
                (Some(l), None) => margin_right = Some(free - l),
                // Over-constrained: the end margin gives way, the left one in a
                // right-to-left containing block.
                (Some(_), Some(r))
                    if self.tree.get(id).parent.is_some_and(|p| {
                        self.tree.get(p).style.direction == crate::style::properties::Direction::Rtl
                    }) =>
                {
                    margin_left = Some(free - r)
                }
                (Some(l), Some(_)) => margin_right = Some(free - l),
            }
        } else if width.is_none() && !shrink {
            content = (cb_width - margin_left.unwrap_or(0.0) - margin_right.unwrap_or(0.0) - extra)
                .min(max)
                .max(min)
                .max(0.0);
        }
        Horizontal {
            margin_left: margin_left.unwrap_or(0.0),
            margin_right: margin_right.unwrap_or(0.0),
            border,
            padding,
            content,
        }
    }

    /// The size of a replaced element's content box.
    fn replaced_size(&self, id: BoxId, cb_width: f32) -> (f32, f32) {
        let b = self.tree.get(id);
        let s = &b.style;
        let attr = |name: &str| {
            b.node
                .and_then(|n| self.doc.document.element(n))
                .and_then(|e| e.attr(name))
                .and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok())
                .filter(|v| *v >= 0.0)
        };
        let natural = match &b.kind {
            BoxKind::Replaced(Replaced::Image { src: Some(src), .. }) => {
                self.options.image_size.and_then(|f| f(src))
            }
            BoxKind::Replaced(Replaced::Image { .. }) => None,
            BoxKind::Replaced(Replaced::Svg) => b
                .node
                .and_then(|n| self.options.image_size.and_then(|f| f(&inline_svg_key(n))))
                .or(Some((300.0, 150.0))),
            BoxKind::Replaced(Replaced::Control(c)) => Some(c.natural_size()),
            _ => Some((300.0, 150.0)),
        };
        let width = lpa(&s.width, cb_width).or_else(|| attr("width"));
        let height = definite_height(&s.height)
            .or_else(|| self.used_height(id, &s.height))
            .or_else(|| attr("height"));
        match (width, height, natural) {
            (Some(w), Some(h), _) => (w, h),
            (Some(w), None, Some((nw, nh))) if nw > 0.0 => (w, w * nh / nw),
            (None, Some(h), Some((nw, nh))) if nh > 0.0 => (h * nw / nh, h),
            (Some(w), None, _) => (w, 0.0),
            (None, Some(h), _) => (0.0, h),
            (None, None, Some(n)) => n,
            (None, None, None) => (0.0, 0.0),
        }
    }

    /// The border and padding of a box; none for a table with collapsed borders, which
    /// are part of its grid.
    pub(super) fn edges(&self, id: BoxId, cb_width: f32) -> (Edges, Edges) {
        let b = self.tree.get(id);
        if b.kind == BoxKind::Table && b.style.border_collapse == BorderCollapse::Collapse {
            return (Edges::default(), Edges::default());
        }
        (border_widths(&b.style), paddings(&b.style, cb_width))
    }

    /// Whether an in-flow child of the box has a percentage height or min-height.
    fn percent_children(&self, id: BoxId) -> bool {
        self.tree.get(id).children.iter().any(|&c| {
            let c = self.tree.get(c);
            !c.is_out_of_flow()
                && [&c.style.height, &c.style.min_height]
                    .iter()
                    .any(|v| matches!(v, LengthPercentageAuto::Value(l) if l.has_percentage()))
        })
    }

    /// The least content width of a table (or of the wrapper around one): that of its
    /// columns, whatever its `width` (CSS 2.1, section 17.5.2.2). 0 for other boxes.
    fn table_min(&mut self, id: BoxId) -> f32 {
        if self.tree.get(id).kind == BoxKind::Table || self.tree.is_table_wrapper(id) {
            self.intrinsic_content(id).0
        } else {
            0.0
        }
    }

    /// Min-content and max-content widths of a box's content box.
    fn intrinsic_content(&mut self, id: BoxId) -> (f32, f32) {
        if let Some(&sizes) = self.intrinsic.get(&id) {
            return sizes;
        }
        let sizes = self.intrinsic_content_uncached(id);
        self.intrinsic.insert(id, sizes);
        sizes
    }

    fn intrinsic_content_uncached(&mut self, id: BoxId) -> (f32, f32) {
        let (min, max) = self.intrinsic_content_of_children(id);
        let s = &self.tree.get(id).style;
        if !multicol::is_multicol(s) {
            return (min, max);
        }
        // A multi-column container: its columns side by side (CSS Multi-column 1,
        // section 3.4), as wide as the content or `column-width`.
        let n = s.column_count.unwrap_or(1).max(1) as f32;
        let gap = s.column_gap.map_or(s.font_size, |g| g.resolve(0.0));
        let column = |w: f32| s.column_width.map_or(w, |cw| cw.max(w));
        let row = |w: f32| n * column(w) + (n - 1.0) * gap;
        (row(min), row(max))
    }

    fn intrinsic_content_of_children(&mut self, id: BoxId) -> (f32, f32) {
        let b = self.tree.get(id);
        if b.kind == BoxKind::Table {
            return self.table_intrinsic(id);
        }
        if matches!(b.kind, BoxKind::Flex | BoxKind::Grid) {
            return self.flex_grid_intrinsic(id);
        }
        if matches!(b.kind, BoxKind::Replaced(_)) {
            let w = self.replaced_size(id, 0.0).0;
            return (w, w);
        }
        let children = b.children.clone();
        if children.is_empty() {
            return (0.0, 0.0);
        }
        if self.has_inline_content(id) {
            let atomics = self.measure_atomics(id, f32::INFINITY);
            let p = layout_paragraph(
                self.text,
                &self.doc.document,
                self.tree,
                id,
                f32::INFINITY,
                &mut |a| atomics.get(&a).map(|(s, _)| *s).unwrap_or_default(),
            );
            let (mut min, mut max) = (p.min_content_width, p.max_content_width);
            // The floats go beside the text of the (unwrapped) line they are in.
            let mut floats = FloatRun::default();
            let mut line = 0;
            for &(at, c) in &p.out_of_flow {
                let s = &self.tree.get(c).style;
                if matches!(s.float, Float::None | Float::Footnote) {
                    continue;
                }
                let clears = s.clear != Clear::None;
                let (cmin, cmax) = self.intrinsic_outer(c);
                // (A final line break is left out of the text: what is past the end of it
                // is on the next line.)
                let before = p.text.get(..at).unwrap_or(&p.text);
                let l = before.matches('\n').count() + usize::from(at > p.text.len());
                if l != line {
                    line = l;
                    floats = FloatRun::default();
                }
                floats.add(cmax, clears);
                min = min.max(cmin);
                max = max.max(p.lines.get(l).map_or(0.0, |l| l.width) + floats.widest);
            }
            return (min, max);
        }
        let mut min: f32 = 0.0;
        let mut max: f32 = 0.0;
        // The floats side by side before the next block in flow.
        let mut floats = FloatRun::default();
        for c in children {
            let child = self.tree.get(c);
            let out_of_flow = child.is_out_of_flow();
            if out_of_flow && matches!(child.style.float, Float::None | Float::Footnote) {
                continue;
            }
            let clears = child.style.clear != Clear::None;
            // (As browsers do: anonymous blocks of text and boxes that do not overlap
            // floats go beside them; the text of other blocks is not counted there.)
            let beside = !clears && (child.anonymous || is_bfc_root(child));
            let (cmin, cmax) = self.intrinsic_outer(c);
            min = min.max(cmin);
            if out_of_flow {
                floats.add(cmax, clears);
                max = max.max(floats.widest);
            } else {
                let run = std::mem::take(&mut floats);
                max = max.max(if beside { cmax + run.last } else { cmax });
            }
        }
        (min, max)
    }

    /// Min-content and max-content contributions of a box (margin box).
    pub(super) fn intrinsic_outer(&mut self, id: BoxId) -> (f32, f32) {
        crate::with_stack(|| self.intrinsic_outer_in(id))
    }

    fn intrinsic_outer_in(&mut self, id: BoxId) -> (f32, f32) {
        let s = self.tree.get(id).style.clone();
        let (border, padding) = self.edges(id, 0.0);
        let px = |v: &LengthPercentageAuto| match v {
            LengthPercentageAuto::Value(l) => l.px,
            LengthPercentageAuto::Auto => 0.0,
        };
        let extra = border.left
            + border.right
            + padding.left
            + padding.right
            + px(&s.margin_left)
            + px(&s.margin_right);
        let (min, max) = match &s.width {
            LengthPercentageAuto::Value(l) if !l.has_percentage() => {
                let w = match s.box_sizing {
                    BoxSizing::ContentBox => l.px,
                    BoxSizing::BorderBox => {
                        (l.px - border.left - border.right - padding.left - padding.right).max(0.0)
                    }
                };
                let w = w.max(self.table_min(id));
                (w, w)
            }
            _ => self.intrinsic_content(id),
        };
        (min + extra, max + extra)
    }

    /// Whether the box is absolutely positioned (or fixed).
    pub(super) fn is_absolute(&self, id: BoxId) -> bool {
        let b = self.tree.get(id);
        b.is_out_of_flow() && matches!(b.style.position, Position::Absolute | Position::Fixed)
    }

    /// Whether the box's children take part in an inline formatting context.
    /// Whether the inline content of `id` makes only lines that are treated as
    /// zero-height: collapsible white space, out-of-flow boxes and inline boxes with no
    /// margin, border or padding on the inline axis.
    fn phantom_lines(&self, id: BoxId) -> bool {
        self.tree.get(id).children.iter().all(|&c| {
            let b = self.tree.get(c);
            if b.is_out_of_flow() {
                return true;
            }
            match &b.kind {
                BoxKind::Text(t) => {
                    !b.style.white_space.preserves_spaces()
                        && b.style.white_space != crate::style::properties::WhiteSpace::PreLine
                        && t.chars()
                            .all(|ch| matches!(ch, ' ' | '\t' | '\n' | '\r' | '\x0c'))
                }
                BoxKind::Inline => {
                    let s = &b.style;
                    let w = border_widths(s);
                    let p = paddings(s, 0.0);
                    let m = |v: &LengthPercentageAuto| lpa(v, 0.0).unwrap_or(0.0) != 0.0;
                    w.left == 0.0
                        && w.right == 0.0
                        && p.left == 0.0
                        && p.right == 0.0
                        && !m(&s.margin_left)
                        && !m(&s.margin_right)
                        && self.phantom_lines(c)
                }
                _ => false,
            }
        })
    }

    fn has_inline_content(&self, id: BoxId) -> bool {
        let b = self.tree.get(id);
        matches!(b.kind, BoxKind::Marker { .. })
            || b.children.iter().any(|&c| {
                let child = self.tree.get(c);
                child.is_inline_level() && !child.is_out_of_flow()
            })
    }

    /// Lays out the atomic inlines of an inline formatting context: their margin-box
    /// size and their fragment, with the margin box's top-left corner at the origin.
    fn measure_atomics(
        &mut self,
        id: BoxId,
        cb_width: f32,
    ) -> HashMap<BoxId, (AtomicSize, Fragment)> {
        let mut out = HashMap::new();
        let mut stack: Vec<BoxId> = self.tree.get(id).children.iter().rev().copied().collect();
        while let Some(c) = stack.pop() {
            let b = self.tree.get(c);
            if b.is_out_of_flow() {
                continue;
            }
            match b.kind {
                // Leaders have no fragment: they become glyphs once lines are broken.
                BoxKind::Text(_)
                | BoxKind::LineBreak
                | BoxKind::Leader(_)
                | BoxKind::Marker { outside: true } => {}
                BoxKind::Inline | BoxKind::Marker { outside: false } => {
                    stack.extend(b.children.iter().rev().copied());
                }
                _ => {
                    out.insert(c, self.layout_atomic(c, cb_width));
                }
            }
        }
        out
    }

    /// Lays out a monolithic box (an atomic inline or a float) without breaks: its
    /// margin-box size and its fragment, with the margin box's top-left corner at the
    /// origin.
    fn layout_atomic(&mut self, id: BoxId, cb_width: f32) -> (AtomicSize, Fragment) {
        // Measuring: an unbounded width yields the max-content size. A percentage width
        // has nothing to resolve against then: it behaves as `auto` (CSS Sizing 3,
        // section 5.2.1), so the box takes its max-content width.
        let measuring = !cb_width.is_finite();
        let cb = if measuring { 1e6 } else { cb_width };
        let forced = measuring
            && !self.forced_width.contains_key(&id)
            && !matches!(self.tree.get(id).kind, BoxKind::Replaced(_))
            && matches!(&self.tree.get(id).style.width, LengthPercentageAuto::Value(l) if l.has_percentage());
        if forced {
            let s = self.tree.get(id).style.clone();
            let px = |v: &LengthPercentageAuto| match v {
                LengthPercentageAuto::Value(l) if !l.has_percentage() => l.px,
                _ => 0.0,
            };
            let (_, max) = self.intrinsic_outer(id);
            let border_box = (max - px(&s.margin_left) - px(&s.margin_right)).max(0.0);
            self.forced_width.insert(id, border_box);
        }
        let mut flow = Flow::unfragmented();
        self.layout_block(&mut flow, id, 0.0, cb, true, None);
        let h = self.horizontal(id, cb, true);
        if forced {
            self.forced_width.remove(&id);
        }
        let b = self.tree.get(id);
        let s = b.style.clone();
        let replaced = matches!(b.kind, BoxKind::Replaced(_));
        let margin_top = lpa(&s.margin_top, cb).unwrap_or(0.0);
        let margin_bottom = lpa(&s.margin_bottom, cb).unwrap_or(0.0);
        let mut fragment = flow
            .finish()
            .into_iter()
            .flat_map(|p| p.fragments)
            .find(|f| f.id == id)
            .unwrap_or_else(|| Fragment {
                id,
                rect: Rect::default(),
                kind: FragmentKind::Box,
                children: Vec::new(),
                continues_before: false,
                continues_after: false,
                repeated: false,
            });
        center_control(self.doc, self.tree, &mut fragment);
        // Place the border box below the top margin.
        fragment.translate(0.0, margin_top - fragment.rect.y);
        let height = fragment.rect.height + margin_top + margin_bottom;
        // An inline block that clips its content has its baseline at its bottom margin
        // edge (CSS 2.1, section 10.8.1), as one with layout containment does.
        let block = matches!(b.kind, BoxKind::InlineBlock) && !self.tree.is_table_wrapper(id);
        let baseline = if replaced
            || s.contain.layout
            || (block && (s.overflow_x.scrolls() || s.overflow_y.scrolls()))
        {
            None
        } else if block {
            fragment.last_baseline(self.tree)
        } else {
            fragment.first_baseline(self.tree)
        };
        let size = AtomicSize {
            width: h.border_box() + h.margin_left + h.margin_right,
            height,
            // (With none, its bottom margin edge.)
            baseline: Some(baseline.unwrap_or(height)),
        };
        (size, fragment)
    }

    /// Places a float (CSS 2.1 section 9.5.1) in the containing block from `cb_x`,
    /// `cb_width` wide: as high as possible, then as far left or right as possible,
    /// below earlier floats it does not fit beside. A float that does not fit on the
    /// rest of the page moves to the next one.
    fn layout_float(&mut self, flow: &mut Flow, id: BoxId, cb_x: f32, cb_width: f32) {
        let (size, mut fragment) = self.layout_atomic(id, cb_width);
        let (w, h) = (size.width, size.height);
        let s = self.tree.get(id).style.clone();
        let left = s.float != Float::Right;
        let x1 = cb_x + cb_width;
        let place = |flow: &Flow| {
            let mut y = flow.y + flow.margin.collapsed();
            // Not above an earlier float, and below the floats it clears.
            if let Some(top) = flow.active_floats().map(|f| f.top).reduce(f32::max) {
                y = y.max(top);
            }
            if let Some(c) = flow.clearance(s.clear) {
                y = y.max(c);
            }
            loop {
                let (l, r, next) = flow.band(y, h, cb_x, x1);
                match next {
                    Some(next) if r - l < w - 0.01 => y = next,
                    _ => return (if left { l } else { r - w }, y),
                }
            }
        };
        let (mut x, mut y) = place(flow);
        let splitter = |flow: &Flow| pieces::Splitter {
            lanes: false,
            tree: self.tree,
            page: flow.geometry.content_height(),
            full: flow.geometry.content_height(),
            strict: true,
            slice_tall: flow.columns.is_none(),
            at_top: !flow.placed,
        };
        let fits = |flow: &Flow, y: f32| !flow.fragmentable || y + h <= flow.limit + 0.01;
        // Floats that do not break inside move whole (or overflow a fresh page).
        let whole = s.monolithic()
            || !matches!(s.break_inside, BreakInside::Auto)
            || matches!(self.tree.get(id).kind, BoxKind::Replaced(_));
        // A float after one pushed to the next fragmentainer goes there too, as does one
        // that clears a float continuing there.
        let clears = |left: bool| match s.clear {
            Clear::None => false,
            Clear::Left => left,
            Clear::Right => !left,
            Clear::Both => true,
        };
        let behind = flow
            .float_rests
            .iter()
            .any(|r| r.bfc == flow.bfc && (r.pushed || (r.exclusion && clears(r.left))));
        // With no room left beside the floats for the content after it, the
        // fragmentainer ends here and the float starts the next one.
        let room_left = |flow: &Flow| {
            let mut top = flow.y + flow.margin.collapsed();
            loop {
                let (l, r, next) = flow.band(top, 1.0, cb_x, x1);
                match next {
                    Some(next) if r - l < 1.0 && next > top => top = next,
                    _ => return top < flow.limit - 0.01,
                }
            }
        };
        if flow.fragmentable
            && flow.limit.is_finite()
            && !behind
            && !fits(flow, y)
            && flow.placed
            && !room_left(flow)
        {
            flow.page_break(self.page_rules);
            (x, y) = place(flow);
        }
        if flow.fragmentable && flow.limit.is_finite() && (behind || !fits(flow, y) && flow.placed)
        {
            // A float that cannot start here (nothing of it fits, or it does not
            // break inside) moves to the top of the next fragmentainer; the content
            // after it goes on here (CSS Fragmentation 3, section 4.1).
            let mut f = fragment.clone();
            f.translate(x, y);
            let (first, rest) = splitter(flow).split(vec![f], flow.limit);
            let sp = splitter(flow);
            // (Only its bottom margin or its overflow past the break: it moves too.)
            if behind
                || whole
                || first.is_empty()
                || first.iter().all(|f| !f.continues_after)
                || (!sp.has_leaf(&first) && sp.has_leaf(&rest))
            {
                // (It is split where it continues, in the room there: see
                // `Flow::page_break`.)
                fragment.translate(x, -fragment.rect.y);
                let parts = std::collections::VecDeque::from([vec![fragment]]);
                flow.float_rests.push(FloatRest {
                    parts,
                    split: !whole,
                    exclusion: true,
                    pushed: true,
                    left,
                    x0: x,
                    x1: x + w,
                    bfc: flow.bfc,
                    depth: flow.stack.len(),
                });
                return;
            }
        }
        fragment.translate(x, y);
        let mut bottom = y + h;
        let mut parts = std::collections::VecDeque::new();
        let mut current = vec![fragment];
        // In the balanced last row of columns, there is no column after the last one
        // to continue in.
        let next_exists = flow.columns.as_ref().is_none_or(|c| match c.last {
            Some((k, _)) => flow.pages.len() + 1 < k + c.count,
            None => true,
        });
        if !whole && next_exists && !fits(flow, y) && flow.limit.is_finite() {
            // It breaks inside: the parts below the break continue in the next
            // fragmentainers (CSS Fragmentation 3, section 4.1), taken as tall as this one.
            // (The rest is split where it continues, in the room there.)
            let sp = splitter(flow);
            let cut = flow.limit;
            let (first, mut rest) = sp.split(current, cut);
            current = first;
            bottom = cut;
            if !rest.is_empty() {
                for f in &mut rest {
                    f.translate(0.0, -cut);
                }
                parts.push_back(rest);
            }
        }
        for f in current {
            flow.push_fragment(f);
        }
        flow.floats.push(PlacedFloat {
            left,
            x0: x,
            x1: x + w,
            top: y,
            bottom,
            bfc: flow.bfc,
        });
        if !parts.is_empty() {
            flow.float_rests.push(FloatRest {
                parts,
                split: true,
                exclusion: true,
                pushed: false,
                left,
                x0: x,
                x1: x + w,
                bfc: flow.bfc,
                depth: flow.stack.len(),
            });
        }
        flow.placed = true;
    }

    /// Lays out the out-of-flow children of a block container at the current position:
    /// floats are placed, absolutely positioned boxes leave a placeholder.
    fn layout_out_of_flow(&mut self, flow: &mut Flow, id: BoxId, cb_x: f32, cb_width: f32) {
        let float = self.tree.get(id).style.float;
        if float == Float::Footnote {
            if flow.fragmentable {
                let (fragments, h) = self.layout_footnote(id, flow.geometry.content_width());
                flow.add_footnote(fragments, h);
            } else {
                self.footnote_in_place(flow, id, cb_x, cb_width);
            }
        } else if float != Float::None {
            self.layout_float(flow, id, cb_x, cb_width);
        } else {
            let y = flow.y + flow.margin.collapsed();
            flow.push_placeholder(id, cb_x, y);
        }
    }

    /// A footnote laid out without breaks, `width` wide: its fragments, with the top of
    /// its margin box at the origin, and the height of its margin box.
    fn layout_footnote(&mut self, id: BoxId, width: f32) -> (Vec<Fragment>, f32) {
        let mut flow = Flow::unfragmented();
        self.layout_block(&mut flow, id, 0.0, width, true, None);
        flow.resolve_margin();
        let height = flow.y;
        let fragments = flow
            .finish()
            .into_iter()
            .flat_map(|p| p.fragments)
            .collect();
        (fragments, height)
    }

    /// A footnote where there are no pages (inside a table cell, an inline block or a
    /// flex item): it stays where it occurs, as a block.
    fn footnote_in_place(&mut self, flow: &mut Flow, id: BoxId, x: f32, width: f32) {
        let (fragments, h) = self.layout_footnote(id, width);
        flow.resolve_margin();
        let y = flow.y;
        for mut f in fragments {
            f.translate(x, y);
            flow.push_fragment(f);
        }
        flow.y += h;
        flow.placed = true;
    }

    /// Keeps the column boxes of the multi-column containers in `fragments`, laid out
    /// apart from the page flow (see `stashed_regions`).
    pub(super) fn stash_regions(&mut self, regions: Vec<multicol::Region>, fragments: &[Fragment]) {
        fn find(f: &Fragment, id: BoxId) -> Option<Rect> {
            if f.id == id && matches!(f.kind, FragmentKind::Box) {
                return Some(f.rect);
            }
            f.children.iter().find_map(|c| find(c, id))
        }
        let mut by_container: HashMap<BoxId, (Rect, Vec<multicol::Region>)> = HashMap::new();
        for g in regions {
            // (Only those of containers in a single, unfragmented flow.)
            if g.page != 0 {
                continue;
            }
            let Some(at) = fragments.iter().find_map(|f| find(f, g.container)) else {
                continue;
            };
            by_container
                .entry(g.container)
                .or_insert((at, Vec::new()))
                .1
                .push(g);
        }
        self.stashed_regions.extend(by_container);
    }

    /// The border-box height of a block laid out without breaks.
    fn measure_height(&mut self, id: BoxId, cb_width: f32) -> f32 {
        let mut flow = Flow::unfragmented();
        self.layout_block(&mut flow, id, 0.0, cb_width, true, None);
        flow.finish()
            .into_iter()
            .flat_map(|p| p.fragments)
            .map(|f| f.rect.height)
            .next()
            .unwrap_or(0.0)
    }

    /// The bottom borders and padding of the ancestors box `id` is the last in-flow
    /// child of (each in the next one), up to one of fixed height or a multi-column
    /// container: they follow it with no break allowed between.
    fn trailing_edges(&self, id: BoxId, cb_width: f32) -> f32 {
        let mut total = 0.0;
        let mut cur = id;
        while let Some(p) = self.tree.get(cur).parent {
            let pb = self.tree.get(p);
            let last = pb
                .children
                .iter()
                .rev()
                .find(|&&c| !self.tree.get(c).is_out_of_flow())
                .copied();
            let s = &pb.style;
            if last != Some(cur)
                || !matches!(pb.kind, BoxKind::Block)
                || multicol::is_multicol(s)
                || !matches!(s.height, LengthPercentageAuto::Auto)
                || self.tree.root == Some(p)
            {
                break;
            }
            let edge = border_widths(s).bottom + s.padding_bottom.resolve(cb_width);
            if edge <= 0.0 {
                break;
            }
            total += edge;
            cur = p;
        }
        total
    }

    /// A box of fixed height that fits in the current fragmentainer, but whose content
    /// overflows it past the fragmentainer's end: laid out in one piece, its overflow
    /// continuing in the next fragmentainers, and the content after it starting where
    /// it ends, in this one (CSS Fragmentation 3, section 4.4). Whether it was placed.
    #[allow(clippy::too_many_arguments)]
    fn overflows_past_break(
        &mut self,
        flow: &mut Flow,
        id: BoxId,
        x: f32,
        cb_width: f32,
        bfc_root: bool,
        cap: f32,
        h: &Horizontal,
        next: Option<BoxId>,
    ) -> bool {
        let edges = h.border.top + h.padding.top + h.border.bottom + h.padding.bottom;
        let top = flow.y + flow.margin.collapsed();
        // (Lines break with `orphans` and `widows` in the flow.)
        if self.has_inline_content(id) {
            return false;
        }
        let page = flow.next_page_height(self.page_rules);
        // The fragmentainer the box ends in, and its end's offset in it.
        let end_in = |end: f32| {
            let (mut index, mut from) = (0, top);
            let mut boundary = flow.limit;
            while end > boundary + 0.01 && page > 0.0 && index < MAX_FRAGMENTAINERS {
                index += 1;
                from = boundary;
                boundary += page;
            }
            (index, end - from)
        };
        let (last, offset) = end_in(top + cap + edges);
        // (A box that ends past this fragmentainer only takes this way for the content
        // after it, which runs in parallel with its overflow.)
        if last > 0 && next.is_none() {
            return false;
        }
        let mut trial = Flow::unfragmented();
        if self.forced_break_inside(flow, id) {
            let s = &self.tree.get(id).style;
            let margin = lpa(&s.margin_top, cb_width).unwrap_or(0.0);
            let page = flow.next_page_height(self.page_rules);
            trial.trial_breaks = Some((margin + flow.limit - top, page, flow.columns.is_some()));
        }
        self.layout_block(&mut trial, id, 0.0, cb_width, bfc_root, None);
        let Some(mut fragment) = trial
            .finish()
            .into_iter()
            .flat_map(|p| p.fragments)
            .find(|f| f.id == id)
        else {
            return false;
        };
        let reach = pieces::extent(&fragment) - fragment.rect.y;
        if (fragment.rect.height - cap - edges).abs() > 0.01 || end_in(top + reach).0 <= last {
            return false;
        }
        flow.resolve_margin();
        let top = flow.y;
        fragment.translate(x - fragment.rect.x, top - fragment.rect.y);
        self.push_overflowing(flow, vec![fragment], x);
        flow.placed = true;
        if last == 0 {
            flow.y = top + cap + edges;
        } else {
            // (The parts of the box in the fragmentainers up to the one it ends in are
            // placed with the page breaks.)
            for _ in 0..last {
                flow.page_break(self.page_rules);
            }
            flow.resolve_margin();
            flow.y += offset;
            flow.placed = true;
        }
        let s = self.tree.get(id).style.clone();
        flow.margin
            .add(lpa(&s.margin_bottom, cb_width).unwrap_or(0.0));
        self.after_break(flow, &s);
        true
    }

    /// Places a fragment taller than a page at the flow's position, sliced across pages:
    /// the slices after the first are repeated copies moved up by what the earlier
    /// pages showed, and the flow continues below the fragment. Content overflowing
    /// the fragment runs on in later pages, taking no room there.
    fn slice_tall(&mut self, flow: &mut Flow, fragment: Fragment) {
        let (x, top, width) = (fragment.rect.x, fragment.rect.y, fragment.rect.width);
        let height = fragment.rect.height;
        let reach = (pieces::extent(&fragment) - top).max(height);
        let slice = |y: f32, h: f32, shown: f32, repeated: bool| {
            let mut child = fragment.clone();
            child.translate(0.0, y - shown - child.rect.y);
            Fragment {
                id: child.id,
                rect: Rect {
                    x,
                    y,
                    width,
                    height: h,
                },
                kind: FragmentKind::Slice,
                children: vec![child],
                continues_before: repeated,
                continues_after: shown + h < reach - 0.01,
                repeated,
            }
        };
        let room = (flow.limit - top).max(0.0);
        flow.push_fragment(slice(top, room.min(reach), 0.0, false));
        let mut shown = room;
        flow.y = top + height.min(room);
        let mut guard = 0;
        while shown < height - 0.01 && guard < MAX_FRAGMENTAINERS {
            guard += 1;
            flow.page_break(self.page_rules);
            let page_top = flow.y;
            let room = (flow.limit - page_top).max(1.0);
            flow.push_fragment(slice(page_top, (reach - shown).min(room), shown, true));
            flow.y = page_top + (height - shown).min(room);
            shown += room;
            flow.placed = true;
        }
        // The overflow below the fragment, on the next pages.
        let mut parts = std::collections::VecDeque::new();
        let page = flow.next_page_height(self.page_rules).max(1.0);
        while shown < reach - 0.01 && guard < MAX_FRAGMENTAINERS {
            guard += 1;
            parts.push_back(vec![slice(0.0, (reach - shown).min(page), shown, true)]);
            shown += page;
        }
        if !parts.is_empty() {
            flow.float_rests.push(FloatRest {
                parts,
                split: false,
                exclusion: false,
                pushed: false,
                left: true,
                x0: x,
                x1: x,
                bfc: flow.bfc,
                depth: flow.stack.len(),
            });
        }
    }

    /// Pushes fragments whose content reaches past the fragmentainer end: what is
    /// above the break stays, what overflows continues in the next fragmentainers,
    /// taking no room there.
    pub(super) fn push_overflowing(&mut self, flow: &mut Flow, fragments: Vec<Fragment>, x: f32) {
        let page = flow.next_page_height(self.page_rules);
        let splitter = pieces::Splitter {
            lanes: false,
            tree: self.tree,
            page,
            full: page,
            strict: true,
            slice_tall: flow.columns.is_none(),
            at_top: false,
        };
        let mut cut = flow.limit;
        let (first, mut rest) = splitter.split(fragments, cut);
        let mut parts = std::collections::VecDeque::new();
        let mut guard = 0;
        while !rest.is_empty() && guard < MAX_FRAGMENTAINERS {
            guard += 1;
            splitter.normalize_rest(&mut rest, cut);
            cut = page;
            if pieces::extent_of(&rest) <= cut + 0.01 || page <= 0.0 {
                parts.push_back(rest);
                break;
            }
            let (a, b) = pieces::Splitter {
                lanes: false,
                at_top: true,
                ..splitter
            }
            .split(rest, cut);
            parts.push_back(a);
            rest = b;
        }
        for f in first {
            flow.push_fragment(f);
        }
        if !parts.is_empty() {
            flow.float_rests.push(FloatRest {
                parts,
                split: false,
                exclusion: false,
                pushed: false,
                left: true,
                x0: x,
                x1: x,
                bfc: flow.bfc,
                depth: flow.stack.len(),
            });
        }
    }

    /// Lays out a block-level box (and its subtree) into the flow. `bfc_root` boxes
    /// do not collapse margins with their children. `next` is the following sibling,
    /// for `break-after: avoid`.
    fn layout_block(
        &mut self,
        flow: &mut Flow,
        id: BoxId,
        cb_x: f32,
        cb_width: f32,
        bfc_root: bool,
        next: Option<BoxId>,
    ) {
        self.box_layouts = self.box_layouts.saturating_sub(1);
        crate::with_stack(|| self.layout_block_in(flow, id, cb_x, cb_width, bfc_root, next))
    }

    fn layout_block_in(
        &mut self,
        flow: &mut Flow,
        id: BoxId,
        mut cb_x: f32,
        mut cb_width: f32,
        bfc_root: bool,
        next: Option<BoxId>,
    ) {
        if flow.fragmentable {
            flow.set_page_name(start_page_value(self.tree, id), self.page_rules);
        }
        if self.tree.get(id).kind == BoxKind::Table {
            self.layout_table(flow, id, cb_x, cb_width, next);
            return;
        }
        if matches!(self.tree.get(id).kind, BoxKind::Flex | BoxKind::Grid) {
            self.layout_flex_grid(flow, id, cb_x, cb_width, next);
            return;
        }
        let b = self.tree.get(id);
        let s = b.style.clone();
        // Atomic inlines, floats and positioned boxes shrink to fit, and so does a
        // rendered legend.
        let is_legend = b
            .parent
            .is_some_and(|p| self.tree.rendered_legend(p) == Some(id));
        let shrink = b.is_inline_level() || b.is_out_of_flow() || is_legend;
        // A part of a box split around spanners: only the first part has the top edge,
        // only the last the bottom edge.
        let slice = self.slices.get(&id).cloned();
        let (first, last) = slice.as_ref().map_or((true, true), |s| (s.first, s.last));

        // Breaks before the box.
        if first && flow.forces(s.break_before) {
            flow.pending_break = Some(s.break_before);
        }
        flow.apply_pending_break(self.page_rules);
        // With no room left on a page followed by one of another width, the box starts
        // on that page, at its width.
        if flow.fragmentable
            && flow.placed
            && flow.y + flow.margin.collapsed() >= flow.limit
            && flow.next_page_width(self.page_rules) != flow.geometry.content_width()
        {
            flow.page_break(self.page_rules);
        }
        let resolved = flow.resolved_width;
        self.refresh_widths(flow);
        if flow.resolved_width != resolved {
            // The containing block on this page: the parent's content box, or the page area.
            match flow.stack.last() {
                Some(open) => {
                    if let Some(r) = open.resize {
                        (cb_x, cb_width) = (r.content_x, r.content_width);
                    }
                }
                None => cb_width = flow.geometry.content_width(),
            }
        }
        let h = self.horizontal(id, cb_width, shrink);
        let x = cb_x + h.margin_left;
        let border_box_width = h.border_box();
        if first {
            flow.margin.add(lpa(&s.margin_top, cb_width).unwrap_or(0.0));
            self.clear_floats(flow, &s);
        }

        // A box that avoids breaks inside but is taller than a fragmentainer breaks all
        // the same: balancing counts that against shorter columns.
        // So does a box kept with the next one when both are taller than one.
        // (In a column of a nested multicol cut short by the outer fragmentainer, the
        // content can move on to the next, taller, row.)
        let fragmentainer = flow.geometry.content_height().max(
            flow.columns
                .as_ref()
                .filter(|c| c.inset && flow.pages.len() < c.count)
                .map_or(0.0, |c| c.rest),
        );
        if flow.fragmentable && flow.columns.is_some() && slice.is_none() {
            let page = fragmentainer + 0.01;
            let avoid_inside = !matches!(s.break_inside, BreakInside::Auto);
            let after = next.filter(|&n| self.avoids_break_between(id, n));
            if avoid_inside || after.is_some() {
                let own = self.measure_height(id, cb_width);
                if avoid_inside && own > page {
                    flow.violations += 1;
                }
                if let Some(n) = after {
                    let ns = &self.tree.get(n).style;
                    let start = if ns.monolithic() || !matches!(ns.break_inside, BreakInside::Auto)
                    {
                        self.measure_height(n, cb_width)
                    } else {
                        ns.line_height_px()
                    };
                    if own + start > page {
                        flow.violations += 1;
                    }
                }
            }
        }
        // (Also at the top of a short column: the content can move on to a taller one.
        // Not from the first column: whether the container moves on is decided at its
        // start.)
        let short_column = |flow: &Flow| flow.taller_row().is_some();
        if flow.fragmentable && (flow.placed || short_column(flow)) && slice.is_none() {
            let avoid_inside = !matches!(s.break_inside, BreakInside::Auto);
            // (A block that passes the avoided break on to its last child leaves the
            // choice of a break to its children: the last break before it, the deepest
            // one, is better than one before the whole block.)
            let passed_on = !avoid_inside && self.break_inside_before_end(id, cb_width);
            let avoid_after = !passed_on && next.is_some_and(|n| self.avoids_break_between(id, n));
            if avoid_inside || avoid_after {
                let mut needed = self.measure_height(id, cb_width);
                if avoid_after && let Some(n) = next {
                    needed += self.next_start(n, cb_width);
                }
                let page = fragmentainer;
                // (There is no break between a last child and its parent's end edge.)
                let trailing = if avoid_inside {
                    self.trailing_edges(id, cb_width)
                } else {
                    0.0
                };
                let needed = if needed + trailing <= page {
                    needed + trailing
                } else {
                    needed
                };
                if needed + flow.margin.collapsed() > flow.remaining() && needed <= page {
                    flow.page_break(self.page_rules);
                    // (Past the short columns, to one it fits.)
                    let mut guard = 0;
                    while short_column(flow)
                        && needed + flow.margin.collapsed() > flow.remaining()
                        && guard < 1000
                    {
                        guard += 1;
                        flow.page_break(self.page_rules);
                    }
                }
            }
        }

        if matches!(b.kind, BoxKind::Replaced(_)) {
            let (_, height) = self.replaced_size(id, cb_width);
            let border_box_height =
                height + h.border.top + h.border.bottom + h.padding.top + h.padding.bottom;
            let fragment = |y: f32| Fragment {
                id,
                rect: Rect {
                    x,
                    y,
                    width: border_box_width,
                    height: border_box_height,
                },
                kind: FragmentKind::Box,
                children: Vec::new(),
                continues_before: false,
                continues_after: false,
                repeated: false,
            };
            if flow.fragmentable
                && flow.columns.is_none()
                && border_box_height > flow.geometry.content_height() + 0.01
            {
                // Taller than a page: it starts on a new page and runs on through the
                // next ones.
                if flow.placed {
                    flow.page_break(self.page_rules);
                }
                flow.resolve_margin();
                let top = flow.y;
                self.slice_tall(flow, fragment(top));
                flow.placed = true;
            } else {
                let top = flow.place_monolithic(border_box_height, self.page_rules);
                flow.push_fragment(fragment(top));
            }
            flow.margin
                .add(lpa(&s.margin_bottom, cb_width).unwrap_or(0.0));
            self.after_break(flow, &s);
            return;
        }

        // A monolithic box is laid out without breaks, and moves to the next page
        // whole when it does not fit. Taller than a page, it is sliced across pages
        // like other content (in columns, it overflows).
        if flow.fragmentable && s.monolithic() && slice.is_none() {
            let (_, mut fragment) = self.layout_atomic(id, cb_width);
            let sliced = flow.columns.is_none()
                && fragment.rect.height > flow.geometry.content_height() + 0.01;
            if sliced {
                // Taller than a page: sliced as it is, from where it starts.
                flow.resolve_margin();
                let top = flow.y;
                fragment.translate(x - fragment.rect.x, top - fragment.rect.y);
                self.slice_tall(flow, fragment);
                flow.placed = true;
                flow.margin
                    .add(lpa(&s.margin_bottom, cb_width).unwrap_or(0.0));
                self.after_break(flow, &s);
                return;
            }
            {
                // (Past the short columns of a nested multicol's first row, to the next,
                // taller, row it fits.)
                let h = fragment.rect.height;
                let mut guard = 0;
                while flow.taller_row().is_some_and(|row| h <= row + 0.01)
                    && flow.margin.collapsed() + h > flow.remaining() + 0.01
                    && guard < 1000
                {
                    guard += 1;
                    flow.page_break(self.page_rules);
                }
                let top = flow.place_monolithic(fragment.rect.height, self.page_rules);
                fragment.translate(x - fragment.rect.x, top - fragment.rect.y);
                flow.push_fragment(fragment);
                flow.margin
                    .add(lpa(&s.margin_bottom, cb_width).unwrap_or(0.0));
                self.after_break(flow, &s);
                return;
            }
        }

        let mut top_edge = if first {
            h.border.top + h.padding.top
        } else {
            0.0
        };
        let content_x = x + h.border.left + h.padding.left;
        // The content-box height of a box whose height does not follow its content
        // (with `min-height`, `max-height` as for the used height below).
        let fixed = last
            .then(|| {
                let edges = h.border.top + h.padding.top + h.border.bottom + h.padding.bottom;
                let content = |v: f32| match s.box_sizing {
                    BoxSizing::ContentBox => v,
                    BoxSizing::BorderBox => (v - edges).max(0.0),
                };
                let min = self.used_height(id, &s.min_height).map_or(0.0, content);
                let max = match &s.max_height {
                    MaxSize::Value(l) if !l.has_percentage() => content(l.px),
                    _ => f32::INFINITY,
                };
                match self.used_height(id, &s.height) {
                    Some(v) => Some(content(v).min(max).max(min)),
                    None if max.is_finite() => Some(max.max(min)),
                    None => None,
                }
            })
            .flatten();
        let cloned = s.box_decoration_break == BoxDecorationBreak::Clone;
        let cap = fixed.filter(|_| !cloned);
        // (A cloned box of fixed content height, for the room its bottom edge keeps.)
        let clone_cap = fixed.filter(|_| cloned && s.box_sizing == BoxSizing::ContentBox);
        if let Some(cap) = cap
            && flow.fragmentable
            && first
            && slice.is_none()
            && flow.limit.is_finite()
            && self.overflows_past_break(flow, id, x, cb_width, bfc_root, cap, &h, next)
        {
            return;
        }
        flow.push_open(Open {
            id,
            x,
            width: border_box_width,
            start: None,
            consumed: 0.0,
            continues_before: !first,
            children: Vec::new(),
            resize: (!self.forced_width.contains_key(&id)).then_some(Resize {
                cb_x,
                cb_width,
                shrink,
                content_x,
                content_width: h.content,
            }),
            clone: cloned_edges(&s, &h),
            breaks: 0,
            cap,
            top_edge,
            released: false,
            clone_cap,
        });
        let depth = flow.stack.len() - 1;
        let outer_bfc = bfc_root.then(|| flow.enter_bfc());
        let has_legend = first && self.tree.rendered_legend(id).is_some();
        let mut legend_excess = 0.0;
        if bfc_root || top_edge > 0.0 || has_legend {
            if flow.fragmentable
                && flow.placed
                && flow.y + flow.margin.collapsed() + top_edge > flow.limit
            {
                flow.page_break(self.page_rules);
            }
            flow.resolve_margin();
            // A fieldset's rendered legend sits over its top border, which is as tall
            // as the legend, centered on it (HTML, section 15.3.13).
            match self.tree.rendered_legend(id).filter(|_| first) {
                Some(legend) => {
                    // (The legend is monolithic: it moves whole to the next
                    // fragmentainer when it does not fit.)
                    let mut trial = Flow::unfragmented();
                    self.layout_block(&mut trial, legend, 0.0, h.content, true, None);
                    trial.resolve_margin();
                    let height = trial.y;
                    let page = flow.geometry.content_height();
                    if flow.fragmentable
                        && flow.placed
                        && flow.y + height > flow.limit + 0.01
                        && height <= page + 0.01
                    {
                        flow.page_break(self.page_rules);
                    }
                    let y0 = flow.y;
                    let edge = height.max(h.border.top);
                    let shift = (edge - height) / 2.0;
                    for page in trial.finish() {
                        for mut f in page.fragments {
                            f.translate(content_x, y0 + shift);
                            flow.stack[depth].children.push(f);
                        }
                    }
                    flow.placed = true;
                    flow.y = y0 + edge + h.padding.top;
                    // (A fixed height counts the part of the legend below the border.)
                    let excess = edge - h.border.top;
                    top_edge = edge + h.padding.top;
                    legend_excess = excess;
                    let open = &mut flow.stack[depth];
                    open.cap = open.cap.map(|c| (c - excess).max(0.0));
                    open.clone_cap = open.clone_cap.map(|c| (c - excess).max(0.0));
                    flow.stack[depth].top_edge = edge + h.padding.top;
                }
                None => flow.y += top_edge,
            }
        }

        // Margin boxes are not multi-column containers.
        if multicol::is_multicol(&s) && self.tree.margin_box(id).is_none() {
            self.layout_multicol(flow, id, content_x, h.content);
        } else if self.has_inline_content(id) {
            self.layout_lines(flow, id, content_x, h.content);
        } else {
            let children: Vec<BoxId> = slice
                .as_ref()
                .map_or_else(|| b.children.clone(), |s| s.children.clone());
            let legend = self.tree.rendered_legend(id);
            for (i, &c) in children.iter().enumerate() {
                if legend == Some(c) {
                    continue;
                }
                // On a page with another width, the box takes the width it has there.
                self.refresh_widths(flow);
                let (content_x, content_width) = flow.stack[depth]
                    .resize
                    .map_or((content_x, h.content), |r| (r.content_x, r.content_width));
                let child = self.tree.get(c);
                // The next in-flow sibling; after the last child, the box's own next
                // when the break after it is avoided and nothing (no bottom border or
                // padding) separates the child from it.
                let next = children[i + 1..]
                    .iter()
                    .copied()
                    .find(|&n| !self.tree.get(n).is_out_of_flow())
                    .or_else(|| {
                        let n = next?;
                        let closed = h.border.bottom + h.padding.bottom > 0.0;
                        (!closed && self.avoids_break_between(id, n)).then_some(n)
                    });
                if child.is_out_of_flow() {
                    self.layout_out_of_flow(flow, c, content_x, content_width);
                    continue;
                }
                let root = is_bfc_root(child);
                // Block formatting context roots do not overlap floats.
                let (cx, cw) = if root {
                    flow.beside_floats(content_x, content_width, child.style.clear)
                } else {
                    (content_x, content_width)
                };
                self.layout_block(flow, c, cx, cw, root, next);
            }
        }

        // A block formatting context root contains its floats.
        if let Some(outer) = outer_bfc {
            // Floats of the context that continue in (or moved to) the next
            // fragmentainers: the box goes on there to contain them.
            let mut guard = 0;
            while flow.fragmentable
                && flow
                    .float_rests
                    .iter()
                    .any(|r| r.exclusion && r.bfc == flow.bfc)
                && guard < MAX_FRAGMENTAINERS
            {
                guard += 1;
                flow.resolve_margin();
                flow.y = flow.limit;
                flow.page_break(self.page_rules);
            }
            if let Some(bottom) = flow.active_floats().map(|f| f.bottom).reduce(f32::max) {
                flow.resolve_margin();
                if bottom > flow.y {
                    flow.y = bottom;
                    flow.placed = true;
                }
            }
            flow.exit_bfc(outer);
        }

        // The bottom edge.
        let bottom_edge = if last {
            h.border.bottom + h.padding.bottom
        } else {
            0.0
        };
        // A box split around spanners takes its height in its last part.
        // Size containment: the box is sized as if it had no content.
        let height = self
            .used_height(id, &s.height)
            .or_else(|| s.contain.size.then_some(0.0))
            .filter(|_| last)
            .map(|v| match s.box_sizing {
                BoxSizing::ContentBox => v,
                BoxSizing::BorderBox => (v - top_edge - bottom_edge).max(0.0),
            })
            // (Less what its parts before took.)
            .map(|v| (v - slice.as_ref().map_or(0.0, |s| s.consumed)).max(0.0));
        let min_height = self
            .used_height(id, &s.min_height)
            .filter(|_| last)
            .unwrap_or(0.0);
        let max_height = match &s.max_height {
            MaxSize::Value(l) if !l.has_percentage() => l.px,
            _ => f32::INFINITY,
        };
        // (A multi-column table cell's height is a minimum, and `max-height` does not
        // apply to it: its columns are as tall as their content. Other cells keep their
        // height here: content with percentage heights overflows them.)
        let (height, min_height, max_height) =
            if b.kind == BoxKind::TableCell && multicol::is_multicol(&s) {
                (
                    None,
                    height.map_or(min_height, |h| h.max(min_height)),
                    f32::INFINITY,
                )
            } else {
                (height, min_height, max_height)
            };
        let open = flow
            .stack
            .last()
            .map(|o| (o.start, o.consumed, o.continues_before, o.breaks));
        let (start, consumed, continued, breaks) = open.unwrap_or((None, 0.0, false, 0));
        // A cloned border box's height covers the edges of every fragment.
        let per_break = match flow.stack.last().and_then(|o| o.clone) {
            Some((t, b)) if s.box_sizing == BoxSizing::BorderBox => t + b,
            _ => 0.0,
        };
        let fixes_height = height.is_some() || min_height > 0.0;
        if bfc_root || bottom_edge > 0.0 || fixes_height {
            if start.is_none() {
                flow.break_if_margin_overflows(self.page_rules);
            } else if flow.fragmentable
                && flow.y <= flow.limit
                && flow.y + flow.margin.collapsed() > flow.limit
            {
                // A trailing margin of the content that reaches past the end of the
                // fragmentainer is truncated there (CSS Fragmentation 3, section 5.2).
                flow.margin = Margin {
                    positive: flow.limit - flow.y,
                    negative: 0.0,
                };
            }
            flow.resolve_margin();
        }
        if let Some(start) = start.or(fixes_height.then_some(flow.y)) {
            let clone_top = flow.stack.last().and_then(|o| o.clone).map_or(0.0, |c| c.0);
            let content_top = if continued {
                start + clone_top
            } else {
                start + top_edge
            };
            // (What earlier fragments consumed counts from the box's top, with its top
            // border and padding.)
            // (A cloned box's consumed height leaves its top edges out already.)
            let content_so_far = if continued && clone_top == 0.0 {
                (consumed - top_edge).max(0.0)
            } else {
                consumed
            } + (flow.y - content_top);
            if slice.is_some() && !last {
                self.slice_used.insert(id, content_so_far);
            }
            if b.kind == BoxKind::TableCell && height.is_some() {
                self.cell_content.insert(id, content_so_far);
            }
            let target = match height {
                Some(h) => (h - legend_excess - breaks as f32 * per_break)
                    .max(min_height)
                    .min(max_height.max(min_height)),
                None => content_so_far
                    .max(min_height)
                    .min(max_height.max(min_height)),
            };
            let mut extra = target - content_so_far;
            if extra < 0.0 {
                // Content overflows a fixed or maximum height: the box ends there.
                flow.y += extra;
                extra = 0.0;
            }
            while flow.fragmentable && extra > 0.0 && flow.y + extra > flow.limit + 0.01 {
                // (Nothing is left where monolithic content overflowed past the end.)
                extra -= flow.remaining().max(0.0);
                flow.y = flow.limit;
                flow.page_break(self.page_rules);
                if height.is_some() {
                    extra -= per_break;
                }
            }
            flow.y += extra.max(0.0);
            if extra > 0.0 {
                flow.placed = true;
            }
        }
        if bfc_root || bottom_edge > 0.0 {
            flow.resolve_margin();
            // An end edge that does not fit after the content goes on in the next
            // fragmentainer, whole.
            // (Only after the content box of a box of fixed height.)
            if flow.fragmentable
                && flow.stack.last().is_some_and(|o| o.cap.is_some())
                && bottom_edge > 0.0
                && flow.y > flow.geometry.area_top() + 0.01
                && flow.y + bottom_edge > flow.limit + 0.01
            {
                flow.page_break(self.page_rules);
            }
            flow.y += bottom_edge;
            flow.placed = true;
        }

        let open = flow.pop_open();
        // (A box its margins collapse through is where the content after them starts:
        // CSS 2.1 section 8.3.1. Not in columns, where its end would count as content
        // for the height of the row.)
        let pending = if flow.columns.is_none() {
            flow.margin.collapsed()
        } else {
            0.0
        };
        let start = open.start.unwrap_or(flow.y + pending);
        flow.push_fragment(Fragment {
            id,
            rect: Rect {
                x: open.x,
                y: start,
                width: open.width,
                height: (flow.y - start).max(0.0),
            },
            kind: FragmentKind::Box,
            children: open.children,
            continues_before: open.continues_before,
            continues_after: !last,
            repeated: false,
        });
        if last {
            flow.margin
                .add(lpa(&s.margin_bottom, cb_width).unwrap_or(0.0));
            self.after_break(flow, &s);
        }
    }

    /// Resolves the widths of the open block boxes again when the page area has another
    /// width than the one they were resolved against (pages of different sizes): from
    /// the root down, each box takes the change of its parent's content box. Content
    /// already laid out keeps its width; x stays relative to the first page's area (the
    /// pages are moved to their own left edge afterwards).
    fn refresh_widths(&mut self, flow: &mut Flow) {
        let area = flow.geometry.content_width();
        if !flow.fragmentable || area == flow.resolved_width {
            return;
        }
        let (mut dx, mut dw) = (0.0, area - flow.resolved_width);
        for i in 0..flow.stack.len() {
            let Some(r) = flow.stack[i].resize else {
                (dx, dw) = (0.0, 0.0);
                continue;
            };
            if dx == 0.0 && dw == 0.0 {
                continue;
            }
            let id = flow.stack[i].id;
            let (cb_x, cb_width) = (r.cb_x + dx, (r.cb_width + dw).max(0.0));
            let h = self.horizontal(id, cb_width, r.shrink);
            let x = cb_x + h.margin_left;
            let content_x = x + h.border.left + h.padding.left;
            (dx, dw) = (content_x - r.content_x, h.content - r.content_width);
            let open = &mut flow.stack[i];
            open.x = x;
            open.width = h.border_box();
            open.resize = Some(Resize {
                cb_x,
                cb_width,
                shrink: r.shrink,
                content_x,
                content_width: h.content,
            });
        }
        flow.resolved_width = area;
    }

    /// Moves the flow below the floats an in-flow box clears (CSS 2.1 section 9.5.2):
    /// its border edge goes below them when its hypothetical position is above.
    fn clear_floats(&self, flow: &mut Flow, s: &ComputedStyle) {
        if s.clear == Clear::None
            || s.float != Float::None
            || matches!(s.position, Position::Absolute | Position::Fixed)
        {
            return;
        }
        // Floats that continue in (or moved to) the next fragmentainer: the box clears
        // them there.
        let side = |left: bool| match s.clear {
            Clear::None => false,
            Clear::Left => left,
            Clear::Right => !left,
            Clear::Both => true,
        };
        if flow
            .float_rests
            .iter()
            .any(|r| r.exclusion && r.bfc == flow.bfc && side(r.left))
        {
            flow.y = flow.limit;
            flow.page_break(self.page_rules);
        }
        if let Some(bottom) = flow.clearance(s.clear)
            && bottom > flow.y + flow.margin.collapsed()
        {
            flow.resolve_margin();
            flow.y = bottom;
        }
    }

    /// The forced break before (or after) box `id` in `flow`: its own, or that of its
    /// first (last) in-flow block-level child, which propagates to it.
    fn edge_break(&self, flow: &Flow, id: BoxId, after: bool) -> Option<BreakBetween> {
        let mut b = Some(id);
        while let Some(i) = b {
            let s = &self.tree.get(i).style;
            let v = if after { s.break_after } else { s.break_before };
            if flow.forces(v) {
                return Some(v);
            }
            let mut children = self.tree.get(i).children.iter().copied().filter(|&c| {
                let k = self.tree.get(c);
                !k.is_out_of_flow() && !k.is_inline_level()
            });
            b = if after {
                children.next_back()
            } else {
                children.next()
            };
        }
        None
    }

    /// Whether a forced break separates in-flow block-level descendants of `id`.
    fn forced_break_inside(&self, flow: &Flow, id: BoxId) -> bool {
        let mut stack = vec![id];
        while let Some(i) = stack.pop() {
            for &c in &self.tree.get(i).children {
                let k = self.tree.get(c);
                if k.is_out_of_flow() || k.is_inline_level() {
                    continue;
                }
                if flow.forces(k.style.break_before) || flow.forces(k.style.break_after) {
                    return true;
                }
                stack.push(c);
            }
        }
        false
    }

    fn after_break(&self, flow: &mut Flow, s: &ComputedStyle) {
        if flow.forces(s.break_after) {
            flow.pending_break = Some(s.break_after);
        }
    }

    /// Floats and positioned boxes among the inline content of a box.
    fn inline_out_of_flow(&self, id: BoxId) -> Vec<BoxId> {
        let mut out = Vec::new();
        let mut stack: Vec<BoxId> = self.tree.get(id).children.iter().rev().copied().collect();
        while let Some(c) = stack.pop() {
            let b = self.tree.get(c);
            if b.is_out_of_flow() {
                out.push(c);
            } else if matches!(b.kind, BoxKind::Inline) {
                stack.extend(b.children.iter().rev().copied());
            }
        }
        out
    }

    /// Whether the float `c` among the inline content of `id` comes right after a
    /// forced line break, with nothing but white space and other out-of-flow boxes
    /// after it.
    fn ends_after_line_break(&self, id: BoxId, c: BoxId) -> bool {
        let mut leaves = Vec::new();
        let mut stack: Vec<BoxId> = self.tree.get(id).children.iter().rev().copied().collect();
        while let Some(b) = stack.pop() {
            let bx = self.tree.get(b);
            if matches!(bx.kind, BoxKind::Inline) && !bx.is_out_of_flow() {
                stack.extend(bx.children.iter().rev().copied());
            } else {
                leaves.push(b);
            }
        }
        let blank = |b: BoxId| {
            let bx = self.tree.get(b);
            bx.is_out_of_flow() || matches!(&bx.kind, BoxKind::Text(t) if t.trim().is_empty())
        };
        let Some(at) = leaves.iter().position(|&b| b == c) else {
            return false;
        };
        leaves[at + 1..].iter().all(|&b| blank(b))
            && leaves[..at]
                .iter()
                .rev()
                .find(|&&b| !blank(b))
                .is_some_and(|&b| matches!(self.tree.get(b).kind, BoxKind::LineBreak))
    }

    /// Lays out the inline content of a block container as line boxes.
    fn layout_lines(&mut self, flow: &mut Flow, id: BoxId, x: f32, width: f32) {
        flow.apply_pending_break(self.page_rules);
        // Floats among the inline content are placed with the lines: at the top of the
        // line they start, or below the line they occur in (`float_slot`).
        let out_of_flow = self.inline_out_of_flow(id);
        // (Except one that ends the content right after a forced line break: it goes
        // below that line, after the lines.)
        let mut late = Vec::new();
        let mut inline_floats = Vec::new();
        for &c in &out_of_flow {
            if !matches!(self.tree.get(c).style.float, Float::None | Float::Footnote) {
                if self.ends_after_line_break(id, c) {
                    late.push(c);
                } else {
                    inline_floats.push(c);
                }
            }
        }
        let mut atomics = self.measure_atomics(id, width);
        let sizes: HashMap<BoxId, AtomicSize> =
            atomics.iter().map(|(&a, (size, _))| (a, *size)).collect();
        // Lines beside floats get the band left by them, in paragraph coordinates. The
        // bands are kept, to lay the paragraph out again with the same first lines.
        let origin = flow.y + flow.margin.collapsed();
        let mut bands: Vec<(f32, LineBand)> = Vec::new();
        let mut paragraph = {
            let flow_ref = &*flow;
            let bands = &mut bands;
            let mut space = |top: f32, height: f32| {
                // No room at all: go below the floats, band after band.
                let asked = top;
                let mut top = top;
                let band = loop {
                    let (left, right, next) = flow_ref.band(origin + top, height, x, x + width);
                    let band = LineBand {
                        x: left - x,
                        width: right - left,
                        top,
                        next: next.map(|n| n - origin),
                    };
                    match band.next {
                        Some(next) if band.width < 1.0 && next > top => top = next,
                        _ => break band,
                    }
                };
                bands.push((asked, band));
                band
            };
            let floats = flow.floats_below(origin);
            layout_paragraph_in(
                self.text,
                &self.doc.document,
                self.tree,
                id,
                width,
                &mut |a| atomics.get(&a).map(|(s, _)| *s).unwrap_or_default(),
                if floats { Some(&mut space) } else { None },
            )
        };
        let mut marker = self.outside_marker(id);
        let s = self.tree.get(id).style.clone();
        let orphans = s.orphans.max(1) as usize;
        let widows = s.widows.max(1) as usize;
        // Absolutely positioned boxes among the inline content: their static position
        // is the start of the line they occur in.
        let mut anchors: Vec<(usize, BoxId)> = paragraph
            .out_of_flow
            .iter()
            .copied()
            .filter(|&(_, c)| self.tree.get(c).style.float == Float::None)
            .collect();
        anchors.reverse();

        // (With their outer widths.)
        let mut floats_at: Vec<(usize, BoxId, f32)> = paragraph
            .out_of_flow
            .iter()
            .copied()
            .filter(|(_, c)| inline_floats.contains(c))
            .map(|(at, c)| (at, c, self.layout_atomic(c, width).0.width))
            .collect();
        // (Lines are laid out again from the line before which floats are placed, and
        // on each fragmentainer the paragraph's floats reach.)
        let mut with_floats = flow.floats_below(origin) || !floats_at.is_empty();
        let mut prev_bottom = 0.0;

        let mut lines = paragraph.lines;
        // Lines with nothing on them but collapsible white space and inline boxes
        // without margins, borders or padding are as if absent (CSS 2.1 section 9.4.2).
        if !matches!(self.tree.get(id).kind, BoxKind::Marker { .. }) && self.phantom_lines(id) {
            lines.clear();
        }
        // An outside marker alone (with white space at most), with blocks after it in
        // its list item, goes on the first line of the content that follows.
        let item = self.tree.get(id).parent;
        let alone = marker.is_some()
            && lines.iter().all(|l| l.items.is_empty())
            && item.is_some_and(|i| {
                let children = &self.tree.get(i).children;
                children
                    .iter()
                    .skip_while(|&&c| c != id)
                    .skip(1)
                    .any(|&c| self.has_lines(c))
            });
        if alone {
            lines.clear();
        }
        let n = lines.len();
        if alone
            && marker.is_some()
            && let Some(item) = item
            && self.tree.get(item).children.last() != Some(&id)
        {
            self.pending_marker = marker.take().map(|m| (item, m, None));
        } else if n > 0
            && marker.is_none()
            && let Some((item, m, used)) = &mut self.pending_marker
            && used.is_none_or(|u| u == id)
            && std::iter::successors(Some(id), |&a| self.tree.get(a).parent).any(|a| a == *item)
        {
            *used = Some(id);
            marker = Some(m.clone());
        }
        // Footnotes go with the line of their call: they are laid out now, so that a
        // line is only placed on a page with room for it and its footnotes.
        let footnotes: Vec<(usize, BoxId)> = paragraph
            .out_of_flow
            .iter()
            .copied()
            .filter(|&(_, c)| self.tree.get(c).style.float == Float::Footnote)
            .collect();
        let mut line_notes: Vec<Vec<LineNote>> = (0..n).map(|_| Vec::new()).collect();
        let mut in_place = Vec::new();
        for (at, c) in footnotes {
            if !flow.fragmentable || n == 0 {
                in_place.push(c);
                continue;
            }
            let line = lines
                .iter()
                .position(|l| at < l.text_range.end)
                .unwrap_or(n - 1);
            let note = self.layout_footnote(c, flow.geometry.content_width());
            line_notes[line].push((at, note));
        }
        let heights_of = |line_notes: &[Vec<LineNote>]| -> Vec<f32> {
            line_notes
                .iter()
                .map(|notes| notes.iter().map(|(_, (_, h))| h).sum())
                .collect()
        };
        let mut note_heights = heights_of(&line_notes);
        // The block advance of each line: the gap above it (lines moved below floats)
        // and its height.
        let gaps_of = |lines: &[Line]| -> Vec<f32> {
            let mut bottom = 0.0;
            lines
                .iter()
                .map(|l| {
                    let gap = (l.top - bottom).max(0.0);
                    bottom = l.top + l.height;
                    gap
                })
                .collect()
        };
        let mut gaps = gaps_of(&lines);
        let mut n = n;
        let mut lines = lines.into_iter().peekable();
        // The left edge (from `x`) and width of the lines on each page from where it
        // starts in the paragraph, when pages differ in width.
        let mut segments: Vec<(f32, f32, f32)> = Vec::new();
        let mut current = (0.0, width);
        let mut i = 0;
        let mut first = true;
        // Whether the next line starts a page (its gap is dropped).
        let mut fresh = false;
        let mut sliced = false;
        while i < n {
            flow.apply_pending_break(self.page_rules);
            if !flow.fragmentable {
                flow.resolve_margin();
            }
            // Floats placed before this line.
            let mut relayout = false;
            if !floats_at.is_empty() {
                let due: Vec<BoxId> = floats_at
                    .iter()
                    .filter(|&&(at, _, w)| {
                        float_slot(at, w, lines.clone(), &paragraph.text, &bands, current.1) == 0
                    })
                    .map(|&(_, c, _)| c)
                    .collect();
                if !due.is_empty() {
                    // (They are content of the box: it starts here, with them.)
                    flow.resolve_margin();
                    floats_at.retain(|(_, c, _)| !due.contains(c));
                    for c in due {
                        self.layout_float(flow, c, x + current.0, current.1);
                    }
                    relayout = true;
                }
            }
            // On a new fragmentainer, the lines still to place are laid out again beside
            // its floats, and at its width when it is a page of another width.
            let mut new_band = None;
            if fresh {
                self.refresh_widths(flow);
                new_band = flow
                    .stack
                    .last()
                    .filter(|o| o.id == id)
                    .and_then(|o| o.resize)
                    .map(|r| (r.content_x - x, r.content_width))
                    .filter(|&band| band != current);
                relayout |= with_floats || flow.floats_below(flow.y);
            }
            let mut relaid = false;
            if (relayout || new_band.is_some())
                && let Some(next) = lines.peek()
            {
                with_floats = true;
                let from = prev_bottom;
                let start = next.text_range.start;
                if let Some(band) = new_band {
                    segments.push((from, band.0, band.1));
                }
                let pos = flow.y + flow.margin.collapsed();
                bands.retain(|&(asked, _)| asked < from - 0.01);
                let again = self.paragraph_again(
                    flow,
                    id,
                    x,
                    width,
                    &sizes,
                    &mut bands,
                    &segments,
                    from,
                    pos - from,
                );
                {
                    if again
                        .lines
                        .get(i)
                        .is_some_and(|l| l.text_range.start == start)
                    {
                        relaid = true;
                        if let Some(band) = new_band {
                            current = band;
                        }
                        let mut all = again.lines;
                        gaps = gaps_of(&all);
                        let rest = all.split_off(i);
                        n = i + rest.len();
                        // Footnotes not placed yet go with their new lines.
                        let pending: Vec<_> = line_notes.drain(i..).flatten().collect();
                        line_notes.resize_with(n, Vec::new);
                        for (at, note) in pending {
                            let k = rest
                                .iter()
                                .position(|l| at < l.text_range.end)
                                .unwrap_or(rest.len().saturating_sub(1));
                            line_notes[i + k].push((at, note));
                        }
                        note_heights = heights_of(&line_notes);
                        lines = rest.into_iter().peekable();
                        paragraph.text = again.text;
                    } else if new_band.is_some() {
                        segments.pop();
                    }
                }
            }
            // (A line laid out again on a new fragmentainer keeps the gap above it: it is
            // the room taken by the floats there.)
            let fresh_gap = fresh && !relaid;
            let heights: Vec<f32> = lines
                .clone()
                .enumerate()
                .map(|(k, l)| {
                    l.height
                        + if k == 0 && fresh_gap {
                            0.0
                        } else {
                            gaps[i + k]
                        }
                })
                .collect();
            let mut count = n - i;
            if flow.fragmentable {
                let available = flow.remaining() - flow.margin.collapsed();
                let mut used = 0.0;
                let mut fit = 0;
                let mut pending = 0.0;
                for (k, h) in heights.iter().enumerate() {
                    let notes = note_heights[i + k];
                    let h = h + flow.footnote_cost(pending, notes);
                    pending += notes;
                    if used + h > available + 0.01 {
                        break;
                    }
                    used += h;
                    fit += 1;
                }
                // The end edges of the box (and of the ancestors it ends) follow its last
                // line with no break between: when they do not fit after it, the last
                // line moves on with them.
                if fit == n - i && fit > 0 {
                    // (A multi-column container's edges are outside its columns.)
                    let own = if matches!(s.height, LengthPercentageAuto::Auto)
                        && !multicol::is_multicol(&s)
                    {
                        border_widths(&s).bottom + s.padding_bottom.resolve(width)
                    } else {
                        0.0
                    };
                    let trailing = if own > 0.0 {
                        own + self.trailing_edges(id, width)
                    } else {
                        0.0
                    };
                    if trailing > 0.0
                        && used + trailing > available + 0.01
                        && heights[fit - 1] + trailing <= flow.geometry.content_height() + 0.01
                    {
                        fit -= 1;
                    }
                }
                if fit < n - i {
                    let mut take = fit;
                    if n - i - take < widows {
                        take = (n - i).saturating_sub(widows);
                    }
                    if take < orphans {
                        // Moving every line on gains nothing when they do not fit the
                        // next fragmentainer either: keep `orphans` and give way on
                        // `widows`, which cannot both be honored.
                        let rest: f32 = heights.iter().sum();
                        take = if orphans <= fit && rest > flow.geometry.content_height() + 0.01 {
                            flow.violations += 1;
                            orphans
                        } else {
                            0
                        };
                    }
                    // (At the top of a short column, lines that keep `orphans` in the
                    // next, taller, row move on to it.)
                    let wanted = orphans.min(n - i);
                    // (Not when a worse break is already made in this container:
                    // giving way on `orphans` too costs nothing more.)
                    let taller = take == 0
                        && !flow.placed
                        && flow.violations == 0
                        && !flow
                            .pages
                            .iter()
                            .flat_map(|p| &p.fragments)
                            .any(|f| multicol::avoided(self.tree, f) > 0)
                        && flow
                            .taller_row()
                            .is_some_and(|row| heights[..wanted].iter().sum::<f32>() <= row + 0.01);
                    if take == 0 && !flow.placed && !taller {
                        // Nothing else can be done on an empty page.
                        take = fit.max(1);
                        if take < n - i {
                            flow.violations += 1;
                        }
                    }
                    count = take;
                }
            }
            // The lines up to floats placed below one of them go first.
            let mut float_stop = false;
            if let Some(slot) = floats_at
                .iter()
                .map(|&(at, _, w)| {
                    float_slot(at, w, lines.clone(), &paragraph.text, &bands, current.1)
                })
                .min()
                && slot > 0
                && slot <= count
            {
                count = slot;
                float_stop = true;
            }
            if count == 0 {
                flow.page_break(self.page_rules);
                fresh = true;
                continue;
            }
            flow.resolve_margin();
            for k in 0..count {
                let Some(mut line) = lines.next() else { break };
                if !(k == 0 && fresh_gap) {
                    flow.y += gaps[i + k];
                }
                for (_, (fragments, h)) in std::mem::take(&mut line_notes[i + k]) {
                    flow.add_footnote(fragments, h);
                }
                let y = flow.y;
                let dy = line.top;
                prev_bottom = dy + line.height;
                line.top = 0.0;
                line.baseline -= dy;
                for b in &mut line.inline_boxes {
                    b.y -= dy;
                }
                let mut children = Vec::new();
                for item in &mut line.items {
                    match item {
                        LineItem::Glyphs(run) => run.baseline -= dy,
                        LineItem::Atomic {
                            id: a,
                            x: ax,
                            y: ay,
                            ..
                        } => {
                            *ay -= dy;
                            if let Some((_, mut fragment)) = atomics.remove(a) {
                                fragment.translate(x + *ax, y + *ay);
                                children.push(fragment);
                            }
                        }
                    }
                }
                let text = paragraph
                    .text
                    .get(line.text_range.clone())
                    .unwrap_or_default()
                    .replace(['\u{fffc}', '\u{2060}'], "")
                    .trim_end()
                    .to_owned();
                let rect = Rect {
                    x,
                    y,
                    width: (current.0 + current.1).max(0.0),
                    height: line.height,
                };
                if first && let Some(m) = &marker {
                    let mut m = m.clone();
                    m.rect.x = x - m.rect.width;
                    m.rect.y = y + line.baseline - m.rect.y;
                    flow.push_fragment(m);
                }
                first = false;
                // (Past the end of the last line, after the forced line break that
                // ends it, a box is below it.)
                let last = i + k + 1 == n;
                while let Some(&(at, c)) = anchors.last()
                    && (at < line.text_range.end || last && at <= line.text_range.end)
                {
                    anchors.pop();
                    flow.push_placeholder(c, x, y);
                }
                let height = line.height;
                let fragment = Fragment {
                    id,
                    rect,
                    kind: FragmentKind::Line { line, text },
                    children,
                    continues_before: false,
                    continues_after: false,
                    repeated: false,
                };
                if flow.fragmentable
                    && flow.columns.is_none()
                    && y + height > flow.limit + 0.01
                    && height > flow.geometry.content_height() + 0.01
                {
                    // A line taller than a page is sliced across pages, and the
                    // content after it starts where it ends.
                    self.slice_tall(flow, fragment);
                    sliced = true;
                } else {
                    flow.y += height;
                    flow.push_fragment(fragment);
                }
                flow.placed = true;
            }
            i += count;
            fresh = false;
            if i < n && (std::mem::take(&mut sliced) || float_stop) {
                continue;
            }
            if i < n {
                flow.page_break(self.page_rules);
                fresh = true;
            }
        }
        for (_, c) in anchors.into_iter().rev() {
            let y = flow.y + flow.margin.collapsed();
            flow.push_placeholder(c, x, y);
        }
        for c in in_place {
            self.layout_out_of_flow(flow, c, x, width);
        }
        for (_, c, _) in floats_at {
            self.layout_float(flow, c, x + current.0, current.1);
        }
        for c in late {
            self.layout_float(flow, c, x, width);
        }
        if n == 0
            && let Some(mut m) = marker
        {
            flow.resolve_margin();
            let h = m.rect.height;
            m.rect.x = x - m.rect.width;
            m.rect.y = flow.y;
            flow.push_fragment(m);
            flow.y += h;
            flow.placed = true;
        }
    }

    /// The inline content of `id` laid out again from `from` (in paragraph
    /// coordinates, `delta` above the flow's): above it, lines get the `bands` of the
    /// earlier layouts (or the full `width`), so they break as before; from it, the band
    /// beside the flow's floats, within the last of `segments` (top, left edge, width)
    /// that starts above the line (on pages of another width), or the full width.
    #[allow(clippy::too_many_arguments)]
    fn paragraph_again(
        &mut self,
        flow: &Flow,
        id: BoxId,
        x: f32,
        width: f32,
        sizes: &HashMap<BoxId, AtomicSize>,
        bands: &mut Vec<(f32, LineBand)>,
        segments: &[(f32, f32, f32)],
        from: f32,
        delta: f32,
    ) -> crate::text::Paragraph {
        let widest = segments.iter().map(|s| s.2).fold(width, f32::max);
        let mut space = |asked: f32, height: f32| {
            let segment = segments
                .iter()
                .rev()
                .find(|s| asked >= s.0 - 0.01)
                .map(|&(_, sx, w)| (sx, w));
            if asked < from - 0.01 {
                if let Some(&(_, band)) = bands.iter().find(|(a, _)| (a - asked).abs() < 0.01) {
                    return band;
                }
                let (sx, w) = segment.unwrap_or((0.0, width));
                return LineBand {
                    x: sx,
                    width: w,
                    top: asked,
                    next: None,
                };
            }
            let (sx, w) = segment.unwrap_or((0.0, width));
            let mut top = asked;
            let band = loop {
                let (left, right, next) = flow.band(delta + top, height, x + sx, x + sx + w);
                let band = LineBand {
                    x: left - x,
                    width: right - left,
                    top,
                    next: next.map(|n| n - delta),
                };
                match band.next {
                    Some(next) if band.width < 1.0 && next > top => top = next,
                    _ => break band,
                }
            };
            bands.push((asked, band));
            band
        };
        layout_paragraph_in(
            self.text,
            &self.doc.document,
            self.tree,
            id,
            widest,
            &mut |a| sizes.get(&a).copied().unwrap_or_default(),
            Some(&mut space),
        )
    }

    /// Whether in-flow box `id` or a block inside it has inline content.
    fn has_lines(&self, id: BoxId) -> bool {
        let b = self.tree.get(id);
        !b.is_out_of_flow()
            && (self.has_inline_content(id) || b.children.iter().any(|&c| self.has_lines(c)))
    }

    /// The outside list marker of a block container, laid out as one line. Its
    /// `rect.y` holds the marker's baseline (to align it with the first line) and its
    /// width the marker's advance.
    fn outside_marker(&mut self, id: BoxId) -> Option<Fragment> {
        let marker = self
            .tree
            .get(id)
            .children
            .iter()
            .copied()
            .find(|&c| matches!(self.tree.get(c).kind, BoxKind::Marker { outside: true }))?;
        let p = layout_paragraph(
            self.text,
            &self.doc.document,
            self.tree,
            marker,
            f32::INFINITY,
            &mut |_| AtomicSize::default(),
        );
        let mut line = p.lines.into_iter().next()?;
        let dy = line.top;
        line.top = 0.0;
        line.baseline -= dy;
        for b in &mut line.inline_boxes {
            b.y -= dy;
        }
        for item in &mut line.items {
            if let LineItem::Glyphs(run) = item {
                run.baseline -= dy;
            }
        }
        let text = p.text.trim_end().to_owned();
        // The full advance, including the space after the symbol.
        let advance: f32 = line
            .items
            .iter()
            .map(|i| match i {
                LineItem::Glyphs(run) => run.glyphs.iter().map(|g| g.advance).sum(),
                LineItem::Atomic { width, .. } => *width,
            })
            .sum();
        Some(Fragment {
            id: marker,
            rect: Rect {
                x: 0.0,
                y: line.baseline,
                width: advance,
                height: line.height,
            },
            kind: FragmentKind::Line { line, text },
            children: Vec::new(),
            continues_before: false,
            continues_after: false,
            repeated: false,
        })
    }
}

impl PagedLayout {
    /// A readable outline of the pages and fragments, for tests and debugging.
    /// Coordinates are rounded to whole pixels.
    pub fn dump(&self, doc: &StyledDocument, tree: &BoxTree) -> String {
        let mut out = String::new();
        for (i, page) in self.pages.iter().enumerate() {
            let g = &page.geometry;
            let _ = writeln!(
                out,
                "page {} {}x{}{}",
                i + 1,
                g.width.round(),
                g.height.round(),
                if page.blank { " blank" } else { "" }
            );
            for f in &page.fragments {
                dump_fragment(doc, tree, f, 1, &mut out);
            }
        }
        out
    }
}

fn dump_fragment(
    doc: &StyledDocument,
    tree: &BoxTree,
    f: &Fragment,
    depth: usize,
    out: &mut String,
) {
    let _ = write!(out, "{}", "  ".repeat(depth));
    let r = &f.rect;
    match &f.kind {
        FragmentKind::Line { text, .. } => {
            let _ = write!(out, "Line {text:?}");
        }
        FragmentKind::Placeholder => {
            let _ = write!(out, "Placeholder");
        }
        FragmentKind::ColumnRule { .. } => {
            let _ = write!(out, "ColumnRule");
        }
        FragmentKind::Slice => {
            let _ = write!(out, "Slice");
        }
        FragmentKind::Box => {
            let b = tree.get(f.id);
            let kind = match &b.kind {
                BoxKind::Replaced(_) => "Replaced".to_owned(),
                k => format!("{k:?}"),
            };
            let _ = write!(out, "{kind}");
            if let Some(e) = b.node.and_then(|n| doc.document.element(n)) {
                let _ = write!(out, " {}", e.name.local);
            }
            if b.anonymous {
                let _ = write!(out, " (anonymous)");
            }
        }
    }
    let _ = write!(
        out,
        " {},{} {}x{}",
        r.x.round(),
        r.y.round(),
        r.width.round(),
        r.height.round()
    );
    if f.continues_before {
        let _ = write!(out, " (continued)");
    }
    if f.continues_after {
        let _ = write!(out, " (continues)");
    }
    out.push('\n');
    for c in &f.children {
        dump_fragment(doc, tree, c, depth + 1, out);
    }
}

/// Where a float at text offset `at` of a paragraph, `w` wide, goes among the `lines`
/// still to place: before the line it occurs in when it starts the line or fits beside
/// its content (in the band the line was given, in `bands`, or `width`), else after
/// that line; after them all when it is past their end.
fn float_slot(
    at: usize,
    w: f32,
    lines: impl Iterator<Item = Line>,
    text: &str,
    bands: &[(f32, LineBand)],
    width: f32,
) -> usize {
    let lines: Vec<Line> = lines.collect();
    let count = lines.len();
    for (k, l) in lines.iter().enumerate() {
        // (A float at the end of the last line occurs in it.)
        if at < l.text_range.end || k + 1 == count && at <= l.text_range.end {
            let before = text.get(l.text_range.start.min(at)..at).unwrap_or_default();
            let start = before.chars().all(|c| c.is_whitespace() || c == '\u{2060}');
            let room = bands
                .iter()
                .rev()
                .find(|(_, b)| (b.top - l.top).abs() < 0.01)
                .map_or(width, |(_, b)| b.width);
            return if start || width_before(l, at) + w <= room + 0.01 {
                k
            } else {
                k + 1
            };
        }
    }
    count
}

/// The advance of the content of line `l` before text offset `at` of its paragraph (in
/// visual order: atomic inlines before the first glyph at `at` count).
fn width_before(l: &Line, at: usize) -> f32 {
    let mut width = 0.0;
    for item in &l.items {
        match item {
            LineItem::Glyphs(run) => {
                for g in &run.glyphs {
                    if run.text_range.start + g.cluster.start >= at {
                        return width;
                    }
                    width += g.advance;
                }
            }
            LineItem::Atomic { width: w, .. } => width += w,
        }
    }
    width
}
