//! CSS parsing: style sheets, rules and declarations.
//!
//! Declarations keep their value as source text; the style system parses values when it
//! computes styles, after `var()` substitution. Paged-media at-rules (`@page` and its
//! margin boxes) are parsed natively.

pub mod media;
pub mod selector;

use cssparser::{
    AtRuleParser, CowRcStr, DeclarationParser, ParseError, Parser, ParserState,
    QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser, StyleSheetParser, Token,
    parse_important,
};
use selectors::SelectorList;

pub use media::MediaContext;
use selector::{Impl, parse_selector_list};

/// Where a style sheet comes from, which decides its place in the cascade.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Origin {
    /// The engine's default style sheet.
    UserAgent,
    /// The document's style sheets and `style` attributes.
    Author,
}

/// One declaration, with its value as source text.
#[derive(Debug, Clone, PartialEq)]
pub struct Declaration {
    /// Property name, lowercased (custom properties keep their case).
    pub name: String,
    /// Value as written, without `!important`, trimmed.
    pub value: String,
    /// Whether the declaration is `!important`.
    pub important: bool,
}

/// A style rule.
#[derive(Debug, Clone)]
pub struct StyleRule {
    /// The rule's selectors.
    pub selectors: SelectorList<Impl>,
    /// The rule's declarations, in order.
    pub declarations: Vec<Declaration>,
    /// The cascade layer it is in (CSS Cascade 5): the names from the outermost layer
    /// in; empty when it is in none.
    pub layer: Vec<String>,
}

/// A page selector of an `@page` rule, for example `chapter:first`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PageSelector {
    /// Page name, if any.
    pub name: Option<String>,
    /// Page pseudo-classes (`first`, `left`, `right`, `blank`), lowercased.
    pub pseudo_classes: Vec<String>,
}

/// An `@page` rule.
#[derive(Debug, Clone, Default)]
pub struct PageRule {
    /// Selectors; empty for a bare `@page`, which applies to every page.
    pub selectors: Vec<PageSelector>,
    /// Declarations for the page box.
    pub declarations: Vec<Declaration>,
    /// Margin boxes (`top-center`, `bottom-right`, ...) and their declarations.
    pub margin_boxes: Vec<(String, Vec<Declaration>)>,
    /// The cascade layer it is in, as for [`StyleRule::layer`].
    pub layer: Vec<String>,
    /// Its layer's place in the cascade, from [`layer_ranks`] (0 until set).
    pub layer_rank: i64,
}

impl PageRule {
    /// The cascade layer part of the priority of its declarations: later layers win for
    /// normal declarations, earlier ones for important ones.
    pub fn layer_key(&self, important: bool) -> i64 {
        if important {
            -self.layer_rank
        } else {
            self.layer_rank
        }
    }
}

/// A parsed style sheet. Rules in `@media` blocks that do not apply are dropped.
#[derive(Debug, Clone, Default)]
pub struct Stylesheet {
    /// Style rules in source order.
    pub rules: Vec<StyleRule>,
    /// `@page` rules in source order.
    pub page_rules: Vec<PageRule>,
    /// `@font-face` rules, as declaration lists.
    pub font_faces: Vec<Vec<Declaration>>,
    /// URLs of `@import` rules, in order (not loaded by the parser).
    pub imports: Vec<String>,
    /// Cascade layers, as paths of names, in the order they first appear (`@layer`
    /// statements and blocks).
    pub layers: Vec<Vec<String>>,
    /// Rules and declarations that were dropped, with the reason.
    pub errors: Vec<String>,
}

impl Stylesheet {
    /// Parses a style sheet for the given media.
    pub fn parse(css: &str, media: &MediaContext) -> Stylesheet {
        let mut sheet = Stylesheet::default();
        let mut parser = Parser::new(css);
        parse_rule_list(&mut parser, media, &mut sheet, true, &[]);
        sheet
    }
}

/// The place in the cascade of each cascade layer of `sheets` (CSS Cascade 5, section
/// 6.4), given as a path of names: layers declared earlier come first, the
/// sublayers of a layer before its own rules, and rules in no layer last. Normal
/// declarations of a higher rank win; important ones of a lower rank.
pub fn layer_ranks<'a>(
    sheets: impl IntoIterator<Item = &'a Stylesheet>,
) -> impl Fn(&[String]) -> i64 {
    // The sublayers of each layer, in order of first appearance.
    let mut children: std::collections::HashMap<Vec<String>, Vec<String>> =
        std::collections::HashMap::new();
    for sheet in sheets {
        for path in &sheet.layers {
            for i in 0..path.len() {
                let list = children.entry(path[..i].to_vec()).or_default();
                if !list.contains(&path[i]) {
                    list.push(path[i].clone());
                }
            }
        }
    }
    // A layer's key: the index of each name among its siblings, then its own rules
    // after its sublayers; ordered as a number, 15 bits a level (up to three levels
    // of nesting are told apart).
    move |path: &[String]| -> i64 {
        let mut k: Vec<i64> = (0..path.len())
            .map(|i| {
                children
                    .get(&path[..i])
                    .and_then(|l| l.iter().position(|n| *n == path[i]))
                    .map_or(0x7FFE, |v| (v as i64 + 1).min(0x7FFE))
            })
            .collect();
        k.push(0x7FFF);
        k.resize(4, 0);
        k[..4].iter().fold(0, |rank, part| (rank << 15) | part)
    }
}

/// Parses the declarations of a `style` attribute.
pub fn parse_declaration_list(css: &str) -> Vec<Declaration> {
    let mut parser = Parser::new(css);
    parse_declarations(&mut parser)
}

fn parse_rule_list(
    input: &mut Parser,
    media: &MediaContext,
    sheet: &mut Stylesheet,
    top: bool,
    layer: &[String],
) {
    let mut rules = Vec::new();
    {
        let mut p = TopLevel {
            media,
            top,
            layer: layer.to_vec(),
        };
        let iter = StyleSheetParser::new(input, &mut p);
        for item in iter {
            match item {
                Ok(rule) => rules.push(rule),
                Err((e, slice, _)) => sheet.errors.push(format!("dropped rule {slice:?}: {e:?}")),
            }
        }
    }
    for rule in rules {
        match rule {
            Rule::Style(r) => sheet.rules.push(r),
            Rule::Page(r) => sheet.page_rules.push(r),
            Rule::FontFace(d) => sheet.font_faces.push(d),
            Rule::Import(u) => sheet.imports.push(u),
            Rule::Layers(paths) => sheet.layers.extend(paths),
            Rule::Group(inner) => {
                sheet.rules.extend(inner.rules);
                sheet.page_rules.extend(inner.page_rules);
                sheet.font_faces.extend(inner.font_faces);
                sheet.layers.extend(inner.layers);
                sheet.errors.extend(inner.errors);
            }
            Rule::Ignored => {}
        }
    }
}

enum Rule {
    Style(StyleRule),
    Page(PageRule),
    FontFace(Vec<Declaration>),
    Import(String),
    /// Rules of a conditional group (`@media`, `@supports`, `@layer`) that applies.
    Group(Stylesheet),
    /// `@layer a, b;`: the order of layers.
    Layers(Vec<Vec<String>>),
    Ignored,
}

enum AtPrelude {
    Media(bool),
    Group,
    /// `@layer`, with the layer names (paths below the enclosing layer); none for an
    /// anonymous layer.
    Layer(Vec<Vec<String>>),
    Page(Vec<PageSelector>),
    FontFace,
    Import(String),
    Ignored,
}

struct TopLevel<'m> {
    media: &'m MediaContext,
    top: bool,
    /// The cascade layer the rules are in.
    layer: Vec<String>,
}

/// Names anonymous cascade layers apart.
static ANONYMOUS_LAYERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl<'i> QualifiedRuleParser<'i> for TopLevel<'_> {
    type Prelude = SelectorList<Impl>;
    type QualifiedRule = Rule;
    type Error = ();

    fn parse_prelude(&mut self, input: &mut Parser<'i>) -> Result<Self::Prelude, ParseError<()>> {
        parse_selector_list(input).map_err(|_| ParseError::custom(()))
    }

    fn parse_block(
        &mut self,
        prelude: Self::Prelude,
        _start: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<Rule, ParseError<()>> {
        Ok(Rule::Style(StyleRule {
            selectors: prelude,
            declarations: parse_declarations(input),
            layer: self.layer.clone(),
        }))
    }
}

impl<'i> AtRuleParser<'i> for TopLevel<'_> {
    type Prelude = AtPrelude;
    type AtRule = Rule;
    type Error = ();

    fn parse_prelude(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
    ) -> Result<AtPrelude, ParseError<()>> {
        let start = input.position();
        while input.next().is_ok() {}
        let text = input.slice_from(start).trim().to_owned();
        Ok(match name.to_ascii_lowercase().as_str() {
            "media" => AtPrelude::Media(self.media.matches_query_list(&text)),
            "supports" | "container" => AtPrelude::Group,
            "layer" => AtPrelude::Layer(
                text.split(',')
                    .map(str::trim)
                    .filter(|n| !n.is_empty())
                    .map(|n| n.split('.').map(|p| p.trim().to_owned()).collect())
                    .collect(),
            ),
            "page" => AtPrelude::Page(parse_page_selectors(&text)),
            "font-face" => AtPrelude::FontFace,
            "import" if self.top => AtPrelude::Import(import_url(&text)),
            _ => AtPrelude::Ignored,
        })
    }

    fn rule_without_block(&mut self, prelude: AtPrelude, _start: &ParserState) -> Result<Rule, ()> {
        match prelude {
            AtPrelude::Import(url) => Ok(Rule::Import(url)),
            AtPrelude::Layer(names) => Ok(Rule::Layers(
                names
                    .into_iter()
                    .map(|n| [self.layer.clone(), n].concat())
                    .collect(),
            )),
            // `@layer a, b;` only declares layer order; `@namespace` and `@charset` need
            // no action for HTML documents.
            AtPrelude::Group | AtPrelude::Ignored => Ok(Rule::Ignored),
            _ => Err(()),
        }
    }

    fn parse_block(
        &mut self,
        prelude: AtPrelude,
        _start: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<Rule, ParseError<()>> {
        Ok(match prelude {
            AtPrelude::Media(false) | AtPrelude::Ignored | AtPrelude::Import(_) => Rule::Ignored,
            AtPrelude::Media(true) | AtPrelude::Group => {
                let mut inner = Stylesheet::default();
                parse_rule_list(input, self.media, &mut inner, false, &self.layer);
                Rule::Group(inner)
            }
            AtPrelude::Layer(names) => {
                // One name, or none for an anonymous layer.
                let name = names.into_iter().next().unwrap_or_else(|| {
                    let n = ANONYMOUS_LAYERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    vec![format!("\u{0}anonymous{n}")]
                });
                let path = [self.layer.clone(), name].concat();
                let mut inner = Stylesheet {
                    layers: vec![path.clone()],
                    ..Stylesheet::default()
                };
                parse_rule_list(input, self.media, &mut inner, false, &path);
                Rule::Group(inner)
            }
            AtPrelude::Page(selectors) => {
                let mut rule = parse_page_block(input, selectors);
                rule.layer = self.layer.clone();
                Rule::Page(rule)
            }
            AtPrelude::FontFace => Rule::FontFace(parse_declarations(input)),
        })
    }
}

/// Extracts the URL of an `@import` prelude (`url(x)`, `"x"` or `url("x")`).
fn import_url(prelude: &str) -> String {
    let mut p = Parser::new(prelude);
    p.expect_url_or_string()
        .map(|u| u.as_ref().to_owned())
        .unwrap_or_default()
}

fn parse_page_selectors(text: &str) -> Vec<PageSelector> {
    text.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            let mut parts = s.split(':');
            let name = parts.next().map(str::trim).filter(|n| !n.is_empty());
            PageSelector {
                name: name.map(str::to_owned),
                pseudo_classes: parts.map(|p| p.trim().to_ascii_lowercase()).collect(),
            }
        })
        .collect()
}

/// Parses a declaration block, dropping invalid declarations and nested rules.
fn parse_declarations(input: &mut Parser) -> Vec<Declaration> {
    let mut p = Declarations;
    RuleBodyParser::new(input, &mut p)
        .filter_map(|r| r.ok().flatten())
        .collect()
}

fn parse_page_block(input: &mut Parser, selectors: Vec<PageSelector>) -> PageRule {
    let mut rule = PageRule {
        selectors,
        ..PageRule::default()
    };
    let mut p = PageBody;
    for item in RuleBodyParser::new(input, &mut p).flatten() {
        match item {
            PageItem::Declaration(d) => rule.declarations.push(d),
            PageItem::MarginBox(name, decls) => rule.margin_boxes.push((name, decls)),
        }
    }
    rule
}

/// Reads a declaration value as source text, detecting a trailing `!important`.
fn declaration_value<'i>(
    name: CowRcStr<'i>,
    input: &mut Parser<'i>,
) -> Result<Declaration, ParseError<()>> {
    let start = input.position();
    let mut end = start;
    let mut important = false;
    loop {
        if input
            .try_parse(|i| {
                parse_important(i)?;
                i.expect_exhausted()
            })
            .is_ok()
        {
            important = true;
            break;
        }
        let opens_block = match input.next_including_whitespace_and_comments() {
            Err(_) => break,
            Ok(t) => matches!(
                t,
                Token::Function(_)
                    | Token::ParenthesisBlock
                    | Token::SquareBracketBlock
                    | Token::CurlyBracketBlock
            ),
        };
        if opens_block {
            // Consume the block now, so the position is after its closing bracket.
            let _ = input.parse_nested_block(|i| {
                while i.next_including_whitespace_and_comments().is_ok() {}
                Ok::<(), ParseError<()>>(())
            });
        }
        end = input.position();
    }
    let value = input.slice(start..end).trim().to_owned();
    if value.is_empty() {
        return Err(ParseError::custom(()));
    }
    let name = if name.starts_with("--") {
        name.as_ref().to_owned()
    } else {
        name.to_ascii_lowercase()
    };
    Ok(Declaration {
        name,
        value,
        important,
    })
}

struct Declarations;

impl<'i> DeclarationParser<'i> for Declarations {
    type Declaration = Option<Declaration>;
    type Error = ();

    fn parse_value(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
        _start: &ParserState,
    ) -> Result<Option<Declaration>, ParseError<()>> {
        declaration_value(name, input).map(Some)
    }
}

impl<'i> AtRuleParser<'i> for Declarations {
    type Prelude = ();
    type AtRule = Option<Declaration>;
    type Error = ();
}

impl<'i> QualifiedRuleParser<'i> for Declarations {
    type Prelude = ();
    type QualifiedRule = Option<Declaration>;
    type Error = ();
}

impl<'i> RuleBodyItemParser<'i, Option<Declaration>, ()> for Declarations {
    fn parse_declarations(&self) -> bool {
        true
    }

    fn parse_qualified(&self) -> bool {
        false
    }
}

enum PageItem {
    Declaration(Declaration),
    MarginBox(String, Vec<Declaration>),
}

struct PageBody;

const MARGIN_BOXES: [&str; 16] = [
    "top-left-corner",
    "top-left",
    "top-center",
    "top-right",
    "top-right-corner",
    "bottom-left-corner",
    "bottom-left",
    "bottom-center",
    "bottom-right",
    "bottom-right-corner",
    "left-top",
    "left-middle",
    "left-bottom",
    "right-top",
    "right-middle",
    "right-bottom",
];

impl<'i> DeclarationParser<'i> for PageBody {
    type Declaration = PageItem;
    type Error = ();

    fn parse_value(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
        _start: &ParserState,
    ) -> Result<PageItem, ParseError<()>> {
        declaration_value(name, input).map(PageItem::Declaration)
    }
}

impl<'i> AtRuleParser<'i> for PageBody {
    type Prelude = String;
    type AtRule = PageItem;
    type Error = ();

    fn parse_prelude(
        &mut self,
        name: CowRcStr<'i>,
        _input: &mut Parser<'i>,
    ) -> Result<String, ParseError<()>> {
        let name = name.to_ascii_lowercase();
        // `@footnote` (CSS GCPM 3, section 2.4) is kept with the margin boxes.
        if MARGIN_BOXES.contains(&name.as_str()) || name == "footnote" {
            Ok(name)
        } else {
            Err(ParseError::custom(()))
        }
    }

    fn parse_block(
        &mut self,
        prelude: String,
        _start: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<PageItem, ParseError<()>> {
        Ok(PageItem::MarginBox(prelude, parse_declarations(input)))
    }
}

impl<'i> QualifiedRuleParser<'i> for PageBody {
    type Prelude = ();
    type QualifiedRule = PageItem;
    type Error = ();
}

impl<'i> RuleBodyItemParser<'i, PageItem, ()> for PageBody {
    fn parse_declarations(&self) -> bool {
        true
    }

    fn parse_qualified(&self) -> bool {
        false
    }
}
