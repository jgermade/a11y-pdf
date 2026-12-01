//! Rule engine and the PDF/UA-1 rule catalogue.
//!
//! Rule identifiers follow the clause and test numbers of ISO 14289-1 as used by the
//! veraPDF PDF/UA-1 validation profile and test corpus (CC BY 4.0), so that every rule can
//! be measured against the corpus files named after it. Rule logic and wording are our own.

mod content;
mod document;
mod fonts;
mod structure;

use a11y_pdf_model::{Catalog, ContentAnalysis, Document, PageInfo, Severity, StructTree};

use crate::report::{Finding, Outcome, RuleResult};
use crate::xmp::{self, Xmp};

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
    /// Clause of ISO 14289-1, for example `7.1`.
    pub clause: &'static str,
    /// Test number within the clause.
    pub test: u16,
    /// Machine or human.
    pub kind: RuleKind,
    /// Severity of a failure.
    pub severity: Severity,
    /// What the rule requires, in our own words.
    pub summary: &'static str,
}

/// Everything the rules read, computed once per document.
pub(crate) struct Context<'d> {
    pub doc: &'d Document,
    pub catalog: Catalog,
    pub pages: Vec<PageInfo>,
    pub tree: Option<StructTree>,
    pub content: ContentAnalysis,
    pub xmp: Option<Result<Xmp, String>>,
}

impl<'d> Context<'d> {
    pub(crate) fn new(doc: &'d Document) -> Self {
        let catalog = doc.catalog();
        let xmp = catalog.xmp.as_deref().map(xmp::parse);
        Self {
            doc,
            pages: doc.pages(),
            tree: doc.structure(),
            content: doc.analyze_content(),
            xmp,
            catalog,
        }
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
            },
            check: $check,
        }
    };
}
pub(crate) use rule;

/// All rules, in catalogue order.
pub(crate) fn all() -> Vec<Rule> {
    let mut rules = Vec::new();
    rules.extend(document::rules());
    rules.extend(content::rules());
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

/// Descriptions of all rules, in catalogue order.
pub fn catalogue() -> Vec<RuleMeta> {
    all().into_iter().map(|r| r.meta).collect()
}
