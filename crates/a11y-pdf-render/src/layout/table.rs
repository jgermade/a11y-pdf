//! Table layout (CSS 2.1 section 17, CSS Tables 3 for the details it leaves open): the
//! grid of slots, column widths (automatic and fixed layout), row heights with vertical
//! alignment, separated and collapsed borders, captions, and pagination between rows
//! with headers and footers repeated on every page the table spans.
//!
//! Simplifications: in the collapsing border model every grid line takes the widest
//! border that meets it and cells overlap on their shared lines; row-group and column
//! backgrounds are not painted; a row taller than a page is split between lines.

use std::collections::HashMap;

use super::pieces::{Piece, bottom_of};
use super::{
    BreakInside, Edges, Engine, Flow, Fragment, FragmentKind, Open, Rect, border_widths,
    definite_height, lpa, max_size, paddings,
};
use crate::boxes::{BoxId, BoxKind, BoxTree};
use crate::style::ComputedStyle;
use crate::style::properties::{
    BorderCollapse, BoxDecorationBreak, BoxSizing, BreakBetween, CaptionSide, Display, TableLayout,
    VerticalAlign,
};
use crate::style::values::LengthPercentageAuto;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Header,
    Body,
    Footer,
}

#[derive(Debug, Clone, Copy)]
struct Cell {
    id: BoxId,
    row: usize,
    col: usize,
    rows: usize,
    cols: usize,
}

/// The table grid: rows in display order (header, bodies, footer) and their cells.
#[derive(Debug, Default)]
struct Grid {
    rows: Vec<BoxId>,
    sections: Vec<Section>,
    cells: Vec<Cell>,
    columns: usize,
    /// Column boxes: (first column, span, box).
    column_boxes: Vec<(usize, usize, BoxId)>,
    captions_top: Vec<BoxId>,
    captions_bottom: Vec<BoxId>,
}

/// Column constraints.
#[derive(Debug, Clone, Copy, Default)]
struct Column {
    min: f32,
    max: f32,
    fixed: Option<f32>,
    percent: Option<f32>,
}

fn span_attr(engine: &Engine, id: BoxId, name: &str) -> Option<usize> {
    let b = engine.tree.get(id);
    let e = b.node.and_then(|n| engine.doc.document.element(n))?;
    let v = e.attr(name)?.trim().parse::<usize>().ok()?;
    Some(v.min(1000))
}

fn fraction(v: &LengthPercentageAuto) -> Option<f32> {
    match v {
        LengthPercentageAuto::Value(l) if l.has_percentage() => Some(l.fraction),
        _ => None,
    }
}

fn fixed_px(v: &LengthPercentageAuto) -> Option<f32> {
    match v {
        LengthPercentageAuto::Value(l) if !l.has_percentage() => Some(l.px),
        _ => None,
    }
}

/// How a cell's content is aligned in its row: `top`, `middle`, `bottom` or `baseline`
/// (every other value of `vertical-align`).
pub(super) fn cell_align(tree: &BoxTree, cell: BoxId) -> &'static str {
    match tree.get(cell).style.vertical_align {
        VerticalAlign::Keyword(k @ ("top" | "middle" | "bottom")) => k,
        _ => "baseline",
    }
}

impl Engine<'_> {
    fn table_grid(&self, table: BoxId) -> Grid {
        let mut grid = Grid::default();
        let tree = self.tree;
        let mut header: Option<BoxId> = None;
        let mut footer: Option<BoxId> = None;
        // Row groups in source order; direct rows form implicit body groups.
        let mut groups: Vec<(Section, Vec<BoxId>)> = Vec::new();
        let mut column = 0;
        for &c in &tree.get(table).children {
            let b = tree.get(c);
            match b.kind {
                BoxKind::TableCaption => {
                    if b.style.caption_side == CaptionSide::Bottom {
                        grid.captions_bottom.push(c);
                    } else {
                        grid.captions_top.push(c);
                    }
                }
                BoxKind::TableColumnGroup => {
                    let cols: Vec<BoxId> = b
                        .children
                        .iter()
                        .copied()
                        .filter(|&k| tree.get(k).kind == BoxKind::TableColumn)
                        .collect();
                    if cols.is_empty() {
                        let span = span_attr(self, c, "span").unwrap_or(1).max(1);
                        grid.column_boxes.push((column, span, c));
                        column += span;
                    }
                    for k in cols {
                        let span = span_attr(self, k, "span").unwrap_or(1).max(1);
                        grid.column_boxes.push((column, span, k));
                        column += span;
                    }
                }
                BoxKind::TableColumn => {
                    let span = span_attr(self, c, "span").unwrap_or(1).max(1);
                    grid.column_boxes.push((column, span, c));
                    column += span;
                }
                BoxKind::TableRowGroup => {
                    let rows: Vec<BoxId> = b
                        .children
                        .iter()
                        .copied()
                        .filter(|&r| tree.get(r).kind == BoxKind::TableRow)
                        .collect();
                    match b.style.display {
                        Display::TableHeaderGroup if header.is_none() => {
                            header = Some(c);
                            groups.push((Section::Header, rows));
                        }
                        Display::TableFooterGroup if footer.is_none() => {
                            footer = Some(c);
                            groups.push((Section::Footer, rows));
                        }
                        _ => groups.push((Section::Body, rows)),
                    }
                }
                BoxKind::TableRow => match groups.last_mut() {
                    Some((Section::Body, rows))
                        if rows
                            .last()
                            .is_some_and(|&r| tree.get(r).parent == Some(table)) =>
                    {
                        rows.push(c)
                    }
                    _ => groups.push((Section::Body, vec![c])),
                },
                _ => {}
            }
        }
        // Display order: header first, footer last.
        let mut ordered: Vec<(Section, Vec<BoxId>)> = Vec::new();
        for section in [Section::Header, Section::Body, Section::Footer] {
            for (s, rows) in &groups {
                if *s == section {
                    ordered.push((*s, rows.clone()));
                }
            }
        }
        let mut occupied: Vec<Vec<bool>> = Vec::new();
        for (section, rows) in ordered {
            let start = grid.rows.len();
            let end = start + rows.len();
            for (i, &row) in rows.iter().enumerate() {
                let r = start + i;
                grid.rows.push(row);
                grid.sections.push(section);
                occupied.resize(end.max(occupied.len()), Vec::new());
                let mut col = 0;
                for &c in &tree.get(row).children {
                    if tree.get(c).kind != BoxKind::TableCell {
                        continue;
                    }
                    while occupied[r].get(col).copied().unwrap_or(false) {
                        col += 1;
                    }
                    let cols = span_attr(self, c, "colspan").unwrap_or(1).max(1);
                    let rows_span = match span_attr(self, c, "rowspan") {
                        Some(0) => end - r,
                        Some(n) => n.min(end - r).max(1),
                        None => 1,
                    };
                    for line in occupied.iter_mut().skip(r).take(rows_span) {
                        if line.len() < col + cols {
                            line.resize(col + cols, false);
                        }
                        for slot in line.iter_mut().skip(col).take(cols) {
                            *slot = true;
                        }
                    }
                    grid.cells.push(Cell {
                        id: c,
                        row: r,
                        col,
                        rows: rows_span,
                        cols,
                    });
                    col += cols;
                }
            }
        }
        grid.columns = occupied.iter().map(Vec::len).max().unwrap_or(0).max(column);
        grid
    }

    /// Min-content and max-content widths of a cell's border box. In the collapsing
    /// model the cell's own side borders are left out (the grid lines hold them).
    fn cell_widths(&mut self, cell: BoxId, collapse: bool) -> (f32, f32) {
        let (min, max) = self.intrinsic_outer(cell);
        if collapse {
            let b = border_widths(&self.tree.get(cell).style);
            let sides = b.left + b.right;
            ((min - sides).max(0.0), (max - sides).max(0.0))
        } else {
            (min, max)
        }
    }

    fn columns(&mut self, grid: &Grid, collapse: bool, spacing: f32) -> Vec<Column> {
        let mut cols = vec![Column::default(); grid.columns];
        for &(first, span, id) in &grid.column_boxes {
            let s = self.tree.get(id).style.clone();
            for c in cols.iter_mut().skip(first).take(span) {
                if let Some(w) = fixed_px(&s.width) {
                    c.fixed = Some(c.fixed.map_or(w, |f: f32| f.max(w)));
                }
                if let Some(p) = fraction(&s.width) {
                    c.percent = Some(c.percent.map_or(p, |f: f32| f.max(p)));
                }
            }
        }
        let mut cells = grid.cells.clone();
        cells.sort_by_key(|c| c.cols);
        for cell in cells {
            let (min, max) = self.cell_widths(cell.id, collapse);
            let s = self.tree.get(cell.id).style.clone();
            let range = cell.col..cell.col + cell.cols;
            if cell.cols == 1 {
                let c = &mut cols[cell.col];
                c.min = c.min.max(min);
                c.max = c.max.max(max);
                if fixed_px(&s.width).is_some() {
                    c.fixed = Some(c.fixed.map_or(max, |f| f.max(max)));
                }
                if let Some(p) = fraction(&s.width) {
                    c.percent = Some(c.percent.map_or(p, |f| f.max(p)));
                }
                continue;
            }
            let gaps = spacing * (cell.cols - 1) as f32;
            for (pick, value) in [(0, min - gaps), (1, max - gaps)] {
                let current: f32 = range
                    .clone()
                    .map(|i| if pick == 0 { cols[i].min } else { cols[i].max })
                    .sum();
                let excess = value - current;
                if excess <= 0.0 {
                    continue;
                }
                let weight: f32 = range.clone().map(|i| cols[i].max).sum();
                for i in range.clone() {
                    let share = if weight > 0.0 {
                        excess * cols[i].max / weight
                    } else {
                        excess / cell.cols as f32
                    };
                    if pick == 0 {
                        cols[i].min += share;
                        cols[i].max = cols[i].max.max(cols[i].min);
                    } else {
                        cols[i].max += share;
                    }
                }
            }
        }
        for c in &mut cols {
            c.max = c.max.max(c.min);
            if let Some(f) = c.fixed {
                c.min = c.min.max(f);
                c.max = c.min;
            }
        }
        cols
    }

    /// Distributes `target` (the width of the columns, without spacing) over the
    /// columns (CSS 2.1 section 17.5.2.2, as browsers do it).
    fn distribute(cols: &[Column], target: f32, table_width_given: bool) -> Vec<f32> {
        let mut cols = cols.to_vec();
        for c in &mut cols {
            if let Some(p) = c.percent {
                let w = (p * target).max(c.min);
                c.min = w;
                c.max = w;
            }
        }
        let sum_min: f32 = cols.iter().map(|c| c.min).sum();
        let sum_max: f32 = cols.iter().map(|c| c.max).sum();
        if target <= sum_min {
            return cols.iter().map(|c| c.min).collect();
        }
        if target <= sum_max || !table_width_given && target >= sum_max {
            let t = if sum_max > sum_min {
                ((target.min(sum_max) - sum_min) / (sum_max - sum_min)).clamp(0.0, 1.0)
            } else {
                1.0
            };
            return cols.iter().map(|c| c.min + (c.max - c.min) * t).collect();
        }
        // Wider than the max-content: the extra goes to automatic columns.
        let extra = target - sum_max;
        let auto: Vec<usize> = (0..cols.len())
            .filter(|&i| cols[i].fixed.is_none() && cols[i].percent.is_none())
            .collect();
        let receivers = if auto.is_empty() {
            (0..cols.len()).collect()
        } else {
            auto
        };
        let weight: f32 = receivers.iter().map(|&i| cols[i].max).sum();
        let mut widths: Vec<f32> = cols.iter().map(|c| c.max).collect();
        for &i in &receivers {
            widths[i] += if weight > 0.0 {
                extra * cols[i].max / weight
            } else {
                extra / receivers.len() as f32
            };
        }
        widths
    }

    /// Column widths for `table-layout: fixed`: from the column boxes and the cells of
    /// the first row; the other columns share what is left.
    fn fixed_widths(&self, grid: &Grid, target: f32, spacing: f32) -> Vec<f32> {
        let mut widths: Vec<Option<f32>> = vec![None; grid.columns];
        for &(first, span, id) in &grid.column_boxes {
            let s = &self.tree.get(id).style;
            let w = lpa(&s.width, target);
            for slot in widths.iter_mut().skip(first).take(span) {
                if let Some(w) = w {
                    *slot = Some(w);
                }
            }
        }
        for cell in grid.cells.iter().filter(|c| c.row == 0) {
            let s = &self.tree.get(cell.id).style;
            if let Some(w) = lpa(&s.width, target) {
                let gaps = spacing * (cell.cols - 1) as f32;
                let each = ((w - gaps) / cell.cols as f32).max(0.0);
                for slot in widths.iter_mut().skip(cell.col).take(cell.cols) {
                    if slot.is_none() {
                        *slot = Some(each);
                    }
                }
            }
        }
        let used: f32 = widths.iter().flatten().sum();
        let free = widths.iter().filter(|w| w.is_none()).count();
        let each = if free > 0 {
            ((target - used) / free as f32).max(0.0)
        } else {
            0.0
        };
        widths.into_iter().map(|w| w.unwrap_or(each)).collect()
    }

    /// The table's content-box min-content and max-content widths.
    pub(super) fn table_intrinsic(&mut self, table: BoxId) -> (f32, f32) {
        let s = self.tree.get(table).style.clone();
        let collapse = s.border_collapse == BorderCollapse::Collapse;
        let grid = self.table_grid(table);
        let spacing = if collapse { 0.0 } else { s.border_spacing.0 };
        let cols = self.columns(&grid, collapse, spacing);
        let overhead = if collapse {
            self.collapsed_lines(&grid, &s).0.iter().sum::<f32>()
        } else if grid.columns > 0 {
            spacing * (grid.columns + 1) as f32
        } else {
            0.0
        };
        let min: f32 = cols.iter().map(|c| c.min).sum::<f32>() + overhead;
        let max: f32 = cols.iter().map(|c| c.max).sum::<f32>() + overhead;
        let mut caption: f32 = 0.0;
        for c in grid.captions_top.iter().chain(&grid.captions_bottom) {
            caption = caption.max(self.intrinsic_outer(*c).0);
        }
        (min.max(caption), max.max(caption))
    }

    /// Grid line widths in the collapsing border model: vertical lines (columns + 1)
    /// and horizontal lines (rows + 1).
    fn collapsed_lines(&self, grid: &Grid, table: &ComputedStyle) -> (Vec<f32>, Vec<f32>) {
        let mut v = vec![0.0f32; grid.columns + 1];
        let mut h = vec![0.0f32; grid.rows.len() + 1];
        let t = border_widths(table);
        if let Some(first) = v.first_mut() {
            *first = t.left;
        }
        if let Some(last) = v.last_mut() {
            *last = last.max(t.right);
        }
        if let Some(first) = h.first_mut() {
            *first = t.top;
        }
        if let Some(last) = h.last_mut() {
            *last = last.max(t.bottom);
        }
        for cell in &grid.cells {
            let b = border_widths(&self.tree.get(cell.id).style);
            v[cell.col] = v[cell.col].max(b.left);
            v[cell.col + cell.cols] = v[cell.col + cell.cols].max(b.right);
            h[cell.row] = h[cell.row].max(b.top);
            h[cell.row + cell.rows] = h[cell.row + cell.rows].max(b.bottom);
        }
        for row in &grid.rows {
            // Row borders count in the collapsing model too.
            let b = border_widths(&self.tree.get(*row).style);
            let i = grid.rows.iter().position(|r| r == row).unwrap_or(0);
            h[i] = h[i].max(b.top);
            h[i + 1] = h[i + 1].max(b.bottom);
        }
        (v, h)
    }

    /// Lays out a cell at a border-box width, unfragmented, with its top-left at 0.
    pub(super) fn layout_cell(&mut self, cell: BoxId, width: f32) -> Fragment {
        if self.box_layouts > 0 {
            return self.layout_cell_in(cell, width);
        }
        if let Some(f) = self.spent_cells.get(&cell) {
            return f.clone();
        }
        let f = self.layout_cell_in(cell, width);
        self.spent_cells.insert(cell, f.clone());
        f
    }

    fn layout_cell_in(&mut self, cell: BoxId, width: f32) -> Fragment {
        self.forced_width.insert(cell, width);
        let mut flow = Flow::unfragmented();
        self.layout_block(&mut flow, cell, 0.0, width, true, None);
        self.forced_width.remove(&cell);
        let regions = std::mem::take(&mut flow.regions);
        let fragments: Vec<Fragment> = flow
            .finish()
            .into_iter()
            .flat_map(|p| p.fragments)
            .collect();
        self.stash_regions(regions, &fragments);
        let mut f = fragments.into_iter().next().unwrap_or_else(|| Fragment {
            id: cell,
            rect: Rect::default(),
            kind: FragmentKind::Box,
            children: Vec::new(),
            continues_before: false,
            continues_after: false,
            repeated: false,
        });
        f.translate(-f.rect.x, -f.rect.y);
        f
    }

    /// Whether a break between rows `a` and `b` is avoided: by `break-after` on `a` or
    /// a cell of it, or `break-before` on `b`, a cell of it, or the row group it starts.
    fn rows_avoid_break(&self, a: BoxId, b: BoxId) -> bool {
        let avoid = |v: BreakBetween| matches!(v, BreakBetween::Avoid | BreakBetween::AvoidPage);
        let cells = |r: BoxId| self.tree.get(r).children.clone();
        let tree = self.tree;
        let after = std::iter::once(a)
            .chain(cells(a))
            .any(|c| avoid(tree.get(c).style.break_after));
        let group_start = tree
            .get(b)
            .parent
            .filter(|&g| tree.get(g).children.first() == Some(&b) && tree.get(a).parent != Some(g));
        let before = std::iter::once(b)
            .chain(cells(b))
            .chain(group_start)
            .any(|c| avoid(tree.get(c).style.break_before));
        after || before
    }

    /// A forced break between rows `a` and `b` (CSS Fragmentation 3, section 3.1): by
    /// `break-after` on `a`, its row group when `a` ends it, a cell of `a` or the last
    /// box in a cell, or `break-before` on `b`, its group when it starts it, a cell of
    /// `b` or the first box in a cell.
    fn rows_forced_break(&self, flow: &Flow, a: BoxId, b: BoxId) -> Option<BreakBetween> {
        let tree = self.tree;
        let (ga, gb) = (tree.get(a).parent, tree.get(b).parent);
        let mut values = Vec::new();
        for (row, after) in [(a, true), (b, false)] {
            let group = tree.get(row).parent.filter(|&g| {
                tree.get(g).kind == BoxKind::TableRowGroup && ga != gb && {
                    let rows = &tree.get(g).children;
                    if after {
                        rows.last() == Some(&row)
                    } else {
                        rows.first() == Some(&row)
                    }
                }
            });
            for c in group.into_iter().chain(self.row_edge_chain(row, after)) {
                let s = &tree.get(c).style;
                values.push(if after { s.break_after } else { s.break_before });
            }
        }
        values.into_iter().find(|&v| flow.forces(v))
    }

    /// Row `row`, its cells and, in each, the chain of its first (or `last`) in-flow
    /// block-level boxes: the boxes whose breaks propagate to the row's edge.
    fn row_edge_chain(&self, row: BoxId, last: bool) -> Vec<BoxId> {
        let in_flow = |b: BoxId| -> Option<BoxId> {
            let mut c = self.tree.get(b).children.iter().copied().filter(|&c| {
                let k = self.tree.get(c);
                !k.is_out_of_flow() && !k.is_inline_level()
            });
            if last { c.next_back() } else { c.next() }
        };
        let mut out = vec![row];
        for &cell in &self.tree.get(row).children {
            let mut b = Some(cell);
            while let Some(c) = b {
                out.push(c);
                b = in_flow(c);
            }
        }
        out
    }

    /// The break before (or after) table `id`: its own, or a forced break of its first
    /// (last) row, of a cell of that row or of the first (last) box in a cell, which
    /// propagates to the table (CSS Fragmentation 3, section 3.1).
    fn table_break(&self, flow: &Flow, id: BoxId, after: bool) -> BreakBetween {
        let value = |b: BoxId| {
            let s = &self.tree.get(b).style;
            if after { s.break_after } else { s.break_before }
        };
        let own = value(id);
        if flow.forces(own) {
            return own;
        }
        let in_flow = |b: BoxId| {
            let mut c: Vec<BoxId> = self
                .tree
                .get(b)
                .children
                .iter()
                .copied()
                .filter(|&c| {
                    let k = self.tree.get(c);
                    !k.is_out_of_flow() && !k.is_inline_level()
                })
                .collect();
            if after {
                c.reverse();
            }
            c
        };
        let rows: Vec<BoxId> = in_flow(id)
            .into_iter()
            .flat_map(|c| match self.tree.get(c).kind {
                BoxKind::TableRowGroup => in_flow(c)
                    .into_iter()
                    .filter(|&r| self.tree.get(r).kind == BoxKind::TableRow)
                    .collect(),
                BoxKind::TableRow => vec![c],
                _ => Vec::new(),
            })
            .collect();
        let Some(&row) = rows.first() else {
            return own;
        };
        let mut candidates = vec![row];
        for cell in in_flow(row) {
            // The cell, then the chain of its first (last) boxes.
            let mut b = Some(cell);
            while let Some(c) = b {
                candidates.push(c);
                b = in_flow(c).first().copied();
            }
        }
        candidates
            .into_iter()
            .map(value)
            .find(|&v| flow.forces(v))
            .unwrap_or(own)
    }

    /// Lays out a table box (and its captions) into the flow.
    pub(super) fn layout_table(
        &mut self,
        flow: &mut Flow,
        id: BoxId,
        cb_x: f32,
        cb_width: f32,
        next: Option<BoxId>,
    ) {
        let s = self.tree.get(id).style.clone();
        let collapse = s.border_collapse == BorderCollapse::Collapse;
        let grid = self.table_grid(id);
        let (hs, vs) = if collapse {
            (0.0, 0.0)
        } else {
            s.border_spacing
        };
        let border = if collapse {
            Edges::default()
        } else {
            border_widths(&s)
        };
        let padding = if collapse {
            Edges::default()
        } else {
            paddings(&s, cb_width)
        };
        let (vlines, hlines) = if collapse {
            self.collapsed_lines(&grid, &s)
        } else {
            (Vec::new(), Vec::new())
        };
        let n = grid.columns;
        let overhead = if collapse {
            vlines.iter().sum::<f32>()
        } else if n > 0 {
            hs * (n + 1) as f32
        } else {
            0.0
        };
        let edges_x = border.left + border.right + padding.left + padding.right;

        // The table width.
        let margin_left = lpa(&s.margin_left, cb_width);
        let margin_right = lpa(&s.margin_right, cb_width);
        let to_content = |w: f32| match s.box_sizing {
            BoxSizing::ContentBox => w,
            BoxSizing::BorderBox => (w - edges_x).max(0.0),
        };
        let own = lpa(&s.width, cb_width).map(to_content);
        // The border-box width its container gave it (a flex or grid container, or its
        // table wrapper box, which is as wide as the table): the table fills it.
        let given = if self
            .tree
            .get(id)
            .parent
            .is_some_and(|p| self.tree.is_table_wrapper(p))
        {
            Some(cb_width)
        } else {
            self.forced_width.get(&id).copied()
        };
        let given = given.map(|w| (w - edges_x).max(0.0));
        let cols = self.columns(&grid, collapse, hs);
        let grid_min: f32 = cols.iter().map(|c| c.min).sum::<f32>() + overhead;
        let grid_max: f32 = cols.iter().map(|c| c.max).sum::<f32>() + overhead;
        let mut caption_min: f32 = 0.0;
        for c in grid.captions_top.iter().chain(&grid.captions_bottom) {
            caption_min = caption_min.max(self.intrinsic_outer(*c).0 - edges_x);
        }
        let available =
            cb_width - margin_left.unwrap_or(0.0) - margin_right.unwrap_or(0.0) - edges_x;
        let content_width = given.unwrap_or_else(|| {
            let min = lpa(&s.min_width, cb_width).map_or(0.0, to_content);
            let max = to_content(max_size(&s.max_width, cb_width));
            own.unwrap_or(available.min(grid_max)).min(max).max(min)
        });
        // (Wider than its content: the columns take the rest.)
        let fills = own.is_some() || content_width > grid_max;
        let content_width = content_width.max(grid_min).max(caption_min);
        let widths = if s.table_layout == TableLayout::Fixed && own.is_some() {
            self.fixed_widths(&grid, (content_width - overhead).max(0.0), hs)
        } else {
            Self::distribute(&cols, (content_width - overhead).max(0.0), fills)
        };
        let content_width = content_width.max(widths.iter().sum::<f32>() + overhead);
        let table_width = content_width + edges_x;
        let free = cb_width - table_width;
        let margin_left = match (margin_left, margin_right) {
            (None, None) => (free / 2.0).max(0.0),
            (None, Some(r)) => (free - r).max(0.0),
            (Some(l), _) => l,
        };
        let x = cb_x + margin_left;

        // Column positions (left edge of each column's cells' border boxes).
        let content_x = x + border.left + padding.left;
        let mut col_x = Vec::with_capacity(n + 1);
        let mut pos = content_x;
        for j in 0..=n {
            col_x.push(pos);
            if j < n {
                pos += if collapse {
                    vlines[j] + widths[j]
                } else {
                    hs + widths[j]
                };
            }
        }
        let cell_box = |cell: &Cell| -> (f32, f32) {
            let left = if collapse {
                col_x[cell.col]
            } else {
                col_x[cell.col] + hs
            };
            let right = if collapse {
                col_x[cell.col + cell.cols] + vlines[cell.col + cell.cols]
            } else {
                col_x[cell.col + cell.cols]
            };
            (left, (right - left).max(0.0))
        };

        // Lay out the cells and find the row heights.
        let rows = grid.rows.len();
        let mut laid: Vec<Fragment> = Vec::with_capacity(grid.cells.len());
        for cell in &grid.cells {
            let (cx, w) = cell_box(cell);
            let mut f = self.layout_cell(cell.id, w);
            f.translate(cx, 0.0);
            laid.push(f);
        }
        // The border-box heights the cells' content asks for: in a cell with a `height`,
        // which is a minimum, it can be less or more.
        let natural: Vec<f32> = grid
            .cells
            .iter()
            .zip(&laid)
            .map(|(cell, f)| {
                let s = &self.tree.get(cell.id).style;
                match self.cell_content.get(&cell.id) {
                    Some(content) if !matches!(s.height, LengthPercentageAuto::Auto) => {
                        let (b, p) = (border_widths(s), paddings(s, content_width));
                        content + b.top + b.bottom + p.top + p.bottom
                    }
                    _ => f.rect.height,
                }
            })
            .collect();
        // The vertical room a cell needs in its rows, with its content moved down by
        // `shift` to align its baseline.
        let need = |engine: &Self, i: usize, shift: f32| -> f32 {
            let id = grid.cells[i].id;
            // (Content with a percentage height overflows the cell.)
            let content = if engine.percent_children(id) {
                0.0
            } else {
                natural[i] + shift
            };
            let h = laid[i].rect.height.max(content);
            if collapse {
                let b = border_widths(&engine.tree.get(id).style);
                (h - b.top - b.bottom).max(0.0)
            } else {
                h
            }
        };
        let valign = |engine: &Self, cell: &Cell| cell_align(engine.tree, cell.id);
        let mut row_h: Vec<f32> = grid
            .rows
            .iter()
            .map(|&r| definite_height(&self.tree.get(r).style.height).unwrap_or(0.0))
            .collect();
        let mut row_baseline = vec![0.0f32; rows];
        let mut baselines = vec![None; grid.cells.len()];
        for (i, cell) in grid.cells.iter().enumerate() {
            if cell.rows == 1 && valign(self, cell) == "baseline" {
                let f = &laid[i];
                let inset = if collapse {
                    border_widths(&self.tree.get(cell.id).style).top
                } else {
                    0.0
                };
                let b = f
                    .first_baseline(self.tree)
                    .map(|b| b - inset)
                    .unwrap_or(need(self, i, 0.0));
                baselines[i] = Some(b);
                row_baseline[cell.row] = row_baseline[cell.row].max(b);
            }
        }
        for (i, cell) in grid.cells.iter().enumerate() {
            if cell.rows != 1 {
                continue;
            }
            let shift = baselines[i].map_or(0.0, |b| row_baseline[cell.row] - b);
            row_h[cell.row] = row_h[cell.row].max(need(self, i, shift));
        }
        let inner = |r: usize, span: usize, row_h: &[f32]| -> f32 {
            let rows_sum: f32 = row_h[r..r + span].iter().sum();
            let gaps = if collapse {
                hlines[r + 1..r + span].iter().sum::<f32>()
            } else {
                vs * (span - 1) as f32
            };
            rows_sum + gaps
        };
        for (i, cell) in grid.cells.iter().enumerate() {
            if cell.rows > 1 {
                let needed = need(self, i, 0.0);
                let have = inner(cell.row, cell.rows, &row_h);
                if needed > have {
                    row_h[cell.row + cell.rows - 1] += needed - have;
                }
            }
        }

        // A definite table height is a minimum: the rows grow to fill it.
        if let Some(height) = definite_height(&s.height)
            && rows > 0
        {
            let edges = border.top + border.bottom + padding.top + padding.bottom;
            let outer = match s.box_sizing {
                BoxSizing::ContentBox if !collapse => height + edges,
                _ => height,
            };
            let ends = if collapse {
                hlines.last().copied().unwrap_or(0.0)
            } else {
                vs * 2.0
            };
            let grid_h = inner(0, rows, &row_h) + ends + if collapse { hlines[0] } else { 0.0 };
            let extra = outer - edges - grid_h;
            if extra > 0.0 {
                let sum: f32 = row_h.iter().sum();
                for h in row_h.iter_mut() {
                    *h += if sum > 0.0 {
                        extra * *h / sum
                    } else {
                        extra / rows as f32
                    };
                }
            }
        }

        // Row tops, relative to the top of the grid (after the table's top edge).
        let mut row_top = Vec::with_capacity(rows + 1);
        let mut y = 0.0;
        for r in 0..=rows {
            row_top.push(y);
            if r < rows {
                y += if collapse {
                    hlines[r] + row_h[r]
                } else {
                    vs + row_h[r]
                };
            }
        }
        // Final cell rectangles, vertical alignment.
        for (i, cell) in grid.cells.iter().enumerate() {
            let (top, height) = if collapse {
                let top = row_top[cell.row];
                let bottom = row_top[cell.row + cell.rows] + hlines[cell.row + cell.rows];
                (top, bottom - top)
            } else {
                let top = row_top[cell.row] + vs;
                (top, inner(cell.row, cell.rows, &row_h))
            };
            let f = &mut laid[i];
            let natural = natural[i];
            let inset = if collapse {
                // The content keeps its place below the line, whatever the cell's own
                // top border.
                let own = border_widths(&self.tree.get(cell.id).style);
                hlines[cell.row] - own.top
            } else {
                0.0
            };
            let room = if collapse {
                let own = border_widths(&self.tree.get(cell.id).style);
                height
                    - natural
                    - (hlines[cell.row] - own.top)
                    - (hlines[cell.row + cell.rows] - own.bottom)
            } else {
                height - natural
            };
            let offset = match valign(self, cell) {
                "top" => 0.0,
                "middle" => room / 2.0,
                "bottom" => room,
                _ => baselines[i].map_or(0.0, |b| row_baseline[cell.row] - b),
            }
            .max(0.0)
                + inset;
            f.translate(0.0, top);
            for c in &mut f.children {
                c.translate(0.0, offset);
            }
            f.rect.height = height;
        }

        // The column groups, columns and row groups over each cell, for their
        // backgrounds: columns as wide as their cells and as tall as the rows, row
        // groups as wide as the rows and as tall as their own.
        let columns = col_x.len().saturating_sub(1);
        if columns > 0 && rows > 0 {
            let head = border.top + padding.top;
            let gap = if collapse { 0.0 } else { vs };
            let column = |col: usize| {
                cell_box(&Cell {
                    id,
                    row: 0,
                    col: col.min(columns - 1),
                    rows: 1,
                    cols: 1,
                })
            };
            // From the left of the first column's cells to the right of the last's.
            let span = |first: usize, n: usize| -> (f32, f32) {
                let (l, _) = column(first);
                let (r, w) = column(first + n.max(1) - 1);
                (l - x, r + w - l)
            };
            // From the top of the first row to the bottom of the last.
            let band = |first: usize, last: usize| -> (f32, f32) {
                let top = head + row_top[first] + gap;
                (top, head + row_top[last + 1] - top)
            };
            let rect = |(l, w): (f32, f32), (t, h): (f32, f32)| Rect {
                x: l,
                y: t,
                width: w.max(0.0),
                height: h.max(0.0),
            };
            // (Column groups: as wide as all their columns.)
            let mut groups: HashMap<BoxId, (usize, usize)> = HashMap::new();
            for &(first, n, c) in &grid.column_boxes {
                if let Some(g) = self.tree.get(c).parent
                    && self.tree.get(g).kind == BoxKind::TableColumnGroup
                {
                    let e = groups.entry(g).or_insert((first, first + n));
                    e.0 = e.0.min(first);
                    e.1 = e.1.max(first + n);
                }
            }
            // The rows of each row group.
            let mut sections: HashMap<BoxId, (usize, usize)> = HashMap::new();
            for (r, &row) in grid.rows.iter().enumerate() {
                if let Some(g) = self.tree.get(row).parent
                    && self.tree.get(g).kind == BoxKind::TableRowGroup
                {
                    let e = sections.entry(g).or_insert((r, r));
                    e.1 = e.1.max(r);
                }
            }
            let all_rows = band(0, rows - 1);
            for cell in &grid.cells {
                let mut parts = Vec::new();
                for &(first, n, c) in &grid.column_boxes {
                    if cell.col < first || cell.col >= first + n {
                        continue;
                    }
                    if let Some(g) = self.tree.get(c).parent
                        && let Some(&(a, b)) = groups.get(&g)
                    {
                        parts.push((g, rect(span(a, b - a), all_rows)));
                    }
                    parts.push((c, rect(span(first, n), all_rows)));
                }
                if let Some(&row) = grid.rows.get(cell.row)
                    && let Some(g) = self.tree.get(row).parent
                    && let Some(&(a, b)) = sections.get(&g)
                {
                    parts.push((g, rect(span(0, columns), band(a, b))));
                }
                if !parts.is_empty() {
                    self.cell_layers.insert(cell.id, parts);
                }
            }
        }

        // Pieces: rows joined by row-spanning cells, with their row fragments.
        let mut cells_by_row: Vec<Vec<Fragment>> = vec![Vec::new(); rows];
        let mut span_end = vec![0usize; rows];
        for (cell, f) in grid.cells.iter().zip(laid) {
            cells_by_row[cell.row].push(f);
            span_end[cell.row] = span_end[cell.row].max(cell.row + cell.rows - 1);
        }
        let row_left =
            col_x.first().copied().unwrap_or(content_x) + if collapse { 0.0 } else { hs };
        let row_right = if collapse {
            col_x.last().copied().unwrap_or(content_x) + vlines.last().copied().unwrap_or(0.0)
        } else {
            col_x.last().copied().unwrap_or(content_x)
        };
        let mut pieces: Vec<(Section, Piece)> = Vec::new();
        let mut r = 0;
        while r < rows {
            let mut end = r;
            let mut k = r;
            while k <= end {
                end = end.max(span_end[k]);
                k += 1;
            }
            // The border spacing above the rows of the body is a gap before them,
            // dropped at the top of a fragmentainer; a header's or footer's, which are
            // placed whole, stays in them.
            let gap = if collapse || grid.sections[r] != Section::Body {
                0.0
            } else {
                vs
            };
            let top = row_top[r] + gap;
            let mut fragments = Vec::new();
            for i in r..=end {
                let (rt, rh) = if collapse {
                    (row_top[i], hlines[i] + row_h[i])
                } else {
                    (row_top[i] + vs, row_h[i])
                };
                fragments.push(Fragment {
                    id: grid.rows[i],
                    rect: Rect {
                        x: row_left,
                        y: rt,
                        width: (row_right - row_left).max(0.0),
                        height: rh,
                    },
                    kind: FragmentKind::Box,
                    children: std::mem::take(&mut cells_by_row[i]),
                    continues_before: false,
                    continues_after: false,
                    repeated: false,
                });
            }
            for f in &mut fragments {
                f.translate(0.0, -top);
            }
            let height = row_top[end + 1] - top;
            // A break avoided after the row before or before this one, by the rows or
            // their cells.
            let avoid_before = r > 0 && self.rows_avoid_break(grid.rows[r - 1], grid.rows[r]);
            // A forced break between rows of the body.
            let break_before = (r > 0
                && grid.sections[r] == Section::Body
                && grid.sections[r - 1] == Section::Body)
                .then(|| self.rows_forced_break(flow, grid.rows[r - 1], grid.rows[r]))
                .flatten();
            pieces.push((
                grid.sections[r],
                Piece {
                    gap_before: gap,
                    height: height.max(bottom_of(&fragments)),
                    fragments,
                    break_before,
                    avoid_before,
                    keep_gap: false,
                    break_gap: None,
                },
            ));
            r = end + 1;
        }
        // Rows end with the last spacing (separate) or the last line (collapse).
        let tail_grid = if collapse {
            hlines.last().copied().unwrap_or(0.0)
        } else if rows > 0 {
            vs
        } else {
            0.0
        };
        let head = border.top + padding.top;
        let tail = tail_grid + padding.bottom + border.bottom;

        // Into the flow: breaks and margins before the table.
        let before = self.table_break(flow, id, false);
        if flow.forces(before) {
            flow.pending_break = Some(before);
        }
        flow.apply_pending_break(self.page_rules);
        flow.margin.add(lpa(&s.margin_top, cb_width).unwrap_or(0.0));

        let captions_top = grid.captions_top.clone();
        for (i, &c) in captions_top.iter().enumerate() {
            let next = captions_top.get(i + 1).copied();
            self.layout_block(flow, c, x, table_width, true, next);
        }

        let of = |section: Section| -> Vec<Piece> {
            pieces
                .iter()
                .filter(|(s, _)| *s == section)
                .map(|(_, p)| p.clone())
                .collect()
        };
        let header = of(Section::Header);
        let footer = of(Section::Footer);
        let header_h: f32 = header.iter().map(|p| p.height).sum();
        let footer_h: f32 = footer.iter().map(|p| p.height).sum();
        let body: Vec<Piece> = pieces
            .into_iter()
            .filter(|(s, _)| *s == Section::Body)
            .map(|(_, p)| p)
            .collect();

        // Keep the top edge, the header and the start of the first body rows (two
        // lines, as `orphans` asks by default) together.
        if flow.fragmentable && flow.placed {
            // A row group that avoids breaks inside keeps its first rows whole.
            let group_avoids = |p: &Piece| {
                p.fragments.first().is_some_and(|f| {
                    self.tree.get(f.id).parent.is_some_and(|g| {
                        !matches!(self.tree.get(g).style.break_inside, BreakInside::Auto)
                    })
                })
            };
            let first = body.first().map_or(0.0, |p| {
                if group_avoids(p) {
                    p.height
                } else {
                    self.piece_start(flow, p, s.line_height_px())
                }
            });
            let mut needed = head + header_h + first + footer_h;
            if body.len() <= 1 {
                needed += tail;
            }
            let avoid_inside = !matches!(s.break_inside, BreakInside::Auto);
            if avoid_inside {
                needed =
                    head + header_h + body.iter().map(|p| p.height).sum::<f32>() + footer_h + tail;
            }
            let page = flow.geometry.content_height();
            // A first row group that avoids breaks inside and does not fit here moves on
            // whole up to its first forced break, even if it does not fit in a page
            // either: the break before the table is better than one inside it.
            let group_of = |p: &Piece| {
                p.fragments
                    .first()
                    .and_then(|f| self.tree.get(f.id).parent)
                    .filter(|&g| self.tree.get(g).kind == BoxKind::TableRowGroup)
            };
            let group = body.first().filter(|p| group_avoids(p)).and_then(group_of);
            let group_run: f32 = body
                .iter()
                .enumerate()
                .take_while(|(i, p)| {
                    group.is_some() && group_of(p) == group && (*i == 0 || p.break_before.is_none())
                })
                .map(|(i, p)| {
                    if i == 0 {
                        p.height
                    } else {
                        p.gap_before + p.height
                    }
                })
                .sum();
            let group_needed = head + header_h + group_run + footer_h;
            if needed + flow.margin.collapsed() > flow.remaining() && needed <= page
                || group_needed + flow.margin.collapsed() > flow.remaining()
            {
                flow.page_break(self.page_rules);
            }
        }
        flow.push_open(Open {
            id,
            x,
            width: table_width,
            start: None,
            consumed: 0.0,
            continues_before: false,
            children: Vec::new(),
            resize: None,
            // A cloned table repeats its border and padding.
            clone: (s.box_decoration_break == BoxDecorationBreak::Clone)
                .then_some((head, padding.bottom + border.bottom)),
            breaks: 0,
            cap: None,
            top_edge: 0.0,
            released: false,
            clone_cap: None,
        });
        flow.resolve_margin();
        flow.y += head;
        flow.placed = true;

        // Continuation pages start below the cloned edge.
        let page_head = flow
            .stack
            .last()
            .and_then(|o| o.clone)
            .map_or(head, |c| c.0);
        self.place_pieces(
            flow,
            body,
            &header,
            &footer,
            super::pieces::Container {
                head: page_head.max(head),
                foot: 0.0,
                grow: true,
                keep_after: 0.0,
                side_by_side: false,
                fits_whole: false,
                lanes: false,
                header_lift: if collapse { 0.0 } else { vs },
            },
        );
        // A definite height with no rows to grow: the empty grid takes it, across
        // fragmentainers.
        if rows == 0
            && let Some(height) = definite_height(&s.height)
        {
            let edges = border.top + border.bottom + padding.top + padding.bottom;
            let mut extra = match s.box_sizing {
                BoxSizing::ContentBox if !collapse => height,
                _ => height - edges,
            }
            .max(0.0);
            while flow.fragmentable && extra > 0.0 && flow.y + extra > flow.limit + 0.01 {
                extra -= flow.remaining();
                flow.y = flow.limit;
                flow.page_break(self.page_rules);
            }
            flow.y += extra.max(0.0);
        }
        // The last border spacing is cut short at the end of the fragmentainer, as
        // spacing between rows is.
        let mut tail = tail;
        if flow.fragmentable && !collapse && flow.y <= flow.limit + 0.01 {
            tail -= (flow.y + tail_grid - flow.limit).clamp(0.0, tail_grid);
        }
        flow.y += tail;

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

        let captions_bottom = grid.captions_bottom.clone();
        for (i, &c) in captions_bottom.iter().enumerate() {
            let next = captions_bottom.get(i + 1).copied().or(next);
            self.layout_block(flow, c, x, table_width, true, next);
        }
        flow.margin
            .add(lpa(&s.margin_bottom, cb_width).unwrap_or(0.0));
        let after = self.table_break(flow, id, true);
        if flow.forces(after) {
            flow.pending_break = Some(after);
        }
    }
}
