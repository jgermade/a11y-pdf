//! Rule engine and the PDF/UA-1 rule catalogue (the PDF/UA-2 one is in [`ua2`]).
//!
//! Rule identifiers follow the clause and test numbers of ISO 14289-1 as used by the
//! veraPDF PDF/UA-1 validation profile and test corpus (CC BY 4.0), so that every rule can
//! be measured against the corpus files named after it. Rule logic and wording are our own.
//! Rules the veraPDF profile does not have take test numbers from 101 on, within the clause
//! they belong to (for example `ua1-7.2-101`).

mod annotations;
mod content;
mod document;
mod fonts;
mod language;
mod nesting;
mod objects;
mod structure;
mod tables;
mod ua2;

use std::collections::HashMap;

use a11y_pdf_model::{
    Annotation, Catalog, ContentAnalysis, ContentStream, Document, ElemId, Field, ObjRef, PageInfo,
    ParentTreeValue, Severity, StructElem, StructKid, StructTree,
};

use crate::report::{Finding, Outcome, RuleResult};
use crate::xmp::{self, Xmp};

/// A standard to check against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Standard {
    /// PDF/UA-1 (ISO 14289-1), for PDF 1.7.
    Ua1,
    /// PDF/UA-2 (ISO 14289-2), for PDF 2.0.
    Ua2,
}

impl Standard {
    /// `PDF/UA-1` or `PDF/UA-2`.
    pub fn name(self) -> &'static str {
        match self {
            Standard::Ua1 => "PDF/UA-1",
            Standard::Ua2 => "PDF/UA-2",
        }
    }
}

/// Whether a rule can be decided by software or needs a human reviewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RuleKind {
    /// Fully decidable by software.
    Machine,
    /// Requires human judgment; produces [`Outcome::NeedsReview`] items.
    Human,
}

/// Description of a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuleMeta {
    /// Identifier, for example `ua1-7.1-3`.
    pub id: &'static str,
    /// Clause of ISO 14289-1 (or ISO 14289-2), for example `7.1`.
    pub clause: &'static str,
    /// Test number within the clause.
    pub test: u16,
    /// Machine or human.
    pub kind: RuleKind,
    /// Severity of a failure.
    pub severity: Severity,
    /// What the rule requires, in our own words.
    pub summary: &'static str,
    /// Matterhorn Protocol 1.1 failure conditions the rule tests (see [`crate::matterhorn`]).
    pub matterhorn: &'static [&'static str],
}

/// Everything the rules read, computed once per document.
pub(crate) struct Context<'d> {
    pub doc: &'d Document,
    pub catalog: Catalog,
    pub pages: Vec<PageInfo>,
    pub tree: Option<StructTree>,
    pub content: ContentAnalysis,
    pub xmp: Option<Result<Xmp, String>>,
    pub annotations: Vec<Annotation>,
    pub fields: Vec<Field>,
    pub outline_items: usize,
    /// Structure element containing each object reference (OBJR) kid.
    pub objr_parent: HashMap<ObjRef, ElemId>,
    /// Structure element of each MCID, keyed by (page object, stream, MCID).
    pub mcid_parent: HashMap<(Option<ObjRef>, ContentStream, i64), ElemId>,
}

impl<'d> Context<'d> {
    pub(crate) fn new(doc: &'d Document, standard: Standard) -> Self {
        let catalog = doc.catalog();
        let xmp = catalog.xmp.as_deref().map(xmp::parse);
        let mut tree = doc.structure();
        if standard == Standard::Ua2
            && let Some(tree) = &mut tree
        {
            tree.use_namespaces();
        }
        let mut objr_parent = HashMap::new();
        let mut mcid_parent = HashMap::new();
        if let Some(tree) = &tree {
            for (i, e) in tree.elements.iter().enumerate() {
                for kid in &e.kids {
                    match kid {
                        StructKid::Object { obj: Some(o), .. } => {
                            objr_parent.insert(*o, ElemId(i));
                        }
                        StructKid::Mcid { mcid, page, stream } => {
                            let s = stream.map_or(ContentStream::Page, ContentStream::Form);
                            mcid_parent.insert((*page, s, *mcid), ElemId(i));
                        }
                        _ => {}
                    }
                }
            }
        }
        Self {
            doc,
            pages: doc.pages(),
            content: doc.analyze_content(),
            annotations: doc.annotations(),
            fields: doc.form_fields(),
            outline_items: doc.outline_items(),
            tree,
            xmp,
            catalog,
            objr_parent,
            mcid_parent,
        }
    }

    /// The structure element that contains an annotation: through its OBJR, or through
    /// its `StructParent` entry in the parent tree.
    pub(crate) fn annotation_parent(&self, a: &Annotation) -> Option<ElemId> {
        let tree = self.tree.as_ref()?;
        a.obj
            .and_then(|o| self.objr_parent.get(&o).copied())
            .or_else(|| match tree.parent_tree.get(&a.struct_parent?)? {
                ParentTreeValue::Elem(Some(r)) => tree.by_obj(*r),
                _ => None,
            })
    }

    /// The structure element of an MCID on a page.
    pub(crate) fn mcid_elem(
        &self,
        page: usize,
        stream: ContentStream,
        mcid: i64,
    ) -> Option<ElemId> {
        let page_obj = self.pages.get(page).and_then(|p| p.obj);
        self.mcid_parent
            .get(&(page_obj, stream, mcid))
            .or_else(|| self.mcid_parent.get(&(None, stream, mcid)))
            .copied()
    }

    /// Whether an element or its descendants have content: marked content that draws
    /// something, or objects. Content that cannot be found counts as content.
    pub(crate) fn has_content(&self, id: ElemId) -> bool {
        let Some(tree) = self.tree.as_ref() else {
            return true;
        };
        let e = tree.elem(id);
        e.kids.iter().any(|k| match k {
            StructKid::Elem(c) => self.has_content(*c),
            StructKid::Object { .. } => true,
            StructKid::Mcid { mcid, page, stream } => self.draws(e, *mcid, *page, *stream),
        })
    }

    /// Whether marked content of an element draws something. Content that cannot be found
    /// counts as content.
    pub(crate) fn draws(
        &self,
        e: &StructElem,
        mcid: i64,
        page: Option<ObjRef>,
        stream: Option<ObjRef>,
    ) -> bool {
        let page = page.or(e.page);
        let stream = stream.map_or(ContentStream::Page, ContentStream::Form);
        self.pages
            .iter()
            .position(|p| p.obj.is_some() && p.obj == page)
            .and_then(|i| self.content.pages.get(i))
            .and_then(|p| p.mcid(stream, mcid))
            .is_none_or(|m| !m.stats.is_empty())
    }

    /// The language of an element: its own `Lang` or the nearest ancestor's.
    pub(crate) fn elem_lang(&self, id: ElemId) -> Option<&str> {
        let tree = self.tree.as_ref()?;
        let mut cur = Some(id);
        while let Some(c) = cur {
            if let Some(l) = &tree.elem(c).lang {
                return Some(l);
            }
            cur = tree.elem(c).parent;
        }
        None
    }

    /// Whether the catalog declares a language. An empty `Lang` means "unknown language"
    /// (ISO 32000-1, 14.9.2.1), so it does not count.
    pub(crate) fn has_catalog_lang(&self) -> bool {
        self.catalog
            .lang
            .as_deref()
            .is_some_and(|l| !l.trim().is_empty())
    }

    /// The parsed XMP packet, if present and well-formed.
    pub(crate) fn xmp(&self) -> Option<&Xmp> {
        self.xmp.as_ref()?.as_ref().ok()
    }
}

/// Collects the subjects a rule checked and the problems it found.
#[derive(Default)]
pub(crate) struct Sink {
    checked: usize,
    findings: Vec<Finding>,
}

impl Sink {
    /// Records one subject that satisfies the rule.
    pub(crate) fn pass(&mut self) {
        self.checked += 1;
    }

    /// Records one subject; if `ok` is false, records the finding built by `finding`.
    pub(crate) fn check(&mut self, ok: bool, finding: impl FnOnce() -> Finding) {
        self.checked += 1;
        if !ok {
            self.findings.push(finding());
        }
    }
}

pub(crate) type CheckFn = fn(&Context<'_>, &mut Sink);

/// A rule: description and check function.
pub(crate) struct Rule {
    pub meta: RuleMeta,
    pub check: CheckFn,
}

impl Rule {
    pub(crate) fn run(&self, ctx: &Context<'_>) -> RuleResult {
        let mut sink = Sink::default();
        (self.check)(ctx, &mut sink);
        let outcome = if !sink.findings.is_empty() {
            Outcome::Fail
        } else if sink.checked == 0 {
            Outcome::NotApplicable
        } else {
            Outcome::Pass
        };
        RuleResult {
            rule: self.meta.id,
            clause: self.meta.clause,
            summary: self.meta.summary,
            matterhorn: self.meta.matterhorn,
            severity: self.meta.severity,
            outcome,
            checked: sink.checked,
            findings: sink.findings,
        }
    }
}

/// Declares a machine-checkable error rule.
macro_rules! rule {
    ($clause:literal, $test:literal, $summary:literal, $check:path) => {
        $crate::rules::Rule {
            meta: $crate::rules::RuleMeta {
                id: concat!("ua1-", $clause, "-", $test),
                clause: $clause,
                test: $test,
                kind: $crate::rules::RuleKind::Machine,
                severity: a11y_pdf_model::Severity::Error,
                summary: $summary,
                matterhorn: $crate::matterhorn::for_rule(concat!("ua1-", $clause, "-", $test)),
            },
            check: $check,
        }
    };
}
pub(crate) use rule;

/// The rules of a standard, in catalogue order.
pub(crate) fn all(standard: Standard) -> Vec<Rule> {
    if standard == Standard::Ua2 {
        return ua2::rules();
    }
    let mut rules = Vec::new();
    rules.extend(document::rules());
    rules.extend(content::rules());
    rules.extend(annotations::rules());
    rules.extend(language::rules());
    rules.extend(objects::rules());
    rules.extend(tables::rules());
    rules.extend(structure::rules());
    rules.extend(fonts::rules());
    rules.sort_by(|a, b| {
        let key = |m: &RuleMeta| {
            let parts: Vec<u32> = m.clause.split('.').filter_map(|p| p.parse().ok()).collect();
            (parts, m.test)
        };
        key(&a.meta).cmp(&key(&b.meta))
    });
    rules
}

/// Descriptions of the PDF/UA-1 rules, in catalogue order.
pub fn catalogue() -> Vec<RuleMeta> {
    catalogue_of(Standard::Ua1)
}

/// Descriptions of the rules of a standard, in catalogue order.
pub fn catalogue_of(standard: Standard) -> Vec<RuleMeta> {
    all(standard).into_iter().map(|r| r.meta).collect()
}
