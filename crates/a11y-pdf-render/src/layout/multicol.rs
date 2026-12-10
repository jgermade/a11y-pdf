//! Multi-column layout (CSS Multi-column Layout 1): the content of a multi-column
//! container flows through columns, which are fragmentainers like pages. The container's
//! children are laid out in a flow of their own whose pages are the columns; the columns
//! are then placed side by side, in rows that continue on the next pages when the content
//! does not fit on the current one.

use std::collections::HashMap;

use super::{BoxId, Engine, Flow, Fragment, FragmentKind, Page, PageGeometry, Rect};
use crate::boxes::BoxKind;
use crate::style::ComputedStyle;
use crate::style::properties::{
    BorderStyle, BoxSizing, BreakBetween, ColumnFill, ColumnSpan, ColumnWrap, Display,
};
use crate::style::values::Rgba;

/// The columns of a multi-column flow: their width, and the height of the columns of the
/// first row, of the rows after it and of a balanced last row.
#[derive(Debug, Clone, Copy)]
pub(super) struct Columns {
    pub width: f32,
    pub count: usize,
    pub first: f32,
    pub rest: f32,
    /// The height of the columns from this index on (a balanced last row).
    pub last: Option<(usize, f32)>,
    /// Whether the first row starts below the top of the enclosing fragmentainer: the
    /// tops of its columns are not the start of a fragmentainer for content that
    /// would rather move to the next one (as Blink has it).
    pub inset: bool,
}

impl Columns {
    /// The page geometry of column `index`: the column box.
    pub fn geometry(&self, index: usize) -> PageGeometry {
        PageGeometry {
            width: self.width,
            height: if let Some((k, h)) = self.last
                && index >= k
            {
                h
            } else if index < self.count {
                self.first
            } else {
                self.rest
            },
            margin_top: 0.0,
            margin_right: 0.0,
            margin_bottom: 0.0,
            margin_left: 0.0,
            ..PageGeometry::default()
        }
    }
}

/// A column box of a multi-column container, for placing absolutely positioned boxes
/// whose containing block is in the columns: they continue from one column to the next.
#[derive(Debug, Clone, Copy)]
pub(super) struct Region {
    pub container: BoxId,
    /// The page (or the column of an enclosing multi-column flow) of the column.
    pub page: usize,
    /// The column box, as tall as the column's fragmentainer.
    pub rect: Rect,
    /// The offset of the top of the column in the content of the container, laid out as
    /// one tall column.
    pub start: f32,
    /// Whether content past the last column overflows into more columns beside it (the
    /// container has a fixed height or column height, or is inside another
    /// multi-column container).
    pub overflows: bool,
}

/// The content of a multi-column container laid out in columns.
struct ColumnFlow {
    pages: Vec<Page>,
    /// Breaks that violated `orphans` or `widows`.
    violations: u32,
    /// The column boxes of nested multi-column containers, by column.
    regions: Vec<Region>,
    /// Where the content ends in the last column, with the bottom margin of its last
    /// box (not truncated: no break follows it).
    end: f32,
}

/// Whether a style makes a block container a multi-column container.
pub(super) fn is_multicol(s: &ComputedStyle) -> bool {
    (s.column_count.is_some() || s.column_width.is_some() || s.column_height.is_some())
        && matches!(
            s.display,
            Display::Block
                | Display::FlowRoot
                | Display::ListItem
                | Display::InlineBlock
                | Display::TableCell
        )
}

/// The most columns in a row, as browsers limit them.
const MAX_COLUMNS: usize = 1000;

/// The number and width of the columns (section 3.4): `available` is the container's
/// content width.
pub(super) fn column_box(
    count: Option<u32>,
    width: Option<f32>,
    gap: f32,
    available: f32,
) -> (usize, f32) {
    // A column is at least 1px wide (section 3.1); there are at most `MAX_COLUMNS`.
    let fit = |w: f32| {
        ((available + gap) / (w.max(1.0) + gap))
            .floor()
            .clamp(1.0, MAX_COLUMNS as f32) as usize
    };
    let n = match (count, width) {
        (Some(n), None) => n.max(1) as usize,
        (None, Some(w)) => fit(w),
        (Some(n), Some(w)) => (n.max(1) as usize).min(fit(w)),
        (None, None) => 1,
    }
    .min(MAX_COLUMNS);
    let w = ((available + gap) / n as f32 - gap).max(0.0);
    (n, w)
}

/// What a column set lays out: the inline content of the container, or a run of its
/// children.
#[derive(Clone, Copy)]
enum Content<'a> {
    Inline,
    Blocks(&'a [BoxId]),
}

/// A part of a box split around spanners: the children it lays out, and whether it
/// has the box's top and bottom edges.
#[derive(Debug, Clone)]
pub(super) struct Slice {
    pub children: Vec<BoxId>,
    pub first: bool,
    pub last: bool,
    /// The content height of the box laid out in the parts before this one.
    pub consumed: f32,
}

/// The content of a multi-column container in document order, for finding spanners.
enum Token {
    /// A box with a spanner among its descendants: its children follow, then `Close`.
    Open(BoxId),
    Close(BoxId),
    Leaf(BoxId),
    Spanner(BoxId),
}

/// A column set (its children, and the slices of the boxes split around spanners), or a
/// spanner.
enum Part {
    Set(Vec<BoxId>, HashMap<BoxId, Slice>),
    Spanner(BoxId),
}

/// The columns of a multi-column container, shared by its column sets.
#[derive(Clone, Copy)]
struct ColumnSet {
    id: BoxId,
    content_x: f32,
    width: f32,
    gap: f32,
    count: usize,
    /// The fixed or maximum content height.
    limit: Option<f32>,
    /// The fixed content height.
    fixed: Option<f32>,
    rule: Option<(f32, BorderStyle, Rgba)>,
    /// `column-height`, and whether rows of columns wrap inside the container
    /// (`column-wrap`), `row-gap` apart.
    column_height: Option<f32>,
    wrap: bool,
    row_gap: f32,
}

impl Engine<'_> {
    /// Lays out the content of multi-column container `id` (its content box at
    /// `content_x`, `content_width` wide) at the current position of `flow`: column sets,
    /// separated by the children that span all the columns (`column-span: all`).
    pub(super) fn layout_multicol(
        &mut self,
        flow: &mut Flow,
        id: BoxId,
        content_x: f32,
        content_width: f32,
    ) {
        let s = self.tree.get(id).style.clone();
        let gap = s
            .column_gap
            .map_or(s.font_size, |g| g.resolve(content_width));
        let (count, width) = column_box(s.column_count, s.column_width, gap, content_width);
        // The content height the container may have, if it is fixed.
        let edges = |s: &ComputedStyle| {
            let b = super::border_widths(s);
            let p = super::paddings(s, content_width);
            b.top + b.bottom + p.top + p.bottom
        };
        let fixed = super::definite_height(&s.height).map(|h| match s.box_sizing {
            BoxSizing::ContentBox => h,
            BoxSizing::BorderBox => (h - edges(&s)).max(0.0),
        });
        let max = match &s.max_height {
            crate::style::values::MaxSize::Value(l) if !l.has_percentage() => {
                Some(match s.box_sizing {
                    BoxSizing::ContentBox => l.px,
                    BoxSizing::BorderBox => (l.px - edges(&s)).max(0.0),
                })
            }
            _ => None,
        };
        // (Sized from outside, as a flexed or stretched flex item.)
        let fixed = self.forced_basis.get(&id).copied().or(fixed);
        // `min-height` wins over both.
        let min = super::definite_height(&s.min_height).map(|h| match s.box_sizing {
            BoxSizing::ContentBox => h,
            BoxSizing::BorderBox => (h - edges(&s)).max(0.0),
        });
        let limit = fixed
            .map_or(max, |f| Some(max.map_or(f, |m| f.min(m))))
            .map(|l| min.map_or(l, |m| l.max(m)));
        // (A table cell's height is a minimum, and `max-height` does not apply to it:
        // its columns take the height of their content.)
        let (fixed, limit) = if s.display == Display::TableCell {
            (None, None)
        } else {
            (fixed, limit)
        };
        let rule = (s.column_rule_style != BorderStyle::None
            && s.column_rule_style != BorderStyle::Hidden
            && s.column_rule_width > 0.0)
            .then(|| {
                (
                    s.column_rule_width,
                    s.column_rule_style,
                    s.column_rule_color.unwrap_or(s.color),
                )
            });
        let mut set = ColumnSet {
            id,
            content_x,
            width,
            gap,
            count,
            limit,
            fixed,
            rule,
            // Wrapping rows without a `column-height` are as tall as the container.
            column_height: s.column_height.or(if s.column_wrap == ColumnWrap::Wrap {
                limit
            } else {
                None
            }),
            wrap: match s.column_wrap {
                ColumnWrap::Wrap => true,
                ColumnWrap::Nowrap => false,
                ColumnWrap::Auto => s.column_height.is_some(),
            },
            row_gap: s.row_gap.resolve(content_width),
        };
        // `column-fill: auto` fills the columns in turn, also with an auto height: the
        // columns are then as tall as the room left on the page (or unbounded).
        let balance = s.column_fill != ColumnFill::Auto;
        let mut start = 0.0;
        if self.has_inline_content(id) {
            self.column_set(flow, &set, Content::Inline, balance, &mut start);
            return;
        }
        let parts = self.column_parts(id);
        if let [Part::Set(items, slices)] = parts.as_slice()
            && slices.is_empty()
        {
            self.column_set(flow, &set, Content::Blocks(items), balance, &mut start);
            return;
        }
        // With spanners, the column sets take the height of their content; those before
        // a spanner are balanced (section 7.1). The last set of a container of fixed
        // height gets the height left (filled with `column-fill: auto`).
        let limit = set.limit;
        set.limit = None;
        set.fixed = None;
        flow.resolve_margin();
        let (top, top_page) = (flow.y, flow.pages.len());
        let n = parts.len();
        // (Laid out afresh: earlier layouts of the container, as trials, took nothing.)
        for part in &parts {
            if let Part::Set(_, slices) = part {
                for k in slices.keys() {
                    self.slice_consumed.remove(k);
                    self.slice_used.remove(k);
                }
            }
        }
        for (i, part) in parts.into_iter().enumerate() {
            match part {
                Part::Set(items, slices) => {
                    let keys: Vec<BoxId> = slices.keys().copied().collect();
                    let mut slices = slices;
                    for (k, sl) in &mut slices {
                        sl.consumed = self.slice_consumed.get(k).copied().unwrap_or(0.0);
                    }
                    self.slices.extend(slices);
                    let balance = balance || i + 1 < n;
                    // With a `column-height`, rows after a spanner keep to the rows of
                    // the container: they start at the next one below it.
                    if let Some(h) = set.column_height
                        && set.wrap
                        && i > 0
                        && flow.pages.len() == top_page
                    {
                        let pitch = h + set.row_gap;
                        if pitch > 0.0 {
                            let k = ((flow.y - top) / pitch - 0.001).ceil().max(0.0);
                            flow.y = flow.y.max(top + k * pitch);
                        }
                    }
                    let set = match limit {
                        // (The last set of a container of fixed height, balanced or
                        // not, gets the height left: what does not fit overflows to
                        // the side.)
                        Some(l) if i + 1 == n && flow.pages.len() == top_page => ColumnSet {
                            limit: Some((l - (flow.y - top)).max(0.0)),
                            ..set
                        },
                        _ => set,
                    };
                    self.column_set(flow, &set, Content::Blocks(&items), balance, &mut start);
                    for k in keys {
                        self.slices.remove(&k);
                        // What the box took in this part, for its height in the next.
                        if let Some(u) = self.slice_used.remove(&k) {
                            *self.slice_consumed.entry(k).or_default() += u;
                        }
                    }
                }
                Part::Spanner(c) => {
                    self.layout_block(flow, c, content_x, content_width, true, None);
                }
            }
        }
    }

    /// Whether `c` spans all the columns of the multi-column container it is in.
    fn is_spanner(&self, c: BoxId) -> bool {
        let b = self.tree.get(c);
        !b.is_out_of_flow() && !b.is_inline_level() && b.style.column_span == ColumnSpan::All
    }

    /// Whether block `c` has a spanner among its descendants in the same block
    /// formatting context.
    fn holds_spanner(&self, c: BoxId) -> bool {
        let b = self.tree.get(c);
        b.kind == BoxKind::Block
            && !b.is_out_of_flow()
            && !b.is_inline_level()
            && !super::is_bfc_root(b)
            // (Nor inside a containing block for fixed-position boxes: a transform or a
            // filter.)
            && !b.style.contains_fixed()
            && !self.has_inline_content(c)
            && b.children
                .iter()
                .any(|&k| self.is_spanner(k) || self.holds_spanner(k))
    }

    fn span_tokens(&self, c: BoxId, out: &mut Vec<Token>) {
        if self.is_spanner(c) {
            out.push(Token::Spanner(c));
        } else if self.holds_spanner(c) {
            out.push(Token::Open(c));
            for &k in &self.tree.get(c).children {
                self.span_tokens(k, out);
            }
            out.push(Token::Close(c));
        } else {
            out.push(Token::Leaf(c));
        }
    }

    /// The content of multi-column container `id` (with block children) as column sets
    /// and spanners. A box with a spanner among its descendants is split around it: each
    /// part lays out some of its children ([`Slice`]).
    fn column_parts(&self, id: BoxId) -> Vec<Part> {
        let mut tokens = Vec::new();
        for &c in &self.tree.get(id).children {
            self.span_tokens(c, &mut tokens);
        }
        fn add(
            open: &[BoxId],
            items: &mut Vec<BoxId>,
            slices: &mut HashMap<BoxId, Slice>,
            b: BoxId,
        ) {
            match open.last() {
                Some(p) => slices.get_mut(p).expect("open slice").children.push(b),
                None => items.push(b),
            }
        }
        let mut parts = Vec::new();
        let mut open: Vec<BoxId> = Vec::new();
        let mut items = Vec::new();
        let mut slices: HashMap<BoxId, Slice> = HashMap::new();
        let mut content = false;
        for token in tokens {
            match token {
                Token::Open(b) => {
                    add(&open, &mut items, &mut slices, b);
                    slices.insert(
                        b,
                        Slice {
                            children: Vec::new(),
                            first: true,
                            last: false,
                            consumed: 0.0,
                        },
                    );
                    open.push(b);
                    content = true;
                }
                Token::Leaf(c) => {
                    add(&open, &mut items, &mut slices, c);
                    content = true;
                }
                Token::Close(b) => {
                    if let Some(s) = slices.get_mut(&b) {
                        s.last = true;
                    }
                    open.pop();
                    content = true;
                }
                Token::Spanner(c) => {
                    if content {
                        parts.push(Part::Set(
                            std::mem::take(&mut items),
                            std::mem::take(&mut slices),
                        ));
                    }
                    items.clear();
                    slices.clear();
                    parts.push(Part::Spanner(c));
                    content = false;
                    // The boxes around the spanner continue after it.
                    for d in 0..open.len() {
                        add(&open[..d], &mut items, &mut slices, open[d]);
                        slices.insert(
                            open[d],
                            Slice {
                                children: Vec::new(),
                                first: false,
                                last: false,
                                consumed: 0.0,
                            },
                        );
                    }
                }
            }
        }
        if content {
            parts.push(Part::Set(items, slices));
        }
        parts
    }

    /// Takes one of the document's trial layouts for balancing columns; false when
    /// none are left.
    fn take_trial(&mut self) -> bool {
        let left = self.balance_trials > 0;
        self.balance_trials = self.balance_trials.saturating_sub(1);
        left
    }

    /// Lays out one column set at the current position of `flow`. `start` is the offset
    /// of its content in the container's content laid out as one column.
    fn column_set(
        &mut self,
        flow: &mut Flow,
        set: &ColumnSet,
        content: Content,
        balance: bool,
        start: &mut f32,
    ) {
        let ColumnSet {
            id,
            content_x,
            width,
            gap,
            count,
            limit,
            fixed,
            rule,
            column_height,
            wrap,
            row_gap,
        } = *set;
        flow.resolve_margin();
        // The room left on this page, and on the pages after it.
        let (room, page) = if flow.fragmentable && flow.columns.is_none() {
            (
                (flow.limit - flow.y).max(0.0),
                flow.next_page_height(self.page_rules),
            )
        } else if let Some(c) = &flow.columns {
            ((flow.limit - flow.y).max(0.0), c.rest)
        } else {
            (f32::INFINITY, f32::INFINITY)
        };
        let first = limit.map_or(room, |l| l.min(room));
        // With a fixed height that fits on the page, the columns that do not fit in the
        // row overflow to the side, all as tall as the first; otherwise, rows continue
        // on the next pages.
        let one_row =
            limit.is_some() && first <= room && flow.columns.is_none() || !flow.fragmentable;
        let page = if one_row { first } else { page };
        // With a `column-height`, every column has it (at most a page); the rows wrap
        // inside the container or overflow to the side.
        let column_height = column_height.map(|h| {
            if flow.fragmentable {
                h.min(page.max(1.0))
            } else {
                h
            }
        });
        let (first, page, mut one_row) = match column_height {
            Some(h) => (h, h, !wrap),
            None => (first, page, one_row),
        };

        // Columns of the height `first`, then `page`.
        let mut columns = Columns {
            width,
            count,
            first,
            rest: page,
            last: None,
            inset: flow.fragmentable
                && flow.limit.is_finite()
                && column_height.is_none()
                && first < page - 0.01
                && flow.y > flow.geometry.area_top() + 0.01,
        };
        let ColumnFlow {
            mut pages,
            violations,
            mut regions,
            mut end,
        } = self.column_pages(id, content, columns);

        // Not even the content of the first column fits in the room left here (it
        // cannot break): the columns start in the next fragmentainer.
        if flow.fragmentable
            && flow.limit.is_finite()
            && column_height.is_none()
            && first < page - 0.01
            && flow.y > flow.geometry.area_top() + 0.01
            && (pages
                .first()
                .is_some_and(|p| content_bottom(std::slice::from_ref(p)) > first + 0.01)
                // Nothing at all in the first row: its content was all pushed on.
                || pages.len() > count
                    && pages[..count].iter().all(|p| content_bottom(std::slice::from_ref(p)) <= 0.01)
                // Breaking inside here goes against `orphans`, `widows` or
                // `break-inside: avoid` more than in a whole fragmentainer: the break
                // before the container is the better one.
                || violations > 0
                    && !matches!(
                        self.tree.get(id).style.break_before,
                        BreakBetween::Avoid | BreakBetween::AvoidColumn | BreakBetween::AvoidPage
                    )
                    && self.take_trial()
                    && self
                        .column_pages(
                            id,
                            content,
                            Columns {
                                first: page,
                                inset: false,
                                ..columns
                            },
                        )
                        .violations
                        < violations)
        {
            // (The container, with nothing placed yet, starts there too.)
            flow.page_break(self.page_rules);
            return self.column_set(flow, set, content, balance, start);
        }
        if balance
            && !one_row
            && pages.len() > count
            && column_height.is_none()
            && self.take_trial()
        {
            // Forced breaks make more columns than a row has, their content fitting
            // here: the extra columns overflow to the side, in one row.
            let tall = Columns {
                first: f32::INFINITY,
                rest: f32::INFINITY,
                ..columns
            };
            let laid = self.column_pages(id, content, tall);
            let h = content_bottom(&laid.pages).max(laid.end);
            if laid.pages.len() > count && h <= first + 0.01 {
                one_row = true;
                columns = Columns {
                    first: h,
                    rest: h,
                    ..columns
                };
                pages = laid.pages;
                regions = laid.regions;
                end = laid.end;
            }
        }
        // How far down the balanced columns the absolutely positioned boxes in them go.
        let mut oof = 0.0f32;
        if balance && (pages.len() <= count || !one_row) && self.take_trial() {
            // Balancing the last row (the only one, or the one on the last page): the
            // lowest height at which its content still fits in its columns. The rows
            // before it are full.
            let k = if pages.len() <= count {
                0
            } else {
                (pages.len() - 1) / count * count
            };
            let tallest = columns.geometry(k).height;
            let tallest = if tallest.is_finite() {
                tallest
            } else {
                // Unconstrained: one column holds everything.
                let one = Columns {
                    count: 1,
                    first: f32::INFINITY,
                    ..columns
                };
                let laid = self.column_pages(id, content, one);
                content_bottom(&laid.pages).max(laid.end).max(self.oof_end(
                    id,
                    &laid.pages,
                    f32::INFINITY,
                ))
            };
            let with = |h: f32| {
                if k == 0 {
                    Columns {
                        first: h,
                        // (Balanced columns shorter than the room left are not cut
                        // short by the outer fragmentainer.)
                        inset: columns.inset && h >= columns.first - 0.01,
                        ..columns
                    }
                } else {
                    Columns {
                        last: Some((k, h)),
                        ..columns
                    }
                }
            };
            let (mut lo, mut hi) = (0.0f32, tallest);
            // Close enough that the boxes that end at the balanced height are not split.
            for _ in 0..32 {
                if hi - lo < 0.005 {
                    break;
                }
                // Out of trials: `hi` fits.
                if !self.take_trial() {
                    break;
                }
                let mid = (lo + hi) / 2.0;
                // Shorter columns must not break more lines against `orphans`
                // and `widows` than the tallest.
                let trial = self.column_pages(id, content, with(mid));
                if trial.pages.len() <= k + count
                    && trial.violations <= violations
                    && (k > 0 || self.oof_end(id, &trial.pages, mid) <= count as f32 * mid + 0.01)
                {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            // (A whole height close by that fits too: the bisection's imprecision would
            // leave slivers of the heights after it.)
            let round = hi.round();
            if (hi - round).abs() < 0.01 && self.take_trial() {
                let trial = self.column_pages(id, content, with(round));
                if trial.pages.len() <= k + count
                    && trial.violations <= violations
                    && (k > 0
                        || self.oof_end(id, &trial.pages, round) <= count as f32 * round + 0.01)
                {
                    hi = round;
                }
            }
            columns = with(hi);
            let laid = self.column_pages(id, content, columns);
            if k == 0 {
                oof = self.oof_end(id, &laid.pages, hi).min(hi);
            }
            pages = laid.pages;
            regions = laid.regions;
            end = laid.end;
        }

        // The columns absolutely positioned boxes in the content reach into: column
        // rules are drawn between them too.
        // (With how far down the columns of the last row they go, for the rules' height.)
        let (oof_columns, oof_rule) = match rule {
            Some(_) if column_height.is_none() => {
                let h = columns.geometry(1).height;
                if h.is_finite() && h > 0.0 {
                    let end = self.oof_end(id, &pages, h);
                    let n = (end / h - 0.01).ceil().max(0.0) as usize;
                    let rows_before = n.saturating_sub(1) / count.max(1);
                    (n, (end - (rows_before * count) as f32 * h).clamp(0.0, h))
                } else {
                    (0, 0.0)
                }
            }
            _ => (0, 0.0),
        };
        let rows: Vec<Vec<Page>> = if one_row {
            vec![pages]
        } else {
            let mut rows = Vec::new();
            let mut pages = pages.into_iter().peekable();
            while pages.peek().is_some() {
                rows.push(pages.by_ref().take(count).collect());
            }
            rows
        };
        let last = rows.len().saturating_sub(1);
        // The regions of nested containers, by the column they are in.
        let mut nested: HashMap<usize, Vec<Region>> = HashMap::new();
        for g in regions {
            nested.entry(g.page).or_default().push(g);
        }
        let mut index = 0;
        for (r, row) in rows.into_iter().enumerate() {
            if let Some(h) = column_height {
                // Rows wrap inside the container, on the next page when they do not fit.
                if r > 0 {
                    flow.y += row_gap;
                }
                if flow.fragmentable
                    && flow.y + h > flow.limit + 0.01
                    && (r > 0 || flow.y > flow.geometry.area_top() + 0.01)
                {
                    flow.y = flow.limit;
                    flow.page_break(self.page_rules);
                }
            } else if r > 0 {
                flow.y = flow.limit;
                flow.page_break(self.page_rules);
            }
            let top = flow.y;
            // The last row is as tall as its tallest column (a fixed height is applied
            // by the container); the others fill their page.
            // With a `column-height`, every row has it.
            let height = if let Some(h) = column_height {
                h
            } else if r == last
                && (balance || row.len() < 2 || !columns.geometry(r * count).height.is_finite())
            {
                content_bottom(&row)
                    .max(end)
                    .max(if r == 0 { oof } else { 0.0 })
            } else if r == last {
                // (Filled in turn, content that went on past the first column filled
                // it: the row is as tall as its columns.)
                let h = columns.geometry(r * count).height;
                content_bottom(&row).max(end).max(h)
            } else {
                columns.geometry(r * count).height
            };
            let rule_height = match fixed {
                Some(f) if r == 0 && r == last => height.max(f),
                _ => height,
            };
            // (Not past the fragmentainer: the container continues in the next one,
            // without columns there.)
            let rule_height = if flow.fragmentable && flow.limit.is_finite() {
                rule_height.min((flow.limit - top).max(height))
            } else {
                rule_height
            };
            let used = row
                .len()
                .max(oof_columns.saturating_sub(r * count).min(count));
            // (The rules of a row the boxes reach past its content go as far as they do.)
            let rule_height = if oof_columns > r * count {
                let reach = if oof_columns > (r + 1) * count {
                    columns.geometry(r * count).height
                } else {
                    oof_rule
                };
                rule_height.max(reach)
            } else {
                rule_height
            };
            let page_index = flow.pages.len();
            for (i, column) in row.into_iter().enumerate() {
                let x = content_x + i as f32 * (width + gap);
                for mut f in column.fragments {
                    f.translate(x, top);
                    flow.push_fragment(f);
                }
                // The regions of nested containers move with their column.
                for mut region in nested.remove(&index).unwrap_or_default() {
                    region.page = page_index;
                    region.rect.x += x;
                    region.rect.y += top;
                    flow.regions.push(region);
                }
                index += 1;
            }
            // The column boxes of the row, empty ones included: absolutely positioned
            // boxes may continue into them.
            for i in 0..used.max(count) {
                let tall = columns.geometry(r * count + i).height;
                flow.regions.push(Region {
                    container: id,
                    page: page_index,
                    rect: Rect {
                        x: content_x + i as f32 * (width + gap),
                        y: top,
                        width,
                        height: tall,
                    },
                    start: *start,
                    overflows: limit.is_some() || column_height.is_some() || flow.columns.is_some(),
                });
                *start += tall;
            }
            if let Some((w, style, color)) = rule {
                // Between columns that both have content.
                for i in 1..used {
                    let x = content_x + i as f32 * (width + gap) - gap / 2.0;
                    flow.push_fragment(Fragment {
                        id,
                        rect: Rect {
                            x: x - w / 2.0,
                            y: top,
                            width: w,
                            height: rule_height,
                        },
                        kind: FragmentKind::ColumnRule { color, style },
                        children: Vec::new(),
                        continues_before: false,
                        continues_after: false,
                        repeated: false,
                    });
                }
            }
            flow.y = top + height;
            flow.placed = true;
        }
    }

    /// The columns of `content` of `id`: laid out in a flow whose pages are columns of
    /// `columns`, with the number of breaks that violated `orphans` or `widows`.
    /// The end, in the content of multi-column container `id` laid out in `pages`
    /// (columns of height `h`), of the absolutely positioned boxes whose containing
    /// block is inside it: they flow through its columns too, and balancing makes room
    /// for them (CSS Positioned Layout 3, section 4.3).
    fn oof_end(&mut self, id: BoxId, pages: &[Page], h: f32) -> f32 {
        let mut found = Vec::new();
        for (i, p) in pages.iter().enumerate() {
            for f in &p.fragments {
                placeholders(f, i, &mut found);
            }
        }
        let offset = |i: usize| if i == 0 { 0.0 } else { i as f32 * h };
        let mut end = 0.0f32;
        for (i, b, x, y) in found {
            let Some(c) = self.containing_box(b) else {
                continue;
            };
            if c == id || !self.descends_from(c, id) {
                continue;
            }
            let Some((j, cb)) = pages.iter().enumerate().find_map(|(j, p)| {
                p.fragments
                    .iter()
                    .find_map(|f| find_box(f, c))
                    .map(|r| (j, r))
            }) else {
                continue;
            };
            let tall: f32 = pages
                .iter()
                .flat_map(|p| &p.fragments)
                .map(|f| box_heights(f, c))
                .sum();
            let border = super::border_widths(&self.tree.get(c).style);
            let cb = Rect {
                x: cb.x + border.left,
                y: cb.y + border.top,
                width: (cb.width - border.left - border.right).max(0.0),
                height: (tall.max(cb.height) - border.top - border.bottom).max(0.0),
            };
            let f = self.place_absolute(b, cb, (x, y));
            let s = &self.tree.get(b).style;
            let vertical_static = matches!(s.top, crate::style::values::LengthPercentageAuto::Auto)
                && matches!(s.bottom, crate::style::values::LengthPercentageAuto::Auto);
            let top = if vertical_static {
                offset(i) + f.rect.y
            } else {
                offset(j) + f.rect.y
            };
            end = end.max(top + (self.nested_extent(&f) - f.rect.y));
        }
        end
    }

    /// The bottom of a placed absolutely positioned box with the absolutely positioned
    /// boxes inside it whose containing block it is (or is in it).
    fn nested_extent(&mut self, f: &Fragment) -> f32 {
        let mut found = Vec::new();
        for c in &f.children {
            placeholders(c, 0, &mut found);
        }
        let mut end = f.rect.y + f.rect.height;
        for (_, b, x, y) in found {
            let Some(c) = self.containing_box(b) else {
                continue;
            };
            let Some(cb) = find_box(f, c) else {
                continue;
            };
            let g = self.place_absolute(b, cb, (x, y));
            end = end.max(self.nested_extent(&g));
        }
        end
    }

    /// Whether box `b` is `ancestor` or inside it.
    fn descends_from(&self, b: BoxId, ancestor: BoxId) -> bool {
        let mut cur = Some(b);
        while let Some(c) = cur {
            if c == ancestor {
                return true;
            }
            cur = self.tree.get(c).parent;
        }
        false
    }

    fn column_pages(&mut self, id: BoxId, content: Content, columns: Columns) -> ColumnFlow {
        let mut flow = Flow::new(columns.geometry(0), true);
        flow.tree = Some(self.tree);
        flow.columns = Some(columns);
        let width = columns.width;
        match content {
            Content::Inline => self.layout_lines(&mut flow, id, 0.0, width),
            Content::Blocks(children) => {
                for (i, &c) in children.iter().enumerate() {
                    let child = self.tree.get(c);
                    if child.is_out_of_flow() {
                        self.layout_out_of_flow(&mut flow, c, 0.0, width);
                        continue;
                    }
                    let root = super::is_bfc_root(child);
                    let (cx, cw) = if root {
                        flow.beside_floats(0.0, width, child.style.clear)
                    } else {
                        (0.0, width)
                    };
                    let next = children.get(i + 1).copied();
                    self.layout_block(&mut flow, c, cx, cw, root, next);
                }
            }
        }
        flow.resolve_margin();
        // Floats that continue past the content take the next columns.
        let mut guard = 0;
        while !flow.float_rests.is_empty() && guard < 1000 {
            guard += 1;
            flow.page_break(&[]);
        }
        let mut violations = flow.violations;
        let regions = std::mem::take(&mut flow.regions);
        let (end, end_page) = (flow.y, flow.pages.len());
        let mut pages = flow.finish();
        // Breaks inside boxes that avoid them count against the balanced height too.
        violations += pages
            .iter()
            .flat_map(|p| &p.fragments)
            .map(|f| avoided(self.tree, f))
            .sum::<u32>();
        // Content that overflows a box that clips it, past the end of the box, takes no
        // columns: the box ended in an earlier one.
        for p in &mut pages {
            drop_clipped(self.tree, &mut p.fragments);
        }
        while pages.len() > 1 && pages.last().is_some_and(|p| p.fragments.is_empty()) {
            pages.pop();
        }
        // (Not in the parts of a container with spanners: the margins next to a spanner
        // go with it.)
        let end = if pages.len() == end_page + 1 && self.slices.is_empty() {
            end
        } else {
            0.0
        };
        ColumnFlow {
            pages,
            violations,
            regions,
            end,
        }
    }
}

/// The breaks inside boxes that avoid them, in `f` and its descendants.
pub(super) fn avoided(tree: &crate::boxes::BoxTree, f: &Fragment) -> u32 {
    let own = u32::from(
        matches!(f.kind, FragmentKind::Box)
            && f.continues_after
            && !matches!(
                tree.get(f.id).style.break_inside,
                crate::style::properties::BreakInside::Auto
            ),
    );
    own + f.children.iter().map(|c| avoided(tree, c)).sum::<u32>()
}

/// Removes the fragments of boxes that clip their overflow in the block direction
/// after the box has ended (empty continuations holding only overflow).
fn drop_clipped(tree: &crate::boxes::BoxTree, fragments: &mut Vec<Fragment>) {
    fragments.retain(|f| {
        let s = &tree.get(f.id).style;
        // (An auto height grows with the overflow of its children: a continuation
        // that holds only ended children is overflow too.)
        let only_overflow = f.rect.height < 0.01
            || !f.children.is_empty()
                && f.children.iter().all(|c| {
                    matches!(c.kind, FragmentKind::Box)
                        && c.continues_before
                        && c.rect.height < 0.01
                });
        !(matches!(f.kind, FragmentKind::Box)
            && f.continues_before
            && only_overflow
            && (s.overflow_y.clips() || s.contain.paint))
    });
    for f in fragments.iter_mut() {
        drop_clipped(tree, &mut f.children);
    }
}

/// The placeholders of absolutely positioned boxes in `f`, with the column `i`.
fn placeholders(f: &Fragment, i: usize, out: &mut Vec<(usize, BoxId, f32, f32)>) {
    if matches!(f.kind, FragmentKind::Placeholder) {
        out.push((i, f.id, f.rect.x, f.rect.y));
    }
    for c in &f.children {
        placeholders(c, i, out);
    }
}

/// The first box fragment of `id` in `f`.
fn find_box(f: &Fragment, id: BoxId) -> Option<Rect> {
    if f.id == id && matches!(f.kind, FragmentKind::Box) {
        return Some(f.rect);
    }
    f.children.iter().find_map(|c| find_box(c, id))
}

/// The total height of the box fragments of `id` in `f`.
fn box_heights(f: &Fragment, id: BoxId) -> f32 {
    if f.id == id && matches!(f.kind, FragmentKind::Box) {
        return f.rect.height;
    }
    f.children.iter().map(|c| box_heights(c, id)).sum()
}

/// The bottom of the content of the columns: the lowest fragment edge.
fn content_bottom(pages: &[Page]) -> f32 {
    fn bottom(f: &Fragment) -> f32 {
        f.children
            .iter()
            .map(bottom)
            .fold(f.rect.y + f.rect.height, f32::max)
    }
    pages
        .iter()
        .flat_map(|p| p.fragments.iter())
        .map(bottom)
        .fold(0.0, f32::max)
}

#[cfg(test)]
mod tests {
    use super::column_box;

    #[test]
    fn column_count_and_width() {
        // Three columns of 100 with gaps of 10 in 320.
        assert_eq!(column_box(Some(3), None, 10.0, 320.0), (3, 100.0));
        // As many 90px columns as fit: 3 (3 * 90 + 2 * 10 = 290 <= 320), widened.
        assert_eq!(column_box(None, Some(90.0), 10.0, 320.0), (3, 100.0));
        // The count is a maximum when both are given.
        assert_eq!(column_box(Some(2), Some(50.0), 10.0, 320.0), (2, 155.0));
        // A column wider than the container: one column of the container's width.
        assert_eq!(column_box(None, Some(500.0), 10.0, 320.0), (1, 320.0));
    }
}
