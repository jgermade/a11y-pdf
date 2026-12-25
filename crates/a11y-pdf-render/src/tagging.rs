//! Tagged PDF: the structure tree built from the semantics of the HTML (and ARIA),
//! artifacts, link annotations, the document outline, and render-time accessibility
//! diagnostics.
//!
//! Every box gets an owner before painting: a structure element, or "artifact" for
//! decorative and hidden content. The painter marks each piece of content it draws with
//! its owner, and the structure tree is assembled afterwards in document order, which is
//! the reading order.

use std::collections::{HashMap, HashSet};
use std::num::{NonZeroU16, NonZeroU32};

use krilla::action::{Action, LinkAction};
use krilla::annotation::{Annotation, LinkAnnotation, Target};
use krilla::destination::XyzDestination;
use krilla::geom::{Point, Quadrilateral, Rect as KRect, Transform};
use krilla::outline::{Outline, OutlineNode};
use krilla::surface::Surface;
use krilla::tagging::{
    Artifact, ArtifactType, BBox, ContentTag, Identifier, ListNumbering, Node, SpanTag,
    TableHeaderScope, Tag, TagGroup, TagId, TagKind, TagTree,
};

use crate::boxes::{BoxId, BoxKind, BoxTree, Replaced};
use crate::dom::{Element, NodeId};
use crate::forms::ControlKind;
use crate::layout::{Fragment, FragmentKind, PagedLayout};
use crate::style::StyledDocument;
use crate::style::properties::{CaptionSide, Display, Float, ListStyleType};

/// CSS pixels to PDF points.
const PT_PER_PX: f32 = 0.75;

/// How serious an accessibility issue is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// The PDF cannot conform to PDF/UA-1.
    Error,
    /// The PDF may conform, but the content is likely less accessible than it should be.
    Warning,
}

/// The rule of content that is not in the structure tree.
pub(crate) const UNTAGGED: &str = "ua1-7.1-3";

/// An accessibility problem of the input document, found while rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessibilityIssue {
    /// The checker rule the issue would fail (see `a11y-pdf rules`).
    pub rule: &'static str,
    /// How serious it is.
    pub severity: Severity,
    /// What is wrong, for people.
    pub message: String,
}

impl AccessibilityIssue {
    fn error(rule: &'static str, message: impl Into<String>) -> Self {
        AccessibilityIssue {
            rule,
            severity: Severity::Error,
            message: message.into(),
        }
    }

    pub(crate) fn warning(rule: &'static str, message: impl Into<String>) -> Self {
        AccessibilityIssue {
            rule,
            severity: Severity::Warning,
            message: message.into(),
        }
    }
}

/// The structure role of an element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Root,
    Article,
    Section,
    Div,
    BlockQuote,
    Caption,
    P,
    H(u16),
    L(ListNumbering),
    LI,
    Lbl,
    LBody,
    Table,
    THead,
    TBody,
    TFoot,
    TR,
    TH(TableHeaderScope),
    TD,
    Span,
    Quote,
    Code,
    Link,
    Figure,
    Note,
    Form,
}

impl Role {
    /// Whether text directly inside it should get its own paragraph.
    fn is_grouping(self) -> bool {
        matches!(
            self,
            Role::Root | Role::Article | Role::Section | Role::Div | Role::BlockQuote
        )
    }
}

/// Who owns the content of a box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Owner {
    /// Decorative or hidden: marked as an artifact.
    Artifact,
    /// Real content of a structure element.
    Struct(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Element(NodeId),
    Anonymous(BoxId),
    Lbl(usize),
    LBody(usize),
    Field(NodeId),
}

/// Reading order: the box's position in document order, then painting order.
type Order = (usize, usize);

#[derive(Debug)]
struct StructNode {
    role: Role,
    parent: usize,
    element: Option<NodeId>,
    lang: Option<String>,
    alt: Option<String>,
    expanded: Option<String>,
    /// The text that content that is not text stands for.
    actual: Option<String>,
    title: Option<String>,
    id: Option<String>,
    headers: Vec<String>,
    col_span: u32,
    row_span: u32,
    href: Option<String>,
    bbox: Option<(usize, KRect)>,
    leaves: Vec<(Order, Identifier)>,
    children: Vec<usize>,
}

/// A link area on the current page.
struct LinkArea {
    node: usize,
    rect: KRect,
    order: Order,
}

/// Builds the structure tree while the document is painted.
pub(crate) struct Tagger<'a> {
    doc: &'a StyledDocument,
    tree: &'a BoxTree,
    layout: &'a PagedLayout,
    nodes: Vec<StructNode>,
    keys: HashMap<Key, usize>,
    /// The blocks with no paragraph because they hold only inline tables.
    table_blocks: HashSet<BoxId>,
    owners: Vec<Option<Owner>>,
    preorder: Vec<usize>,
    seq: usize,
    /// First fragment of each box: page index and top-left corner in pixels.
    positions: HashMap<BoxId, (usize, f32, f32)>,
    links: Vec<LinkArea>,
    page: usize,
    /// From the page's points to the PDF page's: a rotation for `page-orientation`.
    page_transform: Transform,
    /// The first box of each node, in document order.
    first_box: HashMap<NodeId, BoxId>,
    /// Elements by `id` (and `<a name>`), for internal links.
    anchors: HashMap<String, NodeId>,
    /// Header cells by id.
    header_ids: HashMap<String, usize>,
    /// Problems found in the document.
    pub issues: Vec<AccessibilityIssue>,
    /// Elements with `opacity` already reported (`None`: a page-margin box).
    faded: HashSet<Option<NodeId>>,
}

fn element_of(doc: &StyledDocument, node: Option<NodeId>) -> Option<&Element> {
    node.and_then(|n| doc.document.element(n))
}

/// Whether an element is tagged `Table`, as `Tagger::element_role` decides.
fn is_table(e: &Element) -> bool {
    match e.attr("role").and_then(|r| r.split_whitespace().next()) {
        Some("table" | "grid") => true,
        Some("presentation" | "none" | "generic") => false,
        _ => &*e.name.local == "table",
    }
}

fn normalized(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The boxes of a subtree in reading order: document order, except that the parts of a
/// table come in display order (top captions, header, bodies, footer, bottom captions),
/// as the table structure requires.
fn reading_order(tree: &BoxTree, root: BoxId) -> Vec<BoxId> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(b) = stack.pop() {
        out.push(b);
        let node = tree.get(b);
        let mut children = node.children.clone();
        if node.kind == BoxKind::Table {
            let (mut header, mut footer) = (false, false);
            let rank: Vec<u8> = children
                .iter()
                .map(|&c| {
                    let s = &tree.get(c).style;
                    match (&tree.get(c).kind, s.display) {
                        (BoxKind::TableCaption, _) if s.caption_side == CaptionSide::Bottom => 4,
                        (BoxKind::TableCaption, _) => 0,
                        (BoxKind::TableRowGroup, Display::TableHeaderGroup) if !header => {
                            header = true;
                            1
                        }
                        (BoxKind::TableRowGroup, Display::TableFooterGroup) if !footer => {
                            footer = true;
                            3
                        }
                        _ => 2,
                    }
                })
                .collect();
            let mut ranked: Vec<(u8, BoxId)> = rank.into_iter().zip(children).collect();
            ranked.sort_by_key(|(r, _)| *r);
            children = ranked.into_iter().map(|(_, c)| c).collect();
        }
        stack.extend(children.into_iter().rev());
    }
    out
}

fn non_empty(s: Option<&str>) -> Option<String> {
    s.map(normalized).filter(|s| !s.is_empty())
}

impl<'a> Tagger<'a> {
    /// Assigns an owner to every box and collects the document's accessibility issues.
    pub(crate) fn new(doc: &'a StyledDocument, tree: &'a BoxTree, layout: &'a PagedLayout) -> Self {
        let mut preorder = vec![usize::MAX; tree.len()];
        let order = tree
            .root
            .map(|r| reading_order(tree, r))
            .unwrap_or_default();
        let mut first_box = HashMap::new();
        for (i, id) in order.iter().enumerate() {
            preorder[id.0] = i;
            if let Some(n) = tree.get(*id).node {
                first_box.entry(n).or_insert(*id);
            }
        }
        let d = &doc.document;
        let mut anchors = HashMap::new();
        for n in d.descendants(crate::dom::Document::ROOT) {
            if let Some(e) = d.element(n) {
                let names = [e.attr("id"), e.attr("name").filter(|_| e.is_html("a"))];
                for name in names.into_iter().flatten() {
                    anchors.entry(name.to_owned()).or_insert(n);
                }
            }
        }
        let mut positions = HashMap::new();
        fn walk(f: &Fragment, page: usize, out: &mut HashMap<BoxId, (usize, f32, f32)>) {
            out.entry(f.id).or_insert((page, f.rect.x, f.rect.y));
            for c in &f.children {
                walk(c, page, out);
            }
        }
        for (i, page) in layout.pages.iter().enumerate() {
            for f in &page.fragments {
                walk(f, i, &mut positions);
            }
        }
        let root_lang = doc
            .document
            .document_element()
            .and_then(|r| doc.document.element(r))
            .and_then(|e| non_empty(e.attr("lang")));
        let mut tagger = Tagger {
            doc,
            tree,
            layout,
            nodes: vec![StructNode {
                role: Role::Root,
                parent: 0,
                element: None,
                lang: root_lang,
                alt: None,
                expanded: None,
                actual: None,
                title: None,
                id: None,
                headers: Vec::new(),
                col_span: 1,
                row_span: 1,
                href: None,
                bbox: None,
                leaves: Vec::new(),
                children: Vec::new(),
            }],
            keys: HashMap::new(),
            table_blocks: HashSet::new(),
            owners: vec![None; tree.len()],
            preorder,
            seq: 0,
            positions,
            links: Vec::new(),
            page: 0,
            page_transform: Transform::identity(),
            first_box,
            anchors,
            header_ids: HashMap::new(),
            issues: Vec::new(),
            faded: HashSet::new(),
        };
        for id in order {
            tagger.owner(id);
        }
        tagger.document_issues();
        tagger
    }

    /// The element of a node, if it is one.
    pub(crate) fn element(&self, node: Option<NodeId>) -> Option<&Element> {
        element_of(self.doc, node)
    }

    /// The document language (`lang` of the root element).
    pub(crate) fn lang(&self) -> Option<&str> {
        self.nodes[0].lang.as_deref()
    }

    fn document_issues(&mut self) {
        let d = &self.doc.document;
        let title = d.find_html("title").map(|t| normalized(&d.text_content(t)));
        if title.is_none_or(|t| t.is_empty()) {
            self.issues.push(AccessibilityIssue::error(
                "ua1-7.1-9",
                "the document has no title: add a non-empty <title>",
            ));
        }
        let missing = crate::pdf::missing_glyphs(self.layout);
        if !missing.is_empty() {
            let chars: String = missing.iter().collect();
            self.issues.push(AccessibilityIssue::error(
                "ua1-7.21.8-1",
                format!(
                    "characters without a glyph in any font: {chars} (add a font that has them)"
                ),
            ));
        }
        let lost = crate::lost_text::lost_text(self.doc, self.tree, self.layout);
        if !lost.is_empty() {
            const SHOWN: usize = 5;
            let mut list: Vec<String> = lost
                .iter()
                .take(SHOWN)
                .map(|t| format!("\"{}\"", shorten(t)))
                .collect();
            if lost.len() > SHOWN {
                list.push(format!("and {} more", lost.len() - SHOWN));
            }
            self.issues.push(AccessibilityIssue::error(
                "wcag-1.3.1",
                format!(
                    "text missing from the PDF, by a fault of the renderer and not of the \
                     document: {}",
                    list.join(", ")
                ),
            ));
        }
        if self.nodes[0].lang.is_none() {
            self.issues.push(AccessibilityIssue::error(
                "ua1-7.2-34",
                "the document language is not set: add lang to <html>",
            ));
        }
        // Headings in reading order.
        let mut previous = 0;
        for (_, level, title) in self.headings() {
            if level > previous + 1 {
                let message = if previous == 0 {
                    format!("the first heading is h{level}, not h1: \"{title}\"")
                } else {
                    format!("heading level skipped from h{previous} to h{level}: \"{title}\"")
                };
                self.issues
                    .push(AccessibilityIssue::error("ua1-7.4.2-1", message));
            }
            previous = level;
        }
        // Data tables without header cells.
        for i in 0..self.nodes.len() {
            if self.nodes[i].role == Role::Table
                && !self
                    .subtree(i)
                    .any(|n| matches!(self.nodes[n].role, Role::TH(_)))
                && self.subtree(i).any(|n| self.nodes[n].role == Role::TD)
            {
                self.issues.push(AccessibilityIssue::warning(
                    "ua1-7.5-1",
                    "a table has no header cells (<th>); if it is a layout table, \
                     add role=\"presentation\"",
                ));
            }
        }
        self.unlabelled_controls();
        // Running elements no page-margin box shows: their content is not in the PDF.
        let hidden: Vec<String> = self
            .layout
            .running
            .iter()
            .filter(|&&(_, id)| !self.tree.is_copied(id))
            .map(|&(_, id)| {
                let b = self.tree.get(id);
                let text = b
                    .node
                    .map(|n| normalized(&d.text_content(n)))
                    .unwrap_or_default();
                let name = b.style.running.clone().unwrap_or_default();
                format!("{name}: \"{text}\"")
            })
            .collect();
        if !hidden.is_empty() {
            self.issues.push(AccessibilityIssue::warning(
                "wcag-1.3.1",
                format!(
                    "running element(s) not shown in any page-margin box, so missing from the \
                     PDF: {} (show them with content: element(name), or keep them in the flow)",
                    hidden.join(", ")
                ),
            ));
        }
        // Flex and grid items shown in another order than the source order.
        let reordered = self.reordered_containers();
        if reordered > 0 {
            self.issues.push(AccessibilityIssue::warning(
                "wcag-1.3.2",
                format!(
                    "{reordered} flex or grid container(s) show their items in another order \
                     than the source (order, reversed directions or grid placement); the \
                     PDF is read in source order: check that it makes sense"
                ),
            ));
        }
    }

    /// Reports the form controls without a label.
    fn unlabelled_controls(&mut self) {
        let d = &self.doc.document;
        for node in d.descendants(crate::dom::Document::ROOT) {
            let Some(e) = d.element(node).filter(|e| crate::forms::needs_label(e)) else {
                continue;
            };
            let Some(&id) = self.first_box.get(&node) else {
                continue;
            };
            if self.owner(id) == Owner::Artifact || crate::forms::name(d, node).is_some() {
                continue;
            }
            let attr = ["id", "name", "type"]
                .iter()
                .find_map(|a| Some(format!(" {a}=\"{}\"", shorten(e.attr(a)?))))
                .unwrap_or_default();
            self.issues.push(AccessibilityIssue::warning(
                "wcag-1.3.1",
                format!(
                    "form control without a label: add a <label> or aria-label to <{}{attr}>",
                    e.name.local
                ),
            ));
        }
    }

    /// The number of flex and grid containers (outside artifacts) whose items, read top to
    /// bottom and left to right on the first page they appear on, are not in source order.
    fn reordered_containers(&mut self) -> usize {
        type Item = (BoxId, f32, f32, f32);
        fn walk(f: &Fragment, out: &mut Vec<(BoxId, Vec<Item>)>) {
            if matches!(f.kind, FragmentKind::Box) && !f.continues_before {
                let items = f
                    .children
                    .iter()
                    .filter(|c| matches!(c.kind, FragmentKind::Box))
                    .map(|c| (c.id, c.rect.y, c.rect.y + c.rect.height, c.rect.x))
                    .collect();
                out.push((f.id, items));
            }
            for c in &f.children {
                walk(c, out);
            }
        }
        let mut containers = Vec::new();
        for page in &self.layout.pages {
            for f in &page.fragments {
                walk(f, &mut containers);
            }
        }
        let mut count = 0;
        for (id, mut items) in containers {
            if !matches!(self.tree.get(id).kind, BoxKind::Flex | BoxKind::Grid)
                || self.owner(id) == Owner::Artifact
            {
                continue;
            }
            let source = &self.tree.get(id).children;
            let index = |b: BoxId| source.iter().position(|&c| c == b);
            // Rows: items whose vertical extents overlap, read left to right.
            items.sort_by(|a, b| a.1.total_cmp(&b.1));
            let mut rows: Vec<(f32, Vec<Item>)> = Vec::new();
            for item in items {
                match rows.last_mut() {
                    Some((bottom, row)) if item.1 < *bottom - 0.01 => {
                        *bottom = bottom.max(item.2);
                        row.push(item);
                    }
                    _ => rows.push((item.2, vec![item])),
                }
            }
            let order: Vec<Option<usize>> = rows
                .into_iter()
                .flat_map(|(_, mut row)| {
                    row.sort_by(|a, b| a.3.total_cmp(&b.3));
                    row
                })
                .map(|i| index(i.0))
                .collect();
            if order.windows(2).any(|w| w[0] > w[1]) {
                count += 1;
            }
        }
        count
    }

    /// The node and its descendants.
    fn subtree(&self, n: usize) -> impl Iterator<Item = usize> + '_ {
        let mut stack = vec![n];
        std::iter::from_fn(move || {
            let n = stack.pop()?;
            stack.extend(self.nodes[n].children.iter().rev());
            Some(n)
        })
    }

    /// For each node, the document order of the first box that belongs to it or to its
    /// descendants.
    fn first_orders(&self) -> Vec<Option<usize>> {
        let mut first: Vec<Option<usize>> = vec![None; self.nodes.len()];
        for (id, owner) in self.owners.iter().enumerate() {
            let pre = self.preorder[id];
            if pre == usize::MAX {
                continue;
            }
            if let &Some(Owner::Struct(mut n)) = owner {
                loop {
                    match first[n] {
                        Some(f) if f <= pre => break,
                        _ => first[n] = Some(pre),
                    }
                    if n == 0 {
                        break;
                    }
                    n = self.nodes[n].parent;
                }
            }
        }
        first
    }

    /// Headings in reading order: node, level, title.
    fn headings(&self) -> Vec<(usize, u16, String)> {
        let first = self.first_orders();
        let mut headings: Vec<(usize, usize, u16, String)> = Vec::new();
        for (i, n) in self.nodes.iter().enumerate() {
            if let Role::H(level) = n.role
                && let Some(order) = first[i]
            {
                headings.push((order, i, level, n.title.clone().unwrap_or_default()));
            }
        }
        headings.sort_by_key(|h| h.0);
        headings.into_iter().map(|(_, i, l, t)| (i, l, t)).collect()
    }

    fn node(&mut self, key: Key, role: Role, parent: usize, element: Option<NodeId>) -> usize {
        if let Some(&n) = self.keys.get(&key) {
            return n;
        }
        let e = element_of(self.doc, element);
        let lang = e.and_then(|e| non_empty(e.attr("lang")));
        let n = self.nodes.len();
        self.nodes.push(StructNode {
            role,
            parent,
            element,
            lang,
            alt: None,
            expanded: None,
            actual: None,
            title: None,
            id: e.and_then(|e| non_empty(e.attr("id"))),
            headers: Vec::new(),
            col_span: 1,
            row_span: 1,
            href: None,
            bbox: None,
            leaves: Vec::new(),
            children: Vec::new(),
        });
        self.nodes[parent].children.push(n);
        self.keys.insert(key, n);
        n
    }

    /// Where content directly inside a structure element goes: list items hold their
    /// content in an `LBody`.
    fn container(&mut self, n: usize) -> usize {
        if self.nodes[n].role == Role::LI {
            self.node(Key::LBody(n), Role::LBody, n, None)
        } else {
            n
        }
    }

    /// The owner of the content directly inside a box.
    pub(crate) fn owner(&mut self, id: BoxId) -> Owner {
        // Copies of running elements belong to the element.
        let id = self.tree.original(id);
        if let Some(o) = self.owners[id.0] {
            return o;
        }
        let tree = self.tree;
        let b = tree.get(id);
        let parent = match b.parent {
            Some(p) => self.owner(p),
            None => Owner::Struct(0),
        };
        let owner = match parent {
            Owner::Artifact => Owner::Artifact,
            Owner::Struct(p) => self.own_owner(id, p),
        };
        self.owners[id.0] = Some(owner);
        owner
    }

    fn own_owner(&mut self, id: BoxId, parent: usize) -> Owner {
        let doc = self.doc;
        let b = self.tree.get(id);
        let element = if b.pseudo.is_none() {
            element_of(doc, b.node)
        } else {
            None
        };
        if element.is_some_and(|e| e.attr("aria-hidden").is_some_and(|v| v.trim() == "true")) {
            return Owner::Artifact;
        }
        match &b.kind {
            BoxKind::Marker { .. } => {
                // The marker of a list item is its label.
                if self.nodes[parent].role == Role::LBody {
                    let li = self.nodes[parent].parent;
                    return Owner::Struct(self.node(Key::Lbl(li), Role::Lbl, li, None));
                }
                return Owner::Artifact;
            }
            BoxKind::Replaced(Replaced::Image { alt, .. }) => {
                let presentational = element.is_some_and(|e| {
                    e.attr("role")
                        .is_some_and(|r| matches!(r.trim(), "presentation" | "none"))
                });
                let label = element.and_then(|e| non_empty(e.attr("aria-label")));
                if b.pseudo.is_some()
                    || presentational
                    || (label.is_none() && alt.as_deref().is_some_and(|a| a.trim().is_empty()))
                {
                    return Owner::Artifact;
                }
                let alt = label.or_else(|| non_empty(alt.as_deref()));
                if alt.is_none() {
                    let src = element.and_then(|e| e.attr("src")).unwrap_or("");
                    self.issues.push(AccessibilityIssue::error(
                        "ua1-7.3-1",
                        format!(
                            "image without alternative text: add alt to <img src=\"{}\"> \
                             (alt=\"\" if it is decorative)",
                            shorten(src)
                        ),
                    ));
                }
                let key = b.node.map_or(Key::Anonymous(id), Key::Element);
                let n = self.node(key, Role::Figure, parent, b.node);
                self.nodes[n].alt = alt;
                return Owner::Struct(n);
            }
            BoxKind::Replaced(Replaced::Svg) => {
                // An inline `<svg>` is a figure named by `aria-label` or its `<title>`.
                let presentational = element.is_some_and(|e| {
                    e.attr("role")
                        .is_some_and(|r| matches!(r.trim(), "presentation" | "none"))
                });
                if presentational {
                    return Owner::Artifact;
                }
                let alt = element
                    .and_then(|e| non_empty(e.attr("aria-label")))
                    .or_else(|| {
                        let node = b.node?;
                        let title = self.doc.document.element_children(node).find(|&c| {
                            self.doc
                                .document
                                .element(c)
                                .is_some_and(|e| &*e.name.local == "title")
                        })?;
                        non_empty(Some(&self.doc.document.text_content(title)))
                    });
                if alt.is_none() {
                    self.issues.push(AccessibilityIssue::error(
                        "ua1-7.3-1",
                        "inline <svg> without alternative text: add aria-label or a <title> \
                         (aria-hidden=\"true\" if it is decorative)"
                            .to_owned(),
                    ));
                }
                let key = b.node.map_or(Key::Anonymous(id), Key::Element);
                let n = self.node(key, Role::Figure, parent, b.node);
                self.nodes[n].alt = alt;
                return Owner::Struct(n);
            }
            // The spaces between inline tables with no paragraph around them.
            BoxKind::Text(t) if t.trim().is_empty() && self.beside_tables(id) => {
                return Owner::Artifact;
            }
            BoxKind::Replaced(Replaced::Control(control)) => {
                let key = b.node.map_or(Key::Anonymous(id), Key::Element);
                let n = self.node(key, Role::Span, parent, b.node);
                self.nodes[n].actual = element.map(|e| control.text(e));
                return Owner::Struct(n);
            }
            BoxKind::Text(_) | BoxKind::LineBreak | BoxKind::Leader(_) | BoxKind::Replaced(_) => {
                return Owner::Struct(parent);
            }
            _ => {}
        }
        // A footnote is a note (PDF/UA-1, 7.9), wherever its call is.
        if element.is_some() && b.style.float == Float::Footnote {
            let node = b.node.expect("an element box has a node");
            return Owner::Struct(self.node(Key::Element(node), Role::Note, parent, b.node));
        }
        if let Some(e) = element {
            let node = b.node;
            // A control the document draws itself (`appearance: none`).
            if let Some(control) = ControlKind::of(e) {
                let n = self.node(Key::Element(node.unwrap()), Role::Span, parent, node);
                self.nodes[n].actual = Some(control.text(e));
                return Owner::Struct(n);
            }
            if let Some(role) = self.element_role(e, node, parent) {
                let n = self.node(Key::Element(node.unwrap()), role, parent, node);
                self.describe(n, e, node.unwrap());
                return Owner::Struct(self.container(n));
            }
        }
        // Text directly inside a section-like element gets a paragraph.
        let block_with_text = matches!(
            b.kind,
            BoxKind::Block | BoxKind::InlineBlock | BoxKind::TableCell | BoxKind::TableCaption
        ) && b.children.iter().any(|&c| {
            let c = self.tree.get(c);
            c.is_inline_level()
                && match &c.kind {
                    BoxKind::Replaced(r) => matches!(r, Replaced::Control(_)),
                    kind => *kind != BoxKind::LineBreak,
                }
        });
        let key = match (element, b.node) {
            (Some(_), Some(n)) => Key::Element(n),
            _ => Key::Anonymous(id),
        };
        let only_tables = block_with_text && self.only_tables(id);
        if only_tables {
            self.table_blocks.insert(id);
        }
        if block_with_text && !only_tables && self.nodes[parent].role.is_grouping() {
            return Owner::Struct(self.node(key, Role::P, parent, element.and(b.node)));
        }
        // An element with its own language becomes a span, so it can carry it.
        if let Some(e) = element
            && non_empty(e.attr("lang")).is_some_and(|l| Some(&l) != self.lang_at(parent))
        {
            let role = if b.is_inline_level() {
                Role::Span
            } else {
                Role::Div
            };
            return Owner::Struct(self.node(key, role, parent, b.node));
        }
        Owner::Struct(parent)
    }

    /// Whether the block around an inline box holds only inline tables.
    fn beside_tables(&self, id: BoxId) -> bool {
        let mut block = self.tree.get(id).parent;
        while let Some(b) = block
            && matches!(self.tree.get(b).kind, BoxKind::Inline)
        {
            block = self.tree.get(b).parent;
        }
        block.is_some_and(|b| self.table_blocks.contains(&b))
    }

    /// Whether the inline content of a block is tables (elements tagged `Table`) and no
    /// text beside them: a `Table` does not belong in a paragraph.
    fn only_tables(&self, block: BoxId) -> bool {
        /// Whether there are tables in the box, and whether there is other content.
        fn scan(t: &Tagger<'_>, id: BoxId) -> (bool, bool) {
            let b = t.tree.get(id);
            if b.pseudo.is_none() && element_of(t.doc, b.node).is_some_and(is_table) {
                return (true, false);
            }
            match &b.kind {
                BoxKind::Text(text) => (false, !text.trim().is_empty()),
                BoxKind::LineBreak => (false, false),
                _ if b.children.is_empty() => (false, true),
                _ => {
                    let (mut tables, mut other) = (false, false);
                    for &c in &b.children {
                        let (t, o) = scan(t, c);
                        tables |= t;
                        other |= o;
                    }
                    (tables, other)
                }
            }
        }
        let (mut tables, mut other) = (false, false);
        for &c in &self.tree.get(block).children {
            let (t, o) = scan(self, c);
            tables |= t;
            other |= o;
        }
        tables && !other
    }

    /// The language in effect inside a structure element.
    fn lang_at(&self, mut n: usize) -> Option<&String> {
        loop {
            if let Some(l) = &self.nodes[n].lang {
                return Some(l);
            }
            if n == 0 {
                return None;
            }
            n = self.nodes[n].parent;
        }
    }

    /// Attributes of a structure element that come from its HTML element.
    fn describe(&mut self, n: usize, e: &Element, node: NodeId) {
        let d = &self.doc.document;
        match self.nodes[n].role {
            Role::H(_) => {
                let title = non_empty(e.attr("aria-label"))
                    .unwrap_or_else(|| normalized(&d.text_content(node)));
                self.nodes[n].title = Some(title);
            }
            Role::Figure => {
                self.nodes[n].alt =
                    non_empty(e.attr("aria-label")).or_else(|| non_empty(e.attr("title")));
                if self.nodes[n].alt.is_none() {
                    self.issues.push(AccessibilityIssue::error(
                        "ua1-7.3-1",
                        "an element with role=\"img\" has no aria-label",
                    ));
                }
            }
            Role::Span if e.is_html("option") => {
                let mark = crate::forms::check_mark(e.attr("selected").is_some());
                let text = normalized(&d.text_content(node));
                self.nodes[n].actual = Some(format!("{mark} {text} "));
            }
            Role::Span => {
                self.nodes[n].expanded = non_empty(e.attr("title"));
            }
            Role::TH(_) | Role::TD => {
                let span = |name: &str| {
                    e.attr(name)
                        .and_then(|v| v.trim().parse::<u32>().ok())
                        .filter(|&v| v > 1)
                        .unwrap_or(1)
                };
                self.nodes[n].col_span = span("colspan");
                self.nodes[n].row_span = span("rowspan");
                self.nodes[n].headers = e
                    .attr("headers")
                    .map(|h| h.split_whitespace().map(str::to_owned).collect())
                    .unwrap_or_default();
            }
            Role::Link => {
                self.nodes[n].href = e.attr("href").map(|h| h.trim().to_owned());
                let text = normalized(&d.text_content(node));
                let alt = non_empty(e.attr("aria-label"))
                    .or_else(|| non_empty(e.attr("title")))
                    .or_else(|| (!text.is_empty()).then_some(text))
                    .or_else(|| {
                        d.descendants(node)
                            .filter_map(|c| d.element(c))
                            .find_map(|c| non_empty(c.attr("alt")))
                    });
                self.nodes[n].alt = alt;
            }
            _ => {}
        }
    }

    /// The structure role of an element, or `None` when it is transparent.
    fn element_role(&mut self, e: &Element, node: Option<NodeId>, parent: usize) -> Option<Role> {
        let parent_role = self.nodes[parent].role;
        if let Some(role) = e.attr("role").and_then(|r| r.split_whitespace().next()) {
            let level = || {
                e.attr("aria-level")
                    .and_then(|l| l.trim().parse::<u16>().ok())
                    .filter(|l| (1..=6).contains(l))
                    .unwrap_or(2)
            };
            let mapped = match role {
                "presentation" | "none" | "generic" => return None,
                "heading" => Some(Role::H(level())),
                "paragraph" => Some(Role::P),
                "list" => Some(Role::L(ListNumbering::None)),
                "listitem" if matches!(parent_role, Role::L(_)) => Some(Role::LI),
                "link" => Some(Role::Link),
                "img" | "image" => Some(Role::Figure),
                "figure" | "group" => Some(Role::Div),
                "table" | "grid" => Some(Role::Table),
                "row" => Some(Role::TR),
                "cell" | "gridcell" => Some(Role::TD),
                "columnheader" => Some(Role::TH(TableHeaderScope::Column)),
                "rowheader" => Some(Role::TH(TableHeaderScope::Row)),
                "article" => Some(Role::Article),
                "region" | "navigation" | "main" | "complementary" | "contentinfo" | "banner"
                | "search" | "form" => Some(Role::Section),
                "blockquote" => Some(Role::BlockQuote),
                "code" => Some(Role::Code),
                "caption" => Some(Role::Caption),
                _ => None,
            };
            if mapped.is_some() {
                return mapped;
            }
        }
        if e.name.ns != html5ever::ns!(html) {
            return None;
        }
        let style = node.and_then(|n| self.doc.style(n));
        let local: &str = &e.name.local;
        Some(match local {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                Role::H(u16::from(local.as_bytes()[1] - b'0'))
            }
            "p" => Role::P,
            "ul" | "ol" | "menu" => {
                Role::L(numbering(node, self.doc, style.map(|s| &s.list_style_type)))
            }
            "li" if matches!(parent_role, Role::L(_)) => Role::LI,
            "li" => Role::Div,
            "dl" | "dd" | "figure" | "address" | "fieldset" | "form" | "details" => Role::Div,
            "dt" => Role::P,
            "blockquote" => Role::BlockQuote,
            "q" => Role::Quote,
            "pre" | "code" | "kbd" | "samp" if parent_role != Role::Code => Role::Code,
            "section" | "nav" | "aside" | "main" => Role::Section,
            "article" => Role::Article,
            "figcaption" => Role::Caption,
            "caption" if parent_role == Role::Table => Role::Caption,
            "table" => Role::Table,
            "thead" if parent_role == Role::Table => Role::THead,
            "tbody" if parent_role == Role::Table => Role::TBody,
            "tfoot" if parent_role == Role::Table => Role::TFoot,
            "tr" if matches!(
                parent_role,
                Role::Table | Role::THead | Role::TBody | Role::TFoot
            ) =>
            {
                Role::TR
            }
            "th" if parent_role == Role::TR => Role::TH(self.header_scope(e, parent)),
            "td" if parent_role == Role::TR => Role::TD,
            "a" if e.attr("href").is_some() => Role::Link,
            "abbr" if e.attr("title").is_some() => Role::Span,
            // (Only list boxes have boxes for their options.)
            "option" => Role::Span,
            _ => return None,
        })
    }

    /// The scope of a header cell: its `scope` attribute, or column headers in `thead`
    /// and in rows of headers only, and row headers otherwise.
    fn header_scope(&self, e: &Element, row: usize) -> TableHeaderScope {
        match e
            .attr("scope")
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("row" | "rowgroup") => return TableHeaderScope::Row,
            Some("col" | "colgroup") => return TableHeaderScope::Column,
            _ => {}
        }
        let group = self.nodes[self.nodes[row].parent].role;
        if group == Role::THead {
            return TableHeaderScope::Column;
        }
        let d = &self.doc.document;
        let has_data_cells = self.nodes[row].element.is_some_and(|tr| {
            d.element_children(tr)
                .any(|c| d.element(c).is_some_and(|c| c.is_html("td")))
        });
        if has_data_cells {
            TableHeaderScope::Row
        } else {
            TableHeaderScope::Column
        }
    }

    fn next_order(&mut self, id: BoxId) -> Order {
        self.seq += 1;
        (
            self.preorder.get(id.0).copied().unwrap_or(usize::MAX),
            self.seq,
        )
    }

    /// Starts marking content of box `id`; end it with [`Surface::end_tagged`].
    /// `rect` is the area of the content in pixels, for links and figures.
    pub(crate) fn start(&mut self, surface: &mut Surface, id: BoxId, rect: KRect) {
        let id = self.tree.original(id);
        match self.owner(id) {
            Owner::Artifact => {
                surface.start_tagged(ContentTag::Artifact(Artifact::new(
                    ArtifactType::Other,
                    None,
                )));
            }
            Owner::Struct(n) => {
                let identifier = surface.start_tagged(ContentTag::Span(SpanTag::empty()));
                let order = self.next_order(id);
                self.nodes[n].leaves.push((order, identifier));
                if self.nodes[n].role == Role::Figure {
                    let pt = self.to_page(rect);
                    let bbox = match self.nodes[n].bbox {
                        Some((page, r)) if page == self.page => (page, union(r, pt)),
                        _ => (self.page, pt),
                    };
                    self.nodes[n].bbox = Some(bbox);
                }
                if let Some(link) = self.link_ancestor(n) {
                    self.links.push(LinkArea {
                        node: link,
                        rect: self.to_page(rect),
                        order,
                    });
                }
            }
        }
    }

    /// Reports content of box `id` that is painted inside boxes with `opacity` below 1.
    ///
    /// `krilla` 0.8.2 writes such a group as a form XObject and does not link the marked
    /// content inside it to the structure tree, so assistive technology does not find it.
    /// krilla#337 fixes it: remove this check with the first release that has it.
    pub(crate) fn check_faded(&mut self, id: BoxId, faded: &[BoxId]) {
        if faded.is_empty() || self.owner(self.tree.original(id)) == Owner::Artifact {
            return;
        }
        for &group in faded {
            let node = self.closest_element(group);
            if !self.faded.insert(node) {
                continue;
            }
            let d = &self.doc.document;
            let what = match node {
                Some(node) => {
                    let name = d.element(node).map_or("", |e| &*e.name.local);
                    let text = normalized(&d.text_content(node));
                    if text.is_empty() {
                        format!("<{name}>")
                    } else {
                        format!("<{name}> (\"{}\")", shorten(&text))
                    }
                }
                None => "a page-margin box".to_owned(),
            };
            self.issues.push(AccessibilityIssue::error(
                UNTAGGED,
                format!(
                    "the content of {what} would be missing from the structure tree, \
                     because of its opacity: use colors with alpha instead, or opacity: 1"
                ),
            ));
        }
    }

    /// The element a box comes from: its own, or that of the closest box around it.
    fn closest_element(&self, id: BoxId) -> Option<NodeId> {
        let mut id = Some(self.tree.original(id));
        while let Some(i) = id {
            let b = self.tree.get(i);
            if let Some(n) = b.node.filter(|&n| self.doc.document.element(n).is_some()) {
                return Some(n);
            }
            id = b.parent;
        }
        None
    }

    /// Gives an empty table cell an empty marked-content sequence, so the cell is kept
    /// in the structure tree (rows keep their number of cells). Call after painting the
    /// box's content.
    pub(crate) fn mark_empty_cell(&mut self, surface: &mut Surface, id: BoxId, rect: KRect) {
        if let Owner::Struct(n) = self.owner(id)
            && matches!(self.nodes[n].role, Role::TH(_) | Role::TD)
            && self.nodes[n].leaves.is_empty()
            && self.tree.get(id).kind == BoxKind::TableCell
        {
            self.start(surface, id, rect);
            surface.end_tagged();
        }
    }

    /// Starts an artifact (backgrounds, borders, decorations); end it with
    /// [`Surface::end_tagged`].
    pub(crate) fn start_artifact(surface: &mut Surface) {
        Self::start_artifact_as(surface, ArtifactType::Layout);
    }

    /// Starts an artifact of a given type.
    pub(crate) fn start_artifact_as(surface: &mut Surface, kind: ArtifactType) {
        surface.start_tagged(ContentTag::Artifact(Artifact::new(kind, None)));
    }

    fn link_ancestor(&self, mut n: usize) -> Option<usize> {
        while n != 0 {
            if self.nodes[n].role == Role::Link {
                return Some(n);
            }
            n = self.nodes[n].parent;
        }
        None
    }

    /// Sets the index of the page being painted, and the transform from its points to
    /// those of the PDF page.
    pub(crate) fn set_page(&mut self, page: usize, transform: Transform) {
        self.page = page;
        self.page_transform = transform;
    }

    /// A rectangle in CSS pixels of the page, in points of the PDF page.
    fn to_page(&self, rect: KRect) -> KRect {
        let r = scale(rect);
        r.transform(self.page_transform).unwrap_or(r)
    }

    /// The link annotations of the page just painted, with the structure element each
    /// belongs to. Call [`Tagger::add_annotation`] with the identifier krilla returns.
    pub(crate) fn take_link_annotations(&mut self) -> Vec<(usize, Order, Annotation)> {
        let areas = std::mem::take(&mut self.links);
        let mut by_link: Vec<(usize, Order, Vec<KRect>)> = Vec::new();
        for a in areas {
            match by_link.iter_mut().find(|(n, _, _)| *n == a.node) {
                Some((_, order, rects)) => {
                    *order = (*order).max(a.order);
                    rects.push(a.rect);
                }
                None => by_link.push((a.node, a.order, vec![a.rect])),
            }
        }
        let mut out = Vec::new();
        for (n, order, rects) in by_link {
            let Some(target) = self.link_target(n) else {
                continue;
            };
            let quads = rects.into_iter().map(Quadrilateral::from).collect();
            let annotation = Annotation::new_link(
                LinkAnnotation::new_with_quad_points(quads, target),
                self.nodes[n]
                    .alt
                    .clone()
                    .or_else(|| self.nodes[n].href.clone()),
            );
            self.seq += 1;
            out.push((n, (order.0, self.seq), annotation));
        }
        out
    }

    /// The document.
    pub(crate) fn document(&self) -> &'a crate::dom::Document {
        &self.doc.document
    }

    /// Adds a `Form` structure element for a fillable field, and gives the annotation that
    /// stands for it (see [`crate::acroform`]), to add to the page as those of the links.
    /// `None` when the control is not in the structure, or is in a link.
    pub(crate) fn add_field(
        &mut self,
        id: BoxId,
        node: NodeId,
        rect: KRect,
        index: usize,
    ) -> Option<(usize, Order, Annotation)> {
        let Owner::Struct(mut parent) = self.owner(id) else {
            return None;
        };
        // (Check boxes have an element of their own for their state: here the field has it.)
        if self.nodes[parent].element == Some(node) && self.nodes[parent].actual.is_some() {
            parent = self.nodes[parent].parent;
        }
        if self.link_ancestor(parent).is_some() {
            return None;
        }
        let form = self.node(Key::Field(node), Role::Form, parent, None);
        let order = self.next_order(id);
        let target = Target::Action(Action::Link(LinkAction::new(crate::acroform::marker(
            index,
        ))));
        let annotation = Annotation::new_link(
            LinkAnnotation::new(self.to_page(rect), target),
            Some("form field".to_owned()),
        );
        Some((form, order, annotation))
    }

    /// Records the identifier of a link annotation.
    pub(crate) fn add_annotation(&mut self, node: usize, order: Order, identifier: Identifier) {
        self.nodes[node].leaves.push((order, identifier));
    }

    fn link_target(&self, n: usize) -> Option<Target> {
        let href = self.nodes[n].href.as_deref()?;
        if let Some(fragment) = href.strip_prefix('#') {
            let (page, x, y) = self.anchor_position(fragment)?;
            return Some(Target::Destination(
                XyzDestination::new(page, Point::from_xy(x * PT_PER_PX, y * PT_PER_PX)).into(),
            ));
        }
        let lower = href.to_ascii_lowercase();
        if href.is_empty()
            || lower.starts_with("javascript:")
            || lower.starts_with(crate::acroform::MARKER)
        {
            return None;
        }
        Some(Target::Action(Action::Link(LinkAction::new(
            href.to_owned(),
        ))))
    }

    /// Where the element with id (or `<a name>`) `name` starts.
    fn anchor_position(&self, name: &str) -> Option<(usize, f32, f32)> {
        self.element_position(*self.anchors.get(name)?)
    }

    /// The position of the first fragment of an element (or of its nearest ancestor with
    /// one).
    fn element_position(&self, node: NodeId) -> Option<(usize, f32, f32)> {
        let tree = self.tree;
        let mut b = self.first_box.get(&node).copied();
        while let Some(id) = b {
            if let Some(&p) = self.positions.get(&id) {
                return Some(p);
            }
            // An inline box has no fragment: use its first descendant that has one.
            if let Some(p) = tree
                .descendants(id)
                .into_iter()
                .find_map(|c| self.positions.get(&c).copied())
            {
                return Some(p);
            }
            b = tree.get(id).parent;
        }
        let parent = self.doc.document.node(node).parent?;
        self.element_position(parent)
    }

    /// The document outline, from the headings.
    pub(crate) fn outline(&self) -> Outline {
        let headings = self.headings().into_iter().filter_map(|(i, level, title)| {
            let pos = self.nodes[i]
                .element
                .and_then(|e| self.element_position(e))?;
            Some((level, title, pos))
        });
        // Nest each heading under the closest previous heading of a lower level.
        let mut stack: Vec<(u16, OutlineNode)> = Vec::new();
        let mut outline = Outline::new();
        let close = |stack: &mut Vec<(u16, OutlineNode)>, outline: &mut Outline| {
            let (_, node) = stack.pop().unwrap();
            match stack.last_mut() {
                Some((_, parent)) => parent.push_child(node),
                None => outline.push_child(node),
            }
        };
        for (level, title, (page, x, y)) in headings {
            while stack.last().is_some_and(|(l, _)| *l >= level) {
                close(&mut stack, &mut outline);
            }
            let dest = XyzDestination::new(page, Point::from_xy(x * PT_PER_PX, y * PT_PER_PX));
            let title = if title.is_empty() {
                "(untitled)".to_owned()
            } else {
                title
            };
            stack.push((level, OutlineNode::new(title, dest).with_open(true)));
        }
        while !stack.is_empty() {
            close(&mut stack, &mut outline);
        }
        outline
    }

    /// The structure tree.
    pub(crate) fn tag_tree(&mut self) -> TagTree {
        // Header cell ids: the first cell with an id owns it (ids must be unique).
        for (i, n) in self.nodes.iter().enumerate() {
            if matches!(n.role, Role::TH(_))
                && let Some(id) = &n.id
            {
                self.header_ids.entry(id.clone()).or_insert(i);
            }
        }
        let mut tree = TagTree::new().with_lang(self.nodes[0].lang.clone());
        for (_, node) in self.items(0) {
            tree.push(node);
        }
        tree
    }

    /// The children of a node in reading order, with the order of their first content.
    fn items(&mut self, n: usize) -> Vec<(Order, Node)> {
        crate::with_stack(|| self.items_in(n))
    }

    fn items_in(&mut self, n: usize) -> Vec<(Order, Node)> {
        let mut items: Vec<(Order, Node)> = std::mem::take(&mut self.nodes[n].leaves)
            .into_iter()
            .map(|(o, id)| (o, Node::Leaf(id)))
            .collect();
        for c in self.nodes[n].children.clone() {
            let kids = self.items(c);
            let Some(first) = kids.iter().map(|(o, _)| *o).min() else {
                continue;
            };
            let mut group = TagGroup::new(self.tag(c));
            let mut kids = kids;
            kids.sort_by_key(|(o, _)| *o);
            for (_, k) in kids {
                group.push(k);
            }
            items.push((first, Node::Group(group)));
        }
        items.sort_by_key(|(o, _)| *o);
        items
    }

    fn tag(&self, n: usize) -> TagKind {
        let node = &self.nodes[n];
        let mut kind: TagKind = match node.role {
            Role::Root | Role::Div => Tag::Div.into(),
            Role::Article => Tag::Article.into(),
            Role::Section => Tag::Section.into(),
            Role::BlockQuote => Tag::BlockQuote.into(),
            Role::Caption => Tag::Caption.into(),
            Role::P => Tag::P.into(),
            Role::H(level) => Tag::Hn(
                NonZeroU16::new(level).unwrap_or(NonZeroU16::MIN),
                Some(node.title.clone().unwrap_or_default()),
            )
            .into(),
            Role::L(numbering) => Tag::L(numbering).into(),
            Role::LI => Tag::LI.into(),
            Role::Lbl => Tag::Lbl.into(),
            Role::LBody => Tag::LBody.into(),
            Role::Table => Tag::Table.into(),
            Role::THead => Tag::THead.into(),
            Role::TBody => Tag::TBody.into(),
            Role::TFoot => Tag::TFoot.into(),
            Role::TR => Tag::TR.into(),
            Role::TH(scope) => Tag::TH(scope)
                .with_col_span(span(node.col_span))
                .with_row_span(span(node.row_span))
                .into(),
            Role::TD => {
                let headers: Vec<TagId> = node
                    .headers
                    .iter()
                    .filter(|h| self.header_ids.contains_key(*h))
                    .map(|h| TagId::from(h.bytes()))
                    .collect();
                Tag::TD
                    .with_headers((!headers.is_empty()).then_some(headers))
                    .with_col_span(span(node.col_span))
                    .with_row_span(span(node.row_span))
                    .into()
            }
            Role::Span => Tag::Span.into(),
            Role::Quote => Tag::InlineQuote.into(),
            Role::Code => Tag::Code.into(),
            Role::Link => Tag::Link.into(),
            Role::Note => Tag::Note.into(),
            Role::Form => Tag::Form.into(),
            Role::Figure => Tag::Figure(node.alt.clone())
                .with_bbox(node.bbox.map(|(page, rect)| BBox::new(page, rect)))
                .into(),
        };
        if matches!(node.role, Role::TH(_))
            && let Some(id) = &node.id
            && self.header_ids.get(id) == Some(&n)
        {
            kind.set_id(Some(TagId::from(id.bytes())));
        }
        if node.role != Role::Root
            && let Some(lang) = &node.lang
            && Some(lang) != self.lang_at(node.parent)
        {
            kind.set_lang(Some(lang.clone()));
        }
        if node.role == Role::Span {
            kind.set_expanded(node.expanded.clone());
            kind.set_actual_text(node.actual.clone());
        }
        kind
    }
}

/// A table cell span attribute value; 1 is the default and is not written.
fn span(n: u32) -> Option<NonZeroU32> {
    NonZeroU32::new(n).filter(|n| n.get() > 1)
}

/// List numbering from the list's `list-style-type`, or from its first item's.
fn numbering(
    node: Option<NodeId>,
    doc: &StyledDocument,
    own: Option<&ListStyleType>,
) -> ListNumbering {
    let d = &doc.document;
    let item = node.and_then(|n| {
        d.element_children(n)
            .find(|&c| d.element(c).is_some_and(|e| e.is_html("li")))
    });
    let style = item
        .and_then(|i| doc.style(i))
        .map(|s| &s.list_style_type)
        .or(own);
    match style {
        Some(ListStyleType::Named(name)) => match name.as_str() {
            "disc" => ListNumbering::Disc,
            "circle" => ListNumbering::Circle,
            "square" => ListNumbering::Square,
            "decimal" | "decimal-leading-zero" => ListNumbering::Decimal,
            "lower-roman" => ListNumbering::LowerRoman,
            "upper-roman" => ListNumbering::UpperRoman,
            "lower-alpha" | "lower-latin" => ListNumbering::LowerAlpha,
            "upper-alpha" | "upper-latin" => ListNumbering::UpperAlpha,
            _ => ListNumbering::None,
        },
        _ => ListNumbering::None,
    }
}

fn scale(r: KRect) -> KRect {
    KRect::from_xywh(
        r.left() * PT_PER_PX,
        r.top() * PT_PER_PX,
        r.width() * PT_PER_PX,
        r.height() * PT_PER_PX,
    )
    .unwrap_or(r)
}

fn union(a: KRect, b: KRect) -> KRect {
    KRect::from_ltrb(
        a.left().min(b.left()),
        a.top().min(b.top()),
        a.right().max(b.right()),
        a.bottom().max(b.bottom()),
    )
    .unwrap_or(a)
}

/// A URL or text cut to 60 characters for messages.
fn shorten(url: &str) -> String {
    match url.char_indices().nth(60) {
        Some((i, _)) => format!("{}...", &url[..i]),
        None => url.to_owned(),
    }
}
