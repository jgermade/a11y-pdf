//! File-structure validation over the raw bytes (ISO 32000-1, 7.5).
//!
//! `hayro` silently repairs damaged files. A checker must report the damage, so this
//! module re-reads the file structure itself: header, `%%EOF`, `startxref`, every
//! cross-reference section of the `/Prev` chain (tables and streams), the offset of every
//! in-use object, and the `/Length` of every stream.

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};

use hayro_syntax::Pdf;
use hayro_syntax::object::{FromBytes, Name, Stream};

use crate::diagnostic::{Diagnostic, DiagnosticCode as Code};
use crate::lexer::{Lexer, Token, Value, get, is_whitespace};
use crate::objref::ObjRef;

/// Kind of a cross-reference section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XrefKind {
    /// Classic `xref` table with a `trailer` dictionary.
    Table,
    /// Cross-reference stream.
    Stream,
}

/// A cross-reference section found in the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XrefSection {
    /// Byte offset of the section.
    pub offset: usize,
    /// Table or stream.
    pub kind: XrefKind,
}

/// Values of the trailer, merged from the newest section to the oldest.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrailerInfo {
    /// `/Root`.
    pub root: Option<ObjRef>,
    /// `/Info`.
    pub info: Option<ObjRef>,
    /// `/Encrypt`.
    pub encrypt: Option<ObjRef>,
    /// Whether `/ID` is present.
    pub has_id: bool,
    /// `/Size`.
    pub size: Option<i64>,
}

/// Result of the file-structure validation.
#[derive(Debug, Clone, Default)]
pub struct SyntaxReport {
    /// Version from the header, for example `"1.7"`.
    pub header_version: Option<String>,
    /// Cross-reference sections, newest first.
    pub sections: Vec<XrefSection>,
    /// Merged trailer values.
    pub trailer: TrailerInfo,
    /// Number of in-use objects stored directly in the file.
    pub direct_objects: usize,
    /// Number of objects stored in object streams.
    pub compressed_objects: usize,
    /// Problems found.
    pub diagnostics: Vec<Diagnostic>,
}

const HEADER_WINDOW: usize = 1024;
const EOF_WINDOW: usize = 1024;

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn rfind(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).rposition(|w| w == needle)
}

fn value_ref(v: Option<Value<'_>>) -> Option<ObjRef> {
    match v? {
        Value::Ref(n, g) => Some(ObjRef::new(n, g)),
        _ => None,
    }
}

fn value_int(v: Option<Value<'_>>) -> Option<i64> {
    match v? {
        Value::Int(n) => Some(n),
        _ => None,
    }
}

fn offset_of(n: i64) -> Option<usize> {
    usize::try_from(n).ok()
}

/// Validates the file structure. `pdf` is used to decode cross-reference streams and to
/// resolve indirect `/Length` values; without it those checks are skipped.
pub fn validate(data: &[u8], pdf: Option<&Pdf>) -> SyntaxReport {
    let mut v = Validator {
        data,
        pdf,
        report: SyntaxReport::default(),
        entries: BTreeMap::new(),
        compressed: BTreeSet::new(),
    };
    v.header();
    v.eof();
    if let Some(start) = v.startxref() {
        v.walk_sections(start);
        v.check_objects();
    }
    v.report.direct_objects = v.entries.len();
    v.report.compressed_objects = v.compressed.len();
    v.report
}

struct Validator<'d, 'p> {
    data: &'d [u8],
    pdf: Option<&'p Pdf>,
    report: SyntaxReport,
    /// In-use objects stored directly: number → (offset, generation). Newest wins.
    entries: BTreeMap<u32, (usize, u16)>,
    compressed: BTreeSet<u32>,
}

impl Validator<'_, '_> {
    fn diag(&mut self, d: Diagnostic) {
        self.report.diagnostics.push(d);
    }

    fn header(&mut self) {
        let window = &self.data[..self.data.len().min(HEADER_WINDOW)];
        match find(window, b"%PDF-") {
            Some(pos) => {
                let version: String = self.data[pos + 5..]
                    .iter()
                    .take_while(|b| b.is_ascii_digit() || **b == b'.')
                    .map(|&b| char::from(b))
                    .collect();
                self.report.header_version = (!version.is_empty()).then_some(version);
                if pos != 0 {
                    self.diag(
                        Diagnostic::new(
                            Code::HeaderOffset,
                            format!("the %PDF header starts at byte {pos}, not at byte 0"),
                        )
                        .at(pos),
                    );
                }
            }
            None => self.diag(Diagnostic::new(
                Code::HeaderMissing,
                "no %PDF-x.y header in the first 1024 bytes",
            )),
        }
    }

    fn eof(&mut self) {
        let tail = &self.data[self.data.len().saturating_sub(EOF_WINDOW)..];
        if rfind(tail, b"%%EOF").is_none() {
            self.diag(Diagnostic::new(
                Code::EofMissing,
                "no %%EOF marker in the last 1024 bytes",
            ));
        }
    }

    fn startxref(&mut self) -> Option<usize> {
        let Some(kw) = rfind(self.data, b"startxref") else {
            self.diag(Diagnostic::new(
                Code::StartxrefMissing,
                "no startxref keyword",
            ));
            return None;
        };
        let mut lx = Lexer::new(self.data, kw + b"startxref".len());
        match lx.next_token() {
            Some(Token::Int(n)) if offset_of(n).is_some() => offset_of(n),
            _ => {
                self.diag(
                    Diagnostic::new(
                        Code::StartxrefInvalid,
                        "startxref is not followed by an offset",
                    )
                    .at(kw),
                );
                None
            }
        }
    }

    fn walk_sections(&mut self, start: usize) {
        let mut queue = VecDeque::from([(start, true)]);
        let mut visited = HashSet::new();
        while let Some((offset, from_startxref)) = queue.pop_front() {
            if !visited.insert(offset) {
                self.diag(
                    Diagnostic::new(
                        Code::XrefInvalid,
                        format!("the /Prev chain loops back to offset {offset}"),
                    )
                    .at(offset),
                );
                continue;
            }
            let code = if from_startxref {
                Code::StartxrefInvalid
            } else {
                Code::XrefInvalid
            };
            let next = if self.data[offset.min(self.data.len())..].starts_with(b"xref") {
                self.table_section(offset)
            } else if Lexer::new(self.data, offset).read_obj_header().is_some()
                && !self.data.get(offset).is_some_and(|b| is_whitespace(*b))
            {
                self.stream_section(offset)
            } else {
                self.diag(
                    Diagnostic::new(
                        code,
                        format!("no cross-reference section at offset {offset}"),
                    )
                    .at(offset),
                );
                continue;
            };
            match next {
                Ok(more) => queue.extend(more.into_iter().map(|o| (o, false))),
                Err(message) => self.diag(Diagnostic::new(code, message).at(offset)),
            }
        }
    }

    /// Parses a classic table; returns the offsets of further sections to read.
    fn table_section(&mut self, offset: usize) -> Result<Vec<usize>, String> {
        let mut lx = Lexer::new(self.data, offset + 4);
        let mut section_entries = Vec::new();
        loop {
            if lx.at_keyword(b"trailer") {
                break;
            }
            let (Some(Token::Int(first)), Some(Token::Int(count))) =
                (lx.next_token(), lx.next_token())
            else {
                return Err("malformed xref subsection header".into());
            };
            for i in 0..count.max(0) {
                let (
                    Some(Token::Int(off)),
                    Some(Token::Int(generation)),
                    Some(Token::Keyword(kind)),
                ) = (lx.next_token(), lx.next_token(), lx.next_token())
                else {
                    return Err(format!(
                        "malformed xref entry {} in subsection {first}",
                        first + i
                    ));
                };
                if kind == b"n" {
                    let num = u32::try_from(first + i).map_err(|_| "object number out of range")?;
                    let off = offset_of(off).ok_or("negative offset in xref entry")?;
                    section_entries.push((num, off, u16::try_from(generation).unwrap_or(u16::MAX)));
                } else if kind != b"f" {
                    return Err(format!(
                        "xref entry {} has type other than n or f",
                        first + i
                    ));
                }
            }
        }
        let mut lx = Lexer::new(self.data, lx.pos() + b"trailer".len());
        if lx.next_token() != Some(Token::DictStart) {
            return Err("trailer keyword not followed by a dictionary".into());
        }
        let dict = lx.read_dict().ok_or("malformed trailer dictionary")?;
        for (num, off, generation) in section_entries {
            self.entries.entry(num).or_insert((off, generation));
        }
        self.report.sections.push(XrefSection {
            offset,
            kind: XrefKind::Table,
        });
        let t = &mut self.report.trailer;
        t.root = t.root.or(value_ref(get(&dict, b"Root")));
        t.info = t.info.or(value_ref(get(&dict, b"Info")));
        t.encrypt = t.encrypt.or(value_ref(get(&dict, b"Encrypt")));
        t.has_id |= get(&dict, b"ID").is_some();
        t.size = t.size.or(value_int(get(&dict, b"Size")));
        // Hybrid files: the /XRefStm section takes precedence over /Prev.
        Ok([b"XRefStm".as_slice(), b"Prev"]
            .iter()
            .filter_map(|k| value_int(get(&dict, k)).and_then(offset_of))
            .collect())
    }

    /// Parses a cross-reference stream; returns the offsets of further sections to read.
    ///
    /// The stream is read directly at its offset: a cross-reference stream is often not
    /// listed in its own `/Index`, so it cannot always be resolved by object number.
    fn stream_section(&mut self, offset: usize) -> Result<Vec<usize>, String> {
        let mut lx = Lexer::new(self.data, offset);
        let (num, generation) = lx.read_obj_header().ok_or("malformed object header")?;
        // `from_bytes` expects the dictionary to start immediately.
        lx.skip_ws();
        let stream = Stream::from_bytes(&self.data[lx.pos()..]).ok_or_else(|| {
            format!("object {num} {generation} at offset {offset} is not a stream")
        })?;
        let dict = stream.dict();
        if dict.get::<Name<'_>>(b"Type").as_deref() != Some(b"XRef".as_slice()) {
            return Err(format!(
                "object {num} {generation} is not a cross-reference stream"
            ));
        }
        let w: Vec<u32> = dict.get(b"W").ok_or("cross-reference stream without /W")?;
        if w.len() != 3 || w.iter().any(|&x| x > 8) {
            return Err(
                "cross-reference stream /W must have three widths of at most 8 bytes".into(),
            );
        }
        let size: i64 = dict
            .get(b"Size")
            .ok_or("cross-reference stream without /Size")?;
        let index: Vec<i64> = dict.get(b"Index").unwrap_or_else(|| vec![0, size]);
        let decoded = stream
            .decoded()
            .map_err(|_| "cross-reference stream data cannot be decoded".to_string())?;
        let row = (w[0] + w[1] + w[2]) as usize;
        let field = |bytes: &[u8]| bytes.iter().fold(0u64, |acc, &b| (acc << 8) | u64::from(b));
        let mut rows = decoded.chunks_exact(row.max(1));
        for pair in index.chunks(2) {
            let [first, count] = pair else {
                return Err("cross-reference stream /Index has an odd length".into());
            };
            for i in 0..(*count).max(0) {
                let r = rows
                    .next()
                    .ok_or("cross-reference stream data is shorter than /Index")?;
                let (a, rest) = r.split_at(w[0] as usize);
                let (b, c) = rest.split_at(w[1] as usize);
                let kind = if w[0] == 0 { 1 } else { field(a) };
                let objnum = u32::try_from(first + i).map_err(|_| "object number out of range")?;
                match kind {
                    1 => {
                        let off = usize::try_from(field(b)).map_err(|_| "offset out of range")?;
                        let g = u16::try_from(field(c)).unwrap_or(u16::MAX);
                        self.entries.entry(objnum).or_insert((off, g));
                    }
                    2 => {
                        self.compressed.insert(objnum);
                    }
                    _ => {}
                }
            }
        }
        self.report.sections.push(XrefSection {
            offset,
            kind: XrefKind::Stream,
        });
        let t = &mut self.report.trailer;
        t.root = t.root.or(dict.get_ref(b"Root").map(ObjRef::from));
        t.info = t.info.or(dict.get_ref(b"Info").map(ObjRef::from));
        t.encrypt = t.encrypt.or(dict.get_ref(b"Encrypt").map(ObjRef::from));
        t.has_id |= dict.contains_key(b"ID");
        t.size = t.size.or(Some(size));
        Ok(dict
            .get::<i64>(b"Prev")
            .and_then(offset_of)
            .into_iter()
            .collect())
    }

    fn check_objects(&mut self) {
        let entries: Vec<_> = self.entries.iter().map(|(&n, &e)| (n, e)).collect();
        for (num, (offset, generation)) in entries {
            if num == 0 {
                continue;
            }
            let obj = ObjRef::new(num, generation);
            let mut lx = Lexer::new(self.data, offset);
            let header_ok = !self.data.get(offset).is_some_and(|b| is_whitespace(*b))
                && lx.read_obj_header() == Some((num, generation));
            if !header_ok {
                self.diag(
                    Diagnostic::new(
                        Code::XrefOffset,
                        format!("the xref entry of object {obj} points to offset {offset}, where the object does not start"),
                    )
                    .at(offset)
                    .object(obj),
                );
                continue;
            }
            self.check_stream_length(obj, lx);
        }
    }

    fn check_stream_length(&mut self, obj: ObjRef, mut lx: Lexer<'_>) {
        if lx.next_token() != Some(Token::DictStart) {
            return;
        }
        let Some(dict) = lx.read_dict() else { return };
        if lx.next_token() != Some(Token::Keyword(b"stream")) {
            return;
        }
        let mut start = lx.pos();
        if self.data[start..].starts_with(b"\r\n") {
            start += 2;
        } else if self.data[start..].starts_with(b"\n") || self.data[start..].starts_with(b"\r") {
            start += 1;
        }
        let declared = match get(&dict, b"Length") {
            Some(Value::Int(n)) => offset_of(n),
            Some(Value::Ref(n, g)) => self.resolve_int(ObjRef::new(n, g)).and_then(offset_of),
            _ => None,
        };
        let Some(declared) = declared else { return };
        let end = start.saturating_add(declared);
        let ok = end <= self.data.len() && {
            let after = &self.data[end..];
            let after = after
                .strip_prefix(b"\r\n")
                .or_else(|| after.strip_prefix(b"\n"))
                .or_else(|| after.strip_prefix(b"\r"))
                .unwrap_or(after);
            after.starts_with(b"endstream")
        };
        if !ok {
            let actual = find(&self.data[start..], b"endstream").map(|p| {
                let mut len = p;
                let data = &self.data[start..start + p];
                if data.ends_with(b"\r\n") {
                    len -= 2;
                } else if data.ends_with(b"\n") || data.ends_with(b"\r") {
                    len -= 1;
                }
                len
            });
            let found = actual.map_or("no endstream keyword was found".to_string(), |a| {
                format!("the data before endstream is {a} bytes long")
            });
            self.diag(
                Diagnostic::new(
                    Code::StreamLength,
                    format!("stream {obj} declares /Length {declared}, but {found}"),
                )
                .at(start)
                .object(obj),
            );
        }
    }

    /// Resolves an indirect integer (used for `/Length N G R`).
    fn resolve_int(&self, r: ObjRef) -> Option<i64> {
        if let Some(pdf) = self.pdf {
            return pdf.xref().get::<i64>(r.to_hayro());
        }
        let &(offset, _) = self.entries.get(&r.num)?;
        let mut lx = Lexer::new(self.data, offset);
        lx.read_obj_header()?;
        match lx.next_token()? {
            Token::Int(n) => Some(n),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use a11y_pdf_testkit::{XrefStyle, corrupt, tagged_document};

    use super::*;
    use crate::diagnostic::DiagnosticCode;

    fn codes(data: &[u8]) -> Vec<DiagnosticCode> {
        let pdf = Pdf::new(data.to_vec()).ok();
        validate(data, pdf.as_ref())
            .diagnostics
            .iter()
            .map(|d| d.code)
            .collect()
    }

    #[test]
    fn valid_files_have_no_diagnostics() {
        for style in [XrefStyle::Table, XrefStyle::Stream] {
            let data = tagged_document(style);
            let pdf = Pdf::new(data.clone()).unwrap();
            let r = validate(&data, Some(&pdf));
            assert_eq!(r.diagnostics, vec![], "{style:?}");
            assert_eq!(r.header_version.as_deref(), Some("1.7"));
            assert_eq!(r.trailer.root, Some(ObjRef::new(1, 0)));
            assert_eq!(
                r.direct_objects,
                if style == XrefStyle::Table { 12 } else { 13 }
            );
            assert_eq!(r.sections.len(), 1);
        }
    }

    #[test]
    fn reports_each_defect() {
        let ok = tagged_document(XrefStyle::Table);
        assert_eq!(
            codes(&corrupt::startxref(&ok, 12345)),
            vec![DiagnosticCode::StartxrefInvalid]
        );
        let shifted = codes(&corrupt::shift_xref_offsets(&ok, 7));
        assert_eq!(shifted.len(), 12);
        assert!(shifted.iter().all(|c| *c == DiagnosticCode::XrefOffset));
        assert_eq!(
            codes(&corrupt::first_stream_length(&ok, 10)),
            vec![DiagnosticCode::StreamLength]
        );
        assert_eq!(
            codes(&corrupt::truncate_before_xref(&ok)),
            vec![DiagnosticCode::EofMissing, DiagnosticCode::StartxrefMissing]
        );
        assert_eq!(
            codes(&corrupt::remove_eof(&ok)),
            vec![DiagnosticCode::EofMissing]
        );
        assert!(codes(&corrupt::prefix(&ok, b"junk\n")).contains(&DiagnosticCode::HeaderOffset));
    }

    #[test]
    fn stream_length_message_gives_actual_length() {
        let ok = tagged_document(XrefStyle::Table);
        let bad = corrupt::first_stream_length(&ok, 10);
        let r = validate(&bad, None);
        let d = &r.diagnostics[0];
        assert_eq!(d.object, Some(ObjRef::new(4, 0)));
        assert!(d.message.contains("/Length 10"), "{}", d.message);
        assert!(d.message.contains("bytes long"), "{}", d.message);
    }

    #[test]
    fn garbage_never_panics() {
        let ok = tagged_document(XrefStyle::Stream);
        for cut in (0..ok.len()).step_by(37) {
            let _ = validate(&ok[..cut], None);
            let _ = validate(&ok[cut..], None);
        }
        let _ = validate(b"", None);
        let _ = validate(b"startxref 0", None);
        let _ = validate(b"xref\n0 99999999999\ntrailer<<>>startxref 0", None);
    }
}
