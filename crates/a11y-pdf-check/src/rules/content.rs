//! Content rules: tagged content, artifacts and form XObjects.

use a11y_pdf_model::{ContentStats, ContentStream};

use super::{Context, Rule, Sink, rule};
use crate::report::Finding;

pub(super) fn rules() -> Vec<Rule> {
    vec![
        rule!(
            "7.1",
            1,
            "Artifacts are not nested inside tagged content.",
            artifact_in_tagged
        ),
        rule!(
            "7.1",
            2,
            "Tagged content is not nested inside artifacts.",
            tagged_in_artifact
        ),
        rule!(
            "7.1",
            3,
            "All content is either tagged or marked as an artifact.",
            untagged
        ),
        rule!(
            "7.20",
            2,
            "Tagged content of a form XObject belongs to a single place in the structure (no repeated MCIDs).",
            form_reuse
        ),
    ]
}

fn artifact_in_tagged(c: &Context<'_>, s: &mut Sink) {
    for p in &c.content.pages {
        s.check(p.artifact_inside_mcid == 0, || {
            Finding::new(format!(
                "{} artifact sequences are opened inside tagged content",
                p.artifact_inside_mcid
            ))
            .page(p.index)
        });
    }
}

fn tagged_in_artifact(c: &Context<'_>, s: &mut Sink) {
    for p in &c.content.pages {
        s.check(p.mcid_inside_artifact == 0, || {
            Finding::new(format!(
                "{} tagged sequences are opened inside artifacts",
                p.mcid_inside_artifact
            ))
            .page(p.index)
        });
    }
}

fn describe(stats: &ContentStats) -> String {
    let mut parts = Vec::new();
    if stats.glyphs > 0 {
        let sample: String = stats.text.chars().take(40).collect();
        parts.push(format!("{} glyphs (\"{sample}\")", stats.glyphs));
    }
    if stats.paths > 0 {
        parts.push(format!("{} paths", stats.paths));
    }
    if stats.images > 0 {
        parts.push(format!("{} images", stats.images));
    }
    parts.join(", ")
}

/// Content outside artifacts counts as tagged only if a structure element references its
/// MCID: a marked-content sequence that no element claims is not part of the logical
/// structure (ISO 32000-1, 14.7.4.2), so assistive technology never reaches it. PAC reads it
/// the same way.
fn untagged(c: &Context<'_>, s: &mut Sink) {
    for p in &c.content.pages {
        let mut stats = p.untagged.clone();
        let mut unreferenced = 0;
        for m in &p.marked {
            if m.stats.is_empty() || c.mcid_elem(p.index, m.stream, m.mcid).is_some() {
                continue;
            }
            unreferenced += 1;
            stats.glyphs += m.stats.glyphs;
            stats.paths += m.stats.paths;
            stats.images += m.stats.images;
            stats.text.push_str(&m.stats.text);
        }
        s.check(stats.is_empty(), || {
            let mut msg = format!(
                "content outside tagged content and artifacts: {}",
                describe(&stats)
            );
            if unreferenced > 0 {
                msg.push_str(&format!(
                    " ({unreferenced} marked-content sequences have an MCID that no structure element references)"
                ));
            }
            Finding::new(msg).page(p.index)
        });
    }
}

fn form_reuse(c: &Context<'_>, s: &mut Sink) {
    for p in &c.content.pages {
        let forms = p
            .marked
            .iter()
            .filter(|m| matches!(m.stream, ContentStream::Form(_)))
            .count();
        if forms == 0 {
            continue;
        }
        let repeated: Vec<_> = p
            .duplicate_mcids
            .iter()
            .filter_map(|(stream, mcid)| match stream {
                ContentStream::Form(f) => Some((*f, *mcid)),
                ContentStream::Page => None,
            })
            .collect();
        s.check(repeated.is_empty(), || {
            let (form, mcid) = repeated[0];
            Finding::new(format!(
                "tagged content of form XObject {form} appears more than once (MCID {mcid}); {} repeated sequences",
                repeated.len()
            ))
            .page(p.index)
            .object(Some(form))
        });
    }
}
