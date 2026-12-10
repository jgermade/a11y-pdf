//! HTML to PDF/UA-1 renderer.
//!
//! The engine is an own, pagination-native engine (see
//! `ROADMAP/2026-12-02/renderer-scope.md`). This crate currently holds the HTML parser
//! ([`dom`]), the CSS parser ([`css`]), the style system ([`style`]), the box tree
//! ([`boxes`]), text shaping and line breaking ([`text`]), paginated layout ([`layout`]),
//! the structure tree and accessibility diagnostics ([`tagging`]) and PDF/UA-1 output
//! ([`pdf`]).

pub mod boxes;
pub mod css;
pub mod dom;
pub mod layout;
pub mod pdf;
#[cfg(feature = "scripts")]
pub mod script;
pub mod style;
pub mod tagging;
pub mod text;
