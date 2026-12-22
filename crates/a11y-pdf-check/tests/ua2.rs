//! Tests of the PDF/UA-2 rules: a conforming document, and variants that break one thing.
//! The veraPDF corpus (`examples/corpus.rs`) covers the rules on fonts, languages and
//! destinations.

use std::collections::BTreeSet;

use a11y_pdf_check::{
    Outcome, Report, Standard, catalogue_of, check, check_against, declared_standard,
};
use a11y_pdf_model::Document;
use a11y_pdf_testkit::{PdfBuilder, XrefStyle, stream_body};

const XMP: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:pdfuaid="http://www.aiim.org/pdfua/ns/id/" xmlns:dc="http://purl.org/dc/elements/1.1/">
<pdfuaid:part>2</pdfuaid:part><pdfuaid:rev>2024</pdfuaid:rev><dc:title><rdf:Alt><rdf:li xml:lang="x-default">Title</rdf:li></rdf:Alt></dc:title>
</rdf:Description></rdf:RDF></x:xmpmeta>"#;

/// Object numbers: 1 catalog, 2 pages, 3 page, 4 metadata, 5 structure tree root, 6 the
/// PDF 2.0 namespace, 7 the root Document, 8 a parent tree, 9 the content, 10 a structure
/// destination; `objects` start at 11.
struct Doc<'a> {
    version: &'a str,
    xmp: &'a str,
    catalog: &'a str,
    page: &'a str,
    content: &'a str,
    role_map: &'a str,
    parents: &'a str,
    kids: &'a str,
    objects: &'a [&'a str],
}

impl Default for Doc<'_> {
    fn default() -> Self {
        Doc {
            version: "2.0",
            xmp: XMP,
            catalog: "/Lang (en) /MarkInfo << /Marked true >>",
            page: "",
            content: "",
            role_map: "",
            parents: "",
            kids: "",
            objects: &[],
        }
    }
}

impl Doc<'_> {
    fn load(&self) -> Document {
        let mut b = PdfBuilder::new().version(self.version);
        b.add(format!(
            "<< /Type /Catalog /Pages 2 0 R /Metadata 4 0 R /StructTreeRoot 5 0 R /ViewerPreferences << /DisplayDocTitle true >> {} >>",
            self.catalog
        ));
        b.add("<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
        b.add(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 9 0 R /StructParents 0 {} >>",
            self.page
        ));
        b.add_stream("/Type /Metadata /Subtype /XML", self.xmp.as_bytes());
        b.add("<< /Type /StructTreeRoot /K [7 0 R] /Namespaces [6 0 R] /ParentTree 8 0 R >>");
        b.add(format!(
            "<< /Type /Namespace /NS (http://iso.org/pdf2/ssn) /RoleMapNS << {} >> >>",
            self.role_map
        ));
        b.add(format!(
            "<< /Type /StructElem /S /Document /P 5 0 R /NS 6 0 R /Pg 3 0 R /K [{}] >>",
            self.kids
        ));
        b.add(format!("<< /Nums [{}] >>", self.parents));
        b.add_stream("", self.content.as_bytes());
        b.add("<< /Unused true >>");
        for o in self.objects {
            b.add(o);
        }
        b.trailer("/Root 1 0 R");
        Document::load(b.build(XrefStyle::Table)).unwrap()
    }

    fn check(&self) -> Report {
        check_against(&self.load(), Standard::Ua2)
    }
}

/// The rules that fail, without their `ua2-` prefix.
fn failed(report: &Report) -> BTreeSet<&str> {
    report
        .results
        .iter()
        .filter(|r| r.outcome == Outcome::Fail)
        .map(|r| r.rule.trim_start_matches("ua2-"))
        .collect()
}

#[track_caller]
fn assert_failed(doc: &Doc<'_>, expected: &[&str]) {
    let report = doc.check();
    assert_eq!(
        failed(&report),
        expected.iter().copied().collect(),
        "{}",
        report.to_text()
    );
}

/// Structure elements in the PDF 2.0 namespace, from (type, parent, other entries).
fn elements(list: &[(&str, u32, &str)]) -> Vec<String> {
    list.iter()
        .map(|(ty, parent, rest)| {
            format!("<< /Type /StructElem /S /{ty} /P {parent} 0 R /NS 6 0 R /Pg 3 0 R {rest} >>")
        })
        .collect()
}

/// Checks a tree of structure elements; the first is object 11, a kid of the Document.
#[track_caller]
fn assert_tree(list: &[(&str, u32, &str)], expected: &[&str]) {
    let elements = elements(list);
    let objects: Vec<&str> = elements.iter().map(String::as_str).collect();
    assert_failed(
        &Doc {
            kids: "11 0 R",
            objects: &objects,
            ..Doc::default()
        },
        expected,
    );
}

#[test]
fn the_catalogue_covers_the_verapdf_profile() {
    let rules = catalogue_of(Standard::Ua2);
    let ids: BTreeSet<_> = rules.iter().map(|r| r.id).collect();
    assert_eq!(ids.len(), rules.len());
    // All but 8.10.3.5-1, and the three on nesting.
    assert_eq!(rules.iter().filter(|r| r.clause != "32005").count(), 91);
    assert!(rules.iter().all(|r| r.id.starts_with("ua2-")));
}

#[test]
fn the_standard_is_the_one_the_file_declares() {
    let doc = Doc::default().load();
    assert_eq!(declared_standard(&doc), Standard::Ua2);
    assert_eq!(check(&doc).standard, "PDF/UA-1");
    let text = check_against(&doc, Standard::Ua2).to_text();
    assert!(text.starts_with("PDF/UA-2 check: PASS (0 of "), "{text}");
    let one = XMP.replace(">2<", ">1<");
    let doc = Doc {
        xmp: &one,
        ..Doc::default()
    };
    assert_eq!(declared_standard(&doc.load()), Standard::Ua1);
    assert_failed(&doc, &["5-2"]);
    let none = Doc {
        xmp: "<a/>",
        ..Doc::default()
    };
    assert_eq!(declared_standard(&none.load()), Standard::Ua1);
}

#[test]
fn document_requirements() {
    let doc = |version, catalog| Doc {
        version,
        catalog,
        ..Doc::default()
    };
    let marked = "/MarkInfo << /Marked true >>";
    assert_failed(
        &doc("1.7", "/Lang (en) /MarkInfo << /Marked true >>"),
        &["6.1-1"],
    );
    // A Version in the catalog, as incremental updates write, counts.
    assert_failed(
        &doc(
            "1.7",
            "/Version /2.0 /Lang (en) /MarkInfo << /Marked true >>",
        ),
        &[],
    );
    assert_failed(&doc("2.0", "/Lang (en)"), &["6.2-1"]);
    assert_failed(&doc("2.0", marked), &["8.4.4-1"]);
    assert_failed(
        &doc(
            "2.0",
            "/Lang (en) /MarkInfo << /Marked true >> /AcroForm << /Fields [] /XFA (x) >>",
        ),
        &["8.10.1-3"],
    );
    assert_failed(
        &doc(
            "2.0",
            "/Lang (en) /MarkInfo << /Marked true >> /Names << /EmbeddedFiles << /Names [(a) << /Type /Filespec /F (a) >>] >> >>",
        ),
        &["8.14.1-1"],
    );
}

#[test]
fn the_prefix_is_the_one_the_property_has() {
    // Both prefixes are bound to the same namespace.
    let xmp = XMP
        .replace(
            "xmlns:dc=",
            "xmlns:ua=\"http://www.aiim.org/pdfua/ns/id/\" xmlns:dc=",
        )
        .replace("pdfuaid:rev>", "ua:rev>");
    let doc = Doc {
        xmp: &xmp,
        ..Doc::default()
    };
    assert_failed(&doc, &["5-4"]);
}

#[test]
fn types_resolve_through_namespaces() {
    let doc = |role_map, element| {
        let objects = [element];
        Doc {
            role_map,
            kids: "11 0 R",
            objects: &objects,
            ..Doc::default()
        }
        .check()
    };
    let own = "<< /Type /StructElem /S /Q /P 7 0 R /NS 6 0 R >>";
    // To the default namespace (PDF 1.7), to another namespace, and to itself.
    assert!(failed(&doc("/Q /P", own)).is_empty());
    assert_eq!(failed(&doc("/Q [/P 6 0 R]", own)), ["8.2.4-3"].into());
    assert_eq!(
        failed(&doc("/Q [/Q 6 0 R]", own)),
        ["8.2.4-2"].into(),
        "{}",
        doc("/Q [/Q 6 0 R]", own).to_text()
    );
    assert_eq!(failed(&doc("", own)), ["8.2.4-1"].into());
    // Standard types are not remapped, and types of PDF 1.7 only are not in 2.0.
    let p = "<< /Type /StructElem /S /P /P 7 0 R /NS 6 0 R >>";
    assert_eq!(failed(&doc("/P /Div", p)), ["8.2.4-4"].into());
    let quote = "<< /Type /StructElem /S /BlockQuote /P 7 0 R /NS 6 0 R >>";
    assert_eq!(failed(&doc("", quote)), ["8.2.4-1"].into());
    let quote = "<< /Type /StructElem /S /BlockQuote /P 7 0 R >>";
    assert!(failed(&doc("", quote)).is_empty());
}

#[test]
fn math_is_inside_formula() {
    let math = "<< /Type /StructElem /S /math /P 11 0 R /NS << /NS (http://www.w3.org/1998/Math/MathML) >> >>";
    let doc = |parent| {
        let parent = format!("<< /Type /StructElem /S /{parent} /P 7 0 R /NS 6 0 R /K [12 0 R] >>");
        let objects = [parent.as_str(), math];
        Doc {
            kids: "11 0 R",
            objects: &objects,
            ..Doc::default()
        }
        .check()
    };
    assert!(failed(&doc("Formula")).is_empty());
    assert_eq!(failed(&doc("P")), ["8.2.5.29-1"].into());
}

#[test]
fn notes_and_their_references_point_to_each_other() {
    let doc = |reference: &str, note: &str| {
        let list = elements(&[
            ("P", 7, "/K [12 0 R]"),
            ("Lbl", 11, reference),
            ("FENote", 7, note),
        ]);
        let objects: Vec<&str> = list.iter().map(String::as_str).collect();
        Doc {
            kids: "11 0 R 13 0 R",
            objects: &objects,
            ..Doc::default()
        }
        .check()
    };
    assert!(failed(&doc("/Ref [13 0 R]", "/Ref [12 0 R]")).is_empty());
    assert_eq!(failed(&doc("", "/Ref [12 0 R]")), ["8.2.5.14-2"].into());
    assert_eq!(failed(&doc("/Ref [13 0 R]", "")), ["8.2.5.14-3"].into());
    assert!(failed(&doc("", "/A << /O /FENote /NoteType /Endnote >>")).is_empty());
    assert_eq!(
        failed(&doc("", "/A << /O /FENote /NoteType /Sidenote >>")),
        ["8.2.5.14-4"].into()
    );
}

#[test]
fn structure_types_have_their_parts() {
    // Ruby and Warichu.
    let ruby = |kids: &[&str]| {
        let refs: String = (0..kids.len())
            .map(|i| format!("{} 0 R ", 13 + i))
            .collect();
        let refs = format!("/K [{refs}]");
        let mut list = vec![("P", 7, "/K [12 0 R]"), ("Ruby", 11, refs.as_str())];
        list.extend(kids.iter().map(|k| (*k, 12, "")));
        let list = elements(&list);
        let objects: Vec<&str> = list.iter().map(String::as_str).collect();
        Doc {
            kids: "11 0 R",
            objects: &objects,
            ..Doc::default()
        }
        .check()
    };
    assert!(failed(&ruby(&["RB", "RT"])).is_empty());
    assert!(failed(&ruby(&["RB", "RP", "RT", "RP"])).is_empty());
    assert_eq!(failed(&ruby(&["RT", "RB"])), ["8.2.5.23-1"].into());
    assert_tree(
        &[
            ("P", 7, "/K [12 0 R]"),
            ("Warichu", 11, "/K [13 0 R]"),
            ("WT", 12, ""),
        ],
        &["8.2.5.24-1"],
    );
    // Tables of contents.
    assert_tree(&[("P", 7, "")], &[]);
    let toc = |toci: &str| {
        let toci = format!("<< /Type /StructElem /S /TOCI /P 11 0 R {toci} >>");
        let objects = [
            "<< /Type /StructElem /S /TOC /P 7 0 R /K [12 0 R] >>",
            toci.as_str(),
        ];
        Doc {
            kids: "11 0 R",
            objects: &objects,
            ..Doc::default()
        }
        .check()
    };
    assert!(failed(&toc("/Ref [7 0 R]")).is_empty());
    assert_eq!(failed(&toc("")), ["8.2.5.8-1"].into());
    // The Note of PDF 1.7.
    let note = Doc {
        kids: "11 0 R",
        objects: &["<< /Type /StructElem /S /Note /P 7 0 R /ID (n) >>"],
        ..Doc::default()
    };
    assert_failed(&note, &["8.2.5.14-1"]);
    // Parents.
    let orphan = Doc {
        kids: "11 0 R",
        objects: &["<< /Type /StructElem /S /P /NS 6 0 R >>"],
        ..Doc::default()
    };
    assert_failed(&orphan, &["8.2.1-2"]);
}

#[test]
fn lists_and_captions() {
    let list = |l: &str| {
        let l = format!("/K [12 0 R] {l}");
        let list = elements(&[
            ("L", 7, l.as_str()),
            ("LI", 11, "/K [13 0 R 14 0 R]"),
            ("Lbl", 12, ""),
            ("LBody", 12, ""),
        ]);
        let objects: Vec<&str> = list.iter().map(String::as_str).collect();
        Doc {
            kids: "11 0 R",
            objects: &objects,
            ..Doc::default()
        }
        .check()
    };
    assert!(failed(&list("/A << /O /List /ListNumbering /Decimal >>")).is_empty());
    assert_eq!(failed(&list("")), ["8.2.5.25-1"].into());
    let caption = |kids| {
        [
            ("Figure", 7, kids),
            ("Caption", 11, ""),
            ("P", 11, ""),
            ("P", 11, ""),
        ]
    };
    assert_tree(&caption("/Alt (a) /K [12 0 R 13 0 R 14 0 R]"), &[]);
    assert_tree(&caption("/Alt (a) /K [13 0 R 14 0 R 12 0 R]"), &[]);
    assert_tree(
        &caption("/Alt (a) /K [13 0 R 12 0 R 14 0 R]"),
        &["8.2.5.27-1"],
    );
}

#[test]
fn row_spans_stay_in_their_row_group() {
    let table = |span: &str| {
        let list = elements(&[
            ("Table", 7, "/K [12 0 R 13 0 R]"),
            ("THead", 11, "/K [14 0 R]"),
            ("TBody", 11, "/K [15 0 R]"),
            ("TR", 12, "/K [16 0 R 17 0 R]"),
            ("TR", 13, "/K [18 0 R 19 0 R]"),
            ("TH", 14, span),
            ("TH", 14, ""),
            ("TH", 15, ""),
            ("TH", 15, ""),
        ]);
        let objects: Vec<&str> = list.iter().map(String::as_str).collect();
        Doc {
            kids: "11 0 R",
            objects: &objects,
            ..Doc::default()
        }
        .check()
    };
    assert!(failed(&table("")).is_empty());
    let wrong = table("/A << /O /Table /RowSpan 2 >>");
    assert!(failed(&wrong).contains("8.2.5.26-2"), "{}", wrong.to_text());
}

#[test]
fn nesting_of_iso_32005() {
    assert_tree(&[("P", 7, "/K [12 0 R]"), ("P", 11, "")], &["32005-1"]);
    assert_tree(&[("H1", 7, "/K [12 0 R]"), ("H12", 11, "")], &["32005-1"]);
    assert_tree(&[("Div", 7, "/K [12 0 R]"), ("P", 11, "")], &[]);
    assert_tree(
        &[
            ("Aside", 7, "/K [12 0 R 13 0 R]"),
            ("Caption", 11, ""),
            ("Caption", 11, ""),
        ],
        &["32005-2"],
    );
    // Content of its own, in Sect and beside a kid that only a grouping Link may have.
    let content = "/Span << /MCID 0 >> BDC 0 0 5 5 re f EMC";
    let with_content = |ty: &str, kid: &str| {
        let list = elements(&[(ty, 7, "/K [0 12 0 R]"), (kid, 11, "")]);
        let objects: Vec<&str> = list.iter().map(String::as_str).collect();
        Doc {
            content,
            parents: "0 [11 0 R]",
            kids: "11 0 R",
            objects: &objects,
            ..Doc::default()
        }
        .check()
    };
    assert_eq!(failed(&with_content("Sect", "P")), ["32005-3"].into());
    assert_eq!(failed(&with_content("Link", "P")), ["32005-1"].into());
    assert!(failed(&with_content("Link", "Span")).is_empty());
    assert_tree(&[("Link", 7, "/K [12 0 R]"), ("P", 11, "")], &[]);
    let li = with_content("LI", "LBody");
    assert!(failed(&li).contains("8.2.5.25-2"), "{}", li.to_text());
}

#[test]
fn private_use_characters() {
    // U+E000, in UTF-16.
    assert_tree(&[("P", 7, "/ActualText <FEFFE000>")], &["8.4.3-2"]);
    assert_tree(&[("Figure", 7, "/Alt <FEFFE000>")], &["8.4.3-3"]);
    assert_tree(&[("P", 7, "/E <FEFFE000>")], &["8.6-1"]);
    assert_tree(&[("P", 7, "/ActualText (a) /Alt (b) /E (c)")], &[]);

    // Glyphs that map to U+E000.
    let glyphs = |element: &str, span: &str| {
        let content =
            format!("/P << /MCID 0 >> BDC /Span << {span} >> BDC BT /F 9 Tf (a) Tj ET EMC EMC");
        let cmap = stream_body(
            "",
            b"begincmap 1 begincodespacerange <00> <FF> endcodespacerange 1 beginbfchar <61> <E000> endbfchar endcmap",
        );
        let cmap = String::from_utf8(cmap).unwrap();
        let p = &elements(&[("P", 7, &format!("/K 0 {element}"))])[0];
        let font = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 13 0 R >>";
        let report = Doc {
            page: "/Resources << /Font << /F 12 0 R >> >>",
            content: &content,
            parents: "0 [11 0 R]",
            kids: "11 0 R",
            objects: &[p, font, &cmap],
            ..Doc::default()
        }
        .check();
        failed(&report).contains("8.4.3-1")
    };
    assert!(glyphs("", ""));
    assert!(!glyphs("/ActualText (a)", ""));
    assert!(!glyphs("", "/ActualText (a)"));
}

/// Checks an annotation (object 11) in a structure element of the given type (object 12),
/// or outside the structure tree.
fn annotation(entries: &str, parent: Option<(&str, &str)>) -> Report {
    let a = format!("<< /Type /Annot /Rect [0 0 9 9] /StructParent 1 {entries} >>");
    let list = parent.map(|(ty, rest)| {
        elements(&[(ty, 7, &format!("/K << /Type /OBJR /Obj 11 0 R >> {rest}"))])
    });
    let mut objects = vec![a.as_str()];
    objects.extend(list.iter().flatten().map(String::as_str));
    Doc {
        page: "/Tabs /S /Annots [11 0 R]",
        parents: if parent.is_some() { "1 12 0 R" } else { "" },
        kids: if parent.is_some() { "12 0 R" } else { "" },
        objects: &objects,
        ..Doc::default()
    }
    .check()
}

/// Entries of an annotation, its structure element and the rules that fail.
type Case = (
    &'static str,
    Option<(&'static str, &'static str)>,
    &'static [&'static str],
);

#[test]
fn annotation_requirements() {
    let annot = Some(("Annot", ""));
    let form = Some(("Form", ""));
    #[rustfmt::skip]
    let cases: &[Case] = &[
        // Parents.
        ("/Subtype /Link", Some(("Link", "")), &[]),
        ("/Subtype /Link", Some(("P", "")), &["8.2.5.20-1"]),
        ("/Subtype /Link", None, &[]),
        ("/Subtype /Square /Contents (a)", annot, &[]),
        ("/Subtype /Square /Contents (a)", Some(("P", "")), &["8.9.2.3-1"]),
        ("/Subtype /Watermark", annot, &[]),
        ("/Subtype /Watermark", Some(("P", "")), &["8.9.2.4.16-1"]),
        ("/Subtype /Widget /Contents (a)", form, &[]),
        ("/Subtype /Widget /Contents (a)", Some(("P", "")), &["8.10.1-1"]),
        // Artifacts.
        ("/Subtype /Square /F 1", annot, &["8.9.2.2-1"]),
        ("/Subtype /Square /F 1", None, &[]),
        ("/Subtype /Square /F 32", annot, &["8.9.2.2-2"]),
        ("/Subtype /Square /F 288", annot, &[]),
        ("/Subtype /PrinterMark", annot, &["8.9.2.4.14-1"]),
        ("/Subtype /Popup", annot, &["8.9.2.4.9-1"]),
        ("/Subtype /Popup", None, &[]),
        // Descriptions.
        ("/Subtype /Stamp", annot, &["8.9.2.4.7-1"]),
        ("/Subtype /Stamp /Name /Draft", annot, &[]),
        ("/Subtype /Ink", annot, &["8.9.2.4.8-1"]),
        ("/Subtype /Ink /Contents (a)", annot, &[]),
        ("/Subtype /Screen", annot, &["8.9.2.4.12-1"]),
        ("/Subtype /3D", annot, &["8.9.2.4.19-1"]),
        ("/Subtype /RichMedia", annot, &["8.9.2.4.19-2"]),
        ("/Subtype /Widget", form, &["8.10.2.3-1"]),
        ("/Subtype /Widget /AA << >>", form, &["8.10.2.3-1", "8.10.2.3-2"]),
        ("/Subtype /Text /Contents (a)", Some(("Annot", "/Alt (a)")), &[]),
        ("/Subtype /Text /Contents (a)", Some(("Annot", "/Alt (b)")), &["8.9.4.2-1"]),
        // Rich text.
        ("/Subtype /Text /Contents (a b) /RC (<body><p>a</p> <p>b</p></body>)", annot, &[]),
        ("/Subtype /Text /Contents (a) /RC (<body><p>b</p></body>)", annot, &["8.9.2.3-2"]),
        // Types that are gone.
        ("/Subtype /Sound", None, &["8.9.2.4.11-1"]),
        ("/Subtype /Movie", None, &["8.9.2.4.11-2"]),
        ("/Subtype /TrapNet", None, &["8.9.2.4.15-1"]),
    ];
    for (entries, parent, expected) in cases {
        let report = annotation(entries, *parent);
        assert_eq!(
            failed(&report),
            expected.iter().copied().collect(),
            "{entries} in {parent:?}\n{}",
            report.to_text()
        );
    }
}

#[test]
fn widgets_and_fields() {
    let doc = |field: &str, form: &str, tabs: &str| {
        let field = format!(
            "<< /Type /Annot /Subtype /Widget /FT /Tx /T (f) /TU (f) /Contents (f) /StructParent 1 {field} >>"
        );
        let form = elements(&[(form, 7, "/K << /Type /OBJR /Obj 11 0 R >>")]);
        let page = format!("{tabs} /Annots [11 0 R]");
        Doc {
            catalog: "/Lang (en) /MarkInfo << /Marked true >> /AcroForm << /Fields [11 0 R] >>",
            page: &page,
            parents: "1 12 0 R",
            kids: "12 0 R",
            objects: &[&field, &form[0]],
            ..Doc::default()
        }
        .check()
    };
    let rect = "/Rect [0 0 9 9]";
    assert!(failed(&doc(rect, "Form", "/Tabs /W")).is_empty());
    assert_eq!(failed(&doc(rect, "Form", "/Tabs /R")), ["8.9.3.3-1"].into());
    let empty = doc("/Rect [5 5 5 5]", "Form", "/Tabs /A");
    assert_eq!(failed(&empty), ["8.9.2.4.13-1"].into());
    let rich = |v: &str| format!("{rect} /V ({v}) /RV (<body><p>a</p></body>)");
    assert!(failed(&doc(&rich("a"), "Form", "/Tabs /S")).is_empty());
    assert_eq!(
        failed(&doc(&rich("b"), "Form", "/Tabs /S")),
        ["8.10.3.3-1"].into()
    );
}
