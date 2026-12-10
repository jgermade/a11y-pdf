use std::cell::RefCell;
#[cfg(feature = "scripts")]
use std::time::Duration;

use a11y_pdf_render::pdf::{RenderOptions, render_html};
#[cfg(feature = "scripts")]
use a11y_pdf_render::script::ScriptOptions;

use crate::{FLAG_HOST_CLOCK, FLAG_SCRIPTS};

#[link(wasm_import_module = "env")]
unsafe extern "C" {
    fn __rquickjs_host_now_us() -> f64;
    fn a11y_load(url_ptr: *const u8, url_len: usize) -> i32;
    fn a11y_load_into(dst: *mut u8);
}

thread_local! {
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static REPORT: RefCell<String> = const { RefCell::new(String::new()) };
}

#[cfg(feature = "scripts")]
fn host_clock() -> Duration {
    // SAFETY: the import takes nothing and returns a number.
    let us = unsafe { __rquickjs_host_now_us() };
    Duration::try_from_secs_f64(us / 1e6).unwrap_or(Duration::MAX)
}

fn load(url: &str) -> Option<Vec<u8>> {
    // SAFETY: the host reads `url.len()` bytes at `url.as_ptr()`.
    let len = unsafe { a11y_load(url.as_ptr(), url.len()) };
    let len = usize::try_from(len).ok()?;
    let mut buf = vec![0u8; len];
    // SAFETY: the host writes the `len` bytes it announced into `buf`.
    unsafe { a11y_load_into(buf.as_mut_ptr()) };
    Some(buf)
}

/// Allocates `len` bytes for the host to write into.
#[unsafe(no_mangle)]
pub extern "C" fn a11y_alloc(len: usize) -> *mut u8 {
    let mut buf = Vec::<u8>::with_capacity(len);
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

/// Frees what [`a11y_alloc`] gave.
///
/// # Safety
///
/// `ptr` and `len` must come from one call to [`a11y_alloc`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn a11y_free(ptr: *mut u8, len: usize) {
    // SAFETY: as the caller promises.
    drop(unsafe { Vec::from_raw_parts(ptr, 0, len) });
}

/// Renders the UTF-8 HTML at `ptr`; returns 0 when it wrote a PDF, 1 when not. The
/// report (one line per problem: `error:`, `script:`, `unused:`) is kept either way.
///
/// # Safety
///
/// `ptr` must point to `len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn a11y_render(ptr: *const u8, len: usize, flags: u32) -> i32 {
    // A panic traps the module (no unwinding on this target): keep its message in the
    // report, which the host can still read before it makes a new instance.
    std::panic::set_hook(Box::new(|info| {
        REPORT.with(|r| {
            if let Ok(mut r) = r.try_borrow_mut() {
                *r = format!("panic: {info}\n");
            }
        });
    }));
    // SAFETY: as the caller promises.
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
    let html = String::from_utf8_lossy(bytes);
    #[cfg(feature = "scripts")]
    let options = {
        let mut script_options = ScriptOptions::default();
        if flags & FLAG_HOST_CLOCK != 0 {
            script_options.clock = host_clock;
        }
        RenderOptions {
            load: Some(&load),
            scripts: flags & FLAG_SCRIPTS != 0,
            script_options,
            ..RenderOptions::default()
        }
    };
    #[cfg(not(feature = "scripts"))]
    let options = {
        let _ = FLAG_HOST_CLOCK;
        RenderOptions {
            load: Some(&load),
            scripts: flags & FLAG_SCRIPTS != 0,
            ..RenderOptions::default()
        }
    };
    let mut report = String::new();
    let (pdf, status) = match render_html(&html, &options) {
        Ok(out) => {
            report.push_str(&format!("pages: {}\npdf_ua: {}\n", out.pages, out.pdf_ua));
            for e in &out.script_errors {
                report.push_str(&format!("script: {}\n", e.replace('\n', " ")));
            }
            for issue in &out.accessibility {
                report.push_str(&format!("accessibility: {issue:?}\n"));
            }
            (out.pdf, 0)
        }
        Err(e) => {
            report.push_str(&format!("error: {e}\n"));
            (Vec::new(), 1)
        }
    };
    OUTPUT.with(|o| *o.borrow_mut() = pdf);
    REPORT.with(|r| *r.borrow_mut() = report);
    status
}

/// Where the last PDF starts.
#[unsafe(no_mangle)]
pub extern "C" fn a11y_output_ptr() -> *const u8 {
    OUTPUT.with(|o| o.borrow().as_ptr())
}

/// The last PDF's size.
#[unsafe(no_mangle)]
pub extern "C" fn a11y_output_len() -> usize {
    OUTPUT.with(|o| o.borrow().len())
}

/// Where the last report starts.
#[unsafe(no_mangle)]
pub extern "C" fn a11y_report_ptr() -> *const u8 {
    REPORT.with(|r| r.borrow().as_ptr())
}

/// The last report's size.
#[unsafe(no_mangle)]
pub extern "C" fn a11y_report_len() -> usize {
    REPORT.with(|r| r.borrow().len())
}
