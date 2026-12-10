//! Positioned boxes, after the flow (CSS 2.1 sections 9.3, 9.4.3 and 10.3.7, CSS
//! Positioned Layout 3, CSS Paged Media 3).
//!
//! - `relative` (and `sticky`, which has nothing to stick to in paged media) moves the
//!   box's fragments on every page by its offsets.
//! - `absolute` boxes leave a placeholder at their static position during layout; here
//!   they are laid out against the padding box of their containing block's first
//!   fragment (the nearest positioned ancestor), or the first page area.
//! - `fixed` boxes are laid out against the page area of every page. The copy on the
//!   page of their static position carries the content; the others are repeated copies,
//!   painted as artifacts.
//! - Running elements (`position: running(name)`) leave a placeholder too; here they are
//!   only recorded with their page, for the page-margin boxes ([`super::margin`]).

use std::collections::VecDeque;

use super::multicol::Region;
use super::pieces::Splitter;
use super::{
    Engine, Flow, Fragment, FragmentKind, PagedLayout, Rect, border_widths, definite_height, lpa,
    paddings,
};
use crate::boxes::{BoxId, BoxKind};
use crate::style::properties::{
    BreakBetween, ContentAlign, FlexDirection, Float, ItemAlign, Position,
};
use crate::style::values::LengthPercentageAuto;
use crate::text::LineItem;

/// An absolutely positioned or fixed box waiting to be placed.
struct Pending {
    id: BoxId,
    /// Page of the static position.
    page: usize,
    /// Static position.
    x: f32,
    y: f32,
    /// The outermost repeated copy it is inside, if any.
    repeated: Option<BoxId>,
}

/// Removes the placeholders below `fragments`, collecting them.
fn take_placeholders(
    fragments: &mut Vec<Fragment>,
    page: usize,
    repeated: Option<BoxId>,
    out: &mut Vec<Pending>,
) {
    let mut i = 0;
    while i < fragments.len() {
        if matches!(fragments[i].kind, FragmentKind::Placeholder) {
            let f = fragments.remove(i);
            out.push(Pending {
                id: f.id,
                page,
                x: f.rect.x,
                y: f.rect.y,
                repeated,
            });
            continue;
        }
        let rep = repeated.or(fragments[i].repeated.then_some(fragments[i].id));
        take_placeholders(&mut fragments[i].children, page, rep, out);
        i += 1;
    }
}

/// The first fragment of a box: its page and border box.
pub(super) fn find_fragment(layout: &PagedLayout, id: BoxId) -> Option<(usize, Rect)> {
    fn walk(f: &Fragment, id: BoxId) -> Option<Rect> {
        if f.id == id && matches!(f.kind, FragmentKind::Box) {
            return Some(f.rect);
        }
        f.children.iter().find_map(|c| walk(c, id))
    }
    layout.pages.iter().enumerate().find_map(|(i, page)| {
        page.fragments
            .iter()
            .find_map(|f| walk(f, id))
            .map(|r| (i, r))
    })
}
/// The containing block formed by an inline box (CSS 2.1 section 10.1, for
/// left-to-right text): from the start of the padding box of its first fragment to the
/// end of that of its last one. A box split around blocks inside it counts all its
/// parts, and a part on no line (a phantom line) is where its anonymous block is.
/// Horizontal positions are taken from the block each fragment is in, so that the last
/// one may be in another column; the height is the distance between them through the
/// fragments of the block they are both in.
fn inline_containing_block(
    layout: &PagedLayout,
    tree: &crate::boxes::BoxTree,
    id: BoxId,
    offset_of: &dyn Fn(BoxId, BoxId) -> (f32, f32),
) -> Option<(usize, Rect)> {
    let b = tree.get(id);
    // The parts of the box, in order: those of the same element in the tree.
    let parts: Vec<BoxId> = if b.node.is_some() {
        let mut parts = Vec::new();
        let mut stack: Vec<BoxId> = tree.root.into_iter().collect();
        while let Some(c) = stack.pop() {
            let x = tree.get(c);
            if x.kind == BoxKind::Inline && x.node == b.node && x.pseudo == b.pseudo {
                parts.push(c);
            }
            stack.extend(x.children.iter().rev().copied());
        }
        parts
    } else {
        vec![id]
    };
    // The block each part is in.
    let block_of = |mut c: BoxId| {
        while let Some(p) = tree.get(c).parent {
            if tree.get(p).kind != BoxKind::Inline {
                return p;
            }
            c = p;
        }
        c
    };
    // Every fragment of the parts: (page, rect, block fragment's x), in order.
    fn walk(
        f: &Fragment,
        parts: &[BoxId],
        blocks: &[(BoxId, (f32, f32))],
        page: usize,
        out: &mut Vec<(usize, Rect, f32)>,
    ) {
        if let FragmentKind::Line { line, .. } = &f.kind {
            for b in line.inline_boxes.iter().filter(|b| parts.contains(&b.id)) {
                out.push((
                    page,
                    Rect {
                        x: f.rect.x + b.x,
                        y: f.rect.y + b.y,
                        width: b.width,
                        height: b.height,
                    },
                    f.rect.x,
                ));
            }
            return;
        }
        if matches!(f.kind, FragmentKind::Box)
            && let Some(&(_, (dx, dy))) = blocks.iter().find(|b| b.0 == f.id)
            && !f
                .children
                .iter()
                .any(|c| matches!(c.kind, FragmentKind::Line { .. }))
        {
            // A phantom line: the part is where the block is, moved by the relative
            // offsets of the inline boxes.
            out.push((
                page,
                Rect {
                    x: f.rect.x + dx,
                    y: f.rect.y + dy,
                    height: 0.0,
                    width: 0.0,
                },
                f.rect.x,
            ));
        }
        for c in &f.children {
            walk(c, parts, blocks, page, out);
        }
    }
    let blocks: Vec<(BoxId, (f32, f32))> = parts
        .iter()
        .map(|&p| (block_of(p), p))
        .map(|(k, p)| (k, offset_of(p, k)))
        .collect();
    let mut found = Vec::new();
    for (i, page) in layout.pages.iter().enumerate() {
        for f in &page.fragments {
            walk(f, &parts, &blocks, i, &mut found);
        }
    }
    let &(page, first, first_block) = found.first()?;
    let &(last_page, last, last_block) = found.last()?;
    let s = &b.style;
    let border = border_widths(s);
    let start = first.x + border.left - first_block;
    let end = last.x + last.width - border.right - last_block;
    let (left, right) = if end >= start {
        (start, end)
    } else {
        (end, start)
    };
    // The distance from the first fragment's top to the last one's bottom, through
    // the fragments of the block around all the parts.
    let mut container = block_of(parts[0]);
    if tree.get(container).anonymous
        && let Some(p) = tree.get(container).parent
    {
        container = p;
    }
    let mut frames: Vec<(usize, Rect)> = Vec::new();
    fn frames_of(f: &Fragment, id: BoxId, page: usize, out: &mut Vec<(usize, Rect)>) {
        if f.id == id && matches!(f.kind, FragmentKind::Box) {
            out.push((page, f.rect));
            return;
        }
        for c in &f.children {
            frames_of(c, id, page, out);
        }
    }
    for (i, p) in layout.pages.iter().enumerate() {
        for f in &p.fragments {
            frames_of(f, container, i, &mut frames);
        }
    }
    let offset = |page: usize, x: f32, y: f32| -> Option<f32> {
        let mut before = 0.0;
        for &(p, r) in &frames {
            if p == page
                && x >= r.x - 0.01
                && x <= r.x + r.width + 0.01
                && y >= r.y - 0.01
                && y <= r.y + r.height + 0.01
            {
                return Some(before + y - r.y);
            }
            before += r.height;
        }
        None
    };
    let height = match (
        offset(page, first.x, first.y),
        offset(last_page, last.x, last.y + last.height),
    ) {
        (Some(a), Some(b)) => b - a,
        _ => last.y + last.height - first.y,
    };
    Some((
        page,
        Rect {
            x: first_block + left,
            y: first.y + border.top,
            width: (right - left).max(0.0),
            height: (height - border.top - border.bottom).max(0.0),
        },
    ))
}

/// Where an absolutely positioned box is placed from: the page and rectangle of its
/// containing block, its static position (page, x, y), and the last fragment of the box
/// that clips it in the block direction, if any.
#[derive(Clone, Copy)]
struct Anchor {
    page: usize,
    cb: Rect,
    static_pos: (usize, f32, f32),
    clip: Option<(usize, Rect)>,
    /// Where the containing box starts, to find its column: the top of `cb`, but for
    /// a grid area, the top of the grid container's border box.
    top: f32,
}

/// The last fragment of a box, with its page.
fn last_fragment(layout: &PagedLayout, id: BoxId) -> Option<(usize, Rect)> {
    fn walk(f: &Fragment, id: BoxId, out: &mut Option<Rect>) {
        if f.id == id && matches!(f.kind, FragmentKind::Box) {
            *out = Some(f.rect);
        }
        for c in &f.children {
            walk(c, id, out);
        }
    }
    let mut found = None;
    for (i, page) in layout.pages.iter().enumerate() {
        let mut r = None;
        for f in &page.fragments {
            walk(f, id, &mut r);
        }
        if let Some(r) = r {
            found = Some((i, r));
        }
    }
    found
}

/// The total height of the fragments of a box.
fn fragments_height(layout: &PagedLayout, id: BoxId) -> f32 {
    fn walk(f: &Fragment, id: BoxId) -> f32 {
        if f.id == id && matches!(f.kind, FragmentKind::Box) {
            return f.rect.height;
        }
        f.children.iter().map(|c| walk(c, id)).sum()
    }
    layout
        .pages
        .iter()
        .flat_map(|p| &p.fragments)
        .map(|f| walk(f, id))
        .sum()
}

impl Engine<'_> {
    /// Applies relative offsets, then places absolutely positioned and fixed boxes.
    pub(super) fn place_positioned(&mut self, layout: &mut PagedLayout, regions: &[Region]) {
        // Column boxes move with the relative offsets of their container.
        let mut containers: Vec<BoxId> = regions.iter().map(|g| g.container).collect();
        containers.dedup();
        let before: Vec<Option<(usize, Rect)>> = containers
            .iter()
            .map(|&c| find_fragment(layout, c))
            .collect();
        let mut pending = Vec::new();
        for (index, page) in layout.pages.iter_mut().enumerate() {
            let (w, h) = (
                page.geometry.content_width(),
                page.geometry.content_height(),
            );
            for f in &mut page.fragments {
                self.offset_relative(f, w, h);
            }
            take_placeholders(&mut page.fragments, index, None, &mut pending);
        }
        let mut all = regions.to_vec();
        for (c, before) in containers.iter().zip(before) {
            if let (Some((_, a)), Some((_, b))) = (before, find_fragment(layout, *c))
                && (a.x != b.x || a.y != b.y)
            {
                for g in all.iter_mut().filter(|g| g.container == *c) {
                    g.rect.x += b.x - a.x;
                    g.rect.y += b.y - a.y;
                }
            }
        }
        let mut queue: VecDeque<Pending> = pending.into();
        while let Some(p) = queue.pop_front() {
            let regions = &all[..];
            // A fixed box inside a transform or containment is positioned like an
            // absolutely positioned one.
            let fixed =
                self.tree.get(p.id).style.position == Position::Fixed && !self.fixed_in_box(p.id);
            // Fixed boxes wait for the absolutely positioned ones, which can add pages.
            if fixed
                && queue
                    .iter()
                    .any(|q| self.tree.get(q.id).style.position != Position::Fixed)
            {
                queue.push_back(p);
                continue;
            }
            // Running elements are only shown in page-margin boxes ([`super::margin`]).
            if self.tree.get(p.id).style.position == Position::Running {
                if p.repeated.is_none() {
                    layout.running.push((p.page, p.id));
                }
                continue;
            }
            // A fixed box in a repeated copy (of a fixed box, or of a table header or
            // footer) is already on every page from the original copy: placing it again
            // from each copy would multiply it by the pages at each level of nesting.
            if fixed && p.repeated.is_some() {
                continue;
            }
            // An absolutely positioned box in a repeated copy (a table header or footer)
            // is repeated only when its containing block is repeated with it.
            if !fixed
                && let Some(root) = p.repeated
                && !self.containing_block_inside(p.id, root)
            {
                continue;
            }
            let placed: Vec<(usize, Fragment)> = if fixed {
                // Laid out once per page area: pages of the same size share it.
                let mut last: Option<(Rect, Fragment)> = None;
                (0..layout.pages.len())
                    .map(|index| {
                        let g = layout.pages[index].geometry.clone();
                        let cb = Rect {
                            x: g.margin_left,
                            y: g.margin_top,
                            width: g.content_width(),
                            height: g.content_height(),
                        };
                        let mut f = match &last {
                            Some((at, f)) if *at == cb => f.clone(),
                            _ => {
                                let f = self.place_absolute(p.id, cb, (p.x, p.y));
                                last = Some((cb, f.clone()));
                                f
                            }
                        };
                        f.repeated = p.repeated.is_some() || index != p.page;
                        (index, f)
                    })
                    .collect()
            } else {
                let (page, cb, top) =
                    self.containing_block(layout, regions, p.id, (p.page, p.x, p.y));
                let s = &self.tree.get(p.id).style;
                let vertical_static = matches!(s.top, LengthPercentageAuto::Auto)
                    && matches!(s.bottom, LengthPercentageAuto::Auto);
                let page = if vertical_static { p.page } else { page };
                let mut f = self.place_absolute(p.id, cb, (p.x, p.y));
                f.repeated = p.repeated.is_some();
                let clip = self
                    .block_clipper(p.id)
                    .and_then(|c| last_fragment(layout, c));
                let at = Anchor {
                    page,
                    cb,
                    static_pos: (p.page, p.x, p.y),
                    clip,
                    top,
                };
                self.through_columns(regions, p.id, at, f)
                    .into_iter()
                    .flat_map(|(page, f)| self.through_pages(layout, page, f))
                    .collect()
            };
            for (index, mut f) in placed {
                let Some(page) = layout.pages.get_mut(index) else {
                    continue;
                };
                let (w, h) = (f.rect.width, f.rect.height);
                // Its own translation moves each fragment, by percentages of its size.
                if let Some((tx, ty)) = self.tree.get(f.id).style.transform.translation() {
                    let (dx, dy) = (tx.resolve(w), ty.resolve(h));
                    if dx != 0.0 || dy != 0.0 {
                        f.translate(dx, dy);
                    }
                }
                for c in &mut f.children {
                    self.offset_relative(c, w, h);
                }
                // The columns of multi-column containers inside it, where it is.
                self.unstash_regions(&f, index, &mut all);
                let mut nested = Vec::new();
                let repeated = f.repeated.then_some(p.repeated.unwrap_or(f.id));
                let mut one = vec![f];
                take_placeholders(&mut one[0].children, index, repeated, &mut nested);
                queue.extend(nested);
                page.fragments.extend(one);
            }
        }
    }

    /// Adds the stashed column boxes ([`Engine::stash_regions`]) of the multi-column
    /// containers in `f`, on page `page`, to `regions`.
    fn unstash_regions(&mut self, f: &Fragment, page: usize, regions: &mut Vec<Region>) {
        if self.stashed_regions.is_empty() {
            return;
        }
        fn walk(f: &Fragment, out: &mut Vec<(BoxId, Rect)>) {
            if matches!(f.kind, FragmentKind::Box) {
                out.push((f.id, f.rect));
            }
            for c in &f.children {
                walk(c, out);
            }
        }
        let mut boxes = Vec::new();
        walk(f, &mut boxes);
        for (id, rect) in boxes {
            if regions.iter().any(|g| g.container == id) {
                continue;
            }
            if let Some((at, list)) = self.stashed_regions.get(&id) {
                let (dx, dy) = (rect.x - at.x, rect.y - at.y);
                regions.extend(list.iter().map(|g| Region {
                    page,
                    rect: Rect {
                        x: g.rect.x + dx,
                        y: g.rect.y + dy,
                        ..g.rect
                    },
                    ..*g
                }));
            }
        }
    }

    /// Moves the fragments of relatively positioned boxes below `f`; `cb_width` and
    /// `cb_height` are the size of the containing block of `f`.
    fn offset_relative(&self, f: &mut Fragment, cb_width: f32, cb_height: f32) {
        if matches!(f.kind, FragmentKind::Box) {
            // A block inside relatively positioned inline boxes moves with them.
            let (mut dx, mut dy) = (0.0, 0.0);
            for &w in self.tree.inline_wrappers(f.id) {
                let s = &self.tree.get(w).style;
                if matches!(s.position, Position::Relative | Position::Sticky) {
                    dx += lpa(&s.left, cb_width)
                        .or_else(|| lpa(&s.right, cb_width).map(|r| -r))
                        .unwrap_or(0.0);
                    dy += lpa(&s.top, cb_height)
                        .or_else(|| lpa(&s.bottom, cb_height).map(|b| -b))
                        .unwrap_or(0.0);
                }
            }
            // So does a float among the inline content of relatively positioned inline
            // boxes.
            let b = self.tree.get(f.id);
            if b.style.float != Float::None
                && let Some(p) = b.parent
                && self.tree.get(p).kind == BoxKind::Inline
            {
                let mut block = p;
                while self.tree.get(block).kind == BoxKind::Inline
                    && let Some(a) = self.tree.get(block).parent
                {
                    block = a;
                }
                let (ix, iy) = self.inline_offset(p, block, cb_width, cb_height);
                dx += ix;
                dy += iy;
            }
            if dx != 0.0 || dy != 0.0 {
                f.translate(dx, dy);
            }
            let s = &self.tree.get(f.id).style;
            if matches!(s.position, Position::Relative | Position::Sticky) {
                let dx = lpa(&s.left, cb_width)
                    .or_else(|| lpa(&s.right, cb_width).map(|r| -r))
                    .unwrap_or(0.0);
                let dy = lpa(&s.top, cb_height)
                    .or_else(|| lpa(&s.bottom, cb_height).map(|b| -b))
                    .unwrap_or(0.0);
                if dx != 0.0 || dy != 0.0 {
                    f.translate(dx, dy);
                }
            }
            // A translation moves each fragment, by percentages of its own size.
            if let Some((tx, ty)) = s.transform.translation() {
                let (dx, dy) = (tx.resolve(f.rect.width), ty.resolve(f.rect.height));
                if dx != 0.0 || dy != 0.0 {
                    f.translate(dx, dy);
                }
            }
        }
        // Placeholders on phantom lines (directly in the block) move with the relative
        // offsets of the inline boxes they are in.
        if matches!(f.kind, FragmentKind::Box) {
            let block = f.id;
            for c in &mut f.children {
                if matches!(c.kind, FragmentKind::Placeholder)
                    && let Some(p) = self.tree.get(c.id).parent
                {
                    let (dx, dy) = self.inline_offset(p, block, cb_width, cb_height);
                    if dx != 0.0 || dy != 0.0 {
                        c.translate(dx, dy);
                    }
                }
            }
        }
        // Relatively positioned inline boxes move the text and atomic inlines in them
        // (CSS 2.1 section 9.4.3).
        if let FragmentKind::Line { line, .. } = &mut f.kind {
            let block = f.id;
            for item in &mut line.items {
                if let LineItem::Glyphs(run) = item {
                    let (dx, dy) = self.inline_offset(run.id, block, cb_width, cb_height);
                    if dx != 0.0 || dy != 0.0 {
                        for g in &mut run.glyphs {
                            g.x += dx;
                        }
                        run.baseline += dy;
                    }
                }
            }
            for b in &mut line.inline_boxes {
                let (dx, dy) = self.inline_offset(b.id, block, cb_width, cb_height);
                b.x += dx;
                b.y += dy;
            }
            for c in &mut f.children {
                let parent = self.tree.get(c.id).parent;
                if let Some(p) = parent {
                    let (dx, dy) = self.inline_offset(p, block, cb_width, cb_height);
                    if dx != 0.0 || dy != 0.0 {
                        c.translate(dx, dy);
                    }
                }
            }
        }
        // (Percentages refer to the content box of the containing block.)
        let (mut w, mut h) = (f.rect.width, f.rect.height);
        if matches!(f.kind, FragmentKind::Box) {
            let s = &self.tree.get(f.id).style;
            let b = border_widths(s);
            let p = paddings(s, w);
            w = (w - b.left - b.right - p.left - p.right).max(0.0);
            h = (h - b.top - b.bottom - p.top - p.bottom).max(0.0);
        }
        for c in &mut f.children {
            self.offset_relative(c, w, h);
        }
    }

    /// The sum of the relative offsets of the inline boxes from `id` up to `block`.
    fn inline_offset(&self, id: BoxId, block: BoxId, cb_width: f32, cb_height: f32) -> (f32, f32) {
        let (mut dx, mut dy) = (0.0, 0.0);
        let mut cur = Some(id);
        while let Some(c) = cur
            && c != block
        {
            let b = self.tree.get(c);
            if b.kind == BoxKind::Inline
                && matches!(b.style.position, Position::Relative | Position::Sticky)
            {
                let s = &b.style;
                dx += lpa(&s.left, cb_width)
                    .or_else(|| lpa(&s.right, cb_width).map(|r| -r))
                    .unwrap_or(0.0);
                dy += lpa(&s.top, cb_height)
                    .or_else(|| lpa(&s.bottom, cb_height).map(|b| -b))
                    .unwrap_or(0.0);
            }
            cur = b.parent;
        }
        (dx, dy)
    }

    /// An absolutely positioned box whose containing block (`cb`, on `page`) is in the
    /// columns of a multi-column container: the part below the column continues at the
    /// top of the next column (CSS Positioned Layout 3, section 4.3).
    fn through_columns(
        &self,
        regions: &[Region],
        id: BoxId,
        at: Anchor,
        f: Fragment,
    ) -> Vec<(usize, Fragment)> {
        let Anchor {
            page,
            cb,
            static_pos,
            clip,
            top,
        } = at;
        // Relative offsets of the boxes around it moved its containing block and static
        // position, but not the columns: it flows through them unmoved, then moves.
        let (mut dx, mut dy) = (0.0, 0.0);
        let mut cur = self.tree.get(id).parent;
        while let Some(a) = cur {
            if regions.iter().any(|g| g.container == a) {
                break;
            }
            // (With the inline boxes it was inside, for a block split out of them.)
            for &w in std::iter::once(&a).chain(self.tree.inline_wrappers(a)) {
                let s = &self.tree.get(w).style;
                if matches!(s.position, Position::Relative | Position::Sticky) {
                    dx += lpa(&s.left, cb.width)
                        .or_else(|| lpa(&s.right, cb.width).map(|r| -r))
                        .unwrap_or(0.0);
                    dy += lpa(&s.top, cb.height)
                        .or_else(|| lpa(&s.bottom, cb.height).map(|b| -b))
                        .unwrap_or(0.0);
                }
            }
            cur = self.tree.get(a).parent;
        }
        if cur.is_none() || (dx == 0.0 && dy == 0.0) {
            return self.through_columns_at(regions, id, at, f);
        }
        let mut f = f;
        f.translate(-dx, -dy);
        let cb = Rect {
            x: cb.x - dx,
            y: cb.y - dy,
            ..cb
        };
        let static_pos = (static_pos.0, static_pos.1 - dx, static_pos.2 - dy);
        let clip = clip.map(|(p, r)| {
            (
                p,
                Rect {
                    x: r.x - dx,
                    y: r.y - dy,
                    ..r
                },
            )
        });
        let at = Anchor {
            page,
            cb,
            static_pos,
            clip,
            top: top - dy,
        };
        let mut out = self.through_columns_at(regions, id, at, f);
        for (_, f) in &mut out {
            f.translate(dx, dy);
        }
        out
    }

    /// [`Self::through_columns`] with the relative offsets around the box undone.
    fn through_columns_at(
        &self,
        regions: &[Region],
        id: BoxId,
        at: Anchor,
        f: Fragment,
    ) -> Vec<(usize, Fragment)> {
        let Anchor {
            page,
            cb,
            static_pos,
            clip,
            top: cb_top,
        } = at;
        // The innermost multi-column container around the containing block (a box
        // whose containing block is the container itself is not in its columns).
        let cb_box = self.containing_box(id);
        // (Inside a monolithic containing block nothing is fragmented.)
        if cb_box.is_some_and(|c| self.tree.get(c).style.monolithic()) {
            return vec![(page, f)];
        }
        let mut cur = cb_box.and_then(|c| self.tree.get(c).parent);
        // (The static block position of a flex child, though, aligned in its
        // fragmented container, is in the columns of a multi-column containing block.)
        // It is placed in its column, not split across the next ones.
        let s = &self.tree.get(id).style;
        let mut static_only = false;
        if matches!(s.top, LengthPercentageAuto::Auto)
            && matches!(s.bottom, LengthPercentageAuto::Auto)
            && self.flex_static.contains_key(&id)
            && let Some(c) = cb_box
            && regions.iter().any(|g| g.container == c)
        {
            cur = Some(c);
            static_only = true;
        }
        let container = loop {
            let Some(c) = cur else {
                return vec![(page, f)];
            };
            if regions.iter().any(|g| g.container == c) {
                break c;
            }
            cur = self.tree.get(c).parent;
        };
        let mut columns: Vec<Region> = regions
            .iter()
            .filter(|g| g.container == container)
            .copied()
            .collect();
        let inside = |g: &Region, x: f32, y: f32| {
            g.page == page
                && x >= g.rect.x - 0.01
                && x < g.rect.x + g.rect.width - 0.01
                && y >= g.rect.y - 0.01
                && y < g.rect.y + g.rect.height
        };
        // Content past the last column overflows into more columns beside it, as tall
        // as the last one (CSS Multi-column Layout 1, section 8.2).
        let n = columns.len();
        let last = columns[n - 1];
        let pitch = match n {
            2.. if columns[n - 2].page == last.page && columns[n - 2].rect.y == last.rect.y => {
                last.rect.x - columns[n - 2].rect.x
            }
            _ => last.rect.width,
        };
        let extra = |i: usize| Region {
            rect: Rect {
                x: last.rect.x + i as f32 * pitch,
                ..last.rect
            },
            start: last.start + i as f32 * last.rect.height,
            ..last
        };
        // A containing block or static position in those overflow columns.
        if last.overflows && last.rect.height > 0.0 && pitch > 0.0 {
            let right = cb.x.max(if static_pos.0 == page {
                static_pos.1
            } else {
                cb.x
            });
            while columns.len() < n + 1000
                && columns[columns.len() - 1].page == page
                && columns[columns.len() - 1].rect.x + pitch <= right + 0.01
            {
                columns.push(extra(columns.len() - n + 1));
            }
        }
        // A static position in another column than the containing block's is an
        // offset in that column: the box is positioned against the column of each
        // coordinate, then flows from the column of its block position.
        let s = &self.tree.get(id).style;
        let static_column = columns.iter().position(|g| {
            g.page == static_pos.0
                && static_pos.1 >= g.rect.x - 0.01
                && static_pos.1 < g.rect.x + g.rect.width - 0.01
                && static_pos.2 >= g.rect.y - 0.01
                && static_pos.2 <= g.rect.y + g.rect.height + 0.01
        });
        let horizontal_static = matches!(s.left, LengthPercentageAuto::Auto)
            && matches!(s.right, LengthPercentageAuto::Auto);
        let vertical_static = matches!(s.top, LengthPercentageAuto::Auto)
            && matches!(s.bottom, LengthPercentageAuto::Auto);
        // The column of the top of the containing block, or the first one below it
        // (the containing block may start above the columns, in a spanner).
        let Some(k) = columns
            .iter()
            .position(|g| inside(g, cb.x, cb_top))
            .or_else(|| {
                columns.iter().position(|g| {
                    g.page == page
                        && g.rect.height > 0.0
                        && g.rect.y >= cb_top - 0.01
                        && g.rect.y < cb.y + cb.height
                })
            })
            .or(static_column)
        else {
            return vec![(page, f)];
        };
        let mut f = f;
        let xc = static_column.filter(|_| horizontal_static).unwrap_or(k);
        let k = static_column.filter(|_| vertical_static).unwrap_or(k);
        f.translate(columns[k].rect.x - columns[xc].rect.x, 0.0);
        // The top of the box in the content of the container, and its column.
        let top = columns[k].start + (f.rect.y - columns[k].rect.y);
        if last.overflows && last.rect.height > 0.0 {
            while extra(columns.len() - n + 1).start <= top + 0.01 && columns.len() < n + 1000 {
                columns.push(extra(columns.len() - n + 1));
            }
        }
        let Some(mut j) = columns
            .iter()
            .rposition(|g| g.start <= top + 0.01)
            .filter(|_| top >= -0.01)
        else {
            return vec![(page, f)];
        };
        f.translate(
            columns[j].rect.x - columns[k].rect.x,
            columns[j].rect.y + (top - columns[j].start) - f.rect.y,
        );
        if static_only {
            return vec![(columns[j].page, f)];
        }
        // Inside a box that clips in the block direction, nothing goes on past the end
        // of its last fragment: no columns are made for what is clipped.
        let clip_end = clip.and_then(|(p, r)| {
            let bottom = r.y + r.height;
            columns
                .iter()
                .find(|g| {
                    g.page == p
                        && r.x >= g.rect.x - 0.01
                        && r.x < g.rect.x + g.rect.width - 0.01
                        && bottom >= g.rect.y - 0.01
                        && bottom <= g.rect.y + g.rect.height + 0.01
                })
                .map(|g| g.start + bottom - g.rect.y)
        });
        if clip_end.is_some_and(|e| top >= e - 0.01) {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut rest = vec![f];
        loop {
            let g = columns[j];
            let bottom = g.rect.y + g.rect.height;
            let end = rest
                .iter()
                .map(|f| self.visible_extent(f))
                .fold(0.0, f32::max);
            if end <= bottom + 0.01 || g.rect.height <= 0.0 {
                break;
            }
            if clip_end.is_some_and(|e| g.start + g.rect.height >= e - 0.01) {
                break;
            }
            if j + 1 == columns.len() {
                if !last.overflows || columns.len() > n + 1000 {
                    break;
                }
                columns.push(extra(columns.len() - n + 1));
            }
            let next = columns[j + 1];
            let splitter = Splitter {
                lanes: false,
                tree: self.tree,
                page: g.rect.height,
                full: g.rect.height,
                strict: false,
                slice_tall: false,
                at_top: false,
            };
            let (first, mut below) = splitter.split(rest, bottom);
            out.extend(first.into_iter().map(|f| (g.page, f)));
            for f in &mut below {
                f.translate(next.rect.x - g.rect.x, next.rect.y - bottom);
            }
            rest = below;
            j += 1;
        }
        out.extend(rest.into_iter().map(|f| (columns[j].page, f)));
        out
    }

    /// An absolutely positioned box below the page area of `page` (CSS Positioned
    /// Layout 3, section 4.3, CSS Fragmentation 3): the part below continues at the top
    /// of the next page area, on pages added after the last one when needed.
    fn through_pages(
        &self,
        layout: &mut PagedLayout,
        page: usize,
        f: Fragment,
    ) -> Vec<(usize, Fragment)> {
        // Inside a box that clips its overflow, nothing goes past it.
        let mut cur = self.tree.get(f.id).parent;
        while let Some(a) = cur {
            let s = &self.tree.get(a).style;
            if s.overflow_x.clips() || s.overflow_y.clips() {
                return vec![(page, f)];
            }
            cur = self.tree.get(a).parent;
        }
        let mut out = Vec::new();
        let mut f = f;
        let mut page = page;
        // A box that starts above the page area starts on an earlier page.
        while page > 0 {
            let (Some(g), Some(prev)) = (
                layout.pages.get(page).map(|p| p.geometry.clone()),
                layout.pages.get(page - 1).map(|p| p.geometry.clone()),
            ) else {
                break;
            };
            if f.rect.y >= g.area_top() - 0.01 || prev.content_height() <= 0.0 {
                break;
            }
            let dy = prev.area_top() + prev.content_height() - g.area_top();
            f.translate(0.0, dy);
            page -= 1;
        }
        let mut rest = vec![f];
        let mut index = page;
        // A guard against content that never fits (a box that keeps growing).
        while index < page + 1000 {
            let Some(g) = layout.pages.get(index).map(|p| p.geometry.clone()) else {
                break;
            };
            let bottom = g.area_top() + g.content_height();
            let end = rest
                .iter()
                .map(|f| self.visible_extent(f))
                .fold(0.0, f32::max);
            // A forced page break inside the box ends the page there.
            let top = rest.iter().map(|f| f.rect.y).fold(f32::INFINITY, f32::min);
            let forced = self.forced_break(&rest, top, bottom.min(end));
            if forced.is_none() && (end <= bottom + 0.01 || g.content_height() <= 0.0) {
                break;
            }
            let page_bottom = bottom;
            let bottom = forced.unwrap_or(bottom);
            let splitter = Splitter {
                lanes: false,
                tree: self.tree,
                page: g.content_height(),
                full: g.content_height(),
                strict: false,
                slice_tall: true,
                at_top: false,
            };
            let (mut first, mut below) = splitter.split(rest, bottom);
            if forced.is_some() {
                // Boxes broken by it extend to the end of the page (CSS Fragmentation 3,
                // section 5.4).
                fn stretch(f: &mut Fragment, bottom: f32) {
                    if f.continues_after {
                        f.rect.height = (bottom - f.rect.y).max(f.rect.height);
                        for c in &mut f.children {
                            stretch(c, bottom);
                        }
                    }
                }
                for f in &mut first {
                    stretch(f, page_bottom);
                }
            }
            out.extend(first.into_iter().map(|f| (index, f)));
            if below.is_empty() {
                return out;
            }
            if index + 1 == layout.pages.len() {
                self.add_page(layout);
            }
            let next = layout.pages[index + 1].geometry.clone();
            let dx = next.area_left() - g.area_left();
            for f in &mut below {
                f.translate(dx, next.area_top() - bottom);
            }
            rest = below;
            index += 1;
        }
        out.extend(rest.into_iter().map(|f| (index, f)));
        out
    }

    /// The highest forced page break among the fragments, strictly between `top` and
    /// `bottom`: before a box with a forced `break-before`, or after one with a forced
    /// `break-after` that has content after it.
    fn forced_break(&self, fragments: &[Fragment], top: f32, bottom: f32) -> Option<f32> {
        let forces = |v: BreakBetween| {
            matches!(
                v,
                BreakBetween::Page
                    | BreakBetween::Left
                    | BreakBetween::Right
                    | BreakBetween::Recto
                    | BreakBetween::Verso
            )
        };
        let mut best: Option<f32> = None;
        let mut consider = |y: f32| {
            if y > top + 0.01 && y < bottom - 0.01 {
                best = Some(best.map_or(y, |b| b.min(y)));
            }
        };
        for (i, f) in fragments.iter().enumerate() {
            if !matches!(f.kind, FragmentKind::Box) {
                continue;
            }
            let s = &self.tree.get(f.id).style;
            if forces(s.break_before) {
                consider(f.rect.y);
            }
            if forces(s.break_after) && i + 1 < fragments.len() {
                consider(f.rect.y + f.rect.height);
            }
            if let Some(y) = self.forced_break(&f.children, top, bottom) {
                consider(y);
            }
        }
        best
    }

    /// The bottom of a fragment's border box or of its overflowing content, unless it
    /// clips it.
    fn visible_extent(&self, f: &Fragment) -> f32 {
        let bottom = f.rect.y + f.rect.height;
        let s = &self.tree.get(f.id).style;
        if matches!(f.kind, FragmentKind::Box) && (s.overflow_y.clips() || s.overflow_x.clips()) {
            return bottom;
        }
        f.children
            .iter()
            .map(|c| self.visible_extent(c))
            .fold(bottom, f32::max)
    }

    /// Adds a page after the last one, with the same name, for content that overflows
    /// it.
    fn add_page(&self, layout: &mut PagedLayout) {
        let index = layout.pages.len();
        let name = layout.pages.last().and_then(|p| p.name.clone());
        let root = self.tree.root.map(|r| (*self.tree.get(r).style).clone());
        let geometry = super::page::page_context(
            self.page_rules,
            index,
            false,
            name.as_deref(),
            root.as_ref(),
        )
        .0;
        layout.pages.push(super::Page {
            geometry,
            blank: false,
            name,
            number: index as i32 + 1,
            fragments: Vec::new(),
            footnote_area: None,
        });
    }

    /// Whether a box with `style` is the containing block of positioned box `id`.
    pub(super) fn makes_containing_block(
        &self,
        id: BoxId,
        style: &crate::style::ComputedStyle,
    ) -> bool {
        if self.tree.get(id).style.position == Position::Fixed {
            style.contains_fixed()
        } else {
            style.contains_positioned()
        }
    }

    /// The nearest box that clips positioned box `id` in the block direction (its
    /// containing block or an ancestor of it), up to (not including) its multi-column
    /// container.
    fn block_clipper(&self, id: BoxId) -> Option<BoxId> {
        let mut cur = self.containing_box(id);
        while let Some(a) = cur {
            let s = &self.tree.get(a).style;
            if s.column_count.is_some() || s.column_width.is_some() {
                return None;
            }
            if s.overflow_y.clips() {
                return Some(a);
            }
            cur = self.tree.get(a).parent;
        }
        None
    }

    /// Whether fixed positioned box `id` has a containing block other than the page:
    /// an ancestor with a transform or containment.
    fn fixed_in_box(&self, id: BoxId) -> bool {
        self.ancestors(id)
            .into_iter()
            .any(|a| self.tree.get(a).style.contains_fixed())
    }

    /// The ancestors of a box, nearest first, with the inline boxes that blocks among
    /// them were split out of (each before the block's parent).
    fn ancestors(&self, id: BoxId) -> Vec<BoxId> {
        let mut out = Vec::new();
        let mut cur = id;
        loop {
            out.extend(self.tree.inline_wrappers(cur).iter().copied());
            match self.tree.get(cur).parent {
                Some(p) => {
                    out.push(p);
                    cur = p;
                }
                None => return out,
            }
        }
    }

    /// The containing block box of absolutely positioned box `id`: its nearest
    /// positioned ancestor that is not inline.
    /// The innermost multi-column container around box `id` (with columns in
    /// `regions`).
    fn multicol_of(&self, regions: &[Region], id: BoxId) -> Option<BoxId> {
        self.ancestors(id)
            .into_iter()
            .find(|&a| regions.iter().any(|g| g.container == a))
    }

    pub(super) fn containing_box(&self, id: BoxId) -> Option<BoxId> {
        let mut cur = self.tree.get(id).parent;
        let mut positioned = false;
        while let Some(a) = cur {
            let b = self.tree.get(a);
            positioned |= self.makes_containing_block(id, &b.style);
            if positioned && b.kind != BoxKind::Inline {
                return Some(a);
            }
            cur = b.parent;
        }
        None
    }

    /// Whether the containing block of absolutely positioned box `id` (its nearest
    /// positioned ancestor) is `root` or inside it.
    fn containing_block_inside(&self, id: BoxId, root: BoxId) -> bool {
        let mut cur = self.tree.get(id).parent;
        let mut positioned = false;
        while let Some(a) = cur {
            let style = &self.tree.get(a).style;
            if a == root {
                // (A row group has no fragments: a copy of its row is one of it.)
                let group = self
                    .tree
                    .get(a)
                    .parent
                    .filter(|&g| self.tree.get(g).kind == BoxKind::TableRowGroup)
                    .is_some_and(|g| self.makes_containing_block(id, &self.tree.get(g).style));
                return positioned || self.makes_containing_block(id, style) || group;
            }
            positioned |= self.makes_containing_block(id, style);
            cur = self.tree.get(a).parent;
        }
        false
    }

    /// The containing block of absolutely positioned box `id`: the padding box of its
    /// nearest positioned ancestor that has a fragment (from its first fragment, as tall
    /// as all of them), or the page area of the first page; with its page, and where
    /// its box starts (see [`Anchor::top`]). `placeholder` is where its placeholder is.
    fn containing_block(
        &self,
        layout: &PagedLayout,
        regions: &[Region],
        id: BoxId,
        placeholder: (usize, f32, f32),
    ) -> (usize, Rect, f32) {
        let mut positioned = false;
        for a in self.ancestors(id) {
            let b = self.tree.get(a);
            positioned |= self.makes_containing_block(id, &b.style);
            // An inline ancestor: from its fragments on the lines.
            if positioned
                && b.kind == BoxKind::Inline
                && let Some(cb) = inline_containing_block(layout, self.tree, a, &|p, k| {
                    self.inline_offset(p, k, 0.0, 0.0)
                })
            {
                return (cb.0, cb.1, cb.1.y);
            }
            // (Without them, the block around it stands in for it.)
            if positioned
                && b.kind != BoxKind::Inline
                && let Some((page, r)) = find_fragment(layout, a)
            {
                // A fragmented containing block is as tall as all its fragments: its
                // box as if it were laid out in one piece.
                let r = Rect {
                    height: fragments_height(layout, a).max(r.height),
                    ..r
                };
                let border = border_widths(&b.style);
                let padding_box = Rect {
                    x: r.x + border.left,
                    y: r.y + border.top,
                    width: (r.width - border.left - border.right).max(0.0),
                    height: (r.height - border.top - border.bottom).max(0.0),
                };
                // A grid container's child that names grid lines: its grid area. An
                // area that reaches the padding box's bottom follows the container's
                // fragments down.
                if self.tree.get(id).parent == Some(a)
                    && let Some(area) = self.grid_areas.get(&id)
                {
                    let bottom = padding_box.y + padding_box.height;
                    // It moves down with its rows, by the space the breaks above them
                    // took (its placeholder is at its top).
                    let multicol = self.multicol_of(regions, id);
                    let (pp, px, py) = placeholder;
                    let shift = match (
                        flow_offset(layout, regions, multicol, pp, px, py),
                        flow_offset(layout, regions, multicol, page, r.x, r.y),
                    ) {
                        (Some(placed), Some(start)) => (placed - start - area.y).max(0.0),
                        _ => 0.0,
                    };
                    let y = r.y + area.y + shift;
                    let height = if area.y + area.height >= r.height - border.bottom - 0.01 {
                        bottom - y
                    } else {
                        area.height
                    };
                    return (
                        page,
                        Rect {
                            x: r.x + area.x,
                            y,
                            width: area.width,
                            height: height.max(0.0),
                        },
                        r.y,
                    );
                }
                return (page, padding_box, padding_box.y);
            }
        }
        let g = layout
            .pages
            .first()
            .map(|p| p.geometry.clone())
            .unwrap_or_default();
        (
            0,
            Rect {
                x: g.margin_left,
                y: g.margin_top,
                width: g.content_width(),
                height: g.content_height(),
            },
            g.margin_top,
        )
    }

    /// Lays out an absolutely positioned box in the containing block `cb` (a padding
    /// box) with the static position `static_pos`; returns its fragment in place.
    pub(super) fn place_absolute(
        &mut self,
        id: BoxId,
        cb: Rect,
        static_pos: (f32, f32),
    ) -> Fragment {
        let b = self.tree.get(id);
        let s = b.style.clone();
        let replaced = matches!(b.kind, BoxKind::Replaced(_));
        let cb_w = cb.width;
        let left = lpa(&s.left, cb_w);
        let right = lpa(&s.right, cb_w);
        let top = lpa(&s.top, cb.height);
        let bottom = lpa(&s.bottom, cb.height);
        let auto_margin_left = matches!(s.margin_left, LengthPercentageAuto::Auto);
        let auto_margin_right = matches!(s.margin_right, LengthPercentageAuto::Auto);
        let mut margin_left = lpa(&s.margin_left, cb_w).unwrap_or(0.0);
        let mut margin_right = lpa(&s.margin_right, cb_w).unwrap_or(0.0);
        let margin_top = lpa(&s.margin_top, cb_w).unwrap_or(0.0);
        let margin_bottom = lpa(&s.margin_bottom, cb_w).unwrap_or(0.0);
        let auto_width = matches!(s.width, LengthPercentageAuto::Auto) && !replaced;

        // CSS 2.1 section 10.3.7, for left-to-right text.
        let border_box = match (left, right) {
            (Some(l), Some(r)) if auto_width => {
                let border = border_widths(&s);
                let padding = paddings(&s, cb_w);
                let extra = border.left + border.right + padding.left + padding.right;
                (cb_w - l - r - margin_left - margin_right).max(extra)
            }
            _ if auto_width => {
                let available = cb_w - left.unwrap_or(0.0) - right.unwrap_or(0.0);
                self.horizontal(id, available.max(0.0), true).border_box()
            }
            _ => self.horizontal(id, cb_w, true).border_box(),
        };
        if let (Some(l), Some(r)) = (left, right)
            && !auto_width
            && auto_margin_left
            && auto_margin_right
        {
            // Centered between the offsets.
            let free = cb_w - l - r - border_box;
            margin_left = (free / 2.0).max(0.0);
            margin_right = free - margin_left;
        }
        let x = match (left, right) {
            (Some(l), _) => cb.x + l + margin_left,
            (None, Some(r)) => cb.x + cb_w - r - margin_right - border_box,
            (None, None) => static_pos.0 + margin_left,
        };

        self.forced_width.insert(id, border_box);
        self.positioned_basis.insert(id, cb.height);
        // Stretched between the offsets, its height is definite: percentages inside
        // resolve against it.
        let stretched = match (top, bottom) {
            (Some(t), Some(bm)) if definite_height(&s.height).is_none() && !replaced => {
                let (b, p) = (border_widths(&s), paddings(&s, cb_w));
                Some(
                    (cb.height
                        - t
                        - bm
                        - margin_top
                        - margin_bottom
                        - b.top
                        - b.bottom
                        - p.top
                        - p.bottom)
                        .max(0.0),
                )
            }
            _ => None,
        };
        let forced = stretched.map(|h| self.forced_basis.insert(id, h));
        let mut flow = Flow::unfragmented();
        self.layout_block(&mut flow, id, 0.0, cb_w, true, None);
        self.forced_width.remove(&id);
        self.positioned_basis.remove(&id);
        match forced {
            Some(Some(old)) => {
                self.forced_basis.insert(id, old);
            }
            Some(None) => {
                self.forced_basis.remove(&id);
            }
            None => {}
        }
        let regions = std::mem::take(&mut flow.regions);
        let fragments: Vec<Fragment> = flow
            .finish()
            .into_iter()
            .flat_map(|p| p.fragments)
            .collect();
        self.stash_regions(regions, &fragments);
        let mut fragment = fragments
            .into_iter()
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
        if let (Some(t), Some(bm)) = (top, bottom)
            && definite_height(&s.height).is_none()
            && !replaced
        {
            // Stretched between the offsets.
            fragment.rect.height = (cb.height - t - bm - margin_top - margin_bottom).max(0.0);
        }
        let height = fragment.rect.height;
        let grid_area = self.grid_area_static(id);
        let (x, static_y) = match self.flex_static.get(&id) {
            Some(&area) if grid_area.is_none() => {
                // A container that is the containing block is as tall as its fragments
                // together: space consumed by breaks counts.
                let mut area = area;
                if let Some(parent) = self.tree.get(id).parent
                    && self.tree.get(parent).style.position != Position::Static
                {
                    let ps = &self.tree.get(parent).style;
                    let p = paddings(ps, cb_w);
                    area.1 = area.1.max(cb.height - p.top - p.bottom);
                }
                let (dx, dy) = self.flex_static_offset(
                    id,
                    area,
                    (
                        border_box + margin_left + margin_right,
                        height + margin_top + margin_bottom,
                    ),
                );
                (
                    if left.is_none() && right.is_none() {
                        x + dx
                    } else {
                        x
                    },
                    static_pos.1 + dy,
                )
            }
            _ => match grid_area {
                // In its grid area, aligned by `justify-self` and `align-self` (CSS
                // Box Alignment 3, section 6.1).
                Some((jx, ay)) => {
                    let (fx, fy) = (
                        cb.width - border_box - margin_left - margin_right,
                        cb.height - height - margin_top - margin_bottom,
                    );
                    (
                        if left.is_none() && right.is_none() {
                            cb.x + margin_left + jx * fx
                        } else {
                            x
                        },
                        cb.y + ay * fy,
                    )
                }
                None => (x, static_pos.1),
            },
        };
        let y = match (top, bottom) {
            (Some(t), _) => cb.y + t + margin_top,
            (None, Some(bm)) => cb.y + cb.height - bm - margin_bottom - height,
            (None, None) => static_y + margin_top,
        };
        fragment.translate(x - fragment.rect.x, y - fragment.rect.y);
        fragment
    }

    /// For an absolutely positioned child whose containing block is its grid area,
    /// the fractions of the free space before it, inline and block, that its
    /// self-alignment puts there (`normal` and `stretch` as `start`).
    fn grid_area_static(&self, id: BoxId) -> Option<(f32, f32)> {
        let parent = self.tree.get(id).parent?;
        let ps = &self.tree.get(parent).style;
        if ps.position == Position::Static || !self.grid_areas.contains_key(&id) {
            return None;
        }
        Some(self_alignment(&self.tree.get(id).style, ps))
    }

    /// The offset of the static position of an absolutely positioned child of a flex
    /// container whose content box is `area`, for its margin box `outer`: aligned as
    /// if it were the sole flex item (CSS Flexbox 1, section 4.1).
    fn flex_static_offset(&self, id: BoxId, area: (f32, f32), outer: (f32, f32)) -> (f32, f32) {
        let Some(parent) = self.tree.get(id).parent else {
            return (0.0, 0.0);
        };
        let ps = &self.tree.get(parent).style;
        let s = &self.tree.get(id).style;
        if matches!(self.tree.get(parent).kind, BoxKind::Grid) {
            // As the sole grid item of an area that is the whole grid (CSS Grid
            // Layout 1, section 9.2).
            let (inline, block) = self_alignment(s, ps);
            return (inline * (area.0 - outer.0), block * (area.1 - outer.1));
        }
        let column = matches!(
            ps.flex_direction,
            FlexDirection::Column | FlexDirection::ColumnReverse
        );
        let reverse = matches!(
            ps.flex_direction,
            FlexDirection::RowReverse | FlexDirection::ColumnReverse
        );
        let (main_area, cross_area, main_outer, cross_outer) = if column {
            (area.1, area.0, outer.1, outer.0)
        } else {
            (area.0, area.1, outer.0, outer.1)
        };
        let main_free = main_area - main_outer;
        let main = match ps.justify_content {
            ContentAlign::End => {
                if reverse {
                    0.0
                } else {
                    main_free
                }
            }
            ContentAlign::Center | ContentAlign::SpaceAround | ContentAlign::SpaceEvenly => {
                main_free / 2.0
            }
            _ => {
                if reverse {
                    main_free
                } else {
                    0.0
                }
            }
        };
        let align = match s.align_self {
            ItemAlign::Normal => ps.align_items,
            a => a,
        };
        let cross_free = cross_area - cross_outer;
        let cross = match align {
            ItemAlign::End => cross_free,
            ItemAlign::Center => cross_free / 2.0,
            _ => 0.0,
        };
        if column { (cross, main) } else { (main, cross) }
    }
}

/// The fractions of the free space, inline and block, that the self-alignment of a
/// grid container's absolutely positioned child (`s`, in a container `ps`) puts
/// before it: `normal` and `stretch` as `start`.
fn self_alignment(
    s: &crate::style::properties::ComputedStyle,
    ps: &crate::style::properties::ComputedStyle,
) -> (f32, f32) {
    let fraction = |own: ItemAlign, items: ItemAlign| match match own {
        ItemAlign::Normal => items,
        a => a,
    } {
        ItemAlign::End => 1.0,
        ItemAlign::Center => 0.5,
        _ => 0.0,
    };
    let mut inline = fraction(s.justify_self, ps.justify_items);
    if ps.direction == crate::style::properties::Direction::Rtl {
        inline = 1.0 - inline;
    }
    (inline, fraction(s.align_self, ps.align_items))
}

/// How far into the content of multi-column container `multicol` (or, without one,
/// of the pages) the point (`x`, `y`) of `page` is.
fn flow_offset(
    layout: &PagedLayout,
    regions: &[Region],
    multicol: Option<BoxId>,
    page: usize,
    x: f32,
    y: f32,
) -> Option<f32> {
    if let Some(m) = multicol {
        let g = regions.iter().find(|g| {
            g.container == m
                && g.page == page
                && x >= g.rect.x - 0.01
                && x < g.rect.x + g.rect.width - 0.01
                && y >= g.rect.y - 0.01
                && y <= g.rect.y + g.rect.height + 0.01
        })?;
        return Some(g.start + y - g.rect.y);
    }
    let before: f32 = layout
        .pages
        .iter()
        .take(page)
        .map(|p| p.geometry.content_height())
        .sum();
    Some(before + y - layout.pages.get(page)?.geometry.area_top())
}
