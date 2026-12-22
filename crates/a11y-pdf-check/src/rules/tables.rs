//! Table geometry and header rules (ISO 14289-1, 7.2 and 7.5).
//!
//! Cells are placed on a grid row by row, skipping slots already taken by row spans from
//! rows above, the way HTML and PDF table models lay out cells.

use std::collections::{HashMap, HashSet};

use a11y_pdf_model::{ElemId, StructElem, StructKid, StructTree};

use super::{Context, Rule, Sink, rule};
use crate::report::Finding;

pub(super) fn rules() -> Vec<Rule> {
    vec![
        rule!("7.2", 15, "Table cells do not overlap.", overlap),
        rule!(
            "7.2",
            41,
            "Row spans do not extend past the last row of the table.",
            row_span_overflow
        ),
        rule!(
            "7.2",
            42,
            "No table row has more columns than the first row.",
            wide_rows
        ),
        rule!(
            "7.2",
            43,
            "No table row has fewer columns than the first row.",
            narrow_rows
        ),
        rule!(
            "7.5",
            1,
            "Data cells (TD) are associated with a header through Headers or a scoped TH.",
            header_association
        ),
        rule!(
            "7.5",
            2,
            "Headers of data cells (TD) refer to existing TH IDs.",
            unknown_headers
        ),
    ]
}

/// A cell placed on the grid.
pub(super) struct Cell {
    pub(super) id: ElemId,
    header: bool,
    pub(super) row: usize,
    col: usize,
    pub(super) rows: usize,
    cols: usize,
}

/// A table laid out on a grid.
pub(super) struct Layout {
    pub(super) cells: Vec<Cell>,
    rows: usize,
    /// Occupied slots per row.
    widths: Vec<usize>,
    /// Cells that land on a slot already taken.
    overlapping: Vec<ElemId>,
    /// Cells whose row span goes past the last row.
    overflowing: Vec<ElemId>,
}

fn std_type(e: &StructElem) -> &str {
    e.standard_type.as_deref().unwrap_or("")
}

fn kid_elems<'t>(tree: &'t StructTree, e: &'t StructElem) -> impl Iterator<Item = ElemId> + 't {
    let _ = tree;
    e.kids.iter().filter_map(|k| match k {
        StructKid::Elem(id) => Some(*id),
        _ => None,
    })
}

/// Rows of a table: TR kids, and TR kids of THead, TBody and TFoot, in order.
pub(super) fn rows(tree: &StructTree, table: &StructElem) -> Vec<ElemId> {
    let mut out = Vec::new();
    for id in kid_elems(tree, table) {
        let e = tree.elem(id);
        match std_type(e) {
            "TR" => out.push(id),
            "THead" | "TBody" | "TFoot" => {
                out.extend(kid_elems(tree, e).filter(|r| std_type(tree.elem(*r)) == "TR"));
            }
            _ => {}
        }
    }
    out
}

fn span(v: Option<i64>) -> usize {
    v.map_or(1, |n| n.clamp(1, 1000) as usize)
}

pub(super) fn layout(tree: &StructTree, table: &StructElem) -> Layout {
    let rows = rows(tree, table);
    let n = rows.len();
    let mut taken: HashSet<(usize, usize)> = HashSet::new();
    let mut l = Layout {
        cells: Vec::new(),
        rows: n,
        widths: vec![0; n],
        overlapping: Vec::new(),
        overflowing: Vec::new(),
    };
    for (r, row) in rows.iter().enumerate() {
        let mut col = 0;
        for id in kid_elems(tree, tree.elem(*row)) {
            let e = tree.elem(id);
            let header = match std_type(e) {
                "TH" => true,
                "TD" => false,
                _ => continue,
            };
            while taken.contains(&(r, col)) {
                col += 1;
            }
            let (rs, cs) = (span(e.table.row_span), span(e.table.col_span));
            let mut overlaps = false;
            for dr in 0..rs {
                for dc in 0..cs {
                    overlaps |= !taken.insert((r + dr, col + dc));
                }
            }
            if overlaps {
                l.overlapping.push(id);
            }
            if r + rs > n {
                l.overflowing.push(id);
            }
            l.cells.push(Cell {
                id,
                header,
                row: r,
                col,
                rows: rs,
                cols: cs,
            });
            col += cs;
        }
    }
    for &(r, _) in &taken {
        if r < n {
            l.widths[r] += 1;
        }
    }
    l
}

pub(super) fn tables<'a>(
    c: &'a Context<'_>,
) -> impl Iterator<Item = (ElemId, &'a StructElem, &'a StructTree)> {
    c.tree.iter().flat_map(|tree| {
        tree.elements
            .iter()
            .enumerate()
            .filter(|(_, e)| e.standard_type.as_deref() == Some("Table"))
            .map(move |(i, e)| (ElemId(i), e, tree))
    })
}

fn finding(tree: &StructTree, id: ElemId, message: String) -> Finding {
    Finding::new(message)
        .object(tree.elem(id).obj)
        .path(tree.path(id))
}

pub(super) fn overlap(c: &Context<'_>, s: &mut Sink) {
    for (_, table, tree) in tables(c) {
        let l = layout(tree, table);
        for cell in &l.cells {
            s.check(!l.overlapping.contains(&cell.id), || {
                finding(
                    tree,
                    cell.id,
                    format!(
                        "cell at row {}, column {} overlaps another cell",
                        cell.row + 1,
                        cell.col + 1
                    ),
                )
            });
        }
    }
}

fn row_span_overflow(c: &Context<'_>, s: &mut Sink) {
    for (id, table, tree) in tables(c) {
        let l = layout(tree, table);
        s.check(l.overflowing.is_empty(), || {
            let cell = l
                .cells
                .iter()
                .find(|x| l.overflowing.contains(&x.id))
                .expect("overflowing cell");
            finding(
                tree,
                id,
                format!(
                    "a cell in row {} spans {} rows, but the table has {} rows",
                    cell.row + 1,
                    cell.rows,
                    l.rows
                ),
            )
        });
    }
}

fn row_widths(c: &Context<'_>, s: &mut Sink, wider: bool) {
    for (id, table, tree) in tables(c) {
        let l = layout(tree, table);
        let Some(&first) = l.widths.first() else {
            continue;
        };
        let bad: Vec<usize> = l
            .widths
            .iter()
            .enumerate()
            .filter(|(_, w)| if wider { **w > first } else { **w < first })
            .map(|(r, _)| r + 1)
            .collect();
        s.check(bad.is_empty(), || {
            let what = if wider { "more" } else { "fewer" };
            finding(
                tree,
                id,
                format!("rows {bad:?} have {what} columns than the first row ({first})"),
            )
        });
    }
}

pub(super) fn wide_rows(c: &Context<'_>, s: &mut Sink) {
    row_widths(c, s, true);
}

pub(super) fn narrow_rows(c: &Context<'_>, s: &mut Sink) {
    row_widths(c, s, false);
}

/// For every data cell of tables that have header cells: (cell, has a header, unknown
/// Headers IDs).
fn associations(tree: &StructTree, table: &StructElem) -> Vec<(ElemId, bool, Vec<String>)> {
    let l = layout(tree, table);
    let headers: Vec<&Cell> = l.cells.iter().filter(|x| x.header).collect();
    if headers.is_empty() {
        return Vec::new();
    }
    let ids: HashMap<&[u8], ElemId> = headers
        .iter()
        .filter_map(|h| tree.elem(h.id).id.as_deref().map(|i| (i, h.id)))
        .collect();
    let scope = |h: &Cell| tree.elem(h.id).table.scope.clone().unwrap_or_default();
    l.cells
        .iter()
        .filter(|x| !x.header)
        .map(|d| {
            let refs = &tree.elem(d.id).table.headers;
            let unknown: Vec<String> = refs
                .iter()
                .filter(|r| !ids.contains_key(r.as_slice()))
                .map(|r| String::from_utf8_lossy(r).into_owned())
                .collect();
            let by_ids = !refs.is_empty() && unknown.is_empty();
            let by_scope = headers.iter().any(|h| {
                let sc = scope(h);
                let same_rows = h.row < d.row + d.rows && d.row < h.row + h.rows;
                let same_cols = h.col < d.col + d.cols && d.col < h.col + h.cols;
                ((sc == "Row" || sc == "Both") && same_rows)
                    || ((sc == "Column" || sc == "Both") && same_cols)
            });
            (d.id, by_ids || by_scope, unknown)
        })
        .collect()
}

pub(super) fn header_association(c: &Context<'_>, s: &mut Sink) {
    for (_, table, tree) in tables(c) {
        for (id, connected, unknown) in associations(tree, table) {
            if !unknown.is_empty() {
                continue; // reported by 7.5-2
            }
            // An empty data cell (typically the corner cell of a table with row and column
            // headers) has no content to associate with a header. PAC and the veraPDF
            // corpus (7.2-t15-pass-a) accept it. Empty marked content counts as empty.
            if !c.has_content(id) {
                continue;
            }
            s.check(connected, || {
                finding(
                    tree,
                    id,
                    "data cell has no header: no Headers and no TH with a matching Scope"
                        .to_string(),
                )
            });
        }
    }
}

pub(super) fn unknown_headers(c: &Context<'_>, s: &mut Sink) {
    for (_, table, tree) in tables(c) {
        for (id, connected, unknown) in associations(tree, table) {
            if tree.elem(id).table.headers.is_empty() {
                continue;
            }
            s.check(unknown.is_empty() || connected, || {
                finding(
                    tree,
                    id,
                    format!("Headers refers to unknown IDs {unknown:?}"),
                )
            });
        }
    }
}
