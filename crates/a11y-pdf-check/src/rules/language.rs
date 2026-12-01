//! Natural-language rules (ISO 14289-1, 7.2): every text has a determinable language.

use a11y_pdf_model::ElemId;

use super::{Context, Rule, Sink, rule};
use crate::report::Finding;

pub(super) fn rules() -> Vec<Rule> {
    vec![
        rule!(
            "7.2",
            2,
            "Outline (bookmark) text has a language: the catalog declares Lang.",
            outlines
        ),
        rule!(
            "7.2",
            21,
            "ActualText of structure elements has a language (own, inherited or catalog Lang).",
            actual_text
        ),
        rule!(
            "7.2",
            22,
            "Alt of structure elements has a language (own, inherited or catalog Lang).",
            alt
        ),
        rule!(
            "7.2",
            23,
            "E (expansion) of structure elements has a language (own, inherited or catalog Lang).",
            expansion
        ),
        rule!(
            "7.2",
            24,
            "Annotation Contents has a language (language escape or catalog Lang).",
            annotation_contents
        ),
        rule!(
            "7.2",
            25,
            "Form field TU has a language (language escape or catalog Lang).",
            field_tu
        ),
        rule!(
            "7.2",
            30,
            "ActualText of Span marked content has a language.",
            span_actual_text
        ),
        rule!(
            "7.2",
            31,
            "Alt of Span marked content has a language.",
            span_alt
        ),
        rule!(
            "7.2",
            32,
            "E of Span marked content has a language.",
            span_expansion
        ),
        rule!("7.2", 34, "Text in page content has a language.", page_text),
    ]
}

fn outlines(c: &Context<'_>, s: &mut Sink) {
    for _ in 0..c.outline_items {
        s.check(c.has_catalog_lang(), || {
            Finding::new(format!(
                "the document has {} outline items and no catalog Lang",
                c.outline_items
            ))
        });
    }
}

fn elem_text(
    c: &Context<'_>,
    s: &mut Sink,
    name: &str,
    has: impl Fn(&a11y_pdf_model::StructElem) -> bool,
) {
    let Some(tree) = &c.tree else { return };
    for (i, e) in tree.elements.iter().enumerate() {
        if !has(e) {
            continue;
        }
        let id = ElemId(i);
        s.check(c.has_catalog_lang() || c.elem_lang(id).is_some(), || {
            Finding::new(format!(
                "{} has {name} but no language is determined",
                e.raw_type
            ))
            .object(e.obj)
            .path(tree.path(id))
        });
    }
}

fn actual_text(c: &Context<'_>, s: &mut Sink) {
    elem_text(c, s, "ActualText", |e| e.actual_text.is_some());
}

fn alt(c: &Context<'_>, s: &mut Sink) {
    elem_text(c, s, "Alt", |e| e.alt.is_some());
}

fn expansion(c: &Context<'_>, s: &mut Sink) {
    elem_text(c, s, "E", |e| e.expansion.is_some());
}

/// Whether the structure element enclosing an annotation declares its own `Lang` (not
/// inherited: the corpus shows that an ancestor's `Lang` does not count).
fn annotation_lang(c: &Context<'_>, a: &a11y_pdf_model::Annotation) -> bool {
    let (Some(tree), Some(id)) = (&c.tree, c.annotation_parent(a)) else {
        return false;
    };
    tree.elem(id).lang.is_some()
}

fn annotation_contents(c: &Context<'_>, s: &mut Sink) {
    for a in &c.annotations {
        let Some(t) = &a.contents else { continue };
        s.check(
            c.has_catalog_lang() || t.has_language_escape || annotation_lang(c, a),
            || {
                Finding::new("annotation Contents has no language".to_string())
                    .object(a.obj)
                    .page(a.page)
            },
        );
    }
}

fn field_tu(c: &Context<'_>, s: &mut Sink) {
    for f in &c.fields {
        let Some(t) = &f.tu else { continue };
        // The widgets of the field: separate widget annotations, or the field itself.
        let widget_lang = c
            .annotations
            .iter()
            .filter(|a| {
                f.obj.is_some()
                    && (a.obj == f.obj || a.field.as_ref().is_some_and(|w| w.obj == f.obj))
            })
            .any(|a| annotation_lang(c, a));
        s.check(
            c.has_catalog_lang() || t.has_language_escape || widget_lang,
            || {
                let name = f.name.as_deref().unwrap_or("unnamed");
                Finding::new(format!("TU of form field \"{name}\" has no language")).object(f.obj)
            },
        );
    }
}

fn span_text(c: &Context<'_>, s: &mut Sink, key: &str) {
    for p in &c.content.pages {
        for t in p.span_texts.iter().filter(|t| t.key == key) {
            let structure_lang = t
                .mcid
                .and_then(|(stream, mcid)| c.mcid_elem(p.index, stream, mcid))
                .and_then(|id| c.elem_lang(id))
                .is_some();
            s.check(
                c.has_catalog_lang() || t.has_lang || t.inherits_lang || structure_lang,
                || {
                    Finding::new(format!(
                        "Span marked content has {key} but no language is determined"
                    ))
                    .page(p.index)
                },
            );
        }
    }
}

fn span_actual_text(c: &Context<'_>, s: &mut Sink) {
    span_text(c, s, "ActualText");
}

fn span_alt(c: &Context<'_>, s: &mut Sink) {
    span_text(c, s, "Alt");
}

fn span_expansion(c: &Context<'_>, s: &mut Sink) {
    span_text(c, s, "E");
}

fn page_text(c: &Context<'_>, s: &mut Sink) {
    for p in &c.content.pages {
        let glyphs = p.untagged.glyphs
            + p.artifacts.glyphs
            + p.marked.iter().map(|m| m.stats.glyphs).sum::<usize>();
        if glyphs == 0 {
            continue;
        }
        if c.has_catalog_lang() {
            s.pass();
            continue;
        }
        let mut without = p.untagged.glyphs - p.untagged.glyphs_with_lang + p.artifacts.glyphs
            - p.artifacts.glyphs_with_lang;
        for m in &p.marked {
            let from_structure = c
                .mcid_elem(p.index, m.stream, m.mcid)
                .and_then(|id| c.elem_lang(id))
                .is_some();
            if !from_structure {
                without += m.stats.glyphs - m.stats.glyphs_with_lang;
            }
        }
        s.check(without == 0, || {
            Finding::new(format!(
                "{without} of {glyphs} glyphs have no language (no catalog Lang)"
            ))
            .page(p.index)
        });
    }
}
