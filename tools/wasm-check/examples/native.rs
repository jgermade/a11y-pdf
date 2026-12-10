//! The same renders as `run.mjs`, natively and with the same dependency features as
//! the wasm module: the reference its PDFs are compared with, and its speed too.
//!
//!   cargo run --release -p wasm-check --example native -- <out-dir> <page.html>...

use std::path::{Path, PathBuf};
use std::time::Instant;

use a11y_pdf_render::pdf::{RenderOptions, render_html};

fn main() {
    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(args.next().expect("usage: native <out-dir> <page.html>..."));
    std::fs::create_dir_all(&out).expect("out dir");
    for page in args {
        let page = Path::new(&page);
        let root = page
            .parent()
            .unwrap_or(Path::new("."))
            .canonicalize()
            .expect("dir");
        let load = |url: &str| {
            let url = url.trim();
            let path = url.strip_prefix("file://").unwrap_or(url);
            if path.contains(':') {
                return None;
            }
            let path = root
                .join(path.split(['?', '#']).next()?)
                .canonicalize()
                .ok()?;
            path.starts_with(&root).then(|| std::fs::read(path).ok())?
        };
        let html = std::fs::read_to_string(page).expect("page");
        let options = RenderOptions {
            load: Some(&load),
            scripts: true,
            ..RenderOptions::default()
        };
        let start = Instant::now();
        let result = render_html(&html, &options);
        let ms = start.elapsed().as_millis();
        let name = page.file_stem().unwrap().to_string_lossy();
        match result {
            Ok(r) => {
                std::fs::write(out.join(format!("{name}.pdf")), &r.pdf).expect("write");
                println!(
                    "{name:16} {ms:6} ms  pages {}  pdf/ua {}  script errors {}",
                    r.pages,
                    r.pdf_ua,
                    r.script_errors.len()
                );
            }
            Err(e) => println!("{name:16} FAILED: {e}"),
        }
    }
}
