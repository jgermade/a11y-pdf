//! Integration tests for the rule engine and reports.

use a11y_pdf_check::{Outcome, Report, catalogue, check};
use a11y_pdf_model::Document;
use a11y_pdf_testkit::{PdfBuilder, XrefStyle, tagged_document};

fn outcome(report: &Report, rule: &str) -> Outcome {
    report
        .result(rule)
        .unwrap_or_else(|| panic!("no rule {rule}"))
        .outcome
}

#[test]
fn catalogue_ids_are_unique_and_ordered() {
    let ids: Vec<_> = catalogue().iter().map(|r| r.id).collect();
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), ids.len());
    assert!(ids.len() >= 60, "{}", ids.len());
    assert_eq!(ids.first(), Some(&"ua1-5-1"));
}

#[test]
fn tagged_fixture_results() {
    let doc = Document::load(tagged_document(XrefStyle::Table)).unwrap();
    let report = check(&doc);
    for pass in [
        "ua1-6.1-1",
        "ua1-6.2-1",
        "ua1-7.1-4",
        "ua1-7.1-10",
        "ua1-7.1-11",
        "ua1-7.1-12",
        "ua1-7.2-29",
    ] {
        assert_eq!(outcome(&report, pass), Outcome::Pass, "{pass}");
    }
    // Untagged text, no metadata stream, Helvetica not embedded. Without metadata the file
    // has neither the PDF/UA identifier (5-1) nor a dc:title (7.1-9).
    for fail in [
        "ua1-5-1",
        "ua1-7.1-3",
        "ua1-7.1-8",
        "ua1-7.1-9",
        "ua1-7.21.4.1-1",
    ] {
        assert_eq!(outcome(&report, fail), Outcome::Fail, "{fail}");
    }
    // No pdfuaid:part to inspect and no Figure: nothing to check.
    assert_eq!(outcome(&report, "ua1-5-2"), Outcome::NotApplicable);
    assert_eq!(outcome(&report, "ua1-7.3-1"), Outcome::NotApplicable);
    let untagged = report.result("ua1-7.1-3").unwrap();
    assert_eq!(untagged.findings[0].page, Some(0));
    assert!(
        untagged.findings[0].message.contains("Untagged text"),
        "{}",
        untagged.findings[0].message
    );
    assert!(!report.passed());
    let json: serde_json::Value = serde_json::from_str(&report.to_json()).unwrap();
    assert_eq!(json["standard"], "PDF/UA-1");
    assert!(report.to_text().contains("FAIL ua1-7.1-3"));
}

/// A tagged one-page document with the given XMP packet and structure elements (objects 6+).
fn document(xmp: &str, kids: &str, elements: &[&str]) -> Report {
    let mut b = PdfBuilder::new();
    b.add("<< /Type /Catalog /Pages 2 0 R /Metadata 4 0 R /StructTreeRoot 5 0 R /MarkInfo << /Marked true >> /Lang (en) /ViewerPreferences << /DisplayDocTitle true >> >>");
    b.add("<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    b.add("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>");
    b.add_stream("/Type /Metadata /Subtype /XML", xmp.as_bytes());
    b.add(format!("<< /Type /StructTreeRoot /K [{kids}] >>"));
    for e in elements {
        b.add(e);
    }
    b.trailer("/Root 1 0 R");
    check(&Document::load(b.build(XrefStyle::Table)).unwrap())
}

const XMP: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:pdfuaid="http://www.aiim.org/pdfua/ns/id/" xmlns:dc="http://purl.org/dc/elements/1.1/">
<pdfuaid:part>PART</pdfuaid:part><dc:title><rdf:Alt><rdf:li xml:lang="x-default">Title</rdf:li></rdf:Alt></dc:title>
</rdf:Description></rdf:RDF></x:xmpmeta>"#;

#[test]
fn identification_and_metadata() {
    let ok = document(&XMP.replace("PART", "1"), "", &[]);
    for rule in [
        "ua1-5-1",
        "ua1-5-2",
        "ua1-5-3",
        "ua1-7.1-8",
        "ua1-7.1-9",
        "ua1-7.2-33",
    ] {
        assert_eq!(outcome(&ok, rule), Outcome::Pass, "{rule}");
    }
    let wrong = document(
        &XMP.replace("PART", "2")
            .replace("xmlns:pdfuaid=", "xmlns:ua=")
            .replace("pdfuaid:part", "ua:part"),
        "",
        &[],
    );
    assert_eq!(outcome(&wrong, "ua1-5-2"), Outcome::Fail);
    assert_eq!(outcome(&wrong, "ua1-5-3"), Outcome::Fail);
}

#[test]
fn structure_rules() {
    let report = document(
        &XMP.replace("PART", "1"),
        "6 0 R",
        &[
            "<< /Type /StructElem /S /Table /P 5 0 R /K [7 0 R 8 0 R] >>",
            "<< /Type /StructElem /S /TD /P 6 0 R >>",
            "<< /Type /StructElem /S /Figure >>",
        ],
    );
    assert_eq!(outcome(&report, "ua1-7.2-3"), Outcome::Fail);
    assert_eq!(outcome(&report, "ua1-7.2-9"), Outcome::Fail);
    assert_eq!(outcome(&report, "ua1-7.3-1"), Outcome::Fail);
    assert_eq!(outcome(&report, "ua1-7.1-12"), Outcome::Fail);
    let table_kids = report.result("ua1-7.2-3").unwrap();
    assert_eq!(table_kids.findings[0].struct_path.as_deref(), Some("Table"));
    assert_eq!(outcome(&report, "ua1-7.2-101"), Outcome::Pass);
}

#[test]
fn nesting_rules_look_through_nonstruct() {
    // L > LI > NonStruct > LBody and Table > NonStruct > TR > TD are valid nesting; an LI
    // with only a NonStruct (Chrome wraps item text in one) holds no invalid kid either.
    let report = document(
        &XMP.replace("PART", "1"),
        "6 0 R 11 0 R",
        &[
            "<< /Type /StructElem /S /L /P 5 0 R /K [7 0 R 10 0 R] >>",
            "<< /Type /StructElem /S /LI /P 6 0 R /K [8 0 R] >>",
            "<< /Type /StructElem /S /NonStruct /P 7 0 R /K [9 0 R] >>",
            "<< /Type /StructElem /S /LBody /P 8 0 R >>",
            "<< /Type /StructElem /S /LI /P 6 0 R /K [15 0 R] >>",
            "<< /Type /StructElem /S /Table /P 5 0 R /K [12 0 R] >>",
            "<< /Type /StructElem /S /NonStruct /P 11 0 R /K [13 0 R] >>",
            "<< /Type /StructElem /S /TR /P 12 0 R /K [14 0 R] >>",
            "<< /Type /StructElem /S /TD /P 13 0 R >>",
            "<< /Type /StructElem /S /NonStruct /P 10 0 R >>",
        ],
    );
    for rule in ["ua1-7.2-3", "ua1-7.2-4", "ua1-7.2-18", "ua1-7.2-20"] {
        assert_eq!(outcome(&report, rule), Outcome::Pass, "{rule}");
    }
}

#[test]
fn grouping_elements_hold_no_content() {
    // Chrome tags table borders as marked content directly in Table; a P may hold it.
    let report = document(
        &XMP.replace("PART", "1"),
        "6 0 R 9 0 R",
        &[
            "<< /Type /StructElem /S /Table /P 5 0 R /Pg 3 0 R /K [0 7 0 R] >>",
            "<< /Type /StructElem /S /TR /P 6 0 R /K [8 0 R] >>",
            "<< /Type /StructElem /S /TD /P 7 0 R /Pg 3 0 R /K [1] >>",
            "<< /Type /StructElem /S /P /P 5 0 R /Pg 3 0 R /K [2] >>",
        ],
    );
    let r = report.result("ua1-7.2-101").unwrap();
    assert_eq!(r.outcome, Outcome::Fail);
    assert_eq!(r.findings.len(), 1);
    assert!(
        r.findings[0]
            .message
            .starts_with("Table contains 1 marked-content sequences directly"),
        "{}",
        r.findings[0].message
    );
}

#[test]
fn single_page_figures_have_a_bbox() {
    // Checked: 6 (no BBox), 7 (BBox). Left out: 8 (ActualText), 9 (no content).
    let report = document(
        &XMP.replace("PART", "1"),
        "6 0 R 7 0 R 8 0 R 9 0 R",
        &[
            "<< /Type /StructElem /S /Figure /P 5 0 R /Pg 3 0 R /Alt (a) /K [0] >>",
            "<< /Type /StructElem /S /Figure /P 5 0 R /Pg 3 0 R /Alt (b) /K [1] /A << /O /Layout /BBox [0 0 10 10] >> >>",
            "<< /Type /StructElem /S /Figure /P 5 0 R /Pg 3 0 R /ActualText (c) /K [2] >>",
            "<< /Type /StructElem /S /Figure /P 5 0 R /Alt (d) >>",
        ],
    );
    let r = report.result("ua1-7.3-101").unwrap();
    assert_eq!(r.outcome, Outcome::Fail);
    assert_eq!(r.checked, 2);
    assert_eq!(r.findings.len(), 1);
    assert!(
        r.findings[0]
            .message
            .starts_with("Figure on a single page has no BBox"),
        "{}",
        r.findings[0].message
    );
}

#[test]
fn figure_alt_must_not_be_blank() {
    let report = document(
        &XMP.replace("PART", "1"),
        "6 0 R 7 0 R",
        &[
            "<< /Type /StructElem /S /Figure /P 5 0 R /Alt ( ) >>",
            "<< /Type /StructElem /S /Figure /P 5 0 R /Alt (A chart) >>",
        ],
    );
    let r = report.result("ua1-7.3-1").unwrap();
    assert_eq!(r.checked, 2);
    assert_eq!(r.findings.len(), 1);
    assert!(
        r.findings[0].message.contains("blank Alt"),
        "{}",
        r.findings[0].message
    );
}

#[test]
fn content_under_an_unreferenced_mcid_is_untagged() {
    let content = b"/P <</MCID 0>> BDC 0 0 10 10 re f EMC /P <</MCID 1>> BDC 20 20 10 10 re f EMC";
    let referenced = |kids: &str| {
        document_with(
            "",
            content,
            "7 0 R",
            &[&format!(
                "<< /Type /StructElem /S /P /P 5 0 R /Pg 3 0 R /K [{kids}] >>"
            )],
            &[],
        )
    };
    assert_eq!(outcome(&referenced("0 1"), "ua1-7.1-3"), Outcome::Pass);
    let report = referenced("0");
    let r = report.result("ua1-7.1-3").unwrap();
    assert_eq!(r.outcome, Outcome::Fail);
    assert!(
        r.findings[0].message.contains(
            "1 marked-content sequences have an MCID that no structure element references"
        ),
        "{}",
        r.findings[0].message
    );
}

/// One page with `content`, a structure tree whose root has kid 7, the parent tree `nums`
/// for the page, and the structure elements `elements` (objects 7+).
fn document_with_parent_tree(content: &[u8], nums: &str, elements: &[&str]) -> Report {
    let mut b = PdfBuilder::new();
    b.add("<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 5 0 R /MarkInfo << /Marked true >> /Lang (en) >>");
    b.add("<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    b.add(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Contents 4 0 R /StructParents 0 >>",
    );
    b.add_stream("", content);
    b.add("<< /Type /StructTreeRoot /K [7 0 R] /ParentTree 6 0 R >>");
    b.add(format!("<< /Nums [0 [{nums}]] >>"));
    for e in elements {
        b.add(e);
    }
    b.trailer("/Root 1 0 R");
    check(&Document::load(b.build(XrefStyle::Table)).unwrap())
}

#[test]
fn an_mcid_claimed_through_the_parent_tree_is_tagged() {
    // Element 8 is not a kid of the tree, but the parent tree gives it for MCID 1.
    let report = document_with_parent_tree(
        b"/P <</MCID 0>> BDC 0 0 10 10 re f EMC /P <</MCID 1>> BDC 20 20 10 10 re f EMC",
        "7 0 R 8 0 R",
        &[
            "<< /Type /StructElem /S /P /P 5 0 R /Pg 3 0 R /K [0] >>",
            "<< /Type /StructElem /S /P /P 7 0 R /Pg 3 0 R /K [1] >>",
        ],
    );
    assert_eq!(outcome(&report, "ua1-7.1-3"), Outcome::Pass);
}

#[test]
fn an_artifact_claimed_by_a_real_element_is_both() {
    // MCID 0 is an Artifact sequence claimed by a Formula: it counts as nested both ways.
    // MCID 1 is an Artifact sequence claimed by a PDF 2.0 Artifact element: a plain artifact.
    let content =
        b"/Artifact <</MCID 0>> BDC 0 0 10 10 re f EMC /Artifact <</MCID 1>> BDC 20 20 10 10 re f EMC";
    let report = document_with_parent_tree(
        content,
        "7 0 R 8 0 R",
        &[
            "<< /Type /StructElem /S /Formula /P 5 0 R /Pg 3 0 R /Alt (x) /K [0 8 0 R] >>",
            "<< /Type /StructElem /S /Artifact /P 7 0 R /Pg 3 0 R /K [1] >>",
        ],
    );
    for (rule, text) in [
        ("ua1-7.1-1", "1 artifact sequences"),
        ("ua1-7.1-2", "1 tagged sequences"),
    ] {
        let r = report.result(rule).unwrap();
        assert_eq!(r.findings.len(), 1, "{rule}");
        assert!(
            r.findings[0].message.starts_with(text),
            "{}",
            r.findings[0].message
        );
    }
}

/// A one-page document; `page_extra` goes into the page dictionary, `elements` are the
/// structure elements (objects 7+), `extra` further objects after them.
fn document_with(
    page_extra: &str,
    content: &[u8],
    kids: &str,
    elements: &[&str],
    extra: &[&str],
) -> Report {
    let mut b = PdfBuilder::new();
    b.add("<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 5 0 R /MarkInfo << /Marked true >> /Lang (en) >>");
    b.add("<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    b.add(format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Contents 4 0 R /StructParents 0 {page_extra} >>"
    ));
    b.add_stream("", content);
    b.add(format!(
        "<< /Type /StructTreeRoot /K [{kids}] /ParentTree 6 0 R >>"
    ));
    b.add("<< /Nums [] >>");
    for e in elements.iter().chain(extra) {
        b.add(e);
    }
    b.trailer("/Root 1 0 R");
    check(&Document::load(b.build(XrefStyle::Table)).unwrap())
}

#[test]
fn heading_rules() {
    let skipped = document_with(
        "",
        b"",
        "7 0 R 8 0 R",
        &[
            "<< /Type /StructElem /S /H1 /P 5 0 R >>",
            "<< /Type /StructElem /S /H3 /P 5 0 R >>",
        ],
        &[],
    );
    assert_eq!(outcome(&skipped, "ua1-7.4.2-1"), Outcome::Fail);
    assert_eq!(outcome(&skipped, "ua1-7.4.4-2"), Outcome::NotApplicable);
    let mixed = document_with(
        "",
        b"",
        "7 0 R 8 0 R",
        &[
            "<< /Type /StructElem /S /H /P 5 0 R >>",
            "<< /Type /StructElem /S /H1 /P 5 0 R >>",
        ],
        &[],
    );
    assert_eq!(outcome(&mixed, "ua1-7.4.2-1"), Outcome::Pass);
    assert_eq!(outcome(&mixed, "ua1-7.4.4-2"), Outcome::Fail);
    assert_eq!(outcome(&mixed, "ua1-7.4.4-3"), Outcome::Fail);
}

#[test]
fn annotation_rules() {
    // Object 9: a link outside the structure, without Contents. Object 10: a text
    // annotation inside an Annot element (object 8) with Contents.
    let report = document_with(
        "/Annots [9 0 R 10 0 R] /Tabs /S",
        b"",
        "7 0 R",
        &[
            "<< /Type /StructElem /S /Document /P 5 0 R /K [8 0 R] >>",
            "<< /Type /StructElem /S /Annot /P 7 0 R /K << /Type /OBJR /Obj 10 0 R >> >>",
        ],
        &[
            "<< /Type /Annot /Subtype /Link /Rect [10 10 50 20] >>",
            "<< /Type /Annot /Subtype /Text /Rect [60 60 80 80] /Contents (A note) >>",
        ],
    );
    assert_eq!(outcome(&report, "ua1-7.18.5-1"), Outcome::Fail);
    assert_eq!(outcome(&report, "ua1-7.18.5-2"), Outcome::Fail);
    assert_eq!(outcome(&report, "ua1-7.18.1-1"), Outcome::Pass);
    assert_eq!(outcome(&report, "ua1-7.18.1-2"), Outcome::Fail); // the link has no Contents
    assert_eq!(outcome(&report, "ua1-7.18.3-1"), Outcome::Pass);
    assert_eq!(outcome(&report, "ua1-7.2-24"), Outcome::Pass); // catalog Lang
    let link = report.result("ua1-7.18.5-1").unwrap();
    assert_eq!(link.findings[0].page, Some(0));
    assert!(
        link.findings[0].message.contains("Link annotation"),
        "{}",
        link.findings[0].message
    );
}

#[test]
fn differences_must_use_agl_names() {
    let font = |differences: &str| {
        format!(
            "/Resources << /Font << /F1 << /Type /Font /Subtype /TrueType /BaseFont /Arial /FontDescriptor << /Type /FontDescriptor /Flags 32 >> /Encoding << /BaseEncoding /WinAnsiEncoding /Differences [65 {differences}] >> >> >> >>"
        )
    };
    let content = b"BT /F1 12 Tf 10 10 Td (A) Tj ET";
    let bad = document_with(&font("/myglyph"), content, "", &[], &[]);
    assert_eq!(outcome(&bad, "ua1-7.21.6-2"), Outcome::Fail);
    let good = document_with(&font("/Aacute"), content, "", &[], &[]);
    assert_eq!(outcome(&good, "ua1-7.21.6-2"), Outcome::Pass);
}

fn table_report(rows: &[&[&str]]) -> Report {
    // Objects: 7 Table, then TRs and cells.
    let mut elements = vec![String::new()];
    let mut tr_refs = Vec::new();
    let mut next = 8;
    for cells in rows {
        let tr = next;
        next += 1;
        tr_refs.push(format!("{tr} 0 R"));
        let cell_refs: Vec<String> = (0..cells.len())
            .map(|i| format!("{} 0 R", next + i))
            .collect();
        elements.push(format!(
            "<< /Type /StructElem /S /TR /P 7 0 R /K [{}] >>",
            cell_refs.join(" ")
        ));
        for cell in *cells {
            elements.push(cell.replace("PARENT", &format!("{tr} 0 R")));
        }
        next += cells.len();
    }
    elements[0] = format!(
        "<< /Type /StructElem /S /Table /P 5 0 R /K [{}] >>",
        tr_refs.join(" ")
    );
    let refs: Vec<&str> = elements.iter().map(String::as_str).collect();
    document_with("", b"", "7 0 R", &refs, &[])
}

const TH_COL: &str = "<< /Type /StructElem /S /TH /P PARENT /A << /O /Table /Scope /Column >> >>";
/// A data cell with content (an MCID), so that header rules apply to it.
const TD: &str = "<< /Type /StructElem /S /TD /P PARENT /K 0 >>";

#[test]
fn table_rules() {
    let ok = table_report(&[&[TH_COL, TH_COL], &[TD, TD]]);
    for rule in [
        "ua1-7.2-15",
        "ua1-7.2-41",
        "ua1-7.2-42",
        "ua1-7.2-43",
        "ua1-7.5-1",
    ] {
        assert_eq!(outcome(&ok, rule), Outcome::Pass, "{rule}");
    }
    let overflow = table_report(&[
        &[
            "<< /Type /StructElem /S /TH /P PARENT /A << /O /Table /RowSpan 3 /Scope /Row >> >>",
            TH_COL,
        ],
        &[TD],
    ]);
    assert_eq!(outcome(&overflow, "ua1-7.2-41"), Outcome::Fail);
    let narrow = table_report(&[&[TH_COL, TH_COL], &[TD]]);
    assert_eq!(outcome(&narrow, "ua1-7.2-43"), Outcome::Fail);
    assert_eq!(outcome(&narrow, "ua1-7.2-42"), Outcome::Pass);
    let no_scope = table_report(&[&["<< /Type /StructElem /S /TH /P PARENT >>"], &[TD]]);
    assert_eq!(outcome(&no_scope, "ua1-7.5-1"), Outcome::Fail);
    let unknown = table_report(&[
        &["<< /Type /StructElem /S /TH /P PARENT /ID (h1) >>"],
        &["<< /Type /StructElem /S /TD /P PARENT /A << /O /Table /Headers [(nope)] >> /K 0 >>"],
    ]);
    assert_eq!(outcome(&unknown, "ua1-7.5-2"), Outcome::Fail);
    let by_id = table_report(&[
        &["<< /Type /StructElem /S /TH /P PARENT /ID (h1) >>"],
        &["<< /Type /StructElem /S /TD /P PARENT /A << /O /Table /Headers [(h1)] >> /K 0 >>"],
    ]);
    assert_eq!(outcome(&by_id, "ua1-7.5-1"), Outcome::Pass);
    assert_eq!(outcome(&by_id, "ua1-7.5-2"), Outcome::Pass);
    // An empty corner cell needs no header (veraPDF corpus 7.2-t15-pass-a, PAC agrees).
    let corner = table_report(&[
        &["<< /Type /StructElem /S /TD /P PARENT >>", TH_COL],
        &[
            "<< /Type /StructElem /S /TH /P PARENT /A << /O /Table /Scope /Row >> >>",
            TD,
        ],
    ]);
    assert_eq!(outcome(&corner, "ua1-7.5-1"), Outcome::Pass);
}

/// One page, one outline item, the given catalog `Lang` entry (or none).
fn outline_report(lang: &str) -> Report {
    let mut b = PdfBuilder::new();
    b.add(format!(
        "<< /Type /Catalog /Pages 2 0 R /Outlines 4 0 R {lang} >>"
    ));
    b.add("<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    b.add("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>");
    b.add("<< /Type /Outlines /First 5 0 R /Last 5 0 R /Count 1 >>");
    b.add("<< /Title (Chapter) /Parent 4 0 R /Dest [3 0 R /Fit] >>");
    b.trailer("/Root 1 0 R");
    check(&Document::load(b.build(XrefStyle::Table)).unwrap())
}

#[test]
fn outline_language_needs_a_non_empty_catalog_lang() {
    assert_eq!(
        outcome(&outline_report("/Lang (en)"), "ua1-7.2-2"),
        Outcome::Pass
    );
    assert_eq!(outcome(&outline_report(""), "ua1-7.2-2"), Outcome::Fail);
    // An empty Lang means "unknown language" (ISO 32000-1, 14.9.2.1).
    assert_eq!(
        outcome(&outline_report("/Lang ()"), "ua1-7.2-2"),
        Outcome::Fail
    );
}

#[test]
fn formula_and_object_rules() {
    let mut b = PdfBuilder::new();
    b.add("<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 5 0 R /OCProperties << /OCGs [] /D << /AS [] >> >> /Names << /EmbeddedFiles << /Names [(a.txt) 7 0 R] >> >> >>");
    b.add("<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    b.add("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << /XObject << /X 8 0 R >> >> >>");
    b.add_stream("", b"/X Do");
    b.add("<< /Type /StructTreeRoot /K [6 0 R] >>");
    b.add("<< /Type /StructElem /S /Formula /P 5 0 R >>");
    b.add("<< /Type /Filespec /F (a.txt) /EF << /F 9 0 R >> >>");
    b.add_stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 1 1] /Ref << /F (other.pdf) /Page 0 >>",
        b"",
    );
    b.add_stream("/Type /EmbeddedFile", b"hello");
    b.trailer("/Root 1 0 R");
    let report = check(&Document::load(b.build(XrefStyle::Table)).unwrap());
    for rule in [
        "ua1-7.7-1",
        "ua1-7.10-1",
        "ua1-7.10-2",
        "ua1-7.11-1",
        "ua1-7.20-1",
    ] {
        assert_eq!(outcome(&report, rule), Outcome::Fail, "{rule}");
    }
    assert_eq!(outcome(&report, "ua1-7.18.6.2-1"), Outcome::NotApplicable);
}

#[test]
fn catalogue_covers_the_verapdf_profile() {
    // Test numbers from 101 on are rules the veraPDF profile does not have.
    let verapdf = catalogue().iter().filter(|r| r.test < 101).count();
    assert_eq!(verapdf, 106);
    assert_eq!(catalogue().len(), 108);
}
