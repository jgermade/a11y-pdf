//! Flex and grid containers (CSS Flexible Box Layout 1, CSS Grid Layout 1).
//!
//! Sizes and positions come from `taffy`, through a tree of the container, its nested
//! flex and grid containers, and leaf items; the content of every leaf item is laid out
//! by this engine (measured for taffy, then laid out at its final size). The container
//! is paginated like a table: items that share rows (a flex line, grid rows joined by
//! spanning items) form a piece, pages break between pieces, and a piece taller than a
//! page is split between lines (see [`super::pieces`]).
//!
//! Items follow `order` (stable); absolutely positioned and floated children are laid
//! out as items for now.

use std::collections::HashMap;

use taffy::style_helpers::TaffyGridLine;
use taffy::{
    AvailableSpace, CacheTree, CalcHandle, LayoutFlexboxContainer, LayoutGridContainer,
    LayoutInput, LayoutOutput, LayoutPartialTree, NodeId, RequestedAxis, RunMode, SizingMode,
    TraversePartialTree, TraverseTree,
};

use super::pieces::{Piece, Splitter};
use super::{
    BreakBetween, BreakInside, Engine, Flow, Fragment, FragmentKind, Open, Rect, border_widths,
    cloned_edges, lpa, paddings,
};
use crate::boxes::{BoxId, BoxKind};
use crate::style::grid::{GridLine, Repeat, TrackBreadth, TrackList, TrackListItem, TrackSize};
use crate::style::properties::{
    BoxSizing, ContentAlign, Display, FlexBasis, FlexDirection, FlexWrap, ItemAlign,
};
use crate::style::values::{LengthPercentage, LengthPercentageAuto, MaxSize};

type Style = taffy::Style<String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Flex,
    Grid,
    Leaf,
}

struct Node {
    id: BoxId,
    kind: Kind,
    style: Style,
    children: Vec<usize>,
    cache: taffy::Cache,
    layout: taffy::Layout,
}

/// The taffy tree of one container.
struct Tree<'e, 'a> {
    engine: &'e mut Engine<'a>,
    nodes: Vec<Node>,
    /// Mixed lengths (`calc(50% + 1em)`), referenced by calc handles.
    calcs: Vec<LengthPercentage>,
    /// Leaf items laid out at a border-box width.
    laid: HashMap<(BoxId, u32), Fragment>,
    /// The rows of the outermost container when it is a grid: start and end of each
    /// track, from its border box.
    grid_rows: Option<Vec<(f32, f32)>>,
    /// The grid of the outermost container, to resolve the grid areas of its absolutely
    /// positioned children.
    grid_info: Option<taffy::DetailedGridInfo>,
    /// Whether the container is laid out to be fragmented.
    fragmenting: bool,
}

fn calc_handle(index: usize) -> CalcHandle {
    // The low three bits of a handle are taffy's tag; 0 is not a valid handle.
    CalcHandle::from_bits(((index + 1) as u64) << 3)
}

fn resolve_calc(calcs: &[LengthPercentage], handle: CalcHandle, basis: f32) -> f32 {
    let index = (handle.to_bits() >> 3) as usize;
    calcs
        .get(index.wrapping_sub(1))
        .map_or(0.0, |v| v.resolve(basis))
}

fn item_align(a: ItemAlign) -> Option<taffy::AlignItems> {
    Some(match a {
        ItemAlign::Normal => return None,
        ItemAlign::Stretch => taffy::AlignItems::STRETCH,
        ItemAlign::Start => taffy::AlignItems::FLEX_START,
        ItemAlign::End => taffy::AlignItems::FLEX_END,
        ItemAlign::Center => taffy::AlignItems::CENTER,
        ItemAlign::Baseline => taffy::AlignItems::BASELINE,
    })
}

fn content_align(a: ContentAlign) -> taffy::AlignContent {
    match a {
        ContentAlign::Normal => taffy::AlignContent::NORMAL,
        ContentAlign::Start => taffy::AlignContent::FLEX_START,
        ContentAlign::End => taffy::AlignContent::FLEX_END,
        ContentAlign::Center => taffy::AlignContent::CENTER,
        ContentAlign::SpaceBetween => taffy::AlignContent::SPACE_BETWEEN,
        ContentAlign::SpaceAround => taffy::AlignContent::SPACE_AROUND,
        ContentAlign::SpaceEvenly => taffy::AlignContent::SPACE_EVENLY,
        ContentAlign::Stretch => taffy::AlignContent::STRETCH,
    }
}

fn placement(line: &GridLine) -> taffy::GridPlacement<String> {
    match line {
        GridLine::Auto => taffy::GridPlacement::Auto,
        GridLine::Line(n) => taffy::GridPlacement::from_line_index(*n),
        GridLine::Named(name, n) => taffy::GridPlacement::NamedLine(name.clone(), *n),
        GridLine::Span(n) => taffy::GridPlacement::Span(*n),
        GridLine::NamedSpan(name, n) => taffy::GridPlacement::NamedSpan(name.clone(), *n),
    }
}

impl<'e, 'a> Tree<'e, 'a> {
    fn new(engine: &'e mut Engine<'a>) -> Self {
        Tree {
            engine,
            nodes: Vec::new(),
            calcs: Vec::new(),
            laid: HashMap::new(),
            grid_rows: None,
            grid_info: None,
            fragmenting: false,
        }
    }

    fn calc(&mut self, v: LengthPercentage) -> CalcHandle {
        self.calcs.push(v);
        calc_handle(self.calcs.len() - 1)
    }

    fn lp(&mut self, v: LengthPercentage) -> taffy::LengthPercentage {
        if v.fraction == 0.0 {
            taffy::LengthPercentage::length(v.px)
        } else if v.px == 0.0 {
            taffy::LengthPercentage::percent(v.fraction)
        } else {
            taffy::LengthPercentage::calc(self.calc(v))
        }
    }

    fn lpa(&mut self, v: &LengthPercentageAuto) -> taffy::LengthPercentageAuto {
        match v {
            LengthPercentageAuto::Auto => taffy::LengthPercentageAuto::auto(),
            LengthPercentageAuto::Value(l) if l.fraction == 0.0 => {
                taffy::LengthPercentageAuto::length(l.px)
            }
            LengthPercentageAuto::Value(l) if l.px == 0.0 => {
                taffy::LengthPercentageAuto::percent(l.fraction)
            }
            LengthPercentageAuto::Value(l) => taffy::LengthPercentageAuto::calc(self.calc(*l)),
        }
    }

    fn dim(&mut self, v: &LengthPercentageAuto) -> taffy::Dimension {
        match v {
            LengthPercentageAuto::Auto => taffy::Dimension::auto(),
            LengthPercentageAuto::Value(l) if l.fraction == 0.0 => taffy::Dimension::length(l.px),
            LengthPercentageAuto::Value(l) if l.px == 0.0 => taffy::Dimension::percent(l.fraction),
            LengthPercentageAuto::Value(l) => taffy::Dimension::calc(self.calc(*l)),
        }
    }

    fn min_track(&mut self, b: &TrackBreadth) -> taffy::MinTrackSizingFunction {
        match b {
            TrackBreadth::Length(l) if l.fraction == 0.0 => {
                taffy::MinTrackSizingFunction::length(l.px)
            }
            TrackBreadth::Length(l) if l.px == 0.0 => {
                taffy::MinTrackSizingFunction::percent(l.fraction)
            }
            TrackBreadth::Length(l) => taffy::MinTrackSizingFunction::calc(self.calc(*l)),
            TrackBreadth::Fr(_) | TrackBreadth::Auto => taffy::MinTrackSizingFunction::auto(),
            TrackBreadth::MinContent => taffy::MinTrackSizingFunction::min_content(),
            TrackBreadth::MaxContent => taffy::MinTrackSizingFunction::max_content(),
        }
    }

    fn max_track(&mut self, b: &TrackBreadth) -> taffy::MaxTrackSizingFunction {
        match b {
            TrackBreadth::Length(l) if l.fraction == 0.0 => {
                taffy::MaxTrackSizingFunction::length(l.px)
            }
            TrackBreadth::Length(l) if l.px == 0.0 => {
                taffy::MaxTrackSizingFunction::percent(l.fraction)
            }
            TrackBreadth::Length(l) => taffy::MaxTrackSizingFunction::calc(self.calc(*l)),
            TrackBreadth::Fr(f) => taffy::MaxTrackSizingFunction::fr(*f),
            TrackBreadth::Auto => taffy::MaxTrackSizingFunction::auto(),
            TrackBreadth::MinContent => taffy::MaxTrackSizingFunction::min_content(),
            TrackBreadth::MaxContent => taffy::MaxTrackSizingFunction::max_content(),
        }
    }

    fn track(&mut self, t: &TrackSize) -> taffy::TrackSizingFunction {
        let (min, max) = match t {
            TrackSize::Breadth(b) => (self.min_track(b), self.max_track(b)),
            TrackSize::MinMax(a, b) => (self.min_track(a), self.max_track(b)),
            TrackSize::FitContent(l) => {
                let max = if l.fraction == 0.0 {
                    taffy::MaxTrackSizingFunction::fit_content_px(l.px)
                } else if l.px == 0.0 {
                    taffy::MaxTrackSizingFunction::fit_content_percent(l.fraction)
                } else {
                    taffy::MaxTrackSizingFunction::fit_content_calc(self.calc(*l))
                };
                (taffy::MinTrackSizingFunction::auto(), max)
            }
        };
        taffy::MinMax { min, max }
    }

    fn template(
        &mut self,
        list: &TrackList,
    ) -> (Vec<taffy::GridTemplateComponent<String>>, Vec<Vec<String>>) {
        let mut out = Vec::with_capacity(list.items.len());
        for item in &list.items {
            out.push(match item {
                TrackListItem::Track(t) => taffy::GridTemplateComponent::Single(self.track(t)),
                TrackListItem::Repeat {
                    count,
                    tracks,
                    names,
                } => taffy::GridTemplateComponent::Repeat(taffy::GridTemplateRepetition {
                    count: match count {
                        Repeat::Count(n) => taffy::RepetitionCount::Count(*n),
                        Repeat::AutoFill => taffy::RepetitionCount::AutoFill,
                        Repeat::AutoFit => taffy::RepetitionCount::AutoFit,
                    },
                    tracks: tracks.iter().map(|t| self.track(t)).collect(),
                    line_names: if names.iter().all(Vec::is_empty) {
                        Vec::new()
                    } else {
                        names.clone()
                    },
                }),
            });
        }
        let names = if list.names.iter().all(Vec::is_empty) {
            Vec::new()
        } else {
            list.names.clone()
        };
        (out, names)
    }

    /// The taffy style of a box.
    fn style(&mut self, id: BoxId, kind: Kind) -> Style {
        let b = self.engine.tree.get(id);
        let s = b.style.clone();
        let is_table = b.kind == BoxKind::Table;
        let is_replaced = matches!(b.kind, BoxKind::Replaced(_));
        let border = border_widths(&s);
        let mut t = Style {
            display: match kind {
                Kind::Flex => taffy::Display::Flex,
                Kind::Grid => taffy::Display::Grid,
                Kind::Leaf => taffy::Display::Block,
            },
            item_is_table: is_table,
            item_is_replaced: is_replaced,
            box_sizing: match s.box_sizing {
                BoxSizing::ContentBox => taffy::BoxSizing::ContentBox,
                BoxSizing::BorderBox => taffy::BoxSizing::BorderBox,
            },
            ..Style::default()
        };
        t.size = taffy::Size {
            width: self.dim(&s.width),
            height: self.dim(&s.height),
        };
        t.min_size = taffy::Size {
            width: self.lpa(&s.min_width),
            height: self.lpa(&s.min_height),
        };
        // In fragmentation, an item of auto height in a column flex container of auto
        // height expands to hold its content, whatever its `min-height` (as Blink
        // does).
        if self.fragmenting
            && matches!(s.height, LengthPercentageAuto::Auto)
            && let Some(p) = b.parent
            && let ps = &self.engine.tree.get(p).style
            && self.engine.tree.get(p).kind == BoxKind::Flex
            && matches!(
                ps.flex_direction,
                FlexDirection::Column | FlexDirection::ColumnReverse
            )
            && matches!(ps.height, LengthPercentageAuto::Auto)
            && matches!(ps.max_height, MaxSize::None)
        {
            t.min_size.height = taffy::LengthPercentageAuto::auto();
        }
        let max = |tree: &mut Self, v: &MaxSize| match v {
            MaxSize::None => taffy::LengthPercentageAuto::auto(),
            MaxSize::Value(l) => tree.lpa(&LengthPercentageAuto::Value(*l)),
        };
        t.max_size = taffy::Size {
            width: max(self, &s.max_width),
            height: max(self, &s.max_height),
        };
        t.margin = taffy::Rect {
            left: self.lpa(&s.margin_left),
            right: self.lpa(&s.margin_right),
            top: self.lpa(&s.margin_top),
            bottom: self.lpa(&s.margin_bottom),
        };
        t.padding = taffy::Rect {
            left: self.lp(s.padding_left),
            right: self.lp(s.padding_right),
            top: self.lp(s.padding_top),
            bottom: self.lp(s.padding_bottom),
        };
        t.border = taffy::Rect {
            left: taffy::LengthPercentage::length(border.left),
            right: taffy::LengthPercentage::length(border.right),
            top: taffy::LengthPercentage::length(border.top),
            bottom: taffy::LengthPercentage::length(border.bottom),
        };
        t.align_self = item_align(s.align_self);
        t.justify_self = item_align(s.justify_self);
        match &s.flex_basis {
            FlexBasis::Size(b) => t.flex_basis = self.dim(b),
            FlexBasis::Content => {
                // The content size: the main size does not count (as `auto` with an
                // automatic main size).
                t.flex_basis = taffy::Dimension::auto();
                if let Some(p) = b.parent
                    && matches!(
                        self.engine.tree.get(p).style.flex_direction,
                        FlexDirection::Column | FlexDirection::ColumnReverse
                    )
                {
                    t.size.height = taffy::Dimension::auto();
                } else {
                    t.size.width = taffy::Dimension::auto();
                }
            }
        }
        t.flex_grow = s.flex_grow;
        t.flex_shrink = s.flex_shrink;
        t.grid_row = taffy::Line {
            start: placement(&s.grid_row_start),
            end: placement(&s.grid_row_end),
        };
        t.grid_column = taffy::Line {
            start: placement(&s.grid_column_start),
            end: placement(&s.grid_column_end),
        };
        if kind != Kind::Leaf {
            t.align_items = item_align(s.align_items).unwrap_or(taffy::AlignItems::NORMAL);
            t.justify_items = item_align(s.justify_items).unwrap_or(taffy::AlignItems::NORMAL);
            t.align_content = content_align(s.align_content);
            t.justify_content = content_align(s.justify_content);
            t.gap = taffy::Size {
                width: self.lp(s.column_gap.unwrap_or(LengthPercentage::ZERO)),
                height: self.lp(s.row_gap),
            };
            t.flex_direction = match s.flex_direction {
                FlexDirection::Row => taffy::FlexDirection::Row,
                FlexDirection::RowReverse => taffy::FlexDirection::RowReverse,
                FlexDirection::Column => taffy::FlexDirection::Column,
                FlexDirection::ColumnReverse => taffy::FlexDirection::ColumnReverse,
            };
            t.flex_wrap = match s.flex_wrap {
                FlexWrap::Nowrap => taffy::FlexWrap::NoWrap,
                FlexWrap::Wrap => taffy::FlexWrap::Wrap,
                FlexWrap::WrapReverse => taffy::FlexWrap::WrapReverse,
            };
        }
        if kind == Kind::Grid {
            let (columns, column_names) = self.template(&s.grid_template_columns);
            let (rows, row_names) = self.template(&s.grid_template_rows);
            t.grid_template_columns = columns;
            t.grid_template_column_names = column_names;
            t.grid_template_rows = rows;
            t.grid_template_row_names = row_names;
            t.grid_auto_columns = s.grid_auto_columns.iter().map(|x| self.track(x)).collect();
            t.grid_auto_rows = s.grid_auto_rows.iter().map(|x| self.track(x)).collect();
            t.grid_auto_flow = match (s.grid_auto_flow.column, s.grid_auto_flow.dense) {
                (false, false) => taffy::GridAutoFlow::Row,
                (false, true) => taffy::GridAutoFlow::RowDense,
                (true, false) => taffy::GridAutoFlow::Column,
                (true, true) => taffy::GridAutoFlow::ColumnDense,
            };
            t.grid_template_areas =
                s.grid_template_areas
                    .as_ref()
                    .map(|a| taffy::GridTemplateAreas {
                        areas: a
                            .areas
                            .iter()
                            .map(|x| taffy::GridTemplateArea {
                                name: x.name.clone(),
                                row_start: x.row_start,
                                row_end: x.row_end,
                                column_start: x.column_start,
                                column_end: x.column_end,
                            })
                            .collect(),
                        row_count: a.rows,
                        column_count: a.columns,
                    });
        }
        t
    }

    /// Adds a box and, for a container, its items (in `order`); returns its node.
    fn build(&mut self, id: BoxId) -> usize {
        crate::with_stack(|| self.build_in(id))
    }

    fn build_in(&mut self, id: BoxId) -> usize {
        let kind = match self.engine.tree.get(id).kind {
            BoxKind::Flex => Kind::Flex,
            BoxKind::Grid => Kind::Grid,
            _ => Kind::Leaf,
        };
        let style = self.style(id, kind);
        let index = self.nodes.len();
        self.nodes.push(Node {
            id,
            kind,
            style,
            children: Vec::new(),
            cache: taffy::Cache::new(),
            layout: taffy::Layout::new(),
        });
        if kind != Kind::Leaf {
            let mut items = self.engine.tree.get(id).children.clone();
            // Absolutely positioned children are not items.
            items.retain(|&c| !self.engine.is_absolute(c));
            items.sort_by_key(|&c| self.engine.tree.get(c).style.order);
            let children = items.into_iter().map(|c| self.build(c)).collect();
            self.nodes[index].children = children;
        }
        index
    }

    /// A leaf item laid out at a border-box width.
    /// Whether an in-flow child of the box has a percentage height or min-height.
    fn percent_children(&self, id: BoxId) -> bool {
        let tree = self.engine.tree;
        tree.get(id).children.iter().any(|&c| {
            let s = &tree.get(c).style;
            !tree.get(c).is_out_of_flow()
                && [&s.height, &s.min_height]
                    .iter()
                    .any(|v| matches!(v, LengthPercentageAuto::Value(l) if l.has_percentage()))
        })
    }

    fn laid(&mut self, id: BoxId, width: f32) -> &Fragment {
        self.laid
            .entry((id, width.to_bits()))
            .or_insert_with(|| self.engine.layout_cell(id, width))
    }

    fn leaf(&mut self, index: usize, inputs: LayoutInput) -> LayoutOutput {
        let id = self.nodes[index].id;
        let style = self.nodes[index].style.clone();
        let replaced = style.item_is_replaced;
        let edges = {
            let s = &self.engine.tree.get(id).style;
            let b = border_widths(s);
            let p = paddings(s, inputs.parent_size.width.unwrap_or(0.0));
            (
                b.left + b.right + p.left + p.right,
                b.top + b.bottom + p.top + p.bottom,
            )
        };
        let calcs = self.calcs.clone();
        let mut output = taffy::compute_leaf_layout(
            inputs,
            &style,
            |h, basis| resolve_calc(&calcs, h, basis),
            |known, available| self.measure(id, replaced, known, available, edges),
        );
        if inputs.run_mode == RunMode::PerformLayout && !replaced {
            let width = output.size.width;
            output.baselines = taffy::Baselines::from_first(self.laid(id, width).first_baseline());
        }
        output
    }

    /// The content-box size of a leaf item.
    fn measure(
        &mut self,
        id: BoxId,
        replaced: bool,
        known: taffy::Size<Option<f32>>,
        available: taffy::Size<AvailableSpace>,
        (edges_x, edges_y): (f32, f32),
    ) -> taffy::Size<f32> {
        if replaced {
            let (nw, nh) = self.engine.replaced_size(id, 0.0);
            let (width, height) = match (known.width, known.height) {
                (Some(w), Some(h)) => (w, h),
                (Some(w), None) if nw > 0.0 => (w, w * nh / nw),
                (None, Some(h)) if nh > 0.0 => (h * nw / nh, h),
                (Some(w), None) => (w, nh),
                (None, Some(h)) => (nw, h),
                (None, None) => (nw, nh),
            };
            return taffy::Size { width, height };
        }
        let width = match known.width {
            Some(w) => w,
            None => {
                let (min, max) = self.engine.intrinsic_content(id);
                match available.width {
                    AvailableSpace::Definite(a) => a.min(max).max(min),
                    AvailableSpace::MinContent => min,
                    AvailableSpace::MaxContent => max,
                }
            }
        };
        let content = matches!(
            self.engine.tree.get(id).style.flex_basis,
            FlexBasis::Content
        );
        let height = match known.height {
            Some(h) => h,
            // (`flex-basis: content`: the height of the content, not the box's own.)
            None if content => {
                let s = &self.engine.tree.get(id).style;
                let edge = border_widths(s).top + paddings(s, width).top;
                let f = self.laid(id, width + edges_x);
                let top = f.rect.y + edge;
                f.children
                    .iter()
                    .map(|c| c.rect.y + c.rect.height - top)
                    .fold(0.0, f32::max)
                    .max(0.0)
            }
            None => (self.laid(id, width + edges_x).rect.height - edges_y).max(0.0),
        };
        taffy::Size { width, height }
    }

    /// Runs layout from the root container.
    fn run(
        &mut self,
        width: Option<f32>,
        available: AvailableSpace,
        parent_width: Option<f32>,
        mode: RunMode,
    ) -> LayoutOutput {
        let inputs = LayoutInput {
            run_mode: mode,
            sizing_mode: SizingMode::InherentSize,
            axis: RequestedAxis::Both,
            known_dimensions: taffy::Size {
                width,
                height: None,
            },
            known_dimensions_are_definite: taffy::Size {
                width: width.is_some(),
                height: false,
            },
            parent_size: taffy::Size {
                width: parent_width,
                height: None,
            },
            available_space: taffy::Size {
                width: available,
                height: AvailableSpace::MaxContent,
            },
            vertical_margins_are_collapsible: taffy::Line::FALSE,
        };
        let out = self.compute_child_layout(NodeId::from(0usize), inputs);
        if mode == RunMode::PerformLayout {
            // The root's own layout is not stored by the algorithms.
            self.nodes[0].layout.size = out.size;
        }
        out
    }

    /// The fragment of a node with its border box at (x, y).
    fn fragment(&mut self, index: usize, x: f32, y: f32) -> Fragment {
        crate::with_stack(|| self.fragment_in(index, x, y))
    }

    fn fragment_in(&mut self, index: usize, x: f32, y: f32) -> Fragment {
        let layout = self.nodes[index].layout;
        let (w, h) = (layout.size.width, layout.size.height);
        let id = self.nodes[index].id;
        if self.nodes[index].kind == Kind::Leaf {
            let mut f = self.laid(id, w).clone();
            let columns = (f.rect.height - h).abs() > 0.01
                && super::multicol::is_multicol(&self.engine.tree.get(id).style);
            if columns || self.percent_children(id) {
                // Sized by the container: percentages inside refer to that size.
                let s = &self.engine.tree.get(id).style;
                let (b, p) = (border_widths(s), paddings(s, 0.0));
                let content = (h - b.top - b.bottom - p.top - p.bottom).max(0.0);
                self.engine.forced_basis.insert(id, content);
                f = self.engine.layout_cell(id, w);
                self.engine.forced_basis.remove(&id);
            }
            f.translate(x, y);
            f.rect.width = w;
            f.rect.height = h;
            return f;
        }
        let children = self.items(index, x, y);
        Fragment {
            id,
            rect: Rect {
                x,
                y,
                width: w,
                height: h,
            },
            kind: FragmentKind::Box,
            children,
            continues_before: false,
            continues_after: false,
            repeated: false,
        }
    }

    /// The fragments of a container's items, for its border box at (x, y), and
    /// placeholders for its absolutely positioned children at its content box's
    /// top-left corner.
    fn items(&mut self, index: usize, x: f32, y: f32) -> Vec<Fragment> {
        let children = self.nodes[index].children.clone();
        let mut out: Vec<Fragment> = children
            .into_iter()
            .map(|c| {
                let l = self.nodes[c].layout;
                self.fragment(c, x + l.location.x, y + l.location.y)
            })
            .collect();
        let id = self.nodes[index].id;
        let b = self.engine.tree.get(id);
        let border = border_widths(&b.style);
        let padding = paddings(&b.style, self.nodes[index].layout.size.width);
        let size = self.nodes[index].layout.size;
        let content = (
            size.width - border.left - border.right - padding.left - padding.right,
            size.height - border.top - border.bottom - padding.top - padding.bottom,
        );
        let flex = matches!(b.kind, BoxKind::Flex | BoxKind::Grid);
        let children = b.children.clone();
        for c in children {
            if self.engine.is_absolute(c) {
                if flex {
                    self.engine.flex_static.insert(c, content);
                }
                out.push(Fragment {
                    id: c,
                    rect: Rect {
                        x: x + border.left + padding.left,
                        y: y + border.top + padding.top,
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
        }
        out
    }
}

struct ChildIter<'t>(std::slice::Iter<'t, usize>);

impl Iterator for ChildIter<'_> {
    type Item = NodeId;
    fn next(&mut self) -> Option<NodeId> {
        self.0.next().map(|&c| NodeId::from(c))
    }
}

impl TraversePartialTree for Tree<'_, '_> {
    type ChildIter<'t>
        = ChildIter<'t>
    where
        Self: 't;

    fn child_ids(&self, node: NodeId) -> Self::ChildIter<'_> {
        ChildIter(self.nodes[usize::from(node)].children.iter())
    }

    fn child_count(&self, node: NodeId) -> usize {
        self.nodes[usize::from(node)].children.len()
    }

    fn get_child_id(&self, node: NodeId, index: usize) -> NodeId {
        NodeId::from(self.nodes[usize::from(node)].children[index])
    }
}

impl TraverseTree for Tree<'_, '_> {}

impl LayoutPartialTree for Tree<'_, '_> {
    type CoreContainerStyle<'t>
        = &'t Style
    where
        Self: 't;
    type CustomIdent = String;

    fn get_core_container_style(&self, node: NodeId) -> Self::CoreContainerStyle<'_> {
        &self.nodes[usize::from(node)].style
    }

    fn resolve_calc_value(&self, handle: CalcHandle, basis: f32) -> f32 {
        resolve_calc(&self.calcs, handle, basis)
    }

    fn set_unrounded_layout(&mut self, node: NodeId, layout: &taffy::Layout) {
        self.nodes[usize::from(node)].layout = *layout;
    }

    fn compute_child_layout(&mut self, node: NodeId, inputs: LayoutInput) -> LayoutOutput {
        crate::with_stack(|| {
            taffy::compute_cached_layout(self, node, inputs, |tree, node, inputs| {
                let index = usize::from(node);
                match tree.nodes[index].kind {
                    Kind::Flex => taffy::compute_flexbox_layout(tree, node, inputs),
                    Kind::Grid => taffy::compute_grid_layout(tree, node, inputs),
                    Kind::Leaf => tree.leaf(index, inputs),
                }
            })
        })
    }
}

impl CacheTree for Tree<'_, '_> {
    fn cache_get(&self, node: NodeId, inputs: &LayoutInput) -> Option<LayoutOutput> {
        self.nodes[usize::from(node)].cache.get(inputs)
    }

    fn cache_store(&mut self, node: NodeId, inputs: &LayoutInput, output: LayoutOutput) {
        self.nodes[usize::from(node)].cache.store(inputs, output);
    }

    fn cache_clear(&mut self, node: NodeId) {
        self.nodes[usize::from(node)].cache.clear();
    }
}

impl LayoutFlexboxContainer for Tree<'_, '_> {
    type FlexboxContainerStyle<'t>
        = &'t Style
    where
        Self: 't;
    type FlexboxItemStyle<'t>
        = &'t Style
    where
        Self: 't;

    fn get_flexbox_container_style(&self, node: NodeId) -> Self::FlexboxContainerStyle<'_> {
        &self.nodes[usize::from(node)].style
    }

    fn get_flexbox_child_style(&self, node: NodeId) -> Self::FlexboxItemStyle<'_> {
        &self.nodes[usize::from(node)].style
    }
}

impl LayoutGridContainer for Tree<'_, '_> {
    type GridContainerStyle<'t>
        = &'t Style
    where
        Self: 't;
    type GridItemStyle<'t>
        = &'t Style
    where
        Self: 't;

    fn get_grid_container_style(&self, node: NodeId) -> Self::GridContainerStyle<'_> {
        &self.nodes[usize::from(node)].style
    }

    fn get_grid_child_style(&self, node: NodeId) -> Self::GridItemStyle<'_> {
        &self.nodes[usize::from(node)].style
    }

    fn set_detailed_grid_info(&mut self, node: NodeId, info: taffy::DetailedGridInfo) {
        if usize::from(node) == 0 {
            self.grid_rows = Some(
                info.rows
                    .positions
                    .iter()
                    .map(|l| (l.start, l.end))
                    .collect(),
            );
            self.grid_info = Some(info);
        }
    }
}

/// Groups items into pieces: items whose vertical extents overlap share a piece.
/// `head` is the container's top border and padding.
fn pieces(items: Vec<Fragment>, head: f32) -> (Vec<Piece>, f32) {
    lined_pieces(items, head, &HashMap::new())
}

/// [`pieces`], for the flex lines `line_of` gives the items: a line starts a piece
/// even where it overlaps the one before (items with negative margins).
fn lined_pieces(
    mut items: Vec<Fragment>,
    head: f32,
    line_of: &HashMap<BoxId, usize>,
) -> (Vec<Piece>, f32) {
    let line = |f: &Fragment| line_of.get(&f.id).copied().unwrap_or(0);
    // Lines in the order they come down the container (`wrap-reverse` lays the first
    // one at the bottom).
    let mut tops: HashMap<usize, f32> = HashMap::new();
    for f in &items {
        let t = tops.entry(line(f)).or_insert(f32::INFINITY);
        *t = t.min(f.rect.y);
    }
    let top = |f: &Fragment| tops[&line(f)];
    items.sort_by(|a, b| {
        top(a)
            .total_cmp(&top(b))
            .then(line(a).cmp(&line(b)))
            .then(a.rect.y.total_cmp(&b.rect.y))
    });
    let mut out: Vec<(f32, f32, Vec<Fragment>)> = Vec::new();
    let mut current = 0;
    for f in items {
        let (top, bottom) = (f.rect.y, f.rect.y + f.rect.height);
        let same_line = line(&f) == current;
        current = line(&f);
        match out.last_mut() {
            Some((_, b, group)) if same_line && top < *b - 0.01 => {
                *b = b.max(bottom);
                group.push(f);
            }
            _ => out.push((top, bottom, vec![f])),
        }
    }
    let mut previous = head;
    let mut result = Vec::with_capacity(out.len());
    for (top, bottom, mut group) in out {
        // Items above the previous piece's end (negative margins) overflow the piece
        // upwards instead of moving the rest down.
        let start = top.max(previous);
        for f in &mut group {
            f.translate(0.0, -start);
        }
        result.push(Piece {
            gap_before: (start - previous).max(0.0),
            height: (bottom - start).max(0.0),
            fragments: group,
            break_before: None,
            avoid_before: false,
            keep_gap: false,
            break_gap: None,
        });
        previous = previous.max(bottom);
    }
    (result, previous)
}

/// Groups grid items into pieces by rows (`rows`: start and end of each track): rows
/// joined by items that span them share a piece, and empty rows make pieces of their
/// own; the gaps between pieces are the gutters. `head` is the container's top border
/// and padding.
fn grid_pieces(mut items: Vec<Fragment>, rows: &[(f32, f32)], head: f32) -> (Vec<Piece>, f32) {
    // The row an edge falls in: the last one starting at or above it.
    let row_of = |y: f32| {
        rows.iter()
            .rposition(|&(start, _)| start <= y + 0.01)
            .unwrap_or(0)
    };
    let n = rows.len();
    // How far the rows joined with each row by spanning items reach.
    let mut reach: Vec<usize> = (0..n).collect();
    let spans: Vec<(usize, usize)> = items
        .iter()
        .map(|f| {
            let first = row_of(f.rect.y);
            // The last row the item reaches into.
            let bottom = f.rect.y + f.rect.height;
            let last = rows
                .iter()
                .rposition(|&(start, _)| start < bottom - 0.01)
                .unwrap_or(0)
                .max(first);
            (first, last)
        })
        .collect();
    for &(first, last) in &spans {
        reach[first] = reach[first].max(last);
    }
    let mut groups: Vec<(usize, usize)> = Vec::new();
    let mut r = 0;
    while r < n {
        let mut end = reach[r];
        let mut k = r;
        while k <= end {
            end = end.max(reach[k]);
            k += 1;
        }
        groups.push((r, end));
        r = end + 1;
    }
    let mut buckets: Vec<Vec<Fragment>> = vec![Vec::new(); groups.len()];
    for (f, (first, _)) in items.drain(..).zip(spans) {
        let g = groups
            .iter()
            .position(|&(a, b)| (a..=b).contains(&first))
            .unwrap_or(0);
        buckets[g].push(f);
    }
    let mut previous = head;
    let mut result = Vec::with_capacity(groups.len());
    for (&(a, b), mut group) in groups.iter().zip(buckets) {
        let top = rows[a].0;
        let bottom = rows[b].1.max(super::pieces::bottom_of(&group));
        for f in &mut group {
            f.translate(0.0, -top);
        }
        result.push(Piece {
            gap_before: (top - previous).max(0.0),
            height: (bottom - top).max(0.0),
            fragments: group,
            break_before: None,
            avoid_before: false,
            keep_gap: false,
            break_gap: None,
        });
        previous = previous.max(rows[b].1);
    }
    (result, previous)
}

impl Engine<'_> {
    /// Records the grid areas of the absolutely positioned children of the grid
    /// container `id` (border box `width` × `height`) that name grid lines: their
    /// containing block when the container is one (CSS Grid Layout 1, section 9.1). A
    /// line that does not exist, or `auto`, stands for the padding edge.
    fn resolve_grid_areas(
        &mut self,
        id: BoxId,
        info: &taffy::DetailedGridInfo,
        width: f32,
        height: f32,
    ) {
        let b = self.tree.get(id);
        if !matches!(b.kind, BoxKind::Grid) {
            return;
        }
        let border = border_widths(&b.style);
        let padding_box = taffy::Rect {
            left: border.left,
            right: width - border.right,
            top: border.top,
            bottom: height - border.bottom,
        };
        let rtl = b.style.direction == crate::style::properties::Direction::Rtl;
        for c in b.children.clone() {
            if !self.is_absolute(c) {
                continue;
            }
            // (Only when the container is its containing block.)
            if !self.makes_containing_block(c, &b.style) {
                self.grid_areas.remove(&c);
                continue;
            }
            let cs = &self.tree.get(c).style;
            let lines = [
                &cs.grid_row_start,
                &cs.grid_row_end,
                &cs.grid_column_start,
                &cs.grid_column_end,
            ];
            if lines.iter().all(|l| matches!(l, GridLine::Auto)) {
                self.grid_areas.remove(&c);
                continue;
            }
            let area = info.resolve_absolute_grid_area(
                taffy::Line {
                    start: placement(&cs.grid_row_start),
                    end: placement(&cs.grid_row_end),
                },
                taffy::Line {
                    start: placement(&cs.grid_column_start),
                    end: placement(&cs.grid_column_end),
                },
                if rtl {
                    taffy::Direction::Rtl
                } else {
                    taffy::Direction::Ltr
                },
                padding_box,
            );
            self.grid_areas.insert(
                c,
                Rect {
                    x: area.left,
                    y: area.top,
                    width: (area.right - area.left).max(0.0),
                    height: (area.bottom - area.top).max(0.0),
                },
            );
        }
    }

    /// Min-content and max-content widths of a flex or grid container's content box.
    pub(super) fn flex_grid_intrinsic(&mut self, id: BoxId) -> (f32, f32) {
        let s = self.tree.get(id).style.clone();
        let b = border_widths(&s);
        let p = paddings(&s, 0.0);
        let edges = b.left + b.right + p.left + p.right;
        let mut size = |available| {
            let mut tree = Tree::new(self);
            tree.build(id);
            let out = tree.run(None, available, None, RunMode::ComputeSize);
            (out.size.width - edges).max(0.0)
        };
        let min = size(AvailableSpace::MinContent);
        let max = size(AvailableSpace::MaxContent);
        (min, max.max(min))
    }

    /// A forced break before (or after) a laid-out flex or grid item: its own, or one
    /// of the items in the first (or last) row of a flex or grid container it is.
    /// Whether a forced break comes before or after `f` or any box inside it.
    fn has_forced_break(&self, flow: &Flow, f: &Fragment) -> bool {
        matches!(f.kind, FragmentKind::Box)
            && (self.edge_break(flow, f.id, false).is_some()
                || self.edge_break(flow, f.id, true).is_some()
                || f.children.iter().any(|c| self.has_forced_break(flow, c)))
    }

    fn item_break(&self, flow: &Flow, f: &Fragment, after: bool) -> Option<BreakBetween> {
        if let Some(b) = self.edge_break(flow, f.id, after) {
            return Some(b);
        }
        if !matches!(self.tree.get(f.id).kind, BoxKind::Flex | BoxKind::Grid) {
            return None;
        }
        let edge = |c: &Fragment| {
            if after {
                c.rect.y + c.rect.height
            } else {
                -c.rect.y
            }
        };
        let extreme = f
            .children
            .iter()
            .map(edge)
            .fold(f32::NEG_INFINITY, f32::max);
        f.children
            .iter()
            .filter(|c| (edge(c) - extreme).abs() < 0.01)
            .find_map(|c| self.item_break(flow, c, after))
    }

    /// The items of a column flex container, which `groups` group, with each flex line
    /// fragmented on its own (CSS Flexbox 1, section 12): a forced break between two
    /// items of a line, or an item of the line that cannot be split straddling a
    /// fragmentainer end, moves the rest of the line to the next fragmentainer. The
    /// container's border box starts `head` above the current position of `flow`.
    fn break_flex_lines(
        &self,
        flow: &Flow,
        groups: Vec<Piece>,
        head: f32,
        bottom: f32,
        broke_before: bool,
        width: f32,
    ) -> (Vec<Piece>, f32) {
        let mut items = Vec::new();
        let mut y = head;
        for p in groups.clone() {
            y += p.gap_before;
            for mut f in p.fragments {
                f.translate(0.0, y);
                items.push(f);
            }
            y += p.height;
        }
        // The fragmentainer ends, from the container's top.
        let first = flow.limit - (flow.y - head);
        let page = flow.next_page_height(self.page_rules).max(1.0);
        let boundary = |y: f32| {
            if y <= first + 0.01 {
                first
            } else {
                first + ((y - first - 0.01) / page).ceil() * page
            }
        };
        let at_boundary =
            |y: f32| (y - first).abs() < 0.01 || (y > first && (y - boundary(y)).abs() < 0.01);
        let splitter = Splitter {
            lanes: false,
            tree: self.tree,
            page,
            full: page,
            strict: true,
            slice_tall: flow.columns.is_none(),
            at_top: false,
        };
        // Flex lines: items whose horizontal extents overlap.
        // (Placeholders of absolutely positioned children are in no line.)
        let mut order: Vec<usize> = (0..items.len())
            .filter(|&i| matches!(items[i].kind, FragmentKind::Box))
            .collect();
        order.sort_by(|&a, &b| items[a].rect.x.total_cmp(&items[b].rect.x));
        let mut lines: Vec<(f32, f32, Vec<usize>)> = Vec::new();
        for i in order {
            let r = items[i].rect;
            match lines
                .iter_mut()
                .find(|(x0, x1, _)| r.x < *x1 - 0.01 && r.x + r.width > *x0 + 0.01)
            {
                Some((x0, x1, line)) => {
                    *x0 = x0.min(r.x);
                    *x1 = x1.max(r.x + r.width);
                    line.push(i);
                }
                None => lines.push((r.x, r.x + r.width, vec![i])),
            }
        }
        // A single line is fragmented as the pieces are placed.
        if lines.len() < 2 {
            return (groups, bottom);
        }
        let container_at_top = flow.y - head <= flow.geometry.area_top() + 0.01;
        // The parts of an item split at the fragmentainer ends it crosses, positioned
        // in the container, each within one fragmentainer.
        let split_parts = |f: &Fragment| -> Vec<Fragment> {
            if !matches!(f.kind, FragmentKind::Box) || splitter.whole(f) {
                return vec![f.clone()];
            }
            let mut out = Vec::new();
            let (mut top, mut h) = (f.rect.y, f.rect.height);
            let mut g = f.clone();
            g.translate(0.0, -top);
            let mut part = vec![g];
            for _ in 0..1000 {
                let cut = boundary(top + 0.02) - top;
                if cut >= h - 0.01 || cut <= 0.01 {
                    break;
                }
                let sp = Splitter {
                    lanes: false,
                    at_top: at_boundary(top) || (top <= head + 0.01 && container_at_top),
                    ..splitter
                };
                let (mut first_part, mut rest) = sp.split(part.clone(), cut);
                // Nothing left above the cut at a fragmentainer top: `widows` and
                // `orphans` give way, or the item stays whole.
                let stuck = |rest: &[Fragment]| {
                    let mut r = rest.to_vec();
                    sp.normalize_rest(&mut r, cut);
                    super::pieces::bottom_of(&r) >= h - 0.01
                };
                if sp.at_top && stuck(&rest) {
                    (first_part, rest) = Splitter {
                        lanes: false,
                        strict: false,
                        ..sp
                    }
                    .split(part.clone(), cut);
                    if stuck(&rest) {
                        break;
                    }
                }
                if rest.is_empty() {
                    part = first_part;
                    break;
                }
                for mut a in first_part {
                    a.translate(0.0, top);
                    out.push(a);
                }
                sp.normalize_rest(&mut rest, cut);
                let auto = matches!(self.tree.get(f.id).style.height, LengthPercentageAuto::Auto)
                    || matches!(self.tree.get(f.id).style.flex_basis, FlexBasis::Content);
                let rest_h = if auto {
                    super::pieces::bottom_of(&rest).max(h - cut)
                } else {
                    h - cut
                };
                for r in &mut rest {
                    if matches!(r.kind, FragmentKind::Box) && r.id == f.id {
                        r.rect.height = rest_h - r.rect.y;
                    }
                }
                (part, top, h) = (rest, top + cut, rest_h);
            }
            for mut a in part {
                a.translate(0.0, top);
                out.push(a);
            }
            out
        };
        // How much each item grew from the content its breaks pushed down.
        let mut extra: HashMap<usize, f32> = HashMap::new();
        // Items a forced break moved, with the break: a piece they start breaks
        // before it.
        let mut moved = HashMap::new();
        // The tops of the margin boxes of items after forced breaks, when above their
        // border boxes.
        let mut forced_top: HashMap<usize, f32> = HashMap::new();
        for (n, (_, _, mut line)) in lines.into_iter().enumerate() {
            line.sort_by(|&a, &b| items[a].rect.y.total_cmp(&items[b].rect.y));
            let mut shift = 0.0;
            for k in 0..line.len() {
                let i = line[k];
                items[i].translate(0.0, shift);
                let r = items[i].rect;
                // A forced break before the first item of a line moves that line,
                // unless one went before the container (propagated from its items).
                let forced = if k > 0 {
                    self.edge_break(flow, items[line[k - 1]].id, true).is_some()
                        || self.edge_break(flow, items[i].id, false).is_some()
                } else {
                    n > 0 && !broke_before && self.edge_break(flow, items[i].id, false).is_some()
                };
                let end = boundary(r.y + 0.02);
                // The break goes before the item's margin box.
                let margin =
                    lpa(&self.tree.get(items[i].id).style.margin_top, width).unwrap_or(0.0);
                let delta = if forced {
                    let top = r.y - margin;
                    // (A line whose first item starts above the container, pulled up by
                    // a negative margin, has nothing before it to break from.)
                    if at_boundary(top) || (k == 0 && margin < 0.0 && top <= head + 0.01) {
                        0.0
                    } else {
                        boundary(top) - top
                    }
                } else if splitter.whole(&items[i])
                    && end < r.y + r.height - 0.01
                    && !at_boundary(r.y)
                    && r.height <= page + 0.01
                {
                    end - r.y
                } else if k > 0
                    && r.height > page + 0.01
                    && !at_boundary(r.y)
                    && !matches!(
                        self.tree.get(items[i].id).style.break_inside,
                        BreakInside::Auto
                    )
                {
                    // Avoiding breaks inside but taller than a fragmentainer: it starts
                    // at the top of the next one, to break as little as it can.
                    end - r.y
                } else {
                    0.0
                };
                if forced && margin < 0.0 {
                    // (Its column is where its margin box starts, after the break.)
                    forced_top.insert(i, items[i].rect.y + delta - margin);
                }
                if delta > 0.0 && forced {
                    let b = self.edge_break(flow, items[i].id, false).or_else(|| {
                        (k > 0)
                            .then(|| self.edge_break(flow, items[line[k - 1]].id, true))
                            .flatten()
                    });
                    if let Some(b) = b {
                        moved.insert(items[i].id, (b, margin));
                    }
                }
                if delta > 0.0 {
                    items[i].translate(0.0, delta);
                    shift += delta;
                } else if !forced {
                    // Split across fragmentainer ends: content pushed down by the breaks
                    // makes it taller, and the rest of its line moves down with it.
                    let parts = split_parts(&items[i]);
                    let end = parts.last().map_or(0.0, |f| f.rect.y + f.rect.height);
                    let grown = end - (items[i].rect.y + items[i].rect.height);
                    if grown > 0.01 {
                        extra.insert(i, grown);
                        items[i].rect.height += grown;
                        shift += grown;
                    }
                }
                // Where the item starts now, at a fragmentainer start.
                let now = items[i].rect.y;
                if k > 0 && !forced && at_boundary(now) && now > first - 0.01 {
                    // A break avoided between two items: the one before moves with it,
                    // keeping the space between them.
                    let p = line[k - 1];
                    let pr = items[p].rect;
                    let avoid_column = flow.columns.is_some()
                        && (self.tree.get(items[p].id).style.break_after
                            == BreakBetween::AvoidColumn
                            || self.tree.get(items[i].id).style.break_before
                                == BreakBetween::AvoidColumn);
                    if (self.avoids_break_between(items[p].id, items[i].id) || avoid_column)
                        && !at_boundary(pr.y)
                        && pr.height <= page + 0.01
                        // (One with content breaks inside it instead: not done.)
                        && (items[p].children.is_empty() || splitter.whole(&items[p]))
                    {
                        items[p].translate(0.0, now - pr.y);
                        // (Its distance from the one before, as laid out.)
                        let keep = r.y - pr.y;
                        items[i].translate(0.0, keep);
                        shift += keep;
                    }
                }
            }
        }
        // Each line was fragmented on its own: the items are split into parts, one
        // piece per fragmentainer, which the pieces are placed as.
        if flow.limit.is_finite() && moved.is_empty() {
            let column = |y: f32| {
                if y < first - 0.01 {
                    0
                } else {
                    1 + ((y - first + 0.01) / page).floor() as usize
                }
            };
            let start = |k: usize| {
                if k == 0 {
                    head
                } else {
                    first + (k - 1) as f32 * page
                }
            };
            let mut columns: Vec<Vec<Fragment>> = Vec::new();
            let mut end = 0.0f32;
            for (i, f) in items.into_iter().enumerate() {
                let mut f = f;
                if let Some(e) = extra.get(&i) {
                    f.rect.height -= e;
                }
                for (j, part) in split_parts(&f).into_iter().enumerate() {
                    let k = column(match forced_top.get(&i) {
                        Some(&t) if j == 0 => t,
                        _ => part.rect.y,
                    });
                    end = end.max(part.rect.y + part.rect.height);
                    if columns.len() <= k {
                        columns.resize_with(k + 1, Vec::new);
                    }
                    columns[k].push(part);
                }
            }
            let n = columns.len();
            let out = columns
                .into_iter()
                .enumerate()
                .map(|(k, mut fragments)| {
                    let s = start(k);
                    for f in &mut fragments {
                        f.translate(0.0, -s);
                    }
                    let height = if k + 1 < n {
                        start(k + 1) - s
                    } else {
                        (end - s).max(0.0)
                    };
                    Piece {
                        gap_before: 0.0,
                        height: height.max(0.0),
                        fragments,
                        break_before: None,
                        avoid_before: false,
                        keep_gap: true,
                        break_gap: None,
                    }
                })
                .collect();
            return (out, end.max(head));
        }
        let (mut out, bottom) = pieces(items, head);
        // The items keep their offsets: margins are not truncated at breaks.
        for p in &mut out {
            p.keep_gap = true;
        }
        for p in &mut out {
            let Some((b, margin)) = p
                .fragments
                .iter()
                .filter(|f| f.rect.y.abs() < 0.01)
                .find_map(|f| moved.get(&f.id).copied())
            else {
                continue;
            };
            // After the break, the item's top margin.
            p.break_before = Some(b);
            p.gap_before = margin;
            p.keep_gap = true;
        }
        (out, bottom)
    }

    /// Lays out a flex or grid container into the flow.
    pub(super) fn layout_flex_grid(
        &mut self,
        flow: &mut Flow,
        id: BoxId,
        cb_x: f32,
        cb_width: f32,
        next: Option<BoxId>,
    ) {
        let b = self.tree.get(id);
        let s = b.style.clone();
        let b_kind = b.kind.clone();
        let shrink = b.is_inline_level() || b.is_out_of_flow();
        let h = self.horizontal(id, cb_width, shrink);
        let x = cb_x + h.margin_left;
        let width = h.border_box();
        let head = h.border.top + h.padding.top;

        let lanes = matches!(s.display, Display::GridLanes | Display::InlineGridLanes);
        let (items, height, rows) = if lanes {
            // The fragmentainer breaks the items meet, from the container's top: items
            // that avoid breaks inside move past them (CSS Grid Layout 3).
            let breaks = (flow.fragmentable && flow.limit.is_finite()).then(|| {
                let top = flow.y + flow.margin.collapsed();
                (flow.limit - top, flow.geometry.content_height())
            });
            let (items, height) = self.lanes(id, x, width, breaks);
            (items, height, None)
        } else {
            let used = self.used_height(id, &s.height).filter(
                |_| matches!(&s.height, LengthPercentageAuto::Value(l) if l.has_percentage()),
            );
            let mut tree = Tree::new(self);
            tree.fragmenting = flow.fragmentable && flow.limit.is_finite();
            tree.build(id);
            // Percentages of the container's own height refer to its containing block.
            if let Some(h) = used {
                tree.nodes[0].style.size.height = taffy::Dimension::length(h);
            }
            let out = tree.run(
                Some(width),
                AvailableSpace::Definite(width),
                Some(cb_width),
                RunMode::PerformLayout,
            );
            let rows = tree.grid_rows.take();
            let info = tree.grid_info.take();
            let mut items = tree.items(0, x, 0.0);
            if let Some(info) = info {
                self.resolve_grid_areas(id, &info, out.size.width, out.size.height);
                // The placeholder of a box in a grid area is at its top, to move with
                // its rows when they break.
                for f in &mut items {
                    if matches!(f.kind, FragmentKind::Placeholder)
                        && let Some(area) = self.grid_areas.get(&f.id)
                    {
                        f.rect.x = x + area.x;
                        f.rect.y = area.y;
                    }
                }
            }
            (items, out.size.height, rows)
        };
        let height = if lanes {
            // A definite height of the container.
            self.used_height(id, &s.height)
                .map_or(height, |v| match s.box_sizing {
                    BoxSizing::ContentBox => {
                        v + h.border.top + h.border.bottom + h.padding.top + h.padding.bottom
                    }
                    BoxSizing::BorderBox => v,
                })
        } else {
            height
        };

        // Forced breaks before and after items apply between the pieces (flex lines,
        // grid rows) they start and end; those of the first piece apply before the
        // container (CSS Flexbox 1, section 12).
        // The flex line of each item of a multi-line row container: a new line starts
        // where an item begins before the end of the previous one on the main axis.
        let row = matches!(
            s.flex_direction,
            FlexDirection::Row | FlexDirection::RowReverse
        );
        let line_of: HashMap<BoxId, usize> =
            if b_kind == BoxKind::Flex && row && !matches!(s.flex_wrap, FlexWrap::Nowrap) {
                let reverse = s.flex_direction == FlexDirection::RowReverse;
                let mut line = 0;
                let mut last: Option<Rect> = None;
                items
                    .iter()
                    .filter(|f| matches!(f.kind, FragmentKind::Box))
                    .map(|f| {
                        if let Some(p) = last {
                            let back = if reverse {
                                f.rect.x + f.rect.width > p.x + 0.01
                            } else {
                                f.rect.x < p.x + p.width - 0.01
                            };
                            if back {
                                line += 1;
                            }
                        }
                        last = Some(f.rect);
                        (f.id, line)
                    })
                    .collect()
            } else if b_kind == BoxKind::Flex && !row && matches!(s.flex_wrap, FlexWrap::Nowrap) {
                // A single column line: a forced break between two items starts a
                // piece, even where the item overlaps the ones before (negative
                // margins).
                let mut line = 0;
                let mut prev: Option<BoxId> = None;
                items
                    .iter()
                    .filter(|f| matches!(f.kind, FragmentKind::Box))
                    .map(|f| {
                        if let Some(p) = prev
                            && (self.edge_break(flow, p, true).is_some()
                                || self.edge_break(flow, f.id, false).is_some())
                        {
                            line += 1;
                        }
                        prev = Some(f.id);
                        (f.id, line)
                    })
                    .collect()
            } else {
                HashMap::new()
            };
        let (mut pieces, bottom) = match rows {
            Some(rows) if !rows.is_empty() => grid_pieces(items, &rows, head),
            _ => lined_pieces(items, head, &line_of),
        };
        // Grid lanes are independent flows: one piece holds every item, so content a
        // break pushes down in one lane moves only the items below it in that lane.
        // (Not with forced breaks between items, which apply between pieces.)
        let row_lanes = s.grid_lanes_direction.row.unwrap_or(
            s.grid_template_columns.items.is_empty() && !s.grid_template_rows.items.is_empty(),
        );
        if lanes
            && !row_lanes
            && pieces.len() > 1
            && !pieces.iter().flat_map(|p| &p.fragments).any(|f| {
                self.has_forced_break(flow, f)
                    // (Nor with content overflowing an item.)
                    || super::pieces::extent(f) > f.rect.y + f.rect.height + 0.01
            })
        {
            // (A piece the break before which is avoided stays one of its own: the
            // break is chosen between pieces.)
            // (So do the pieces before such a break: the piece before it may move on
            // with it.)
            let avoided: Vec<bool> = (0..pieces.len())
                .map(|k| {
                    k > 0
                        && pieces[k].fragments.iter().any(|f| {
                            pieces[k - 1]
                                .fragments
                                .iter()
                                .any(|g| self.avoids_break_between(g.id, f.id))
                        })
                })
                .collect();
            let mut out: Vec<Piece> = Vec::new();
            for (k, p) in pieces.into_iter().enumerate() {
                let alone = avoided[k] || avoided.get(k + 1).copied().unwrap_or(false);
                let last_alone = k > 0 && avoided[k - 1];
                match out.last_mut() {
                    Some(m) if !alone && !last_alone => {
                        let at = m.height + p.gap_before;
                        for mut f in p.fragments {
                            f.translate(0.0, at);
                            m.fragments.push(f);
                        }
                        m.height = at + p.height;
                    }
                    _ => out.push(p),
                }
            }
            pieces = out;
        }
        if matches!(b_kind, BoxKind::Flex) && matches!(s.flex_wrap, FlexWrap::Nowrap) {
            for p in &mut pieces {
                p.keep_gap = true;
            }
        } else if !line_of.is_empty() {
            // The space before a piece of a line that started in an earlier piece is
            // free space inside that line.
            let mut seen = std::collections::HashSet::new();
            for p in &mut pieces {
                let lines: Vec<usize> = p
                    .fragments
                    .iter()
                    .filter_map(|f| line_of.get(&f.id).copied())
                    .collect();
                p.keep_gap = lines.iter().any(|l| seen.contains(l));
                seen.extend(lines);
            }
        }
        let mut after = None;
        let mut previous: Vec<BoxId> = Vec::new();
        let mut first = true;
        for piece in &mut pieces {
            let own = piece
                .fragments
                .iter()
                .find_map(|f| self.item_break(flow, f, false));
            // The items' margins before a forced break of their own are kept after it;
            // the row gap and free space are not.
            if own.is_some() && !first && matches!(b_kind, BoxKind::Flex) && !line_of.is_empty() {
                let margin = piece
                    .fragments
                    .iter()
                    .filter(|f| matches!(f.kind, FragmentKind::Box))
                    .map(|f| lpa(&self.tree.get(f.id).style.margin_top, width).unwrap_or(0.0))
                    .fold(f32::INFINITY, f32::min);
                if margin.is_finite() && margin > 0.0 {
                    piece.break_gap = Some(margin.min(piece.gap_before));
                }
            }
            first = false;
            piece.break_before = own.or(after);
            // A break avoided between an item of the previous line (row) and one of
            // this one.
            piece.avoid_before = piece
                .fragments
                .iter()
                .any(|f| previous.iter().any(|&p| self.avoids_break_between(p, f.id)));
            previous = piece.fragments.iter().map(|f| f.id).collect();
            after = piece
                .fragments
                .iter()
                .find_map(|f| self.item_break(flow, f, true));
        }
        // (Pieces of placeholders alone, of absolutely positioned children, come
        // before the first line without being one; an empty grid row is one.)
        let before = pieces
            .iter_mut()
            .find(|p| {
                p.height > 0.01
                    || p.fragments
                        .iter()
                        .any(|f| !matches!(f.kind, FragmentKind::Placeholder))
            })
            .and_then(|p| p.break_before.take())
            .filter(|_| !flow.forces(s.break_before))
            .unwrap_or(s.break_before);
        let broke_before = flow.forces(before);
        if broke_before {
            flow.pending_break = Some(before);
        }
        flow.apply_pending_break(self.page_rules);
        flow.margin.add(lpa(&s.margin_top, cb_width).unwrap_or(0.0));
        self.clear_floats(flow, &s);

        if flow.fragmentable && flow.placed {
            let avoid_inside = !matches!(s.break_inside, BreakInside::Auto);
            let avoid_after = next.is_some_and(|n| self.avoids_break_between(id, n));
            let mut needed = if avoid_inside {
                height
            } else {
                // The start of the first line: items split inside.
                pieces.first().map_or(height, |p| {
                    head + p.gap_before + self.piece_start(flow, p, s.line_height_px())
                })
            };
            if avoid_after
                && pieces.len() < 2
                && let Some(n) = next
            {
                needed = height + self.next_start(n, cb_width);
            }
            let page = flow.geometry.content_height();
            if needed + flow.margin.collapsed() > flow.remaining() && needed <= page {
                flow.page_break(self.page_rules);
            }
        }
        let clone = cloned_edges(&s, &h);
        // (Forced breaks in the content that overflows the container do not count.)
        let forced_inside = {
            let mut y = head;
            pieces.iter().any(|p| {
                y += p.gap_before;
                let inside = p.break_before.is_some() && y < height - 0.01;
                y += p.height;
                inside
            })
        };
        flow.push_open(Open {
            id,
            x,
            width,
            start: None,
            consumed: 0.0,
            continues_before: false,
            children: Vec::new(),
            resize: None,
            clone,
            breaks: 0,
            // A fixed height (`height` or `max-height`): content past it overflows, and
            // the container's fragments end there.
            // (A forced break inside makes a fragment that fills its fragmentainer.)
            cap: (clone.is_none()
                && !forced_inside
                && (!matches!(s.height, LengthPercentageAuto::Auto)
                    || !matches!(s.max_height, MaxSize::None)))
            .then(|| (height - head - h.border.bottom - h.padding.bottom).max(0.0)),
            top_edge: 0.0,
            released: false,
            clone_cap: None,
        });
        flow.resolve_margin();
        flow.y += head;
        flow.placed = true;
        let column = matches!(
            s.flex_direction,
            FlexDirection::Column | FlexDirection::ColumnReverse
        );
        let (pieces, bottom) = if b_kind == BoxKind::Flex && column && flow.fragmentable {
            self.break_flex_lines(flow, pieces, head, bottom, broke_before, h.content)
        } else {
            (pieces, bottom)
        };
        // (Free space at the end of a container of fixed height is between the last
        // piece and the bottom edge: the edge does not go along with the piece.)
        let foot = if clone.is_some()
            || (!matches!(s.height, LengthPercentageAuto::Auto) && height - bottom > 0.01)
        {
            0.0
        } else {
            h.border.bottom + h.padding.bottom
        };
        // The rows of a grid of fixed height do not grow with content pushed down.
        let grow = b_kind != BoxKind::Grid || self.used_height(id, &s.height).is_none();
        // The break after the container avoided: its last piece stays with the start of
        // the next box.
        let keep_after = match next {
            Some(n) if flow.fragmentable && self.avoids_break_between(id, n) => {
                self.next_start(n, cb_width)
            }
            _ => 0.0,
        };
        // A flex container of fixed height that fits here as a whole: a break before
        // its first piece would be one before the container.
        let fits_whole = b_kind == BoxKind::Flex
            && !matches!(s.height, LengthPercentageAuto::Auto)
            && flow.limit.is_finite()
            && flow.y + height + h.border.bottom + h.padding.bottom <= flow.limit + 0.01;
        self.place_pieces(
            flow,
            pieces,
            &[],
            &[],
            super::pieces::Container {
                head,
                foot,
                grow,
                keep_after,
                side_by_side: b_kind == BoxKind::Flex && !column,
                fits_whole,
                lanes,
                header_lift: 0.0,
            },
        );

        // The rest of the container: free space at the end, padding and border.
        // A cloned bottom edge has its room kept on every page.
        let kept = clone.map_or(0.0, |c| c.1);
        let mut tail = (height - bottom - kept).max(0.0);
        // Space left below the items by their bottom margins, in a container of auto
        // height, is truncated at a break.
        if flow.fragmentable
            && b_kind == BoxKind::Flex
            && matches!(s.height, LengthPercentageAuto::Auto)
            && flow.y + tail > flow.limit + 0.01
        {
            let edge = (h.border.bottom + h.padding.bottom - kept).max(0.0);
            if flow.y + tail - edge > flow.limit + 0.01 {
                tail = (flow.limit - flow.y).max(0.0) + edge;
            }
        }
        while flow.fragmentable && tail > 0.0 && flow.y + tail > flow.limit + 0.01 {
            tail -= flow.remaining();
            flow.y = flow.limit;
            flow.page_break(self.page_rules);
        }
        flow.y += tail + kept;
        // Content pushed down by breaks makes the container taller, unless its height
        // is fixed (`height` or `max-height`): then the content overflows it.
        let fixed = !matches!(s.height, LengthPercentageAuto::Auto)
            || !matches!(s.max_height, MaxSize::None);
        if let Some(open) = flow.stack.last()
            && fixed
            && let Some(start) = open.start
        {
            let used = open.consumed + (flow.y - start);
            if used > height + 0.01 {
                flow.y = (flow.y - (used - height)).max(start);
            }
        }
        // Free space truncated at breaks does not make a container of fixed height
        // shorter: it keeps its height, across fragmentainers.
        if flow.fragmentable
            && !matches!(s.height, LengthPercentageAuto::Auto)
            && let Some(open) = flow.stack.last()
            && let Some(start) = open.start
        {
            let mut missing = height - (open.consumed + (flow.y - start));
            while missing > 0.01 && flow.y + missing > flow.limit + 0.01 {
                missing -= flow.remaining();
                flow.y = flow.limit;
                flow.page_break(self.page_rules);
            }
            if missing > 0.01 {
                flow.y += missing;
            }
        }

        let open = flow.pop_open();
        let start = open.start.unwrap_or(flow.y);
        // (The rest of the container takes room on this page: content after it is not
        // at the top.)
        if flow.y > start + 0.01 {
            flow.placed = true;
        }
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
            continues_after: false,
            repeated: false,
        });
        flow.margin
            .add(lpa(&s.margin_bottom, cb_width).unwrap_or(0.0));
        let after = after.filter(|_| !flow.forces(s.break_after));
        if let Some(b) = after {
            flow.pending_break = Some(b);
        } else {
            self.after_break(flow, &s);
        }
    }
}

/// The sizes of the tracks of a lane container's lane axis, `available` long; `auto`
/// and content-sized tracks are flexible (`1fr`) unless `content` gives their sizes.
fn lane_sizes(list: &TrackList, available: f32, gap: f32, content: Option<&[f32]>) -> Vec<f32> {
    let mut tracks: Vec<TrackSize> = Vec::new();
    for item in &list.items {
        match item {
            TrackListItem::Track(t) => tracks.push(*t),
            TrackListItem::Repeat {
                count, tracks: r, ..
            } => {
                let n = match count {
                    Repeat::Count(n) => usize::from(*n),
                    // As many as fit, for fixed sizes.
                    Repeat::AutoFill | Repeat::AutoFit => {
                        let one: f32 = r
                            .iter()
                            .map(|t| match t {
                                TrackSize::Breadth(TrackBreadth::Length(l))
                                | TrackSize::MinMax(TrackBreadth::Length(l), _) => {
                                    l.resolve(available)
                                }
                                _ => 0.0,
                            })
                            .sum::<f32>();
                        if one > 0.0 {
                            (((available + gap) / (one + gap * r.len() as f32)).floor() as usize)
                                .max(1)
                        } else {
                            1
                        }
                    }
                };
                for _ in 0..n.min(1000) {
                    tracks.extend(r.iter().cloned());
                }
            }
        }
    }
    if tracks.is_empty() {
        tracks.push(TrackSize::Breadth(TrackBreadth::Auto));
    }
    let n = tracks.len();
    let mut sizes = vec![0.0f32; n];
    let mut fr = vec![0.0f32; n];
    for (i, t) in tracks.iter().enumerate() {
        let breadth = match t {
            TrackSize::Breadth(b) | TrackSize::MinMax(_, b) => *b,
            TrackSize::FitContent(l) => TrackBreadth::Length(*l),
        };
        match breadth {
            TrackBreadth::Length(l) => sizes[i] = l.resolve(available),
            TrackBreadth::Fr(f) => fr[i] = f,
            _ => match content {
                Some(c) => sizes[i] = c.get(i).copied().unwrap_or(0.0),
                None => fr[i] = 1.0,
            },
        }
    }
    let total_fr: f32 = fr.iter().sum();
    if total_fr > 0.0 {
        let fixed: f32 = sizes.iter().sum::<f32>() + gap * (n - 1) as f32;
        let free = (available - fixed).max(0.0);
        for i in 0..n {
            if fr[i] > 0.0 {
                sizes[i] = free * fr[i] / total_fr.max(1.0);
            }
        }
    }
    sizes
}

/// The first lane and the number of lanes an item's placement (`start`, `end`) gives
/// among `n` lanes; `None` as the first lane for automatic placement.
fn lane_span(start: &GridLine, end: &GridLine, n: usize) -> (Option<usize>, usize) {
    let line = |k: i16| -> i64 {
        if k > 0 {
            i64::from(k)
        } else {
            n as i64 + 2 + i64::from(k)
        }
    };
    let span_of = |l: &GridLine| match l {
        GridLine::Span(m) | GridLine::NamedSpan(_, m) => Some(usize::from(*m).max(1)),
        _ => None,
    };
    let (first, span) = match (start, end) {
        (GridLine::Line(a), GridLine::Line(b)) => {
            let (a, b) = (line(*a), line(*b));
            let (a, b) = (a.min(b), a.max(b));
            (Some(a - 1), ((b - a).max(1)) as usize)
        }
        (GridLine::Line(a), e) => (Some(line(*a) - 1), span_of(e).unwrap_or(1)),
        (s, GridLine::Line(b)) => {
            let span = span_of(s).unwrap_or(1);
            (Some(line(*b) - 1 - span as i64), span)
        }
        (s, e) => (None, span_of(s).or(span_of(e)).unwrap_or(1)),
    };
    let span = span.clamp(1, n.max(1));
    let first = first.map(|f| (f.max(0) as usize).min(n.saturating_sub(span)));
    (first, span)
}

impl Engine<'_> {
    /// Lays out a lane container (`display: grid-lanes`, CSS Grid Layout 3): items go
    /// in order into the lanes (columns of `grid-template-columns`, or rows of
    /// `grid-template-rows` when only those are given) where they can start the
    /// earliest, stacked in each lane. Returns the item fragments, for the container's
    /// border box at (`x`, 0), and its border-box height.
    pub(super) fn lanes(
        &mut self,
        id: BoxId,
        x: f32,
        width: f32,
        breaks: Option<(f32, f32)>,
    ) -> (Vec<Fragment>, f32) {
        let s = self.tree.get(id).style.clone();
        let (b, p) = (border_widths(&s), paddings(&s, width));
        let content_x = x + b.left + p.left;
        let content_y = b.top + p.top;
        let content_w = (width - b.left - b.right - p.left - p.right).max(0.0);
        let rows = s.grid_lanes_direction.row.unwrap_or(
            s.grid_template_columns.items.is_empty() && !s.grid_template_rows.items.is_empty(),
        );
        let direction = s.grid_lanes_direction;
        // (Right to left, the inline axis runs from the right: the lanes of column
        // lanes, the stacking of row lanes.)
        let rtl = s.direction == crate::style::properties::Direction::Rtl;
        // The content height, when definite: `fill-reverse` stacks items up from its
        // end.
        let definite = self.used_height(id, &s.height).map(|v| match s.box_sizing {
            BoxSizing::ContentBox => v,
            BoxSizing::BorderBox => (v - b.top - b.bottom - p.top - p.bottom).max(0.0),
        });
        let column_gap = s.column_gap.map_or(0.0, |g| g.resolve(content_w));
        let row_gap = s.row_gap.resolve(0.0);
        let tolerance = s.fit_tolerance.unwrap_or(0.0);
        // `grid-lanes-pack: dense`: items go to the highest place they fit, in gaps
        // left above the end of their lanes too.
        let dense = s.grid_lanes_dense;
        let mut items: Vec<BoxId> = self.tree.get(id).children.clone();
        items.retain(|&c| !self.is_absolute(c));
        items.sort_by_key(|&c| self.tree.get(c).style.order);
        let mut out: Vec<Fragment> = Vec::new();
        let mut extent = 0.0f32;
        if !rows {
            let lanes = lane_sizes(&s.grid_template_columns, content_w, column_gap, None);
            let n = lanes.len();
            let starts: Vec<f32> = lanes
                .iter()
                .scan(0.0, |at, w| {
                    let x = *at;
                    *at += w + column_gap;
                    Some(x)
                })
                .collect();
            let mut running = vec![0.0f32; n];
            // What each lane holds: the items' extents, with the gap after them.
            let mut occupied: Vec<Vec<(f32, f32)>> = vec![Vec::new(); n];
            // Every item: its index in `out`, lanes, top, bottom (with margins) and
            // its alignment in the stacking axis (`None` for a `stretch` it does not
            // take, its height being fixed).
            let mut placed: Vec<(usize, usize, usize, f32, f32, Option<ItemAlign>)> = Vec::new();
            // The fragmentainer break after `y` (from the content box's top).
            let break_after = |y: f32| -> Option<f32> {
                let (first, step) = breaks?;
                if step <= 0.0 {
                    return None;
                }
                let first = first - content_y;
                let k = ((y - first) / step).floor().max(-1.0) + 1.0;
                Some(first + k * step)
            };
            // The last item placed in each lane: its index in `out`, top (with its top
            // margin), bottom (with its bottom margin), id and lanes.
            type Placed = (usize, f32, f32, BoxId, usize, usize);
            let mut last: Vec<Option<Placed>> = vec![None; n];
            for c in items {
                let cs = self.tree.get(c).style.clone();
                let (first, span) = lane_span(&cs.grid_column_start, &cs.grid_column_end, n);
                // (Measured first: dense packing looks for a gap as tall as the item.)
                let lane_w_of = |f: usize| starts[f + span - 1] + lanes[f + span - 1] - starts[f];
                let dense_own = if dense {
                    let w = lane_w_of(first.unwrap_or(0));
                    let h = self.horizontal(c, w, false);
                    let f = self.layout_cell(c, h.border_box());
                    lpa(&cs.margin_top, w).unwrap_or(0.0)
                        + f.rect.height
                        + lpa(&cs.margin_bottom, w).unwrap_or(0.0)
                } else {
                    0.0
                };
                let top_of = |f: usize| {
                    let end = running[f..f + span].iter().copied().fold(0.0, f32::max);
                    if !dense {
                        return end;
                    }
                    // The highest top, at 0 or below an item in these lanes, that
                    // meets no item in them.
                    let held = || occupied[f..f + span].iter().flatten();
                    std::iter::once(0.0)
                        .chain(held().map(|&(_, b)| b))
                        .filter(|&y| {
                            held().all(|&(t, b)| y + dense_own <= t + 0.01 || y >= b - 0.01)
                        })
                        .fold(end, f32::min)
                };
                let first = first.unwrap_or_else(|| {
                    let best = (0..=n - span).map(top_of).fold(f32::INFINITY, f32::min);
                    (0..=n - span)
                        .find(|&f| top_of(f) <= best + tolerance)
                        .unwrap_or(0)
                });
                let lane_w = starts[first + span - 1] + lanes[first + span - 1] - starts[first];
                let h = self.horizontal(c, lane_w, false);
                let mut f = self.layout_cell(c, h.border_box());
                let margin_top = lpa(&cs.margin_top, lane_w).unwrap_or(0.0);
                let margin_bottom = lpa(&cs.margin_bottom, lane_w).unwrap_or(0.0);
                let mut top = top_of(first);
                // An item that avoids breaks inside and meets a break, but fits in a
                // fragmentainer, moves past it; when the break before it is avoided too,
                // the item before it in its lane moves along (an earlier break).
                let own = margin_top + f.rect.height + margin_bottom;
                if !matches!(cs.break_inside, BreakInside::Auto)
                    && let Some((_, step)) = breaks
                    && own <= step + 0.01
                    && let Some(b) = break_after(top + 0.01)
                    && top + own > b + 0.01
                {
                    // (The same item last in every lane of this one.)
                    let prev = last[first].filter(|p| {
                        last[first..first + span]
                            .iter()
                            .all(|q| q.is_some_and(|q| q.0 == p.0))
                    });
                    let early = prev.filter(|&(_, ptop, _, pid, _, _)| {
                        ptop < b - 0.01
                            && break_after(ptop + 0.01).is_some_and(|pb| (pb - b).abs() < 0.01)
                            && self.avoids_break_between(pid, c)
                    });
                    match early {
                        Some((i, ptop, pbottom, _, pfirst, pspan))
                            if pbottom - ptop + own <= step + 0.01 =>
                        {
                            let delta = b - ptop;
                            out[i].translate(0.0, delta);
                            for r in &mut running[pfirst..pfirst + pspan] {
                                *r = pbottom + delta + row_gap;
                            }
                            for l in last[pfirst..pfirst + pspan].iter_mut().flatten() {
                                l.1 += delta;
                                l.2 += delta;
                            }
                            top = running[first..first + span]
                                .iter()
                                .copied()
                                .fold(0.0, f32::max);
                        }
                        _ => top = b,
                    }
                }
                f.translate(
                    content_x + starts[first] + h.margin_left - f.rect.x,
                    content_y + top + margin_top - f.rect.y,
                );
                let bottom = top + margin_top + f.rect.height + margin_bottom;
                for l in first..first + span {
                    occupied[l].push((top, bottom + row_gap));
                    if !dense || bottom + row_gap >= running[l] - 0.01 {
                        running[l] = bottom + row_gap;
                        last[l] = Some((out.len(), top, bottom, c, first, span));
                    }
                }
                extent = extent.max(bottom);
                let align = match cs.align_self {
                    ItemAlign::Normal => s.align_items,
                    a => a,
                };
                let align = (align != ItemAlign::Stretch
                    || matches!(cs.height, LengthPercentageAuto::Auto))
                .then_some(align);
                placed.push((out.len(), first, span, top, bottom, align));
                out.push(f);
            }
            // Alignment in the stacking axis, in the space up to the next item below it
            // in its lanes: `stretch` grows an item of auto height into it, `end` and
            // `center` move the item down.
            for &(i, first, span, _, bottom, align) in &placed {
                if !matches!(
                    align,
                    Some(ItemAlign::Stretch | ItemAlign::End | ItemAlign::Center)
                ) {
                    continue;
                }
                let below = placed
                    .iter()
                    .filter(|p| p.0 != i && p.1 < first + span && first < p.1 + p.2)
                    .map(|p| p.3)
                    .filter(|&t| t >= bottom - 0.01)
                    .fold(f32::INFINITY, f32::min);
                if below.is_finite() {
                    let space = (below - row_gap - bottom).max(0.0);
                    match align {
                        Some(ItemAlign::Stretch) => {
                            out[i].rect.height += space;
                            extent = extent.max(bottom + space);
                        }
                        Some(ItemAlign::End) => out[i].translate(0.0, space),
                        _ => out[i].translate(0.0, space / 2.0),
                    }
                }
            }
            // `fill-reverse` and `track-reverse` (`grid-lanes-direction`): the stacking
            // and the lanes run from the end, mirrored.
            let end = definite.map_or(extent, |d| d.max(extent));
            let total =
                starts.last().copied().unwrap_or(0.0) + lanes.last().copied().unwrap_or(0.0);
            for &(i, first, span, _, _, _) in &placed {
                let f = &mut out[i];
                let dy = if direction.fill_reverse {
                    let y = f.rect.y - content_y;
                    end - 2.0 * y - f.rect.height
                } else {
                    0.0
                };
                let dx = if direction.track_reverse != rtl {
                    let start = starts[first];
                    let stop = starts[first + span - 1] + lanes[first + span - 1];
                    (total - stop) - start
                } else {
                    0.0
                };
                f.translate(dx, dy);
            }
        } else {
            // Row lanes: lay the items out first, at their shrink-to-fit widths, to
            // size `auto` lanes by their content.
            let probe = lane_sizes(&s.grid_template_rows, 0.0, row_gap, None);
            let n = probe.len();
            let mut laid = Vec::new();
            let mut natural = vec![0.0f32; n];
            for &c in &items {
                let cs = self.tree.get(c).style.clone();
                let (first, span) = lane_span(&cs.grid_row_start, &cs.grid_row_end, n);
                // `stretch` in the stacking axis: placed at its shrink-to-fit width, the
                // item then grows to the next item after it in its lanes (or the end of
                // the container).
                let justify = match cs.justify_self {
                    ItemAlign::Normal => s.justify_items,
                    j => j,
                };
                let stretch = (justify != ItemAlign::Stretch
                    || matches!(cs.width, LengthPercentageAuto::Auto))
                .then_some(justify);
                let h = self.horizontal(c, content_w, true);
                let f = self.layout_cell(c, h.border_box());
                let margins = lpa(&cs.margin_top, content_w).unwrap_or(0.0)
                    + lpa(&cs.margin_bottom, content_w).unwrap_or(0.0);
                if span == 1
                    && let Some(l) = first
                {
                    natural[l] = natural[l].max(f.rect.height + margins);
                }
                laid.push((c, first, span, h, f, stretch));
            }
            // Automatically placed items size the lanes they could go in alike.
            let auto_max = laid
                .iter()
                .filter(|l| l.1.is_none() && l.2 == 1)
                .map(|l| l.4.rect.height)
                .fold(0.0, f32::max);
            for v in &mut natural {
                *v = v.max(auto_max);
            }
            let used = self.used_height(id, &s.height).unwrap_or(0.0);
            let lanes = lane_sizes(&s.grid_template_rows, used, row_gap, Some(&natural));
            let starts: Vec<f32> = lanes
                .iter()
                .scan(0.0, |at, h| {
                    let y = *at;
                    *at += h + row_gap;
                    Some(y)
                })
                .collect();
            let mut running = vec![0.0f32; n];
            // What each lane holds (with the gap after), for dense packing.
            let mut occupied: Vec<Vec<(f32, f32)>> = vec![Vec::new(); n];
            // Every item: its index in `out`, lanes, left and right ends (with
            // margins) and its alignment in the stacking axis.
            let mut placed: Vec<(usize, usize, usize, f32, f32, Option<ItemAlign>)> = Vec::new();
            for (c, first, span, h, mut f, stretch) in laid {
                let cs = self.tree.get(c).style.clone();
                let own = h.margin_left + f.rect.width + h.margin_right;
                let left_of = |l: usize| {
                    let end = running[l..l + span].iter().copied().fold(0.0, f32::max);
                    if !dense {
                        return end;
                    }
                    let held = || occupied[l..l + span].iter().flatten();
                    std::iter::once(0.0)
                        .chain(held().map(|&(_, b)| b))
                        .filter(|&x| held().all(|&(a, b)| x + own <= a + 0.01 || x >= b - 0.01))
                        .fold(end, f32::min)
                };
                let first = first.unwrap_or_else(|| {
                    let best = (0..=n - span).map(left_of).fold(f32::INFINITY, f32::min);
                    (0..=n - span)
                        .find(|&l| left_of(l) <= best + tolerance)
                        .unwrap_or(0)
                });
                let lane_h = starts[first + span - 1] + lanes[first + span - 1] - starts[first];
                let margin_top = lpa(&cs.margin_top, content_w).unwrap_or(0.0);
                let margin_bottom = lpa(&cs.margin_bottom, content_w).unwrap_or(0.0);
                if matches!(cs.height, LengthPercentageAuto::Auto) {
                    f.rect.height = (lane_h - margin_top - margin_bottom).max(f.rect.height);
                }
                let left = left_of(first);
                f.translate(
                    content_x + left + h.margin_left - f.rect.x,
                    content_y + starts[first] + margin_top - f.rect.y,
                );
                let right = left + own;
                placed.push((out.len(), first, span, left, right, stretch));
                for l in first..first + span {
                    occupied[l].push((left, right + column_gap));
                    if !dense || right + column_gap >= running[l] - 0.01 {
                        running[l] = right + column_gap;
                    }
                }
                out.push(f);
            }
            for &(i, first, span, _, right, align) in &placed {
                if !matches!(
                    align,
                    Some(ItemAlign::Stretch | ItemAlign::End | ItemAlign::Center)
                ) {
                    continue;
                }
                let next = placed
                    .iter()
                    .filter(|p| p.0 != i && p.1 < first + span && first < p.1 + p.2)
                    .map(|p| p.3)
                    .filter(|&l| l >= right - 0.01)
                    .fold(f32::INFINITY, f32::min);
                let end = if next.is_finite() {
                    next - column_gap
                } else {
                    content_w
                };
                let space = (end - right).max(0.0);
                match align {
                    Some(ItemAlign::Stretch) => out[i].rect.width += space,
                    Some(ItemAlign::End) => out[i].translate(space, 0.0),
                    _ => out[i].translate(space / 2.0, 0.0),
                }
            }
            extent = starts.last().copied().unwrap_or(0.0) + lanes.last().copied().unwrap_or(0.0);
            // `fill-reverse` and `track-reverse`, mirrored as in column lanes.
            for &(i, first, span, _, _, _) in &placed {
                let f = &mut out[i];
                let dx = if direction.fill_reverse != rtl {
                    let x = f.rect.x - content_x;
                    content_w - 2.0 * x - f.rect.width
                } else {
                    0.0
                };
                let dy = if direction.track_reverse {
                    let start = starts[first];
                    let stop = starts[first + span - 1] + lanes[first + span - 1];
                    (extent - stop) - start
                } else {
                    0.0
                };
                f.translate(dx, dy);
            }
        }
        // Absolutely positioned children: placeholders at the content box's corner.
        for &c in &self.tree.get(id).children.clone() {
            if self.is_absolute(c) {
                out.push(Fragment {
                    id: c,
                    rect: Rect {
                        x: content_x,
                        y: content_y,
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
        }
        (out, extent + b.top + p.top + b.bottom + p.bottom)
    }
}
