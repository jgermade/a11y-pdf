//! Prints what the model reads from PDF files: `cargo run -p a11y-pdf-model --example inspect -- <file.pdf>...`

use a11y_pdf_model::Document;

fn main() {
    for path in std::env::args().skip(1) {
        let data = match std::fs::read(&path) {
            Ok(d) => d,
            Err(e) => {
                println!("{path}: cannot read: {e}");
                continue;
            }
        };
        let doc = match Document::load(data) {
            Ok(doc) => doc,
            Err(e) => {
                println!("{path}: {e}");
                for d in &e.syntax.diagnostics {
                    println!("  [{}] {}", d.code.id(), d.message);
                }
                continue;
            }
        };
        let s = doc.syntax();
        let tree = doc.structure();
        println!(
            "{path}: PDF {} | {} xref sections | {} objects (+{} compressed) | {} pages | structure: {}",
            s.header_version.as_deref().unwrap_or("?"),
            s.sections.len(),
            s.direct_objects,
            s.compressed_objects,
            doc.pages().len(),
            tree.as_ref().map_or("none".to_string(), |t| format!(
                "{} elements",
                t.elements.len()
            )),
        );
        for d in s
            .diagnostics
            .iter()
            .chain(tree.iter().flat_map(|t| t.diagnostics.iter()))
        {
            println!("  [{}] {}", d.code.id(), d.message);
        }
    }
}
