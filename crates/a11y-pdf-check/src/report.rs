//! Check results and their text and JSON renderings.

use std::fmt::Write as _;

use a11y_pdf_model::{ObjRef, Severity};
use serde::Serialize;

/// Outcome of a rule for a whole document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    /// Every subject of the rule satisfies it.
    Pass,
    /// At least one subject violates the rule.
    Fail,
    /// A human must decide (for example, the quality of alternate text).
    NeedsReview,
    /// The document has nothing the rule applies to.
    NotApplicable,
}

/// One problem found by a rule, with the evidence needed to locate it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    /// Human-readable explanation.
    pub message: String,
    /// Object the finding is about, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object: Option<ObjRef>,
    /// Zero-based page index, if the finding is on a page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<usize>,
    /// Path of structure types from the root, for example `Document/Sect/Figure`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub struct_path: Option<String>,
}

impl Finding {
    /// A finding with a message only.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            object: None,
            page: None,
            struct_path: None,
        }
    }

    /// Sets the object.
    pub fn object(mut self, object: Option<ObjRef>) -> Self {
        self.object = object;
        self
    }

    /// Sets the page.
    pub fn page(mut self, page: usize) -> Self {
        self.page = Some(page);
        self
    }

    /// Sets the structure path.
    pub fn path(mut self, path: String) -> Self {
        self.struct_path = Some(path);
        self
    }
}

/// Result of one rule.
#[derive(Debug, Clone, Serialize)]
pub struct RuleResult {
    /// Rule identifier, for example `ua1-7.1-3`.
    pub rule: &'static str,
    /// Clause of ISO 14289-1.
    pub clause: &'static str,
    /// What the rule requires.
    pub summary: &'static str,
    /// Matterhorn Protocol 1.1 failure conditions the rule tests.
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    pub matterhorn: &'static [&'static str],
    /// Severity of a failure.
    pub severity: Severity,
    /// Outcome for the document.
    pub outcome: Outcome,
    /// Number of subjects checked (elements, fonts, pages...).
    pub checked: usize,
    /// Problems found.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<Finding>,
}

/// A problem found while reading the file (not a rule result).
#[derive(Debug, Clone, Serialize)]
pub struct ReportDiagnostic {
    /// Stable code, for example `syntax.xref-offset`.
    pub code: &'static str,
    /// Severity.
    pub severity: Severity,
    /// Explanation.
    pub message: String,
    /// Byte offset, if relevant.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<usize>,
    /// Object, if relevant.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object: Option<ObjRef>,
}

/// Result of checking one document.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    /// Standard checked against.
    pub standard: &'static str,
    /// One result per rule of the catalogue, in catalogue order.
    pub results: Vec<RuleResult>,
    /// Problems found while reading the file.
    pub diagnostics: Vec<ReportDiagnostic>,
}

impl Report {
    /// Whether no rule failed.
    pub fn passed(&self) -> bool {
        self.failures().next().is_none()
    }

    /// Rules that failed.
    pub fn failures(&self) -> impl Iterator<Item = &RuleResult> {
        self.results.iter().filter(|r| r.outcome == Outcome::Fail)
    }

    /// Result of a rule by identifier.
    pub fn result(&self, rule: &str) -> Option<&RuleResult> {
        self.results.iter().find(|r| r.rule == rule)
    }

    /// Pretty-printed JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("report serializes")
    }

    /// Human-readable text.
    pub fn to_text(&self) -> String {
        let applicable = self
            .results
            .iter()
            .filter(|r| r.outcome != Outcome::NotApplicable)
            .count();
        let failed = self.failures().count();
        let mut out = String::new();
        let verdict = if failed == 0 { "PASS" } else { "FAIL" };
        let _ = writeln!(
            out,
            "{} check: {verdict} ({failed} of {applicable} applicable rules failed, {} rules in the catalogue)",
            self.standard,
            self.results.len()
        );
        for r in self.failures() {
            let _ = writeln!(out, "\n  FAIL {}  {}", r.rule, r.summary);
            for f in r.findings.iter().take(20) {
                let mut location = Vec::new();
                if let Some(p) = f.page {
                    location.push(format!("page {}", p + 1));
                }
                if let Some(o) = f.object {
                    location.push(o.to_string());
                }
                if let Some(s) = &f.struct_path {
                    location.push(s.clone());
                }
                let at = if location.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", location.join(", "))
                };
                let _ = writeln!(out, "       - {}{at}", f.message);
            }
            if r.findings.len() > 20 {
                let _ = writeln!(out, "       ... and {} more", r.findings.len() - 20);
            }
        }
        if !self.diagnostics.is_empty() {
            let _ = writeln!(out, "\n  File-reading diagnostics:");
            for d in &self.diagnostics {
                let _ = writeln!(out, "       - [{}] {}", d.code, d.message);
            }
        }
        out
    }
}
