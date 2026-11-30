//! Integration tests for marked content and text extraction.

use a11y_pdf_model::{ContentStream, Document, ObjRef, PageContent};
use a11y_pdf_testkit::{PdfBuilder, XrefStyle, tagged_document};

/// One page with Helvetica as /F1, the given page content, and optional extra resources
/// and objects (objects 5+).
fn page_with(
    content: &[u8],
    extra_resources: &str,
    extra: &[(&str, Option<&[u8]>)],
) -> PageContent {
    let mut b = PdfBuilder::new();
    b.add("<< /Type /Catalog /Pages 2 0 R >>");
    b.add("<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    b.add(format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Contents 4 0 R /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> {extra_resources} >> >>"
    ));
    b.add_stream("", content);
    for (dict, data) in extra {
        match data {
            Some(d) => b.add_stream(dict, d),
            None => b.add(dict),
        };
    }
    b.trailer("/Root 1 0 R");
    let doc = Document::load(b.build(XrefStyle::Table)).unwrap();
    let mut pages = doc.page_contents();
    assert_eq!(pages.len(), 1);
    pages.remove(0)
}

#[test]
fn classifies_tagged_artifact_and_untagged_content() {
    let doc = Document::load(tagged_document(XrefStyle::Table)).unwrap();
    let pages = doc.page_contents();
    let page = &pages[0];
    assert!(page.diagnostics.is_empty(), "{:?}", page.diagnostics);

    let title = page.mcid(ContentStream::Page, 0).unwrap();
    assert_eq!(
        (title.tag.as_str(), title.stats.text.as_str()),
        ("H1", "Title")
    );
    let para = page.mcid(ContentStream::Page, 1).unwrap();
    assert_eq!(para.stats.text, "Tagged paragraph");
    let form = page
        .mcid(ContentStream::Form(ObjRef::new(10, 0)), 2)
        .unwrap();
    assert_eq!(
        (form.tag.as_str(), form.stats.text.as_str()),
        ("P", "Inside form")
    );
    assert_eq!(page.marked.len(), 3);

    assert_eq!(page.artifacts.text, "Footer artifact");
    assert_eq!(page.untagged.text, "Untagged text");
    assert_eq!(page.untagged.paths, 1);
    assert_eq!(page.untagged.unmapped_glyphs, 0);
    assert_eq!(
        (page.mcid_inside_artifact, page.artifact_inside_mcid),
        (0, 0)
    );
    assert!(page.duplicate_mcids.is_empty());
}

#[test]
fn same_mcid_in_page_and_form_are_distinct() {
    let page = page_with(
        b"BT /F1 12 Tf 10 10 Td /P <</MCID 0>> BDC (page) Tj EMC ET /Fm Do",
        "/XObject << /Fm 5 0 R >>",
        &[(
            "/Type /XObject /Subtype /Form /BBox [0 0 100 100] /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>",
            Some(b"BT /F1 12 Tf 10 50 Td /P <</MCID 0>> BDC (form) Tj EMC ET"),
        )],
    );
    assert!(page.diagnostics.is_empty(), "{:?}", page.diagnostics);
    assert!(page.duplicate_mcids.is_empty());
    assert_eq!(
        page.mcid(ContentStream::Page, 0).unwrap().stats.text,
        "page"
    );
    let form = ContentStream::Form(ObjRef::new(5, 0));
    assert_eq!(page.mcid(form, 0).unwrap().stats.text, "form");
}

#[test]
fn named_properties_resolve_mcids() {
    let page = page_with(
        b"BT /F1 12 Tf 10 10 Td /P /MC0 BDC (named) Tj EMC ET",
        "/Properties << /MC0 << /MCID 5 >> >>",
        &[],
    );
    assert!(page.diagnostics.is_empty(), "{:?}", page.diagnostics);
    assert_eq!(
        page.mcid(ContentStream::Page, 5).unwrap().stats.text,
        "named"
    );
}

#[test]
fn reports_nesting_and_duplicates() {
    let page = page_with(
        b"BT /F1 12 Tf 10 10 Td\n\
/Artifact BMC /P <</MCID 0>> BDC (a) Tj EMC EMC\n\
/P <</MCID 1>> BDC /Artifact BMC (b) Tj EMC EMC\n\
/Span <</MCID 1>> BDC (c) Tj EMC\n\
ET",
        "",
        &[],
    );
    assert_eq!(page.mcid_inside_artifact, 1);
    assert_eq!(page.artifact_inside_mcid, 1);
    assert_eq!(page.duplicate_mcids, vec![(ContentStream::Page, 1)]);
    // Content inside an artifact counts as artifact, even within an MCID.
    assert_eq!(page.artifacts.text, "ab");
    assert_eq!(page.mcid(ContentStream::Page, 1).unwrap().stats.text, "c");
    assert_eq!(page.mcid(ContentStream::Page, 0).unwrap().stats.text, "");
}

#[test]
fn images_and_paths_are_counted() {
    let page = page_with(
        b"/Figure <</MCID 0>> BDC q 10 0 0 10 0 0 cm /Im Do Q 0 0 m 5 5 l S EMC 1 1 m 2 2 l f",
        "/XObject << /Im 5 0 R >>",
        &[(
            "/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8",
            Some(b"\x80"),
        )],
    );
    let fig = page.mcid(ContentStream::Page, 0).unwrap();
    assert_eq!((fig.stats.images, fig.stats.paths), (1, 1));
    assert_eq!(page.untagged.paths, 1);
}
