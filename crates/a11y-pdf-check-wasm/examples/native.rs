//! Prints what the module answers for a PDF, from a native build, for the package's tests.
fn main() {
    let path = std::env::args().nth(1).expect("a PDF file");
    let pdf = std::fs::read(path).expect("read");
    match a11y_pdf_check_wasm::check(pdf, None) {
        Ok(json) | Err(json) => println!("{json}"),
    }
}
