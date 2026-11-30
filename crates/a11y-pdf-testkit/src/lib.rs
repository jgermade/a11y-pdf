//! Builders for hand-written PDF test fixtures.
//!
//! Fixtures are written byte by byte so that tests control every detail of the file,
//! including deliberate defects (see [`corrupt`]).

/// How the cross-reference information is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XrefStyle {
    /// Classic `xref` table followed by a `trailer` dictionary.
    Table,
    /// Cross-reference stream (PDF 1.5+), written uncompressed.
    Stream,
}

/// Incrementally builds a PDF file from object bodies.
///
/// Object numbers start at 1 and are assigned in insertion order.
#[derive(Debug, Clone)]
pub struct PdfBuilder {
    version: String,
    objects: Vec<Option<Vec<u8>>>,
    trailer_entries: Vec<String>,
}

impl Default for PdfBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl PdfBuilder {
    /// Creates an empty PDF 1.7 builder.
    pub fn new() -> Self {
        Self {
            version: "1.7".to_string(),
            objects: Vec::new(),
            trailer_entries: Vec::new(),
        }
    }

    /// Sets the version written in the header (for example `"1.4"`).
    pub fn version(mut self, version: &str) -> Self {
        self.version = version.to_string();
        self
    }

    /// Reserves the next object number; its body is set later with [`PdfBuilder::set`].
    pub fn reserve(&mut self) -> u32 {
        self.objects.push(None);
        self.objects.len() as u32
    }

    /// Sets the body of a reserved object.
    pub fn set(&mut self, num: u32, body: impl AsRef<[u8]>) {
        self.objects[num as usize - 1] = Some(body.as_ref().to_vec());
    }

    /// Adds an object and returns its number.
    pub fn add(&mut self, body: impl AsRef<[u8]>) -> u32 {
        self.objects.push(Some(body.as_ref().to_vec()));
        self.objects.len() as u32
    }

    /// Adds a stream object. `dict_entries` must not contain `/Length`.
    pub fn add_stream(&mut self, dict_entries: &str, data: &[u8]) -> u32 {
        self.add(stream_body(dict_entries, data))
    }

    /// Adds an entry to the trailer dictionary, for example `"/Root 1 0 R"`.
    pub fn trailer(&mut self, entry: &str) {
        self.trailer_entries.push(entry.to_string());
    }

    /// Writes the file.
    pub fn build(&self, style: XrefStyle) -> Vec<u8> {
        let mut out = format!("%PDF-{}\n", self.version).into_bytes();
        // Binary comment with high bytes, as recommended by ISO 32000-1, 7.5.2.
        out.extend_from_slice(b"%\xE2\xE3\xCF\xD3\n");

        let mut offsets = Vec::with_capacity(self.objects.len());
        for (i, body) in self.objects.iter().enumerate() {
            let body = body
                .as_ref()
                .unwrap_or_else(|| panic!("object {} reserved but never set", i + 1));
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }

        let trailer = self.trailer_entries.join(" ");
        match style {
            XrefStyle::Table => {
                let xref_pos = out.len();
                out.extend_from_slice(format!("xref\n0 {}\n", offsets.len() + 1).as_bytes());
                out.extend_from_slice(b"0000000000 65535 f \n");
                for off in &offsets {
                    out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
                }
                out.extend_from_slice(
                    format!(
                        "trailer\n<< /Size {} {trailer} >>\nstartxref\n{xref_pos}\n%%EOF\n",
                        offsets.len() + 1
                    )
                    .as_bytes(),
                );
            }
            XrefStyle::Stream => {
                let xref_num = offsets.len() + 1;
                let xref_pos = out.len();
                // W [1 4 2]: type, offset, generation.
                let mut data = Vec::new();
                data.extend_from_slice(&[0, 0, 0, 0, 0, 0xFF, 0xFF]);
                for off in offsets.iter().chain(std::iter::once(&xref_pos)) {
                    data.push(1);
                    data.extend_from_slice(&(*off as u32).to_be_bytes());
                    data.extend_from_slice(&[0, 0]);
                }
                let dict = format!("/Type /XRef /Size {} /W [1 4 2] {trailer}", xref_num + 1);
                out.extend_from_slice(format!("{xref_num} 0 obj\n").as_bytes());
                out.extend_from_slice(&stream_body(&dict, &data));
                out.extend_from_slice(b"\nendobj\n");
                out.extend_from_slice(format!("startxref\n{xref_pos}\n%%EOF\n").as_bytes());
            }
        }
        out
    }
}

/// Body of a stream object with a correct `/Length`.
pub fn stream_body(dict_entries: &str, data: &[u8]) -> Vec<u8> {
    let mut v = format!("<< {dict_entries} /Length {} >>\nstream\n", data.len()).into_bytes();
    v.extend_from_slice(data);
    v.extend_from_slice(b"\nendstream");
    v
}

/// A small tagged document: catalog with `MarkInfo`, `Lang` and a structure tree
/// (`Document` > `H1`, `P`), one page with tagged text, an artifact, untagged text, and a
/// form XObject containing tagged text referenced through an `MCR`.
///
/// Object numbers: 1 catalog, 2 pages, 3 page, 4 page content, 5 `StructTreeRoot`,
/// 6 `Document`, 7 `H1`, 8 `P`, 9 font, 10 form XObject, 11 `ParentTree`, 12 `P` (form).
pub fn tagged_document(style: XrefStyle) -> Vec<u8> {
    let mut b = PdfBuilder::new();
    b.add("<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 5 0 R /MarkInfo << /Marked true >> /Lang (en-US) /ViewerPreferences << /DisplayDocTitle true >> >>");
    b.add("<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    b.add("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /StructParents 0 /Tabs /S /Resources << /Font << /F1 9 0 R >> /XObject << /Fm1 10 0 R >> >> >>");
    b.add_stream(
        "",
        b"BT /F1 18 Tf 50 780 Td\n\
/H1 <</MCID 0>> BDC (Title) Tj EMC\n\
0 -30 Td /P <</MCID 1>> BDC (Tagged paragraph) Tj EMC\n\
0 -30 Td (Untagged text) Tj\n\
0 -30 Td /Artifact BMC (Footer artifact) Tj EMC\n\
ET\n\
q 1 0 0 1 50 600 cm /Fm1 Do Q\n\
0 0 m 100 100 l S\n",
    );
    b.add("<< /Type /StructTreeRoot /K [6 0 R] /ParentTree 11 0 R /ParentTreeNextKey 2 /RoleMap << /Heading /H1 >> >>");
    b.add("<< /Type /StructElem /S /Document /P 5 0 R /K [7 0 R 8 0 R 12 0 R] >>");
    b.add("<< /Type /StructElem /S /H1 /P 6 0 R /Pg 3 0 R /K 0 /T (Title) >>");
    b.add("<< /Type /StructElem /S /P /P 6 0 R /Pg 3 0 R /K 1 /Lang (en) >>");
    b.add("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>");
    b.add_stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 300 50] /StructParents 1 /Resources << /Font << /F1 9 0 R >> >>",
        b"BT /F1 12 Tf 0 0 Td /P <</MCID 2>> BDC (Inside form) Tj EMC ET\n",
    );
    b.add("<< /Nums [0 [7 0 R 8 0 R] 1 [12 0 R]] >>");
    b.add("<< /Type /StructElem /S /P /P 6 0 R /Pg 3 0 R /K << /Type /MCR /Pg 3 0 R /Stm 10 0 R /MCID 2 >> /Alt (Form text) >>");
    b.trailer("/Root 1 0 R");
    b.build(style)
}

/// Helpers that introduce exactly one defect into a PDF built with [`PdfBuilder`].
pub mod corrupt {
    fn find_last(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack.windows(needle.len()).rposition(|w| w == needle)
    }

    fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack.windows(needle.len()).position(|w| w == needle)
    }

    /// Replaces the `startxref` value.
    pub fn startxref(pdf: &[u8], value: usize) -> Vec<u8> {
        let kw = find_last(pdf, b"startxref").expect("startxref") + b"startxref".len();
        let start = kw
            + pdf[kw..]
                .iter()
                .position(u8::is_ascii_digit)
                .expect("digits");
        let end = start
            + pdf[start..]
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count();
        [&pdf[..start], value.to_string().as_bytes(), &pdf[end..]].concat()
    }

    /// Adds `delta` to every in-use entry offset of a classic xref table.
    pub fn shift_xref_offsets(pdf: &[u8], delta: i64) -> Vec<u8> {
        // "\nxref\n": the keyword at the start of a line, not the end of "startxref".
        let xref = find_last(pdf, b"\nxref\n").expect("xref table") + 1;
        let trailer = xref + find(&pdf[xref..], b"trailer").expect("trailer");
        let mut table = String::from_utf8(pdf[xref..trailer].to_vec()).expect("ascii table");
        table = table
            .lines()
            .map(|line| {
                if line.len() == 19 && line.ends_with(" n ") {
                    let off: i64 = line[..10].parse().expect("offset");
                    format!("{:010}{}", off + delta, &line[10..])
                } else {
                    line.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        [&pdf[..xref], table.as_bytes(), &pdf[trailer..]].concat()
    }

    /// Changes the first direct `/Length` value to `value`, zero-padded to the original
    /// width so that every offset in the file stays valid.
    pub fn first_stream_length(pdf: &[u8], value: usize) -> Vec<u8> {
        let kw = find(pdf, b"/Length ").expect("/Length") + b"/Length ".len();
        let end = kw + pdf[kw..].iter().take_while(|b| b.is_ascii_digit()).count();
        let width = end - kw;
        let digits = format!("{value:0width$}");
        assert_eq!(
            digits.len(),
            width,
            "value has more digits than the original length"
        );
        [&pdf[..kw], digits.as_bytes(), &pdf[end..]].concat()
    }

    /// Cuts the file just before its last `xref` keyword (no table, trailer or EOF).
    pub fn truncate_before_xref(pdf: &[u8]) -> Vec<u8> {
        let xref = find_last(pdf, b"\nxref\n").expect("xref") + 1;
        pdf[..xref].to_vec()
    }

    /// Removes the final `%%EOF` marker.
    pub fn remove_eof(pdf: &[u8]) -> Vec<u8> {
        let eof = find_last(pdf, b"%%EOF").expect("%%EOF");
        [&pdf[..eof], &pdf[eof + 5..]].concat()
    }

    /// Inserts `junk` before the header.
    pub fn prefix(pdf: &[u8], junk: &[u8]) -> Vec<u8> {
        [junk, pdf].concat()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_offsets_point_at_objects() {
        let pdf = tagged_document(XrefStyle::Table);
        assert!(pdf.starts_with(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n"));
        let text = String::from_utf8_lossy(&pdf);
        let xref = text.rfind("\nxref\n").unwrap();
        for (i, line) in text[xref..]
            .lines()
            .filter(|l| l.len() == 19 && l.ends_with(" n "))
            .enumerate()
        {
            let off: usize = line[..10].parse().unwrap();
            let expected = format!("{} 0 obj", i + 1);
            assert_eq!(&pdf[off..off + expected.len()], expected.as_bytes());
        }
    }

    #[test]
    fn corruptions_change_the_file() {
        let pdf = tagged_document(XrefStyle::Table);
        assert_ne!(corrupt::startxref(&pdf, 12345), pdf);
        assert_ne!(corrupt::shift_xref_offsets(&pdf, 7), pdf);
        assert_ne!(corrupt::first_stream_length(&pdf, 10), pdf);
        assert!(corrupt::truncate_before_xref(&pdf).len() < pdf.len());
        assert!(!corrupt::remove_eof(&pdf).ends_with(b"%%EOF\n"));
    }
}
