//! Logical structure tree (ISO 32000-1, 14.7 and 14.8).

use std::collections::{BTreeMap, HashMap, HashSet};

use hayro_syntax::object::{Array, Dict, MaybeRef, Name, Object, String as PdfString};
use hayro_syntax::xref::XRef;

use crate::diagnostic::{Diagnostic, DiagnosticCode as Code};
use crate::objref::ObjRef;
use crate::text::decode_text_string;

/// Maximum nesting depth of structure elements before reading stops.
pub const MAX_DEPTH: usize = 512;
/// Maximum number of structure elements read.
pub const MAX_ELEMENTS: usize = 1_000_000;
const MAX_NUMBER_TREE_DEPTH: usize = 64;

/// Standard structure types of PDF 1.7 (ISO 32000-1, 14.8.4).
pub const STANDARD_TYPES: &[&str] = &[
    "Document",
    "Part",
    "Art",
    "Sect",
    "Div",
    "BlockQuote",
    "Caption",
    "TOC",
    "TOCI",
    "Index",
    "NonStruct",
    "Private",
    "P",
    "H",
    "H1",
    "H2",
    "H3",
    "H4",
    "H5",
    "H6",
    "L",
    "LI",
    "Lbl",
    "LBody",
    "Table",
    "TR",
    "TH",
    "TD",
    "THead",
    "TBody",
    "TFoot",
    "Span",
    "Quote",
    "Note",
    "Reference",
    "BibEntry",
    "Code",
    "Link",
    "Annot",
    "Ruby",
    "RB",
    "RT",
    "RP",
    "Warichu",
    "WT",
    "WP",
    "Figure",
    "Formula",
    "Form",
];

/// Whether `s` is a standard structure type of PDF 1.7.
pub fn is_standard_type(s: &str) -> bool {
    STANDARD_TYPES.contains(&s)
}

/// Index of an element in [`StructTree::elements`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ElemId(pub usize);

/// A child of a structure element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StructKid {
    /// A structure element.
    Elem(ElemId),
    /// Marked content, identified by its MCID. `stream` is set for content in a stream
    /// other than the page content (for example a form XObject).
    Mcid {
        /// Marked-content identifier.
        mcid: i64,
        /// Page the content is on.
        page: Option<ObjRef>,
        /// Content stream, if not the page's own.
        stream: Option<ObjRef>,
    },
    /// A whole object, such as an annotation (`OBJR`).
    Object {
        /// The referenced object.
        obj: Option<ObjRef>,
        /// Page the object is on.
        page: Option<ObjRef>,
    },
}

/// A structure element.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StructElem {
    /// Object reference, if the element is an indirect object.
    pub obj: Option<ObjRef>,
    /// Structure type as written (`/S`).
    pub raw_type: String,
    /// Standard type after role mapping, if it resolves to one.
    pub standard_type: Option<String>,
    /// Parent element (`None` for children of the structure tree root).
    pub parent: Option<ElemId>,
    /// Children in document order.
    pub kids: Vec<StructKid>,
    /// Page (`/Pg`), inherited from ancestors when absent.
    pub page: Option<ObjRef>,
    /// Alternate description (`/Alt`).
    pub alt: Option<String>,
    /// Replacement text (`/ActualText`).
    pub actual_text: Option<String>,
    /// Expansion of an abbreviation (`/E`).
    pub expansion: Option<String>,
    /// Language (`/Lang`).
    pub lang: Option<String>,
    /// Title (`/T`).
    pub title: Option<String>,
    /// Element identifier (`/ID`), as raw bytes.
    pub id: Option<Vec<u8>>,
    /// Whether the dictionary has the required `/P` (parent) entry.
    pub has_parent_entry: bool,
    /// `/Role` of a `PrintField` attribute object (`/A`), if any.
    pub print_field_role: Option<String>,
    /// Attributes with owner `Table` (from `/A` or attribute classes `/C`).
    pub table: TableAttributes,
    /// Whether a `Layout` attribute gives a `BBox` of four numbers (ISO 32000-1, 14.8.5.4.3).
    pub has_bbox: bool,
}

/// Table attributes of a structure element (ISO 32000-1, 14.8.5.7).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TableAttributes {
    /// `RowSpan`.
    pub row_span: Option<i64>,
    /// `ColSpan`.
    pub col_span: Option<i64>,
    /// `Scope` (`Row`, `Column` or `Both`).
    pub scope: Option<String>,
    /// `Headers`: IDs of the header cells, as raw bytes.
    pub headers: Vec<Vec<u8>>,
}

/// Value of a parent tree entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParentTreeValue {
    /// For a content stream (`StructParents`): the parent element of each MCID.
    Elems(Vec<Option<ObjRef>>),
    /// For an object (`StructParent`): its parent element.
    Elem(Option<ObjRef>),
}

/// Result of following the role map from a structure type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoleResolution {
    /// Resolves to this standard type.
    Standard(String),
    /// Ends at this non-standard type with no further mapping.
    NonStandard(String),
    /// The role map loops.
    Cycle,
}

/// The logical structure of a document.
#[derive(Debug, Clone, Default)]
pub struct StructTree {
    /// The `StructTreeRoot` object.
    pub root: Option<ObjRef>,
    /// All elements, in document (depth-first) order.
    pub elements: Vec<StructElem>,
    /// Children of the root, in order.
    pub top_level: Vec<StructKid>,
    /// `/RoleMap` entries.
    pub role_map: BTreeMap<String, String>,
    /// `/ParentTree` entries by key.
    pub parent_tree: BTreeMap<i64, ParentTreeValue>,
    /// `/ParentTreeNextKey`.
    pub parent_tree_next_key: Option<i64>,
    /// Problems found while reading.
    pub diagnostics: Vec<Diagnostic>,
    by_obj: HashMap<ObjRef, ElemId>,
}

impl StructTree {
    /// Returns an element.
    pub fn elem(&self, id: ElemId) -> &StructElem {
        &self.elements[id.0]
    }

    /// Finds the element stored in object `r`.
    pub fn by_obj(&self, r: ObjRef) -> Option<ElemId> {
        self.by_obj.get(&r).copied()
    }

    /// Follows the role map from `raw` until a standard type, an unmapped type or a loop.
    pub fn resolve_role(&self, raw: &str) -> RoleResolution {
        let mut current = raw;
        let mut seen = HashSet::new();
        loop {
            if is_standard_type(current) {
                return RoleResolution::Standard(current.to_string());
            }
            if !seen.insert(current) {
                return RoleResolution::Cycle;
            }
            match self.role_map.get(current) {
                Some(next) => current = next,
                None => return RoleResolution::NonStandard(current.to_string()),
            }
        }
    }

    /// Structure path from the top, for example `Document/Sect/P`.
    pub fn path(&self, id: ElemId) -> String {
        let mut parts = Vec::new();
        let mut cur = Some(id);
        while let Some(c) = cur {
            parts.push(self.elem(c).raw_type.as_str());
            cur = self.elem(c).parent;
        }
        parts.reverse();
        parts.join("/")
    }

    /// Reads the structure tree from a catalog. Returns `None` without `StructTreeRoot`.
    ///
    /// References are resolved through `xref` after checking for cycles: `hayro` drops
    /// self-referencing objects silently, and a checker must report them.
    pub(crate) fn read(catalog: &Dict<'_>, xref: &XRef) -> Option<Self> {
        let root: Dict<'_> = catalog.get(b"StructTreeRoot")?;
        let mut tree = StructTree {
            root: root.obj_id().map(ObjRef::from),
            parent_tree_next_key: root.get(b"ParentTreeNextKey"),
            ..Default::default()
        };
        if let Some(role_map) = root.get::<Dict<'_>>(b"RoleMap") {
            for key in role_map.keys() {
                if let Some(target) = role_map.get::<Name<'_>>(key.as_ref()) {
                    tree.role_map
                        .insert(key.as_str().to_string(), target.as_str().to_string());
                }
            }
        }
        if let Some(parent_tree) = root.get::<Dict<'_>>(b"ParentTree") {
            let mut visited = HashSet::new();
            tree.read_number_tree(
                &parent_tree,
                parent_tree.obj_id().map(ObjRef::from),
                xref,
                &mut visited,
                0,
            );
        }
        let mut class_map = HashMap::new();
        if let Some(classes) = root.get::<Dict<'_>>(b"ClassMap") {
            for key in classes.keys() {
                let mut attrs = Attrs::default();
                if let Some(o) = classes.get::<Object<'_>>(key.as_ref()) {
                    attrs.apply_object(o);
                }
                class_map.insert(key.as_str().to_string(), attrs);
            }
        }
        let mut reader = Reader {
            tree: &mut tree,
            xref,
            visited: HashSet::new(),
            class_map,
        };
        let top = reader.kids(&root, None, None, 0);
        tree.top_level = top;
        for i in 0..tree.elements.len() {
            if let RoleResolution::Standard(s) = tree.resolve_role(&tree.elements[i].raw_type) {
                tree.elements[i].standard_type = Some(s);
            }
        }
        Some(tree)
    }

    fn read_number_tree(
        &mut self,
        node: &Dict<'_>,
        node_ref: Option<ObjRef>,
        xref: &XRef,
        visited: &mut HashSet<ObjRef>,
        depth: usize,
    ) {
        if depth > MAX_NUMBER_TREE_DEPTH {
            self.diagnostics.push(Diagnostic::new(
                Code::LimitReached,
                "parent tree is nested too deeply",
            ));
            return;
        }
        if let Some(id) = node_ref
            && !visited.insert(id)
        {
            self.diagnostics.push(
                Diagnostic::new(
                    Code::ParentTreeInvalid,
                    format!("parent tree node {id} is reached twice"),
                )
                .object(id),
            );
            return;
        }
        let mut found = false;
        if let Some(nums) = node.get::<Array<'_>>(b"Nums") {
            found = true;
            let items: Vec<Object<'_>> = nums.iter::<Object<'_>>().collect();
            for pair in items.chunks(2) {
                let [Object::Number(key), value] = pair else {
                    self.diagnostics.push(Diagnostic::new(
                        Code::ParentTreeInvalid,
                        "malformed /Nums array in the parent tree",
                    ));
                    break;
                };
                let value = match value {
                    Object::Array(a) => ParentTreeValue::Elems(
                        a.iter::<Object<'_>>().map(|o| elem_ref(&o)).collect(),
                    ),
                    other => ParentTreeValue::Elem(elem_ref(other)),
                };
                self.parent_tree.insert(key.as_i64(), value);
            }
        }
        if let Some(kids) = node.get::<Array<'_>>(b"Kids") {
            found = true;
            for kid in kids.raw_iter() {
                match kid {
                    MaybeRef::Ref(r) => {
                        let r = ObjRef::from(r);
                        if visited.contains(&r) {
                            self.diagnostics.push(
                                Diagnostic::new(
                                    Code::ParentTreeInvalid,
                                    format!("parent tree node {r} is reached twice"),
                                )
                                .object(r),
                            );
                        } else if let Some(d) = xref.get::<Dict<'_>>(r.to_hayro()) {
                            self.read_number_tree(&d, Some(r), xref, visited, depth + 1);
                        }
                    }
                    MaybeRef::NotRef(Object::Dict(d)) => {
                        self.read_number_tree(&d, None, xref, visited, depth + 1)
                    }
                    MaybeRef::NotRef(_) => {
                        self.diagnostics.push(Diagnostic::new(
                            Code::ParentTreeInvalid,
                            "parent tree /Kids entry is not a dictionary",
                        ));
                    }
                }
            }
        }
        if !found {
            self.diagnostics.push(Diagnostic::new(
                Code::ParentTreeInvalid,
                "parent tree node has neither /Nums nor /Kids",
            ));
        }
    }
}

/// Attributes read from attribute objects (`/A`) and attribute classes (`/C`).
#[derive(Debug, Clone, Default)]
struct Attrs {
    table: TableAttributes,
    print_field_role: Option<String>,
    has_bbox: bool,
}

impl Attrs {
    /// Applies one attribute object; later objects override earlier ones.
    fn apply(&mut self, a: &Dict<'_>) {
        match a.get::<Name<'_>>(b"O").as_deref() {
            Some(b"Table") => {
                if let Some(v) = a.get::<i64>(b"RowSpan") {
                    self.table.row_span = Some(v);
                }
                if let Some(v) = a.get::<i64>(b"ColSpan") {
                    self.table.col_span = Some(v);
                }
                if let Some(v) = a.get::<Name<'_>>(b"Scope") {
                    self.table.scope = Some(v.as_str().to_string());
                }
                if let Some(h) = a.get::<Array<'_>>(b"Headers") {
                    self.table.headers = h
                        .iter::<PdfString<'_>>()
                        .map(|s| s.as_bytes().to_vec())
                        .collect();
                }
            }
            Some(b"Layout") => {
                if let Some(b) = a.get::<Array<'_>>(b"BBox") {
                    let nums = b.iter::<f64>().count();
                    self.has_bbox = nums == 4 && b.raw_iter().count() == 4;
                }
            }
            Some(b"PrintField") => {
                if let Some(r) = a.get::<Name<'_>>(b"Role") {
                    self.print_field_role = Some(r.as_str().to_string());
                }
            }
            _ => {}
        }
    }

    /// Takes every attribute that `other` defines.
    fn merge(&mut self, other: &Attrs) {
        let t = &other.table;
        self.table.row_span = t.row_span.or(self.table.row_span);
        self.table.col_span = t.col_span.or(self.table.col_span);
        self.table.scope = t.scope.clone().or(self.table.scope.take());
        if !t.headers.is_empty() {
            self.table.headers = t.headers.clone();
        }
        self.has_bbox |= other.has_bbox;
        self.print_field_role = other
            .print_field_role
            .clone()
            .or(self.print_field_role.take());
    }

    /// Applies an attribute object or an array of them (with optional revision numbers).
    fn apply_object(&mut self, o: Object<'_>) {
        match o {
            Object::Dict(a) => self.apply(&a),
            Object::Stream(s) => self.apply(s.dict()),
            Object::Array(items) => {
                for item in items.iter::<Object<'_>>() {
                    match item {
                        Object::Dict(a) => self.apply(&a),
                        Object::Stream(s) => self.apply(s.dict()),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

fn elem_ref(o: &Object<'_>) -> Option<ObjRef> {
    match o {
        Object::Dict(d) => d.obj_id().map(ObjRef::from),
        _ => None,
    }
}

fn text(d: &Dict<'_>, key: &[u8]) -> Option<String> {
    d.get::<PdfString<'_>>(key)
        .map(|s| decode_text_string(s.as_bytes()))
}

struct Reader<'t, 'x> {
    tree: &'t mut StructTree,
    xref: &'x XRef,
    visited: HashSet<ObjRef>,
    /// Attribute classes of the `/ClassMap`, already parsed.
    class_map: HashMap<String, Attrs>,
}

impl<'x> Reader<'_, 'x> {
    fn diag(&mut self, d: Diagnostic) {
        self.tree.diagnostics.push(d);
    }

    fn kids(
        &mut self,
        holder: &Dict<'_>,
        parent: Option<ElemId>,
        page: Option<ObjRef>,
        depth: usize,
    ) -> Vec<StructKid> {
        let items: Vec<MaybeRef<Object<'_>>> = match holder.get_raw::<Object<'_>>(b"K") {
            None => Vec::new(),
            Some(MaybeRef::NotRef(Object::Array(a))) => a.raw_iter().collect(),
            Some(MaybeRef::Ref(r)) => match self.xref.get::<Object<'_>>(ObjRef::from(r).to_hayro())
            {
                // `/K 12 0 R` pointing at an array of kids.
                Some(Object::Array(a)) => a.raw_iter().collect(),
                _ => vec![MaybeRef::Ref(r)],
            },
            Some(other) => vec![other],
        };
        items
            .into_iter()
            .filter_map(|item| self.kid(item, parent, page, depth))
            .collect()
    }

    fn kid(
        &mut self,
        item: MaybeRef<Object<'_>>,
        parent: Option<ElemId>,
        page: Option<ObjRef>,
        depth: usize,
    ) -> Option<StructKid> {
        let (kid, obj): (Object<'x>, Option<ObjRef>) = match item {
            MaybeRef::Ref(r) => {
                let r = ObjRef::from(r);
                if self.visited.contains(&r) {
                    self.diag(
                        Diagnostic::new(
                            Code::StructCycle,
                            format!("structure element {r} appears more than once in the tree"),
                        )
                        .object(r),
                    );
                    return None;
                }
                let Some(o) = self.xref.get::<Object<'x>>(r.to_hayro()) else {
                    self.diag(
                        Diagnostic::new(
                            Code::StructInvalid,
                            format!("structure kid {r} cannot be resolved"),
                        )
                        .object(r),
                    );
                    return None;
                };
                (o, Some(r))
            }
            MaybeRef::NotRef(Object::Number(n)) => {
                return Some(StructKid::Mcid {
                    mcid: n.as_i64(),
                    page,
                    stream: None,
                });
            }
            MaybeRef::NotRef(Object::Dict(d)) => {
                return self.dict_kid(&d, None, parent, page, depth);
            }
            MaybeRef::NotRef(Object::Null(_)) => return None,
            MaybeRef::NotRef(other) => {
                self.diag(Diagnostic::new(
                    Code::StructInvalid,
                    format!("unexpected structure kid: {other:?}"),
                ));
                return None;
            }
        };
        match kid {
            Object::Number(n) => Some(StructKid::Mcid {
                mcid: n.as_i64(),
                page,
                stream: None,
            }),
            Object::Dict(d) => self.dict_kid(&d, obj, parent, page, depth),
            Object::Null(_) => None,
            other => {
                self.diag(Diagnostic::new(
                    Code::StructInvalid,
                    format!("unexpected structure kid: {other:?}"),
                ));
                None
            }
        }
    }

    fn dict_kid(
        &mut self,
        d: &Dict<'_>,
        obj: Option<ObjRef>,
        parent: Option<ElemId>,
        page: Option<ObjRef>,
        depth: usize,
    ) -> Option<StructKid> {
        let own_page = d.get_ref(b"Pg").map(ObjRef::from).or(page);
        match d.get::<Name<'_>>(b"Type").as_deref() {
            Some(b"MCR") => {
                let Some(mcid) = d.get::<i64>(b"MCID") else {
                    self.diag(Diagnostic::new(
                        Code::StructInvalid,
                        "marked-content reference without /MCID",
                    ));
                    return None;
                };
                Some(StructKid::Mcid {
                    mcid,
                    page: own_page,
                    stream: d.get_ref(b"Stm").map(ObjRef::from),
                })
            }
            Some(b"OBJR") => Some(StructKid::Object {
                obj: d.get_ref(b"Obj").map(ObjRef::from),
                page: own_page,
            }),
            _ => self
                .elem(d, obj, parent, own_page, depth)
                .map(StructKid::Elem),
        }
    }

    fn elem(
        &mut self,
        d: &Dict<'_>,
        obj: Option<ObjRef>,
        parent: Option<ElemId>,
        page: Option<ObjRef>,
        depth: usize,
    ) -> Option<ElemId> {
        if let Some(r) = obj
            && !self.visited.insert(r)
        {
            self.diag(
                Diagnostic::new(
                    Code::StructCycle,
                    format!("structure element {r} appears more than once in the tree"),
                )
                .object(r),
            );
            return None;
        }
        if depth >= MAX_DEPTH || self.tree.elements.len() >= MAX_ELEMENTS {
            self.diag(Diagnostic::new(
                Code::LimitReached,
                "structure tree too deep or too large; reading stopped",
            ));
            return None;
        }
        let raw_type = match d.get::<Name<'_>>(b"S") {
            Some(s) => s.as_str().to_string(),
            None => {
                let mut diag = Diagnostic::new(Code::StructInvalid, "structure element without /S");
                if let Some(r) = obj {
                    diag = diag.object(r);
                }
                self.diag(diag);
                String::new()
            }
        };
        let mut attrs = Attrs::default();
        let classes: Vec<String> = match d.get::<Object<'_>>(b"C") {
            Some(Object::Name(n)) => vec![n.as_str().to_string()],
            Some(Object::Array(a)) => a
                .iter::<Object<'_>>()
                .filter_map(|o| match o {
                    Object::Name(n) => Some(n.as_str().to_string()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        for class in &classes {
            if let Some(c) = self.class_map.get(class) {
                attrs.merge(c);
            }
        }
        if let Some(a) = d.get::<Object<'_>>(b"A") {
            attrs.apply_object(a);
        }
        let id = ElemId(self.tree.elements.len());
        self.tree.elements.push(StructElem {
            obj,
            raw_type,
            parent,
            page,
            alt: text(d, b"Alt"),
            actual_text: text(d, b"ActualText"),
            expansion: text(d, b"E"),
            lang: text(d, b"Lang"),
            title: text(d, b"T"),
            id: d.get::<PdfString<'_>>(b"ID").map(|s| s.as_bytes().to_vec()),
            has_parent_entry: d.contains_key(b"P"),
            print_field_role: attrs.print_field_role,
            table: attrs.table,
            has_bbox: attrs.has_bbox,
            ..Default::default()
        });
        if let Some(r) = obj {
            self.tree.by_obj.insert(r, id);
        }
        let kids = self.kids(d, Some(id), page, depth + 1);
        self.tree.elements[id.0].kids = kids;
        Some(id)
    }
}
