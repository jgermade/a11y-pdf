//! Text of the document that layout left out of the pages.
//!
//! Nothing else notices it: the PDF is valid, and says it is PDF/UA-1, without a paragraph
//! or a whole table. Layout should never lose text, so what is found here is a bug of the
//! renderer (or one of its limits, on documents that take too long to lay out).

use std::collections::{HashMap, HashSet};

use crate::boxes::{BoxId, BoxKind, BoxTree};
use crate::dom::{Document, NodeData, NodeId};
use crate::forms;
use crate::layout::{Fragment, FragmentKind, PagedLayout};
use crate::style::StyledDocument;
use crate::style::properties::{Display, Position, Visibility};
use crate::text::{LineItem, is_drawn_char};

/// The text that should be on the pages and is not, in document order: the whole
/// text of each text box that lost some of it (a word is hard to find by its letters).
///
/// Text that is not shown on purpose does not count: `display: none`, `visibility`, what
/// a box clips, and running elements that no page-margin box takes (reported apart). Nor
/// do characters without a font (see [`PagedLayout::unfonted`]).
pub fn lost_text(doc: &StyledDocument, tree: &BoxTree, layout: &PagedLayout) -> Vec<String> {
    let mut drawn = HashMap::new();
    for page in &layout.pages {
        for f in &page.fragments {
            collect_drawn(tree, f, &mut drawn);
        }
    }
    let mut out = Vec::new();
    let mut boxed = Boxed::default();
    let mut stack = tree.margin_box_ids();
    stack.reverse();
    stack.extend(tree.root);
    while let Some(id) = stack.pop() {
        let b = tree.get(id);
        boxed.nodes.extend(b.node);
        if matches!(b.kind, BoxKind::Replaced(_)) {
            boxed.replaced.extend(b.node);
        }
        let shown = b.style.position != Position::Running;
        if let BoxKind::Text(text) = &b.kind
            && b.style.visibility == Visibility::Visible
            && !clipped_in_columns(tree, id)
        {
            let mut left = drawn.remove(&id).unwrap_or_default();
            let lost = text
                .chars()
                .filter(|&c| is_drawn_char(c) && !layout.unfonted.contains(&c))
                .any(|c| match left.get_mut(&c) {
                    Some(n) if *n > 0 => {
                        *n -= 1;
                        false
                    }
                    _ => true,
                });
            if lost {
                out.push(normalized(text));
            }
        }
        if shown {
            stack.extend(b.children.iter().rev());
        } else {
            let inside = tree.descendants(id);
            boxed
                .nodes
                .extend(inside.iter().filter_map(|&d| tree.get(d).node));
        }
    }
    unboxed(doc, Document::ROOT, &boxed, &mut out);
    out
}

/// The characters drawn for each text box, with how many times. Repeated content (table
/// headers) does not make up for text lost elsewhere, but page-margin boxes are marked as
/// repeated too, and each has its own text.
fn collect_drawn(tree: &BoxTree, f: &Fragment, out: &mut HashMap<BoxId, HashMap<char, usize>>) {
    if f.repeated && tree.margin_box(f.id).is_none() {
        return;
    }
    if let FragmentKind::Line { line, .. } = &f.kind {
        for item in &line.items {
            if let LineItem::Glyphs(run) = item {
                let chars = out.entry(run.id).or_default();
                for c in run.text.chars() {
                    *chars.entry(c).or_default() += 1;
                }
            }
        }
    }
    for c in &f.children {
        collect_drawn(tree, c, out);
    }
}

/// Whether box `id` is inside a box that clips its content, in columns: what overflows it
/// takes no columns, so layout drops it.
fn clipped_in_columns(tree: &BoxTree, id: BoxId) -> bool {
    let mut clips = false;
    let mut cur = tree.get(id).parent;
    while let Some(p) = cur {
        let b = tree.get(p);
        clips |= b.style.overflow_y.clips() || b.style.contain.paint;
        if clips && (b.style.column_count.is_some() || b.style.column_width.is_some()) {
            return true;
        }
        cur = b.parent;
    }
    false
}

/// The text of the nodes under `id` that should have a box and do not.
fn unboxed(doc: &StyledDocument, id: NodeId, boxed: &Boxed, out: &mut Vec<String>) {
    let dom = &doc.document;
    let mut stack = vec![id];
    while let Some(id) = stack.pop() {
        match &dom.node(id).data {
            NodeData::Text(t) if !boxed.nodes.contains(&id) && t.chars().any(is_drawn_char) => {
                out.push(normalized(t));
            }
            NodeData::Element(e) => {
                // (Nothing inside a table column is rendered: CSS 2.1, section 17.2.1.)
                let shown = doc.style(id).is_some_and(|s| {
                    !matches!(
                        s.display,
                        Display::None | Display::TableColumn | Display::TableColumnGroup
                    )
                });
                // (A closed menu shows only the option chosen.)
                let menu = e.is_html("select") && !forms::is_list_box(e);
                if shown && !menu && !boxed.replaced.contains(&id) {
                    stack.extend(dom.flat_children(id).into_iter().rev());
                }
            }
            NodeData::Document => stack.extend(dom.flat_children(id).into_iter().rev()),
            _ => {}
        }
    }
}

/// The nodes that generated boxes.
#[derive(Default)]
struct Boxed {
    nodes: HashSet<NodeId>,
    /// Those that are replaced elements: their children are not rendered.
    replaced: HashSet<NodeId>,
}

fn normalized(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
