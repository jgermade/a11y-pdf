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

use super::{
    Engine, Flow, Fragment, FragmentKind, PagedLayout, Rect, border_widths, definite_height, lpa,
    paddings,
};
use crate::boxes::{BoxId, BoxKind};
use crate::style::properties::Position;
use crate::style::values::LengthPercentageAuto;

/// An absolutely positioned or fixed box waiting to be placed.
struct Pending {
    id: BoxId,
    /// Page of the static position.
    page: usize,
    /// Static position.
    x: f32,
    y: f32,
    /// Whether it is inside a repeated copy.
    repeated: bool,
}

/// Removes the placeholders below `fragments`, collecting them.
fn take_placeholders(
    fragments: &mut Vec<Fragment>,
    page: usize,
    repeated: bool,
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
        let rep = repeated || fragments[i].repeated;
        take_placeholders(&mut fragments[i].children, page, rep, out);
        i += 1;
    }
}

/// The first fragment of a box: its page and border box.
fn find_fragment(layout: &PagedLayout, id: BoxId) -> Option<(usize, Rect)> {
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

impl Engine<'_> {
    /// Applies relative offsets, then places absolutely positioned and fixed boxes.
    pub(super) fn place_positioned(&mut self, layout: &mut PagedLayout) {
        let mut pending = Vec::new();
        for (index, page) in layout.pages.iter_mut().enumerate() {
            let (w, h) = (
                page.geometry.content_width(),
                page.geometry.content_height(),
            );
            for f in &mut page.fragments {
                self.offset_relative(f, w, h);
            }
            take_placeholders(&mut page.fragments, index, false, &mut pending);
        }
        let mut queue: VecDeque<Pending> = pending.into();
        while let Some(p) = queue.pop_front() {
            // Running elements are only shown in page-margin boxes ([`super::margin`]).
            if self.tree.get(p.id).style.position == Position::Running {
                if !p.repeated {
                    layout.running.push((p.page, p.id));
                }
                continue;
            }
            let fixed = self.tree.get(p.id).style.position == Position::Fixed;
            let placed: Vec<(usize, Fragment)> = if fixed {
                (0..layout.pages.len())
                    .map(|index| {
                        let g = layout.pages[index].geometry;
                        let cb = Rect {
                            x: g.margin_left,
                            y: g.margin_top,
                            width: g.content_width(),
                            height: g.content_height(),
                        };
                        let mut f = self.place_absolute(p.id, cb, (p.x, p.y));
                        f.repeated = p.repeated || index != p.page;
                        (index, f)
                    })
                    .collect()
            } else {
                let (page, cb) = self.containing_block(layout, p.id);
                let s = &self.tree.get(p.id).style;
                let vertical_static = matches!(s.top, LengthPercentageAuto::Auto)
                    && matches!(s.bottom, LengthPercentageAuto::Auto);
                let page = if vertical_static { p.page } else { page };
                let mut f = self.place_absolute(p.id, cb, (p.x, p.y));
                f.repeated = p.repeated;
                vec![(page, f)]
            };
            for (index, mut f) in placed {
                let Some(page) = layout.pages.get_mut(index) else {
                    continue;
                };
                let (w, h) = (f.rect.width, f.rect.height);
                for c in &mut f.children {
                    self.offset_relative(c, w, h);
                }
                let mut nested = Vec::new();
                let repeated = f.repeated;
                let mut one = vec![f];
                take_placeholders(&mut one[0].children, index, repeated, &mut nested);
                queue.extend(nested);
                page.fragments.extend(one);
            }
        }
    }

    /// Moves the fragments of relatively positioned boxes below `f`; `cb_width` and
    /// `cb_height` are the size of the containing block of `f`.
    fn offset_relative(&self, f: &mut Fragment, cb_width: f32, cb_height: f32) {
        if matches!(f.kind, FragmentKind::Box) {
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
        }
        let (w, h) = (f.rect.width, f.rect.height);
        for c in &mut f.children {
            self.offset_relative(c, w, h);
        }
    }

    /// The containing block of an absolutely positioned box: the padding box of the
    /// first fragment of its nearest positioned ancestor that has one, or the page area
    /// of the first page.
    fn containing_block(&self, layout: &PagedLayout, id: BoxId) -> (usize, Rect) {
        let mut cur = self.tree.get(id).parent;
        let mut positioned = false;
        while let Some(a) = cur {
            let b = self.tree.get(a);
            positioned |= b.style.position != Position::Static;
            // An inline ancestor has no fragment of its own: the block around it
            // stands in for it.
            if positioned
                && b.kind != BoxKind::Inline
                && let Some((page, r)) = find_fragment(layout, a)
            {
                let border = border_widths(&b.style);
                return (
                    page,
                    Rect {
                        x: r.x + border.left,
                        y: r.y + border.top,
                        width: (r.width - border.left - border.right).max(0.0),
                        height: (r.height - border.top - border.bottom).max(0.0),
                    },
                );
            }
            cur = b.parent;
        }
        let g = layout.pages.first().map(|p| p.geometry).unwrap_or_default();
        (
            0,
            Rect {
                x: g.margin_left,
                y: g.margin_top,
                width: g.content_width(),
                height: g.content_height(),
            },
        )
    }

    /// Lays out an absolutely positioned box in the containing block `cb` (a padding
    /// box) with the static position `static_pos`; returns its fragment in place.
    fn place_absolute(&mut self, id: BoxId, cb: Rect, static_pos: (f32, f32)) -> Fragment {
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
        let mut flow = Flow::unfragmented();
        self.layout_block(&mut flow, id, 0.0, cb_w, true, None);
        self.forced_width.remove(&id);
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
        if let (Some(t), Some(bm)) = (top, bottom)
            && definite_height(&s.height).is_none()
            && !replaced
        {
            // Stretched between the offsets.
            fragment.rect.height = (cb.height - t - bm - margin_top - margin_bottom).max(0.0);
        }
        let height = fragment.rect.height;
        let y = match (top, bottom) {
            (Some(t), _) => cb.y + t + margin_top,
            (None, Some(bm)) => cb.y + cb.height - bm - margin_bottom - height,
            (None, None) => static_pos.1 + margin_top,
        };
        fragment.translate(x - fragment.rect.x, y - fragment.rect.y);
        fragment
    }
}
