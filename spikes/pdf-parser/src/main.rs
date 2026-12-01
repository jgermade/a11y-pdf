//! M0 spike: evaluate PDF parsing crates for the accessibility checker.
//!
//! Usage:
//!   spike-pdf-parser gen <dir>          generate fixtures into <dir>
//!   spike-pdf-parser hayro <file.pdf>   inspect a PDF with hayro-syntax / hayro-interpret
//!   spike-pdf-parser lopdf <file.pdf>   inspect a PDF with lopdf
//!
//! Throwaway code: it exists to answer the questions listed in
//! `ROADMAP/2026-11-30/overview.md` (section "M0 spike questions").

use std::collections::BTreeMap;

use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let result = match (args.get(1).map(String::as_str), args.get(2)) {
        (Some("gen"), Some(dir)) => generate::all(Path::new(dir)),
        (Some("hayro"), Some(file)) => with_hayro::inspect(Path::new(file)),
        (Some("lopdf"), Some(file)) => with_lopdf::inspect(Path::new(file)),
        _ => Err("usage: spike-pdf-parser (gen <dir> | hayro <file> | lopdf <file>)".into()),
    };
    if let Err(e) = result {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

/// Per-page tally of content by marking context.
#[derive(Default, Debug)]
struct ContentTally {
    /// Glyphs inside marked content that carries an MCID, keyed by MCID.
    glyphs_by_mcid: BTreeMap<i64, String>,
    /// Glyphs inside `Artifact` marked content.
    artifact_glyphs: String,
    /// Glyphs outside any MCID or artifact: untagged real content (Matterhorn 01).
    untagged_glyphs: String,
    /// Glyphs without a Unicode mapping (Matterhorn 10).
    unmapped_glyphs: usize,
    /// Paths drawn outside MCID or artifact.
    untagged_paths: usize,
}

mod generate {
    use std::fs;
    use std::num::NonZeroU16;
    use std::path::Path;

    use krilla::configure::{Accessibility, ConfigurationBuilder};
    use krilla::destination::XyzDestination;
    use krilla::geom::Point;
    use krilla::metadata::Metadata;
    use krilla::outline::{Outline, OutlineNode};
    use krilla::page::PageSettings;
    use krilla::tagging::{Artifact, ArtifactType, ContentTag, SpanTag, Tag, TagGroup, TagTree};
    use krilla::text::{Font, TextDirection};
    use krilla::{Document, SerializeSettings};

    pub fn all(dir: &Path) -> Result<(), String> {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let tagged = krilla_tagged()?;
        fs::write(dir.join("krilla-ua1.pdf"), &tagged).map_err(|e| e.to_string())?;

        let hand = hand_made();
        fs::write(dir.join("hand-untagged-form.pdf"), &hand).map_err(|e| e.to_string())?;

        // Broken variants of the hand-made file.
        // Work on an ASCII copy with the same byte length (the binary header comment is
        // replaced byte for byte) so that offsets stay valid in every variant.
        let ascii: Vec<u8> = hand
            .iter()
            .map(|&b| if b >= 128 { b'A' } else { b })
            .collect();
        let s = String::from_utf8(ascii).unwrap();
        // 1. startxref points to a wrong offset.
        let pos = s.rfind("startxref\n").unwrap() + "startxref\n".len();
        let end = s[pos..].find('\n').unwrap() + pos;
        let mut bad_xref = s.clone();
        bad_xref.replace_range(pos..end, "12345");
        fs::write(dir.join("broken-startxref.pdf"), bad_xref).map_err(|e| e.to_string())?;
        // 2. All xref offsets shifted by 7 bytes.
        let mut shifted = String::new();
        for line in s.lines() {
            if line.len() == 19 && line.ends_with(" n ") {
                let off: usize = line[..10].parse().unwrap();
                shifted.push_str(&format!("{:010} 00000 n \n", off + 7));
            } else {
                shifted.push_str(line);
                shifted.push('\n');
            }
        }
        fs::write(dir.join("broken-xref-offsets.pdf"), shifted).map_err(|e| e.to_string())?;
        // 3. Wrong /Length on the page content stream.
        let wrong_len = s.replacen("/Length 999999", "/Length 10", 1);
        let wrong_len = if wrong_len == s {
            // Fall back: corrupt the first /Length value.
            let i = s.find("/Length ").unwrap() + "/Length ".len();
            let j = s[i..].find(|c: char| !c.is_ascii_digit()).unwrap() + i;
            let mut t = s.clone();
            t.replace_range(i..j, "10");
            t
        } else {
            wrong_len
        };
        fs::write(dir.join("broken-stream-length.pdf"), wrong_len).map_err(|e| e.to_string())?;
        // 4. Truncated file (no xref, no trailer).
        let cut = s.find("xref\n").unwrap();
        fs::write(dir.join("broken-truncated.pdf"), &s[..cut]).map_err(|e| e.to_string())?;
        println!("fixtures written to {}", dir.display());
        Ok(())
    }

    /// A PDF/UA-1 document produced by krilla with its validator enabled.
    fn krilla_tagged() -> Result<Vec<u8>, String> {
        let font_data = fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf")
            .map_err(|e| format!("font: {e}"))?;
        let font = Font::new(font_data.into(), 0).ok_or("cannot load font")?;

        let mut settings = SerializeSettings::default();
        settings.configuration = ConfigurationBuilder::new()
            .with_accessibility_validator(Accessibility::UA1)
            .finish()
            .map_err(|e| format!("{e:?}"))?;
        let mut doc = Document::new_with(settings);
        doc.set_metadata(
            Metadata::new()
                .title("Spike fixture".to_string())
                .language("en".to_string()),
        );

        let mut page = doc.start_page_with(PageSettings::from_wh(595.0, 842.0).unwrap());
        let mut surface = page.surface();
        let id_h1 = surface.start_tagged(ContentTag::Span(SpanTag::empty()));
        surface.draw_text(
            Point::from_xy(50.0, 80.0),
            font.clone(),
            24.0,
            "Heading one",
            false,
            TextDirection::Auto,
        );
        surface.end_tagged();
        let id_p = surface.start_tagged(ContentTag::Span(SpanTag::empty()));
        surface.draw_text(
            Point::from_xy(50.0, 120.0),
            font.clone(),
            12.0,
            "A paragraph with ünïcödé.",
            false,
            TextDirection::Auto,
        );
        surface.end_tagged();
        surface.start_tagged(ContentTag::Artifact(Artifact::with_kind(
            ArtifactType::PageNumber,
        )));
        surface.draw_text(
            Point::from_xy(290.0, 820.0),
            font.clone(),
            10.0,
            "1",
            false,
            TextDirection::Auto,
        );
        surface.end_tagged();
        surface.finish();
        page.finish();

        let mut tree = TagTree::new();
        let mut h1 = TagGroup::new(Tag::Hn(
            NonZeroU16::new(1).unwrap(),
            Some("Heading one".to_string()),
        ));
        h1.push(id_h1);
        let mut p = TagGroup::new(Tag::P);
        p.push(id_p);
        tree.push(h1);
        tree.push(p);
        doc.set_tag_tree(tree);
        // krilla's PDF/UA-1 validator requires a document outline.
        let mut outline = Outline::new();
        outline.push_child(OutlineNode::new(
            "Heading one".to_string(),
            XyzDestination::new(0, Point::from_xy(50.0, 60.0)),
        ));
        doc.set_outline(outline);
        doc.finish().map_err(|e| format!("krilla export: {e:?}"))
    }

    /// A hand-written PDF with: a structure tree, MCIDs on the page, an MCID inside a
    /// form XObject, an artifact, and untagged text. Uses the standard Helvetica font.
    fn hand_made() -> Vec<u8> {
        let page_content = b"BT /F1 18 Tf 50 780 Td\n\
/H1 <</MCID 0>> BDC (Title) Tj EMC\n\
0 -30 Td /P <</MCID 1>> BDC (Tagged paragraph) Tj EMC\n\
0 -30 Td (Untagged text) Tj\n\
0 -30 Td /Artifact BMC (Footer artifact) Tj EMC\n\
ET\n\
q 1 0 0 1 50 600 cm /Fm1 Do Q\n\
0 0 m 100 100 l S\n";
        let form_content = b"BT /F1 12 Tf 0 0 Td /P <</MCID 2>> BDC (Inside form) Tj EMC ET\n";

        let objects: Vec<Vec<u8>> = vec![
            // 1: catalog
            b"<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 5 0 R /MarkInfo << /Marked true >> /Lang (en) >>".to_vec(),
            // 2: pages
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            // 3: page
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /StructParents 0 /Resources << /Font << /F1 9 0 R >> /XObject << /Fm1 10 0 R >> >> >>".to_vec(),
            // 4: page content
            stream(b"", page_content),
            // 5: struct tree root
            b"<< /Type /StructTreeRoot /K [6 0 R] /ParentTree 11 0 R >>".to_vec(),
            // 6: Document
            b"<< /Type /StructElem /S /Document /P 5 0 R /K [7 0 R 8 0 R 12 0 R] >>".to_vec(),
            // 7: H1
            b"<< /Type /StructElem /S /H1 /P 6 0 R /Pg 3 0 R /K 0 >>".to_vec(),
            // 8: P
            b"<< /Type /StructElem /S /P /P 6 0 R /Pg 3 0 R /K 1 >>".to_vec(),
            // 9: font
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_vec(),
            // 10: form XObject
            stream(b"/Type /XObject /Subtype /Form /BBox [0 0 300 50] /StructParents 1 /Resources << /Font << /F1 9 0 R >> >> ", form_content),
            // 11: parent tree
            b"<< /Nums [0 [7 0 R 8 0 R] 1 [12 0 R]] >>".to_vec(),
            // 12: P for the form content (marked-content reference to a stream)
            b"<< /Type /StructElem /S /P /P 6 0 R /Pg 3 0 R /K << /Type /MCR /Pg 3 0 R /Stm 10 0 R /MCID 2 >> >>".to_vec(),
        ];

        let mut out = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let mut offsets = Vec::new();
        for (i, body) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref_pos = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
        out.extend_from_slice(b"0000000000 65535 f \n");
        for off in offsets {
            out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    fn stream(dict_entries: &[u8], data: &[u8]) -> Vec<u8> {
        let mut v = b"<< ".to_vec();
        v.extend_from_slice(dict_entries);
        v.extend_from_slice(format!("/Length {} >>\nstream\n", data.len()).as_bytes());
        v.extend_from_slice(data);
        v.extend_from_slice(b"\nendstream");
        v
    }
}

mod with_hayro {
    use std::fs;
    use std::path::Path;

    use hayro_interpret::font::GlyphRun;
    use hayro_interpret::hayro_syntax::Pdf;
    use hayro_interpret::hayro_syntax::object::{Array, Dict, Name, Object};
    use hayro_interpret::kurbo::{Affine, BezPath, Rect};
    use hayro_interpret::{
        BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
        InterpreterCache, InterpreterSettings, SoftMask, interpret_page,
    };

    use crate::ContentTally;

    pub fn inspect(file: &Path) -> Result<(), String> {
        let data = fs::read(file).map_err(|e| e.to_string())?;
        let pdf = Pdf::new(data).map_err(|e| format!("load failed: {e:?}"))?;
        println!("version: {:?}, objects: {}", pdf.version(), pdf.len());
        let xref = pdf.xref();
        let root_id = xref.root_id();
        println!("root: {} {} R", root_id.obj_number, root_id.gen_number);
        let catalog: Dict<'_> = xref.get(root_id).ok_or("no catalog")?;
        let keys: Vec<String> = catalog.keys().map(|k| k.as_str().to_string()).collect();
        println!("catalog keys: {keys:?}");
        if let Some(mi) = catalog.get::<Dict<'_>>(b"MarkInfo") {
            println!("MarkInfo/Marked: {:?}", mi.get::<bool>(b"Marked"));
        }
        println!(
            "Lang: {:?}",
            catalog
                .get::<hayro_interpret::hayro_syntax::object::String<'_>>(b"Lang")
                .map(|s| String::from_utf8_lossy(s.as_ref()).to_string())
        );
        println!("metadata (Info): {:?}", pdf.metadata());

        if let Some(root) = catalog.get::<Dict<'_>>(b"StructTreeRoot") {
            println!("structure tree:");
            if let Some(id) = root.obj_id() {
                println!("  StructTreeRoot = {} {} R", id.obj_number, id.gen_number);
            }
            walk_kids(&root, 1);
        } else {
            println!("structure tree: none");
        }

        let cache = InterpreterCache::new();
        for (i, page) in pdf.pages().iter().enumerate() {
            let mut device = TallyDevice::default();
            let settings = InterpreterSettings::default();
            let bbox = page.intersected_crop_box();
            let mut ctx = Context::new(
                Affine::IDENTITY,
                Rect::new(bbox.x0, bbox.y0, bbox.x1, bbox.y1),
                &cache,
                xref,
                settings,
            );
            interpret_page(page, &mut ctx, &mut device);
            let id = page.raw().obj_id();
            println!(
                "page {i} ({}): {:#?}",
                id.map(|id| format!("{} {} R", id.obj_number, id.gen_number))
                    .unwrap_or_default(),
                device.tally
            );
        }
        Ok(())
    }

    fn walk_kids(elem: &Dict<'_>, depth: usize) {
        let indent = "  ".repeat(depth);
        // /K can be: integer (MCID), dict (StructElem / MCR / OBJR), or array of those.
        if let Some(arr) = elem.get::<Array<'_>>(b"K") {
            for kid in arr.iter::<Object<'_>>() {
                walk_kid(kid, depth, &indent);
            }
        } else if let Some(kid) = elem.get::<Object<'_>>(b"K") {
            walk_kid(kid, depth, &indent);
        }
    }

    fn walk_kid(kid: Object<'_>, depth: usize, indent: &str) {
        match kid {
            Object::Number(n) => println!("{indent}MCID {}", n.as_f64() as i64),
            Object::Dict(d) => {
                let ty = d.get::<Name<'_>>(b"Type").map(|n| n.as_str().to_string());
                if ty.as_deref() == Some("MCR") {
                    println!(
                        "{indent}MCR MCID {:?} (Stm present: {})",
                        d.get::<i32>(b"MCID"),
                        d.contains_key(b"Stm")
                    );
                } else if ty.as_deref() == Some("OBJR") {
                    println!("{indent}OBJR {:?}", d.get_ref(b"Obj"));
                } else {
                    let s = d
                        .get::<Name<'_>>(b"S")
                        .map(|n| n.as_str().to_string())
                        .unwrap_or_else(|| "?".into());
                    let id = d
                        .obj_id()
                        .map(|id| format!(" [{} {} R]", id.obj_number, id.gen_number))
                        .unwrap_or_default();
                    let alt = d
                        .get::<hayro_interpret::hayro_syntax::object::String<'_>>(b"Alt")
                        .map(|s| format!(" Alt={:?}", String::from_utf8_lossy(s.as_ref())))
                        .unwrap_or_default();
                    println!("{indent}{s}{id}{alt}");
                    walk_kids(&d, depth + 1);
                }
            }
            other => println!("{indent}unexpected kid: {other:?}"),
        }
    }

    #[derive(Default)]
    struct TallyDevice {
        /// Stack of (tag, MCID) for open marked-content sequences.
        stack: Vec<(String, Option<i64>)>,
        tally: ContentTally,
    }

    impl TallyDevice {
        fn context(&self) -> Option<Result<i64, ()>> {
            // Innermost MCID wins; any enclosing Artifact makes it an artifact.
            if self.stack.iter().any(|(tag, _)| tag == "Artifact") {
                return Some(Err(()));
            }
            self.stack.iter().rev().find_map(|(_, mcid)| *mcid).map(Ok)
        }
    }

    impl<'a> Device<'a> for TallyDevice {
        fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {
            if self.context().is_none() {
                self.tally.untagged_paths += 1;
            }
        }
        fn push_clip_path(&mut self, _: &ClipPath) {}
        fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
        fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, _: DrawProps<'a>, _: &DrawMode) {
            let mut text = String::new();
            for g in run.glyphs() {
                match g.as_unicode() {
                    Some(hayro_interpret::hayro_cmap::BfString::Char(c)) => text.push(c),
                    Some(hayro_interpret::hayro_cmap::BfString::String(s)) => text.push_str(&s),
                    None => self.tally.unmapped_glyphs += 1,
                }
            }
            match self.context() {
                Some(Ok(mcid)) => self
                    .tally
                    .glyphs_by_mcid
                    .entry(mcid)
                    .or_default()
                    .push_str(&text),
                Some(Err(())) => self.tally.artifact_glyphs.push_str(&text),
                None => self.tally.untagged_glyphs.push_str(&text),
            }
        }
        fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
        fn pop_clip(&mut self) {}
        fn pop_transparency_group(&mut self) {}
        fn begin_marked_content(&mut self, tag: &[u8], properties: Option<&Dict<'_>>) {
            let mcid = properties
                .and_then(|p| p.get::<i32>(b"MCID"))
                .map(i64::from);
            self.stack
                .push((String::from_utf8_lossy(tag).to_string(), mcid));
        }
        fn end_marked_content(&mut self) {
            self.stack.pop();
        }
    }
}

mod with_lopdf {
    use std::path::Path;

    use lopdf::content::Content;
    use lopdf::{Document, Object};

    use crate::ContentTally;

    pub fn inspect(file: &Path) -> Result<(), String> {
        let doc = Document::load(file).map_err(|e| format!("load failed: {e}"))?;
        println!("version: {}, objects: {}", doc.version, doc.objects.len());
        let catalog = doc.catalog().map_err(|e| e.to_string())?;
        let keys: Vec<String> = catalog
            .iter()
            .map(|(k, _)| String::from_utf8_lossy(k).to_string())
            .collect();
        println!("catalog keys: {keys:?}");
        if let Ok(Object::Reference(id)) = catalog.get(b"StructTreeRoot") {
            println!("structure tree:");
            println!("  StructTreeRoot = {} {} R", id.0, id.1);
            if let Ok(root) = doc.get_dictionary(*id) {
                walk(&doc, root.get(b"K").ok(), 1);
            }
        }
        for (num, page_id) in doc.get_pages() {
            let raw = doc.get_page_content(page_id);
            let mut tally = ContentTally::default();
            match Content::decode(&raw) {
                Ok(content) => {
                    let mut stack: Vec<(String, Option<i64>)> = Vec::new();
                    for op in &content.operations {
                        match op.operator.as_str() {
                            "BDC" | "BMC" => {
                                let tag = op
                                    .operands
                                    .first()
                                    .and_then(|o| o.as_name().ok())
                                    .map(|n| String::from_utf8_lossy(n).to_string())
                                    .unwrap_or_default();
                                // Properties can be inline or a named resource; only inline handled here.
                                let mcid = op
                                    .operands
                                    .get(1)
                                    .and_then(|o| o.as_dict().ok())
                                    .and_then(|d| d.get(b"MCID").ok())
                                    .and_then(|o| o.as_i64().ok());
                                stack.push((tag, mcid));
                            }
                            "EMC" => {
                                stack.pop();
                            }
                            "Tj" | "TJ" | "'" | "\"" => {
                                // lopdf gives raw bytes: decoding them to Unicode needs the font's
                                // encoding / ToUnicode CMap, which the checker would implement itself.
                                let bytes = op
                                    .operands
                                    .last()
                                    .and_then(|o| o.as_str().ok())
                                    .map(|b| String::from_utf8_lossy(b).to_string())
                                    .unwrap_or_else(|| "<TJ array>".into());
                                let artifact = stack.iter().any(|(t, _)| t == "Artifact");
                                match stack.iter().rev().find_map(|(_, m)| *m) {
                                    _ if artifact => tally.artifact_glyphs.push_str(&bytes),
                                    Some(m) => {
                                        tally.glyphs_by_mcid.entry(m).or_default().push_str(&bytes)
                                    }
                                    None => tally.untagged_glyphs.push_str(&bytes),
                                }
                            }
                            "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" => {
                                if stack.is_empty() {
                                    tally.untagged_paths += 1;
                                }
                            }
                            "Do" => println!(
                                "  page {num}: XObject invoked (not followed by this spike)"
                            ),
                            _ => {}
                        }
                    }
                }
                Err(e) => println!("  page {num}: content decode failed: {e}"),
            }
            println!("page {num} ({} {} R): {tally:#?}", page_id.0, page_id.1);
        }
        Ok(())
    }

    fn walk(doc: &Document, k: Option<&Object>, depth: usize) {
        let indent = "  ".repeat(depth);
        let Some(k) = k else { return };
        match k {
            Object::Array(items) => {
                for item in items {
                    walk(doc, Some(item), depth);
                }
            }
            Object::Integer(mcid) => println!("{indent}MCID {mcid}"),
            Object::Reference(id) => {
                if let Ok(d) = doc.get_dictionary(*id) {
                    let s = d
                        .get(b"S")
                        .ok()
                        .and_then(|o| o.as_name().ok())
                        .map(|n| String::from_utf8_lossy(n).to_string())
                        .unwrap_or_else(|| "?".into());
                    println!("{indent}{s} [{} {} R]", id.0, id.1);
                    walk(doc, d.get(b"K").ok(), depth + 1);
                }
            }
            Object::Dictionary(d) => {
                let ty = d.get(b"Type").ok().and_then(|o| o.as_name().ok());
                println!(
                    "{indent}{} MCID {:?}",
                    ty.map(|t| String::from_utf8_lossy(t).to_string())
                        .unwrap_or_default(),
                    d.get(b"MCID").ok().and_then(|o| o.as_i64().ok())
                );
            }
            other => println!("{indent}unexpected kid: {other:?}"),
        }
    }
}
