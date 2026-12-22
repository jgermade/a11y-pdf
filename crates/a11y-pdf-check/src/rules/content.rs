//! Content rules: tagged content, artifacts and form XObjects.

use a11y_pdf_model::{ContentStats, ContentStream, PageContent, ParentTreeValue};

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

/// Artifact sequences of a page whose MCID an element other than an Artifact element claims:
/// they are artifacts and real content at once, so each counts as nested in the other. PAC
/// reports them under both checks. Unclaimed ones, or ones claimed by a PDF 2.0 Artifact
/// structure element, are plain artifacts.
fn claimed_artifacts(c: &Context<'_>, p: &PageContent) -> usize {
    let Some(tree) = &c.tree else { return 0 };
    p.artifacts_with_mcid
        .iter()
        .filter(|(stream, mcid)| {
            c.mcid_elem(p.index, *stream, *mcid).is_some_and(|id| {
                let e = tree.elem(id);
                e.standard_type.as_deref().unwrap_or(&e.raw_type) != "Artifact"
            })
        })
        .count()
}

fn artifact_in_tagged(c: &Context<'_>, s: &mut Sink) {
    for p in &c.content.pages {
        let n = p.artifact_inside_mcid + claimed_artifacts(c, p);
        s.check(n == 0, || {
            Finding::new(format!(
                "{n} artifact sequences are opened inside tagged content or belong to a structure element"
            ))
            .page(p.index)
        });
    }
}

fn tagged_in_artifact(c: &Context<'_>, s: &mut Sink) {
    for p in &c.content.pages {
        let n = p.mcid_inside_artifact + claimed_artifacts(c, p);
        s.check(n == 0, || {
            Finding::new(format!(
                "{n} tagged sequences are opened inside artifacts or are themselves artifacts"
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

/// Content outside artifacts counts as tagged only if a structure element claims its MCID:
/// a marked-content sequence that no element claims is not part of the logical structure
/// (ISO 32000-1, 14.7.4.2), so assistive technology never reaches it. An element claims an
/// MCID through its K entry or, for page content, through the parent tree (the page's
/// StructParents entry), which is how PAC resolves it.
pub(super) fn untagged(c: &Context<'_>, s: &mut Sink) {
    for p in &c.content.pages {
        let mut stats = p.untagged.clone();
        let mut unreferenced = 0;
        for m in &p.marked {
            if m.stats.is_empty()
                || c.mcid_elem(p.index, m.stream, m.mcid).is_some()
                || (m.stream == ContentStream::Page && in_parent_tree(c, p.index, m.mcid))
            {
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

/// Whether the parent tree gives an element for an MCID of a page's own content stream.
fn in_parent_tree(c: &Context<'_>, page: usize, mcid: i64) -> bool {
    let (Some(tree), Some(key)) = (&c.tree, c.pages.get(page).and_then(|p| p.struct_parents))
    else {
        return false;
    };
    let Ok(i) = usize::try_from(mcid) else {
        return false;
    };
    matches!(
        tree.parent_tree.get(&key),
        Some(ParentTreeValue::Elems(v)) if v.get(i).copied().flatten().is_some()
    )
}
