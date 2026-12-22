//! The style system: collects style sheets, runs the cascade and computes values.

pub mod grid;
pub mod properties;
pub mod shorthands;
pub mod values;

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use selectors::context::SelectorCaches;
use selectors::parser::Selector;

use crate::css::selector::{ElementRef, Impl, PseudoElement};
use crate::css::{Declaration, MediaContext, Origin, PageRule, Stylesheet, parse_declaration_list};
use crate::dom::{Document, NodeId};
pub use properties::ComputedStyle;
use properties::{
    BorderStyle, ComputeContext, Content, Display, Float, Overflow, Position, TextAlign,
};
use values::{LengthContext, substitute_vars};

/// The user-agent style sheet for print.
pub const USER_AGENT_CSS: &str = include_str!("ua.css");

/// Loads a style sheet by URL; `None` if it cannot be loaded.
pub type LoadFn<'a> = dyn Fn(&str) -> Option<String> + 'a;

/// Inputs to styling besides the document.
#[derive(Default)]
pub struct StyleOptions<'a> {
    /// The medium (page area size) media queries are evaluated against.
    pub media: MediaContext,
    /// Extra author style sheets, applied after the document's own.
    pub stylesheets: Vec<String>,
    /// Loads a linked or imported style sheet by URL (as written in the document).
    pub load: Option<&'a LoadFn<'a>>,
}

/// What styling could not apply, for coverage reports.
#[derive(Debug, Clone, Default)]
pub struct StyleDiagnostics {
    /// Author properties the engine does not support, with their number of uses.
    pub unsupported_properties: BTreeMap<String, usize>,
    /// Author declarations whose value is invalid or not supported (`name: value`).
    pub invalid_declarations: BTreeMap<String, usize>,
    /// Author rules the parser dropped.
    pub dropped_rules: Vec<String>,
    /// Linked or imported style sheets that could not be loaded.
    pub unloaded_stylesheets: Vec<String>,
}

/// A document with computed styles.
pub struct StyledDocument {
    /// The document.
    pub document: Document,
    styles: Vec<Option<Arc<ComputedStyle>>>,
    pseudo: HashMap<(NodeId, PseudoElement), Arc<ComputedStyle>>,
    /// `@page` rules of the author style sheets, in cascade order.
    pub page_rules: Vec<PageRule>,
    /// `@font-face` rules of the author style sheets.
    pub font_faces: Vec<Vec<Declaration>>,
    /// What could not be applied.
    pub diagnostics: StyleDiagnostics,
}

impl StyledDocument {
    /// The computed style of an element.
    pub fn style(&self, id: NodeId) -> Option<&ComputedStyle> {
        self.styles.get(id.0)?.as_deref()
    }

    /// The computed style of an element's pseudo-element, if any rule created one.
    /// `::before` and `::after` are only present when their `content` generates boxes.
    pub fn pseudo_style(&self, id: NodeId, pseudo: PseudoElement) -> Option<&ComputedStyle> {
        self.pseudo.get(&(id, pseudo)).map(|s| &**s)
    }

    /// The computed style of an element, shared.
    pub fn style_arc(&self, id: NodeId) -> Option<Arc<ComputedStyle>> {
        self.styles.get(id.0)?.clone()
    }

    /// The computed style of a pseudo-element, shared.
    pub fn pseudo_style_arc(
        &self,
        id: NodeId,
        pseudo: PseudoElement,
    ) -> Option<Arc<ComputedStyle>> {
        self.pseudo.get(&(id, pseudo)).cloned()
    }
}

/// One selector of a rule, flattened for matching.
struct IndexedRule<'s> {
    selector: &'s Selector<Impl>,
    specificity: u32,
    origin: Origin,
    order: usize,
    declarations: &'s [Declaration],
    /// The place of its cascade layer ([`crate::css::layer_ranks`]).
    layer: i64,
}

/// Cascade priority of a declaration: origin and importance, then its context (the
/// tree it comes from), whether it is in a `style` attribute, its cascade layer,
/// specificity and order of appearance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Priority {
    rank: u8,
    context: i32,
    attached: bool,
    layer: i64,
    specificity: u32,
    order: usize,
}

/// The cascade layer part of a priority: later layers win for normal declarations,
/// earlier ones for important declarations.
fn layer_priority(layer: i64, important: bool) -> i64 {
    if important { -layer } else { layer }
}

/// The context part of a priority (CSS Cascade 4, section 6.1): of declarations from
/// different trees, an outer tree's win when normal, an inner tree's when important.
/// `depth` counts the shadow trees around the rule's tree (0 for the document).
fn context_priority(depth: u32, important: bool) -> i32 {
    let depth = depth as i32;
    if important { depth } else { -depth }
}

fn rank(origin: Origin, important: bool) -> u8 {
    match (origin, important) {
        (Origin::UserAgent, false) => 0,
        (Origin::Author, false) => 1,
        (Origin::Author, true) => 2,
        (Origin::UserAgent, true) => 3,
    }
}

/// Collects the document's style sheets and computes the style of every element.
pub fn style_document(mut document: Document, options: &StyleOptions) -> StyledDocument {
    document.update_flat_tree();
    let mut diagnostics = StyleDiagnostics::default();
    let mut author = collect_author_sheets(&document, options, &mut diagnostics);
    // Viewport units and media features refer to the page area (CSS Paged Media 3,
    // section 5.1, and Values 4: the initial containing block is the first page's page
    // area). With `@page` rules, that is the area they give the first page; the style
    // sheets are read again if it changes which of their `@media` rules apply.
    let page_rules = page_rules_of(&author);
    let mut media = options.media;
    if !page_rules.is_empty() {
        let first = crate::layout::page_geometry(&page_rules, 0, false);
        let area = MediaContext {
            width: first.content_width(),
            height: first.content_height(),
        };
        if area != media {
            media = area;
            let again = StyleOptions {
                media,
                stylesheets: options.stylesheets.clone(),
                load: options.load,
            };
            diagnostics = StyleDiagnostics::default();
            author = collect_author_sheets(&document, &again, &mut diagnostics);
        }
    }
    let (mut styles, mut pseudo, mut custom) =
        cascade(&document, &author, options.load, media, &mut diagnostics);
    // The page context inherits from the root element (section 3.3): its `em` and
    // `rem` are known only now. The sheets are read and applied again if they change
    // the first page's area.
    if !page_rules.is_empty()
        && let Some(root) = document
            .document_element()
            .and_then(|r| styles[r.0].clone())
    {
        let name = start_page_name(&document, &styles);
        let mut page_rules = page_rules;
        substitute_page_vars(&mut page_rules, &custom);
        let (first, _) =
            crate::layout::page_context(&page_rules, 0, false, name.as_deref(), Some(&root));
        let area = MediaContext {
            width: first.content_width(),
            height: first.content_height(),
        };
        if area != media {
            media = area;
            let again = StyleOptions {
                media,
                stylesheets: options.stylesheets.clone(),
                load: options.load,
            };
            diagnostics = StyleDiagnostics::default();
            author = collect_author_sheets(&document, &again, &mut diagnostics);
            (styles, pseudo, custom) =
                cascade(&document, &author, options.load, media, &mut diagnostics);
        }
    }

    let mut page_rules = page_rules_of(&author);
    substitute_page_vars(&mut page_rules, &custom);
    // In a right-to-left document the first page is a left page (CSS Paged Media 3,
    // section 4.3.2): `:left` and `:right` trade places.
    if document
        .document_element()
        .and_then(|r| styles[r.0].as_ref())
        .is_some_and(|s| s.direction == properties::Direction::Rtl)
    {
        for selector in page_rules.iter_mut().flat_map(|r| r.selectors.iter_mut()) {
            for p in &mut selector.pseudo_classes {
                *p = match p.as_str() {
                    "left" => "right".into(),
                    "right" => "left".into(),
                    _ => std::mem::take(p),
                };
            }
        }
    }
    let font_faces = author
        .iter()
        .flat_map(|s| s.font_faces.iter().cloned())
        .collect();
    StyledDocument {
        document,
        styles,
        pseudo,
        page_rules,
        font_faces,
        diagnostics,
    }
}

/// The `@page` rules of the author style sheets, in order, with the places of their
/// cascade layers.
fn page_rules_of(author: &[Stylesheet]) -> Vec<PageRule> {
    let rank = crate::css::layer_ranks(author);
    author
        .iter()
        .flat_map(|s| s.page_rules.iter().cloned())
        .map(|mut r| {
            r.layer_rank = rank(&r.layer);
            r
        })
        .collect()
}

/// Resolves `var()` in `@page` rules and their margin boxes against the custom
/// properties of the root element, which the page context inherits (section 3.3); a
/// reference that cannot be resolved drops the declaration.
fn substitute_page_vars(rules: &mut [PageRule], custom: &HashMap<String, String>) {
    let fix = |decls: &mut Vec<Declaration>| {
        decls.retain_mut(|d| {
            if !d.value.to_ascii_lowercase().contains("var(") {
                return true;
            }
            match substitute_vars(&d.value, custom) {
                Some(v) => {
                    d.value = v;
                    true
                }
                None => false,
            }
        });
    };
    for rule in rules {
        fix(&mut rule.declarations);
        for (_, decls) in &mut rule.margin_boxes {
            fix(decls);
        }
    }
}

/// The page name of the first page (CSS Paged Media 3, section 4.4): the `page` of the
/// root or, while it is `auto`, of the first in-flow child at each level.
fn start_page_name(document: &Document, styles: &[Option<Arc<ComputedStyle>>]) -> Option<String> {
    use properties::{Display, Float, Position};
    let mut id = document.document_element()?;
    loop {
        let style = styles[id.0].as_ref()?;
        if let Some(name) = &style.page {
            return Some(name.clone());
        }
        id = document.children(id).find(|&c| {
            document.element(c).is_some()
                && styles[c.0].as_ref().is_some_and(|s| {
                    s.display != Display::None
                        && s.float == Float::None
                        && !matches!(s.position, Position::Absolute | Position::Fixed)
                })
        })?;
    }
}

/// The styles of the elements and pseudo-elements of `document`: the cascade of the
/// user agent sheet and `author` for `media`.
#[allow(clippy::type_complexity)]
fn cascade(
    document: &Document,
    author: &[Stylesheet],
    load: Option<&LoadFn>,
    media: MediaContext,
    diagnostics: &mut StyleDiagnostics,
) -> (
    Vec<Option<Arc<ComputedStyle>>>,
    HashMap<(NodeId, PseudoElement), Arc<ComputedStyle>>,
    HashMap<String, String>,
) {
    let ua = Stylesheet::parse(USER_AGENT_CSS, &media);
    let mut order = 0;
    let ua_rules = Scope::new(Origin::UserAgent, std::slice::from_ref(&ua), 0, &mut order);
    // The style sheets of each shadow tree apply to it alone (CSS Scoping 1).
    let shadow_roots = document.shadow_roots();
    let shadow_sheets: Vec<Vec<Stylesheet>> = shadow_roots
        .iter()
        .map(|&r| collect_sheets_in(document, r, &[], load, media, diagnostics))
        .collect();
    let mut scopes = vec![Scope::new(Origin::Author, author, 0, &mut order)];
    let mut scope_of = HashMap::from([(Document::ROOT, 0)]);
    for (i, &root) in shadow_roots.iter().enumerate() {
        // Hosts come before the shadow trees inside them.
        let host = document.shadow(root).map(|s| s.host);
        let outer = host
            .and_then(|h| scope_of.get(&document.tree_root(h)))
            .map_or(0, |&o: &usize| scopes[o].depth);
        scopes.push(Scope::new(
            Origin::Author,
            &shadow_sheets[i],
            outer + 1,
            &mut order,
        ));
        scope_of.insert(root, scopes.len() - 1);
    }
    for sheet in author.iter().chain(shadow_sheets.iter().flatten()) {
        diagnostics
            .dropped_rules
            .extend(sheet.errors.iter().cloned());
    }

    let mut styler = Styler {
        doc: document,
        ua: &ua_rules,
        scopes: &scopes,
        scope_of,
        media,
        caches: SelectorCaches::default(),
        styles: vec![None; document.len()],
        customs: vec![None; document.len()],
        pseudo: HashMap::new(),
        root_font_size: 16.0,
        diagnostics,
    };
    styler.run();
    let Styler {
        styles,
        pseudo,
        customs,
        ..
    } = styler;
    // The root element's custom properties, for the page context.
    let custom = document
        .document_element()
        .and_then(|r| customs[r.0].as_deref().cloned())
        .unwrap_or_default();
    (styles, pseudo, custom)
}

/// The document's style sheets in order: `<style>` elements and stylesheet links, then
/// the extra sheets of the options. `@import` rules are loaded before their sheet.
fn collect_author_sheets(
    doc: &Document,
    options: &StyleOptions,
    diagnostics: &mut StyleDiagnostics,
) -> Vec<Stylesheet> {
    collect_sheets_in(
        doc,
        Document::ROOT,
        &options.stylesheets,
        options.load,
        options.media,
        diagnostics,
    )
}

/// The style sheets of one tree (the document or a shadow tree): its `<style>`
/// elements and stylesheet links, then `extra`.
fn collect_sheets_in(
    doc: &Document,
    tree: NodeId,
    extra: &[String],
    load: Option<&LoadFn>,
    media: MediaContext,
    diagnostics: &mut StyleDiagnostics,
) -> Vec<Stylesheet> {
    let options = &StyleOptions {
        media,
        stylesheets: Vec::new(),
        load,
    };
    let mut sheets = Vec::new();
    for id in doc.descendants(tree) {
        let Some(e) = doc.element(id) else { continue };
        let media_ok = |e: &crate::dom::Element| {
            options
                .media
                .matches_query_list(e.attr("media").unwrap_or(""))
        };
        if e.is_html("style") {
            let css_type = e.attr("type").unwrap_or("text/css").trim();
            if (css_type.is_empty() || css_type.eq_ignore_ascii_case("text/css")) && media_ok(e) {
                let text = doc.text_content(id);
                let sheet = Stylesheet::parse(strip_cdata(&text), &options.media);
                push_with_imports(sheet, options, diagnostics, &mut sheets, 0);
            }
        } else if e.is_html("link")
            && e.attr("rel").is_some_and(|r| {
                r.split_ascii_whitespace()
                    .any(|w| w.eq_ignore_ascii_case("stylesheet"))
                    && !r
                        .split_ascii_whitespace()
                        .any(|w| w.eq_ignore_ascii_case("alternate"))
            })
            && media_ok(e)
            && let Some(href) = e.attr("href")
        {
            match options.load.and_then(|load| load(href)) {
                Some(css) => {
                    let sheet = Stylesheet::parse(&css, &options.media);
                    push_with_imports(sheet, options, diagnostics, &mut sheets, 0);
                }
                None => diagnostics.unloaded_stylesheets.push(href.to_owned()),
            }
        }
    }
    for css in extra {
        let sheet = Stylesheet::parse(css, &options.media);
        push_with_imports(sheet, options, diagnostics, &mut sheets, 0);
    }
    sheets
}

fn push_with_imports(
    sheet: Stylesheet,
    options: &StyleOptions,
    diagnostics: &mut StyleDiagnostics,
    out: &mut Vec<Stylesheet>,
    depth: usize,
) {
    for url in &sheet.imports {
        match options.load.and_then(|load| load(url)) {
            Some(css) if depth < 8 => {
                let imported = Stylesheet::parse(&css, &options.media);
                push_with_imports(imported, options, diagnostics, out, depth + 1);
            }
            _ => diagnostics.unloaded_stylesheets.push(url.clone()),
        }
    }
    out.push(sheet);
}

/// The rules of one tree's style sheets (or of the user agent's), indexed.
struct Scope<'s> {
    rules: Vec<IndexedRule<'s>>,
    index: RuleIndex,
    /// Rules whose subject is `:host`: they match the tree's host.
    host_rules: Vec<usize>,
    /// Rules whose subject is `::slotted()`: they match nodes assigned to its slots.
    slotted_rules: Vec<usize>,
    /// How many shadow trees are around the tree (0 for the document).
    depth: u32,
}

impl<'s> Scope<'s> {
    fn new(origin: Origin, sheets: &'s [Stylesheet], depth: u32, order: &mut usize) -> Scope<'s> {
        use selectors::parser::Component;
        let layer_rank = crate::css::layer_ranks(sheets);
        let mut rules = Vec::new();
        for sheet in sheets {
            for rule in &sheet.rules {
                for selector in rule.selectors.slice() {
                    rules.push(IndexedRule {
                        selector,
                        specificity: selector.specificity(),
                        origin,
                        order: *order,
                        declarations: &rule.declarations,
                        layer: layer_rank(&rule.layer),
                    });
                    *order += 1;
                }
            }
        }
        let (mut host_rules, mut slotted_rules) = (Vec::new(), Vec::new());
        for (i, r) in rules.iter().enumerate() {
            // The subject's compound selector (for `:host::before`, the one before the
            // pseudo-element).
            let mut iter = r.selector.iter();
            let mut subject: Vec<&Component<_>> = iter.by_ref().collect();
            if iter.next_sequence() == Some(selectors::parser::Combinator::PseudoElement) {
                subject.extend(iter.by_ref());
            }
            if subject.iter().any(|c| matches!(c, Component::Slotted(_))) {
                slotted_rules.push(i);
            }
            if subject.iter().any(|&c| has_host(c)) {
                host_rules.push(i);
            }
        }
        host_rules.dedup();
        slotted_rules.dedup();
        let index = RuleIndex::new(&rules);
        Scope {
            rules,
            index,
            host_rules,
            slotted_rules,
            depth,
        }
    }
}

/// Which rules of a scope to match.
/// Whether a simple selector of a subject compound can match a featureless shadow host:
/// `:host`, also inside `:is()`, `:where()` or `:not()` (`:is(div, :host)`).
fn has_host(c: &selectors::parser::Component<Impl>) -> bool {
    use selectors::parser::Component;
    match c {
        Component::Host(_) => true,
        Component::Is(list) | Component::Where(list) | Component::Negation(list) => {
            list.slice().iter().any(|s| s.iter().any(has_host))
        }
        _ => false,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Which {
    /// The rules for the scope's own elements (not `::slotted()`).
    Own,
    /// `:host` rules, for the host.
    Host,
    /// `::slotted()` rules, for slotted nodes.
    Slotted,
}

struct Styler<'a, 's> {
    doc: &'a Document,
    ua: &'a Scope<'s>,
    scopes: &'a [Scope<'s>],
    /// The scope of each tree, by its root (the document node or a shadow root).
    scope_of: HashMap<NodeId, usize>,
    media: MediaContext,
    caches: SelectorCaches,
    styles: Vec<Option<Arc<ComputedStyle>>>,
    customs: Vec<Option<Arc<HashMap<String, String>>>>,
    pseudo: HashMap<(NodeId, PseudoElement), Arc<ComputedStyle>>,
    root_font_size: f32,
    diagnostics: &'a mut StyleDiagnostics,
}

/// A declaration that applies to an element, with its priority.
struct Matched<'d> {
    priority: Priority,
    origin: Origin,
    declaration: &'d Declaration,
}

impl Styler<'_, '_> {
    fn run(&mut self) {
        let doc = self.doc;
        // In flat tree order, so that parents (in that tree) come first; then the
        // elements outside it (light children no slot takes), which do not render.
        let mut done = vec![false; doc.len()];
        let mut ids: Vec<NodeId> = doc
            .flat_descendants(Document::ROOT)
            .into_iter()
            .filter(|&id| doc.element(id).is_some())
            .collect();
        for &id in &ids {
            done[id.0] = true;
        }
        if doc.has_shadow_roots() {
            let trees = std::iter::once(Document::ROOT).chain(doc.shadow_roots());
            let rest: Vec<NodeId> = trees
                .flat_map(|t| doc.descendants(t).collect::<Vec<_>>())
                .filter(|&id| doc.element(id).is_some() && !done[id.0])
                .collect();
            ids.extend(rest);
        }
        for id in ids {
            self.style_element(id);
        }
    }

    /// Adds the declarations of the rules of `scope` that match element `id`.
    #[allow(clippy::too_many_arguments)]
    fn collect<'d>(
        &mut self,
        scope: &'d Scope<'d>,
        which: Which,
        id: NodeId,
        host: Option<NodeId>,
        normal: &mut Vec<Matched<'d>>,
        pseudo: &mut HashMap<PseudoElement, Vec<Matched<'d>>>,
    ) {
        let doc = self.doc;
        let element = ElementRef { doc, id };
        let candidates = match which {
            Which::Own => scope.index.candidates(doc.element(id).expect("element")),
            Which::Host => scope.host_rules.clone(),
            Which::Slotted => scope.slotted_rules.clone(),
        };
        for i in candidates {
            let rule = &scope.rules[i];
            if which == Which::Own && scope.slotted_rules.binary_search(&i).is_ok() {
                continue;
            }
            if !element.matches_in(rule.selector, &mut self.caches, host, which == Which::Host) {
                continue;
            }
            let target = match rule.selector.pseudo_element() {
                None => &mut *normal,
                Some(pe) => pseudo.entry(*pe).or_default(),
            };
            for d in rule.declarations {
                target.push(Matched {
                    priority: Priority {
                        rank: rank(rule.origin, d.important),
                        context: context_priority(scope.depth, d.important),
                        attached: false,
                        layer: layer_priority(rule.layer, d.important),
                        specificity: rule.specificity,
                        order: rule.order,
                    },
                    origin: rule.origin,
                    declaration: d,
                });
            }
        }
    }

    fn style_element(&mut self, id: NodeId) {
        let doc = self.doc;
        // Inheritance follows the flat tree: slotted elements inherit from their slot,
        // the top of a shadow tree from its host.
        let parent = doc.flat_parent(id).filter(|&p| doc.element(p).is_some());
        let is_root = parent.is_none() && doc.node(id).parent == Some(Document::ROOT);

        let (ua, scopes) = (self.ua, self.scopes);
        let tree = doc.tree_root(id);
        let own = self.scope_of.get(&tree).copied();
        let tree_host = doc.shadow(tree).map(|s| s.host);
        let own_depth = own.map_or(0, |o| scopes[o].depth);
        let mut normal: Vec<Matched> = Vec::new();
        let mut pseudo: HashMap<PseudoElement, Vec<Matched>> = HashMap::new();
        self.collect(ua, Which::Own, id, tree_host, &mut normal, &mut pseudo);
        if let Some(o) = own {
            self.collect(
                &scopes[o],
                Which::Own,
                id,
                tree_host,
                &mut normal,
                &mut pseudo,
            );
        }
        // `:host` rules of its own shadow tree.
        if let Some(&inner) = doc.shadow_root(id).and_then(|r| self.scope_of.get(&r)) {
            self.collect(
                &scopes[inner],
                Which::Host,
                id,
                Some(id),
                &mut normal,
                &mut pseudo,
            );
        }
        // `::slotted()` rules of the shadow trees of the slots it is assigned to.
        let mut slot = doc.assigned_slot(id);
        while let Some(s) = slot {
            let t = doc.tree_root(s);
            if let Some(&o) = self.scope_of.get(&t) {
                let host = doc.shadow(t).map(|x| x.host);
                self.collect(
                    &scopes[o],
                    Which::Slotted,
                    id,
                    host,
                    &mut normal,
                    &mut pseudo,
                );
            }
            slot = doc.assigned_slot(s);
        }

        let e = doc.element(id).expect("element");
        let hints = presentational_hints(e);
        for d in &hints {
            normal.push(Matched {
                priority: Priority {
                    rank: rank(Origin::Author, false),
                    context: context_priority(own_depth, false),
                    attached: false,
                    // (Presentational hints come before every author rule.)
                    layer: i64::MIN,
                    specificity: 0,
                    order: 0,
                },
                origin: Origin::Author,
                declaration: d,
            });
        }
        let inline = e
            .attr("style")
            .map(parse_declaration_list)
            .unwrap_or_default();
        for d in &inline {
            normal.push(Matched {
                priority: Priority {
                    rank: rank(Origin::Author, d.important),
                    context: context_priority(own_depth, d.important),
                    attached: true,
                    layer: 0,
                    specificity: u32::MAX,
                    order: usize::MAX,
                },
                origin: Origin::Author,
                declaration: d,
            });
        }

        let parent_style = parent.and_then(|p| self.styles[p.0].clone());
        let parent_custom = parent.and_then(|p| self.customs[p.0].clone());
        let (style, custom) = self.compute(
            parent_style.as_deref(),
            parent_custom.as_deref(),
            normal,
            is_root,
        );
        if is_root {
            self.root_font_size = style.font_size;
        }
        let style = Arc::new(style);

        for pe in PseudoElement::ALL {
            let decls = pseudo.remove(&pe).unwrap_or_default();
            let wanted = match pe {
                PseudoElement::Marker => style.display == Display::ListItem,
                PseudoElement::FootnoteCall | PseudoElement::FootnoteMarker => {
                    style.float == Float::Footnote
                }
                _ => !decls.is_empty(),
            };
            if !wanted {
                continue;
            }
            let (ps, _) = self.compute(Some(&style), Some(&custom), decls, false);
            let generates = match pe {
                PseudoElement::Marker => true,
                _ => matches!(ps.content, Content::Items(..)) && ps.display != Display::None,
            };
            if generates {
                self.pseudo.insert((id, pe), Arc::new(ps));
            }
        }

        self.styles[id.0] = Some(style);
        self.customs[id.0] = Some(Arc::new(custom));
    }

    /// Runs the cascade for one element (or pseudo-element) and computes its values.
    fn compute(
        &mut self,
        parent: Option<&ComputedStyle>,
        parent_custom: Option<&HashMap<String, String>>,
        mut matched: Vec<Matched>,
        is_root: bool,
    ) -> (ComputedStyle, HashMap<String, String>) {
        matched.sort_by_key(|m| m.priority);
        let initial = ComputedStyle::initial();
        let inherited_from = parent.unwrap_or(&initial);

        // Custom properties: own declarations override inherited values, then var()
        // references are resolved against the combined raw values.
        let mut custom: HashMap<String, String> = parent_custom.cloned().unwrap_or_default();
        let mut own: Vec<String> = Vec::new();
        for m in &matched {
            let d = m.declaration;
            if d.name.starts_with("--") {
                match d.value.trim().to_ascii_lowercase().as_str() {
                    "initial" => {
                        custom.remove(&d.name);
                    }
                    "inherit" | "unset" | "revert" | "revert-layer" => {
                        match parent_custom.and_then(|p| p.get(&d.name)) {
                            Some(v) => custom.insert(d.name.clone(), v.clone()),
                            None => custom.remove(&d.name),
                        };
                    }
                    _ => {
                        custom.insert(d.name.clone(), d.value.clone());
                        own.push(d.name.clone());
                    }
                }
            }
        }
        let raw = custom.clone();
        for name in own {
            match raw.get(&name).and_then(|v| substitute_vars(v, &raw)) {
                Some(v) => custom.insert(name, v),
                None => custom.remove(&name),
            };
        }

        // Longhand candidates in increasing priority. A value that fails to parse is
        // skipped, so a lower-priority declaration applies, as if the invalid one had
        // been dropped at parse time; a value with an unresolvable var() is `unset`.
        let mut candidates: HashMap<String, Vec<(String, Origin)>> = HashMap::new();
        for m in &matched {
            let d = m.declaration;
            if d.name.starts_with("--") {
                continue;
            }
            let value = if d.value.to_ascii_lowercase().contains("var(") {
                substitute_vars(&d.value, &custom).unwrap_or_else(|| "unset".to_owned())
            } else {
                d.value.clone()
            };
            match shorthands::expand(&d.name, &value) {
                None => {
                    if m.origin == Origin::Author && !d.name.starts_with('-') {
                        *self
                            .diagnostics
                            .unsupported_properties
                            .entry(d.name.clone())
                            .or_default() += 1;
                    }
                }
                Some(longhands) if longhands.is_empty() => {
                    if m.origin == Origin::Author {
                        self.invalid(&d.name, &value);
                    }
                }
                Some(longhands) => {
                    for (name, v) in longhands {
                        candidates.entry(name).or_default().push((v, m.origin));
                    }
                }
            }
        }

        let mut style = ComputedStyle::inherit_from(inherited_from);
        let parent_font_size = inherited_from.font_size;
        let mut ctx = ComputeContext {
            lengths: LengthContext {
                em: parent_font_size,
                rem: if is_root { 16.0 } else { self.root_font_size },
                vw: self.media.width,
                vh: self.media.height,
            },
            parent_font_size,
            parent_font_weight: inherited_from.font_weight,
            color: inherited_from.color,
        };

        let mut names: Vec<&String> = candidates.keys().collect();
        names.sort_by_key(|n| match n.as_str() {
            "font-size" => 0,
            "color" => 1,
            _ => 2,
        });
        for name in names {
            for (value, origin) in candidates[name].iter().rev() {
                let applied = if shorthands::is_global_keyword(value) {
                    let keyword = value.trim().to_ascii_lowercase();
                    let inherits = match keyword.as_str() {
                        "inherit" => true,
                        "initial" => false,
                        _ => properties::is_inherited(name).unwrap_or(false),
                    };
                    let from = if inherits { inherited_from } else { &initial };
                    style.copy_property(name, from)
                } else {
                    style.set_property(name, value, &ctx) == Some(true)
                };
                if applied {
                    break;
                }
                if *origin == Origin::Author {
                    self.invalid(name, value);
                }
            }
            if name == "font-size" {
                ctx.lengths.em = style.font_size;
            } else if name == "color" {
                ctx.color = style.color;
            }
        }

        fixup(&mut style, parent, is_root);
        (style, custom)
    }

    fn invalid(&mut self, name: &str, value: &str) {
        *self
            .diagnostics
            .invalid_declarations
            .entry(format!("{name}: {value}"))
            .or_default() += 1;
    }
}

/// Adjustments that depend on several properties (CSS 2 section 9.7 and the computed
/// value rules of borders).
fn fixup(style: &mut ComputedStyle, parent: Option<&ComputedStyle>, is_root: bool) {
    if style.position == Position::Running && style.running.is_none() {
        style.position = Position::Static;
    }
    if matches!(
        style.position,
        Position::Absolute | Position::Fixed | Position::Running
    ) {
        style.float = Float::None;
    }
    let parent_is_container = parent.is_some_and(|p| {
        matches!(
            p.display,
            Display::Flex
                | Display::InlineFlex
                | Display::Grid
                | Display::InlineGrid
                | Display::GridLanes
                | Display::InlineGridLanes
        )
    });
    if style.display != Display::None
        && (is_root
            || style.float != Float::None
            || matches!(
                style.position,
                Position::Absolute | Position::Fixed | Position::Running
            )
            || parent_is_container)
    {
        style.display = if style.display == Display::Contents && is_root {
            Display::Block
        } else {
            style.display.blockify()
        };
    }
    // `visible` and `clip` compute to `auto` and `hidden` next to a scrolling value.
    if style.overflow_x.scrolls() || style.overflow_y.scrolls() {
        for o in [&mut style.overflow_x, &mut style.overflow_y] {
            *o = match *o {
                Overflow::Visible => Overflow::Auto,
                Overflow::Clip => Overflow::Hidden,
                other => other,
            };
        }
    }
    let color = style.color;
    for (width, bstyle, bcolor) in [
        (
            &mut style.border_top_width,
            style.border_top_style,
            &mut style.border_top_color,
        ),
        (
            &mut style.border_right_width,
            style.border_right_style,
            &mut style.border_right_color,
        ),
        (
            &mut style.border_bottom_width,
            style.border_bottom_style,
            &mut style.border_bottom_color,
        ),
        (
            &mut style.border_left_width,
            style.border_left_style,
            &mut style.border_left_color,
        ),
    ] {
        if matches!(bstyle, BorderStyle::None | BorderStyle::Hidden) {
            *width = 0.0;
        }
        if bcolor.is_none() {
            *bcolor = Some(color);
        }
    }
    if style.text_decoration_color.is_none() {
        style.text_decoration_color = Some(color);
    }
    if style.text_align == TextAlign::ThCenter {
        style.text_align = match parent.map(|p| p.text_align) {
            None | Some(TextAlign::Start | TextAlign::ThCenter) => TextAlign::Center,
            Some(inherited) => inherited,
        };
    }
    if matches!(style.content, Content::Normal) && style.display == Display::None {
        style.content = Content::None;
    }
}

/// HTML attributes that map to CSS (the HTML Standard's presentational hints), as
/// author declarations with zero specificity.
fn presentational_hints(e: &crate::dom::Element) -> Vec<Declaration> {
    let mut out = Vec::new();
    let mut push = |name: &str, value: String| {
        out.push(Declaration {
            name: name.to_owned(),
            value,
            important: false,
        })
    };
    let local = &*e.name.local;
    if &*e.name.ns != "http://www.w3.org/1999/xhtml" {
        return out;
    }
    // The size of text fields, in characters of about 0.57em, and in lines of text.
    let count = |name: &str| {
        e.attr(name)
            .and_then(|v| v.trim().parse::<u16>().ok())
            .filter(|&n| n > 0)
    };
    if local == "input"
        && let Some(n) = count("size")
    {
        push("width", format!("{}em", f32::from(n) * 0.57));
    }
    if local == "textarea" {
        if let Some(n) = count("cols") {
            push("width", format!("{}em", f32::from(n) * 0.6));
        }
        if let Some(n) = count("rows") {
            push("min-height", format!("{}em", f32::from(n) * 1.2));
        }
    }
    let dimension = |v: &str| -> Option<String> {
        let v = v.trim();
        let digits = v.trim_end_matches('%');
        let n: f32 = digits.trim_end_matches("px").parse().ok()?;
        if n < 0.0 {
            return None;
        }
        Some(if v.ends_with('%') {
            format!("{n}%")
        } else {
            format!("{n}px")
        })
    };
    if matches!(
        local,
        "img"
            | "video"
            | "canvas"
            | "iframe"
            | "embed"
            | "object"
            | "table"
            | "td"
            | "th"
            | "col"
            | "colgroup"
            | "hr"
            | "input"
    ) {
        if let Some(w) = e.attr("width").and_then(dimension) {
            push("width", w);
        }
        if let Some(h) = e.attr("height").and_then(dimension)
            && local != "col"
            && local != "colgroup"
        {
            push("height", h);
        }
    }
    if matches!(
        local,
        "td" | "th"
            | "tr"
            | "thead"
            | "tbody"
            | "tfoot"
            | "caption"
            | "p"
            | "div"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
    ) && let Some(a) = e.attr("align")
    {
        let a = a.trim().to_ascii_lowercase();
        if matches!(a.as_str(), "left" | "right" | "center" | "justify") {
            push("text-align", a);
        }
    }
    if local == "table"
        && let Some(a) = e.attr("align")
    {
        match a.trim().to_ascii_lowercase().as_str() {
            "center" => {
                push("margin-left", "auto".into());
                push("margin-right", "auto".into());
            }
            "left" => push("float", "left".into()),
            "right" => push("float", "right".into()),
            _ => {}
        }
    }
    if matches!(local, "td" | "th" | "tr" | "thead" | "tbody" | "tfoot")
        && let Some(v) = e.attr("valign")
    {
        let v = v.trim().to_ascii_lowercase();
        if matches!(v.as_str(), "top" | "middle" | "bottom" | "baseline") {
            push("vertical-align", v);
        }
    }
    if matches!(
        local,
        "body" | "table" | "tr" | "td" | "th" | "thead" | "tbody" | "tfoot"
    ) && let Some(c) = e.attr("bgcolor")
    {
        push("background-color", legacy_color(c));
    }
    if matches!(local, "td" | "th") && e.attr("nowrap").is_some() {
        push("white-space", "nowrap".into());
    }
    if local == "table" {
        if let Some(b) = e.attr("border") {
            let w = b.trim().parse::<f32>().unwrap_or(1.0);
            push("border-width", format!("{w}px"));
            push(
                "border-style",
                if w > 0.0 { "outset" } else { "none" }.into(),
            );
        }
        if let Some(s) = e.attr("cellspacing").and_then(dimension) {
            push("border-spacing", s);
        }
    }
    if local == "font" {
        if let Some(c) = e.attr("color") {
            push("color", legacy_color(c));
        }
        if let Some(f) = e.attr("face") {
            push("font-family", f.to_owned());
        }
        if let Some(s) = e.attr("size").and_then(legacy_font_size) {
            push("font-size", s.into());
        }
    }
    if local == "body"
        && let Some(c) = e.attr("text")
    {
        push("color", legacy_color(c));
    }
    if matches!(local, "ul" | "li")
        && let Some(t) = e.attr("type")
    {
        let t = t.trim().to_ascii_lowercase();
        if matches!(t.as_str(), "disc" | "circle" | "square" | "none") {
            push("list-style-type", t);
        }
    }
    // List numbering. `reversed` is handled by the box tree, which counts the items.
    if local == "ol"
        && e.attr("reversed").is_none()
        && let Some(start) = e.attr("start").and_then(|s| s.trim().parse::<i32>().ok())
    {
        push(
            "counter-reset",
            format!("list-item {}", start.saturating_sub(1)),
        );
    }
    if local == "li"
        && let Some(v) = e.attr("value").and_then(|s| s.trim().parse::<i32>().ok())
    {
        push("counter-set", format!("list-item {v}"));
    }
    out
}

/// A legacy color attribute value: named colors and hex digits with or without `#`.
fn legacy_color(value: &str) -> String {
    let v = value.trim();
    if !v.starts_with('#') && v.len() == 6 && v.chars().all(|c| c.is_ascii_hexdigit()) {
        format!("#{v}")
    } else {
        v.to_owned()
    }
}

/// The `size` attribute of `<font>` (1 to 7, optionally relative to 3).
fn legacy_font_size(value: &str) -> Option<&'static str> {
    let v = value.trim();
    let n: i32 = if let Some(r) = v.strip_prefix('+') {
        3 + r.parse::<i32>().ok()?
    } else if let Some(r) = v.strip_prefix('-') {
        3 - r.parse::<i32>().ok()?
    } else {
        v.parse().ok()?
    };
    Some(match n.clamp(1, 7) {
        1 => "x-small",
        2 => "small",
        3 => "medium",
        4 => "large",
        5 => "x-large",
        6 => "xx-large",
        _ => "xxx-large",
    })
}

/// Rules bucketed by a key of their selector's rightmost compound (an id, else a class,
/// else a tag name), so an element is only matched against rules that can apply.
struct RuleIndex {
    universal: Vec<usize>,
    by_id: HashMap<String, Vec<usize>>,
    by_class: HashMap<String, Vec<usize>>,
    by_tag: HashMap<String, Vec<usize>>,
}

impl RuleIndex {
    fn new(rules: &[IndexedRule]) -> RuleIndex {
        use selectors::parser::Component;
        let mut index = RuleIndex {
            universal: Vec::new(),
            by_id: HashMap::new(),
            by_class: HashMap::new(),
            by_tag: HashMap::new(),
        };
        for (i, rule) in rules.iter().enumerate() {
            let (mut id, mut class, mut tag) = (None, None, None);
            // Selectors with a pseudo-element start with it; they stay unindexed.
            if rule.selector.pseudo_element().is_none() {
                for c in rule.selector.iter() {
                    match c {
                        Component::ID(s) => id = Some(s.0.clone()),
                        Component::Class(s) => class = Some(s.0.clone()),
                        Component::LocalName(l) => tag = Some(l.lower_name.0.clone()),
                        _ => {}
                    }
                }
            }
            let bucket = if let Some(k) = id {
                index.by_id.entry(k).or_default()
            } else if let Some(k) = class {
                index.by_class.entry(k).or_default()
            } else if let Some(k) = tag {
                index.by_tag.entry(k).or_default()
            } else {
                &mut index.universal
            };
            bucket.push(i);
        }
        index
    }

    /// Indices of the rules that may match the element, in rule order.
    fn candidates(&self, e: &crate::dom::Element) -> Vec<usize> {
        let mut out = self.universal.clone();
        if let Some(v) = self.by_tag.get(&str::to_ascii_lowercase(&e.name.local)) {
            out.extend(v);
        }
        if let Some(id) = e.attr("id")
            && let Some(v) = self.by_id.get(id)
        {
            out.extend(v);
        }
        if let Some(classes) = e.attr("class") {
            for c in classes.split_ascii_whitespace() {
                if let Some(v) = self.by_class.get(c) {
                    out.extend(v);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// The text of a `<style>` element without the CDATA section markers that XHTML
/// documents wrap it in (`<![CDATA[ ... ]]>`), which an XML parser would remove.
fn strip_cdata(text: &str) -> &str {
    let trimmed = text.trim();
    match trimmed
        .strip_prefix("<![CDATA[")
        .and_then(|t| t.strip_suffix("]]>"))
    {
        Some(inner) => inner,
        None => text,
    }
}
