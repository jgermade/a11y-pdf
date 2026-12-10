//! A minimal WebAssembly module around the renderer, with scripts, for
//! `wasm32-unknown-unknown`: no `wasm-bindgen`, plain exports and three imports, so that
//! any host (here `run.mjs`, on Node) can drive it.
//!
//! Imports (module `env`):
//! - `__rquickjs_host_now_us() -> f64`: microseconds since the Unix epoch (QuickJS's
//!   own build for this target needs it for `Date`; with [`FLAG_HOST_CLOCK`] it also
//!   measures the scripts' time limit);
//! - `a11y_load(url_ptr, url_len) -> i32`: the size of the resource at that URL, or a
//!   negative number when there is none;
//! - `a11y_load_into(dst_ptr)`: copies the resource last sized into `dst_ptr`.
//!
//! Exports: `a11y_alloc`, `a11y_free`, `a11y_render`, and `a11y_output_ptr`/`_len`,
//! `a11y_report_ptr`/`_len` to read the PDF and a report of the last render.
//!
//! The module is empty on other targets.

#[cfg(target_arch = "wasm32")]
mod wasm;

/// Run the document's scripts.
pub const FLAG_SCRIPTS: u32 = 1;
/// Measure the scripts' time limit with the host clock instead of counting work.
pub const FLAG_HOST_CLOCK: u32 = 2;
