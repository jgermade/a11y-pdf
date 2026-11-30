//! Integration tests for document loading, catalog, pages and the structure tree.

use a11y_pdf_model::{
    DiagnosticCode, Document, LoadErrorKind, ObjRef, ParentTreeValue, RoleResolution, StructKid,
};
use a11y_pdf_testkit::{PdfBuilder, XrefStyle, corrupt, tagged_document};

fn r(num: u32) -> ObjRef {
    ObjRef::new(num, 0)
}

#[test]
fn reads_catalog_and_pages() {
    for style in [XrefStyle::Table, XrefStyle::Stream] {
        let doc = Document::load(tagged_document(style)).unwrap();
        assert!(
            doc.syntax().diagnostics.is_empty(),
            "{style:?}: {:?}",
            doc.syntax().diagnostics
        );
        let cat = doc.catalog();
        assert_eq!(cat.obj, Some(r(1)));
        assert_eq!(cat.lang.as_deref(), Some("en-US"));
        assert_eq!(cat.marked, Some(true));
        assert_eq!(cat.suspects, None);
        assert_eq!(cat.display_doc_title, Some(true));
        assert!(cat.has_struct_tree);
        assert!(!cat.has_outlines && !cat.has_acroform && !cat.has_xfa);
        assert_eq!(cat.xmp, None);
        assert!(doc.encryption().is_none());

        let pages = doc.pages();
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].obj, Some(r(3)));
        assert_eq!(pages[0].struct_parents, Some(0));
        assert_eq!(pages[0].tabs.as_deref(), Some("S"));
        assert_eq!(pages[0].annotation_count, 0);
    }
}

#[test]
fn reads_structure_tree() {
    let doc = Document::load(tagged_document(XrefStyle::Table)).unwrap();
    let tree = doc.structure().expect("structure tree");
    assert!(tree.diagnostics.is_empty(), "{:?}", tree.diagnostics);
    assert_eq!(tree.root, Some(r(5)));
    let types: Vec<_> = tree.elements.iter().map(|e| e.raw_type.as_str()).collect();
    assert_eq!(types, ["Document", "H1", "P", "P"]);
    assert_eq!(
        tree.top_level,
        vec![StructKid::Elem(a11y_pdf_model::ElemId(0))]
    );

    let h1 = tree.elem(tree.by_obj(r(7)).unwrap());
    assert_eq!(h1.title.as_deref(), Some("Title"));
    assert_eq!(h1.standard_type.as_deref(), Some("H1"));
    assert_eq!(
        h1.kids,
        vec![StructKid::Mcid {
            mcid: 0,
            page: Some(r(3)),
            stream: None
        }]
    );

    let p = tree.elem(tree.by_obj(r(8)).unwrap());
    assert_eq!(p.lang.as_deref(), Some("en"));

    let form_p_id = tree.by_obj(r(12)).unwrap();
    let form_p = tree.elem(form_p_id);
    assert_eq!(form_p.alt.as_deref(), Some("Form text"));
    assert_eq!(
        form_p.kids,
        vec![StructKid::Mcid {
            mcid: 2,
            page: Some(r(3)),
            stream: Some(r(10))
        }]
    );
    assert_eq!(tree.path(form_p_id), "Document/P");

    assert_eq!(tree.role_map.get("Heading").map(String::as_str), Some("H1"));
    assert_eq!(
        tree.resolve_role("Heading"),
        RoleResolution::Standard("H1".into())
    );
    assert_eq!(
        tree.resolve_role("Custom"),
        RoleResolution::NonStandard("Custom".into())
    );

    assert_eq!(tree.parent_tree_next_key, Some(2));
    assert_eq!(
        tree.parent_tree.get(&0),
        Some(&ParentTreeValue::Elems(vec![Some(r(7)), Some(r(8))]))
    );
    assert_eq!(
        tree.parent_tree.get(&1),
        Some(&ParentTreeValue::Elems(vec![Some(r(12))]))
    );
}

/// Catalog, pages, one page, and a structure tree given as raw object bodies (objects 4+).
fn with_tree(root: &str, extra: &[&str]) -> Vec<u8> {
    let mut b = PdfBuilder::new();
    b.add("<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 4 0 R >>");
    b.add("<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    b.add("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>");
    b.add(root);
    for body in extra {
        b.add(body);
    }
    b.trailer("/Root 1 0 R");
    b.build(XrefStyle::Table)
}

#[test]
fn detects_cycles_and_reused_elements() {
    // 5 is a child of itself through 6.
    let pdf = with_tree(
        "<< /Type /StructTreeRoot /K 5 0 R /RoleMap << /A /B /B /A >> >>",
        &["<< /S /Sect /K [6 0 R] >>", "<< /S /Div /K [5 0 R] >>"],
    );
    let tree = Document::load(pdf).unwrap().structure().unwrap();
    assert_eq!(tree.elements.len(), 2);
    assert_eq!(
        tree.diagnostics
            .iter()
            .filter(|d| d.code == DiagnosticCode::StructCycle)
            .count(),
        1
    );
    assert_eq!(tree.resolve_role("A"), RoleResolution::Cycle);
}

#[test]
fn reports_malformed_kids_and_parent_tree() {
    let pdf = with_tree(
        "<< /Type /StructTreeRoot /K [5 0 R (oops) << /Type /MCR >>] /ParentTree << /Foo 1 >> >>",
        &["<< /K 0 >>"],
    );
    let tree = Document::load(pdf).unwrap().structure().unwrap();
    let codes: Vec<_> = tree.diagnostics.iter().map(|d| d.code).collect();
    assert!(
        codes.contains(&DiagnosticCode::ParentTreeInvalid),
        "{codes:?}"
    );
    assert_eq!(
        codes
            .iter()
            .filter(|c| **c == DiagnosticCode::StructInvalid)
            .count(),
        3,
        "{codes:?}"
    );
}

#[test]
fn damaged_files_load_with_diagnostics() {
    let ok = tagged_document(XrefStyle::Table);
    let shifted = Document::load(corrupt::shift_xref_offsets(&ok, 7)).unwrap();
    assert!(
        shifted
            .syntax()
            .diagnostics
            .iter()
            .all(|d| d.code == DiagnosticCode::XrefOffset)
    );
    assert_eq!(shifted.catalog().lang.as_deref(), Some("en-US"));
    assert!(shifted.structure().is_some());

    let truncated = Document::load(corrupt::truncate_before_xref(&ok)).unwrap();
    let codes: Vec<_> = truncated
        .syntax()
        .diagnostics
        .iter()
        .map(|d| d.code)
        .collect();
    assert_eq!(
        codes,
        [DiagnosticCode::EofMissing, DiagnosticCode::StartxrefMissing]
    );
    assert_eq!(truncated.structure().unwrap().elements.len(), 4);
}

#[test]
fn non_pdf_input_is_rejected_with_reasons() {
    let err = Document::load(b"this is not a PDF".to_vec()).unwrap_err();
    assert_eq!(err.kind, LoadErrorKind::Invalid);
    let codes: Vec<_> = err.syntax.diagnostics.iter().map(|d| d.code).collect();
    assert!(codes.contains(&DiagnosticCode::HeaderMissing), "{codes:?}");
}

/// Reads every PDF under `$A11Y_PDF_CORPUS` (for example the veraPDF corpus). Skipped when
/// the variable is not set.
#[test]
fn corpus_smoke() {
    let Ok(dir) = std::env::var("A11Y_PDF_CORPUS") else {
        eprintln!("A11Y_PDF_CORPUS not set; skipping");
        return;
    };
    let mut files = Vec::new();
    let mut stack = vec![std::path::PathBuf::from(dir)];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(d).unwrap().flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|e| e == "pdf") {
                files.push(p);
            }
        }
    }
    let (mut loaded, mut with_tree, mut syntax_diags, mut struct_diags) = (0, 0, 0, 0);
    let (mut pages, mut unresolved, mut untagged_pages, mut unmapped_pages) = (0, 0, 0, 0);
    for f in &files {
        let Ok(doc) = Document::load(std::fs::read(f).unwrap()) else {
            continue;
        };
        loaded += 1;
        syntax_diags += doc.syntax().diagnostics.len();
        let _ = (
            doc.catalog(),
            doc.pages(),
            doc.encryption(),
            doc.info_title(),
        );
        if let Some(tree) = doc.structure() {
            with_tree += 1;
            struct_diags += tree.diagnostics.len();
        }
        for page in doc.page_contents() {
            pages += 1;
            unresolved += page.diagnostics.len();
            untagged_pages += usize::from(!page.untagged.is_empty());
            unmapped_pages += usize::from(
                page.marked.iter().any(|m| m.stats.unmapped_glyphs > 0)
                    || page.untagged.unmapped_glyphs > 0,
            );
        }
    }
    eprintln!(
        "corpus: {} files, {loaded} loaded, {with_tree} with structure tree, {syntax_diags} syntax and {struct_diags} structure diagnostics",
        files.len()
    );
    eprintln!(
        "content: {pages} pages, {unresolved} content diagnostics, {untagged_pages} pages with untagged content, {unmapped_pages} pages with unmapped glyphs"
    );
    assert!(loaded > 0);
}
