//! HTML to PDF/UA-1 renderer.
//!
//! The engine is an own, pagination-native engine (see
//! `ROADMAP/2026-12-02/renderer-scope.md`). This crate currently holds its front end:
//! the HTML parser ([`dom`]), the CSS parser ([`css`]) and the style system ([`style`]).

pub mod css;
pub mod dom;
pub mod style;
