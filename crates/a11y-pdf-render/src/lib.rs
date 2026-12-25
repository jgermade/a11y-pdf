//! HTML to PDF/UA-1 renderer.
//!
//! The engine is an own, pagination-native engine (see
//! `ROADMAP/2026-12-02/renderer-scope.md`). This crate currently holds the HTML parser
//! ([`dom`]), the CSS parser ([`css`]), the style system ([`style`]), the box tree
//! ([`boxes`]), text shaping and line breaking ([`text`]), form controls ([`forms`]), paginated layout ([`layout`]),
//! the structure tree and accessibility diagnostics ([`tagging`]), PDF/UA-1 output
//! ([`pdf`]), PDF/A ([`archival`]) and attached files ([`attachments`]).

mod acroform;
pub mod archival;
pub mod attachments;
pub mod boxes;
pub mod css;
pub mod dom;
pub mod forms;
pub mod layout;
pub mod lost_text;
pub mod pdf;
#[cfg(feature = "scripts")]
pub mod script;
pub mod style;
pub mod tagging;
pub mod text;

/// Runs `f`, one more level of a recursion over the document tree, with enough
/// stack: when less than 256 KiB are left, on a new 4 MiB segment. Documents are
/// at most [`dom::MAX_DEPTH`] deep, but styling, layout and painting take several
/// KiB per level, more than the stack of a thread (often 2 MiB) holds.
#[inline]
pub(crate) fn with_stack<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(not(target_arch = "wasm32"))]
    {
        stacker::maybe_grow(256 * 1024, 4 * 1024 * 1024, f)
    }
    #[cfg(target_arch = "wasm32")]
    {
        f()
    }
}

/// Runs `f`, a whole phase of rendering (layout, tagging, painting), on at least
/// 32 MiB of stack: a new 64 MiB segment when less is left (only the pages it touches
/// take memory). Many walks over the fragment tree are recursive, and that tree is
/// deeper than the document (a line and an atomic box per inline-block level, the
/// wrapper, row group and row of a table): bounded by [`dom::MAX_DEPTH`], but more
/// than a thread's stack holds.
pub(crate) fn with_phase_stack<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(not(target_arch = "wasm32"))]
    {
        stacker::maybe_grow(32 * 1024 * 1024, 64 * 1024 * 1024, f)
    }
    #[cfg(target_arch = "wasm32")]
    {
        f()
    }
}

/// Runs `f`, a call into a library that recurses over a tree it parses (an SVG
/// image), on at least 4 MiB of stack: a new 16 MiB segment when less is left.
pub(crate) fn with_large_stack<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(not(target_arch = "wasm32"))]
    {
        stacker::maybe_grow(4 * 1024 * 1024, 16 * 1024 * 1024, f)
    }
    #[cfg(target_arch = "wasm32")]
    {
        f()
    }
}
