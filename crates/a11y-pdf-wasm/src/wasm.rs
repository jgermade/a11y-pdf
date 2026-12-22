use std::cell::RefCell;
use std::time::Duration;

use a11y_pdf_render::pdf::{RenderOptions, render_html};
use a11y_pdf_render::script::ScriptOptions;
use a11y_pdf_render::text::{FontDb, Generic};

use crate::{Options, report};

#[link(wasm_import_module = "env")]
unsafe extern "C" {
    fn __rquickjs_host_now_us() -> f64;
    fn a11y_load(url_ptr: *const u8, url_len: usize) -> i32;
    fn a11y_load_into(dst: *mut u8);
}

thread_local! {
    static FONTS: RefCell<FontDb> = RefCell::new(FontDb::empty());
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static REPORT: RefCell<String> = const { RefCell::new(String::new()) };
    static MISSING: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn host_clock() -> Duration {
    // SAFETY: the import takes nothing and returns a number.
    let us = unsafe { __rquickjs_host_now_us() };
    Duration::try_from_secs_f64(us / 1e6).unwrap_or(Duration::MAX)
}

fn load(url: &str) -> Option<Vec<u8>> {
    // SAFETY: the host reads `url.len()` bytes at `url.as_ptr()`.
    let len = unsafe { a11y_load(url.as_ptr(), url.len()) };
    let Ok(len) = usize::try_from(len) else {
        MISSING.with(|m| {
            let mut m = m.borrow_mut();
            if !m.iter().any(|u| u == url) {
                m.push(url.to_owned());
            }
        });
        return None;
    };
    let mut buf = vec![0u8; len];
    // SAFETY: the host writes the `len` bytes it announced into `buf`.
    unsafe { a11y_load_into(buf.as_mut_ptr()) };
    Some(buf)
}

fn set_report(text: String) {
    REPORT.with(|r| *r.borrow_mut() = text);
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

/// Adds a font (TrueType, OpenType, WOFF or WOFF2) for the renders that follow.
/// `generic`: 0 serif, 1 sans-serif, 2 monospace (it serves that generic family and
/// the fallback list), or any other value for a font used only by its own family name.
/// Returns how many families it added (0: not a supported font).
///
/// # Safety
///
/// `ptr` must point to `len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn a11y_add_font(ptr: *const u8, len: usize, generic: i32) -> i32 {
    // SAFETY: as the caller promises.
    let data = unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec();
    let generic = match generic {
        0 => Some(Generic::Serif),
        1 => Some(Generic::SansSerif),
        2 => Some(Generic::Monospace),
        _ => None,
    };
    let names = FONTS.with(|f| {
        let mut f = f.borrow_mut();
        match generic {
            Some(g) => f.add_generic_font(data, g),
            None => f.add_font(data, None, None, None),
        }
    });
    i32::try_from(names.len()).unwrap_or(i32::MAX)
}

/// Renders the UTF-8 HTML at `html_ptr` with the JSON options at `options_ptr` (see
/// [`Options`]). Returns 0 when it wrote a PDF, 1 when the render failed, 2 when the
/// options are not valid. The JSON report (or `{"error": ...}`) is kept either way.
///
/// # Safety
///
/// Each pointer must point to as many readable bytes as its length says.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn a11y_render(
    html_ptr: *const u8,
    html_len: usize,
    options_ptr: *const u8,
    options_len: usize,
) -> i32 {
    // A panic traps the module (no unwinding on this target): keep its message in the
    // report, which the host can still read before it makes a new instance.
    std::panic::set_hook(Box::new(|info| {
        REPORT.with(|r| {
            if let Ok(mut r) = r.try_borrow_mut() {
                *r = serde_json::json!({ "error": format!("panic: {info}") }).to_string();
            }
        });
    }));
    // SAFETY: as the caller promises.
    let (html, options) = unsafe {
        (
            std::slice::from_raw_parts(html_ptr, html_len),
            std::slice::from_raw_parts(options_ptr, options_len),
        )
    };
    OUTPUT.with(|o| o.borrow_mut().clear());
    MISSING.with(|m| m.borrow_mut().clear());
    let parsed = serde_json::from_slice::<Options>(options)
        .map_err(|e| e.to_string())
        .and_then(|o| {
            let archival = o.archival()?;
            let attachments = o.attachments(&load)?;
            Ok((o, archival, attachments))
        });
    let (options, (pdf_a, date), attachments) = match parsed {
        Ok(o) => o,
        Err(e) => {
            set_report(serde_json::json!({ "error": format!("options: {e}") }).to_string());
            return 2;
        }
    };
    let html = String::from_utf8_lossy(html);
    let mut script_options = ScriptOptions::default();
    if !options.count_work {
        script_options.clock = host_clock;
    }
    if let Some(ms) = options.time_limit_ms {
        script_options.time_limit = Duration::from_millis(ms);
    }
    let render = RenderOptions {
        stylesheets: options.stylesheets,
        load: Some(&load),
        fonts: Some(FONTS.with(|f| f.borrow().clone())),
        scripts: options.scripts,
        script_options,
        pdf_a,
        date,
        attachments,
        fillable_forms: options.fillable_forms,
    };
    match render_html(&html, &render) {
        Ok(out) => {
            let missing = MISSING.with(|m| std::mem::take(&mut *m.borrow_mut()));
            set_report(report(&out, &missing).to_string());
            OUTPUT.with(|o| *o.borrow_mut() = out.pdf);
            0
        }
        Err(e) => {
            set_report(serde_json::json!({ "error": e }).to_string());
            1
        }
    }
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
