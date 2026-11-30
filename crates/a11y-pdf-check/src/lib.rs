//! PDF/UA accessibility checker: rule engine, rule catalogue and results model.
//!
//! See `ROADMAP/2026-11-30/checker-scope.md` for the rule model and coverage plan.

/// Whether a rule can be decided by software or needs a human reviewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RuleKind {
    /// Fully decidable by software.
    Machine,
    /// Requires human judgment; produces [`Outcome::NeedsReview`] items.
    Human,
}

/// Severity of a failed rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Severity {
    /// Informational note.
    Info,
    /// Best-practice issue that does not break conformance.
    Warning,
    /// Conformance failure.
    Error,
}

/// Outcome of evaluating one rule against one subject.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Outcome {
    /// The subject satisfies the rule.
    Pass,
    /// The subject violates the rule.
    Fail,
    /// A human must decide (for example, the quality of alternate text).
    NeedsReview,
}

/// Indirect object reference (`num gen R`) used as evidence in findings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ObjRef {
    /// Object number.
    pub num: u32,
    /// Generation number.
    pub generation: u16,
}

/// Axis-aligned rectangle in PDF user space (points).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BBox {
    /// Left edge.
    pub x0: f32,
    /// Bottom edge.
    pub y0: f32,
    /// Right edge.
    pub x1: f32,
    /// Top edge.
    pub y1: f32,
}

/// One result of the checker, with the evidence needed to locate it.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    /// Rule identifier, for example `pdfua1.13-004`.
    pub rule_id: String,
    /// Result of the evaluation.
    pub outcome: Outcome,
    /// Severity when the outcome is not a pass.
    pub severity: Severity,
    /// Human-readable explanation.
    pub message: String,
    /// Object the finding is about, if any.
    pub object: Option<ObjRef>,
    /// Zero-based page index, if the finding is on a page.
    pub page: Option<usize>,
    /// Path of structure types from the root, for example `Document/Sect/Figure`.
    pub struct_path: Option<String>,
    /// Location on the page, if known.
    pub bbox: Option<BBox>,
}
