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
        let analysis = doc.analyze_content();
        for f in &analysis.fonts {
            let program = f.program().map(|p| {
                format!(
                    "{:?}{}",
                    p.key,
                    p.subtype
                        .as_deref()
                        .map(|s| format!("/{s}"))
                        .unwrap_or_default()
                )
            });
            let collection = f
                .cmap_system_info
                .as_ref()
                .or_else(|| f.descendant.as_ref()?.system_info.as_ref())
                .map(|s| format!("{}-{}", s.registry, s.ordering));
            println!(
                "  font {:?} {} {}: encoding {:?}, ToUnicode {}, embedded {}, collection {}, codes {} (invisible {}), glyphs {}, unmapped {}, via collection {}, .notdef {}",
                f.key,
                f.subtype.as_deref().unwrap_or("?"),
                f.base_font.as_deref().unwrap_or("?"),
                f.encoding,
                f.to_unicode.is_some(),
                program.as_deref().unwrap_or("no"),
                collection.as_deref().unwrap_or("-"),
                f.usage.codes,
                f.usage.invisible_codes,
                f.usage.glyphs,
                f.usage.unmapped_glyphs,
                f.usage.collection_mapped_glyphs,
                f.usage.notdef_glyphs,
            );
        }
        for page in analysis.pages {
            let unmapped: usize = page
                .marked
                .iter()
                .map(|m| m.stats.unmapped_glyphs)
                .sum::<usize>()
                + page.untagged.unmapped_glyphs
                + page.artifacts.unmapped_glyphs;
            println!(
                "  page {}: {} marked sequences, artifact glyphs {}, untagged glyphs {} / paths {} / images {} {:?}, unmapped glyphs {unmapped}, MCID in artifact {}, artifact in MCID {}, duplicate MCIDs {}",
                page.index,
                page.marked.len(),
                page.artifacts.glyphs,
                page.untagged.glyphs,
                page.untagged.paths,
                page.untagged.images,
                page.untagged.text.chars().take(40).collect::<String>(),
                page.mcid_inside_artifact,
                page.artifact_inside_mcid,
                page.duplicate_mcids.len(),
            );
            for d in &page.diagnostics {
                println!("  [{}] {}", d.code.id(), d.message);
            }
        }
    }
}
