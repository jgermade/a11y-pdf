//! PDF/UA accessibility checker: rule engine, rule catalogue and reports.
//!
//! ```no_run
//! let doc = a11y_pdf_model::Document::load(std::fs::read("file.pdf").unwrap()).unwrap();
//! let report = a11y_pdf_check::check(&doc);
//! println!("{}", report.to_text());
//! ```
//!
//! See `ROADMAP/2026-11-30/checker-scope.md` for the rule model and coverage plan. Rule
//! numbering follows the ISO 14289-1 clauses and test numbers of the veraPDF PDF/UA-1
//! validation profile (CC BY 4.0); see `NOTICE.md`.

pub mod matterhorn;
mod report;
mod rules;
mod xmp;

pub use a11y_pdf_model::{ObjRef, Severity};
pub use report::{Finding, Outcome, Report, ReportDiagnostic, RuleResult};
pub use rules::{RuleKind, RuleMeta, catalogue};

use a11y_pdf_model::Document;

/// Checks a document against PDF/UA-1.
pub fn check(doc: &Document) -> Report {
    let ctx = rules::Context::new(doc);
    let results = rules::all().iter().map(|r| r.run(&ctx)).collect();
    let mut diagnostics: Vec<ReportDiagnostic> = doc
        .syntax()
        .diagnostics
        .iter()
        .chain(ctx.tree.iter().flat_map(|t| t.diagnostics.iter()))
        .chain(ctx.content.pages.iter().flat_map(|p| p.diagnostics.iter()))
        .map(|d| ReportDiagnostic {
            code: d.code.id(),
            severity: d.code.severity(),
            message: d.message.clone(),
            offset: d.offset,
            object: d.object,
        })
        .collect();
    if let Some(Err(e)) = &ctx.xmp {
        diagnostics.push(ReportDiagnostic {
            code: "metadata.xmp-invalid",
            severity: Severity::Error,
            message: format!("the XMP metadata is not well-formed XML: {e}"),
            offset: None,
            object: None,
        });
    }
    Report {
        standard: "PDF/UA-1",
        results,
        diagnostics,
    }
}
