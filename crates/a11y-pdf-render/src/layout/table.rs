//! Table layout (CSS 2.1 section 17, CSS Tables 3 for the details it leaves open): the
//! grid of slots, column widths (automatic and fixed layout), row heights with vertical
//! alignment, separated and collapsed borders, captions, and pagination between rows
//! with headers and footers repeated on every page the table spans.
//!
//! Simplifications: in the collapsing border model every grid line takes the widest
//! border that meets it and cells overlap on their shared lines; row-group and column
//! backgrounds are not painted; a row taller than a page is split between lines.

use super::{
    BreakBetween, BreakInside, Edges, Engine, Flow, Fragment, FragmentKind, Open, Rect,
    border_widths, definite_height, lpa, paddings,
};
use crate::boxes::{BoxId, BoxKind};
use crate::style::ComputedStyle;
use crate::style::properties::{
    BorderCollapse, BoxSizing, CaptionSide, Display, TableLayout, VerticalAlign,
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

/// Rows laid out together (rows joined by row-spanning cells), positioned from the
/// top of the piece.
#[derive(Debug, Clone)]
struct Piece {
    height: f32,
    fragments: Vec<Fragment>,
    section: Section,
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

/// The border box of a fragment list: its height from 0.
fn bottom_of(fragments: &[Fragment]) -> f32 {
    fragments
        .iter()
        .map(|f| f.rect.y + f.rect.height)
        .fold(0.0, f32::max)
}

impl Fragment {
    /// Baseline of the first line in the fragment, from the page top.
    fn first_baseline(&self) -> Option<f32> {
        if let FragmentKind::Line { line, .. } = &self.kind {
            return Some(self.rect.y + line.baseline);
        }
        self.children.iter().find_map(Fragment::first_baseline)
    }

    fn mark_repeated(mut self) -> Fragment {
        self.repeated = true;
        self
    }
}

/// Splits fragments (positioned from 0) at `cut`: what ends above the cut, and what
/// continues below it. Lines and other leaves that straddle the cut move down whole.
fn split(fragments: Vec<Fragment>, cut: f32) -> (Vec<Fragment>, Vec<Fragment>) {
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
    fn layout_cell(&mut self, cell: BoxId, width: f32) -> Fragment {
        self.forced_width.insert(cell, width);
        let mut flow = Flow::unfragmented();
        self.layout_block(&mut flow, cell, 0.0, width, true, None);
        self.forced_width.remove(&cell);
        let mut f = flow
            .finish()
            .into_iter()
            .flat_map(|p| p.fragments)
            .next()
            .unwrap_or_else(|| Fragment {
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
        let specified = lpa(&s.width, cb_width).map(|w| match s.box_sizing {
            BoxSizing::ContentBox => w,
            BoxSizing::BorderBox => (w - edges_x).max(0.0),
        });
        let cols = self.columns(&grid, collapse, hs);
        let grid_min: f32 = cols.iter().map(|c| c.min).sum::<f32>() + overhead;
        let grid_max: f32 = cols.iter().map(|c| c.max).sum::<f32>() + overhead;
        let mut caption_min: f32 = 0.0;
        for c in grid.captions_top.iter().chain(&grid.captions_bottom) {
            caption_min = caption_min.max(self.intrinsic_outer(*c).0 - edges_x);
        }
        let available =
            cb_width - margin_left.unwrap_or(0.0) - margin_right.unwrap_or(0.0) - edges_x;
        let content_width = match specified {
            Some(w) => w.max(grid_min),
            None => available.min(grid_max).max(grid_min),
        }
        .max(caption_min);
        let widths = if s.table_layout == TableLayout::Fixed && specified.is_some() {
            self.fixed_widths(&grid, (content_width - overhead).max(0.0), hs)
        } else {
            Self::distribute(
                &cols,
                (content_width - overhead).max(0.0),
                specified.is_some(),
            )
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
        // The vertical room a cell's content needs in its rows.
        let need = |engine: &Self, cell: &Cell, f: &Fragment| -> f32 {
            if collapse {
                let b = border_widths(&engine.tree.get(cell.id).style);
                (f.rect.height - b.top - b.bottom).max(0.0)
            } else {
                f.rect.height
            }
        };
        let valign =
            |engine: &Self, cell: &Cell| match engine.tree.get(cell.id).style.vertical_align {
                VerticalAlign::Keyword(k @ ("top" | "middle" | "bottom")) => k,
                _ => "baseline",
            };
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
                    .first_baseline()
                    .map(|b| b - inset)
                    .unwrap_or(need(self, cell, f));
                baselines[i] = Some(b);
                row_baseline[cell.row] = row_baseline[cell.row].max(b);
            }
        }
        for (i, cell) in grid.cells.iter().enumerate() {
            if cell.rows != 1 {
                continue;
            }
            let mut h = need(self, cell, &laid[i]);
            if let Some(b) = baselines[i] {
                h += row_baseline[cell.row] - b;
            }
            row_h[cell.row] = row_h[cell.row].max(h);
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
                let needed = need(self, cell, &laid[i]);
                let have = inner(cell.row, cell.rows, &row_h);
                if needed > have {
                    row_h[cell.row + cell.rows - 1] += needed - have;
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
            let natural = f.rect.height;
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
        let mut pieces: Vec<Piece> = Vec::new();
        let mut r = 0;
        while r < rows {
            let mut end = r;
            let mut k = r;
            while k <= end {
                end = end.max(span_end[k]);
                k += 1;
            }
            let top = row_top[r];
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
            pieces.push(Piece {
                height: height.max(bottom_of(&fragments)),
                fragments,
                section: grid.sections[r],
            });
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
        if matches!(
            s.break_before,
            BreakBetween::Page
                | BreakBetween::Left
                | BreakBetween::Right
                | BreakBetween::Recto
                | BreakBetween::Verso
        ) {
            flow.pending_break = Some(s.break_before);
        }
        flow.apply_pending_break(self.page_rules);
        flow.margin.add(lpa(&s.margin_top, cb_width).unwrap_or(0.0));

        let captions_top = grid.captions_top.clone();
        for (i, &c) in captions_top.iter().enumerate() {
            let next = captions_top.get(i + 1).copied();
            self.layout_block(flow, c, x, table_width, true, next);
        }

        let header: Vec<Piece> = pieces
            .iter()
            .filter(|p| p.section == Section::Header)
            .cloned()
            .collect();
        let footer: Vec<Piece> = pieces
            .iter()
            .filter(|p| p.section == Section::Footer)
            .cloned()
            .collect();
        let header_h: f32 = header.iter().map(|p| p.height).sum();
        let footer_h: f32 = footer.iter().map(|p| p.height).sum();
        let body: Vec<Piece> = pieces
            .into_iter()
            .filter(|p| p.section == Section::Body)
            .collect();

        // Keep the top edge, the header and the first body rows together.
        if flow.fragmentable && flow.placed {
            let first = body.first().map_or(0.0, |p| p.height);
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
            if needed + flow.margin.collapsed() > flow.remaining() && needed <= page {
                flow.page_break(self.page_rules);
            }
        }
        flow.stack.push(Open {
            id,
            x,
            width: table_width,
            start: None,
            consumed: 0.0,
            continues_before: false,
            children: Vec::new(),
        });
        flow.resolve_margin();
        flow.y += head;
        flow.placed = true;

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
        for p in &header {
            place(flow, p, false);
        }
        let mut body_on_page = false;
        for piece in body {
            let mut piece = piece;
            loop {
                let fits = flow.y + piece.height + footer_h <= flow.limit + 0.01;
                if !flow.fragmentable || fits {
                    place(flow, &piece, false);
                    body_on_page = true;
                    break;
                }
                let page = flow.geometry.content_height();
                let fits_page = head + header_h + piece.height + footer_h <= page;
                let fresh =
                    !body_on_page && flow.y <= flow.geometry.margin_top + head + header_h + 0.01;
                let next_page = |flow: &mut Flow| {
                    // Next page, with the footer and header repeated.
                    for p in &footer {
                        place(flow, p, true);
                    }
                    flow.page_break(self.page_rules);
                    for p in &header {
                        place(flow, p, true);
                    }
                };
                if fits_page && !fresh {
                    next_page(flow);
                    body_on_page = false;
                    continue;
                }
                // Taller than a page: split it, starting on this page when a line fits.
                let cut = (flow.limit - flow.y - footer_h).max(0.0);
                let (first, mut rest) = split(piece.fragments.clone(), cut);
                if !has_leaf(&first) {
                    if fresh {
                        // Not even a line fits on an empty page: place it whole.
                        place(flow, &piece, false);
                        body_on_page = true;
                        break;
                    }
                    next_page(flow);
                    body_on_page = false;
                    continue;
                }
                if !has_leaf(&rest) {
                    // Only the bottom padding and border do not fit: keep the row whole.
                    place(flow, &piece, false);
                    body_on_page = true;
                    break;
                }
                place(
                    flow,
                    &Piece {
                        height: cut,
                        fragments: first,
                        section: Section::Body,
                    },
                    false,
                );
                normalize_rest(&mut rest, cut);
                piece = Piece {
                    height: bottom_of(&rest),
                    fragments: rest,
                    section: Section::Body,
                };
                next_page(flow);
                body_on_page = false;
            }
        }
        for p in &footer {
            place(flow, p, false);
        }
        flow.y += tail;

        let open = flow.stack.pop().expect("open table");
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
        self.after_break(flow, &s);
    }
}
