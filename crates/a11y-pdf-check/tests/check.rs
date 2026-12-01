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
    // Untagged text, no metadata stream, Helvetica not embedded.
    for fail in ["ua1-7.1-3", "ua1-7.1-8", "ua1-7.21.4.1-1"] {
        assert_eq!(outcome(&report, fail), Outcome::Fail, "{fail}");
    }
    // No XMP and no Figure: nothing to check.
    assert_eq!(outcome(&report, "ua1-5-1"), Outcome::NotApplicable);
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
}
