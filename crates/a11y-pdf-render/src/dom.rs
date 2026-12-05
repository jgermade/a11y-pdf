//! Arena DOM built by `html5ever`.
//!
//! HTML is parsed with scripting disabled: `<script>` is inert and the content of
//! `<noscript>` is parsed as markup, as the renderer does not run JavaScript.

use std::borrow::Cow;
use std::cell::{Ref, RefCell};

use html5ever::interface::{ElementFlags, NodeOrText, QuirksMode, TreeSink};
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::{Attribute, ParseOpts, QualName, ns};

/// Index of a node in a [`Document`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub usize);

/// What a node is.
#[derive(Debug, Clone)]
pub enum NodeData {
    /// The document node, always [`Document::ROOT`].
    Document,
    /// `<!DOCTYPE>`.
    Doctype,
    /// An element.
    Element(Element),
    /// Character data.
    Text(String),
    /// A comment.
    Comment,
    /// A processing instruction.
    ProcessingInstruction,
}

/// An element's name and attributes.
#[derive(Debug, Clone)]
pub struct Element {
    /// Namespace and local name.
    pub name: QualName,
    /// Attributes in source order.
    pub attrs: Vec<Attribute>,
    /// For `<template>`, the document fragment holding its contents.
    pub template_contents: Option<NodeId>,
}

impl Element {
    /// The value of an attribute without namespace.
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|a| a.name.ns == ns!() && &*a.name.local == name)
            .map(|a| &*a.value)
    }

    /// Whether this is an HTML element with the given local name.
    pub fn is_html(&self, local: &str) -> bool {
        self.name.ns == ns!(html) && &*self.name.local == local
    }
}

/// A node and its links to the rest of the tree.
#[derive(Debug, Clone)]
pub struct Node {
    /// Parent node.
    pub parent: Option<NodeId>,
    /// Previous sibling.
    pub prev_sibling: Option<NodeId>,
    /// Next sibling.
    pub next_sibling: Option<NodeId>,
    /// First child.
    pub first_child: Option<NodeId>,
    /// Last child.
    pub last_child: Option<NodeId>,
    /// What the node is.
    pub data: NodeData,
}

/// A parsed HTML document.
#[derive(Debug, Clone)]
pub struct Document {
    nodes: Vec<Node>,
    /// The quirks mode the parser chose from the doctype.
    pub quirks_mode: QuirksMode,
    /// Parse errors reported by `html5ever`.
    pub errors: Vec<String>,
}

impl Document {
    /// The document node.
    pub const ROOT: NodeId = NodeId(0);

    /// Parses an HTML document with scripting disabled.
    pub fn parse(html: &str) -> Document {
        let mut opts = ParseOpts::default();
        opts.tree_builder.scripting_enabled = false;
        html5ever::parse_document(Sink::default(), opts).one(html)
    }

    /// A node by id.
    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.0]
    }

    /// The number of nodes, including detached ones.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Whether the document has no nodes besides the root.
    pub fn is_empty(&self) -> bool {
        self.nodes.len() <= 1
    }

    /// The element data of a node, if it is an element.
    pub fn element(&self, id: NodeId) -> Option<&Element> {
        match &self.nodes[id.0].data {
            NodeData::Element(e) => Some(e),
            _ => None,
        }
    }

    /// The children of a node, in order.
    pub fn children(&self, id: NodeId) -> Children<'_> {
        Children {
            doc: self,
            next: self.nodes[id.0].first_child,
        }
    }

    /// The element children of a node, in order.
    pub fn element_children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.children(id).filter(|&c| self.element(c).is_some())
    }

    /// The node and its descendants in document order.
    pub fn descendants(&self, id: NodeId) -> Descendants<'_> {
        Descendants {
            doc: self,
            root: id,
            next: Some(id),
        }
    }

    /// The root element (`<html>`), if any.
    pub fn document_element(&self) -> Option<NodeId> {
        self.element_children(Self::ROOT).next()
    }

    /// The first descendant HTML element with the given local name.
    pub fn find_html(&self, local: &str) -> Option<NodeId> {
        self.descendants(Self::ROOT)
            .find(|&n| self.element(n).is_some_and(|e| e.is_html(local)))
    }

    /// The concatenated text of a node's descendants.
    pub fn text_content(&self, id: NodeId) -> String {
        let mut out = String::new();
        for n in self.descendants(id) {
            if let NodeData::Text(t) = &self.nodes[n.0].data {
                out.push_str(t);
            }
        }
        out
    }

    /// The subtree of an element as an XML document, for foreign content such as an
    /// inline `<svg>`: namespaces are declared on the root, text and attributes escaped.
    /// `root_style` is appended to the root's `style` attribute.
    pub fn to_xml(&self, id: NodeId, root_style: &str) -> String {
        let mut out = String::new();
        self.write_xml(id, true, root_style, &mut out);
        out
    }

    fn write_xml(&self, id: NodeId, root: bool, root_style: &str, out: &mut String) {
        fn escape(s: &str, out: &mut String) {
            for c in s.chars() {
                match c {
                    '&' => out.push_str("&amp;"),
                    '<' => out.push_str("&lt;"),
                    '>' => out.push_str("&gt;"),
                    '"' => out.push_str("&quot;"),
                    _ => out.push(c),
                }
            }
        }
        match &self.nodes[id.0].data {
            NodeData::Text(t) => escape(t, out),
            NodeData::Element(e) => {
                let name = &*e.name.local;
                out.push('<');
                out.push_str(name);
                if root {
                    out.push_str(" xmlns=\"");
                    escape(&e.name.ns, out);
                    out.push_str("\" xmlns:xlink=\"http://www.w3.org/1999/xlink\"");
                }
                let mut style = None;
                for a in &e.attrs {
                    if root && a.name.ns == ns!() && &*a.name.local == "style" {
                        style = Some(&*a.value);
                        continue;
                    }
                    if root && a.name.ns == ns!() && &*a.name.local == "xmlns" {
                        continue;
                    }
                    if a.name.ns == ns!(xmlns) {
                        continue;
                    }
                    out.push(' ');
                    if a.name.ns == ns!(xlink) {
                        out.push_str("xlink:");
                    } else if a.name.ns == ns!(xml) {
                        out.push_str("xml:");
                    }
                    out.push_str(&a.name.local);
                    out.push_str("=\"");
                    escape(&a.value, out);
                    out.push('"');
                }
                if root && (style.is_some() || !root_style.is_empty()) {
                    out.push_str(" style=\"");
                    escape(root_style, out);
                    if let Some(style) = style {
                        out.push(';');
                        escape(style, out);
                    }
                    out.push('"');
                }
                out.push('>');
                for c in self.children(id) {
                    self.write_xml(c, false, root_style, out);
                }
                out.push_str("</");
                out.push_str(name);
                out.push('>');
            }
            _ => {}
        }
    }
}

/// Iterator over a node's children.
pub struct Children<'a> {
    doc: &'a Document,
    next: Option<NodeId>,
}

impl Iterator for Children<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        let id = self.next?;
        self.next = self.doc.nodes[id.0].next_sibling;
        Some(id)
    }
}

/// Iterator over a subtree in document order.
pub struct Descendants<'a> {
    doc: &'a Document,
    root: NodeId,
    next: Option<NodeId>,
}

impl Iterator for Descendants<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        let id = self.next?;
        let node = &self.doc.nodes[id.0];
        self.next = if let Some(c) = node.first_child {
            Some(c)
        } else {
            let mut cur = id;
            loop {
                if cur == self.root {
                    break None;
                }
                let n = &self.doc.nodes[cur.0];
                if let Some(s) = n.next_sibling {
                    break Some(s);
                }
                match n.parent {
                    Some(p) => cur = p,
                    None => break None,
                }
            }
        };
        Some(id)
    }
}

/// `html5ever` tree sink writing into the arena.
struct Sink {
    nodes: RefCell<Vec<Node>>,
    quirks_mode: RefCell<QuirksMode>,
    errors: RefCell<Vec<String>>,
}

impl Default for Sink {
    fn default() -> Self {
        Sink {
            nodes: RefCell::new(vec![new_node(NodeData::Document)]),
            quirks_mode: RefCell::new(QuirksMode::NoQuirks),
            errors: RefCell::new(Vec::new()),
        }
    }
}

fn new_node(data: NodeData) -> Node {
    Node {
        parent: None,
        prev_sibling: None,
        next_sibling: None,
        first_child: None,
        last_child: None,
        data,
    }
}

impl Sink {
    fn push(&self, data: NodeData) -> NodeId {
        let mut nodes = self.nodes.borrow_mut();
        nodes.push(new_node(data));
        NodeId(nodes.len() - 1)
    }

    fn detach(&self, id: NodeId) {
        let mut nodes = self.nodes.borrow_mut();
        let (parent, prev, next) = {
            let n = &nodes[id.0];
            (n.parent, n.prev_sibling, n.next_sibling)
        };
        let Some(parent) = parent else { return };
        match prev {
            Some(p) => nodes[p.0].next_sibling = next,
            None => nodes[parent.0].first_child = next,
        }
        match next {
            Some(n) => nodes[n.0].prev_sibling = prev,
            None => nodes[parent.0].last_child = prev,
        }
        let n = &mut nodes[id.0];
        n.parent = None;
        n.prev_sibling = None;
        n.next_sibling = None;
    }

    fn append_node(&self, parent: NodeId, child: NodeId) {
        self.detach(child);
        let mut nodes = self.nodes.borrow_mut();
        let last = nodes[parent.0].last_child;
        nodes[child.0].parent = Some(parent);
        nodes[child.0].prev_sibling = last;
        match last {
            Some(l) => nodes[l.0].next_sibling = Some(child),
            None => nodes[parent.0].first_child = Some(child),
        }
        nodes[parent.0].last_child = Some(child);
    }

    fn insert_before(&self, sibling: NodeId, child: NodeId) {
        self.detach(child);
        let mut nodes = self.nodes.borrow_mut();
        let parent = nodes[sibling.0].parent.expect("sibling has a parent");
        let prev = nodes[sibling.0].prev_sibling;
        nodes[child.0].parent = Some(parent);
        nodes[child.0].prev_sibling = prev;
        nodes[child.0].next_sibling = Some(sibling);
        nodes[sibling.0].prev_sibling = Some(child);
        match prev {
            Some(p) => nodes[p.0].next_sibling = Some(child),
            None => nodes[parent.0].first_child = Some(child),
        }
    }

    /// Appends text, merging it into a preceding text node as the HTML spec requires.
    fn append_text(&self, parent: NodeId, text: &str) {
        let last = self.nodes.borrow()[parent.0].last_child;
        if let Some(l) = last
            && let NodeData::Text(t) = &mut self.nodes.borrow_mut()[l.0].data
        {
            t.push_str(text);
            return;
        }
        let id = self.push(NodeData::Text(text.to_owned()));
        self.append_node(parent, id);
    }

    fn insert_text_before(&self, sibling: NodeId, text: &str) {
        let prev = self.nodes.borrow()[sibling.0].prev_sibling;
        if let Some(p) = prev
            && let NodeData::Text(t) = &mut self.nodes.borrow_mut()[p.0].data
        {
            t.push_str(text);
            return;
        }
        let id = self.push(NodeData::Text(text.to_owned()));
        self.insert_before(sibling, id);
    }
}

impl TreeSink for Sink {
    type Handle = NodeId;
    type Output = Document;
    type ElemName<'a> = Ref<'a, QualName>;

    fn finish(self) -> Document {
        Document {
            nodes: self.nodes.into_inner(),
            quirks_mode: self.quirks_mode.into_inner(),
            errors: self.errors.into_inner(),
        }
    }

    fn parse_error(&self, msg: Cow<'static, str>) {
        self.errors.borrow_mut().push(msg.into_owned());
    }

    fn get_document(&self) -> NodeId {
        Document::ROOT
    }

    fn elem_name<'a>(&'a self, target: &'a NodeId) -> Ref<'a, QualName> {
        Ref::map(self.nodes.borrow(), |nodes| match &nodes[target.0].data {
            NodeData::Element(e) => &e.name,
            _ => panic!("not an element"),
        })
    }

    fn create_element(&self, name: QualName, attrs: Vec<Attribute>, flags: ElementFlags) -> NodeId {
        let template_contents = flags.template.then(|| self.push(NodeData::Document));
        self.push(NodeData::Element(Element {
            name,
            attrs,
            template_contents,
        }))
    }

    fn create_comment(&self, _text: StrTendril) -> NodeId {
        self.push(NodeData::Comment)
    }

    fn create_pi(&self, _target: StrTendril, _data: StrTendril) -> NodeId {
        self.push(NodeData::ProcessingInstruction)
    }

    fn append(&self, parent: &NodeId, child: NodeOrText<NodeId>) {
        match child {
            NodeOrText::AppendNode(n) => self.append_node(*parent, n),
            NodeOrText::AppendText(t) => self.append_text(*parent, &t),
        }
    }

    fn append_based_on_parent_node(
        &self,
        element: &NodeId,
        prev_element: &NodeId,
        child: NodeOrText<NodeId>,
    ) {
        if self.nodes.borrow()[element.0].parent.is_some() {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(
        &self,
        _name: StrTendril,
        _public: StrTendril,
        _system: StrTendril,
    ) {
        let id = self.push(NodeData::Doctype);
        self.append_node(Document::ROOT, id);
    }

    fn get_template_contents(&self, target: &NodeId) -> NodeId {
        match &self.nodes.borrow()[target.0].data {
            NodeData::Element(Element {
                template_contents: Some(c),
                ..
            }) => *c,
            _ => panic!("not a template"),
        }
    }

    fn same_node(&self, x: &NodeId, y: &NodeId) -> bool {
        x == y
    }

    fn set_quirks_mode(&self, mode: QuirksMode) {
        *self.quirks_mode.borrow_mut() = mode;
    }

    fn append_before_sibling(&self, sibling: &NodeId, new_node: NodeOrText<NodeId>) {
        match new_node {
            NodeOrText::AppendNode(n) => self.insert_before(*sibling, n),
            NodeOrText::AppendText(t) => self.insert_text_before(*sibling, &t),
        }
    }

    fn add_attrs_if_missing(&self, target: &NodeId, attrs: Vec<Attribute>) {
        if let NodeData::Element(e) = &mut self.nodes.borrow_mut()[target.0].data {
            for a in attrs {
                if !e.attrs.iter().any(|b| b.name == a.name) {
                    e.attrs.push(a);
                }
            }
        }
    }

    fn remove_from_parent(&self, target: &NodeId) {
        self.detach(*target);
    }

    fn reparent_children(&self, node: &NodeId, new_parent: &NodeId) {
        let children: Vec<NodeId> = {
            let nodes = self.nodes.borrow();
            let mut out = Vec::new();
            let mut c = nodes[node.0].first_child;
            while let Some(id) = c {
                out.push(id);
                c = nodes[id.0].next_sibling;
            }
            out
        };
        for c in children {
            self.append_node(*new_parent, c);
        }
    }
}
