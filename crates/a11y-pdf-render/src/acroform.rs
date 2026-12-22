//! Fillable form fields, written over the PDF that `krilla` produced.
//!
//! `krilla` 0.8.2 has no form fields. While painting, each field leaves a link annotation
//! to a marker URL ([`marker`]) in its place, inside a `Form` structure element: `krilla`
//! then writes the page's annotation list, the object reference in the structure tree and
//! the parent tree entry. Afterwards [`write_fields`] replaces those annotations with
//! widgets, and adds the interactive form with its font.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::io::Write as _;

use skrifa::instance::{LocationRef, Size};
use skrifa::{FontRef, GlyphId, MetadataProvider};

use crate::dom::NodeId;
use crate::forms::{ControlKind, Segment, shapes};
use crate::style::values::Rgba;

/// The URL scheme of the annotations that stand for fields.
pub(crate) const MARKER: &str = "a11y-pdf-field:";

/// The URL of the annotation that stands for field `index`.
pub(crate) fn marker(index: usize) -> String {
    format!("{MARKER}{index}")
}

/// What a field holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FieldKind {
    Text {
        value: String,
        multiline: bool,
        password: bool,
        max_length: Option<u32>,
    },
    Checkbox {
        value: String,
        checked: bool,
    },
    Radio {
        value: String,
        checked: bool,
        /// The form and the name its group shares; `None` when it is on its own.
        group: Option<(Option<NodeId>, String)>,
        /// The label of the group.
        group_label: Option<String>,
    },
    Choice {
        /// Value and text of each option.
        options: Vec<(String, String)>,
        selected: Vec<usize>,
        list: bool,
        multiple: bool,
    },
}

/// Text or a highlight drawn in a field, from the top-left corner of its rectangle, in
/// points.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Mark {
    Text { x: f32, baseline: f32, text: String },
    Highlight { x: f32, y: f32, w: f32, h: f32 },
}

/// A field, as painted.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Field {
    pub kind: FieldKind,
    /// The `name` of the control, or its `id`.
    pub name: Option<String>,
    /// Its label, for assistive technology.
    pub label: Option<String>,
    pub read_only: bool,
    pub required: bool,
    /// Its size and that of its text, in points.
    pub width: f32,
    pub height: f32,
    pub font_size: f32,
    pub color: Rgba,
    /// 0 left, 1 center, 2 right.
    pub align: u8,
    /// Its text, for the kinds that have any.
    pub marks: Vec<Mark>,
}

/// The characters of `WinAnsiEncoding` from 0x80 to 0x9F (0: not used).
const WIN_ANSI: [u16; 32] = [
    0x20AC, 0, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039,
    0x0152, 0, 0x017D, 0, 0, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC,
    0x2122, 0x0161, 0x203A, 0x0153, 0, 0x017E, 0x0178,
];

/// The character of a code of `WinAnsiEncoding`.
fn win_ansi_char(code: u8) -> Option<char> {
    match code {
        0x20..=0x7E | 0xA0..=0xFF => Some(char::from(code)),
        0x80..=0x9F => {
            char::from_u32(u32::from(WIN_ANSI[usize::from(code - 0x80)])).filter(|&c| c != '\0')
        }
        _ => None,
    }
}

/// The code of a character in `WinAnsiEncoding`.
fn win_ansi_code(c: char) -> Option<u8> {
    match c {
        ' '..='~' | '\u{A0}'..='\u{FF}' => u8::try_from(u32::from(c)).ok(),
        _ => {
            let unit = u16::try_from(u32::from(c)).ok().filter(|&u| u != 0)?;
            let i = WIN_ANSI.iter().position(|&w| w == unit)?;
            u8::try_from(0x80 + i).ok()
        }
    }
}

/// The font of the fields, for their text and for what is typed: embedded with the 218
/// characters of `WinAnsiEncoding`, the most a simple font can have.
#[derive(Debug, Clone)]
pub struct FormFont {
    /// The subset, a TrueType font.
    file: Vec<u8>,
    name: String,
    /// The advance of each code from 32, in thousandths of the font size.
    widths: Vec<f32>,
    /// The codes the font has a glyph for.
    codes: HashSet<u8>,
    bbox: [f32; 4],
    ascent: f32,
    descent: f32,
    cap_height: f32,
}

impl FormFont {
    /// Subsets a TrueType font; `None` for other formats.
    pub(crate) fn new(data: &[u8], index: u32) -> Option<Self> {
        let font = FontRef::from_index(data, index).ok()?;
        let charmap = font.charmap();
        let metrics = font.metrics(Size::unscaled(), LocationRef::default());
        let advances = font.glyph_metrics(Size::unscaled(), LocationRef::default());
        let scale = 1000.0 / f32::from(metrics.units_per_em.max(1));
        let mut mapper = subsetter::GlyphRemapper::new();
        let mut map = BTreeMap::new();
        let mut codes = HashSet::new();
        let mut widths = Vec::new();
        for code in 32..=255u8 {
            let glyph = win_ansi_char(code).and_then(|c| {
                let id = u16::try_from(charmap.map(c)?.to_u32()).ok()?;
                map.insert(u16::try_from(u32::from(c)).ok()?, mapper.remap(id));
                codes.insert(code);
                Some(id)
            });
            let advance = advances.advance_width(GlyphId::from(glyph.unwrap_or(0)));
            widths.push(advance.unwrap_or(0.0) * scale);
        }
        let subset = subsetter::subset(data, index, &mapper).ok()?;
        let file = with_cmap(&subset, &map)?;
        let name: String = font
            .localized_strings(skrifa::string::StringId::POSTSCRIPT_NAME)
            .english_or_first()
            .map(|s| s.chars().filter(char::is_ascii_alphanumeric).collect())
            .filter(|s: &String| !s.is_empty())
            .unwrap_or_else(|| "Font".to_owned());
        let b = metrics.bounds.unwrap_or_default();
        Some(Self {
            file,
            name,
            widths,
            codes,
            bbox: [b.x_min, b.y_min, b.x_max, b.y_max].map(|v| v * scale),
            ascent: metrics.ascent * scale,
            descent: metrics.descent * scale,
            cap_height: metrics.cap_height.unwrap_or(metrics.ascent) * scale,
        })
    }

    /// Whether the font can show a text (line breaks aside).
    pub(crate) fn can_show(&self, text: &str) -> bool {
        text.chars()
            .filter(|c| !matches!(c, '\n' | '\r' | '\t'))
            .all(|c| win_ansi_code(c).is_some_and(|b| self.codes.contains(&b)))
    }

    /// The text as a string operand.
    fn encode(&self, text: &str) -> String {
        let bytes: Vec<u8> = text.chars().filter_map(win_ansi_code).collect();
        hex(&bytes)
    }

    /// Its objects: the font, its descriptor and its file.
    fn objects(&self, id: usize) -> [Vec<u8>; 3] {
        let widths: Vec<String> = self.widths.iter().map(|w| number(*w)).collect();
        let font = format!(
            "<</Type/Font/Subtype/TrueType/BaseFont/AAAAAA+{}/FirstChar 32/LastChar 255\
             /Widths[{}]/Encoding/WinAnsiEncoding/FontDescriptor {} 0 R>>",
            self.name,
            widths.join(" "),
            id + 1,
        );
        let descriptor = format!(
            "<</Type/FontDescriptor/FontName/AAAAAA+{}/Flags 32/FontBBox[{}]/ItalicAngle 0\
             /Ascent {}/Descent {}/CapHeight {}/StemV 80/FontFile2 {} 0 R>>",
            self.name,
            self.bbox.map(number).join(" "),
            number(self.ascent),
            number(self.descent),
            number(self.cap_height),
            id + 2,
        );
        let file = stream(&format!("/Length1 {}", self.file.len()), &self.file);
        [font.into_bytes(), descriptor.into_bytes(), file]
    }
}

/// Adds a Unicode `cmap` table to a TrueType font without one: simple fonts need it, and
/// the subsetter leaves it out. `None` when the data is not a TrueType font.
fn with_cmap(font: &[u8], map: &BTreeMap<u16, u16>) -> Option<Vec<u8>> {
    let u16_at = |at: usize| Some(u16::from_be_bytes(font.get(at..at + 2)?.try_into().ok()?));
    let u32_at = |at: usize| Some(u32::from_be_bytes(font.get(at..at + 4)?.try_into().ok()?));
    let mut tables: BTreeMap<[u8; 4], Vec<u8>> = BTreeMap::new();
    for i in 0..usize::from(u16_at(4)?) {
        let record = 12 + 16 * i;
        let tag: [u8; 4] = font.get(record..record + 4)?.try_into().ok()?;
        let offset = u32_at(record + 8)? as usize;
        let length = u32_at(record + 12)? as usize;
        tables.insert(tag, font.get(offset..offset.checked_add(length)?)?.to_vec());
    }
    if !tables.contains_key(b"glyf") {
        return None;
    }
    // Format 4 (segments), one segment for each character, and the last one it requires.
    let segments = u16::try_from(map.len() + 1).ok()?;
    let log = segments.ilog2() as u16;
    let range = 2 * (1u16 << log);
    let mut sub: Vec<u16> = vec![
        4,
        16 + 8 * segments,
        0,
        2 * segments,
        range,
        log,
        2 * segments - range,
    ];
    sub.extend(map.keys().copied().chain([0xFFFF])); // Last characters.
    sub.push(0);
    sub.extend(map.keys().copied().chain([0xFFFF])); // First characters.
    sub.extend(map.iter().map(|(c, g)| g.wrapping_sub(*c)).chain([1])); // Deltas.
    sub.extend(std::iter::repeat_n(0, usize::from(segments))); // No glyph arrays.
    // One subtable, for Windows Unicode, 12 bytes from the start.
    let cmap = [0, 1, 3, 1, 0, 12].into_iter().chain(sub);
    tables.insert(*b"cmap", cmap.flat_map(u16::to_be_bytes).collect());
    if let Some(head) = tables.get_mut(b"head") {
        head.get_mut(8..12)?.fill(0); // The checksum of the font, set below.
    }

    let checksum = |data: &[u8]| {
        data.chunks(4).fold(0u32, |sum, c| {
            let mut word = [0; 4];
            word[..c.len()].copy_from_slice(c);
            sum.wrapping_add(u32::from_be_bytes(word))
        })
    };
    let count = u16::try_from(tables.len()).ok()?;
    let log = count.ilog2() as u16;
    let range = 16 * (1u16 << log);
    let mut out = font.get(..4)?.to_vec();
    for v in [count, range, log, 16 * count - range] {
        out.extend(v.to_be_bytes());
    }
    let mut offset = 12 + 16 * tables.len();
    let mut head_at = None;
    for (tag, data) in &tables {
        if tag == b"head" {
            head_at = Some(offset);
        }
        out.extend(tag);
        for v in [
            checksum(data),
            u32::try_from(offset).ok()?,
            u32::try_from(data.len()).ok()?,
        ] {
            out.extend(v.to_be_bytes());
        }
        offset += data.len().next_multiple_of(4);
    }
    for data in tables.values() {
        out.extend(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    if let Some(at) = head_at {
        let adjustment = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
        out.get_mut(at + 8..at + 12)?
            .copy_from_slice(&adjustment.to_be_bytes());
    }
    Some(out)
}

/// A number, without exponent and without needless digits.
fn number(v: f32) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" { "0" } else { s }.to_owned()
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::from("<");
    for b in bytes {
        let _ = write!(out, "{b:02X}");
    }
    out.push('>');
    out
}

/// A text string: UTF-16 in hexadecimal, or the text itself when it is plain.
fn text_string(s: &str) -> String {
    let plain = |c: char| (' '..='~').contains(&c) && !matches!(c, '(' | ')' | '\\');
    if s.chars().all(plain) {
        return format!("({s})");
    }
    let mut bytes = vec![0xFE, 0xFF];
    bytes.extend(s.encode_utf16().flat_map(u16::to_be_bytes));
    hex(&bytes)
}

/// A name object.
fn name_object(s: &str) -> String {
    let mut out = String::from("/");
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "#{b:02X}");
        }
    }
    out
}

fn color_operands(c: Rgba) -> String {
    [c.r, c.g, c.b]
        .map(|v| number(f32::from(v) / 255.0))
        .join(" ")
}

/// A compressed stream with more dictionary entries.
fn stream(entries: &str, data: &[u8]) -> Vec<u8> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    // (Writing to memory does not fail.)
    let _ = z.write_all(data);
    let data = z.finish().unwrap_or_default();
    let mut out = format!(
        "<<{entries}/Filter/FlateDecode/Length {}>>\nstream\n",
        data.len()
    )
    .into_bytes();
    out.extend(data);
    out.extend(b"\nendstream");
    out
}

/// The objects of a file `krilla` wrote: classic cross-reference table, no object streams.
struct File {
    /// The content of each object, by number (`None`: a free entry).
    objects: Vec<Option<Vec<u8>>>,
    /// What comes before the first object.
    header: Vec<u8>,
    trailer: String,
}

fn find(data: &[u8], what: &[u8]) -> Option<usize> {
    data.windows(what.len()).position(|w| w == what)
}

/// The integer after `key`.
fn integer_after(data: &[u8], key: &[u8]) -> Option<usize> {
    let rest = &data[find(data, key)? + key.len()..];
    let digits: String = rest
        .iter()
        .skip_while(|b| **b == b' ')
        .take_while(|b| b.is_ascii_digit())
        .map(|&b| char::from(b))
        .collect();
    digits.parse().ok()
}

impl File {
    fn read(pdf: &[u8]) -> Option<Self> {
        let tail = pdf.len().saturating_sub(64);
        let xref = integer_after(&pdf[tail..], b"startxref\n")?;
        let table = pdf.get(xref..)?;
        let end = table.windows(8).rposition(|w| w == b"trailer\n")?;
        let lines: Vec<&str> = std::str::from_utf8(&table[..end]).ok()?.lines().collect();
        let count: usize = lines.get(1)?.strip_prefix("0 ")?.trim().parse().ok()?;
        if lines.first()?.trim() != "xref" || lines.len() != count + 2 {
            return None;
        }
        let mut offsets = Vec::new();
        for (id, line) in lines[2..].iter().enumerate() {
            if line.trim_end().ends_with('n') {
                offsets.push((line.get(..10)?.parse::<usize>().ok()?, id));
            }
        }
        offsets.sort_unstable();
        let mut objects = vec![None; count];
        for (i, &(start, id)) in offsets.iter().enumerate() {
            let end = offsets.get(i + 1).map_or(xref, |o| o.0);
            let body = pdf.get(start..end)?;
            let body = body.strip_prefix(format!("{id} 0 obj\n").as_bytes())?;
            let end = body.windows(6).rposition(|w| w == b"endobj")?;
            objects[id] = Some(body[..end].trim_ascii_end().to_vec());
        }
        let trailer = std::str::from_utf8(&table[end + 8..]).ok()?;
        Some(Self {
            objects,
            header: pdf.get(..offsets.first()?.0)?.to_vec(),
            trailer: trailer[..trailer.find("startxref")?].trim_end().to_owned(),
        })
    }

    fn add(&mut self, object: impl Into<Vec<u8>>) -> usize {
        self.objects.push(Some(object.into()));
        self.objects.len() - 1
    }

    fn write(self) -> Option<Vec<u8>> {
        let mut out = self.header;
        let mut table = format!("xref\n0 {}\n", self.objects.len());
        // Free entries are a list, and each holds the number of the next.
        let free = |from: usize| {
            (from..self.objects.len())
                .find(|&i| i > 0 && self.objects[i].is_none())
                .unwrap_or(0)
        };
        for (id, object) in self.objects.iter().enumerate() {
            match object {
                Some(object) => {
                    let _ = write!(table, "{:010} 00000 n\r\n", out.len());
                    out.extend(format!("{id} 0 obj\n").as_bytes());
                    out.extend(object);
                    out.extend(b"\nendobj\n\n");
                }
                None => {
                    let generation = if id == 0 { 65535 } else { 0 };
                    let _ = write!(table, "{:010} {generation:05} f\r\n", free(id + 1));
                }
            }
        }
        let size = integer_after(self.trailer.as_bytes(), b"/Size")?;
        let trailer = self.trailer.replacen(
            &format!("/Size {size}"),
            &format!("/Size {}", self.objects.len()),
            1,
        );
        let xref = out.len();
        out.extend(table.as_bytes());
        out.extend(format!("trailer\n{trailer}\nstartxref\n{xref}\n%%EOF").as_bytes());
        Some(out)
    }
}

/// Partial field names, each used once. They cannot have periods.
#[derive(Default)]
struct Names(HashSet<String>);

impl Names {
    fn unique(&mut self, name: Option<&str>) -> String {
        let base = name.unwrap_or("field").replace('.', "_");
        let mut candidate = base.clone();
        let mut n = 2;
        while !self.0.insert(candidate.clone()) {
            candidate = format!("{base}-{n}");
            n += 1;
        }
        candidate
    }
}

/// The appearance of a field: a form XObject with `content`, whose axis goes up from its
/// bottom-left corner.
fn appearance(field: &Field, content: &str, font: Option<usize>) -> Vec<u8> {
    let resources = font.map_or(String::new(), |id| format!("/Font<</F0 {id} 0 R>>"));
    stream(
        &format!(
            "/Type/XObject/Subtype/Form/BBox[0 0 {} {}]/Resources<<{resources}>>",
            number(field.width),
            number(field.height)
        ),
        content.as_bytes(),
    )
}

/// The content of a text field or a choice.
fn text_content(field: &Field, font: &FormFont) -> String {
    let mut out = String::from("/Tx BMC\nq\n");
    let (w, h) = (number(field.width), number(field.height));
    let _ = writeln!(out, "0 0 {w} {h} re W n");
    for mark in &field.marks {
        match mark {
            Mark::Highlight { x, y, w, h } => {
                let _ = writeln!(
                    out,
                    "0.808 g {} {} {} {} re f",
                    number(*x),
                    number(field.height - y - h),
                    number(*w),
                    number(*h)
                );
            }
            Mark::Text { x, baseline, text } => {
                let _ = writeln!(
                    out,
                    "BT /F0 {} Tf {} rg {} {} Td {} Tj ET",
                    number(field.font_size),
                    color_operands(field.color),
                    number(*x),
                    number(field.height - baseline),
                    font.encode(text)
                );
            }
        }
    }
    out.push_str("Q\nEMC");
    out
}

/// The content of a check box or radio button.
fn control_content(field: &Field, control: ControlKind) -> String {
    let mut out = String::new();
    let y = |v: f32| number(field.height - v);
    for (segments, color) in shapes(control, (0.0, 0.0, field.width, field.height), field.color) {
        let _ = writeln!(out, "{} rg", color_operands(color));
        for s in segments {
            let _ = match s {
                Segment::Move(a, b) => writeln!(out, "{} {} m", number(a), y(b)),
                Segment::Line(a, b) => writeln!(out, "{} {} l", number(a), y(b)),
                Segment::Curve([a, b, c, d, e, f]) => writeln!(
                    out,
                    "{} {} {} {} {} {} c",
                    number(a),
                    y(b),
                    number(c),
                    y(d),
                    number(e),
                    y(f)
                ),
                Segment::Close => writeln!(out, "h"),
            };
        }
        out.push_str("f\n");
    }
    out
}

/// A group of radio buttons: one field with a widget for each.
struct Group {
    object: usize,
    label: Option<String>,
    name: String,
    kids: Vec<usize>,
    states: HashSet<String>,
    chosen: Option<String>,
    flags: u32,
}

/// Replaces the annotations that stand for `fields` with their widgets, and adds the
/// interactive form. `None` when the file is not as `krilla` 0.8.2 writes them.
pub(crate) fn write_fields(pdf: &[u8], fields: &[Field], font: &FormFont) -> Option<Vec<u8>> {
    let mut file = File::read(pdf)?;
    // The object of each field's annotation. (Not in streams: an attached file can
    // contain anything.)
    let mut places: HashMap<usize, usize> = HashMap::new();
    for (id, object) in file.objects.iter().enumerate() {
        let Some(object) = object else { continue };
        if object.starts_with(b"<<")
            && find(object, b"/Subtype/Link").is_some()
            && find(object, b"stream\n").is_none()
            && let Some(index) = integer_after(object, format!("({MARKER}").as_bytes())
        {
            places.insert(index, id);
        }
    }

    let font_object = file.objects.len();
    for object in font.objects(font_object) {
        file.add(object);
    }
    let mut names = Names::default();
    let mut roots = Vec::new();
    let mut groups: Vec<Group> = Vec::new();
    let mut group_of: HashMap<&(Option<NodeId>, String), usize> = HashMap::new();
    for (index, field) in fields.iter().enumerate() {
        let id = *places.get(&index)?;
        let old = file.objects[id].as_ref()?;
        let rect = find(old, b"/Rect[")?;
        let rect_end = rect + find(&old[rect..], b"]")?;
        let rect = std::str::from_utf8(&old[rect..=rect_end]).ok()?.to_owned();
        let struct_parent = integer_after(old, b"/StructParent ")?;
        let mut widget =
            format!("<</Type/Annot/Subtype/Widget{rect}/F 4/StructParent {struct_parent}");
        // Without a label, its name says something at least (the lack was reported).
        let label = field.label.as_deref().or(field.name.as_deref());
        let label = text_string(label.unwrap_or("field"));
        let mut flags = u32::from(field.read_only) | u32::from(field.required) << 1;
        let da = format!(
            "/DA(/F0 {} Tf {} rg)/Q {}",
            number(field.font_size),
            color_operands(field.color),
            field.align
        );
        match &field.kind {
            FieldKind::Text {
                value,
                multiline,
                password,
                max_length,
            } => {
                flags |= u32::from(*multiline) << 12 | u32::from(*password) << 13;
                let ap = appearance(field, &text_content(field, font), Some(font_object));
                let ap = file.add(ap);
                let name = text_string(&names.unique(field.name.as_deref()));
                let _ = write!(
                    widget,
                    "/FT/Tx/T{name}/TU{label}/Ff {flags}{da}/AP<</N {ap} 0 R>>"
                );
                if !value.is_empty() {
                    let value = text_string(value);
                    let _ = write!(widget, "/V{value}/DV{value}");
                }
                if let Some(n) = max_length {
                    let _ = write!(widget, "/MaxLen {n}");
                }
                roots.push(id);
            }
            FieldKind::Choice {
                options,
                selected,
                list,
                multiple,
            } => {
                flags |= u32::from(!*list) << 17 | u32::from(*multiple) << 21;
                let ap = appearance(field, &text_content(field, font), Some(font_object));
                let ap = file.add(ap);
                let name = text_string(&names.unique(field.name.as_deref()));
                let opt: String = options
                    .iter()
                    .map(|(v, t)| format!("[{}{}]", text_string(v), text_string(t)))
                    .collect();
                let _ = write!(
                    widget,
                    "/FT/Ch/T{name}/TU{label}/Ff {flags}{da}/Opt[{opt}]/AP<</N {ap} 0 R>>"
                );
                let values: Vec<String> = selected
                    .iter()
                    .filter_map(|&i| Some(text_string(&options.get(i)?.0)))
                    .collect();
                let value = match values.as_slice() {
                    [] => String::new(),
                    [one] => one.clone(),
                    many => format!("[{}]", many.concat()),
                };
                if !value.is_empty() {
                    let _ = write!(widget, "/V{value}/DV{value}");
                }
                if *list && !selected.is_empty() {
                    let indices: Vec<String> = selected.iter().map(usize::to_string).collect();
                    let _ = write!(widget, "/I[{}]", indices.join(" "));
                }
                roots.push(id);
            }
            FieldKind::Checkbox { value, checked } | FieldKind::Radio { value, checked, .. } => {
                let radio = matches!(field.kind, FieldKind::Radio { .. });
                let mut draw = |checked: bool| {
                    let control = if radio {
                        ControlKind::Radio { checked }
                    } else {
                        ControlKind::Checkbox { checked }
                    };
                    file.add(appearance(field, &control_content(field, control), None))
                };
                let (on, off) = (draw(true), draw(false));
                let mut state = if value.is_empty() || value == "Off" {
                    "on".to_owned()
                } else {
                    value.clone()
                };
                if let FieldKind::Radio {
                    group, group_label, ..
                } = &field.kind
                {
                    let known = group.as_ref().and_then(|g| group_of.get(g).copied());
                    let g = known.unwrap_or_else(|| {
                        let object = file.add(Vec::new());
                        roots.push(object);
                        groups.push(Group {
                            object,
                            label: group_label.clone().or_else(|| field.label.clone()),
                            name: names.unique(field.name.as_deref()),
                            kids: Vec::new(),
                            states: HashSet::new(),
                            chosen: None,
                            // Radio buttons, of which one is always chosen.
                            flags: 1 << 14 | 1 << 15,
                        });
                        groups.len() - 1
                    });
                    if let Some(key) = group {
                        group_of.insert(key, g);
                    }
                    let g = &mut groups[g];
                    // Buttons with the same value would be chosen together.
                    if !g.states.insert(state.clone()) {
                        state = format!("{state}-{}", g.kids.len() + 1);
                        g.states.insert(state.clone());
                    }
                    g.kids.push(id);
                    g.flags |= flags;
                    // (The last one checked is the one chosen.)
                    if *checked {
                        g.chosen = Some(state.clone());
                    }
                    let _ = write!(widget, "/Parent {} 0 R/TU{label}/MK<</CA(l)>>", g.object);
                } else {
                    let name = text_string(&names.unique(field.name.as_deref()));
                    let v = if *checked {
                        name_object(&state)
                    } else {
                        "/Off".to_owned()
                    };
                    let _ = write!(
                        widget,
                        "/FT/Btn/T{name}/TU{label}/Ff {flags}/V{v}/DV{v}/AS{v}/MK<</CA(4)>>"
                    );
                    roots.push(id);
                }
                let _ = write!(
                    widget,
                    "/AP<</N<<{} {on} 0 R/Off {off} 0 R>>>>",
                    name_object(&state)
                );
                if radio {
                    // Its state depends on the buttons after it: set below.
                    let _ = write!(widget, "/AS {}", name_object(&state));
                }
            }
        }
        widget.push_str(">>");
        file.objects[id] = Some(widget.into_bytes());
    }
    for g in &groups {
        let chosen = g.chosen.as_deref().map(name_object);
        for &kid in &g.kids {
            let widget = String::from_utf8(file.objects[kid].take()?).ok()?;
            let (start, state) = widget.strip_suffix(">>")?.rsplit_once("/AS ")?;
            let state = if Some(state) == chosen.as_deref() {
                state
            } else {
                "/Off"
            };
            file.objects[kid] = Some(format!("{start}/AS{state}>>").into_bytes());
        }
        let kids: Vec<String> = g.kids.iter().map(|k| format!("{k} 0 R")).collect();
        let value = chosen.unwrap_or_else(|| "/Off".to_owned());
        file.objects[g.object] = Some(
            format!(
                "<</FT/Btn/Ff {}/T{}/TU{}/V{value}/DV{value}/Kids[{}]>>",
                g.flags,
                text_string(&g.name),
                text_string(g.label.as_deref().unwrap_or(&g.name)),
                kids.join(" ")
            )
            .into_bytes(),
        );
    }

    let roots: Vec<String> = roots.iter().map(|r| format!("{r} 0 R")).collect();
    let form = file.add(format!(
        "<</Fields[{}]/DR<</Font<</F0 {font_object} 0 R>>>>/DA(/F0 10 Tf 0 g)>>",
        roots.join(" ")
    ));
    let root = integer_after(file.trailer.as_bytes(), b"/Root ")?;
    let catalog = file.objects.get_mut(root)?.as_mut()?;
    if !catalog.starts_with(b"<<") || find(catalog, b"/AcroForm").is_some() {
        return None;
    }
    catalog.splice(2..2, format!("/AcroForm {form} 0 R").into_bytes());
    file.write()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn win_ansi() {
        for code in 0..=255u8 {
            if let Some(c) = win_ansi_char(code) {
                assert_eq!(win_ansi_code(c), Some(code));
            }
        }
        assert_eq!(win_ansi_code('€'), Some(0x80));
        assert_eq!(win_ansi_code('ł'), None);
        assert_eq!(win_ansi_code('\0'), None);
        assert_eq!(win_ansi_code('\u{81}'), None);
    }

    #[test]
    fn syntax() {
        assert_eq!(number(-0.0001), "0");
        assert_eq!(number(10.0), "10");
        assert_eq!(number(0.25), "0.25");
        assert_eq!(text_string("a b"), "(a b)");
        assert_eq!(text_string("(é"), "<FEFF002800E9>");
        assert_eq!(name_object("a b/é"), "/a#20b#2F#C3#A9");
        let mut names = Names::default();
        let mut unique = |n| names.unique(n);
        assert_eq!(unique(Some("a.b")), "a_b");
        assert_eq!(unique(Some("a_b")), "a_b-2");
        assert_eq!(unique(None), "field");
    }
}
