//! The PDF/UA-2 rules (ISO 14289-2), for PDF 2.0 files.
//!
//! Identifiers follow the clause and test numbers of the veraPDF PDF/UA-2 validation
//! profile (CC BY 4.0), as the PDF/UA-1 ones do. The rules on nesting (`ua2-32005-*`) are
//! those of ISO/TS 32005, which ISO 14289-2 requires. Checks that are the same in both
//! parts of the standard are shared with the PDF/UA-1 rules: the structure tree of a
//! PDF/UA-2 context has its types resolved through their namespaces.
//!
//! Not covered: 8.10.3.5 (alternative text of graphics in signatures).

use std::collections::{HashMap, HashSet};

use a11y_pdf_model::hayro_syntax::object::{
    Array, Dict, MaybeRef, Name, Object, Stream, String as PdfString,
};
use a11y_pdf_model::structure::{is_numbered_heading, is_standard_in, namespace};
use a11y_pdf_model::text::{decode_text_string, has_private_use};
use a11y_pdf_model::{
    Annotation, ElemId, ObjRef, RoleResolution, Severity, StructElem, StructKid, StructTree,
};

use super::structure::{each, finding, kid_types, of_type, parent_type};
use super::{CheckFn, Context, Rule, RuleKind, RuleMeta, Sink};
use super::{content, document, fonts, nesting, objects, structure, tables};
use crate::report::Finding;

macro_rules! rules {
    ($($clause:literal $test:literal $summary:literal $check:path;)*) => {
        vec![$(Rule {
            meta: RuleMeta {
                id: concat!("ua2-", $clause, "-", $test),
                clause: $clause,
                test: $test,
                kind: RuleKind::Machine,
                severity: Severity::Error,
                summary: $summary,
                matterhorn: &[],
            },
            check: $check as CheckFn,
        }),*]
    };
}

/// The rules, in catalogue order.
pub(super) fn rules() -> Vec<Rule> {
    rules![
        "5" 1 "The XMP metadata identifies the file as PDF/UA (pdfuaid:part)." document::identification;
        "5" 2 "pdfuaid:part is 2." part_is_two;
        "5" 3 "pdfuaid:part uses the namespace prefix pdfuaid." document::part_prefix;
        "5" 4 "pdfuaid:rev uses the namespace prefix pdfuaid." rev_prefix;
        "5" 5 "pdfuaid:rev is 2024." rev_is_2024;
        "6.1" 1 "The file is PDF 2.0 (header or catalog Version)." version;
        "6.2" 1 "The catalog has MarkInfo with Marked set to true." document::marked;
        "8.2.1" 1 "The catalog has a StructTreeRoot." document::struct_tree_root;
        "8.2.1" 2 "Structure elements have a P (parent) entry." structure::parent_entry;
        "8.2.2" 1 "All content is either tagged or marked as an artifact." content::untagged;
        "8.2.4" 1 "Structure types belong to, or are mapped to, the PDF 1.7, PDF 2.0 or MathML namespace." standard_types;
        "8.2.4" 2 "The role maps have no circular mapping." circular;
        "8.2.4" 3 "Structure types are not mapped to others of the same namespace." same_namespace;
        "8.2.4" 4 "Standard structure types are not remapped." remapped;
        "8.2.5.2" 1 "The only child of the structure tree root is a Document." root_document;
        "8.2.5.2" 2 "The root Document is in the PDF 2.0 namespace." root_namespace;
        "8.2.5.8" 1 "TOCI, or an element inside it, identifies its target with Ref." toci_ref;
        "8.2.5.12" 1 "The H structure type is not used." no_h;
        "8.2.5.14" 1 "The Note structure type is not used (PDF 2.0 has FENote)." no_note;
        "8.2.5.14" 2 "The elements an FENote refers to refer back to it." note_refs;
        "8.2.5.14" 3 "An FENote refers to every element that refers to it." note_backrefs;
        "8.2.5.14" 4 "The NoteType of an FENote is Footnote, Endnote or None." note_type;
        "8.2.5.20" 1 "Link annotations are inside a Link or Reference structure element, or are artifacts." link_parent;
        "8.2.5.20" 2 "Links to different targets are in separate Link or Reference elements." link_targets;
        "8.2.5.23" 1 "Ruby contains RB and RT, or RB, RP, RT and RP." ruby;
        "8.2.5.24" 1 "Warichu contains WP, WT and WP." warichu;
        "8.2.5.25" 1 "A list with labels (Lbl) has a ListNumbering other than None." list_numbering;
        "8.2.5.25" 2 "Content of LI is inside Lbl or LBody." li_content;
        "8.2.5.26" 1 "Table cells do not overlap." tables::overlap;
        "8.2.5.26" 2 "Row spans do not extend past their row group (THead, TBody, TFoot)." row_spans;
        "8.2.5.26" 3 "No table row has more columns than the first row." tables::wide_rows;
        "8.2.5.26" 4 "No table row has fewer columns than the first row." tables::narrow_rows;
        "8.2.5.26" 5 "Data cells (TD) are associated with a header through Headers or a scoped TH." tables::header_association;
        "8.2.5.26" 6 "Headers of data cells (TD) refer to existing TH IDs." tables::unknown_headers;
        "8.2.5.27" 1 "A Caption is the first or last kid of its parent." caption_position;
        "8.2.5.28.2" 1 "Figure has alternate text (Alt) or replacement text (ActualText)." structure::figure_alt;
        "8.2.5.29" 1 "MathML math is inside Formula." math_parent;
        "8.4.3" 1 "Content in the private use area of Unicode has ActualText or Alt." private_use;
        "8.4.3" 2 "ActualText has no private use characters." actual_text_private_use;
        "8.4.3" 3 "Alt has no private use characters." alt_private_use;
        "8.4.4" 1 "The catalog has a non-empty Lang." catalog_lang;
        "8.4.4" 2 "Every Lang value is a valid language tag." document::lang_syntax;
        "8.4.5.3.1" 1 "The CIDSystemInfo of a composite font's CIDFont is compatible with its CMap." fonts::cid_system_info;
        "8.4.5.3.2" 1 "Embedded CIDFontType2 fonts have a CIDToGIDMap." fonts::cid_to_gid_map;
        "8.4.5.4" 1 "CMaps are either predefined (ISO 32000-2, Table 116) or embedded." fonts::cmap_embedded;
        "8.4.5.4" 2 "Embedded CMaps declare the same WMode in the stream dictionary and in the CMap program." fonts::cmap_wmode;
        "8.4.5.4" 3 "Embedded CMaps only reference (usecmap) predefined CMaps." fonts::cmap_use;
        "8.4.5.5.1" 1 "Fonts used for rendering are embedded." fonts::embedded;
        "8.4.5.5.1" 2 "Embedded fonts define every glyph used for rendering." fonts::glyphs_present;
        "8.4.5.6" 1 "Glyph widths in the font dictionary match the embedded font program." fonts::widths;
        "8.4.5.7" 1 "Non-symbolic TrueType programs have a non-symbolic cmap subtable." fonts::nonsymbolic_cmap;
        "8.4.5.7" 2 "Non-symbolic TrueType fonts use MacRomanEncoding or WinAnsiEncoding." fonts::truetype_encoding;
        "8.4.5.7" 3 "Symbolic TrueType fonts have no Encoding entry." fonts::symbolic_truetype_encoding;
        "8.4.5.7" 4 "Symbolic TrueType programs have exactly one cmap subtable or a (3,0) subtable." fonts::symbolic_cmap;
        "8.4.5.8" 1 "Every character code used maps to Unicode." fonts::unicode;
        "8.4.5.8" 2 "Unicode values from ToUnicode are not U+0000, U+FEFF or U+FFFE." fonts::unicode_values;
        "8.4.5.9" 1 "The .notdef glyph is not used." fonts::notdef;
        "8.6" 1 "Text strings have no private use characters." strings_private_use;
        "8.7" 1 "Optional content configurations (D and Configs) have a non-empty Name." objects::oc_name;
        "8.7" 2 "Optional content configurations have no AS entry." objects::oc_as;
        "8.8" 1 "Destinations of links and bookmarks in the document are structure destinations." destinations;
        "8.8" 2 "Go-to actions have a structure destination." goto_actions;
        "8.9.2.2" 1 "Annotations with the Invisible flag are artifacts." invisible;
        "8.9.2.2" 2 "Annotations with NoView and without ToggleNoView are artifacts." no_view;
        "8.9.2.3" 1 "Tagged markup annotations are inside an Annot structure element." markup_parent;
        "8.9.2.3" 2 "RC and Contents of markup annotations have the same text." rich_contents;
        "8.9.2.4.7" 1 "Stamp annotations have a Name or Contents." stamp;
        "8.9.2.4.8" 1 "Ink annotations have Contents." ink;
        "8.9.2.4.9" 1 "Popup annotations are not in the structure tree." popup;
        "8.9.2.4.10" 1 "File specifications of file attachment annotations have AFRelationship." attachment;
        "8.9.2.4.11" 1 "There are no Sound annotations." sound;
        "8.9.2.4.11" 2 "There are no Movie annotations." movie;
        "8.9.2.4.12" 1 "Screen annotations have Contents." screen;
        "8.9.2.4.13" 1 "Widgets without width and height are artifacts." empty_widget;
        "8.9.2.4.14" 1 "PrinterMark annotations are artifacts." printer_mark;
        "8.9.2.4.15" 1 "There are no TrapNet annotations." trap_net;
        "8.9.2.4.16" 1 "Tagged Watermark annotations are inside an Annot structure element." watermark;
        "8.9.2.4.19" 1 "3D annotations have Contents." three_d;
        "8.9.2.4.19" 2 "RichMedia annotations have Contents." rich_media;
        "8.9.3.3" 1 "Pages with annotations have Tabs set to A, W or S." tabs;
        "8.9.4.2" 1 "Contents of an annotation is the same as the Alt of its structure element." contents_is_alt;
        "8.10.1" 1 "Widget annotations are inside a Form structure element, or are artifacts." widget_parent;
        "8.10.1" 2 "A Form structure element has at most one widget." one_widget;
        "8.10.1" 3 "There are no XFA forms." no_xfa;
        "8.10.2.3" 1 "Widgets without a label (Lbl) have Contents." widget_label;
        "8.10.2.3" 2 "Widgets with additional actions (AA) have Contents." widget_actions;
        "8.10.3.3" 1 "RV and V of text fields have the same text." rich_value;
        "8.11.1" 1 "The XMP metadata has a dc:title." document::dc_title;
        "8.11.1" 2 "The catalog has a Metadata stream." document::metadata;
        "8.11.2" 1 "ViewerPreferences DisplayDocTitle is true." document::display_doc_title;
        "8.14.1" 1 "Embedded files have a description (Desc)." embedded_desc;
        "32005" 1 "Structure elements contain only the types that ISO/TS 32005 allows." forbidden_kids;
        "32005" 2 "Elements that may have one Caption, H, THead or TFoot have at most one." at_most_one;
        "32005" 3 "Grouping, list and table elements have no content of their own." no_content;
    ]
}

// ── Identification ──────────────────────────────────────────────

fn part_is_two(c: &Context<'_>, s: &mut Sink) {
    if let Some(p) = c.xmp().and_then(|x| x.part.as_ref()) {
        s.check(p.value == "2", || {
            Finding::new(format!("pdfuaid:part is \"{}\"", p.value))
        });
    }
}

fn rev_prefix(c: &Context<'_>, s: &mut Sink) {
    document::prefix_rule(c.xmp().and_then(|x| x.rev.as_ref()), "rev", s);
}

fn rev_is_2024(c: &Context<'_>, s: &mut Sink) {
    // Without an identification at all, 5-1 fails and this one has nothing to check.
    let Some(x) = c.xmp().filter(|x| x.part.is_some()) else {
        return;
    };
    let rev = x.rev.as_ref().map(|r| r.value.as_str());
    s.check(rev == Some("2024"), || {
        Finding::new(match rev {
            Some(r) => format!("pdfuaid:rev is \"{r}\""),
            None => "the XMP metadata has no pdfuaid:rev".to_owned(),
        })
    });
}

fn catalog<'a>(c: &'a Context<'_>) -> Option<Dict<'a>> {
    let xref = c.doc.pdf().xref();
    xref.get(xref.root_id())
}

fn version(c: &Context<'_>, s: &mut Sink) {
    let bytes = c.doc.bytes();
    let start = &bytes[..bytes.len().min(1024)];
    let header = start
        .windows(5)
        .position(|w| w == b"%PDF-")
        .and_then(|i| start.get(i + 5..i + 8))
        .map(|v| String::from_utf8_lossy(v).into_owned());
    let declared = catalog(c)
        .and_then(|d| d.get::<Name<'_>>(b"Version"))
        .map(|n| n.as_str().to_string());
    // A Version older than the header is ignored (ISO 32000-2, 7.7.2).
    let version = header.max(declared).unwrap_or_default();
    s.check(version == "2.0", || {
        Finding::new(format!("the file is PDF {version}"))
    });
}

// ── Structure types ─────────────────────────────────────────────

fn standard_types(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in each(tree) {
        let ns = e.namespace;
        let (role, _) = tree.resolve_role_ns(&e.raw_type, ns);
        if role == RoleResolution::Cycle {
            continue; // reported by 8.2.4-2
        }
        s.check(matches!(role, RoleResolution::Standard(_)), || {
            let place = match ns {
                Some(_) => format!("the namespace {}", tree.namespace_url(ns)),
                None => "no namespace".to_owned(),
            };
            finding(
                tree,
                id,
                format!(
                    "{} (in {place}) is not, and is not mapped to, a standard type",
                    e.raw_type
                ),
            )
        });
    }
}

/// The steps of the role mapping of an element, without stopping at standard types; and
/// whether it loops.
fn role_steps<'t>(
    tree: &'t StructTree,
    e: &'t StructElem,
) -> (Vec<(&'t str, Option<usize>)>, bool) {
    let mut steps = vec![(e.raw_type.as_str(), e.namespace)];
    while let Some(next) = tree.role_target(steps[steps.len() - 1].0, steps[steps.len() - 1].1) {
        if steps.contains(&next) {
            return (steps, true);
        }
        steps.push(next);
    }
    (steps, false)
}

fn circular(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in each(tree) {
        s.check(!role_steps(tree, e).1, || {
            finding(
                tree,
                id,
                format!("the role mapping of {} is circular", e.raw_type),
            )
        });
    }
}

fn same_namespace(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in each(tree) {
        if e.namespace.is_none() {
            continue;
        }
        // Also through another namespace, and only between namespaces given explicitly.
        let (steps, _) = role_steps(tree, e);
        let explicit: Vec<(&str, &str)> = steps
            .iter()
            .filter(|(_, ns)| ns.is_some())
            .map(|(t, ns)| (*t, tree.namespace_url(*ns)))
            .collect();
        let same = explicit.iter().enumerate().find_map(|(i, (from, url))| {
            let (to, _) = explicit[i + 1..].iter().find(|(_, u)| u == url)?;
            Some((*from, *to, *url))
        });
        s.check(same.is_none(), || {
            let (from, to, url) = same.unwrap_or_default();
            finding(
                tree,
                id,
                format!("{from} is mapped to {to} in the same namespace, {url}"),
            )
        });
    }
}

fn remapped(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in each(tree) {
        let ns = e.namespace;
        if !is_standard_in(tree.namespace_url(ns), &e.raw_type) {
            continue;
        }
        let target = tree.role_target(&e.raw_type, ns);
        s.check(target.is_none(), || {
            finding(
                tree,
                id,
                format!(
                    "standard type {} is remapped to {}",
                    e.raw_type,
                    target.map_or("", |t| t.0)
                ),
            )
        });
    }
}

fn root_kids(tree: &StructTree) -> Vec<&StructElem> {
    tree.top_level
        .iter()
        .filter_map(|k| match k {
            StructKid::Elem(id) => Some(tree.elem(*id)),
            _ => None,
        })
        .collect()
}

fn ty(e: &StructElem) -> &str {
    e.standard_type.as_deref().unwrap_or("")
}

fn root_document(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    let kids = root_kids(tree);
    s.check(kids.len() == 1 && ty(kids[0]) == "Document", || {
        let types: Vec<&str> = kids.iter().map(|e| e.raw_type.as_str()).collect();
        Finding::new(format!(
            "the structure tree root has {} instead of a single Document",
            if types.is_empty() {
                "no elements".to_owned()
            } else {
                types.join(", ")
            }
        ))
        .object(tree.root)
    });
}

fn root_namespace(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    let kids = root_kids(tree);
    let [root] = kids[..] else { return };
    if ty(root) != "Document" {
        return; // reported by 8.2.5.2-1
    }
    let (_, ns) = tree.resolve_role_ns(&root.raw_type, root.namespace);
    s.check(ns == namespace::PDF2, || {
        Finding::new(format!("the root Document is in the namespace {ns}")).object(root.obj)
    });
}

// ── Requirements of structure types ─────────────────────────────

/// Bound on the depth of descendants followed.
const MAX_DEPTH: usize = 64;

/// Whether an element or a descendant satisfies `f`.
fn any_inside(tree: &StructTree, e: &StructElem, f: &dyn Fn(&StructElem) -> bool) -> bool {
    fn walk(
        tree: &StructTree,
        e: &StructElem,
        depth: usize,
        f: &dyn Fn(&StructElem) -> bool,
    ) -> bool {
        f(e) || (depth < MAX_DEPTH
            && e.kids.iter().any(|k| match k {
                StructKid::Elem(id) => walk(tree, tree.elem(*id), depth + 1, f),
                _ => false,
            }))
    }
    walk(tree, e, 0, f)
}

fn toci_ref(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in of_type(tree, "TOCI") {
        s.check(any_inside(tree, e, &|x| !x.refs.is_empty()), || {
            finding(tree, id, "TOCI has no Ref to its target".to_owned())
        });
    }
}

fn not_used(c: &Context<'_>, s: &mut Sink, name: &'static str) {
    let Some(tree) = &c.tree else { return };
    for (id, _) in of_type(tree, name) {
        s.check(false, || {
            finding(tree, id, format!("the {name} structure type is used"))
        });
    }
}

fn no_h(c: &Context<'_>, s: &mut Sink) {
    not_used(c, s, "H");
}

fn no_note(c: &Context<'_>, s: &mut Sink) {
    not_used(c, s, "Note");
}

fn note_refs(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in of_type(tree, "FENote") {
        let Some(own) = e.obj else { continue };
        let silent = e
            .refs
            .iter()
            .filter(|r| {
                tree.by_obj(**r)
                    .is_none_or(|t| !tree.elem(t).refs.contains(&own))
            })
            .count();
        s.check(silent == 0, || {
            finding(
                tree,
                id,
                format!("{silent} elements in the Ref of FENote do not refer to it"),
            )
        });
    }
}

fn note_backrefs(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    let mut referring: HashMap<ObjRef, Vec<Option<ObjRef>>> = HashMap::new();
    for (_, e) in each(tree) {
        for r in &e.refs {
            referring.entry(*r).or_default().push(e.obj);
        }
    }
    for (id, e) in of_type(tree, "FENote") {
        let Some(own) = e.obj else { continue };
        let missing = referring.get(&own).map_or(0, |from| {
            from.iter()
                .filter(|f| f.is_none_or(|f| !e.refs.contains(&f)))
                .count()
        });
        s.check(missing == 0, || {
            finding(
                tree,
                id,
                format!("FENote does not refer to {missing} elements that refer to it"),
            )
        });
    }
}

fn note_type(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in of_type(tree, "FENote") {
        // The default is None.
        let t = e.note_type.as_deref().unwrap_or("None");
        s.check(matches!(t, "Footnote" | "Endnote" | "None"), || {
            finding(tree, id, format!("NoteType is {t}"))
        });
    }
}

fn exact_kids(c: &Context<'_>, s: &mut Sink, name: &'static str, allowed: &[&[&str]]) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in of_type(tree, name) {
        let kids = kid_types(tree, e);
        s.check(allowed.iter().any(|a| kids == *a), || {
            finding(tree, id, format!("{name} contains {}", kids.join(", ")))
        });
    }
}

fn ruby(c: &Context<'_>, s: &mut Sink) {
    exact_kids(c, s, "Ruby", &[&["RB", "RT"], &["RB", "RP", "RT", "RP"]]);
}

fn warichu(c: &Context<'_>, s: &mut Sink) {
    exact_kids(c, s, "Warichu", &[&["WP", "WT", "WP"]]);
}

fn list_numbering(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in of_type(tree, "L") {
        let labels = e.kids.iter().any(|k| match k {
            StructKid::Elem(li) => {
                let li = tree.elem(*li);
                ty(li) == "LI" && kid_types(tree, li).iter().any(|t| t == "Lbl")
            }
            _ => false,
        });
        if !labels {
            continue;
        }
        let numbering = e.list_numbering.as_deref();
        s.check(numbering.is_some_and(|n| n != "None"), || {
            finding(
                tree,
                id,
                match numbering {
                    Some(n) => format!("the list has labels and ListNumbering is {n}"),
                    None => "the list has labels and no ListNumbering".to_owned(),
                },
            )
        });
    }
}

/// Marked content that draws something directly in an element.
fn own_content(c: &Context<'_>, e: &StructElem) -> usize {
    e.kids
        .iter()
        .filter(|k| match k {
            StructKid::Mcid { mcid, page, stream } => c.draws(e, *mcid, *page, *stream),
            _ => false,
        })
        .count()
}

fn li_content(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in of_type(tree, "LI") {
        s.check(own_content(c, e) == 0, || {
            finding(tree, id, "LI has content outside Lbl and LBody".to_owned())
        });
    }
}

fn row_spans(c: &Context<'_>, s: &mut Sink) {
    for (id, table, tree) in tables::tables(c) {
        let rows = tables::rows(tree, table);
        // For each row, where its group ends: rows with the same parent, one after another.
        let mut ends = vec![rows.len(); rows.len()];
        for i in (0..rows.len().saturating_sub(1)).rev() {
            let same = tree.elem(rows[i]).parent == tree.elem(rows[i + 1]).parent;
            ends[i] = if same { ends[i + 1] } else { i + 1 };
        }
        let l = tables::layout(tree, table);
        let bad = l.cells.iter().find(|x| x.row + x.rows > ends[x.row]);
        s.check(bad.is_none(), || {
            let (row, span) = bad.map_or((0, 0), |x| (x.row + 1, x.rows));
            finding(
                tree,
                id,
                format!("a cell in row {row} spans {span} rows, past the end of its row group"),
            )
        });
    }
}

fn caption_position(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in each(tree) {
        let kids = kid_types(tree, e);
        if !kids.iter().any(|k| k == "Caption") {
            continue;
        }
        let inner = kids.len() > 2 && kids[1..kids.len() - 1].iter().any(|k| k == "Caption");
        s.check(!inner, || {
            finding(
                tree,
                id,
                format!("{} has a Caption between other kids", e.raw_type),
            )
        });
    }
}

fn math_parent(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in of_type(tree, "MathML:math") {
        let parent = parent_type(tree, e);
        let ok = parent
            .as_deref()
            .is_some_and(|p| p == "Formula" || p.starts_with("MathML:"));
        s.check(ok, || {
            finding(
                tree,
                id,
                format!(
                    "math is inside {}",
                    parent.as_deref().unwrap_or("no standard type")
                ),
            )
        });
    }
}

// ── Text ────────────────────────────────────────────────────────

fn private_use(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for p in &c.content.pages {
        for m in p.marked.iter().filter(|m| m.stats.private_use_glyphs > 0) {
            let Some(id) = c.mcid_elem(p.index, m.stream, m.mcid) else {
                continue; // untagged: reported by 8.2.2-1
            };
            let mut cur = Some(id);
            let mut replaced = false;
            while let Some(e) = cur.map(|i| tree.elem(i)) {
                replaced |= e.alt.is_some() || e.actual_text.is_some();
                cur = e.parent;
            }
            s.check(replaced, || {
                finding(
                    tree,
                    id,
                    format!(
                        "{} glyphs map to the private use area, without ActualText or Alt",
                        m.stats.private_use_glyphs
                    ),
                )
                .page(p.index)
            });
        }
    }
}

fn text_private_use(
    c: &Context<'_>,
    s: &mut Sink,
    key: &str,
    get: fn(&StructElem) -> Option<&str>,
) {
    if let Some(tree) = &c.tree {
        for (id, e) in each(tree) {
            if let Some(text) = get(e) {
                s.check(!has_private_use(text), || {
                    finding(tree, id, format!("{key} has private use characters"))
                });
            }
        }
    }
    for p in &c.content.pages {
        for t in p.span_texts.iter().filter(|t| t.key == key) {
            s.check(!t.private_use, || {
                Finding::new(format!(
                    "{key} of Span marked content has private use characters"
                ))
                .page(p.index)
            });
        }
    }
}

fn actual_text_private_use(c: &Context<'_>, s: &mut Sink) {
    text_private_use(c, s, "ActualText", |e| e.actual_text.as_deref());
}

fn alt_private_use(c: &Context<'_>, s: &mut Sink) {
    text_private_use(c, s, "Alt", |e| e.alt.as_deref());
}

fn catalog_lang(c: &Context<'_>, s: &mut Sink) {
    s.check(c.has_catalog_lang(), || {
        Finding::new("the catalog has no Lang, or an empty one").object(c.catalog.obj)
    });
}

/// Strings people read: titles, expansions and languages of the structure, descriptions of
/// annotations, fields and files, and bookmarks. `Alt` and `ActualText` have own rules.
fn strings_private_use(c: &Context<'_>, s: &mut Sink) {
    let mut check = |text: &str, what: &str, obj: Option<ObjRef>| {
        s.check(!has_private_use(text), || {
            Finding::new(format!("{what} has private use characters")).object(obj)
        });
    };
    if let Some(lang) = &c.catalog.lang {
        check(lang, "Lang of the catalog", c.catalog.obj);
    }
    for (_, e) in c.tree.iter().flat_map(each) {
        for (text, what) in [(&e.title, "T"), (&e.expansion, "E"), (&e.lang, "Lang")] {
            if let Some(t) = text {
                check(t, &format!("{what} of {}", e.raw_type), e.obj);
            }
        }
    }
    for a in &c.annotations {
        if let Some(t) = &a.contents {
            check(&t.value, "Contents of an annotation", a.obj);
        }
    }
    for f in &c.fields {
        if let Some(t) = &f.tu {
            check(&t.value, "TU of a form field", f.obj);
        }
    }
    objects::each_dict(c, |d, obj| {
        if is_outline_item(d)
            && let Some(t) = string(d, b"Title")
        {
            check(&t, "the title of a bookmark", obj);
        }
        if d.contains_key(b"EF")
            && let Some(t) = string(d, b"Desc")
        {
            check(&t, "Desc of an embedded file", obj);
        }
    });
}

// ── Destinations ────────────────────────────────────────────────

fn string(d: &Dict<'_>, key: &[u8]) -> Option<String> {
    d.get::<PdfString<'_>>(key)
        .map(|s| decode_text_string(s.as_bytes()))
}

fn is_name(d: &Dict<'_>, key: &[u8], value: &str) -> bool {
    d.get::<Name<'_>>(key).is_some_and(|n| n.as_str() == value)
}

fn is_outline_item(d: &Dict<'_>) -> bool {
    d.contains_key(b"Title")
        && d.contains_key(b"Parent")
        && [&b"Dest"[..], b"A", b"Prev", b"Next", b"First", b"Count"]
            .iter()
            .any(|k| d.contains_key(k))
}

/// The entries of a name tree.
fn name_tree<'a>(root: &Dict<'a>, visit: &mut dyn FnMut(&[u8], Object<'a>)) {
    fn node<'a>(
        d: &Dict<'a>,
        depth: usize,
        seen: &mut HashSet<ObjRef>,
        visit: &mut dyn FnMut(&[u8], Object<'a>),
    ) {
        if depth > MAX_DEPTH || d.obj_id().is_some_and(|o| !seen.insert(ObjRef::from(o))) {
            return;
        }
        if let Some(names) = d.get::<Array<'a>>(b"Names") {
            let mut items = names.iter::<Object<'a>>();
            while let (Some(key), Some(value)) = (items.next(), items.next()) {
                if let Object::String(key) = key {
                    visit(key.as_bytes(), value);
                }
            }
        }
        if let Some(kids) = d.get::<Array<'a>>(b"Kids") {
            for kid in kids.iter::<Dict<'a>>() {
                node(&kid, depth + 1, seen, visit);
            }
        }
    }
    node(root, 0, &mut HashSet::new(), visit);
}

/// Whether each named destination of the document is a structure destination.
fn named_destinations(c: &Context<'_>) -> HashMap<Vec<u8>, bool> {
    let mut out = HashMap::new();
    let Some(cat) = catalog(c) else { return out };
    if let Some(dests) = cat.get::<Dict<'_>>(b"Dests") {
        for key in dests.keys() {
            if let Some(o) = dests.get::<Object<'_>>(key.as_ref()) {
                let is_structure = to_structure(&o, &HashMap::new()) == Some(true);
                out.insert(key.as_str().as_bytes().to_vec(), is_structure);
            }
        }
    }
    if let Some(tree) = cat
        .get::<Dict<'_>>(b"Names")
        .and_then(|n| n.get::<Dict<'_>>(b"Dests"))
    {
        name_tree(&tree, &mut |key, o| {
            let is_structure = to_structure(&o, &HashMap::new()) == Some(true);
            out.insert(key.to_vec(), is_structure);
        });
    }
    out
}

/// Whether a destination leads to a structure element (ISO 32000-2, 12.3.2.3) instead of
/// a page. `None` for a name that is not defined.
fn to_structure(dest: &Object<'_>, named: &HashMap<Vec<u8>, bool>) -> Option<bool> {
    match dest {
        Object::Array(a) => Some(matches!(
            a.iter::<Object<'_>>().next(),
            Some(Object::Dict(d)) if d.contains_key(b"S") && !is_name(&d, b"Type", "Page")
        )),
        // The value of a named destination.
        Object::Dict(d) => Some([&b"SD"[..], b"D"].iter().any(|k| {
            d.get::<Array<'_>>(k)
                .is_some_and(|a| to_structure(&Object::Array(a), named) == Some(true))
        })),
        Object::String(s) => named.get::<[u8]>(s.as_bytes().as_ref()).copied(),
        Object::Name(n) => named.get(n.as_str().as_bytes()).copied(),
        _ => None,
    }
}

fn destinations(c: &Context<'_>, s: &mut Sink) {
    let named = named_destinations(c);
    let mut check = |dest: Option<Object<'_>>, what: &str, obj: Option<ObjRef>| {
        if let Some(ok) = dest.and_then(|d| to_structure(&d, &named)) {
            s.check(ok, || {
                Finding::new(format!(
                    "the destination of {what} is a page, not a structure element"
                ))
                .object(obj)
            });
        }
    };
    objects::each_dict(c, |d, obj| {
        if is_name(d, b"Subtype", "Link") {
            check(d.get(b"Dest"), "a link", obj);
        } else if is_outline_item(d) {
            check(d.get(b"Dest"), "a bookmark", obj);
        }
    });
    if let Some(cat) = catalog(c)
        && let Some(open @ Object::Array(_)) = cat.get::<Object<'_>>(b"OpenAction")
    {
        check(Some(open), "the open action", c.catalog.obj);
    }
}

fn goto_actions(c: &Context<'_>, s: &mut Sink) {
    let named = named_destinations(c);
    objects::each_dict(c, |d, obj| {
        if !is_name(d, b"S", "GoTo") {
            return;
        }
        let sd = d
            .get::<Object<'_>>(b"SD")
            .and_then(|o| to_structure(&o, &named));
        let to = d
            .get::<Object<'_>>(b"D")
            .and_then(|o| to_structure(&o, &named));
        if sd.is_none() && to.is_none() {
            return;
        }
        s.check(sd == Some(true) || to == Some(true), || {
            Finding::new("a go-to action leads to a page, not to a structure element").object(obj)
        });
    });
}

// ── Annotations ─────────────────────────────────────────────────

const MARKUP: &[&str] = &[
    "Text",
    "FreeText",
    "Line",
    "Square",
    "Circle",
    "Polygon",
    "PolyLine",
    "Highlight",
    "Underline",
    "Squiggly",
    "StrikeOut",
    "Caret",
    "Stamp",
    "Ink",
    "FileAttachment",
    "Redact",
    "Projection",
];

fn about(a: &Annotation, message: &str) -> Finding {
    Finding::new(format!(
        "{} annotation: {message}",
        a.subtype.as_deref().unwrap_or("untyped")
    ))
    .object(a.obj)
    .page(a.page)
}

/// The type of the structure element around an annotation; `None` when it is not real
/// content: outside the structure tree, or in an Artifact element.
fn real_parent<'c>(c: &'c Context<'_>, a: &Annotation) -> Option<&'c str> {
    let tree = c.tree.as_ref()?;
    let e = tree.elem(c.annotation_parent(a)?);
    Some(e.standard_type.as_deref().unwrap_or(&e.raw_type)).filter(|t| *t != "Artifact")
}

fn of_subtype<'c>(
    c: &'c Context<'_>,
    subtypes: &'c [&'c str],
) -> impl Iterator<Item = &'c Annotation> {
    c.annotations
        .iter()
        .filter(move |a| a.subtype.as_deref().is_some_and(|t| subtypes.contains(&t)))
}

fn dict<'a>(c: &'a Context<'_>, a: &Annotation) -> Option<Dict<'a>> {
    c.doc.dict(a.obj?)
}

fn has_contents(a: &Annotation) -> bool {
    a.contents.as_ref().is_some_and(|t| !t.value.is_empty())
}

fn inside(c: &Context<'_>, s: &mut Sink, subtypes: &[&str], parents: &[&str]) {
    for a in of_subtype(c, subtypes) {
        let Some(parent) = real_parent(c, a) else {
            continue;
        };
        s.check(parents.contains(&parent), || {
            about(
                a,
                &format!("inside {parent}, expected {}", parents.join(" or ")),
            )
        });
    }
}

fn needs_contents(c: &Context<'_>, s: &mut Sink, subtype: &str) {
    for a in of_subtype(c, &[subtype]) {
        s.check(has_contents(a), || about(a, "no Contents"));
    }
}

fn not_allowed(c: &Context<'_>, s: &mut Sink, subtype: &str) {
    for a in of_subtype(c, &[subtype]) {
        s.check(false, || about(a, "not allowed in PDF/UA-2"));
    }
}

fn is_artifact(c: &Context<'_>, s: &mut Sink, a: &Annotation, why: &str) {
    s.check(real_parent(c, a).is_none(), || {
        about(a, &format!("{why}, but it is in the structure tree"))
    });
}

fn link_parent(c: &Context<'_>, s: &mut Sink) {
    inside(c, s, &["Link"], &["Link", "Reference"]);
}

/// A text that is the same for equal objects: what a link leads to.
fn signature(o: &MaybeRef<Object<'_>>, depth: usize, out: &mut String) {
    use std::fmt::Write as _;
    let o = match o {
        MaybeRef::Ref(r) => {
            let _ = write!(out, "{} ", ObjRef::from(*r));
            return;
        }
        MaybeRef::NotRef(o) => o,
    };
    match o {
        Object::Array(a) if depth < 8 => {
            out.push('[');
            for item in a.raw_iter() {
                signature(&item, depth + 1, out);
            }
            out.push(']');
        }
        Object::Dict(d) if depth < 8 => {
            let mut keys: Vec<_> = d.keys().map(|k| k.as_str().to_string()).collect();
            keys.sort();
            out.push('<');
            for key in keys {
                let _ = write!(out, "/{key} ");
                if let Some(v) = d.get_raw::<Object<'_>>(key.as_bytes()) {
                    signature(&v, depth + 1, out);
                }
            }
            out.push('>');
        }
        Object::Number(n) => {
            let _ = write!(out, "{} ", n.as_f64());
        }
        Object::String(t) => {
            let _ = write!(out, "{:?} ", t.as_bytes());
        }
        Object::Name(n) => {
            let _ = write!(out, "/{} ", n.as_str());
        }
        Object::Boolean(b) => {
            let _ = write!(out, "{b} ");
        }
        _ => {}
    }
}

/// What a link annotation leads to: its action or its destination.
fn link_target(d: &Dict<'_>) -> String {
    let mut out = String::new();
    if let Some(a) = d.get::<Dict<'_>>(b"A") {
        signature(&MaybeRef::NotRef(Object::Dict(a)), 0, &mut out);
    } else if let Some(dest) = d.get_raw::<Object<'_>>(b"Dest") {
        signature(&dest, 0, &mut out);
    }
    out
}

fn link_targets(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    let mut by_parent: HashMap<ElemId, Vec<String>> = HashMap::new();
    for a in of_subtype(c, &["Link"]) {
        if let (Some(p), Some(d)) = (c.annotation_parent(a), dict(c, a)) {
            by_parent.entry(p).or_default().push(link_target(&d));
        }
    }
    let mut parents: Vec<_> = by_parent.into_iter().collect();
    parents.sort_by_key(|(id, _)| *id);
    for (id, targets) in parents {
        if !matches!(ty(tree.elem(id)), "Link" | "Reference") {
            continue;
        }
        s.check(targets.iter().all(|t| *t == targets[0]), || {
            finding(
                tree,
                id,
                format!("{} link annotations with different targets", targets.len()),
            )
        });
    }
}

fn invisible(c: &Context<'_>, s: &mut Sink) {
    for a in c.annotations.iter().filter(|a| a.flags & 1 != 0) {
        is_artifact(c, s, a, "the Invisible flag is set");
    }
}

fn no_view(c: &Context<'_>, s: &mut Sink) {
    for a in c.annotations.iter() {
        if a.flags & 32 != 0 && a.flags & 256 == 0 {
            is_artifact(c, s, a, "NoView is set without ToggleNoView");
        }
    }
}

fn markup_parent(c: &Context<'_>, s: &mut Sink) {
    inside(c, s, MARKUP, &["Annot"]);
}

/// The text of a rich text value (XHTML), in a string or a stream.
fn rich_text(d: &Dict<'_>, key: &[u8]) -> Option<String> {
    let xml = match d.get::<Object<'_>>(key)? {
        Object::String(s) => decode_text_string(s.as_bytes()),
        Object::Stream(s) => stream_text(&s)?,
        _ => return None,
    };
    let doc = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}')).ok()?;
    Some(
        doc.descendants()
            .filter(|n| n.is_text())
            .filter_map(|n| n.text())
            .collect(),
    )
}

fn stream_text(s: &Stream<'_>) -> Option<String> {
    s.decoded().ok().map(|b| decode_text_string(&b))
}

/// Compares without white space: rich text has line breaks between its elements.
fn same_text(a: &str, b: &str) -> bool {
    let chars = |s: &str| -> Vec<char> { s.chars().filter(|c| !c.is_whitespace()).collect() };
    chars(a) == chars(b)
}

fn rich_contents(c: &Context<'_>, s: &mut Sink) {
    for a in of_subtype(c, MARKUP) {
        let (Some(contents), Some(rich)) =
            (&a.contents, dict(c, a).and_then(|d| rich_text(&d, b"RC")))
        else {
            continue;
        };
        s.check(same_text(&contents.value, &rich), || {
            about(a, "RC and Contents have different text")
        });
    }
}

fn stamp(c: &Context<'_>, s: &mut Sink) {
    for a in of_subtype(c, &["Stamp"]) {
        let named = dict(c, a).is_some_and(|d| d.contains_key(b"Name"));
        s.check(named || a.contents.is_some(), || {
            about(a, "neither Name nor Contents")
        });
    }
}

fn ink(c: &Context<'_>, s: &mut Sink) {
    needs_contents(c, s, "Ink");
}

fn popup(c: &Context<'_>, s: &mut Sink) {
    for a in of_subtype(c, &["Popup"]) {
        s.check(c.annotation_parent(a).is_none(), || {
            about(a, "in the structure tree")
        });
    }
}

fn attachment(c: &Context<'_>, s: &mut Sink) {
    for a in of_subtype(c, &["FileAttachment"]) {
        let Some(fs) = dict(c, a).and_then(|d| d.get::<Dict<'_>>(b"FS")) else {
            continue;
        };
        s.check(fs.contains_key(b"AFRelationship"), || {
            about(a, "its file specification has no AFRelationship")
        });
    }
}

fn sound(c: &Context<'_>, s: &mut Sink) {
    not_allowed(c, s, "Sound");
}

fn movie(c: &Context<'_>, s: &mut Sink) {
    not_allowed(c, s, "Movie");
}

fn screen(c: &Context<'_>, s: &mut Sink) {
    needs_contents(c, s, "Screen");
}

fn empty_widget(c: &Context<'_>, s: &mut Sink) {
    for a in of_subtype(c, &["Widget"]) {
        let rect: Vec<f64> = dict(c, a)
            .and_then(|d| d.get::<Array<'_>>(b"Rect"))
            .map(|r| r.iter::<f64>().collect())
            .unwrap_or_default();
        if let [x0, y0, x1, y1] = rect[..]
            && x0 == x1
            && y0 == y1
        {
            is_artifact(c, s, a, "it has no width and no height");
        }
    }
}

fn printer_mark(c: &Context<'_>, s: &mut Sink) {
    for a in of_subtype(c, &["PrinterMark"]) {
        is_artifact(c, s, a, "it must be an artifact");
    }
}

fn trap_net(c: &Context<'_>, s: &mut Sink) {
    not_allowed(c, s, "TrapNet");
}

fn watermark(c: &Context<'_>, s: &mut Sink) {
    inside(c, s, &["Watermark"], &["Annot"]);
}

fn three_d(c: &Context<'_>, s: &mut Sink) {
    needs_contents(c, s, "3D");
}

fn rich_media(c: &Context<'_>, s: &mut Sink) {
    needs_contents(c, s, "RichMedia");
}

fn tabs(c: &Context<'_>, s: &mut Sink) {
    for p in c.pages.iter().filter(|p| p.annotation_count > 0) {
        s.check(matches!(p.tabs.as_deref(), Some("A" | "W" | "S")), || {
            Finding::new(format!(
                "page has {} annotations and Tabs is {}",
                p.annotation_count,
                p.tabs.as_deref().unwrap_or("missing")
            ))
            .page(p.index)
            .object(p.obj)
        });
    }
}

fn contents_is_alt(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for a in &c.annotations {
        let alt = c
            .annotation_parent(a)
            .and_then(|id| tree.elem(id).alt.as_deref());
        let (Some(contents), Some(alt)) = (&a.contents, alt) else {
            continue;
        };
        s.check(contents.value == alt, || {
            about(a, "Contents differs from the Alt of its structure element")
        });
    }
}

// ── Forms ───────────────────────────────────────────────────────

fn widget_parent(c: &Context<'_>, s: &mut Sink) {
    inside(c, s, &["Widget"], &["Form"]);
}

fn one_widget(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    let mut widgets: HashMap<ElemId, usize> = HashMap::new();
    for a in of_subtype(c, &["Widget"]) {
        if let Some(p) = c.annotation_parent(a) {
            *widgets.entry(p).or_default() += 1;
        }
    }
    for (id, _) in of_type(tree, "Form") {
        let n = widgets.get(&id).copied().unwrap_or(0);
        s.check(n <= 1, || {
            finding(tree, id, format!("Form has {n} widgets"))
        });
    }
}

fn no_xfa(c: &Context<'_>, s: &mut Sink) {
    if c.catalog.has_acroform {
        s.check(!c.catalog.has_xfa, || {
            Finding::new("the interactive form has XFA").object(c.catalog.obj)
        });
    }
}

fn widget_label(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for a in of_subtype(c, &["Widget"]) {
        if real_parent(c, a).is_none() {
            continue;
        }
        let labelled = c
            .annotation_parent(a)
            .is_some_and(|id| any_inside(tree, tree.elem(id), &|e| ty(e) == "Lbl"));
        s.check(labelled || a.contents.is_some(), || {
            about(a, "neither a label (Lbl) in its Form nor Contents")
        });
    }
}

fn widget_actions(c: &Context<'_>, s: &mut Sink) {
    for a in of_subtype(c, &["Widget"]) {
        if real_parent(c, a).is_some() && dict(c, a).is_some_and(|d| d.contains_key(b"AA")) {
            s.check(a.contents.is_some(), || {
                about(a, "additional actions (AA) without Contents")
            });
        }
    }
}

fn rich_value(c: &Context<'_>, s: &mut Sink) {
    for f in &c.fields {
        let Some(d) = f.obj.and_then(|o| c.doc.dict(o)) else {
            continue;
        };
        if !d.contains_key(b"RV") {
            continue;
        }
        let value = match d.get::<Object<'_>>(b"V") {
            Some(Object::String(v)) => Some(decode_text_string(v.as_bytes())),
            Some(Object::Stream(v)) => stream_text(&v),
            _ => None,
        };
        // Rich text that cannot be read is not compared.
        let same = match (&value, rich_text(&d, b"RV")) {
            (None, _) => false,
            (Some(v), Some(r)) => same_text(v, &r),
            (Some(_), None) => true,
        };
        s.check(same, || {
            Finding::new(format!(
                "RV and V of the field \"{}\" have different text",
                f.name.as_deref().unwrap_or("unnamed")
            ))
            .object(f.obj)
        });
    }
}

fn embedded_desc(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = catalog(c)
        .and_then(|d| d.get::<Dict<'_>>(b"Names"))
        .and_then(|n| n.get::<Dict<'_>>(b"EmbeddedFiles"))
    else {
        return;
    };
    name_tree(&tree, &mut |key, o| {
        if let Object::Dict(d) = o {
            s.check(d.contains_key(b"Desc"), || {
                Finding::new(format!(
                    "the embedded file \"{}\" has no Desc",
                    decode_text_string(key)
                ))
                .object(d.obj_id().map(ObjRef::from))
            });
        }
    });
}

// ── Nesting (ISO/TS 32005) ──────────────────────────────────────

/// The name of a type in the tables of [`nesting`].
fn table_name(t: &str) -> &str {
    if is_numbered_heading(t) { "Hn" } else { t }
}

fn listed(table: &[(&str, &'static str)], parent: &str) -> Vec<&'static str> {
    table
        .iter()
        .find(|(p, _)| *p == parent)
        .map(|(_, kids)| kids.split_whitespace().collect())
        .unwrap_or_default()
}

fn forbidden_kids(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in each(tree) {
        let parent = table_name(ty(e));
        let mut forbidden = listed(nesting::FORBIDDEN, parent);
        // An element with content of its own is not used as a grouping element.
        if own_content(c, e) > 0 {
            forbidden.extend(listed(nesting::FORBIDDEN_INLINE, parent));
        }
        if forbidden.is_empty() {
            continue;
        }
        let mut bad: Vec<String> = kid_types(tree, e)
            .into_iter()
            .filter(|k| forbidden.contains(&table_name(k)))
            .collect();
        bad.sort();
        bad.dedup();
        s.check(bad.is_empty(), || {
            finding(tree, id, format!("{} contains {}", ty(e), bad.join(", ")))
        });
    }
}

fn at_most_one(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in each(tree) {
        let limited = listed(nesting::AT_MOST_ONE, table_name(ty(e)));
        if limited.is_empty() {
            continue;
        }
        let kids = kid_types(tree, e);
        let repeated: Vec<&str> = limited
            .into_iter()
            .filter(|l| kids.iter().filter(|k| k == l).count() > 1)
            .collect();
        s.check(repeated.is_empty(), || {
            finding(
                tree,
                id,
                format!("{} has more than one {}", ty(e), repeated.join(", ")),
            )
        });
    }
}

fn no_content(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (id, e) in each(tree) {
        if !nesting::NO_CONTENT.split_whitespace().any(|t| t == ty(e)) {
            continue;
        }
        let n = own_content(c, e);
        s.check(n == 0, || {
            finding(
                tree,
                id,
                format!("{} contains {n} marked-content sequences directly", ty(e)),
            )
        });
    }
}
