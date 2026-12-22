//! Prints the structure tree and the check report of PDF files:
//! `cargo run -p a11y-pdf-check --example explain -- <file.pdf>...`

use a11y_pdf_model::{Document, ElemId, StructKid, StructTree};

fn print(tree: &StructTree, kids: &[StructKid], depth: usize) {
    for k in kids {
        let pad = "  ".repeat(depth);
        match k {
            StructKid::Elem(id) => {
                let e = tree.elem(*id);
                let std = e.standard_type.as_deref().unwrap_or("-");
                let obj = e.obj.map(|o| o.to_string()).unwrap_or_default();
                let lang = e
                    .lang
                    .as_ref()
                    .map(|l| format!(" Lang={l:?}"))
                    .unwrap_or_default();
                let table = if e.table == Default::default() {
                    String::new()
                } else {
                    format!(" {:?}", e.table)
                };
                let id =
                    e.id.as_ref()
                        .map(|i| format!(" ID={:?}", String::from_utf8_lossy(i)))
                        .unwrap_or_default();
                println!("{pad}{} -> {std} [{obj}]{lang}{id}{table}", e.raw_type);
                print(tree, &e.kids, depth + 1);
            }
            StructKid::Mcid { mcid, stream, .. } => println!(
                "{pad}MCID {mcid}{}",
                stream.map(|s| format!(" in {s}")).unwrap_or_default()
            ),
            StructKid::Object { obj, .. } => println!(
                "{pad}OBJR {}",
                obj.map(|o| o.to_string()).unwrap_or_default()
            ),
        }
    }
}

fn main() {
    for path in std::env::args().skip(1) {
        println!("==== {path}");
        let doc = match Document::load(std::fs::read(&path).unwrap()) {
            Ok(d) => d,
            Err(e) => {
                println!("{e}");
                continue;
            }
        };
        if let Some(tree) = doc.structure() {
            println!("role map: {:?}", tree.role_map);
            print(&tree, &tree.top_level, 0);
            let _ = ElemId(0);
        }
        let standard = a11y_pdf_check::declared_standard(&doc);
        let report = a11y_pdf_check::check_against(&doc, standard);
        println!("{}", report.to_text());
    }
}
