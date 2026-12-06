//! Pagination of laid-out rows: pieces (table rows, flex lines, grid rows) placed one
//! after another, split across pages when taller than a page, with repeated headers
//! and footers.

use super::{Engine, Flow, Fragment, FragmentKind, Rect};
use crate::style::properties::BreakBetween;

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
}

/// The border box of a fragment list: its height from 0.
pub(super) fn bottom_of(fragments: &[Fragment]) -> f32 {
    fragments
        .iter()
        .map(|f| f.rect.y + f.rect.height)
        .fold(0.0, f32::max)
}

impl Fragment {
    /// Baseline of the first line in the fragment, from the page top.
    pub(super) fn first_baseline(&self) -> Option<f32> {
        if let FragmentKind::Line { line, .. } = &self.kind {
            return Some(self.rect.y + line.baseline);
        }
        self.children.iter().find_map(Fragment::first_baseline)
    }

    pub(super) fn mark_repeated(mut self) -> Fragment {
        self.repeated = true;
        self
    }
}

/// Splits fragments (positioned from 0) at `cut`: what ends above the cut, and what
/// continues below it. Lines and other leaves that straddle the cut move down whole.
pub(super) fn split(fragments: Vec<Fragment>, cut: f32) -> (Vec<Fragment>, Vec<Fragment>) {
    let mut first = Vec::new();
    let mut rest = Vec::new();
    for f in fragments {
        let (a, b) = split_one(f, cut);
        first.extend(a);
        rest.extend(b);
    }
    (first, rest)
}

fn split_one(f: Fragment, cut: f32) -> (Option<Fragment>, Option<Fragment>) {
    let bottom = f.rect.y + f.rect.height;
    if bottom <= cut + 0.01 {
        return (Some(f), None);
    }
    if f.rect.y >= cut - 0.01 || matches!(f.kind, FragmentKind::Line { .. }) {
        return (None, Some(f));
    }
    let (a, b) = split(f.children.clone(), cut);
    let upper = Fragment {
        rect: Rect {
            height: cut - f.rect.y,
            ..f.rect
        },
        children: a,
        continues_after: true,
        ..f.clone()
    };
    let lower = Fragment {
        rect: Rect {
            y: cut,
            height: bottom - cut,
            ..f.rect
        },
        children: b,
        continues_before: true,
        ..f
    };
    (Some(upper), Some(lower))
}

/// Whether any line or other leaf is among the fragments.
fn has_leaf(fragments: &[Fragment]) -> bool {
    fragments
        .iter()
        .any(|f| matches!(f.kind, FragmentKind::Line { .. }) || has_leaf(&f.children))
}

/// Moves the continuation of a split up: content moves up so the first line that did
/// not fit starts at the top, and boxes that were split start at 0.
fn normalize_rest(rest: &mut [Fragment], cut: f32) {
    fn min_leaf(f: &Fragment) -> f32 {
        if matches!(f.kind, FragmentKind::Line { .. }) || f.children.is_empty() {
            return f.rect.y;
        }
        f.children
            .iter()
            .map(min_leaf)
            .fold(f32::INFINITY, f32::min)
    }
    fn fix_tops(f: &mut Fragment, top: f32) {
        if f.continues_before
            && matches!(f.kind, FragmentKind::Box)
            && (f.rect.y - top).abs() < 0.01
        {
            f.rect.height += f.rect.y;
            f.rect.y = 0.0;
        }
        for c in &mut f.children {
            fix_tops(c, top);
        }
    }
    let shift = rest.iter().map(min_leaf).fold(cut, f32::min).max(0.0);
    for f in rest.iter_mut() {
        f.translate(0.0, -shift);
        fix_tops(f, cut - shift);
    }
}

impl Engine<'_> {
    /// Places pieces into the flow: the header, the body pieces and the footer. Pages
    /// break between body pieces (the footer and the header are then repeated, as
    /// artifacts), gaps at the top of a page are dropped, and a piece taller than a page
    /// is split between its lines, starting on the current page. `head` is the space
    /// above the header at the top of the box (its border and padding).
    pub(super) fn place_pieces(
        &mut self,
        flow: &mut Flow,
        body: Vec<Piece>,
        header: &[Piece],
        footer: &[Piece],
        head: f32,
    ) {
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
        let mut body_on_page = false;
        for piece in body {
            let mut piece = piece;
            let mut gap = piece.gap_before;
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
                gap = 0.0;
            }
            loop {
                let fits = flow.y + gap + piece.height + footer_h <= flow.limit + 0.01;
                if !flow.fragmentable || fits {
                    flow.y += gap;
                    place(flow, &piece, false);
                    body_on_page = true;
                    break;
                }
                let page = flow.geometry.content_height();
                let fits_page = head + header_h + piece.height + footer_h <= page;
                let fresh =
                    !body_on_page && flow.y <= flow.geometry.area_top() + head + header_h + 0.01;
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
                if fits_page && !fresh {
                    next_page(self, flow);
                    body_on_page = false;
                    gap = 0.0;
                    continue;
                }
                // Taller than a page: split it, starting on this page when a line fits.
                flow.y += gap;
                gap = 0.0;
                let cut = (flow.limit - flow.y - footer_h).max(0.0);
                // Without lines, the boxes split anywhere, as empty blocks do.
                let boxes_only = !has_leaf(&piece.fragments);
                let (first, mut rest) = split(piece.fragments.clone(), cut);
                if !has_leaf(&first) && !(boxes_only && cut > 0.01) {
                    if fresh {
                        // Not even a line fits on an empty page: place it whole.
                        place(flow, &piece, false);
                        body_on_page = true;
                        break;
                    }
                    next_page(self, flow);
                    body_on_page = false;
                    continue;
                }
                if !has_leaf(&rest) && !boxes_only {
                    // Only the bottom padding and border do not fit: keep it whole.
                    place(flow, &piece, false);
                    body_on_page = true;
                    break;
                }
                place(
                    flow,
                    &Piece {
                        gap_before: 0.0,
                        height: cut,
                        fragments: first,
                        break_before: None,
                    },
                    false,
                );
                normalize_rest(&mut rest, cut);
                piece = Piece {
                    gap_before: 0.0,
                    height: bottom_of(&rest),
                    fragments: rest,
                    break_before: None,
                };
                next_page(self, flow);
                body_on_page = false;
            }
        }
        for p in footer {
            place(flow, p, false);
        }
    }
}
