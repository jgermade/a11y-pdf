//! Page-margin boxes (CSS Paged Media 3, section 5): `@top-center`, `@bottom-right`, ...
//!
//! They are generated once pagination is done, when the page count is known: for every
//! page, the declarations of the margin boxes of the `@page` rules that match it (by name
//! and pseudo-class) are cascaded, and each box whose `content` is not `none` or `normal`
//! becomes a detached block box with one text box (strings, `counter(page)`,
//! `counter(pages)` and the other counters of the page context, `string(name)` for named
//! strings set by `string-set`, quotes, images), or with a copy
//! of a running element for `element(name)` (CSS GCPM 3).
//! The boxes are laid out with the normal block layout, sized and placed in the page
//! margins (section 5.3, with max-content widths as the flex basis), and their fragments
//! are added to the page as repeated content: they are painted as pagination artifacts
//! (header, footer). The one exception is the first copy of a running element, which
//! carries its content: it is tagged, at the element's place in the structure tree.
//!
//! The page context starts with the counters of the root element; a page's
//! `counter-reset` hides them for that page only, its increments carry over.
//!
//! Not supported: `attr()` in `content`, nested counters in `counters()` (one value),
//! and `var()` in margin box declarations.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::page::rule_applies;
use super::{
    Engine, Flow, Fragment, FragmentKind, LayoutOptions, PagedLayout, Rect, border_widths,
    box_pages, lpa, paddings,
};
use crate::boxes::{
    BoxId, BoxKind, BoxTree, LayoutBox, Replaced, Split, StringAssignment, counter_style,
};
use crate::css::Declaration;
use crate::style::properties::{
    self, BoxSizing, ComputeContext, Content, ContentItem, Display, Quotes, VerticalAlign,
};
use crate::style::shorthands;
use crate::style::values::LengthContext;
use crate::style::{ComputedStyle, StyledDocument};
use crate::text::TextContext;

/// The sixteen margin boxes, clockwise from the top-left corner.
pub const MARGIN_BOXES: [&str; 16] = [
    "top-left-corner",
    "top-left",
    "top-center",
    "top-right",
    "top-right-corner",
    "right-top",
    "right-middle",
    "right-bottom",
    "bottom-right-corner",
    "bottom-right",
    "bottom-center",
    "bottom-left",
    "bottom-left-corner",
    "left-bottom",
    "left-middle",
    "left-top",
];

/// The default `text-align` and `vertical-align` of a margin box (section 5.3.1).
fn defaults(name: &str) -> (&'static str, &'static str) {
    match name {
        "top-left-corner" | "bottom-left-corner" => ("right", "middle"),
        "top-right-corner" | "bottom-right-corner" => ("left", "middle"),
        "top-left" | "bottom-left" => ("left", "middle"),
        "top-center" | "bottom-center" => ("center", "middle"),
        "top-right" | "bottom-right" => ("right", "middle"),
        "left-top" | "right-top" => ("center", "top"),
        "left-bottom" | "right-bottom" => ("center", "bottom"),
        _ => ("center", "middle"),
    }
}

/// Generates, lays out and places the margin boxes of every page. The boxes are added to
/// `tree` (detached: no parent, no element) and their fragments to the pages of `layout`.
pub fn layout_margin_boxes(
    doc: &StyledDocument,
    tree: &mut BoxTree,
    layout: &mut PagedLayout,
    text: &mut TextContext,
    options: &LayoutOptions,
) {
    if doc.page_rules.iter().all(|r| r.margin_boxes.is_empty()) {
        return;
    }
    let root_style = tree.root.map(|r| (*tree.get(r).style).clone());
    let pages = layout.pages.len();
    // Named strings, with the page where each is set, in document order.
    let page_of = box_pages(layout);
    let assignments = tree.strings.clone();
    let strings: Vec<(usize, &StringAssignment)> = assignments
        .iter()
        .filter_map(|s| Some((*page_of.get(&s.box_id?)?, s)))
        .collect();
    let mut generated: Vec<(usize, &'static str, BoxId)> = Vec::new();
    let mut fit_height: std::collections::HashSet<BoxId> = std::collections::HashSet::new();
    // Running elements already shown, and the margin boxes that show one for the first
    // time: those carry its tagged content, the other copies are artifacts.
    let mut shown: HashSet<BoxId> = HashSet::new();
    let mut tagged: HashSet<BoxId> = HashSet::new();
    // The style of each page's page context, the parent of its margin boxes.
    let mut page_styles: HashMap<usize, ComputedStyle> = HashMap::new();
    // The counters of the page context: those of the root element, then each page's
    // `counter-reset`, `counter-increment` and `counter-set` (the `page` counter is
    // kept apart).
    let mut counters: HashMap<String, i32> = HashMap::new();
    if let Some(root) = &root_style {
        apply_counters(&mut counters, root);
    }
    for (index, page) in layout.pages.iter().enumerate() {
        let page_style = page_styles.entry(index).or_insert_with(|| {
            super::page_context(
                &doc.page_rules,
                index,
                page.blank,
                page.name.as_deref(),
                root_style.as_ref(),
            )
            .1
        });
        // A page's `counter-reset` makes a counter of its own, which hides the
        // document's for this page only; increments and sets of the counters it does
        // not reset carry over to the next pages.
        let page_counters = {
            let mut own = counters.clone();
            apply_counters(&mut own, page_style);
            for (name, v) in &own {
                if !page_style.counter_reset.iter().any(|(n, _)| n == name) {
                    counters.insert(name.clone(), *v);
                }
            }
            own
        };
        let page_style = &*page_style;
        for name in MARGIN_BOXES {
            let mut matching: Vec<(bool, _, usize, usize, &Declaration)> = Vec::new();
            for (order, rule) in doc.page_rules.iter().enumerate() {
                let Some(spec) = rule_applies(rule, index, page.blank, page.name.as_deref()) else {
                    continue;
                };
                for (n, decls) in &rule.margin_boxes {
                    if n.eq_ignore_ascii_case(name) {
                        for (i, d) in decls.iter().enumerate() {
                            matching.push((
                                d.important,
                                (rule.layer_key(d.important), spec),
                                order,
                                i,
                                d,
                            ));
                        }
                    }
                }
            }
            if matching.is_empty() {
                continue;
            }
            matching.sort_by_key(|&(important, spec, order, i, _)| (important, spec, order, i));
            let decls: Vec<&Declaration> = matching.into_iter().map(|m| m.4).collect();
            let g = &page.geometry;
            let style = margin_box_style(page_style, name, &decls, g.width, g.height);
            let element = match &style.content {
                Content::Items(items, _) => items.iter().find_map(|item| match item {
                    ContentItem::Element(name, policy) => Some((name, policy.as_deref())),
                    _ => None,
                }),
                _ => None,
            };
            let (content, running) = match element {
                Some((name, policy)) => {
                    match running_instance(&layout.running, tree, name, policy, index) {
                        Some(id) => (Vec::new(), Some(id)),
                        None => continue,
                    }
                }
                None => match content_text(
                    &style.content,
                    &quote_marks(doc, &style.quotes),
                    page.number,
                    pages,
                    &{
                        // A margin box's own counter properties apply to it alone.
                        let mut own = page_counters.clone();
                        apply_counters(&mut own, &style);
                        own
                    },
                    &|n, p| string_value(&strings, n, p, index).to_owned(),
                ) {
                    Some(text) => (text, None),
                    None => continue,
                },
            };
            let style = Arc::new(style);
            let block = tree.push_detached(LayoutBox {
                kind: BoxKind::Block,
                style: style.clone(),
                node: None,
                pseudo: None,
                anonymous: false,
                split: Split::default(),
                parent: None,
                children: Vec::new(),
            });
            for piece in content {
                let (kind, style) = match piece {
                    Piece::Text(text) => (BoxKind::Text(text), style.clone()),
                    Piece::Image(src) => {
                        let mut s = ComputedStyle::inherit_from(&style);
                        s.display = Display::Inline;
                        (
                            BoxKind::Replaced(Replaced::Image {
                                src: Some(src),
                                alt: None,
                            }),
                            Arc::new(s),
                        )
                    }
                };
                let child = tree.push_detached(LayoutBox {
                    kind,
                    style,
                    node: None,
                    pseudo: None,
                    anonymous: false,
                    split: Split::default(),
                    parent: Some(block),
                    children: Vec::new(),
                });
                tree.add_child(block, child);
            }
            if let Some(id) = running {
                let copy = tree.copy_running(id);
                tree.add_child(block, copy);
                if shown.insert(id) {
                    tagged.insert(block);
                }
            }
            tree.set_margin_box(block, name);
            // `height: min-content | max-content | fit-content`: as tall as the content.
            if decls
                .iter()
                .rev()
                .find(|d| d.name.eq_ignore_ascii_case("height"))
                .is_some_and(|d| {
                    matches!(
                        d.value.trim().to_ascii_lowercase().as_str(),
                        "min-content" | "max-content" | "fit-content"
                    )
                })
            {
                fit_height.insert(block);
            }
            generated.push((index, name, block));
        }
    }
    if generated.is_empty() {
        return;
    }

    let mut engine = Engine {
        doc,
        tree: &*tree,
        text,
        options,
        page_rules: &doc.page_rules,
        forced_width: HashMap::new(),
        intrinsic: HashMap::new(),
        balance_trials: super::BALANCE_TRIALS,
        box_layouts: super::BOX_LAYOUTS,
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
        icb_height: layout
            .pages
            .first()
            .map_or(0.0, |p| p.geometry.content_height()),
    };
    for (index, page) in layout.pages.iter_mut().enumerate() {
        let boxes: HashMap<&str, BoxId> = generated
            .iter()
            .filter(|(i, _, _)| *i == index)
            .map(|&(_, name, id)| (name, id))
            .collect();
        if boxes.is_empty() {
            continue;
        }
        let g = page.geometry.clone();
        let mut placed = Vec::new();
        let middle_width = g.width - g.margin_left - g.margin_right;
        let middle_height = g.height - g.margin_top - g.margin_bottom;
        // Corners.
        for (name, x, y, w, h) in [
            ("top-left-corner", 0.0, 0.0, g.margin_left, g.margin_top),
            (
                "top-right-corner",
                g.width - g.margin_right,
                0.0,
                g.margin_right,
                g.margin_top,
            ),
            (
                "bottom-left-corner",
                0.0,
                g.height - g.margin_bottom,
                g.margin_left,
                g.margin_bottom,
            ),
            (
                "bottom-right-corner",
                g.width - g.margin_right,
                g.height - g.margin_bottom,
                g.margin_right,
                g.margin_bottom,
            ),
        ] {
            if let Some(&id) = boxes.get(name) {
                let area = Rect {
                    x,
                    y,
                    width: w,
                    height: h,
                };
                placed.push(engine.place_margin_box(
                    id,
                    area,
                    (x == 0.0, y == 0.0),
                    (w, h),
                    fit_height.contains(&id),
                ));
            }
        }
        // Top and bottom: widths from the max-content widths, full margin height.
        for (names, y, h) in [
            (["top-left", "top-center", "top-right"], 0.0, g.margin_top),
            (
                ["bottom-left", "bottom-center", "bottom-right"],
                g.height - g.margin_bottom,
                g.margin_bottom,
            ),
        ] {
            let ids = names.map(|n| boxes.get(n).copied());
            let fixed =
                ids.map(|id| id.and_then(|id| engine.declared_size(id, true, middle_width)));
            let sizes = [0, 1, 2].map(|i| {
                ids[i].map(|id| fixed[i].map_or_else(|| engine.intrinsic_outer(id), |f| (f, f)))
            });
            let spans = distribute(middle_width, sizes, fixed.map(|f| f.is_some()));
            let top = y == 0.0;
            for (id, (start, size)) in ids.into_iter().zip(spans) {
                if let Some(id) = id {
                    let area = Rect {
                        x: g.margin_left + start,
                        y,
                        width: size,
                        height: h,
                    };
                    placed.push(engine.place_margin_box(
                        id,
                        area,
                        (false, top),
                        (middle_width, h),
                        fit_height.contains(&id),
                    ));
                }
            }
        }
        // Left and right: heights from the content heights, full margin width.
        for (names, x, w) in [
            (
                ["left-top", "left-middle", "left-bottom"],
                0.0,
                g.margin_left,
            ),
            (
                ["right-top", "right-middle", "right-bottom"],
                g.width - g.margin_right,
                g.margin_right,
            ),
        ] {
            let ids = names.map(|n| boxes.get(n).copied());
            let left = x == 0.0;
            // The width the content is laid out in, to measure its height.
            let widths =
                ids.map(|id| id.map(|id| engine.resolve_margin_axis(id, true, w, w, left, None).1));
            let fixed =
                ids.map(|id| id.and_then(|id| engine.declared_size(id, false, middle_height)));
            let sizes = [0, 1, 2].map(|i| {
                ids[i].map(|id| {
                    // Outer heights: with the margins, as the widths of the top and
                    // bottom boxes.
                    let h = fixed[i].unwrap_or_else(|| {
                        let st = &engine.tree.get(id).style;
                        let margins = lpa(&st.margin_top, middle_height).unwrap_or(0.0)
                            + lpa(&st.margin_bottom, middle_height).unwrap_or(0.0);
                        engine.content_height(id, widths[i].unwrap_or(w)) + margins
                    });
                    (h, h)
                })
            });
            let spans = distribute(middle_height, sizes, fixed.map(|f| f.is_some()));
            for ((id, width), (start, size)) in ids.into_iter().zip(widths).zip(spans) {
                if let (Some(id), Some(_)) = (id, width) {
                    let area = Rect {
                        x,
                        y: g.margin_top + start,
                        width: w,
                        height: size,
                    };
                    placed.push(engine.place_margin_box(
                        id,
                        area,
                        (left, false),
                        (w, middle_height),
                        fit_height.contains(&id),
                    ));
                }
            }
        }
        for f in &mut placed {
            f.repeated = !tagged.contains(&f.id);
        }
        // Painted in the order of the spec's list, after the page content.
        placed.sort_by_key(|f| {
            let name = engine.tree.margin_box(f.id).unwrap_or_default();
            MARGIN_BOXES.iter().position(|n| *n == name)
        });
        page.fragments.extend(placed);
    }
}

/// Splits `avail` among the start, center and end boxes of a margin edge (`None` when
/// not generated), from their outer min-content and max-content sizes (section 5.3.2).
/// A `fixed` size (declared `width` or `height`) is kept; the boxes with `auto` sizes
/// share what is left.
fn distribute(avail: f32, sizes: [Option<(f32, f32)>; 3], fixed: [bool; 3]) -> [(f32, f32); 3] {
    let avail = avail.max(0.0);
    let [a, b, c] = sizes;
    let [fa, fb, fc] = fixed;
    let max = |s: Option<(f32, f32)>| s.map(|s| s.1);
    let (wa, wb, wc) = match b {
        Some(b) if !fb && (fa || fc) => {
            // An auto center box with a side box of declared size: it shares the space
            // with twice each auto side box, and leaves twice each declared one; the
            // smallest wins. Auto side boxes take what the center leaves.
            let double = |s: (f32, f32)| (2.0 * s.0, 2.0 * s.1);
            let limit = |s: Option<(f32, f32)>, fixed: bool| match s {
                Some(s) if fixed => (avail - 2.0 * s.1).max(0.0),
                Some(s) => share(b, double(s), avail),
                None => avail,
            };
            let wb = limit(a, fa).min(limit(c, fc));
            let rest = ((avail - wb) / 2.0).max(0.0);
            (
                max(a).filter(|_| fa).unwrap_or(rest),
                wb,
                max(c).filter(|_| fc).unwrap_or(rest),
            )
        }
        Some(b) if fb || fa || fc => {
            // Declared sizes: the center box keeps its own or takes what the wider side
            // box leaves on both sides; auto side boxes take what the center leaves.
            let side = max(a)
                .filter(|_| fa)
                .unwrap_or(0.0)
                .max(max(c).filter(|_| fc).unwrap_or(0.0));
            let wb = if fb {
                b.1
            } else {
                (avail - 2.0 * side).max(0.0)
            };
            let rest = ((avail - wb) / 2.0).max(0.0);
            (
                max(a).filter(|_| fa).unwrap_or(rest),
                wb,
                max(c).filter(|_| fc).unwrap_or(rest),
            )
        }
        Some(b) => {
            // The center box is centered: it shares the space with an imaginary box
            // twice as wide as each side box, and takes the smaller of the two (the
            // wider double side box wins).
            let three = a.is_some() && c.is_some();
            let double = |s: (f32, f32)| (2.0 * s.0, 2.0 * s.1);
            // (A side box that is not generated leaves the center box all the space.)
            let limit = |s: Option<(f32, f32)>| s.map_or(avail, |s| share(b, double(s), avail));
            // Three empty boxes get a third each.
            let wb = if !three || b.1 + a.map_or(0.0, |a| a.1) + c.map_or(0.0, |c| c.1) > 0.0 {
                limit(a).min(limit(c))
            } else {
                avail / 3.0
            };
            let ws = (avail - wb) / 2.0;
            (ws, wb, ws)
        }
        None => match (a, c) {
            (Some(a), Some(c)) if fa || fc => match (fa, fc) {
                (true, true) => (a.1, 0.0, c.1),
                (true, false) => (a.1, 0.0, (avail - a.1).max(0.0)),
                _ => ((avail - c.1).max(0.0), 0.0, c.1),
            },
            (Some(a), None) if fa => (a.1, 0.0, avail),
            (None, Some(c)) if fc => (avail, 0.0, c.1),
            (Some(a), Some(c)) => {
                let wa = share(a, c, avail);
                (wa, 0.0, avail - wa)
            }
            _ => (avail, 0.0, avail),
        },
    };
    [(0.0, wa), ((avail - wb) / 2.0, wb), (avail - wc, wc)]
}

/// The size of `a` when it shares `avail` with `b`, from their (min-content,
/// max-content) sizes (section 5.3.2.1): when the max-content sizes fit, they grow in
/// proportion to them; when only the min-content sizes fit, from those, in proportion
/// to the difference between the two; otherwise they shrink in proportion to the
/// min-content sizes.
fn share(a: (f32, f32), b: (f32, f32), avail: f32) -> f32 {
    let (min, max) = (a.0 + b.0, a.1 + b.1);
    let size = if max <= avail {
        if max > 0.0 {
            a.1 + (avail - max) * a.1 / max
        } else {
            avail / 2.0
        }
    } else if min < avail {
        let flex = (a.1 - a.0) + (b.1 - b.0);
        let part = if flex > 0.0 { (a.1 - a.0) / flex } else { 0.5 };
        a.0 + (avail - min) * part
    } else if min > 0.0 {
        avail * a.0 / min
    } else {
        avail / 2.0
    };
    size.clamp(0.0, avail)
}

/// Which of the values assigned to a running element or a named string (in document
/// order, with the page where each occurs) is shown on page `page` (CSS GCPM 3, sections
/// 1.1 and 1.3): `first` (the default) is the first assigned on the page, `start` the one
/// in effect at the start of the page, `last` the last one on the page, and
/// `first-except` none on pages with an assignment; on pages without one, the last one
/// from earlier pages.
fn pick<T: Copy>(assigned: &[(usize, T)], policy: Option<&str>, page: usize) -> Option<T> {
    let mut on_page = assigned
        .iter()
        .filter(|&&(p, _)| p == page)
        .map(|&(_, v)| v);
    let before = assigned
        .iter()
        .filter(|&&(p, _)| p < page)
        .map(|&(_, v)| v)
        .next_back();
    match policy.unwrap_or("first") {
        "start" => before.or_else(|| on_page.next()),
        "last" => on_page.next_back().or(before),
        "first-except" => on_page.next().map_or(before, |_| None),
        _ => on_page.next().or(before),
    }
}

/// The running element named `name` that `element(name, policy)` shows on page `page`.
fn running_instance(
    running: &[(usize, BoxId)],
    tree: &BoxTree,
    name: &str,
    policy: Option<&str>,
    page: usize,
) -> Option<BoxId> {
    let named: Vec<(usize, BoxId)> = running
        .iter()
        .copied()
        .filter(|&(_, id)| tree.get(id).style.running.as_deref() == Some(name))
        .collect();
    pick(&named, policy, page)
}

/// The value of the named string `name` that `string(name, policy)` shows on page
/// `page`; empty when the string was never set.
fn string_value<'a>(
    strings: &[(usize, &'a StringAssignment)],
    name: &str,
    policy: Option<&str>,
    page: usize,
) -> &'a str {
    let named: Vec<(usize, &StringAssignment)> = strings
        .iter()
        .copied()
        .filter(|(_, s)| s.name == name)
        .collect();
    pick(&named, policy, page).map_or("", |s| s.value.as_str())
}

/// What `target-counter()` refers to after a layout: the page (1-based) of each element
/// with an `id` (of its first box that has a fragment), and the counters at it.
pub fn targets(
    doc: &StyledDocument,
    tree: &BoxTree,
    layout: &PagedLayout,
) -> crate::boxes::Targets {
    let mut pages = HashMap::new();
    let mut by_page: Vec<(usize, BoxId)> =
        box_pages(layout).into_iter().map(|(b, p)| (p, b)).collect();
    by_page.sort();
    for (page, id) in by_page {
        let id = tree.original(id);
        if let Some(name) = tree
            .get(id)
            .node
            .and_then(|n| doc.document.element(n))
            .and_then(|e| e.attr("id"))
        {
            pages
                .entry(name.to_owned())
                .or_insert(layout.pages[page].number);
        }
    }
    // The first footnote called on a page whose `@page` rules reset the footnote
    // counter starts the numbering again.
    let mut footnote_resets = HashMap::new();
    let calls = layout.footnote_calls.clone();
    let mut seen = HashSet::new();
    for (page, id) in calls {
        if !seen.insert(page) {
            continue;
        }
        let p = &layout.pages[page];
        let reset = crate::layout::page::page_counter(
            &doc.page_rules,
            page,
            p.blank,
            p.name.as_deref(),
            "counter-reset",
            "footnote",
        );
        if let (Some(value), Some(node)) = (reset, tree.get(id).node) {
            footnote_resets.insert(node, value);
        }
    }
    crate::boxes::Targets {
        pages,
        counters: tree.counters_at.clone(),
        footnote_resets,
    }
}

/// Applies the `counter-reset`, `counter-increment` and `counter-set` of `style`, in
/// that order, to `counters` (but not to the `page` counter, which is kept apart).
fn apply_counters(counters: &mut HashMap<String, i32>, style: &ComputedStyle) {
    for (name, v) in &style.counter_reset {
        if name != "page" {
            counters.insert(name.clone(), *v);
        }
    }
    for (name, v) in &style.counter_increment {
        if name != "page" {
            *counters.entry(name.clone()).or_insert(0) += v;
        }
    }
    for (name, v) in &style.counter_set {
        if name != "page" {
            counters.insert(name.clone(), *v);
        }
    }
}

/// A part of a margin box's content.
#[derive(Debug, Clone, PartialEq)]
enum Piece {
    Text(String),
    /// An image, `url()`.
    Image(String),
}

/// The text and images of a margin box's `content`, or `None` when it generates no
/// box; `string` gives the value of `string(name, policy)` on the page.
fn content_text(
    content: &Content,
    quotes: &[(String, String)],
    page: i32,
    pages: usize,
    counters: &HashMap<String, i32>,
    string: &dyn Fn(&str, Option<&str>) -> String,
) -> Option<Vec<Piece>> {
    let Content::Items(items, _) = content else {
        return None;
    };
    let mut pieces = Vec::new();
    let mut out = String::new();
    // Quotes nest within the margin box.
    let mut depth = 0usize;
    let mark = |depth: usize, open: bool| {
        quotes
            .get(depth.min(quotes.len().saturating_sub(1)))
            .map(|(o, c)| if open { o.as_str() } else { c.as_str() })
            .unwrap_or_default()
    };
    for item in items {
        match item {
            ContentItem::String(s) => out.push_str(s),
            ContentItem::Counter(name, style) | ContentItem::Counters(name, _, style) => {
                let value = match name.as_str() {
                    "page" => page,
                    "pages" => i32::try_from(pages).unwrap_or(i32::MAX),
                    _ => counters.get(name).copied().unwrap_or(0),
                };
                out += &counter_style::format(value, style.as_deref().unwrap_or("decimal"));
            }
            ContentItem::NamedString(name, policy) => {
                out.push_str(&string(name, policy.as_deref()));
            }
            ContentItem::Url(u) => {
                if !out.is_empty() {
                    pieces.push(Piece::Text(std::mem::take(&mut out)));
                }
                pieces.push(Piece::Image(u.clone()));
            }
            ContentItem::Quote(q) => match q.as_str() {
                "open-quote" => {
                    out.push_str(mark(depth, true));
                    depth += 1;
                }
                "close-quote" => {
                    if depth > 0 {
                        depth -= 1;
                        out.push_str(mark(depth, false));
                    }
                }
                "no-open-quote" => depth += 1,
                _ => depth = depth.saturating_sub(1),
            },
            // Not in page-margin boxes (no element to refer to).
            ContentItem::Attr(_)
            | ContentItem::Element(..)
            | ContentItem::ContentOf(_)
            | ContentItem::TargetCounter(..)
            | ContentItem::TargetCounters(..)
            | ContentItem::TargetText(..)
            | ContentItem::Leader(_) => {}
        }
    }
    if !out.is_empty() {
        pieces.push(Piece::Text(out));
    }
    Some(pieces)
}

/// The quote marks of a margin box by nesting level: `auto` takes those of the
/// document's language (the root's `lang`).
fn quote_marks(doc: &StyledDocument, quotes: &Quotes) -> Vec<(String, String)> {
    match quotes {
        Quotes::None => Vec::new(),
        Quotes::Pairs(pairs) => pairs.clone(),
        Quotes::Auto | Quotes::MatchParent => {
            let d = &doc.document;
            let lang = d
                .document_element()
                .and_then(|r| d.element(r))
                .and_then(|e| e.attr("lang"));
            properties::language_quotes(lang)
                .iter()
                .map(|&(o, c)| (o.to_owned(), c.to_owned()))
                .collect()
        }
    }
}

/// The computed style of a margin box: the page context (which inherits from the root
/// element) is its parent, the defaults of section 5.3.1 come first, then `decls` in cascade
/// order (lowest priority first).
fn margin_box_style(
    parent: &ComputedStyle,
    name: &str,
    decls: &[&Declaration],
    page_width: f32,
    page_height: f32,
) -> ComputedStyle {
    let (align, valign) = defaults(name);
    let mut candidates: HashMap<String, Vec<String>> = HashMap::new();
    candidates
        .entry("text-align".into())
        .or_default()
        .push(align.into());
    candidates
        .entry("vertical-align".into())
        .or_default()
        .push(valign.into());
    for d in decls {
        if d.name.starts_with("--") || d.value.to_ascii_lowercase().contains("var(") {
            continue;
        }
        for (longhand, value) in shorthands::expand(&d.name, &d.value).unwrap_or_default() {
            candidates.entry(longhand).or_default().push(value);
        }
    }

    let initial = ComputedStyle::initial();
    let mut style = ComputedStyle::inherit_from(parent);
    let mut ctx = ComputeContext {
        lengths: LengthContext {
            em: parent.font_size,
            rem: parent.font_size,
            vw: page_width,
            vh: page_height,
        },
        parent_font_size: parent.font_size,
        parent_font_weight: parent.font_weight,
        color: parent.color,
    };
    let mut names: Vec<&String> = candidates.keys().collect();
    names.sort_by_key(|n| match n.as_str() {
        "font-size" => (0, n.as_str()),
        "color" => (1, n.as_str()),
        _ => (2, n.as_str()),
    });
    for name in names {
        for value in candidates[name].iter().rev() {
            let applied = if shorthands::is_global_keyword(value) {
                let inherits = match value.trim().to_ascii_lowercase().as_str() {
                    "inherit" => true,
                    "initial" => false,
                    _ => properties::is_inherited(name).unwrap_or(false),
                };
                style.copy_property(name, if inherits { parent } else { &initial })
            } else {
                style.set_property(name, value, &ctx) == Some(true)
            };
            if applied {
                break;
            }
        }
        if name == "font-size" {
            ctx.lengths.em = style.font_size;
        } else if name == "color" {
            ctx.color = style.color;
        }
    }
    style.display = Display::Block;
    for (width, bstyle, bcolor) in [
        (
            &mut style.border_top_width,
            style.border_top_style,
            &mut style.border_top_color,
        ),
        (
            &mut style.border_right_width,
            style.border_right_style,
            &mut style.border_right_color,
        ),
        (
            &mut style.border_bottom_width,
            style.border_bottom_style,
            &mut style.border_bottom_color,
        ),
        (
            &mut style.border_left_width,
            style.border_left_style,
            &mut style.border_left_color,
        ),
    ] {
        use crate::style::properties::BorderStyle;
        if matches!(bstyle, BorderStyle::None | BorderStyle::Hidden) {
            *width = 0.0;
        }
        if bcolor.is_none() {
            *bcolor = Some(style.color);
        }
    }
    if style.text_decoration_color.is_none() {
        style.text_decoration_color = Some(style.color);
    }
    style
}

impl Engine<'_> {
    /// The size of a margin box with a declared `width` (`horizontal`) or `height`,
    /// resolved against `reference`: its border box and margins. `None` when `auto`.
    fn declared_size(&self, id: BoxId, horizontal: bool, reference: f32) -> Option<f32> {
        let s = &self.tree.get(id).style;
        let size = lpa(if horizontal { &s.width } else { &s.height }, reference)?;
        let b = border_widths(s);
        let p = paddings(s, reference);
        let margin = |v| lpa(v, reference).unwrap_or(0.0);
        let (extra, margins) = if horizontal {
            (
                b.left + b.right + p.left + p.right,
                margin(&s.margin_left) + margin(&s.margin_right),
            )
        } else {
            (
                b.top + b.bottom + p.top + p.bottom,
                margin(&s.margin_top) + margin(&s.margin_bottom),
            )
        };
        let border_box = match s.box_sizing {
            BoxSizing::ContentBox => size.max(0.0) + extra,
            BoxSizing::BorderBox => size.max(extra),
        };
        Some(border_box + margins)
    }

    /// The border-box height of a margin box laid out in an area `width` wide.
    fn content_height(&mut self, id: BoxId, width: f32) -> f32 {
        self.lay_out_margin_box(id, width).rect.height
    }

    /// Lays out a margin box with the border-box width `width`, at the origin.
    fn lay_out_margin_box(&mut self, id: BoxId, width: f32) -> Fragment {
        self.forced_width.insert(id, width.max(0.0));
        let mut flow = Flow::unfragmented();
        self.layout_block(&mut flow, id, 0.0, width, true, None);
        self.forced_width.remove(&id);
        flow.finish()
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
            })
    }

    /// The used start margin and border-box size of a margin box along one axis
    /// (`horizontal` or vertical), in an area `avail` long (CSS Paged Media 3, section
    /// 5.3.2), with percentages of `reference`: an `auto` size fills the area less the margins; with a declared size,
    /// `auto` margins share the free space, and when over-constrained the margin facing
    /// away from the page area (the start margin when `outer_start`) gives way. `None`
    /// size: `auto`.
    fn resolve_margin_axis(
        &self,
        id: BoxId,
        horizontal: bool,
        avail: f32,
        reference: f32,
        outer_start: bool,
        content: Option<f32>,
    ) -> (f32, f32, bool) {
        let s = &self.tree.get(id).style;
        let (m1, m2) = if horizontal {
            (&s.margin_left, &s.margin_right)
        } else {
            (&s.margin_top, &s.margin_bottom)
        };
        let (a, b) = (lpa(m1, reference), lpa(m2, reference));
        let size = content.or_else(|| {
            self.declared_size(id, horizontal, reference)
                .map(|outer| outer - a.unwrap_or(0.0) - b.unwrap_or(0.0))
        });
        let Some(size) = size else {
            let (a, b) = (a.unwrap_or(0.0), b.unwrap_or(0.0));
            return (a, (avail - a - b).max(0.0), false);
        };
        let free = avail - size;
        // `auto` margins take the free space, but never become negative: then they are
        // 0 and the box is over-constrained, which the margin facing away from the page
        // area absorbs.
        let (a, b) = match (a, b) {
            (None, None) => (Some((free / 2.0).max(0.0)), Some((free / 2.0).max(0.0))),
            (None, Some(b)) if free - b >= 0.0 => (Some(free - b), Some(b)),
            (None, Some(b)) => (Some(0.0), Some(b)),
            (Some(a), None) if free - a >= 0.0 => (Some(a), Some(free - a)),
            (Some(a), None) => (Some(a), Some(0.0)),
            margins => margins,
        };
        let (a, b) = (a.unwrap_or(0.0), b.unwrap_or(0.0));
        let start = if outer_start { free - b } else { a };
        (start, size, true)
    }

    /// Lays out a margin box in its area (its containing block): its size and margins
    /// along both axes from [`Self::resolve_margin_axis`], `outer` saying which margins
    /// face away from the page area (left, top) and `reference` what percentages refer
    /// to; the content is aligned by
    /// `vertical-align`.
    fn place_margin_box(
        &mut self,
        id: BoxId,
        area: Rect,
        outer: (bool, bool),
        reference: (f32, f32),
        fit_height: bool,
    ) -> Fragment {
        let s = self.tree.get(id).style.clone();
        let (x, width, _) =
            self.resolve_margin_axis(id, true, area.width, reference.0, outer.0, None);
        let mut f = self.lay_out_margin_box(id, width);
        let content = fit_height.then_some(f.rect.height);
        let (y, declared, fixed) =
            self.resolve_margin_axis(id, false, area.height, reference.1, outer.1, content);
        // A declared height is kept (the content may overflow it); otherwise the box
        // fills the area, growing to its content.
        let height = if fixed {
            declared
        } else {
            declared.max(f.rect.height)
        };
        // (The content's own height: a declared height already makes the box taller.)
        let content = f
            .children
            .iter()
            .map(|c| c.rect.y + c.rect.height)
            .fold(None, |m: Option<f32>, b| Some(m.map_or(b, |m| m.max(b))))
            .map_or(f.rect.height, |b| {
                let (bw, p) = (border_widths(&s), paddings(&s, reference.0));
                (b - f.rect.y + bw.bottom + p.bottom).min(f.rect.height)
            });
        let free = height - content;
        let shift = match s.vertical_align {
            VerticalAlign::Keyword("top") => 0.0,
            VerticalAlign::Keyword("bottom") => free,
            _ => free / 2.0,
        };
        for c in &mut f.children {
            c.translate(0.0, shift);
        }
        f.rect.height = height;
        f.translate(area.x + x - f.rect.x, area.y + y - f.rect.y);
        f.repeated = true;
        f
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distribute_centers_the_center_box() {
        let [a, b, c] = distribute(300.0, [None, Some((50.0, 50.0)), None], [false; 3]);
        assert_eq!(b, (0.0, 300.0));
        assert_eq!((a.1, c.1), (0.0, 0.0));
        let [a, b, c] = distribute(
            300.0,
            [Some((40.0, 40.0)), Some((50.0, 50.0)), Some((20.0, 20.0))],
            [false; 3],
        );
        // The center box grows in proportion with an imaginary 80-wide side box.
        assert!((b.1 - 300.0 * 50.0 / 130.0).abs() < 1e-3);
        assert!((b.0 - (300.0 - b.1) / 2.0).abs() < 1e-3);
        assert_eq!(a.1, c.1);
        assert!((c.0 + c.1 - 300.0).abs() < 1e-3);
    }

    #[test]
    fn distribute_shares_between_two_side_boxes() {
        let [a, _, c] = distribute(
            300.0,
            [Some((100.0, 100.0)), None, Some((50.0, 50.0))],
            [false; 3],
        );
        assert!((a.1 - 200.0).abs() < 1e-3);
        assert!((c.1 - 100.0).abs() < 1e-3);
        assert!((c.0 - 200.0).abs() < 1e-3);
        let [a, _, _] = distribute(300.0, [Some((100.0, 100.0)), None, None], [false; 3]);
        assert_eq!(a, (0.0, 300.0));
    }

    #[test]
    fn share_uses_min_content_when_max_content_does_not_fit() {
        // dimensions-006 in WPT: 4em..17em and 2em..5em in 20em.
        let a = share((4.0, 17.0), (2.0, 5.0), 20.0);
        assert!((a - 15.375).abs() < 1e-3);
        // Not even the min-content sizes fit: they shrink in proportion.
        assert!((share((6.0, 9.0), (2.0, 3.0), 4.0) - 3.0).abs() < 1e-3);
    }

    #[test]
    fn page_counters_in_content() {
        let content = Content::Items(
            vec![
                ContentItem::String("Page ".into()),
                ContentItem::Counter("page".into(), None),
                ContentItem::String(" of ".into()),
                ContentItem::Counter("pages".into(), Some("upper-roman".into())),
            ],
            None,
        );
        assert_eq!(
            content_text(&content, &[], 2, 4, &HashMap::new(), &|_, _| String::new()),
            Some(vec![Piece::Text("Page 2 of IV".into())])
        );
        assert_eq!(
            content_text(&Content::None, &[], 1, 1, &HashMap::new(), &|_, _| {
                String::new()
            }),
            None
        );
        assert_eq!(
            content_text(&Content::Normal, &[], 1, 1, &HashMap::new(), &|_, _| {
                String::new()
            }),
            None
        );
    }
}
