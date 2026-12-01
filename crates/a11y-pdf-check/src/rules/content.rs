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

fn untagged(c: &Context<'_>, s: &mut Sink) {
    for p in &c.content.pages {
        s.check(p.untagged.is_empty(), || {
            Finding::new(format!(
                "content outside tagged content and artifacts: {}",
                describe(&p.untagged)
            ))
            .page(p.index)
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
