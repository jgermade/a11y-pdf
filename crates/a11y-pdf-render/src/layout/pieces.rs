//! Pagination of laid-out rows: pieces (table rows, flex lines, grid rows) placed one
//! after another, split across pages when taller than a page, with repeated headers
//! and footers.

use super::{Engine, Flow, Fragment, FragmentKind, Rect, border_widths};
use crate::boxes::{BoxId, BoxKind, BoxTree};
use crate::style::properties::{BreakBetween, BreakInside, FlexBasis, FlexDirection, ItemAlign};
use crate::style::values::LengthPercentageAuto;

/// Content laid out together, positioned from its top: rows joined by row-spanning
/// cells, a flex line, the grid items that share rows.
#[derive(Debug, Clone)]
pub(super) struct Piece {
    /// The space from the previous piece (dropped at the top of a page).
    pub gap_before: f32,
    pub height: f32,
    pub fragments: Vec<Fragment>,
    /// A forced break before the piece, propagated from its items.
    pub break_before: Option<BreakBetween>,
    /// Whether a break between the previous piece and this one is avoided.
    pub avoid_before: bool,
    /// Whether `gap_before` goes on across a break instead of being truncated there:
    /// free space inside a single flex line, which the line's items keep their
    /// offsets across.
    pub keep_gap: bool,
    /// The space kept before the piece after a forced break of its own (its items'
    /// margins), instead of `gap_before`.
    pub break_gap: Option<f32>,
}

/// The box pieces are placed in: the space above the header at its top (border and
/// padding), the space below the last piece (bottom border and padding), and whether
/// pieces grow with content pushed down by a break.
#[derive(Clone, Copy)]
pub(super) struct Container {
    pub head: f32,
    pub foot: f32,
    pub grow: bool,
    /// Room kept below the last piece on its page: the start of the next box, when
    /// the break after the container is avoided.
    pub keep_after: f32,
    /// Whether the pieces of one line are side by side items (a row flex container):
    /// pushing one to the next fragmentainer does not move the others.
    pub side_by_side: bool,
    /// Whether the container (of fixed height) fits in the current fragmentainer: its
    /// first piece starts there, overflowing, rather than moving on.
    pub fits_whole: bool,
    /// Whether the items are in grid lanes (see [`Splitter::lanes`]).
    pub lanes: bool,
    /// How far up a repeated header goes in its room: the border spacing above it
    /// (in a table with separated borders), which then goes below it.
    pub header_lift: f32,
}

/// How an item sits in the cross size of its flex line (or grid row) when the line
/// grows.
enum LineAlign {
    Stretch,
    Start,
    End,
    Center,
}

/// Whether a box below `fragments` (not the outermost ones) ends in them, with some
/// height: content that fits before a cut.
fn has_whole_box(fragments: &[Fragment]) -> bool {
    fragments.iter().any(|f| {
        f.children.iter().any(|c| {
            (matches!(c.kind, FragmentKind::Box) && !c.continues_after && c.rect.height > 0.01)
                || has_whole_box(std::slice::from_ref(c))
        })
    })
}

/// Whether a line of text is among the fragments.
fn has_line(fragments: &[Fragment]) -> bool {
    fragments
        .iter()
        .any(|f| matches!(f.kind, FragmentKind::Line { .. }) || has_line(&f.children))
}

/// The border box of a fragment list: its height from 0.
pub(super) fn bottom_of(fragments: &[Fragment]) -> f32 {
    fragments
        .iter()
        .map(|f| f.rect.y + f.rect.height)
        .fold(0.0, f32::max)
}

impl Fragment {
    /// The first baseline of the fragment, from the page top: that of its first line, of
    /// the first row of a table or of the first item of a flex or grid container,
    /// whichever comes first in flow.
    pub(super) fn first_baseline(&self, tree: &BoxTree) -> Option<f32> {
        if let FragmentKind::Line { line, .. } = &self.kind {
            return Some(self.rect.y + line.baseline);
        }
        match tree.get(self.id).kind {
            BoxKind::TableRow => return self.row_baseline(tree),
            BoxKind::Flex | BoxKind::Grid => return self.item_baseline(tree),
            _ => {}
        }
        self.in_flow(tree).find_map(|c| c.first_baseline(tree))
    }

    /// The baseline of an inline block, from the page top: that of its last line in
    /// flow. As in browsers, lines in tables do not count, and a flex or grid container
    /// gives its first baseline.
    pub(super) fn last_baseline(&self, tree: &BoxTree) -> Option<f32> {
        if let FragmentKind::Line { line, .. } = &self.kind {
            return Some(self.rect.y + line.baseline);
        }
        match tree.get(self.id).kind {
            BoxKind::Table => return None,
            BoxKind::Flex | BoxKind::Grid => return self.item_baseline(tree),
            _ => {}
        }
        self.in_flow(tree).rev().find_map(|c| c.last_baseline(tree))
    }

    /// The child fragments in flow that can give a baseline: lines, and boxes that do
    /// not float. (Captions do not: a table's baseline is its first row's.)
    fn in_flow<'f>(&'f self, tree: &'f BoxTree) -> impl DoubleEndedIterator<Item = &'f Fragment> {
        // (Lines have the id of the block they are in, which may float itself.)
        self.children.iter().filter(|c| match c.kind {
            FragmentKind::Line { .. } => true,
            FragmentKind::Box => {
                let b = tree.get(c.id);
                !b.is_out_of_flow() && b.kind != BoxKind::TableCaption
            }
            _ => false,
        })
    }

    /// The baseline of a table row: that of its cells aligned on it, or the bottom
    /// content edge of its lowest cell (CSS 2.1, section 17.5.3).
    fn row_baseline(&self, tree: &BoxTree) -> Option<f32> {
        let aligned = self
            .children
            .iter()
            .filter(|c| super::table::cell_align(tree, c.id) == "baseline")
            .find_map(|c| c.first_baseline(tree));
        let row_bottom = self.rect.y + self.rect.height;
        let content_bottom = |c: &Fragment| {
            let s = &tree.get(c.id).style;
            // (Not past the row, for cells that span more rows.)
            (c.rect.y + c.rect.height).min(row_bottom)
                - border_widths(s).bottom
                - s.padding_bottom.resolve(self.rect.width)
        };
        aligned.or_else(|| self.children.iter().map(content_bottom).reduce(f32::max))
    }

    /// The first baseline of a flex or grid container: that of the first of its items
    /// aligned on it, else of its first item (CSS Flexbox 1, section 8.5), at the bottom
    /// of its border box when it has none.
    fn item_baseline(&self, tree: &BoxTree) -> Option<f32> {
        let s = &tree.get(self.id).style;
        let column = tree.get(self.id).kind == BoxKind::Flex
            && matches!(
                s.flex_direction,
                FlexDirection::Column | FlexDirection::ColumnReverse
            );
        let aligned = |c: &&Fragment| match tree.get(c.id).style.align_self {
            ItemAlign::Baseline => true,
            ItemAlign::Normal => s.align_items == ItemAlign::Baseline,
            _ => false,
        };
        let first = self.in_flow(tree).next()?;
        let item = self
            .in_flow(tree)
            // (In the first line or row.)
            .take_while(|c| !column && c.rect.y < first.rect.y + first.rect.height)
            .find(aligned)
            .unwrap_or(first);
        Some(
            item.first_baseline(tree)
                .unwrap_or(item.rect.y + item.rect.height),
        )
    }

    pub(super) fn mark_repeated(mut self) -> Fragment {
        self.repeated = true;
        self
    }
}

/// How content splits: what moves to the next fragmentainer whole.
#[derive(Clone, Copy)]
pub(super) struct Splitter<'a> {
    pub tree: &'a BoxTree,
    /// The fragmentainer height: boxes that avoid breaks inside move whole only when
    /// they fit in one.
    pub page: f32,
    /// The whole fragmentainer height: monolithic content is sliced only when taller.
    pub full: f32,
    /// Whether `orphans`, `widows` and `break-inside: avoid` are honored.
    pub strict: bool,
    /// Whether monolithic content taller than a fragmentainer is sliced (on pages; in
    /// columns it overflows).
    pub slice_tall: bool,
    /// Whether the content split starts at the top of the fragmentainer.
    pub at_top: bool,
    /// Whether the fragments are grid-lanes items: content pushed down by a break
    /// moves only the items below in the same lanes (that overlap it horizontally).
    pub lanes: bool,
}

impl Splitter<'_> {
    /// Whether the fragment moves down whole when it straddles a break: lines,
    /// replaced elements and boxes with `break-inside: avoid` that fit a fragmentainer.
    pub(super) fn whole(self, f: &Fragment) -> bool {
        match f.kind {
            FragmentKind::Line { .. } => true,
            FragmentKind::Box => {
                let b = self.tree.get(f.id);
                let fits = f.rect.height <= self.page + 0.01;
                ((matches!(b.kind, BoxKind::Replaced(_)) || b.style.monolithic())
                    && (f.rect.height <= self.full + 0.01 || !self.slice_tall))
                    || (self.strict && !matches!(b.style.break_inside, BreakInside::Auto) && fits)
            }
            _ => false,
        }
    }

    /// Whether any line or other content that moves whole is among the fragments.
    pub(super) fn has_leaf(self, fragments: &[Fragment]) -> bool {
        fragments
            .iter()
            .any(|f| self.whole(f) || self.has_leaf(&f.children))
    }

    /// Splits fragments (positioned from 0) at `cut`: what ends above the cut, and
    /// what continues below it. Lines and other content that moves whole go below when
    /// they straddle the cut; content overflowing a box that ends above the cut
    /// continues below it, in an empty continuation of the box.
    pub(super) fn split(
        self,
        fragments: Vec<Fragment>,
        cut: f32,
    ) -> (Vec<Fragment>, Vec<Fragment>) {
        if self.at_top && cut <= 0.01 {
            // Content that moves whole stays at the top of a fragmentainer with no
            // room: moving it would gain nothing.
            let top = fragments
                .iter()
                .map(|f| f.rect.y)
                .fold(f32::INFINITY, f32::min);
            let (stay, other): (Vec<Fragment>, Vec<Fragment>) = fragments
                .into_iter()
                .partition(|f| f.rect.y <= top + 0.01 && self.whole(f));
            let (mut first, rest) = self.split_in(other, cut, true);
            first.splice(0..0, stay);
            return (first, rest);
        }
        self.split_in(fragments, cut, self.at_top)
    }

    /// [`Self::split`], with `at_top` when the fragments start at the top of the
    /// fragmentainer: content there that moves whole stays, overflowing it, since
    /// moving it would gain nothing.
    fn split_in(
        self,
        fragments: Vec<Fragment>,
        cut: f32,
        at_top: bool,
    ) -> (Vec<Fragment>, Vec<Fragment>) {
        crate::with_stack(|| self.split_in_deep(fragments, cut, at_top))
    }

    fn split_in_deep(
        self,
        fragments: Vec<Fragment>,
        cut: f32,
        at_top: bool,
    ) -> (Vec<Fragment>, Vec<Fragment>) {
        let top = fragments
            .iter()
            .map(|f| f.rect.y)
            .fold(f32::INFINITY, f32::min);
        let mut first = Vec::new();
        let mut rest = Vec::new();
        for f in fragments {
            let at_top = at_top && f.rect.y <= top + 0.01;
            let (a, b) = self.split_one(f, cut, at_top);
            first.extend(a);
            rest.extend(b);
        }
        (first, rest)
    }

    fn split_one(
        self,
        f: Fragment,
        cut: f32,
        at_top: bool,
    ) -> (Option<Fragment>, Option<Fragment>) {
        let bottom = f.rect.y + f.rect.height;
        if f.rect.y >= cut - 0.01 && bottom > cut + 0.01 {
            return (None, Some(f));
        }
        // A slice is cut in two: both show the same content, clipped.
        if matches!(f.kind, FragmentKind::Slice) {
            if bottom <= cut + 0.01 {
                return (Some(f), None);
            }
            return (
                Some(slice(
                    f.rect.y,
                    cut - f.rect.y,
                    f.children.clone(),
                    f.repeated,
                    true,
                )),
                Some(slice(cut, bottom - cut, f.children, true, false)),
            );
        }
        // Monolithic content taller than a fragmentainer is sliced: it runs on in the
        // next one as it is.
        if self.slice_tall
            && matches!(f.kind, FragmentKind::Box)
            && matches!(self.tree.get(f.id).kind, BoxKind::Replaced(_))
            && f.rect.height > self.full + 0.01
            && f.rect.y < cut - 0.01
            && bottom > cut + 0.01
        {
            let (y, repeated) = (f.rect.y, f.repeated);
            return (
                Some(slice(y, cut - y, vec![f.clone()], repeated, true)),
                Some(slice(cut, bottom - cut, vec![f], true, false)),
            );
        }
        // Monolithic content that fits, but whose overflow reaches past the cut, is
        // sliced on pages: the overflow continues below.
        let overflows = self.slice_tall && bottom <= cut + 0.01 && extent(&f) > cut + 0.01;
        if self.whole(&f) && !overflows {
            return if bottom <= cut + 0.01 || at_top {
                (Some(f), None)
            } else {
                (None, Some(f))
            };
        }
        if bottom <= cut + 0.01 {
            if extent(&f) <= cut + 0.01 {
                return (Some(f), None);
            }
            // Its overflow continues in the next fragmentainer. Monolithic content at
            // its top that straddles the cut stays, overflowing, and the content after
            // it continues from where it ends.
            let keep = f
                .children
                .first()
                .is_some_and(|c| matches!(c.kind, FragmentKind::Box) && self.whole(c));
            let (a, mut b) = self.split_in(f.children.clone(), cut, keep);
            let used = a
                .iter()
                .filter(|c| !c.continues_after)
                .map(|c| c.rect.y + c.rect.height)
                .fold(cut, f32::max);
            for c in &mut b {
                c.translate(0.0, cut - used);
            }
            let lower = Fragment {
                rect: Rect {
                    y: cut,
                    height: 0.0,
                    ..f.rect
                },
                children: b,
                continues_before: true,
                continues_after: true,
                ..f.clone()
            };
            let upper = Fragment { children: a, ..f };
            return (Some(upper), Some(lower));
        }
        // A box with `box-decoration-break: clone` ends each fragment with its bottom
        // edge and starts the next one with its top edge.
        let (clone_top, clone_bottom) = self.cloned(&f);
        let cut_box = cut;
        let cut = cut - clone_bottom;
        let (mut a, mut b) = self.split_in(f.children.clone(), self.line_cut(&f, cut), at_top);
        // Nothing of a box with no top edge stays above the cut: it starts below it,
        // as a box with nothing placed starts on the next page.
        if self.strict
            && !at_top
            && a.is_empty()
            && matches!(f.kind, FragmentKind::Box)
            && f.children
                .first()
                .is_some_and(|c| c.rect.y <= f.rect.y + 0.01)
        {
            return (None, Some(f));
        }
        if self.strict && !self.has_leaf(&b) && self.has_leaf(&a) && self.only_end_below(&f, cut) {
            // Only the end of the box (its bottom padding and border) is below the cut:
            // its last lines go along, as `orphans` allows, or the whole box.
            if let Some(last) = f
                .children
                .iter()
                .rev()
                .find(|c| matches!(c.kind, FragmentKind::Line { .. }))
            {
                let line_cut = self.line_cut(&f, last.rect.y);
                (a, b) = self.split_in(f.children.clone(), line_cut.min(last.rect.y), at_top);
                if !self.has_leaf(&a) {
                    return (None, Some(f));
                }
            }
        }
        // Monolithic content that stayed, overflowing, uses up the box as far as it
        // reaches.
        let used = a
            .iter()
            .filter(|c| !c.continues_after)
            .map(|c| c.rect.y + c.rect.height)
            .fold(cut, f32::max);
        if b.is_empty() && bottom - clone_bottom <= used + 0.01 {
            return (Some(Fragment { children: a, ..f }), None);
        }
        if clone_top + clone_bottom > 0.0 {
            for c in &mut b {
                c.translate(0.0, clone_top + clone_bottom);
            }
        }
        let upper = Fragment {
            rect: Rect {
                height: cut_box - f.rect.y,
                ..f.rect
            },
            children: a,
            continues_after: true,
            ..f.clone()
        };
        let lower = Fragment {
            rect: Rect {
                y: cut_box,
                height: (bottom - used + clone_top).max(0.0),
                ..f.rect
            },
            children: b,
            continues_before: true,
            ..f
        };
        (Some(upper), Some(lower))
    }
}

impl Splitter<'_> {
    /// The top and bottom edges (border and padding) that box fragment `f` repeats on
    /// every fragment with `box-decoration-break: clone`; zero otherwise.
    fn cloned(self, f: &Fragment) -> (f32, f32) {
        if !matches!(f.kind, FragmentKind::Box) {
            return (0.0, 0.0);
        }
        let s = &self.tree.get(f.id).style;
        if s.box_decoration_break != crate::style::properties::BoxDecorationBreak::Clone {
            return (0.0, 0.0);
        }
        let b = border_widths(s);
        (
            b.top + s.padding_top.resolve(f.rect.width),
            b.bottom + s.padding_bottom.resolve(f.rect.width),
        )
    }

    /// Where the lines of a block split, honoring `orphans` and `widows`: the top of
    /// the first line that moves below the cut.
    fn line_cut(self, f: &Fragment, cut: f32) -> f32 {
        let lines: Vec<&Fragment> = f
            .children
            .iter()
            .filter(|c| matches!(c.kind, FragmentKind::Line { .. }))
            .collect();
        if !self.strict || lines.len() != f.children.len() || lines.is_empty() {
            return cut;
        }
        let s = &self.tree.get(f.id).style;
        let (orphans, widows) = (s.orphans.max(1) as usize, s.widows.max(1) as usize);
        let n = lines.len();
        let mut above = lines
            .iter()
            .take_while(|l| l.rect.y + l.rect.height <= cut + 0.01)
            .count();
        if above == 0 || above == n {
            return cut;
        }
        if n - above < widows {
            above = n.saturating_sub(widows);
        }
        if above < orphans {
            above = 0;
        }
        lines[above].rect.y.min(cut)
    }
}

/// A slice of `children` (all of one box) from `y`, `height` tall.
fn slice(
    y: f32,
    height: f32,
    children: Vec<Fragment>,
    repeated: bool,
    continues_after: bool,
) -> Fragment {
    let first = &children[0];
    Fragment {
        id: first.id,
        rect: Rect {
            x: first.rect.x,
            y,
            width: first.rect.width,
            height,
        },
        kind: FragmentKind::Slice,
        children,
        continues_before: repeated,
        continues_after,
        repeated,
    }
}

/// The bottom of fragments and everything in them.
pub(super) fn extent_of(fragments: &[Fragment]) -> f32 {
    fragments.iter().map(extent).fold(0.0, f32::max)
}

/// The bottom of a fragment and everything in it.
pub(super) fn extent(f: &Fragment) -> f32 {
    f.children
        .iter()
        .map(extent)
        .fold(f.rect.y + f.rect.height, f32::max)
}

impl Splitter<'_> {
    /// Moves the continuation of a split up to start at 0. Content that moved below the
    /// cut whole (lines, monolithic boxes) starts at the top of its box there, pushing
    /// the content after it down, and boxes with an automatic height grow to hold it.
    pub(super) fn normalize_rest(self, rest: &mut [Fragment], cut: f32) {
        for f in rest.iter_mut() {
            f.translate(0.0, -cut);
        }
        self.settle(rest, 0.0, self.lanes);
    }

    /// Pushes fragments that start above `top` down to it, and the ones below them
    /// along (side by side ones, like table cells, stay); returns how far the bottom of
    /// the content was pushed.
    /// With `lanes`, only the fragments that overlap one horizontally move along with
    /// it.
    fn settle(self, fragments: &mut [Fragment], top: f32, lanes: bool) -> f32 {
        // (original top, original bottom, how far its bottom moved, left and right)
        let mut moved: Vec<(f32, f32, f32, f32, f32)> = Vec::new();
        let mut push_bottom = 0.0f32;
        for f in fragments.iter_mut() {
            let (y0, b0) = (f.rect.y, f.rect.y + f.rect.height);
            let (x0, x1) = (f.rect.x, f.rect.x + f.rect.width);
            let above = |&&(t, b, _, l, r): &&(f32, f32, f32, f32, f32)| {
                t < y0 - 0.01 && b <= y0 + 0.01 && (!lanes || (l < x1 - 0.01 && x0 < r - 0.01))
            };
            let along = if lanes {
                // An item starts below the items above it in its lanes, as far below
                // the lowest of them as it was (the gap).
                let gap = y0
                    - moved
                        .iter()
                        .filter(above)
                        .map(|m| m.1)
                        .fold(f32::MIN, f32::max);
                moved
                    .iter()
                    .filter(above)
                    .map(|&(_, b, d, _, _)| b + d + gap.max(0.0) - y0)
                    .fold(0.0f32, f32::max)
            } else {
                moved
                    .iter()
                    .filter(above)
                    .map(|&(_, _, d, _, _)| d)
                    .fold(0.0f32, f32::max)
            };
            if along > 0.0 {
                f.translate(0.0, along);
            }
            if f.rect.y < top - 0.01 {
                let d = top - f.rect.y;
                f.translate(0.0, d);
            }
            if matches!(f.kind, FragmentKind::Box) && !f.children.is_empty() {
                let inner = f.rect.y.max(top);
                let grown = self.settle(&mut f.children, inner, false);
                if grown > 0.0 && self.grows(f) {
                    let bottom = bottom_of_children(f);
                    f.rect.height += (bottom - (f.rect.y + f.rect.height)).max(0.0);
                }
            }
            let d = f.rect.y + f.rect.height - b0;
            if d > 0.0 {
                moved.push((y0, b0, d, x0, x1));
                push_bottom = push_bottom.max(d);
            }
        }
        push_bottom
    }

    /// Whether only the end of a box (its bottom padding and border) is below the cut.
    fn only_end_below(self, f: &Fragment, cut: f32) -> bool {
        let s = &self.tree.get(f.id).style;
        let edge = border_widths(s).bottom
            + match &s.padding_bottom {
                l if !l.has_percentage() => l.px,
                _ => 0.0,
            };
        let content_bottom = f
            .children
            .iter()
            .map(|c| c.rect.y + c.rect.height)
            .fold(f.rect.y, f32::max);
        edge > 0.0
            && f.rect.y + f.rect.height - edge <= cut + 0.01
            && content_bottom >= f.rect.y + f.rect.height - edge - 0.5
    }

    /// Whether a box grows to hold content pushed down by a break.
    fn grows(self, f: &Fragment) -> bool {
        let b = self.tree.get(f.id);
        f.rect.height > 0.0
            && (matches!(b.kind, BoxKind::TableCell | BoxKind::TableRow)
                || matches!(b.style.height, LengthPercentageAuto::Auto)
                // (Sized by its content, whatever its height.)
                || matches!(b.style.flex_basis, FlexBasis::Content))
    }
}

fn bottom_of_children(f: &Fragment) -> f32 {
    f.children
        .iter()
        .map(|c| c.rect.y + c.rect.height)
        .fold(f.rect.y, f32::max)
}

impl Engine<'_> {
    /// How much of a piece must fit for it to start on the current page: the first
    /// two lines (as `orphans` asks by default) when it holds text or content that
    /// moves whole; nothing when it is boxes alone, which split anywhere.
    pub(super) fn piece_start(&self, flow: &Flow, piece: &Piece, line_height: f32) -> f32 {
        let page = flow.geometry.content_height();
        let splitter = Splitter {
            lanes: false,
            tree: self.tree,
            page,
            full: page,
            strict: true,
            slice_tall: flow.columns.is_none(),
            at_top: false,
        };
        if splitter.has_leaf(&piece.fragments) {
            piece.height.min(2.0 * line_height)
        } else {
            0.0
        }
    }

    /// Places pieces into the flow: the header, the body pieces and the footer. Pages
    /// break between body pieces (the footer and the header are then repeated, as
    /// artifacts), gaps at the top of a page are dropped, and a piece taller than a page
    /// is split between its lines, starting on the current page. `head` is the space
    /// above the header at the top of the box (its border and padding); `foot` the
    /// space below the last piece (its bottom border and padding), which does not
    /// break away from it. Without `grow` (grid rows of a container of fixed height),
    /// content pushed down by a break overflows its piece instead of making it taller.
    pub(super) fn place_pieces(
        &mut self,
        flow: &mut Flow,
        body: Vec<Piece>,
        header: &[Piece],
        footer: &[Piece],
        container: Container,
    ) {
        let Container {
            head,
            foot,
            grow,
            keep_after,
            side_by_side,
            fits_whole,
            lanes,
            header_lift,
        } = container;
        let header_h: f32 = header.iter().map(|p| p.height).sum();
        let footer_h: f32 = footer.iter().map(|p| p.height).sum();
        let place = |flow: &mut Flow, piece: &Piece, repeated: bool| {
            let top = flow.y;
            for f in &piece.fragments {
                let mut f = f.clone();
                f.translate(0.0, top);
                flow.push_fragment(if repeated { f.mark_repeated() } else { f });
            }
            flow.y += piece.height;
            flow.placed = true;
        };
        for p in header {
            place(flow, p, false);
        }
        let repeated_header: Vec<Piece> = header
            .iter()
            .map(|p| {
                let mut p = p.clone();
                for f in &mut p.fragments {
                    f.translate(0.0, -header_lift);
                }
                p
            })
            .collect();
        let header = &repeated_header[..];
        let mut body_on_page = false;
        // Whether the pieces broke across pages.
        let mut broke = false;
        let all = body;
        // How far below where the next piece of the same flex line would start, as laid
        // out, the flow is: pieces of a line keep their offsets in it when another one
        // was pushed to the next fragmentainer (as Blink does).
        let mut lead = 0.0f32;
        for (index, piece) in all.iter().cloned().enumerate() {
            let mut piece = piece;
            let mut gap = piece.gap_before;
            let mut pushed = false;
            if piece.keep_gap && side_by_side {
                // (Not above the fragmentainer's start.)
                let start = flow.limit - flow.geometry.content_height();
                gap = (gap - lead).max(start - flow.y).min(gap);
            } else {
                lead = 0.0;
            }
            if flow.limit.is_finite() {
                self.push_forced_breaks(flow, &mut piece, flow.y + gap, header_h, footer_h);
            }
            // Pieces kept together by avoided breaks between them go to the next page
            // together when they do not fit here but fit there.
            if flow.fragmentable
                && body_on_page
                && piece.break_before.is_none()
                && (all.get(index + 1).is_some_and(|p| p.avoid_before)
                    || (index + 1 == all.len() && keep_after > 0.0 && index > 0))
            {
                let mut run = gap + piece.height;
                for p in all[index + 1..].iter().take_while(|p| p.avoid_before) {
                    run += p.gap_before + p.height;
                }
                if all[index + 1..].iter().all(|p| p.avoid_before) {
                    run += foot + keep_after;
                }
                let page = flow.geometry.content_height() - head - header_h - footer_h;
                // Or the break would fall right on one of the avoided breaks, nothing of
                // the piece after it fitting here.
                let end = flow.limit - footer_h;
                let mut y = flow.y + gap + piece.height;
                let mut on_avoided = false;
                for p in all[index + 1..].iter().take_while(|p| p.avoid_before) {
                    if y > end + 0.01 {
                        break;
                    }
                    if y + p.gap_before >= end - 0.01 {
                        on_avoided = true;
                        break;
                    }
                    y += p.gap_before + p.height;
                }
                if flow.y + run + footer_h > flow.limit + 0.01 && (run <= page + 0.01 || on_avoided)
                {
                    for p in footer {
                        place(flow, p, true);
                    }
                    flow.page_break(self.page_rules);
                    for p in header {
                        place(flow, p, true);
                    }
                    body_on_page = false;
                    broke = true;
                    gap = 0.0;
                }
            }
            // A piece that does not fit in a column of a nested multicol cut short by
            // the outer fragmentainer, and would fill the next column of that row up to
            // an avoided break after it, goes on to the next, taller, row of columns.
            if flow.fragmentable
                && piece.break_before.is_none()
                && flow.y + gap + piece.height > flow.limit + 0.01
                && let Some(next) = all.get(index + 1)
                && next.avoid_before
                && flow
                    .columns
                    .as_ref()
                    .is_some_and(|c| c.inset && flow.pages.len() + 1 < c.count)
            {
                let column = flow.geometry.content_height() - head - header_h - footer_h;
                let row = flow.next_page_height(self.page_rules) - head - header_h - footer_h;
                if piece.height + next.gap_before >= column - 0.01
                    && piece.height < row - 0.01
                    && row > column + 0.01
                {
                    for _ in 0..2 {
                        for p in footer {
                            place(flow, p, true);
                        }
                        flow.page_break(self.page_rules);
                        for p in header {
                            place(flow, p, true);
                        }
                    }
                    body_on_page = false;
                    broke = true;
                    gap = 0.0;
                }
            }
            // Whether the gap goes on after the piece's own forced break.
            let mut forced_gap = false;
            if let Some(b) = piece.break_before
                && flow.fragmentable
                && body_on_page
            {
                for p in footer {
                    place(flow, p, true);
                }
                flow.pending_break = Some(b);
                flow.apply_pending_break(self.page_rules);
                for p in header {
                    place(flow, p, true);
                }
                if let Some(g) = piece.break_gap {
                    gap = g;
                    forced_gap = true;
                } else {
                    if !piece.keep_gap {
                        gap = 0.0;
                    }
                    forced_gap = piece.keep_gap;
                }
            }
            // Space before the first piece that crossed a break (free space aligning
            // the lines, in a container taller than them): what is left of it goes on.
            let mut carried = forced_gap;
            if forced_gap && gap < 0.0 {
                // (A negative top margin after the break: the piece overflows the top
                // of the fragmentainer.)
                flow.y += gap;
                gap = 0.0;
            }
            // Whether the piece started in an earlier fragmentainer: what is left of
            // its line cannot break before it any more.
            let mut continued = false;
            loop {
                if broke && !body_on_page && !carried {
                    // Gaps at the top of a page are dropped.
                    gap = 0.0;
                }
                carried = false;
                let foot = if index + 1 == all.len() { foot } else { 0.0 };
                let fits = flow.y + gap + piece.height + footer_h + foot <= flow.limit + 0.01;
                if !flow.fragmentable || fits {
                    let before = flow.y;
                    flow.y += gap;
                    if flow.fragmentable
                        && flow.limit.is_finite()
                        && flow.y + extent_of(&piece.fragments) > flow.limit + 0.01
                    {
                        // It fits, but its content overflows past the break: the
                        // overflow continues in the next fragmentainers.
                        let top = flow.y;
                        let mut fragments = piece.fragments.clone();
                        for f in &mut fragments {
                            f.translate(0.0, top);
                        }
                        self.push_overflowing(flow, fragments, 0.0);
                        flow.y = top + piece.height;
                        flow.placed = true;
                    } else {
                        place(flow, &piece, false);
                    }
                    // A piece placed above the flow (a negative gap) leaves it where
                    // it was.
                    let end = flow.y;
                    flow.y = flow.y.max(before);
                    if !pushed {
                        lead = flow.y - end;
                    }
                    body_on_page = true;
                    break;
                }
                gap = gap.max(0.0);
                let page = flow.geometry.content_height();
                let inset = flow
                    .columns
                    .as_ref()
                    .is_some_and(|c| c.inset && flow.pages.len() < c.count);
                let fresh = !body_on_page
                    && !inset
                    && flow.y <= flow.geometry.area_top() + head + header_h + 0.01;
                broke = true;
                let next_page = |engine: &Self, flow: &mut Flow| {
                    // Next page, with the footer and header repeated.
                    for p in footer {
                        place(flow, p, true);
                    }
                    flow.page_break(engine.page_rules);
                    for p in header {
                        place(flow, p, true);
                    }
                };
                // (A fragmentainer with no room takes no gap: moving on gains nothing.)
                let roomy = page - head - header_h - footer_h > 0.01;
                if fresh && index == 0 && roomy && flow.y + gap >= flow.limit - footer_h - 0.01 {
                    gap -= (flow.limit - footer_h - flow.y).max(0.0);
                    flow.y = flow.limit - footer_h;
                    next_page(self, flow);
                    body_on_page = false;
                    carried = true;
                    continue;
                }
                // (At the top of a fragmentainer, only a gap as tall as it goes on.)
                if piece.keep_gap
                    && gap > 0.0
                    && roomy
                    && (!fresh || gap >= flow.limit - flow.y - footer_h - 0.01)
                    && flow.y + gap >= flow.limit - footer_h - 0.01
                {
                    // Not even the gap fits: what is left of it goes on.
                    gap -= (flow.limit - footer_h - flow.y).max(0.0);
                    flow.y = flow.limit - footer_h;
                    next_page(self, flow);
                    body_on_page = false;
                    carried = true;
                    continue;
                }
                if !fresh && flow.y + gap >= flow.limit - footer_h - 0.01 {
                    // Not even the gap fits: it is truncated at the break.
                    next_page(self, flow);
                    body_on_page = false;
                    gap = 0.0;
                    continue;
                }
                // Split it, starting on this page when some of it fits.
                flow.y += gap;
                gap = 0.0;
                // (The last piece keeps the space below it on its page.)
                let mut cut = (flow.limit - flow.y - footer_h - foot).max(0.0);
                // (A fragmentainer with no room where the container starts holds only
                // its start: the content moves on to the next one, where it stays.)
                let zero_first = cut <= 0.01 && !pushed && !continued;
                let mut splitter = Splitter {
                    lanes,
                    tree: self.tree,
                    // (Content that avoids breaks inside moves on from an inset
                    // column, whether or not it fits the next one.)
                    page: if inset {
                        f32::INFINITY
                    } else {
                        page - head - header_h - footer_h
                    },
                    full: page,
                    strict: true,
                    slice_tall: flow.columns.is_none(),
                    // (The first piece of a container that fits here as a whole stays
                    // as if at the top: moving it would move the container.)
                    at_top: (fresh || (index == 0 && fits_whole && !continued)) && !zero_first,
                };
                // (An item that avoids breaks inside moves its line down only when it
                // fits a fragmentainer.)
                let next_height = flow.next_page_height(self.page_rules);
                let line_top = piece
                    .fragments
                    .iter()
                    .map(|f| f.rect.y)
                    .fold(f32::INFINITY, f32::min);
                // Without lines, the boxes split anywhere, as empty blocks do.
                let boxes_only = !splitter.has_leaf(&piece.fragments);
                let (mut first, mut rest) = splitter.split(piece.fragments.clone(), cut);
                // (The space below the last piece stays with it only when it ends here:
                // when it goes on anyway, it splits at the end of the page.)
                if foot > 0.0 && !rest.is_empty() {
                    let full = (flow.limit - flow.y - footer_h).max(0.0);
                    let (f2, r2) = splitter.split(piece.fragments.clone(), full);
                    if !r2.is_empty() {
                        (first, rest, cut) = (f2, r2, full);
                    }
                }
                if fresh && !splitter.has_leaf(&first) && !boxes_only && !has_whole_box(&first) {
                    // Nothing fits on an empty page: break where rules forbid.
                    splitter.strict = false;
                    (first, rest) = splitter.split(piece.fragments.clone(), cut);
                }
                let has_leaf = |f: &[Fragment]| splitter.has_leaf(f);
                // (Empty boxes that end before the cut fit too. A line of side by side
                // items without text starts here unless one of them avoids breaks
                // inside: the items that do not fit move down alone, as Blink does.)
                let item_splits = side_by_side
                    && cut > 0.01
                    && !has_line(&piece.fragments)
                    && (continued
                        || piece.fragments.iter().all(|f| {
                            matches!(f.kind, FragmentKind::Box)
                                && (matches!(
                                    self.tree.get(f.id).style.break_inside,
                                    BreakInside::Auto
                                ) || f.rect.y > line_top + 0.01
                                    || f.rect.height > next_height + 0.01)
                        }));
                if !has_leaf(&first)
                    && !(boxes_only && cut > 0.01)
                    && !item_splits
                    && !(fresh && has_whole_box(&first))
                {
                    if fresh && !zero_first {
                        // Not even a line fits on an empty page: place it whole.
                        place(flow, &piece, false);
                        body_on_page = true;
                        break;
                    }
                    lead += (flow.limit - footer_h - flow.y).max(0.0);
                    pushed = true;
                    next_page(self, flow);
                    body_on_page = false;
                    continue;
                }
                // Monolithic content that stayed, overflowing, ends the piece here.
                let done = rest.is_empty() && bottom_of(&first) > cut + 0.01;
                place(
                    flow,
                    &Piece {
                        gap_before: 0.0,
                        height: cut,
                        fragments: first,
                        break_before: None,
                        avoid_before: false,
                        keep_gap: false,
                        break_gap: None,
                    },
                    false,
                );
                if done {
                    // Monolithic content stayed, overflowing: nothing continues on the
                    // next page. (In a fragmentainer with no room, what follows breaks
                    // on its own.)
                    if cut > 0.01 {
                        next_page(self, flow);
                    }
                    body_on_page = false;
                    break;
                }
                let ends: Vec<f32> = rest
                    .iter()
                    .map(|f| f.rect.y + f.rect.height - cut)
                    .collect();
                splitter.normalize_rest(&mut rest, cut);
                // Content pushed down makes the piece taller: the items that were as
                // tall as it (stretched) grow with it.
                let end = piece.height - cut;
                // (The bottom margins of row flex items are part of their line.)
                let margin = |f: &Fragment| {
                    if side_by_side && matches!(f.kind, FragmentKind::Box) {
                        super::lpa(&self.tree.get(f.id).style.margin_bottom, 0.0).unwrap_or(0.0)
                    } else {
                        0.0
                    }
                };
                let grown = rest
                    .iter()
                    .map(|f| f.rect.y + f.rect.height + margin(f))
                    .fold(0.0, f32::max);
                if !grow {
                    for (f, e) in rest.iter_mut().zip(ends) {
                        f.rect.height = (e - f.rect.y).max(0.0);
                    }
                } else if grown > end + 0.01 && !lanes {
                    // (Grid lanes have no lines: each item ends with its own content.)
                    // (As they ended before their own content was pushed down.) Items
                    // aligned to the end of their line move down with it instead, and
                    // centered ones half as far.
                    for (f, e) in rest.iter_mut().zip(ends) {
                        // (The items whose own content grew the line are already there.)
                        let m = margin(f);
                        if f.rect.y + f.rect.height + m >= grown - 0.01 {
                            continue;
                        }
                        if (f.rect.y + f.rect.height + m - end).abs() < 0.01
                            || (e + m - end).abs() < 0.01
                        {
                            match self.line_align(f.id) {
                                LineAlign::Stretch => f.rect.height = grown - m - f.rect.y,
                                // (Only items split by the break: those wholly below
                                // it keep their offsets in the line.)
                                LineAlign::End if f.continues_before => {
                                    f.translate(0.0, grown - end);
                                }
                                LineAlign::Center if f.continues_before => {
                                    f.translate(0.0, (grown - end) / 2.0);
                                }
                                LineAlign::End | LineAlign::Center => {}
                                LineAlign::Start => {}
                            }
                        }
                    }
                }
                // (In a fragmentainer with no room, what moved on starts at the top of
                // the next one: the space above it is truncated at the break.)
                let no_room = cut <= 0.01 && splitter.at_top;
                if no_room {
                    let top = rest.iter().map(|f| f.rect.y).fold(f32::INFINITY, f32::min);
                    if top.is_finite() && top > 0.0 {
                        for f in &mut rest {
                            f.translate(0.0, -top);
                        }
                    }
                }
                piece = Piece {
                    gap_before: 0.0,
                    // The rest of the piece, or more when content was pushed down.
                    height: if no_room {
                        bottom_of(&rest)
                    } else if grow {
                        bottom_of(&rest).max(piece.height - cut)
                    } else {
                        piece.height - cut
                    },
                    fragments: rest,
                    break_before: None,
                    avoid_before: false,
                    keep_gap: piece.keep_gap,
                    break_gap: piece.break_gap,
                };
                continued = true;
                next_page(self, flow);
                body_on_page = false;
            }
        }
        for p in footer {
            place(flow, p, false);
        }
    }

    /// Forced breaks between the boxes inside the items of a piece about to be placed
    /// at `top`: the content after each break moves down to the start of the next
    /// fragmentainer. A box of auto height grows with it; one of fixed height keeps its
    /// height, the moved content overflowing it. The repeated header (`header_h`) and footer (`footer_h`) of a table take room
    /// in every fragmentainer.
    fn push_forced_breaks(
        &self,
        flow: &Flow,
        piece: &mut Piece,
        top: f32,
        header_h: f32,
        footer_h: f32,
    ) {
        let page = (flow.next_page_height(self.page_rules) - header_h - footer_h).max(1.0);
        let limit = flow.limit - footer_h;
        let boundary = |y: f32| {
            if y <= limit + 0.01 {
                limit
            } else {
                limit + ((y - limit - 0.01) / page).ceil() * page
            }
        };
        let before = piece.height;
        let mut grown = Vec::new();
        for (i, item) in piece.fragments.iter_mut().enumerate() {
            for _ in 0..64 {
                if !self.push_first_forced(flow, item, top, &boundary) {
                    break;
                }
                grown.push(i);
            }
        }
        piece.height = piece.height.max(bottom_of(&piece.fragments));
        // The flex line grew: the other items that were as tall as it follow it, as
        // their alignment has them.
        let d = piece.height - before;
        if d > 0.01 {
            for (i, f) in piece.fragments.iter_mut().enumerate() {
                let flex_item = self
                    .tree
                    .get(f.id)
                    .parent
                    .is_some_and(|p| self.tree.get(p).kind == BoxKind::Flex);
                if grown.contains(&i)
                    || !flex_item
                    || !matches!(f.kind, FragmentKind::Box)
                    || (f.rect.y + f.rect.height - before).abs() > 0.01
                {
                    continue;
                }
                match self.line_align(f.id) {
                    LineAlign::Stretch => f.rect.height += d,
                    LineAlign::End => f.translate(0.0, d),
                    LineAlign::Center => f.translate(0.0, d / 2.0),
                    LineAlign::Start => {}
                }
            }
        }
    }

    /// Moves the content after the first forced break inside `f` (at `top` + its
    /// position) not yet at a fragmentainer start; returns whether it moved any, and
    /// grows `f` by the move when its height is auto.
    fn push_first_forced(
        &self,
        flow: &Flow,
        f: &mut Fragment,
        top: f32,
        boundary: &dyn Fn(f32) -> f32,
    ) -> bool {
        self.push_forced_in(flow, f, top, boundary).is_some()
    }

    /// [`Self::push_first_forced`], returning how much `f` grew.
    fn push_forced_in(
        &self,
        flow: &Flow,
        f: &mut Fragment,
        top: f32,
        boundary: &dyn Fn(f32) -> f32,
    ) -> Option<f32> {
        if !matches!(f.kind, FragmentKind::Box) {
            return None;
        }
        let boxes: Vec<usize> = (0..f.children.len())
            .filter(|&i| matches!(f.children[i].kind, FragmentKind::Box))
            .collect();
        for (k, &i) in boxes.iter().enumerate() {
            // A break inside the child first.
            if let Some(grew) = self.push_forced_in(flow, &mut f.children[i], top, boundary) {
                let after: Vec<usize> = (i + 1..f.children.len()).collect();
                return Some(self.shift_after(f, &after, grew));
            }
            // Only block containers stack their children.
            if k == 0
                || !matches!(
                    self.tree.get(f.id).kind,
                    BoxKind::Block | BoxKind::InlineBlock | BoxKind::TableCell
                )
            {
                continue;
            }
            let prev = f.children[boxes[k - 1]].id;
            let cur = f.children[i].id;
            // (On pages, a change of page name between them is one too.)
            let forced = flow.forces(self.tree.get(prev).style.break_after)
                || flow.forces(self.tree.get(cur).style.break_before)
                || (flow.columns.is_none()
                    && super::used_page_name(self.tree, prev)
                        != super::used_page_name(self.tree, cur));
            if !forced {
                continue;
            }
            let y = top + f.children[i].rect.y;
            let delta = boundary(y) - y;
            if delta.abs() < 0.01 || delta < 0.0 {
                continue;
            }
            // (Placeholders after the break move too.)
            let after: Vec<usize> = (i..f.children.len()).collect();
            return Some(self.shift_after(f, &after, delta));
        }
        None
    }

    /// Moves the children `moved` of `f` down by `delta`, and grows `f` by it when its
    /// height is auto; returns how much it grew.
    fn shift_after(&self, f: &mut Fragment, moved: &[usize], delta: f32) -> f32 {
        for &j in moved {
            f.children[j].translate(0.0, delta);
        }
        let s = &self.tree.get(f.id).style;
        if matches!(s.height, LengthPercentageAuto::Auto) {
            f.rect.height += delta;
            delta
        } else {
            0.0
        }
    }

    /// How item `id` follows its flex line growing: stretched items (of auto height)
    /// grow, others keep their place from the start, the end or the center.
    fn line_align(&self, id: BoxId) -> LineAlign {
        let b = self.tree.get(id);
        let s = &b.style;
        let parent = b.parent.map(|p| self.tree.get(p));
        // (Grid items keep growing with their row: Blink does so for end-aligned
        // ones of auto height.)
        if !parent.is_some_and(|p| p.kind == BoxKind::Flex) {
            return LineAlign::Stretch;
        }
        // (In a column flex container alignment is across the columns: the items of
        // other lines beside one that grew stay as they are.)
        if parent.is_some_and(|p| {
            matches!(
                p.style.flex_direction,
                FlexDirection::Column | FlexDirection::ColumnReverse
            )
        }) {
            return LineAlign::Start;
        }
        let align = match s.align_self {
            ItemAlign::Normal => parent.map_or(ItemAlign::Normal, |p| p.style.align_items),
            a => a,
        };
        let auto = matches!(s.height, LengthPercentageAuto::Auto);
        match align {
            ItemAlign::End => LineAlign::End,
            ItemAlign::Center => LineAlign::Center,
            ItemAlign::Normal | ItemAlign::Stretch if auto => LineAlign::Stretch,
            _ => LineAlign::Start,
        }
    }
}
