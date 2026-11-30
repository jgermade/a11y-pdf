//! PDF reading model for the accessibility checker.
//!
//! Built on `hayro-syntax` (see `RECORD/2026-11-30.parser-spike.completed.md`), plus an
//! own file-structure validator, because `hayro` repairs damaged files silently.
//!
//! Scope (see `ROADMAP/2026-11-30/checker-scope.md`): file structure, catalog and
//! metadata, pages, the logical structure tree; marked content, text and fonts follow.

mod diagnostic;
mod document;
mod lexer;
mod objref;
pub mod structure;
pub mod syntax;
pub mod text;

pub use diagnostic::{Diagnostic, DiagnosticCode};
pub use document::{Catalog, Document, Encryption, LoadError, LoadErrorKind, PageInfo};
pub use hayro_syntax;
pub use objref::{ObjRef, Severity};
pub use structure::{ElemId, ParentTreeValue, RoleResolution, StructElem, StructKid, StructTree};
