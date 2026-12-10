//! Selector parsing and matching with Servo's `selectors` crate over the arena DOM.

use std::borrow::Borrow;
use std::fmt;

use cssparser::{ParseError, Parser as CssParser, ToCss, serialize_identifier};
use precomputed_hash::PrecomputedHash;
use selectors::attr::{AttrSelectorOperation, CaseSensitivity, NamespaceConstraint};
use selectors::bloom::BloomFilter;
use selectors::context::{
    MatchingContext, MatchingForInvalidation, MatchingMode, NeedsSelectorFlags, QuirksMode,
    SelectorCaches,
};
use selectors::matching::{ElementSelectorFlags, matches_selector};
use selectors::parser::{ParseRelative, Selector, SelectorParseErrorKind};
use selectors::{OpaqueElement, SelectorList};

use crate::dom::{Document, NodeData, NodeId};

/// A string used for every selector atom (names, classes, attribute values).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct CssString(pub String);

impl From<&str> for CssString {
    fn from(s: &str) -> Self {
        CssString(s.to_owned())
    }
}

impl AsRef<str> for CssString {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Borrow<str> for CssString {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl ToCss for CssString {
    fn to_css<W: fmt::Write>(&self, dest: &mut W) -> fmt::Result {
        serialize_identifier(&self.0, dest)
    }
}

impl PrecomputedHash for CssString {
    fn precomputed_hash(&self) -> u32 {
        // FNV-1a; only used for bloom filters, which this engine does not use.
        self.0.bytes().fold(0x811c_9dc5, |h: u32, b| {
            (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
        })
    }
}

/// Pseudo-classes beyond those `selectors` implements itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PseudoClass {
    /// `:link` and `:any-link`: matches links.
    Link,
    /// `:visited`: never matches in print.
    Visited,
    /// User-action states (`:hover`, `:active`, `:focus`, ...): never match in print.
    UserAction(String),
    /// `:checked`.
    Checked,
    /// `:disabled`.
    Disabled,
    /// `:enabled`.
    Enabled,
    /// `:lang(...)`.
    Lang(String),
}

impl ToCss for PseudoClass {
    fn to_css<W: fmt::Write>(&self, dest: &mut W) -> fmt::Result {
        match self {
            PseudoClass::Link => dest.write_str(":link"),
            PseudoClass::Visited => dest.write_str(":visited"),
            PseudoClass::UserAction(n) => write!(dest, ":{n}"),
            PseudoClass::Checked => dest.write_str(":checked"),
            PseudoClass::Disabled => dest.write_str(":disabled"),
            PseudoClass::Enabled => dest.write_str(":enabled"),
            PseudoClass::Lang(l) => {
                dest.write_str(":lang(")?;
                serialize_identifier(l, dest)?;
                dest.write_str(")")
            }
        }
    }
}

impl selectors::parser::NonTSPseudoClass for PseudoClass {
    fn is_active_or_hover(&self) -> bool {
        matches!(self, PseudoClass::UserAction(n) if n == "active" || n == "hover")
    }

    fn is_user_action_state(&self) -> bool {
        matches!(self, PseudoClass::UserAction(_))
    }
}

/// Pseudo-elements that generate boxes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PseudoElement {
    /// `::before`.
    Before,
    /// `::after`.
    After,
    /// `::marker`.
    Marker,
    /// `::footnote-call` (CSS GCPM 3): left in the text where a footnote was.
    FootnoteCall,
    /// `::footnote-marker` (CSS GCPM 3): the number at the start of a footnote.
    FootnoteMarker,
}

impl PseudoElement {
    /// Every pseudo-element, in the order styles are stored.
    pub const ALL: [PseudoElement; 5] = [
        Self::Before,
        Self::After,
        Self::Marker,
        Self::FootnoteCall,
        Self::FootnoteMarker,
    ];
}

impl ToCss for PseudoElement {
    fn to_css<W: fmt::Write>(&self, dest: &mut W) -> fmt::Result {
        dest.write_str(match self {
            PseudoElement::Before => "::before",
            PseudoElement::After => "::after",
            PseudoElement::Marker => "::marker",
            PseudoElement::FootnoteCall => "::footnote-call",
            PseudoElement::FootnoteMarker => "::footnote-marker",
        })
    }
}

impl selectors::parser::PseudoElement for PseudoElement {
    /// `::slotted(x)::before` and friends: the tree-abiding pseudo-elements of a slotted
    /// element.
    fn valid_after_slotted(&self) -> bool {
        matches!(self, Self::Before | Self::After | Self::Marker)
    }
}

/// The selector implementation of this engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Impl;

impl selectors::SelectorImpl for Impl {
    type ExtraMatchingData<'a> = ();
    type AttrValue = CssString;
    type Identifier = CssString;
    type LocalName = CssString;
    type NamespaceUrl = CssString;
    type NamespacePrefix = CssString;
    type BorrowedNamespaceUrl = str;
    type BorrowedLocalName = str;
    type NonTSPseudoClass = PseudoClass;
    type PseudoElement = PseudoElement;
}

/// Selector parser with this engine's pseudo-classes and pseudo-elements.
pub struct SelectorParser;

impl<'i> selectors::Parser<'i> for SelectorParser {
    type Impl = Impl;
    type Error = SelectorParseErrorKind;

    fn parse_is_and_where(&self) -> bool {
        true
    }

    fn parse_has(&self) -> bool {
        true
    }

    fn parse_nth_child_of(&self) -> bool {
        true
    }

    fn parse_slotted(&self) -> bool {
        true
    }

    fn parse_host(&self) -> bool {
        true
    }

    fn parse_non_ts_pseudo_class(
        &self,
        name: &str,
    ) -> Result<PseudoClass, ParseError<Self::Error>> {
        match_ignore_ascii_case_str(name, |n| match n {
            "link" | "any-link" => Some(PseudoClass::Link),
            "visited" => Some(PseudoClass::Visited),
            "checked" => Some(PseudoClass::Checked),
            "disabled" => Some(PseudoClass::Disabled),
            "enabled" => Some(PseudoClass::Enabled),
            "hover" | "active" | "focus" | "focus-within" | "focus-visible" | "target"
            | "target-within" | "local-link" => Some(PseudoClass::UserAction(n.to_owned())),
            _ => None,
        })
        .ok_or_else(|| unsupported(name))
    }

    fn parse_non_ts_functional_pseudo_class(
        &self,
        name: &str,
        parser: &mut CssParser<'i>,
        _after_part: bool,
    ) -> Result<PseudoClass, ParseError<Self::Error>> {
        if name.eq_ignore_ascii_case("lang") {
            let lang = parser.expect_ident_or_string()?.as_ref().to_owned();
            return Ok(PseudoClass::Lang(lang));
        }
        Err(unsupported(name))
    }

    fn parse_pseudo_element(&self, name: &str) -> Result<PseudoElement, ParseError<Self::Error>> {
        match_ignore_ascii_case_str(name, |n| match n {
            "before" => Some(PseudoElement::Before),
            "after" => Some(PseudoElement::After),
            "marker" => Some(PseudoElement::Marker),
            "footnote-call" => Some(PseudoElement::FootnoteCall),
            "footnote-marker" => Some(PseudoElement::FootnoteMarker),
            _ => None,
        })
        .ok_or_else(|| unsupported(name))
    }
}

fn match_ignore_ascii_case_str<T>(name: &str, f: impl Fn(&str) -> Option<T>) -> Option<T> {
    f(&name.to_ascii_lowercase())
}

fn unsupported(name: &str) -> ParseError<SelectorParseErrorKind> {
    let _ = name;
    ParseError::custom(SelectorParseErrorKind::UnsupportedPseudoClassOrElement)
}

/// Parses a selector list, as in the prelude of a style rule.
pub fn parse_selector_list<'i>(
    input: &mut CssParser<'i>,
) -> Result<SelectorList<Impl>, ParseError<SelectorParseErrorKind>> {
    SelectorList::parse(&SelectorParser, input, ParseRelative::No)
}

/// The elements below `root` (not `root` itself) that a selector list matches, in
/// document order, as `querySelectorAll` finds them; `None` for an invalid list.
pub fn select_all(doc: &Document, root: NodeId, selectors: &str) -> Option<Vec<NodeId>> {
    let mut parser = CssParser::new(selectors);
    let list = parser.parse_entirely(parse_selector_list).ok()?;
    let mut caches = SelectorCaches::default();
    let host = doc.containing_shadow_host(root);
    Some(
        doc.descendants(root)
            .skip(1)
            .filter(|&id| doc.element(id).is_some())
            .filter(|&id| {
                let e = ElementRef { doc, id };
                list.slice()
                    .iter()
                    .any(|s| e.matches_in(s, &mut caches, host, false))
            })
            .collect(),
    )
}

/// Whether element `id` matches a selector list; `None` for an invalid list.
pub fn element_matches(doc: &Document, id: NodeId, selectors: &str) -> Option<bool> {
    let mut parser = CssParser::new(selectors);
    let list = parser.parse_entirely(parse_selector_list).ok()?;
    let mut caches = SelectorCaches::default();
    doc.element(id)?;
    let e = ElementRef { doc, id };
    let host = doc.containing_shadow_host(id);
    Some(
        list.slice()
            .iter()
            .any(|s| e.matches_in(s, &mut caches, host, false)),
    )
}

/// An element of a [`Document`] as seen by the selector engine.
#[derive(Clone, Copy)]
pub struct ElementRef<'a> {
    /// The document.
    pub doc: &'a Document,
    /// The element's node.
    pub id: NodeId,
}

impl fmt::Debug for ElementRef<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ElementRef({})", self.id.0)
    }
}

impl<'a> ElementRef<'a> {
    fn data(&self) -> &'a crate::dom::Element {
        self.doc
            .element(self.id)
            .expect("ElementRef points to an element")
    }

    fn sibling_element(&self, next: bool) -> Option<Self> {
        let mut cur = self.id;
        loop {
            let n = self.doc.node(cur);
            cur = if next { n.next_sibling } else { n.prev_sibling }?;
            if self.doc.element(cur).is_some() {
                return Some(ElementRef {
                    doc: self.doc,
                    id: cur,
                });
            }
        }
    }

    /// The language of the element: the nearest `lang` (or `xml:lang`) attribute.
    pub fn language(&self) -> Option<&'a str> {
        let mut cur = Some(self.id);
        while let Some(id) = cur {
            if let Some(e) = self.doc.element(id)
                && let Some(l) = e.attr("lang").or_else(|| {
                    e.attrs
                        .iter()
                        .find(|a| {
                            &*a.name.local == "lang"
                                && &*a.name.ns == "http://www.w3.org/XML/1998/namespace"
                        })
                        .map(|a| &*a.value)
                })
            {
                return Some(l);
            }
            // (Inherited through the flat tree: slotted content takes the shadow
            // tree's language, a shadow tree its host's.)
            cur = self.doc.flat_parent(id);
        }
        None
    }

    /// Whether the selector matches this element (or, for a selector ending in a
    /// pseudo-element, whether it matches that pseudo-element of this element).
    pub fn matches(&self, selector: &Selector<Impl>, caches: &mut SelectorCaches) -> bool {
        self.matches_in(selector, caches, None, false)
    }

    /// Whether the selector matches, for a rule of the shadow tree of `host` (`None`:
    /// of the document). `featureless`: the element is that host, seen from inside its
    /// shadow tree, where only `:host` selectors match it (CSS Scoping 1, section 3.1).
    pub fn matches_in(
        &self,
        selector: &Selector<Impl>,
        caches: &mut SelectorCaches,
        host: Option<NodeId>,
        featureless: bool,
    ) -> bool {
        let mode = if selector.has_pseudo_element() {
            MatchingMode::ForStatelessPseudoElement
        } else {
            MatchingMode::Normal
        };
        let mut ctx = MatchingContext::new(
            mode,
            None,
            caches,
            QuirksMode::NoQuirks,
            NeedsSelectorFlags::No,
            MatchingForInvalidation::No,
        );
        let host = host.map(|id| ElementRef { doc: self.doc, id });
        ctx.with_shadow_host(host, |ctx| {
            ctx.with_featureless(featureless, |ctx| {
                matches_selector(selector, 0, None, *self, ctx)
            })
        })
    }
}

impl selectors::Element for ElementRef<'_> {
    type Impl = Impl;

    fn opaque(&self) -> OpaqueElement {
        OpaqueElement::new(self.doc.node(self.id))
    }

    fn parent_element(&self) -> Option<Self> {
        let p = self.doc.node(self.id).parent?;
        self.doc.element(p).map(|_| ElementRef {
            doc: self.doc,
            id: p,
        })
    }

    fn parent_node_is_shadow_root(&self) -> bool {
        self.doc
            .node(self.id)
            .parent
            .is_some_and(|p| self.doc.shadow(p).is_some())
    }

    fn containing_shadow_host(&self) -> Option<Self> {
        self.doc
            .containing_shadow_host(self.id)
            .map(|id| ElementRef { doc: self.doc, id })
    }

    fn assigned_slot(&self) -> Option<Self> {
        self.doc
            .assigned_slot(self.id)
            .map(|id| ElementRef { doc: self.doc, id })
    }

    fn is_pseudo_element(&self) -> bool {
        false
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        self.sibling_element(false)
    }

    fn next_sibling_element(&self) -> Option<Self> {
        self.sibling_element(true)
    }

    fn first_element_child(&self) -> Option<Self> {
        self.doc
            .element_children(self.id)
            .next()
            .map(|id| ElementRef { doc: self.doc, id })
    }

    fn is_html_element_in_html_document(&self) -> bool {
        &*self.data().name.ns == "http://www.w3.org/1999/xhtml"
    }

    fn has_local_name(&self, local_name: &str) -> bool {
        &*self.data().name.local == local_name
    }

    fn has_namespace(&self, ns: &str) -> bool {
        &*self.data().name.ns == ns
    }

    fn is_same_type(&self, other: &Self) -> bool {
        self.data().name == other.data().name
    }

    fn attr_matches(
        &self,
        ns: &NamespaceConstraint<&CssString>,
        local_name: &CssString,
        operation: &AttrSelectorOperation<&CssString>,
    ) -> bool {
        self.data().attrs.iter().any(|a| {
            let ns_ok = match ns {
                NamespaceConstraint::Any => true,
                NamespaceConstraint::Specific(n) => *a.name.ns == *n.0,
            };
            ns_ok && *a.name.local == *local_name.0 && operation.eval_str(&a.value)
        })
    }

    fn match_non_ts_pseudo_class(
        &self,
        pc: &PseudoClass,
        _context: &mut MatchingContext<Impl>,
    ) -> bool {
        let e = self.data();
        let local = &*e.name.local;
        let form_control = matches!(
            local,
            "button" | "input" | "select" | "textarea" | "optgroup" | "option" | "fieldset"
        );
        match pc {
            PseudoClass::Link => self.is_link(),
            PseudoClass::Visited | PseudoClass::UserAction(_) => false,
            PseudoClass::Checked => match local {
                "input" => e.attr("checked").is_some(),
                "option" => e.attr("selected").is_some(),
                _ => false,
            },
            PseudoClass::Disabled => form_control && e.attr("disabled").is_some(),
            PseudoClass::Enabled => form_control && e.attr("disabled").is_none(),
            PseudoClass::Lang(want) => self.language().is_some_and(|l| {
                let (l, want) = (l.to_ascii_lowercase(), want.to_ascii_lowercase());
                l == want || l.starts_with(&format!("{want}-"))
            }),
        }
    }

    fn match_pseudo_element(
        &self,
        _pe: &PseudoElement,
        _context: &mut MatchingContext<Impl>,
    ) -> bool {
        false
    }

    fn apply_selector_flags(&self, _flags: ElementSelectorFlags) {}

    fn is_link(&self) -> bool {
        let e = self.data();
        self.is_html_element_in_html_document()
            && matches!(&*e.name.local, "a" | "area" | "link")
            && e.attr("href").is_some()
    }

    fn is_html_slot_element(&self) -> bool {
        self.data().is_html("slot")
    }

    fn has_id(&self, id: &CssString, case_sensitivity: CaseSensitivity) -> bool {
        self.data()
            .attr("id")
            .is_some_and(|v| case_sensitivity.eq(v.as_bytes(), id.0.as_bytes()))
    }

    fn has_class(&self, name: &CssString, case_sensitivity: CaseSensitivity) -> bool {
        self.data().attr("class").is_some_and(|v| {
            v.split_ascii_whitespace()
                .any(|c| case_sensitivity.eq(c.as_bytes(), name.0.as_bytes()))
        })
    }

    fn has_custom_state(&self, _name: &CssString) -> bool {
        false
    }

    fn imported_part(&self, _name: &CssString) -> Option<CssString> {
        None
    }

    fn is_part(&self, _name: &CssString) -> bool {
        false
    }

    fn is_empty(&self) -> bool {
        self.doc
            .children(self.id)
            .all(|c| match &self.doc.node(c).data {
                NodeData::Element(_) => false,
                NodeData::Text(t) => t.is_empty(),
                _ => true,
            })
    }

    fn is_root(&self) -> bool {
        self.doc.node(self.id).parent == Some(Document::ROOT)
    }

    fn add_element_unique_hashes(&self, _filter: &mut BloomFilter) -> bool {
        false
    }
}
