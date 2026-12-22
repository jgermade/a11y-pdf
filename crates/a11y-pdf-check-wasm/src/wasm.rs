use std::cell::RefCell;

use a11y_pdf_check::Standard;

thread_local! {
    static OUTPUT: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Allocates `len` bytes for the host to write the PDF into.
#[unsafe(no_mangle)]
pub extern "C" fn a11y_alloc(len: usize) -> *mut u8 {
    let mut buf = Vec::<u8>::with_capacity(len);
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

/// Checks the PDF in a buffer of [`a11y_alloc`], which it takes over. `standard`: 1 for
/// PDF/UA-1, 2 for PDF/UA-2, any other for the one the file declares. Returns 0 when there
/// is a report, 1 when the file cannot be read; the output has the JSON either way (see
/// [`crate::check`]).
///
/// # Safety
///
/// `ptr` and `len` must come from one call to [`a11y_alloc`], with the bytes written, and
/// not be used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn a11y_check(ptr: *mut u8, len: usize, standard: u32) -> i32 {
    // A panic traps the module (no unwinding on this target): keep its message for the host.
    std::panic::set_hook(Box::new(|info| {
        OUTPUT.with(|o| {
            if let Ok(mut o) = o.try_borrow_mut() {
                *o = format!("panic: {info}");
            }
        });
    }));
    // SAFETY: as the caller promises.
    let pdf = unsafe { Vec::from_raw_parts(ptr, len, len) };
    let standard = match standard {
        1 => Some(Standard::Ua1),
        2 => Some(Standard::Ua2),
        _ => None,
    };
    let (status, output) = match crate::check(pdf, standard) {
        Ok(report) => (0, report),
        Err(error) => (1, error),
    };
    OUTPUT.with(|o| *o.borrow_mut() = output);
    status
}

/// Where the output starts.
#[unsafe(no_mangle)]
pub extern "C" fn a11y_output_ptr() -> *const u8 {
    OUTPUT.with(|o| o.borrow().as_ptr())
}

/// The output's size.
#[unsafe(no_mangle)]
pub extern "C" fn a11y_output_len() -> usize {
    OUTPUT.with(|o| o.borrow().len())
}
