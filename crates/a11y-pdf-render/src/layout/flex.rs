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
use crate::style::properties::{BoxSizing, ContentAlign, FlexDirection, FlexWrap, ItemAlign};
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
        t.flex_basis = self.dim(&s.flex_basis);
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
        let height = match known.height {
            Some(h) => h,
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
        self.compute_child_layout(NodeId::from(0usize), inputs)
    }

    /// The fragment of a node with its border box at (x, y).
    fn fragment(&mut self, index: usize, x: f32, y: f32) -> Fragment {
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
        for &c in &b.children {
            if self.engine.is_absolute(c) {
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
        taffy::compute_cached_layout(self, node, inputs, |tree, node, inputs| {
            let index = usize::from(node);
            match tree.nodes[index].kind {
                Kind::Flex => taffy::compute_flexbox_layout(tree, node, inputs),
                Kind::Grid => taffy::compute_grid_layout(tree, node, inputs),
                Kind::Leaf => tree.leaf(index, inputs),
            }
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
        }
    }
}

/// Groups items into pieces: items whose vertical extents overlap share a piece.
/// `head` is the container's top border and padding.
fn pieces(mut items: Vec<Fragment>, head: f32) -> (Vec<Piece>, f32) {
    items.sort_by(|a, b| a.rect.y.total_cmp(&b.rect.y));
    let mut out: Vec<(f32, f32, Vec<Fragment>)> = Vec::new();
    for f in items {
        let (top, bottom) = (f.rect.y, f.rect.y + f.rect.height);
        match out.last_mut() {
            Some((_, b, group)) if top < *b - 0.01 => {
                *b = b.max(bottom);
                group.push(f);
            }
            _ => out.push((top, bottom, vec![f])),
        }
    }
    let mut previous = head;
    let mut result = Vec::with_capacity(out.len());
    for (top, bottom, mut group) in out {
        for f in &mut group {
            f.translate(0.0, -top);
        }
        result.push(Piece {
            gap_before: (top - previous).max(0.0),
            height: bottom - top,
            fragments: group,
            break_before: None,
            avoid_before: false,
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
        });
        previous = previous.max(rows[b].1);
    }
    (result, previous)
}

impl Engine<'_> {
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
            tree: self.tree,
            page,
            full: page,
            strict: true,
            slice_tall: flow.columns.is_none(),
            at_top: false,
        };
        // Flex lines: items whose horizontal extents overlap.
        let mut order: Vec<usize> = (0..items.len()).collect();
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
        for (_, _, mut line) in lines {
            line.sort_by(|&a, &b| items[a].rect.y.total_cmp(&items[b].rect.y));
            let mut shift = 0.0;
            for k in 0..line.len() {
                let i = line[k];
                items[i].translate(0.0, shift);
                let r = items[i].rect;
                let forced = k > 0
                    && (self.edge_break(flow, items[line[k - 1]].id, true).is_some()
                        || self.edge_break(flow, items[i].id, false).is_some());
                let end = boundary(r.y + 0.02);
                let delta = if forced {
                    if at_boundary(r.y) {
                        0.0
                    } else {
                        boundary(r.y) - r.y
                    }
                } else if splitter.whole(&items[i])
                    && end < r.y + r.height - 0.01
                    && !at_boundary(r.y)
                    && r.height <= page + 0.01
                {
                    end - r.y
                } else {
                    0.0
                };
                if delta > 0.0 {
                    items[i].translate(0.0, delta);
                    shift += delta;
                } else if k > 0 && at_boundary(r.y) && r.y > first - 0.01 {
                    // A break avoided between two items: the one before moves with it.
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
                        let d = r.y - pr.y;
                        items[p].translate(0.0, d);
                        items[i].translate(0.0, d);
                        shift += d;
                    }
                }
            }
        }
        pieces(items, head)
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

        let (items, height, rows) = {
            let used = self.used_height(id, &s.height).filter(
                |_| matches!(&s.height, LengthPercentageAuto::Value(l) if l.has_percentage()),
            );
            let mut tree = Tree::new(self);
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
            (tree.items(0, x, 0.0), out.size.height, rows)
        };

        // Forced breaks before and after items apply between the pieces (flex lines,
        // grid rows) they start and end; those of the first piece apply before the
        // container (CSS Flexbox 1, section 12).
        let (mut pieces, bottom) = match rows {
            Some(rows) if !rows.is_empty() => grid_pieces(items, &rows, head),
            _ => pieces(items, head),
        };
        let mut after = None;
        let mut previous: Vec<BoxId> = Vec::new();
        for piece in &mut pieces {
            piece.break_before = piece
                .fragments
                .iter()
                .find_map(|f| self.item_break(flow, f, false))
                .or(after);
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
        let before = pieces
            .first_mut()
            .and_then(|p| p.break_before.take())
            .filter(|_| !flow.forces(s.break_before))
            .unwrap_or(s.break_before);
        if flow.forces(before) {
            flow.pending_break = Some(before);
        }
        flow.apply_pending_break(self.page_rules);
        flow.margin.add(lpa(&s.margin_top, cb_width).unwrap_or(0.0));
        self.clear_floats(flow, &s);

        if flow.fragmentable && flow.placed {
            let avoid_inside = !matches!(s.break_inside, BreakInside::Auto);
            let avoid_after =
                matches!(s.break_after, BreakBetween::Avoid | BreakBetween::AvoidPage);
            let mut needed = if avoid_inside {
                height
            } else {
                // The start of the first line: items split inside.
                pieces.first().map_or(height, |p| {
                    head + p.gap_before + self.piece_start(flow, p, s.line_height_px())
                })
            };
            if avoid_after && let Some(n) = next {
                needed = height + self.tree.get(n).style.line_height_px();
            }
            let page = flow.geometry.content_height();
            if needed + flow.margin.collapsed() > flow.remaining() && needed <= page {
                flow.page_break(self.page_rules);
            }
        }
        let clone = cloned_edges(&s, &h);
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
            cap: None,
            top_edge: 0.0,
        });
        flow.resolve_margin();
        flow.y += head;
        flow.placed = true;
        let column = matches!(
            s.flex_direction,
            FlexDirection::Column | FlexDirection::ColumnReverse
        );
        let (pieces, bottom) = if b_kind == BoxKind::Flex && column && flow.fragmentable {
            self.break_flex_lines(flow, pieces, head, bottom)
        } else {
            (pieces, bottom)
        };
        let foot = if clone.is_some() {
            0.0
        } else {
            h.border.bottom + h.padding.bottom
        };
        // The rows of a grid of fixed height do not grow with content pushed down.
        let grow = b_kind != BoxKind::Grid || self.used_height(id, &s.height).is_none();
        self.place_pieces(
            flow,
            pieces,
            &[],
            &[],
            super::pieces::Container { head, foot, grow },
        );

        // The rest of the container: free space at the end, padding and border.
        // A cloned bottom edge has its room kept on every page.
        let kept = clone.map_or(0.0, |c| c.1);
        let mut tail = (height - bottom - kept).max(0.0);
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

        let open = flow.pop_open();
        let start = open.start.unwrap_or(flow.y);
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
