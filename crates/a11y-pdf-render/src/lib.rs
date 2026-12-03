//! HTML to PDF/UA-1 renderer.
//!
//! The engine is an own, pagination-native engine (see
//! `ROADMAP/2026-12-02/renderer-scope.md`). This crate currently holds the HTML parser
//! ([`dom`]), the CSS parser ([`css`]), the style system ([`style`]), the box tree
//! ([`boxes`]), text shaping and line breaking ([`text`]) and paginated layout
//! ([`layout`]) and PDF output ([`pdf`]; untagged for now).

pub mod boxes;
pub mod css;
pub mod dom;
pub mod layout;
pub mod pdf;
pub mod style;
pub mod text;
