//! Arena DOM built by `html5ever`.
//!
//! HTML is parsed with scripting disabled: `<script>` is inert and the content of
//! `<noscript>` is parsed as markup, as the renderer does not run JavaScript by
//! default. When scripts are run (the `scripts` feature), the document is parsed
//! with scripting enabled and changed through the methods that edit the tree.

use std::borrow::Cow;
use std::cell::{Ref, RefCell};
use std::collections::HashMap;

use html5ever::interface::{ElementFlags, NodeOrText, QuirksMode, TreeSink};
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::{Attribute, LocalName, Namespace, ParseOpts, Prefix, QualName, ns};

/// How deep a node can be in a document (edges from the document node). Deeper
/// content would overflow the stack of the recursive styling, layout and painting.
/// As in browsers' parsers (Blink caps at 512), the parser attaches what would be
/// deeper to the ancestor at this depth instead; insertions that would go deeper
/// fail.
///
/// 256 on `wasm32`: there is no growing the stack there (no `stacker`), and each
/// level also takes room on the stack of the engine that runs the module, which a page
/// cannot enlarge (V8 gives about 1 MB; nested grids need some 2.4 KB of it a level).
pub const MAX_DEPTH: usize = if cfg!(target_arch = "wasm32") {
    256
} else {
    512
};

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
    /// A comment, with its text.
    Comment(String),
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
    /// The shadow root attached to the element, if any (a node like a document
    /// fragment, outside the element's children).
    pub shadow_root: Option<NodeId>,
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

/// A shadow root: its host and whether it is open (`mode: "open"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shadow {
    /// The element the shadow root is attached to.
    pub host: NodeId,
    /// Whether scripts outside can reach it (`element.shadowRoot`).
    pub open: bool,
}

/// The flat tree (CSS Scoping 1, section 2.1) where it differs from the node tree:
/// a shadow host shows its shadow root's children instead of its own, and a slot the
/// nodes assigned to it (its own children when none are). Light children of a host
/// that no slot takes are not in it.
#[derive(Debug, Clone, Default)]
pub struct FlatTree {
    /// The flat children of shadow hosts and slots.
    children: HashMap<NodeId, Vec<NodeId>>,
    /// The flat parent of nodes whose parent differs (`None`: not in the flat tree).
    parent: HashMap<NodeId, Option<NodeId>>,
    /// The slot each slotted node is assigned to.
    slot: HashMap<NodeId, NodeId>,
}

/// A parsed HTML document.
#[derive(Debug, Clone)]
pub struct Document {
    nodes: Vec<Node>,
    /// The quirks mode the parser chose from the doctype.
    pub quirks_mode: QuirksMode,
    /// Parse errors reported by `html5ever`.
    pub errors: Vec<String>,
    /// The shadow roots, by root node.
    shadows: HashMap<NodeId, Shadow>,
    /// The flat tree, once computed ([`Document::update_flat_tree`]); changes to the
    /// tree drop it.
    flat: Option<FlatTree>,
}

impl Document {
    /// The document node.
    pub const ROOT: NodeId = NodeId(0);

    /// Parses an HTML document with scripting disabled.
    pub fn parse(html: &str) -> Document {
        Self::parse_with_scripting(html, false)
    }

    /// Parses an HTML document; with `scripting`, the content of `<noscript>` is text.
    pub fn parse_with_scripting(html: &str, scripting: bool) -> Document {
        let mut opts = ParseOpts::default();
        opts.tree_builder.scripting_enabled = scripting;
        let sink = Sink {
            declarative_shadow: true,
            ..Sink::default()
        };
        html5ever::parse_document(sink, opts).one(html)
    }

    /// Parses `html` as the content of an element named `context` (as `innerHTML`
    /// does) into new nodes of this document, detached; returns them.
    pub fn parse_fragment(&mut self, context: &QualName, html: &str) -> Vec<NodeId> {
        let mut opts = ParseOpts::default();
        opts.tree_builder.scripting_enabled = true;
        let fragment: Document =
            html5ever::parse_fragment(Sink::default(), opts, context.clone(), Vec::new(), false)
                .one(html);
        // The parser puts the content in an `<html>` element under the root.
        let Some(html) = fragment.document_element() else {
            return Vec::new();
        };
        let children: Vec<NodeId> = fragment.children(html).collect();
        children
            .into_iter()
            .map(|c| self.import(&fragment, c))
            .collect()
    }

    /// A copy of node `id` of `other` and its descendants in this document, detached.
    pub fn import(&mut self, other: &Document, id: NodeId) -> NodeId {
        let (data, contents) = shallow_copy(&other.nodes[id.0].data);
        let copy = self.push(data);
        if let Some(c) = contents {
            let c = self.import(other, c);
            self.set_template_contents(copy, c);
        }
        let children: Vec<NodeId> = other.children(id).collect();
        for c in children {
            let c = self.import(other, c);
            self.append_child(copy, c);
        }
        copy
    }

    /// A copy of node `id` (with its descendants when `deep`), detached.
    pub fn clone_node(&mut self, id: NodeId, deep: bool) -> NodeId {
        let (data, contents) = shallow_copy(&self.nodes[id.0].data);
        let copy = self.push(data);
        if deep {
            if let Some(c) = contents {
                let c = self.clone_node(c, true);
                self.set_template_contents(copy, c);
            }
            let children: Vec<NodeId> = self.children(id).collect();
            for c in children {
                let c = self.clone_node(c, true);
                self.append_child(copy, c);
            }
        }
        copy
    }

    fn push(&mut self, data: NodeData) -> NodeId {
        self.nodes.push(new_node(data));
        NodeId(self.nodes.len() - 1)
    }

    /// A new HTML element, detached.
    pub fn create_element(&mut self, local: &str) -> NodeId {
        self.create_element_ns(&ns!(html), local)
    }

    /// A new element in namespace `ns` (empty for none), detached. `name` may have a
    /// prefix (`svg:rect`); HTML names are lowercased.
    pub fn create_element_ns(&mut self, ns: &Namespace, name: &str) -> NodeId {
        let (prefix, local) = split_qualified(name);
        let local = if *ns == ns!(html) {
            Cow::Owned(local.to_ascii_lowercase())
        } else {
            Cow::Borrowed(local)
        };
        let name = QualName::new(
            prefix.map(Prefix::from),
            ns.clone(),
            LocalName::from(&*local),
        );
        self.push(NodeData::Element(Element {
            name,
            attrs: Vec::new(),
            template_contents: None,
            shadow_root: None,
        }))
    }

    /// The contents of a `<template>` element (made on first use for one created by
    /// a script); `None` for other nodes.
    pub fn template_contents(&mut self, id: NodeId) -> Option<NodeId> {
        let e = self.element(id)?;
        if let Some(c) = e.template_contents {
            return Some(c);
        }
        if !e.is_html("template") {
            return None;
        }
        let c = self.push(NodeData::Document);
        self.set_template_contents(id, c);
        Some(c)
    }

    fn set_template_contents(&mut self, id: NodeId, contents: NodeId) {
        if let NodeData::Element(e) = &mut self.nodes[id.0].data {
            e.template_contents = Some(contents);
        }
    }

    /// Parses a whole HTML document into a new document node of this document
    /// (detached, holding the parsed doctype and root element); returns it.
    pub fn parse_into(&mut self, html: &str) -> NodeId {
        let other = Document::parse_with_scripting(html, true);
        let root = self.push(NodeData::Document);
        let children: Vec<NodeId> = other.children(Document::ROOT).collect();
        for c in children {
            let c = self.import(&other, c);
            self.append_child(root, c);
        }
        root
    }

    /// A new text node, detached.
    pub fn create_text(&mut self, text: &str) -> NodeId {
        self.push(NodeData::Text(text.to_owned()))
    }

    /// A new document fragment (a node like the document node), detached.
    pub fn create_fragment(&mut self) -> NodeId {
        self.push(NodeData::Document)
    }

    /// A new comment node, detached.
    pub fn create_comment(&mut self, text: &str) -> NodeId {
        self.push(NodeData::Comment(text.to_owned()))
    }

    /// Whether `ancestor` is `id` or one of its ancestors.
    pub fn is_inclusive_ancestor(&self, ancestor: NodeId, id: NodeId) -> bool {
        let mut cur = Some(id);
        while let Some(c) = cur {
            if c == ancestor {
                return true;
            }
            cur = self.nodes[c.0].parent;
        }
        false
    }

    /// Moves `child` to the end of `parent`'s children; returns false (and changes
    /// nothing) when that is not allowed: a node inside itself, a node that cannot
    /// hold children or be held, or a tree deeper than [`MAX_DEPTH`].
    pub fn append_child(&mut self, parent: NodeId, child: NodeId) -> bool {
        if !self.can_insert(parent, child) {
            return false;
        }
        append_node(&mut self.nodes, parent, child);
        self.flat = None;
        true
    }

    /// Whether `child` can become a child of `parent` (DOM, "ensure pre-insertion
    /// validity", and [`MAX_DEPTH`]).
    fn can_insert(&self, parent: NodeId, child: NodeId) -> bool {
        if self.is_inclusive_ancestor(child, parent) || child == Document::ROOT {
            return false;
        }
        let kinds = match (&self.nodes[parent.0].data, &self.nodes[child.0].data) {
            (_, NodeData::Document) => false,
            (NodeData::Document, NodeData::Text(_)) => parent != Document::ROOT,
            // The document holds one element.
            (NodeData::Document, NodeData::Element(_)) if parent == Document::ROOT => !self
                .children(parent)
                .any(|c| c != child && self.element(c).is_some()),
            (NodeData::Document, _) => true,
            (NodeData::Element(_), NodeData::Doctype) => false,
            (NodeData::Element(_), _) => true,
            _ => false,
        };
        kinds && depth(&self.nodes, parent) + 1 + self.height(child) <= MAX_DEPTH
    }

    /// How many levels the subtree of `id` has below it (0 for a leaf).
    fn height(&self, id: NodeId) -> usize {
        let mut max = 0;
        let mut stack = vec![(id, 0)];
        while let Some((n, level)) = stack.pop() {
            max = max.max(level);
            stack.extend(self.children(n).map(|c| (c, level + 1)));
        }
        max
    }

    /// Drops the nodes added after the document had `len` nodes. None of the older
    /// nodes may link to them (they were made and not inserted yet).
    #[cfg(feature = "scripts")]
    pub(crate) fn truncate(&mut self, len: usize) {
        self.nodes.truncate(len.max(1));
    }

    /// Moves `child` before `reference`, a child of `parent` (at the end without
    /// one); returns false (and changes nothing) when that is not possible.
    pub fn insert_before(
        &mut self,
        parent: NodeId,
        child: NodeId,
        reference: Option<NodeId>,
    ) -> bool {
        match reference {
            None => self.append_child(parent, child),
            Some(r) if r == child => true,
            Some(r) => {
                if self.nodes[r.0].parent != Some(parent) || !self.can_insert(parent, child) {
                    return false;
                }
                insert_before(&mut self.nodes, r, child);
                self.flat = None;
                true
            }
        }
    }

    /// Takes a node out of its parent.
    pub fn remove(&mut self, id: NodeId) {
        detach(&mut self.nodes, id);
        self.flat = None;
    }

    /// Sets the data of a text or comment node.
    pub fn set_text(&mut self, id: NodeId, text: &str) {
        if let NodeData::Text(t) | NodeData::Comment(t) = &mut self.nodes[id.0].data {
            *t = text.to_owned();
        }
    }

    /// The value of the first attribute with the qualified name `name`
    /// (`prefix:local`, or `local` without prefix).
    pub fn attr_qualified(&self, id: NodeId, name: &str) -> Option<&str> {
        let e = self.element(id)?;
        e.attrs
            .iter()
            .find(|a| qualified(&a.name) == name)
            .map(|a| &*a.value)
    }

    /// Sets the first attribute with the qualified name `name`, or adds one without
    /// namespace (as `setAttribute` does).
    pub fn set_attr_qualified(&mut self, id: NodeId, name: &str, value: &str) {
        self.flat = None;
        if let NodeData::Element(e) = &mut self.nodes[id.0].data {
            match e.attrs.iter_mut().find(|a| qualified(&a.name) == name) {
                Some(a) => a.value = value.into(),
                None => e.attrs.push(Attribute {
                    name: QualName::new(None, ns!(), LocalName::from(name)),
                    value: value.into(),
                }),
            }
        }
    }

    /// Removes the first attribute with the qualified name `name`.
    pub fn remove_attr_qualified(&mut self, id: NodeId, name: &str) {
        self.flat = None;
        if let NodeData::Element(e) = &mut self.nodes[id.0].data
            && let Some(i) = e.attrs.iter().position(|a| qualified(&a.name) == name)
        {
            e.attrs.remove(i);
        }
    }

    /// The value of the attribute `local` in namespace `ns` (empty for none).
    pub fn attr_ns(&self, id: NodeId, ns: &Namespace, local: &str) -> Option<&str> {
        let e = self.element(id)?;
        e.attrs
            .iter()
            .find(|a| a.name.ns == *ns && &*a.name.local == local)
            .map(|a| &*a.value)
    }

    /// Sets the attribute named `name` (`prefix:local` or `local`) in namespace `ns`.
    pub fn set_attr_ns(&mut self, id: NodeId, ns: &Namespace, name: &str, value: &str) {
        self.flat = None;
        let (prefix, local) = split_qualified(name);
        if let NodeData::Element(e) = &mut self.nodes[id.0].data {
            match e
                .attrs
                .iter_mut()
                .find(|a| a.name.ns == *ns && &*a.name.local == local)
            {
                Some(a) => a.value = value.into(),
                None => e.attrs.push(Attribute {
                    name: QualName::new(
                        prefix.map(Prefix::from),
                        ns.clone(),
                        LocalName::from(local),
                    ),
                    value: value.into(),
                }),
            }
        }
    }

    /// Removes the attribute `local` in namespace `ns`.
    pub fn remove_attr_ns(&mut self, id: NodeId, ns: &Namespace, local: &str) {
        self.flat = None;
        if let NodeData::Element(e) = &mut self.nodes[id.0].data {
            e.attrs
                .retain(|a| !(a.name.ns == *ns && &*a.name.local == local));
        }
    }

    /// Replaces the children of a node with one text node (none for empty text), as
    /// setting `textContent` does.
    pub fn set_text_content(&mut self, id: NodeId, text: &str) {
        if let NodeData::Text(t) = &mut self.nodes[id.0].data {
            *t = text.to_owned();
            return;
        }
        let children: Vec<NodeId> = self.children(id).collect();
        for c in children {
            self.remove(c);
        }
        if !text.is_empty() {
            let t = self.create_text(text);
            self.append_child(id, t);
        }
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

    /// Attaches a new, empty shadow root to `host` (DOM, `attachShadow()`); `None`
    /// when the element cannot host one or already has one.
    pub fn attach_shadow(&mut self, host: NodeId, open: bool) -> Option<NodeId> {
        let e = self.element(host)?;
        if e.shadow_root.is_some() || !can_host_shadow(e) {
            return None;
        }
        let root = self.push(NodeData::Document);
        if let NodeData::Element(e) = &mut self.nodes[host.0].data {
            e.shadow_root = Some(root);
        }
        self.shadows.insert(root, Shadow { host, open });
        self.flat = None;
        Some(root)
    }

    /// The shadow root attached to an element.
    pub fn shadow_root(&self, host: NodeId) -> Option<NodeId> {
        self.element(host)?.shadow_root
    }

    /// The host and mode of a shadow root; `None` for other nodes.
    pub fn shadow(&self, root: NodeId) -> Option<Shadow> {
        self.shadows.get(&root).copied()
    }

    /// Whether the document has shadow roots.
    pub fn has_shadow_roots(&self) -> bool {
        !self.shadows.is_empty()
    }

    /// The shadow roots whose hosts are in the document (also inside other shadow
    /// trees), in the order of their hosts in the flat tree.
    pub fn shadow_roots(&self) -> Vec<NodeId> {
        let mut out = Vec::new();
        if self.shadows.is_empty() {
            return out;
        }
        let mut stack = vec![Self::ROOT];
        while let Some(scope) = stack.pop() {
            for n in self.descendants(scope) {
                if let Some(r) = self.element(n).and_then(|e| e.shadow_root) {
                    out.push(r);
                    stack.push(r);
                }
            }
        }
        out
    }

    /// The root of the node tree `id` is in: the document node, a shadow root, or a
    /// detached node.
    pub fn tree_root(&self, id: NodeId) -> NodeId {
        let mut cur = id;
        while let Some(p) = self.nodes[cur.0].parent {
            cur = p;
        }
        cur
    }

    /// The host of the shadow tree `id` is in, if it is in one.
    pub fn containing_shadow_host(&self, id: NodeId) -> Option<NodeId> {
        if self.shadows.is_empty() {
            return None;
        }
        self.shadow(self.tree_root(id)).map(|s| s.host)
    }

    /// Computes the flat tree, after the last change to the document.
    pub fn update_flat_tree(&mut self) {
        if self.flat.is_none() && !self.shadows.is_empty() {
            self.flat = Some(self.build_flat_tree());
        }
    }

    /// The slot `id` is assigned to, in the flat tree last computed.
    pub fn assigned_slot(&self, id: NodeId) -> Option<NodeId> {
        self.flat.as_ref()?.slot.get(&id).copied()
    }

    /// The nodes assigned to a slot (not its fallback children), in the flat tree last
    /// computed.
    pub fn assigned_nodes(&self, slot: NodeId) -> Vec<NodeId> {
        let Some(flat) = &self.flat else {
            return Vec::new();
        };
        let mut out: Vec<NodeId> = flat
            .slot
            .iter()
            .filter(|&(_, s)| *s == slot)
            .map(|(&n, _)| n)
            .collect();
        out.sort_by_key(|n| self.index_in_parent(*n));
        out
    }

    fn index_in_parent(&self, id: NodeId) -> usize {
        let mut i = 0;
        let mut cur = self.nodes[id.0].prev_sibling;
        while let Some(p) = cur {
            i += 1;
            cur = self.nodes[p.0].prev_sibling;
        }
        i
    }

    /// The children of a node in the flat tree (the node tree's without shadow roots,
    /// or before [`Document::update_flat_tree`]).
    pub fn flat_children(&self, id: NodeId) -> Vec<NodeId> {
        if let Some(c) = self.flat.as_ref().and_then(|f| f.children.get(&id)) {
            return c.clone();
        }
        self.children(id).collect()
    }

    /// The parent of a node in the flat tree.
    pub fn flat_parent(&self, id: NodeId) -> Option<NodeId> {
        if let Some(&p) = self.flat.as_ref().and_then(|f| f.parent.get(&id)) {
            return p;
        }
        self.nodes[id.0].parent
    }

    /// Whether a node is in the flat tree of the document (light children of a host
    /// that no slot takes, and template contents, are not).
    pub fn in_flat_tree(&self, id: NodeId) -> bool {
        let mut cur = id;
        loop {
            match self.flat_parent(cur) {
                Some(p) => cur = p,
                None => return cur == Self::ROOT,
            }
        }
    }

    /// The node and its descendants in the flat tree, in order.
    pub fn flat_descendants(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack = vec![id];
        while let Some(n) = stack.pop() {
            out.push(n);
            let kids = self.flat_children(n);
            stack.extend(kids.into_iter().rev());
        }
        out
    }

    fn build_flat_tree(&self) -> FlatTree {
        let mut flat = FlatTree::default();
        for (&root, shadow) in &self.shadows {
            let host = shadow.host;
            // Only roots still attached to their host count.
            if self.shadow_root(host) != Some(root) {
                continue;
            }
            // The slots of the shadow tree, in tree order; the first of each name.
            let mut slots: Vec<(String, NodeId)> = Vec::new();
            for n in self.descendants(root) {
                if let Some(e) = self.element(n)
                    && e.is_html("slot")
                {
                    let name = e.attr("name").unwrap_or("").to_owned();
                    if !slots.iter().any(|(s, _)| *s == name) {
                        slots.push((name, n));
                    }
                }
            }
            let mut assigned: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
            for c in self.children(host) {
                let name = match &self.nodes[c.0].data {
                    NodeData::Element(e) => e.attr("slot").unwrap_or(""),
                    NodeData::Text(_) => "",
                    _ => {
                        flat.parent.insert(c, None);
                        continue;
                    }
                };
                match slots.iter().find(|(s, _)| s == name) {
                    Some(&(_, slot)) => {
                        assigned.entry(slot).or_default().push(c);
                        flat.slot.insert(c, slot);
                        flat.parent.insert(c, Some(slot));
                    }
                    None => {
                        flat.parent.insert(c, None);
                    }
                }
            }
            for (slot, nodes) in assigned {
                // The fallback content of a slot with assigned nodes is not shown.
                for c in self.children(slot) {
                    flat.parent.insert(c, None);
                }
                flat.children.insert(slot, nodes);
            }
            let kids: Vec<NodeId> = self.children(root).collect();
            for &c in &kids {
                flat.parent.insert(c, Some(host));
            }
            flat.children.insert(host, kids);
        }
        // Deeper than `MAX_DEPTH` in the flat tree (slotted content below deep slots,
        // nested shadow trees): left out, as the recursive layout could not take it.
        let mut stack = vec![(Self::ROOT, 0usize)];
        while let Some((n, level)) = stack.pop() {
            let kids = match flat.children.get(&n) {
                Some(c) => c.clone(),
                None => self.children(n).collect(),
            };
            if level >= MAX_DEPTH {
                for c in kids {
                    flat.parent.insert(c, None);
                    flat.slot.remove(&c);
                }
                flat.children.insert(n, Vec::new());
                continue;
            }
            stack.extend(kids.into_iter().map(|c| (c, level + 1)));
        }
        flat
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
    shadows: RefCell<HashMap<NodeId, Shadow>>,
    /// Whether `<template shadowrootmode>` attaches a shadow root (whole documents;
    /// not `innerHTML` or `DOMParser`, as in browsers).
    declarative_shadow: bool,
}

impl Default for Sink {
    fn default() -> Self {
        Sink {
            nodes: RefCell::new(vec![new_node(NodeData::Document)]),
            quirks_mode: RefCell::new(QuirksMode::NoQuirks),
            errors: RefCell::new(Vec::new()),
            shadows: RefCell::new(HashMap::new()),
            declarative_shadow: false,
        }
    }
}

/// The qualified name of an attribute or element: `prefix:local`, or `local`.
pub fn qualified(name: &QualName) -> Cow<'_, str> {
    match &name.prefix {
        Some(p) => Cow::Owned(format!("{p}:{}", name.local)),
        None => Cow::Borrowed(&name.local),
    }
}

/// Splits `prefix:local`; a name without a colon has no prefix.
fn split_qualified(name: &str) -> (Option<&str>, &str) {
    match name.split_once(':') {
        Some((p, l)) if !p.is_empty() && !l.is_empty() => (Some(p), l),
        _ => (None, name),
    }
}

/// A copy of a node's data, without links or template contents; the template
/// contents of the original, if any.
fn shallow_copy(data: &NodeData) -> (NodeData, Option<NodeId>) {
    match data {
        NodeData::Element(e) => (
            NodeData::Element(Element {
                name: e.name.clone(),
                attrs: e.attrs.clone(),
                template_contents: None,
                shadow_root: None,
            }),
            e.template_contents,
        ),
        d => (d.clone(), None),
    }
}

/// Whether an element can have a shadow root (DOM, `attachShadow()`): a custom
/// element name, or one of the HTML elements listed there.
fn can_host_shadow(e: &Element) -> bool {
    if e.name.ns != ns!(html) {
        return false;
    }
    let local = &*e.name.local;
    local.contains('-')
        || matches!(
            local,
            "article"
                | "aside"
                | "blockquote"
                | "body"
                | "div"
                | "footer"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "header"
                | "main"
                | "nav"
                | "p"
                | "section"
                | "span"
        )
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

/// Takes a node out of its parent.
fn detach(nodes: &mut [Node], id: NodeId) {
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

/// Moves `child` to the end of `parent`'s children.
/// How many edges separate `id` from the root of its tree.
fn depth(nodes: &[Node], id: NodeId) -> usize {
    let mut d = 0;
    let mut cur = nodes[id.0].parent;
    while let Some(p) = cur {
        d += 1;
        cur = nodes[p.0].parent;
    }
    d
}

/// `parent`, or its ancestor at depth `MAX_DEPTH - 1` when a child of `parent` would
/// be deeper than [`MAX_DEPTH`].
fn capped_parent(nodes: &[Node], parent: NodeId) -> NodeId {
    let over = (depth(nodes, parent) + 1).saturating_sub(MAX_DEPTH);
    let mut p = parent;
    for _ in 0..over {
        p = nodes[p.0].parent.unwrap_or(p);
    }
    p
}

fn append_node(nodes: &mut [Node], parent: NodeId, child: NodeId) {
    detach(nodes, child);
    let last = nodes[parent.0].last_child;
    nodes[child.0].parent = Some(parent);
    nodes[child.0].prev_sibling = last;
    match last {
        Some(l) => nodes[l.0].next_sibling = Some(child),
        None => nodes[parent.0].first_child = Some(child),
    }
    nodes[parent.0].last_child = Some(child);
}

/// Moves `child` before `sibling`, which has a parent.
fn insert_before(nodes: &mut [Node], sibling: NodeId, child: NodeId) {
    detach(nodes, child);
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

impl Sink {
    fn push(&self, data: NodeData) -> NodeId {
        let mut nodes = self.nodes.borrow_mut();
        nodes.push(new_node(data));
        NodeId(nodes.len() - 1)
    }

    fn detach(&self, id: NodeId) {
        detach(&mut self.nodes.borrow_mut(), id);
    }

    fn append_node(&self, parent: NodeId, child: NodeId) {
        append_node(&mut self.nodes.borrow_mut(), parent, child);
    }

    fn insert_before(&self, sibling: NodeId, child: NodeId) {
        insert_before(&mut self.nodes.borrow_mut(), sibling, child);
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
            shadows: self.shadows.into_inner(),
            flat: None,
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
            shadow_root: None,
        }))
    }

    fn create_comment(&self, text: StrTendril) -> NodeId {
        self.push(NodeData::Comment(text.to_string()))
    }

    fn create_pi(&self, _target: StrTendril, _data: StrTendril) -> NodeId {
        self.push(NodeData::ProcessingInstruction)
    }

    fn append(&self, parent: &NodeId, child: NodeOrText<NodeId>) {
        let capped = capped_parent(&self.nodes.borrow(), *parent);
        let parent = &capped;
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

    fn allow_declarative_shadow_roots(&self, _intended_parent: &NodeId) -> bool {
        self.declarative_shadow
    }

    /// `<template shadowrootmode>`: its contents become the shadow root of `host`
    /// (HTML, "attach a shadow root"); the template itself is not inserted.
    fn attach_declarative_shadow(
        &self,
        host: &NodeId,
        template: &NodeId,
        attrs: &[Attribute],
    ) -> bool {
        let open = match attrs
            .iter()
            .find(|a| a.name.ns == ns!() && &*a.name.local == "shadowrootmode")
            .map(|a| a.value.to_ascii_lowercase())
            .as_deref()
        {
            Some("open") => true,
            Some("closed") => false,
            _ => return false,
        };
        let mut nodes = self.nodes.borrow_mut();
        let contents = match &nodes[template.0].data {
            NodeData::Element(e) => e.template_contents,
            _ => None,
        };
        let (Some(root), NodeData::Element(e)) = (contents, &mut nodes[host.0].data) else {
            return false;
        };
        if e.shadow_root.is_some() || !can_host_shadow(e) {
            return false;
        }
        e.shadow_root = Some(root);
        self.shadows
            .borrow_mut()
            .insert(root, Shadow { host: *host, open });
        true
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
