//! PDF reading model for the accessibility checker.
//!
//! Built on `hayro-syntax` (see `RECORD/2026-11-30.parser-spike.completed.md`), plus an
//! own file-structure validator, because `hayro` repairs damaged files silently.
//!
//! Scope (see `ROADMAP/2026-11-30/checker-scope.md`): file structure, catalog and
//! metadata, pages, the logical structure tree, and marked content with Unicode text
//! (via `hayro-interpret`), and the fonts used for text with their glyph-level usage.

pub mod agl;
pub mod annotations;
pub mod content;
mod diagnostic;
mod document;
pub mod fonts;
mod lexer;
mod objref;
pub mod structure;
pub mod syntax;
pub mod text;

pub use annotations::{Annotation, Field, Text};
pub use content::{
    ContentAnalysis, ContentStats, ContentStream, MarkedContent, PageContent, SpanText,
};
pub use diagnostic::{Diagnostic, DiagnosticCode};
pub use document::{Catalog, Document, Encryption, LoadError, LoadErrorKind, PageInfo};
pub use fonts::{
    CharSetDiff, CidFontInfo, CidSystemInfo, CidToGidMap, EmbeddedProgram, FontEncoding,
    FontFileKey, FontInfo, FontKey, FontUsage,
};
pub use hayro_syntax;
pub use objref::{ObjRef, Severity};
pub use structure::{
    ElemId, ParentTreeValue, RoleResolution, StructElem, StructKid, StructTree, TableAttributes,
};
