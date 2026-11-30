//! Integration tests for font facts and glyph-level font usage.

use a11y_pdf_model::{
    CidToGidMap, ContentAnalysis, ContentStream, Document, FontEncoding, FontKey, ObjRef,
};
use a11y_pdf_testkit::{PdfBuilder, XrefStyle};

const HELVETICA: &str =
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>";

/// One page whose resources are `resources`; objects 5+ are `extra` (dict, optional data).
fn analyze(content: &[u8], resources: &str, extra: &[(&str, Option<&[u8]>)]) -> ContentAnalysis {
    let mut b = PdfBuilder::new();
    b.add("<< /Type /Catalog /Pages 2 0 R >>");
    b.add("<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    b.add(format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Contents 4 0 R /Resources << {resources} >> >>"
    ));
    b.add_stream("", content);
    for (dict, data) in extra {
        match data {
            Some(d) => b.add_stream(dict, d),
            None => b.add(dict),
        };
    }
    b.trailer("/Root 1 0 R");
    Document::load(b.build(XrefStyle::Table))
        .unwrap()
        .analyze_content()
}

fn type0(ordering: &str) -> String {
    format!(
        "<< /Type /Font /Subtype /Type0 /BaseFont /KozMinPr6N-Regular /Encoding /Identity-H /DescendantFonts [<< /Type /Font /Subtype /CIDFontType0 /BaseFont /KozMinPr6N-Regular /CIDSystemInfo << /Registry (Adobe) /Ordering ({ordering}) /Supplement 6 >> >>] >>"
    )
}

#[test]
fn simple_font_facts_and_usage() {
    let a = analyze(
        b"BT /F1 12 Tf 10 10 Td (Hello) Tj ET",
        "/Font << /F1 5 0 R >>",
        &[(HELVETICA, None)],
    );
    assert!(
        a.pages[0].diagnostics.is_empty(),
        "{:?}",
        a.pages[0].diagnostics
    );
    assert_eq!(a.fonts.len(), 1);
    let f = &a.fonts[0];
    assert_eq!(f.key, FontKey::Obj(ObjRef::new(5, 0)));
    assert_eq!(f.resource_name, "F1");
    assert_eq!(f.subtype.as_deref(), Some("Type1"));
    assert_eq!(f.base_font.as_deref(), Some("Helvetica"));
    assert_eq!(f.encoding, FontEncoding::Named("WinAnsiEncoding".into()));
    assert_eq!(
        (
            f.to_unicode.is_some(),
            f.program().is_some(),
            f.is_composite()
        ),
        (false, false, false)
    );
    assert_eq!(f.usage.pages.iter().copied().collect::<Vec<_>>(), vec![0]);
    assert_eq!(
        (
            f.usage.codes,
            f.usage.glyphs,
            f.usage.unmapped_glyphs,
            f.usage.notdef_glyphs
        ),
        (5, 5, 0, 0)
    );
    assert_eq!(a.pages[0].untagged.text, "Hello");
}

#[test]
fn render_modes_are_tracked_and_fill_stroke_counted_once() {
    let a = analyze(
        b"BT /F1 12 Tf 10 10 Td 2 Tr (AB) Tj q 3 Tr (C) Tj Q (D) Tj 3 Tr (EF) Tj ET",
        "/Font << /F1 5 0 R >>",
        &[(HELVETICA, None)],
    );
    let page = &a.pages[0];
    assert!(page.diagnostics.is_empty(), "{:?}", page.diagnostics);
    assert_eq!(page.untagged.text, "ABCDEF");
    assert_eq!(page.untagged.glyphs, 6);
    let usage = &a.fonts[0].usage;
    assert_eq!(
        (usage.codes, usage.invisible_codes, usage.glyphs),
        (6, 3, 6)
    );
}

#[test]
fn fonts_are_attributed_per_operator_and_per_stream() {
    let a = analyze(
        b"BT /F1 12 Tf 10 10 Td (one) Tj /F2 12 Tf [(tw) -20 (o)] TJ ET /Fm Do",
        "/Font << /F1 5 0 R /F2 << /Type /Font /Subtype /Type1 /BaseFont /Courier >> >> /XObject << /Fm 6 0 R >>",
        &[
            (HELVETICA, None),
            (
                "/Type /XObject /Subtype /Form /BBox [0 0 100 100] /Resources << /Font << /G1 5 0 R >> >>",
                Some(b"BT /G1 10 Tf 0 0 Td (three) Tj ET"),
            ),
        ],
    );
    assert!(
        a.pages[0].diagnostics.is_empty(),
        "{:?}",
        a.pages[0].diagnostics
    );
    assert_eq!(a.fonts.len(), 2);
    let helvetica = a.font(&FontKey::Obj(ObjRef::new(5, 0))).unwrap();
    assert_eq!((helvetica.usage.codes, helvetica.usage.glyphs), (8, 8));
    let courier = a
        .font(&FontKey::Direct {
            page: 0,
            stream: ContentStream::Page,
            name: "F2".into(),
        })
        .unwrap();
    assert_eq!(courier.base_font.as_deref(), Some("Courier"));
    assert_eq!((courier.usage.codes, courier.usage.glyphs), (3, 3));
}

#[test]
fn composite_font_with_cjk_collection_maps_through_ucs2() {
    let a = analyze(
        b"BT /F1 12 Tf 10 10 Td <00220023> Tj ET",
        "/Font << /F1 5 0 R >>",
        &[(&type0("Japan1"), None)],
    );
    assert!(
        a.pages[0].diagnostics.is_empty(),
        "{:?}",
        a.pages[0].diagnostics
    );
    let f = &a.fonts[0];
    assert!(f.is_composite());
    assert_eq!(f.encoding, FontEncoding::Named("Identity-H".into()));
    let d = f.descendant.as_ref().unwrap();
    assert_eq!(d.subtype.as_deref(), Some("CIDFontType0"));
    assert_eq!(
        d.system_info.as_ref().map(|s| s.ordering.as_str()),
        Some("Japan1")
    );
    assert_eq!(d.cid_to_gid_map, CidToGidMap::Absent);
    assert_eq!((f.usage.codes, f.usage.glyphs), (2, 2));
    // Adobe-Japan1 CIDs 34 and 35 are "A" and "B" (found by the interpreter itself here;
    // `collection_mapped_glyphs` counts only glyphs the model had to derive).
    assert_eq!(f.usage.unmapped_glyphs, 0);
    assert_eq!(a.pages[0].untagged.text, "AB");
}

#[test]
fn composite_font_with_custom_collection_is_unmapped() {
    let a = analyze(
        b"BT /F1 12 Tf 10 10 Td <0022> Tj ET",
        "/Font << /F1 5 0 R >>",
        &[(&type0("Custom").replace("(Adobe)", "(Example)"), None)],
    );
    let f = &a.fonts[0];
    assert_eq!(
        (
            f.usage.glyphs,
            f.usage.unmapped_glyphs,
            f.usage.collection_mapped_glyphs
        ),
        (1, 1, 0)
    );
    assert_eq!(a.pages[0].untagged.unmapped_glyphs, 1);
}
