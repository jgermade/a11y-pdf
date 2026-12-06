//! Multi-column layout (CSS Multi-column Layout 1): the content of a multi-column
//! container flows through columns, which are fragmentainers like pages. The container's
//! children are laid out in a flow of their own whose pages are the columns; the columns
//! are then placed side by side, in rows that continue on the next pages when the content
//! does not fit on the current one.

use super::{BoxId, Engine, Flow, Fragment, FragmentKind, Page, PageGeometry, Rect};
use crate::style::ComputedStyle;
use crate::style::properties::{BorderStyle, BoxSizing, ColumnFill, Display};

/// The columns of a multi-column flow: their width, and the height of the columns of the
/// first row and of the rows after it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Columns {
    pub width: f32,
    pub count: usize,
    pub first: f32,
    pub rest: f32,
}

impl Columns {
    /// The page geometry of column `index`: the column box.
    pub fn geometry(&self, index: usize) -> PageGeometry {
        PageGeometry {
            width: self.width,
            height: if index < self.count {
                self.first
            } else {
                self.rest
            },
            margin_top: 0.0,
            margin_right: 0.0,
            margin_bottom: 0.0,
            margin_left: 0.0,
            ..PageGeometry::default()
        }
    }
}

/// A column box of a multi-column container, for placing absolutely positioned boxes
/// whose containing block is in the columns: they continue from one column to the next.
#[derive(Debug, Clone, Copy)]
pub(super) struct Region {
    pub container: BoxId,
    /// The page (or the column of an enclosing multi-column flow) of the column.
    pub page: usize,
    /// The column box, as tall as the column's fragmentainer.
    pub rect: Rect,
    /// The offset of the top of the column in the content of the container, laid out as
    /// one tall column.
    pub start: f32,
}

/// The content of a multi-column container laid out in columns.
struct ColumnFlow {
    pages: Vec<Page>,
    /// Breaks that violated `orphans` or `widows`.
    violations: u32,
    /// The column boxes of nested multi-column containers, by column.
    regions: Vec<Region>,
}

/// Whether a style makes a block container a multi-column container.
pub(super) fn is_multicol(s: &ComputedStyle) -> bool {
    (s.column_count.is_some() || s.column_width.is_some())
        && matches!(
            s.display,
            Display::Block | Display::FlowRoot | Display::ListItem | Display::InlineBlock
        )
}

/// The number and width of the columns (section 3.4): `available` is the container's
/// content width.
pub(super) fn column_box(
    count: Option<u32>,
    width: Option<f32>,
    gap: f32,
    available: f32,
) -> (usize, f32) {
    let fit = |w: f32| ((available + gap) / (w + gap)).floor().max(1.0) as usize;
    let n = match (count, width) {
        (Some(n), None) => n.max(1) as usize,
        (None, Some(w)) => fit(w),
        (Some(n), Some(w)) => (n.max(1) as usize).min(fit(w)),
        (None, None) => 1,
    };
    let w = ((available + gap) / n as f32 - gap).max(0.0);
    (n, w)
}

impl Engine<'_> {
    /// Lays out the content of multi-column container `id` (its content box at
    /// `content_x`, `content_width` wide) at the current position of `flow`.
    pub(super) fn layout_multicol(
        &mut self,
        flow: &mut Flow,
        id: BoxId,
        content_x: f32,
        content_width: f32,
    ) {
        let s = self.tree.get(id).style.clone();
        let gap = s
            .column_gap
            .map_or(s.font_size, |g| g.resolve(content_width));
        let (count, width) = column_box(s.column_count, s.column_width, gap, content_width);
        flow.resolve_margin();
        // The content height the container may have, if it is fixed.
        let edges = |s: &ComputedStyle| {
            let b = super::border_widths(s);
            let p = super::paddings(s, content_width);
            b.top + b.bottom + p.top + p.bottom
        };
        let fixed = super::definite_height(&s.height).map(|h| match s.box_sizing {
            BoxSizing::ContentBox => h,
            BoxSizing::BorderBox => (h - edges(&s)).max(0.0),
        });
        let max = match &s.max_height {
            crate::style::values::MaxSize::Value(l) if !l.has_percentage() => {
                Some(match s.box_sizing {
                    BoxSizing::ContentBox => l.px,
                    BoxSizing::BorderBox => (l.px - edges(&s)).max(0.0),
                })
            }
            _ => None,
        };
        let limit = fixed.map_or(max, |f| Some(max.map_or(f, |m| f.min(m))));
        // The room left on this page, and on the pages after it.
        let (room, page) = if flow.fragmentable && flow.columns.is_none() {
            (
                (flow.limit - flow.y).max(0.0),
                flow.next_page_height(self.page_rules),
            )
        } else if let Some(c) = &flow.columns {
            ((flow.limit - flow.y).max(0.0), c.rest)
        } else {
            (f32::INFINITY, f32::INFINITY)
        };
        let first = limit.map_or(room, |l| l.min(room));
        // `column-fill: auto` fills the columns in turn, also with an auto height: the
        // columns are then as tall as the room left on the page (or unbounded).
        let balance = s.column_fill != ColumnFill::Auto;
        // With a fixed height that fits on the page, the columns that do not fit in the
        // row overflow to the side, all as tall as the first; otherwise, rows continue
        // on the next pages.
        let one_row =
            limit.is_some() && first <= room && flow.columns.is_none() || !flow.fragmentable;
        let page = if one_row { first } else { page };

        // Columns of the height `first`, then `page`.
        let mut columns = Columns {
            width,
            count,
            first,
            rest: page,
        };
        let ColumnFlow {
            mut pages,
            violations,
            mut regions,
        } = self.column_pages(id, columns);
        if balance && pages.len() <= count {
            // Balancing: the lowest height at which the content still fits in the
            // columns of the row.
            let tallest = if first.is_finite() {
                first
            } else {
                // Unconstrained: one column holds everything.
                let one = Columns {
                    count: 1,
                    first: f32::INFINITY,
                    ..columns
                };
                content_bottom(&self.column_pages(id, one).pages)
            };
            let (mut lo, mut hi) = (0.0f32, tallest);
            // Close enough that the boxes that end at the balanced height are not split.
            for _ in 0..32 {
                if hi - lo < 0.005 {
                    break;
                }
                let mid = (lo + hi) / 2.0;
                let trial = Columns {
                    first: mid,
                    ..columns
                };
                // Shorter columns must not break more lines against `orphans`
                // and `widows` than the tallest.
                let trial = self.column_pages(id, trial);
                if trial.pages.len() <= count && trial.violations <= violations {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            columns.first = hi;
            let laid = self.column_pages(id, columns);
            pages = laid.pages;
            regions = laid.regions;
        }

        let rule = (s.column_rule_style != BorderStyle::None
            && s.column_rule_style != BorderStyle::Hidden
            && s.column_rule_width > 0.0)
            .then(|| {
                (
                    s.column_rule_width,
                    s.column_rule_style,
                    s.column_rule_color.unwrap_or(s.color),
                )
            });
        let rows: Vec<Vec<Page>> = if one_row {
            vec![pages]
        } else {
            let mut rows = Vec::new();
            let mut pages = pages.into_iter().peekable();
            while pages.peek().is_some() {
                rows.push(pages.by_ref().take(count).collect());
            }
            rows
        };
        let last = rows.len().saturating_sub(1);
        let mut start = 0.0;
        let mut index = 0;
        for (r, row) in rows.into_iter().enumerate() {
            if r > 0 {
                flow.y = flow.limit;
                flow.page_break(self.page_rules);
            }
            let top = flow.y;
            // The last row is as tall as its tallest column (a fixed height is applied
            // by the container); the others fill their page.
            let height = if r == last {
                content_bottom(&row)
            } else if r == 0 {
                columns.first
            } else {
                columns.rest
            };
            let rule_height = match fixed {
                Some(f) if r == 0 && r == last => height.max(f),
                _ => height,
            };
            let used = row.len();
            let page_index = flow.pages.len();
            for (i, column) in row.into_iter().enumerate() {
                let x = content_x + i as f32 * (width + gap);
                for mut f in column.fragments {
                    f.translate(x, top);
                    flow.push_fragment(f);
                }
                // The regions of nested containers move with their column.
                for region in regions.iter_mut().filter(|g| g.page == index) {
                    region.page = page_index;
                    region.rect.x += x;
                    region.rect.y += top;
                    flow.regions.push(*region);
                }
                index += 1;
            }
            // The column boxes of the row, empty ones included: absolutely positioned
            // boxes may continue into them.
            for i in 0..used.max(count) {
                let tall = columns.geometry(r * count + i).height;
                flow.regions.push(Region {
                    container: id,
                    page: page_index,
                    rect: Rect {
                        x: content_x + i as f32 * (width + gap),
                        y: top,
                        width,
                        height: tall,
                    },
                    start,
                });
                start += tall;
            }
            if let Some((w, style, color)) = rule {
                // Between columns that both have content.
                for i in 1..used {
                    let x = content_x + i as f32 * (width + gap) - gap / 2.0;
                    flow.push_fragment(Fragment {
                        id,
                        rect: Rect {
                            x: x - w / 2.0,
                            y: top,
                            width: w,
                            height: rule_height,
                        },
                        kind: FragmentKind::ColumnRule { color, style },
                        children: Vec::new(),
                        continues_before: false,
                        continues_after: false,
                        repeated: false,
                    });
                }
            }
            flow.y = top + height;
            flow.placed = true;
        }
    }

    /// The columns of the content of `id`: its children laid out in a flow whose pages
    /// are columns of `columns`, and the number of breaks that violated `orphans` or
    /// `widows`.
    fn column_pages(&mut self, id: BoxId, columns: Columns) -> ColumnFlow {
        let mut flow = Flow::new(columns.geometry(0), true);
        flow.columns = Some(columns);
        let width = columns.width;
        if self.has_inline_content(id) {
            self.layout_lines(&mut flow, id, 0.0, width);
        } else {
            let children = self.tree.get(id).children.clone();
            for (i, &c) in children.iter().enumerate() {
                let child = self.tree.get(c);
                if child.is_out_of_flow() {
                    self.layout_out_of_flow(&mut flow, c, 0.0, width);
                    continue;
                }
                let root = super::is_bfc_root(child);
                let (cx, cw) = if root {
                    flow.beside_floats(0.0, width, child.style.clear)
                } else {
                    (0.0, width)
                };
                let next = children.get(i + 1).copied();
                self.layout_block(&mut flow, c, cx, cw, root, next);
            }
        }
        flow.resolve_margin();
        let violations = flow.violations;
        let regions = std::mem::take(&mut flow.regions);
        ColumnFlow {
            pages: flow.finish(),
            violations,
            regions,
        }
    }
}

/// The bottom of the content of the columns: the lowest fragment edge.
fn content_bottom(pages: &[Page]) -> f32 {
    fn bottom(f: &Fragment) -> f32 {
        f.children
            .iter()
            .map(bottom)
            .fold(f.rect.y + f.rect.height, f32::max)
    }
    pages
        .iter()
        .flat_map(|p| p.fragments.iter())
        .map(bottom)
        .fold(0.0, f32::max)
}

#[cfg(test)]
mod tests {
    use super::column_box;

    #[test]
    fn column_count_and_width() {
        // Three columns of 100 with gaps of 10 in 320.
        assert_eq!(column_box(Some(3), None, 10.0, 320.0), (3, 100.0));
        // As many 90px columns as fit: 3 (3 * 90 + 2 * 10 = 290 <= 320), widened.
        assert_eq!(column_box(None, Some(90.0), 10.0, 320.0), (3, 100.0));
        // The count is a maximum when both are given.
        assert_eq!(column_box(Some(2), Some(50.0), 10.0, 320.0), (2, 155.0));
        // A column wider than the container: one column of the container's width.
        assert_eq!(column_box(None, Some(500.0), 10.0, 320.0), (1, 320.0));
    }
}
