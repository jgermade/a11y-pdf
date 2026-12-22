//! PDF/UA accessibility checker: rule engine, rule catalogue and reports.
//!
//! ```no_run
//! let doc = a11y_pdf_model::Document::load(std::fs::read("file.pdf").unwrap()).unwrap();
//! let report = a11y_pdf_check::check(&doc);
//! println!("{}", report.to_text());
//! ```
//!
//! See `ROADMAP/2026-11-30/checker-scope.md` for the rule model and coverage plan. Rule
//! numbering follows the ISO 14289-1 (and ISO 14289-2) clauses and test numbers of the
//! veraPDF PDF/UA-1 and PDF/UA-2 validation profiles (CC BY 4.0); see `NOTICE.md`.

pub mod matterhorn;
mod report;
mod rules;
mod xmp;

pub use a11y_pdf_model::{ObjRef, Severity};
pub use report::{Finding, Outcome, Report, ReportDiagnostic, RuleResult};
pub use rules::{RuleKind, RuleMeta, Standard, catalogue, catalogue_of};

use a11y_pdf_model::Document;

/// The standard a document says it conforms to: PDF/UA-2 when its metadata has
/// `pdfuaid:part` 2, and PDF/UA-1 otherwise.
pub fn declared_standard(doc: &Document) -> Standard {
    let part = doc
        .catalog()
        .xmp
        .and_then(|x| xmp::parse(&x).ok())
        .and_then(|x| x.part);
    match part {
        Some(p) if p.value == "2" => Standard::Ua2,
        _ => Standard::Ua1,
    }
}

/// Checks a document against PDF/UA-1.
pub fn check(doc: &Document) -> Report {
    check_against(doc, Standard::Ua1)
}

/// Checks a document against a standard.
pub fn check_against(doc: &Document, standard: Standard) -> Report {
    let ctx = rules::Context::new(doc, standard);
    let results = rules::all(standard).iter().map(|r| r.run(&ctx)).collect();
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
        standard: standard.name(),
        results,
        diagnostics,
    }
}
