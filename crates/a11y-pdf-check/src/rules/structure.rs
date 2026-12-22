//! Structure rules: role mapping, structure elements, tables, lists, TOC, figures, notes,
//! headings.

use std::collections::HashMap;

use a11y_pdf_model::{
    ElemId, ObjRef, RoleResolution, StructElem, StructKid, StructTree, structure::is_standard_type,
};

use super::{Context, Rule, Sink, rule};
use crate::report::Finding;

pub(super) fn rules() -> Vec<Rule> {
    vec![
        rule!(
            "7.1",
            5,
            "Non-standard structure types are mapped to standard types.",
            non_standard
        ),
        rule!("7.1", 6, "The role map has no circular mapping.", circular),
        rule!(
            "7.1",
            7,
            "Standard structure types are not remapped.",
            remapped_standard
        ),
        rule!(
            "7.1",
            12,
            "Structure elements have a P (parent) entry.",
            parent_entry
        ),
        rule!(
            "7.2",
            3,
            "Table contains only TR, THead, TBody, TFoot and Caption.",
            table_kids
        ),
        rule!(
            "7.2",
            4,
            "TR is inside Table, THead, TBody or TFoot.",
            tr_parent
        ),
        rule!("7.2", 5, "THead is inside Table.", thead_parent),
        rule!("7.2", 6, "TBody is inside Table.", tbody_parent),
        rule!("7.2", 7, "TFoot is inside Table.", tfoot_parent),
        rule!("7.2", 8, "TH is inside TR.", th_parent),
        rule!("7.2", 9, "TD is inside TR.", td_parent),
        rule!("7.2", 10, "TR contains only TH and TD.", tr_kids),
        rule!("7.2", 11, "Table has at most one THead.", one_thead),
        rule!("7.2", 12, "Table has at most one TFoot.", one_tfoot),
        rule!(
            "7.2",
            13,
            "A Table with TFoot has at least one TBody.",
            tfoot_needs_tbody
        ),
        rule!(
            "7.2",
            14,
            "A Table with THead has at least one TBody.",
            thead_needs_tbody
        ),
        rule!(
            "7.2",
            16,
            "A Table Caption is its first or last kid.",
            table_caption_position
        ),
        rule!("7.2", 17, "LI is inside L.", li_parent),
        rule!("7.2", 18, "LBody is inside LI.", lbody_parent),
        rule!("7.2", 19, "L contains only L, LI and Caption.", l_kids),
        rule!("7.2", 20, "LI contains only Lbl and LBody.", li_kids),
        rule!("7.2", 26, "TOCI is inside TOC.", toci_parent),
        rule!(
            "7.2",
            27,
            "TOC contains only TOC, TOCI and Caption.",
            toc_kids
        ),
        rule!(
            "7.2",
            28,
            "A TOC Caption is its first kid.",
            toc_caption_position
        ),
        rule!(
            "7.2",
            101,
            "Table, TR, THead, TBody and TFoot contain no content directly.",
            no_direct_content
        ),
        rule!("7.2", 36, "THead contains only TR.", thead_kids),
        rule!("7.2", 37, "TBody contains only TR.", tbody_kids),
        rule!("7.2", 38, "TFoot contains only TR.", tfoot_kids),
        rule!(
            "7.2",
            39,
            "Table has at most one Caption.",
            one_table_caption
        ),
        rule!(
            "7.2",
            40,
            "An L Caption is its first kid.",
            l_caption_position
        ),
        rule!(
            "7.3",
            1,
            "Figure has alternate text (Alt) or replacement text (ActualText).",
            figure_alt
        ),
        rule!(
            "7.3",
            101,
            "Figure on a single page has a bounding box (Layout BBox attribute).",
            figure_bbox
        ),
        rule!(
            "7.7",
            1,
            "Formula has alternate text (Alt) or replacement text (ActualText).",
            formula_alt
        ),
        rule!(
            "7.4.4",
            1,
            "A structure element has at most one H kid.",
            one_h_kid
        ),
        rule!(
            "7.4.2",
            1,
            "Numbered headings start at H1 and do not skip levels going down.",
            heading_levels
        ),
        rule!(
            "7.4.4",
            2,
            "A document with numbered headings (H1-H6) does not use H.",
            h_with_hn
        ),
        rule!(
            "7.4.4",
            3,
            "A document with H headings does not use numbered headings (H1-H6).",
            hn_with_h
        ),
        rule!("7.9", 1, "Note has an ID.", note_id),
        rule!("7.9", 2, "Note IDs are unique.", note_id_unique),
    ]
}

pub(super) fn each(tree: &StructTree) -> impl Iterator<Item = (ElemId, &StructElem)> {
    tree.elements
        .iter()
        .enumerate()
        .map(|(i, e)| (ElemId(i), e))
}

pub(super) fn finding(tree: &StructTree, id: ElemId, message: String) -> Finding {
    let e = tree.elem(id);
    let mut f = Finding::new(message).object(e.obj).path(tree.path(id));
    if let Some(page) = e.page {
        f.message.push_str(&format!(" (page object {page})"));
    }
    f
}

/// NonStruct has no structural significance and its descendants are processed normally
/// (ISO 32000-1 14.8.4.2), so the nesting rules look through it, as PAC does.
const TRANSPARENT: &str = "NonStruct";

/// Bound on nested NonStruct elements followed, against malformed (cyclic) trees.
const MAX_TRANSPARENT_DEPTH: usize = 32;

pub(super) fn kid_types(tree: &StructTree, e: &StructElem) -> Vec<String> {
    fn collect(tree: &StructTree, e: &StructElem, depth: usize, out: &mut Vec<String>) {
        for k in &e.kids {
            let StructKid::Elem(id) = k else { continue };
            let kid = tree.elem(*id);
            if kid.standard_type.as_deref() == Some(TRANSPARENT) && depth < MAX_TRANSPARENT_DEPTH {
                collect(tree, kid, depth + 1, out);
            } else {
                out.push(
                    kid.standard_type
                        .clone()
                        .unwrap_or_else(|| kid.raw_type.clone()),
                );
            }
        }
    }
    let mut out = Vec::new();
    collect(tree, e, 0, &mut out);
    out
}

pub(super) fn parent_type(tree: &StructTree, e: &StructElem) -> Option<String> {
    let mut parent = e.parent;
    for _ in 0..MAX_TRANSPARENT_DEPTH {
        let p = tree.elem(parent?);
        match p.standard_type.as_deref() {
            Some(TRANSPARENT) => parent = p.parent,
            ty => return ty.map(str::to_owned),
        }
    }
    None
}

pub(super) fn of_type<'t>(
    tree: &'t StructTree,
    ty: &'static str,
) -> impl Iterator<Item = (ElemId, &'t StructElem)> {
    each(tree).filter(move |(_, e)| e.standard_type.as_deref() == Some(ty))
}

fn contained(c: &Context<'_>, s: &mut Sink, ty: &'static str, parents: &[&str]) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in of_type(tree, ty) {
        let parent = parent_type(tree, e);
        s.check(
            parent.as_deref().is_some_and(|p| parents.contains(&p)),
            || {
                finding(
                    tree,
                    id,
                    format!(
                        "{ty} is inside {}",
                        parent.as_deref().unwrap_or("the structure tree root")
                    ),
                )
            },
        );
    }
}

fn only_kids(c: &Context<'_>, s: &mut Sink, ty: &'static str, allowed: &[&str]) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in of_type(tree, ty) {
        let bad: Vec<String> = kid_types(tree, e)
            .into_iter()
            .filter(|k| !allowed.contains(&k.as_str()))
            .collect();
        s.check(bad.is_empty(), || {
            finding(tree, id, format!("{ty} contains {}", bad.join(", ")))
        });
    }
}

/// Table structure types whose children ISO 32000-1 Table 337 lists as structure elements
/// only, so marked content or objects directly inside them belong to no cell. List and TOC
/// elements are left out: content directly in LI is common, and PAC and the veraPDF corpus
/// accept it.
const NO_DIRECT_CONTENT: &[&str] = &["Table", "TR", "THead", "TBody", "TFoot"];

fn no_direct_content(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in each(tree) {
        let Some(ty) = e.standard_type.as_deref() else {
            continue;
        };
        if !NO_DIRECT_CONTENT.contains(&ty) {
            continue;
        }
        let (mut mcids, mut objects) = (0, 0);
        for k in &e.kids {
            match k {
                StructKid::Elem(_) => {}
                StructKid::Mcid { .. } => mcids += 1,
                _ => objects += 1,
            }
        }
        s.check(mcids + objects == 0, || {
            let mut what = Vec::new();
            if mcids > 0 {
                what.push(format!("{mcids} marked-content sequences"));
            }
            if objects > 0 {
                what.push(format!("{objects} objects"));
            }
            finding(
                tree,
                id,
                format!("{ty} contains {} directly", what.join(" and ")),
            )
        });
    }
}

fn at_most(c: &Context<'_>, s: &mut Sink, ty: &'static str, kid: &str, max: usize) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in of_type(tree, ty) {
        let n = kid_types(tree, e).iter().filter(|k| *k == kid).count();
        s.check(n <= max, || {
            finding(tree, id, format!("{ty} has {n} {kid} kids"))
        });
    }
}

fn requires(c: &Context<'_>, s: &mut Sink, ty: &'static str, if_kid: &str, then_kid: &str) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in of_type(tree, ty) {
        let kids = kid_types(tree, e);
        let ok = !kids.iter().any(|k| k == if_kid) || kids.iter().any(|k| k == then_kid);
        s.check(ok, || {
            finding(tree, id, format!("{ty} has a {if_kid} but no {then_kid}"))
        });
    }
}

fn caption_position(c: &Context<'_>, s: &mut Sink, ty: &'static str, last_allowed: bool) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in of_type(tree, ty) {
        let kids = kid_types(tree, e);
        let bad = kids
            .iter()
            .enumerate()
            .any(|(i, k)| k == "Caption" && i != 0 && !(last_allowed && i + 1 == kids.len()));
        s.check(!bad, || {
            let place = if last_allowed {
                "first or last"
            } else {
                "first"
            };
            finding(
                tree,
                id,
                format!("{ty} has a Caption that is not its {place} kid"),
            )
        });
    }
}

macro_rules! contained_in {
    ($name:ident, $ty:literal, [$($p:literal),*]) => {
        fn $name(c: &Context<'_>, s: &mut Sink) { contained(c, s, $ty, &[$($p),*]) }
    };
}
macro_rules! only_kids {
    ($name:ident, $ty:literal, [$($k:literal),*]) => {
        fn $name(c: &Context<'_>, s: &mut Sink) { only_kids(c, s, $ty, &[$($k),*]) }
    };
}

contained_in!(tr_parent, "TR", ["Table", "THead", "TBody", "TFoot"]);
contained_in!(thead_parent, "THead", ["Table"]);
contained_in!(tbody_parent, "TBody", ["Table"]);
contained_in!(tfoot_parent, "TFoot", ["Table"]);
contained_in!(th_parent, "TH", ["TR"]);
contained_in!(td_parent, "TD", ["TR"]);
contained_in!(li_parent, "LI", ["L"]);
contained_in!(lbody_parent, "LBody", ["LI"]);
contained_in!(toci_parent, "TOCI", ["TOC"]);
only_kids!(
    table_kids,
    "Table",
    ["TR", "THead", "TBody", "TFoot", "Caption"]
);
only_kids!(tr_kids, "TR", ["TH", "TD"]);
only_kids!(l_kids, "L", ["L", "LI", "Caption"]);
only_kids!(li_kids, "LI", ["Lbl", "LBody"]);
only_kids!(toc_kids, "TOC", ["TOC", "TOCI", "Caption"]);
only_kids!(thead_kids, "THead", ["TR"]);
only_kids!(tbody_kids, "TBody", ["TR"]);
only_kids!(tfoot_kids, "TFoot", ["TR"]);

fn one_thead(c: &Context<'_>, s: &mut Sink) {
    at_most(c, s, "Table", "THead", 1);
}
fn one_tfoot(c: &Context<'_>, s: &mut Sink) {
    at_most(c, s, "Table", "TFoot", 1);
}
fn one_table_caption(c: &Context<'_>, s: &mut Sink) {
    at_most(c, s, "Table", "Caption", 1);
}
fn tfoot_needs_tbody(c: &Context<'_>, s: &mut Sink) {
    requires(c, s, "Table", "TFoot", "TBody");
}
fn thead_needs_tbody(c: &Context<'_>, s: &mut Sink) {
    requires(c, s, "Table", "THead", "TBody");
}
fn table_caption_position(c: &Context<'_>, s: &mut Sink) {
    caption_position(c, s, "Table", true);
}
fn toc_caption_position(c: &Context<'_>, s: &mut Sink) {
    caption_position(c, s, "TOC", false);
}
fn l_caption_position(c: &Context<'_>, s: &mut Sink) {
    caption_position(c, s, "L", false);
}

fn non_standard(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in each(tree).filter(|(_, e)| !is_standard_type(&e.raw_type)) {
        let r = tree.resolve_role(&e.raw_type);
        s.check(matches!(r, RoleResolution::Standard(_)), || {
            let end = match &r {
                RoleResolution::NonStandard(t) if *t != e.raw_type => {
                    format!(" (mapping ends at {t})")
                }
                _ => String::new(),
            };
            finding(
                tree,
                id,
                format!(
                    "non-standard type {} is not mapped to a standard type{end}",
                    e.raw_type
                ),
            )
        });
    }
}

/// Whether following the role map from `start` loops, without stopping at standard types
/// (a standard type mapped to itself is a loop too).
fn role_loops(tree: &StructTree, start: &str) -> bool {
    let mut seen = std::collections::HashSet::new();
    let mut current = start;
    while let Some(next) = tree.role_map.get(current) {
        if !seen.insert(current) {
            return true;
        }
        current = next;
    }
    false
}

fn circular(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in each(tree).filter(|(_, e)| tree.role_map.contains_key(&e.raw_type)) {
        s.check(!role_loops(tree, &e.raw_type), || {
            finding(
                tree,
                id,
                format!("the role mapping of {} is circular", e.raw_type),
            )
        });
    }
}

fn remapped_standard(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in each(tree).filter(|(_, e)| is_standard_type(&e.raw_type)) {
        let target = tree.role_map.get(&e.raw_type);
        s.check(target.is_none(), || {
            finding(
                tree,
                id,
                format!(
                    "standard type {} is remapped to {}",
                    e.raw_type,
                    target.map_or("", |t| t)
                ),
            )
        });
    }
}

pub(super) fn parent_entry(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in each(tree) {
        s.check(e.has_parent_entry, || {
            finding(tree, id, format!("{} has no P entry", e.raw_type))
        });
    }
}

pub(super) fn figure_alt(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in of_type(tree, "Figure") {
        // An Alt of only white space describes nothing; PAC rejects it too.
        let ok = e.alt.as_deref().is_some_and(|a| !a.trim().is_empty()) || e.actual_text.is_some();
        s.check(ok, || {
            let msg = if e.alt.is_some() {
                "Figure has a blank Alt and no ActualText"
            } else {
                "Figure has neither Alt nor ActualText"
            };
            finding(tree, id, msg.to_string())
        });
    }
}

/// The pages an element's content is on, through its descendants.
fn content_pages(tree: &StructTree, e: &StructElem) -> Vec<ObjRef> {
    fn collect(tree: &StructTree, e: &StructElem, depth: usize, out: &mut Vec<ObjRef>) {
        for k in &e.kids {
            let page = match k {
                StructKid::Elem(id) => {
                    if depth < MAX_DEPTH {
                        collect(tree, tree.elem(*id), depth + 1, out);
                    }
                    continue;
                }
                StructKid::Mcid { page, .. } | StructKid::Object { page, .. } => page.or(e.page),
            };
            if let Some(p) = page
                && !out.contains(&p)
            {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    collect(tree, e, 0, &mut out);
    out
}

/// Bound on the depth of descendants followed by [`content_pages`].
const MAX_DEPTH: usize = 64;

/// ISO 32000-1 (Table 344) requires BBox on illustrations and tables that lie on a
/// single page.
/// PAC checks it for Figure only, and so do we. Like PAC, figures with ActualText are left
/// out: that text replaces their content (ISO 32000-1, 14.9.4), so assistive technology does
/// not present them as illustrations.
fn figure_bbox(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in of_type(tree, "Figure") {
        if e.actual_text.is_some() || content_pages(tree, e).len() != 1 {
            continue;
        }
        s.check(e.has_bbox, || {
            finding(tree, id, "Figure on a single page has no BBox".to_string())
        });
    }
}

fn one_h_kid(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in each(tree) {
        let n = kid_types(tree, e).iter().filter(|k| *k == "H").count();
        s.check(n <= 1, || {
            finding(tree, id, format!("{} has {n} H kids", e.raw_type))
        });
    }
}

fn note_id(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in of_type(tree, "Note") {
        s.check(e.id.as_ref().is_some_and(|i| !i.is_empty()), || {
            finding(tree, id, "Note has no ID".to_string())
        });
    }
}

fn note_id_unique(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    let mut counts: HashMap<&[u8], usize> = HashMap::new();
    for (_, e) in of_type(tree, "Note") {
        if let Some(i) = e.id.as_deref().filter(|i| !i.is_empty()) {
            *counts.entry(i).or_default() += 1;
        }
    }
    for (id, e) in of_type(tree, "Note") {
        if let Some(i) = e.id.as_deref().filter(|i| !i.is_empty()) {
            s.check(counts[i] == 1, || {
                finding(
                    tree,
                    id,
                    format!(
                        "Note ID \"{}\" is used {} times",
                        String::from_utf8_lossy(i),
                        counts[i]
                    ),
                )
            });
        }
    }
}

fn heading_level(e: &StructElem) -> Option<u32> {
    let ty = e.standard_type.as_deref()?;
    let n = ty.strip_prefix('H')?.parse::<u32>().ok()?;
    (1..=6).contains(&n).then_some(n)
}

fn heading_levels(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    let mut previous = 0;
    for (id, e) in each(tree) {
        let Some(level) = heading_level(e) else {
            continue;
        };
        s.check(level <= previous + 1, || {
            let after = if previous == 0 {
                "as the first heading".to_string()
            } else {
                format!("after H{previous}")
            };
            finding(tree, id, format!("H{level} {after} skips a level"))
        });
        previous = level;
    }
}

fn h_with_hn(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    let uses_hn = each(tree).any(|(_, e)| heading_level(e).is_some());
    for (id, _) in of_type(tree, "H") {
        s.check(!uses_hn, || {
            finding(
                tree,
                id,
                "H is used in a document that also uses H1-H6".to_string(),
            )
        });
    }
}

fn hn_with_h(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    let uses_h = of_type(tree, "H").next().is_some();
    for (id, e) in each(tree).filter(|(_, e)| heading_level(e).is_some()) {
        s.check(!uses_h, || {
            finding(
                tree,
                id,
                format!(
                    "{} is used in a document that also uses H",
                    e.standard_type.as_deref().unwrap_or("")
                ),
            )
        });
    }
}

fn formula_alt(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in of_type(tree, "Formula") {
        let ok = e.alt.as_deref().is_some_and(|a| !a.is_empty()) || e.actual_text.is_some();
        s.check(ok, || {
            finding(
                tree,
                id,
                "Formula has neither Alt nor ActualText".to_string(),
            )
        });
    }
}
