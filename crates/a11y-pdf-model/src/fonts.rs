//! Font dictionaries and character codes (ISO 32000-1, 9.5 to 9.10).
//!
//! Gives the facts that PDF/UA-1 7.21 (Matterhorn checkpoint 31) and 7.21.7 (checkpoint
//! 10) need about every font used for text, plus glyph-level usage collected while the
//! content is interpreted.

use std::collections::BTreeSet;

use hayro_interpret::hayro_cmap::{self, BfString, CMap, CMapName, CidFamily};
use hayro_syntax::object::{Array, Dict, Name, Object, Stream};

use crate::content::ContentStream;
use crate::objref::ObjRef;

/// Identifies a font dictionary.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FontKey {
    /// An indirect font dictionary.
    Obj(ObjRef),
    /// A font dictionary written directly in a resource dictionary.
    Direct {
        /// Page index.
        page: usize,
        /// Stream whose resources contain it.
        stream: ContentStream,
        /// Resource name.
        name: String,
    },
}

/// Which font-file key holds an embedded font program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontFileKey {
    /// `/FontFile` (Type 1).
    FontFile,
    /// `/FontFile2` (TrueType).
    FontFile2,
    /// `/FontFile3` (CFF or OpenType, see [`EmbeddedProgram::subtype`]).
    FontFile3,
}

/// An embedded font program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddedProgram {
    /// Key in the font descriptor.
    pub key: FontFileKey,
    /// `/Subtype` of a `/FontFile3` stream (`Type1C`, `CIDFontType0C`, `OpenType`).
    pub subtype: Option<String>,
    /// The font-file stream.
    pub obj: Option<ObjRef>,
    /// Whether the stream data could be decoded.
    pub decodable: bool,
    /// For TrueType programs (`/FontFile2`): the (platform, encoding) pairs of the `cmap`
    /// table subtables. `None` when the table cannot be read.
    pub cmap_subtables: Option<Vec<(u16, u16)>>,
}

/// The `/Encoding` of a font.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontEncoding {
    /// No `/Encoding` entry.
    None,
    /// A name (`/WinAnsiEncoding`, or a predefined CMap such as `/Identity-H`).
    Named(String),
    /// An encoding dictionary.
    Dict {
        /// `/BaseEncoding`.
        base: Option<String>,
        /// Glyph names of `/Differences`, in order (empty when absent).
        differences: Vec<String>,
    },
    /// An embedded CMap stream (composite fonts).
    CMapStream {
        /// The CMap stream.
        obj: Option<ObjRef>,
        /// `/CMapName`.
        name: Option<String>,
        /// `/UseCMap`, if it names a predefined CMap.
        use_cmap: Option<String>,
        /// `/WMode` of the stream dictionary.
        dict_wmode: Option<i64>,
        /// `/WMode` defined in the CMap program.
        program_wmode: Option<i64>,
        /// CMap named by `usecmap` in the CMap program.
        program_use_cmap: Option<String>,
    },
    /// Anything else.
    Invalid,
}

/// `/CIDSystemInfo` of a CIDFont or CMap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CidSystemInfo {
    /// `/Registry`.
    pub registry: String,
    /// `/Ordering`.
    pub ordering: String,
    /// `/Supplement`.
    pub supplement: Option<i64>,
}

/// `/CIDToGIDMap` of a `CIDFontType2` font.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CidToGidMap {
    /// Not present.
    Absent,
    /// `/Identity`.
    Identity,
    /// A mapping stream.
    Stream(Option<ObjRef>),
    /// Anything else.
    Invalid,
}

/// The descendant CIDFont of a composite (`Type0`) font.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CidFontInfo {
    /// The CIDFont dictionary.
    pub obj: Option<ObjRef>,
    /// `/Subtype` (`CIDFontType0` or `CIDFontType2`).
    pub subtype: Option<String>,
    /// `/BaseFont`.
    pub base_font: Option<String>,
    /// `/CIDSystemInfo`.
    pub system_info: Option<CidSystemInfo>,
    /// `/CIDToGIDMap`.
    pub cid_to_gid_map: CidToGidMap,
    /// `/FontDescriptor`.
    pub descriptor: Option<ObjRef>,
    /// `/FontDescriptor /Flags`.
    pub flags: Option<i64>,
    /// Embedded font program.
    pub embedded: Option<EmbeddedProgram>,
    /// Whether `/FontDescriptor /CIDSet` is present.
    pub has_cid_set: bool,
    /// CIDs present in the embedded program but not identified by `CIDSet`. `None` when
    /// there is no `CIDSet` or the program cannot be read.
    pub cid_set_missing: Option<usize>,
}

/// Difference between a font's `CharSet` and the glyph names of its embedded program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharSetDiff {
    /// Glyphs of the program that `CharSet` does not list.
    pub missing: Vec<String>,
    /// Names listed in `CharSet` that the program does not have.
    pub extra: Vec<String>,
}

/// How a font is used in the document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FontUsage {
    /// Pages where the font shows text.
    pub pages: BTreeSet<usize>,
    /// Character codes shown with the font (from the content operators).
    pub codes: usize,
    /// Codes shown with text rendering mode 3 (invisible).
    pub invisible_codes: usize,
    /// Glyphs drawn by the interpreter and attributed to this font.
    pub glyphs: usize,
    /// Glyphs with no Unicode value by any method of ISO 32000-1, 9.10.2.
    pub unmapped_glyphs: usize,
    /// Glyphs the interpreter found no Unicode for, but whose value the model derived from
    /// a CJK character collection (UCS2 CMap, ISO 32000-1 9.10.2).
    pub collection_mapped_glyphs: usize,
    /// Glyphs that resolve to glyph 0 (`.notdef`).
    pub notdef_glyphs: usize,
    /// Rendered glyphs whose dictionary width differs from the embedded TrueType program's
    /// advance by more than one unit (1/1000 em).
    pub width_mismatches: usize,
    /// Glyphs whose Unicode value contains U+0000, U+FEFF or U+FFFE.
    pub invalid_unicode_glyphs: usize,
    /// Rendered glyphs (not in text rendering mode 3) that resolve to glyph 0: the code has
    /// no glyph in the font program.
    pub rendered_notdef_glyphs: usize,
}

/// A font used for text, with the dictionary facts relevant to accessibility.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontInfo {
    /// Identity of the font dictionary.
    pub key: FontKey,
    /// Resource name under which it was first used.
    pub resource_name: String,
    /// `/Subtype` (`Type1`, `MMType1`, `TrueType`, `Type3`, `Type0`).
    pub subtype: Option<String>,
    /// `/BaseFont`.
    pub base_font: Option<String>,
    /// `/Encoding`.
    pub encoding: FontEncoding,
    /// `/ToUnicode` stream, if present.
    pub to_unicode: Option<Option<ObjRef>>,
    /// `/FontDescriptor` (simple fonts).
    pub descriptor: Option<ObjRef>,
    /// `/FontDescriptor /Flags` (simple fonts).
    pub flags: Option<i64>,
    /// Embedded font program (simple fonts).
    pub embedded: Option<EmbeddedProgram>,
    /// Descendant CIDFont (composite fonts).
    pub descendant: Option<CidFontInfo>,
    /// Character collection of the encoding CMap, when known.
    pub cmap_system_info: Option<CidSystemInfo>,
    /// `CharSet` compared with the embedded Type 1 or CFF program (simple fonts). `None`
    /// when there is no `CharSet` or the program cannot be read.
    pub charset: Option<CharSetDiff>,
    /// Usage.
    pub usage: FontUsage,
}

impl FontInfo {
    /// Whether the font is composite (`Type0`).
    pub fn is_composite(&self) -> bool {
        self.subtype.as_deref() == Some("Type0")
    }

    /// The embedded program, of the font or of its descendant.
    pub fn program(&self) -> Option<&EmbeddedProgram> {
        self.embedded
            .as_ref()
            .or_else(|| self.descendant.as_ref()?.embedded.as_ref())
    }

    /// The `Symbolic` flag (bit 3) of the font descriptor, if there is one.
    pub fn is_symbolic(&self) -> Option<bool> {
        let flags = self.flags.or_else(|| self.descendant.as_ref()?.flags)?;
        Some(flags & 4 != 0)
    }
}

fn name(d: &Dict<'_>, key: &[u8]) -> Option<String> {
    d.get::<Name<'_>>(key).map(|n| n.as_str().to_string())
}

fn ascii(d: &Dict<'_>, key: &[u8]) -> Option<String> {
    d.get::<hayro_syntax::object::String<'_>>(key)
        .map(|s| String::from_utf8_lossy(s.as_bytes()).into_owned())
}

fn system_info(d: &Dict<'_>) -> Option<CidSystemInfo> {
    let info = d.get::<Dict<'_>>(b"CIDSystemInfo")?;
    Some(CidSystemInfo {
        registry: ascii(&info, b"Registry").unwrap_or_default(),
        ordering: ascii(&info, b"Ordering").unwrap_or_default(),
        supplement: info.get(b"Supplement"),
    })
}

fn embedded(descriptor: &Dict<'_>) -> Option<EmbeddedProgram> {
    [
        (b"FontFile".as_slice(), FontFileKey::FontFile),
        (b"FontFile2", FontFileKey::FontFile2),
        (b"FontFile3", FontFileKey::FontFile3),
    ]
    .into_iter()
    .find_map(|(k, key)| {
        let stream = descriptor.get::<Stream<'_>>(k)?;
        let data = stream.decoded().ok();
        Some(EmbeddedProgram {
            key,
            subtype: name(stream.dict(), b"Subtype"),
            obj: descriptor.get_ref(k).map(ObjRef::from),
            decodable: data.is_some(),
            cmap_subtables: (key == FontFileKey::FontFile2)
                .then(|| data.as_deref().and_then(truetype::cmap_subtables))
                .flatten(),
        })
    })
}

/// Reads the facts of a font dictionary.
pub(crate) fn read_font(dict: &Dict<'_>, key: FontKey, resource_name: &str) -> FontInfo {
    let descriptor = dict.get::<Dict<'_>>(b"FontDescriptor");
    let encoding = match dict.get::<Object<'_>>(b"Encoding") {
        None => FontEncoding::None,
        Some(Object::Name(n)) => FontEncoding::Named(n.as_str().to_string()),
        Some(Object::Dict(d)) => FontEncoding::Dict {
            base: name(&d, b"BaseEncoding"),
            differences: d
                .get::<Array<'_>>(b"Differences")
                .map(|a| {
                    a.iter::<Object<'_>>()
                        .filter_map(|o| match o {
                            Object::Name(n) => Some(n.as_str().to_string()),
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default(),
        },
        Some(Object::Stream(s)) => {
            let program = s
                .decoded()
                .map(|d| String::from_utf8_lossy(&d).into_owned())
                .unwrap_or_default();
            FontEncoding::CMapStream {
                obj: dict.get_ref(b"Encoding").map(ObjRef::from),
                name: name(s.dict(), b"CMapName"),
                use_cmap: name(s.dict(), b"UseCMap"),
                dict_wmode: s.dict().get(b"WMode"),
                program_wmode: cmap_program_wmode(&program),
                program_use_cmap: cmap_program_use_cmap(&program),
            }
        }
        Some(_) => FontEncoding::Invalid,
    };
    let cmap_system_info = match dict.get::<Object<'_>>(b"Encoding") {
        Some(Object::Stream(s)) => system_info(s.dict()),
        Some(Object::Name(n)) => predefined_cmap(n.as_ref())
            .and_then(|c| c.metadata().character_collection.clone())
            .and_then(|cc| collection_info(&cc.family, cc.supplement)),
        _ => None,
    };
    let descendant = dict
        .get::<Array<'_>>(b"DescendantFonts")
        .and_then(|a| a.iter::<Dict<'_>>().next())
        .map(|cid| {
            let desc = cid.get::<Dict<'_>>(b"FontDescriptor");
            CidFontInfo {
                obj: cid.obj_id().map(ObjRef::from),
                subtype: name(&cid, b"Subtype"),
                base_font: name(&cid, b"BaseFont"),
                system_info: system_info(&cid),
                cid_to_gid_map: match cid.get::<Object<'_>>(b"CIDToGIDMap") {
                    None => CidToGidMap::Absent,
                    Some(Object::Name(n)) if n.as_str() == "Identity" => CidToGidMap::Identity,
                    Some(Object::Stream(_)) => {
                        CidToGidMap::Stream(cid.get_ref(b"CIDToGIDMap").map(ObjRef::from))
                    }
                    Some(_) => CidToGidMap::Invalid,
                },
                descriptor: cid.get_ref(b"FontDescriptor").map(ObjRef::from),
                flags: desc.as_ref().and_then(|d| d.get(b"Flags")),
                embedded: desc.as_ref().and_then(embedded),
                has_cid_set: desc.as_ref().is_some_and(|d| d.contains_key(b"CIDSet")),
                cid_set_missing: desc.as_ref().and_then(|d| cid_set_missing(&cid, d)),
            }
        });
    FontInfo {
        key,
        resource_name: resource_name.to_string(),
        subtype: name(dict, b"Subtype"),
        base_font: name(dict, b"BaseFont"),
        encoding,
        to_unicode: dict
            .contains_key(b"ToUnicode")
            .then(|| dict.get_ref(b"ToUnicode").map(ObjRef::from)),
        descriptor: dict.get_ref(b"FontDescriptor").map(ObjRef::from),
        flags: descriptor.as_ref().and_then(|d| d.get(b"Flags")),
        embedded: descriptor.as_ref().and_then(embedded),
        descendant,
        cmap_system_info,
        charset: descriptor.as_ref().and_then(charset_diff),
        usage: FontUsage::default(),
    }
}

fn collection_info(family: &CidFamily, supplement: i32) -> Option<CidSystemInfo> {
    let ordering = match family {
        CidFamily::AdobeJapan1 => "Japan1",
        CidFamily::AdobeGB1 => "GB1",
        CidFamily::AdobeCNS1 => "CNS1",
        CidFamily::AdobeKorea1 => "Korea1",
        CidFamily::AdobeIdentity => "Identity",
        CidFamily::Custom { .. } => return None,
    };
    Some(CidSystemInfo {
        registry: "Adobe".into(),
        ordering: ordering.into(),
        supplement: Some(i64::from(supplement)),
    })
}

fn predefined_cmap(name: &[u8]) -> Option<CMap> {
    match name {
        b"Identity-H" => Some(CMap::identity_h()),
        b"Identity-V" => Some(CMap::identity_v()),
        _ => CMap::parse(
            hayro_cmap::load_embedded(CMapName::from_bytes(name))?,
            hayro_cmap::load_embedded,
        ),
    }
}

/// Splits shown strings into character codes and derives Unicode for composite fonts
/// that use a CJK character collection (ISO 32000-1, 9.10.2).
pub(crate) enum FontCodec {
    /// One byte per code.
    Simple,
    /// Codes read with the font's CMap.
    Composite {
        cmap: Option<Box<CMap>>,
        /// UCS2 CMap of the character collection (CID → Unicode).
        ucs2: Option<Box<CMap>>,
    },
}

impl FontCodec {
    pub(crate) fn new(dict: &Dict<'_>) -> Self {
        if dict.get::<Name<'_>>(b"Subtype").as_deref() != Some(b"Type0".as_slice()) {
            return Self::Simple;
        }
        let cmap = match dict.get::<Object<'_>>(b"Encoding") {
            Some(Object::Name(n)) => predefined_cmap(n.as_ref()),
            Some(Object::Stream(s)) => s
                .decoded()
                .ok()
                .and_then(|data| CMap::parse(&data, hayro_cmap::load_embedded)),
            _ => None,
        };
        let family = cmap
            .as_ref()
            .and_then(|c| c.metadata().character_collection.as_ref())
            .map(|cc| cc.family.clone())
            .filter(|f| f.ucs2_cmap().is_some())
            .or_else(|| {
                let cid = dict
                    .get::<Array<'_>>(b"DescendantFonts")?
                    .iter::<Dict<'_>>()
                    .next()?;
                let info = cid.get::<Dict<'_>>(b"CIDSystemInfo")?;
                let registry = info.get::<hayro_syntax::object::String<'_>>(b"Registry")?;
                let ordering = info.get::<hayro_syntax::object::String<'_>>(b"Ordering")?;
                Some(CidFamily::from_registry_ordering(
                    registry.as_bytes(),
                    ordering.as_bytes(),
                ))
            });
        let ucs2 = family
            .and_then(|f| f.ucs2_cmap())
            .and_then(|n| CMap::parse(hayro_cmap::load_embedded(n)?, hayro_cmap::load_embedded));
        Self::Composite {
            cmap: cmap.map(Box::new),
            ucs2: ucs2.map(Box::new),
        }
    }

    /// Splits the bytes of a shown string into character codes.
    pub(crate) fn codes(&self, bytes: &[u8]) -> Vec<u32> {
        match self {
            Self::Simple => bytes.iter().map(|&b| u32::from(b)).collect(),
            Self::Composite { cmap, .. } => {
                let mut codes = Vec::new();
                let mut i = 0;
                while i < bytes.len() {
                    let len = (1..=4u8)
                        .find(|&n| {
                            let n = usize::from(n);
                            i + n <= bytes.len()
                                && cmap.as_ref().is_some_and(|c| {
                                    c.lookup_cid_code(be(&bytes[i..i + n]), n as u8).is_some()
                                })
                        })
                        .map_or_else(|| 2.min(bytes.len() - i), usize::from);
                    codes.push(be(&bytes[i..i + len]));
                    i += len;
                }
                codes
            }
        }
    }

    /// CID of a code, for composite fonts.
    pub(crate) fn cid(&self, code: u32) -> Option<u32> {
        match self {
            Self::Simple => None,
            Self::Composite { cmap, .. } => {
                let cmap = cmap.as_ref()?;
                (1..=4).find_map(|n| cmap.lookup_cid_code(code, n))
            }
        }
    }

    /// Unicode of a code through the character collection, for composite fonts with a
    /// CJK collection and no other mapping.
    pub(crate) fn collection_unicode(&self, code: u32) -> Option<String> {
        let Self::Composite {
            cmap: Some(cmap),
            ucs2: Some(ucs2),
        } = self
        else {
            return None;
        };
        let cid = (1..=4).find_map(|n| cmap.lookup_cid_code(code, n))?;
        match ucs2.lookup_bf_string(cid)? {
            BfString::Char(c) => Some(c.to_string()),
            BfString::String(s) => Some(s),
        }
    }
}

fn be(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0, |acc, &b| (acc << 8) | u32::from(b))
}

/// Glyph names of an embedded Type 1 (`/FontFile`) or CFF (`/FontFile3 /Type1C`) program,
/// without `.notdef`.
fn program_glyph_names(descriptor: &Dict<'_>) -> Option<Vec<String>> {
    use read_fonts::ps::cff::CffFontRef;
    use read_fonts::ps::type1::Type1Font;
    use read_fonts::types::GlyphId;
    let names: Vec<String> = if let Some(s) = descriptor.get::<Stream<'_>>(b"FontFile") {
        let font = Type1Font::new(&s.decoded().ok()?).ok()?;
        (0..font.num_glyphs())
            .filter_map(|g| font.glyph_name(GlyphId::new(g)).map(str::to_string))
            .collect()
    } else {
        let s = descriptor.get::<Stream<'_>>(b"FontFile3")?;
        if s.dict().get::<Name<'_>>(b"Subtype").as_deref() != Some(b"Type1C".as_slice()) {
            return None;
        }
        let data = s.decoded().ok()?;
        let font = CffFontRef::new_cff(&data, 0, None).ok()?;
        font.charset()?
            .iter()
            .filter_map(|(_, sid)| {
                font.string(sid)
                    .map(|n| String::from_utf8_lossy(n).into_owned())
            })
            .collect()
    };
    Some(names.into_iter().filter(|n| n != ".notdef").collect())
}

fn charset_diff(descriptor: &Dict<'_>) -> Option<CharSetDiff> {
    let declared = descriptor.get::<hayro_syntax::object::String<'_>>(b"CharSet")?;
    let declared: std::collections::BTreeSet<String> = String::from_utf8_lossy(declared.as_bytes())
        .split('/')
        .map(str::trim)
        .filter(|n| !n.is_empty() && *n != ".notdef")
        .map(str::to_string)
        .collect();
    let program: std::collections::BTreeSet<String> =
        program_glyph_names(descriptor)?.into_iter().collect();
    Some(CharSetDiff {
        missing: program.difference(&declared).cloned().collect(),
        extra: declared.difference(&program).cloned().collect(),
    })
}

/// CIDs (other than 0) present in the embedded program of a CIDFont.
fn program_cids(cid_font: &Dict<'_>, descriptor: &Dict<'_>) -> Option<Vec<u32>> {
    if let Some(s) = descriptor.get::<Stream<'_>>(b"FontFile2") {
        let glyphs = truetype::num_glyphs(&s.decoded().ok()?)?;
        return Some(match cid_font.get::<Stream<'_>>(b"CIDToGIDMap") {
            Some(map) => {
                let map = map.decoded().ok()?;
                map.as_chunks::<2>()
                    .0
                    .iter()
                    .enumerate()
                    .filter(|(_, g)| {
                        let g = u32::from(u16::from_be_bytes(**g));
                        g != 0 && g < glyphs
                    })
                    .map(|(cid, _)| cid as u32)
                    .filter(|&c| c != 0)
                    .collect()
            }
            None => (1..glyphs).collect(),
        });
    }
    let s = descriptor.get::<Stream<'_>>(b"FontFile3")?;
    let data = s.decoded().ok()?;
    let font = read_fonts::ps::cff::CffFontRef::new_cff(&data, 0, None).ok()?;
    if !font.is_cid() {
        return None;
    }
    Some(
        font.charset()?
            .iter()
            .map(|(_, sid)| u32::from(sid.to_u16()))
            .filter(|&c| c != 0)
            .collect(),
    )
}

fn cid_set_missing(cid_font: &Dict<'_>, descriptor: &Dict<'_>) -> Option<usize> {
    let bits = descriptor.get::<Stream<'_>>(b"CIDSet")?.decoded().ok()?;
    let set = |cid: u32| {
        bits.get(cid as usize / 8)
            .is_some_and(|b| b & (0x80 >> (cid % 8)) != 0)
    };
    Some(
        program_cids(cid_font, descriptor)?
            .into_iter()
            .filter(|&c| !set(c))
            .count(),
    )
}

/// `/WMode n def` in a CMap program.
fn cmap_program_wmode(program: &str) -> Option<i64> {
    let i = program.find("/WMode")?;
    program[i + 6..].split_whitespace().next()?.parse().ok()
}

/// `/Name usecmap` in a CMap program.
fn cmap_program_use_cmap(program: &str) -> Option<String> {
    let i = program.find("usecmap")?;
    let before = program[..i].trim_end();
    let name = before.rsplit(|c: char| c.is_whitespace()).next()?;
    name.strip_prefix('/').map(str::to_string)
}

/// Dictionary widths of a font (`/Widths` or `/W`).
enum DictWidths {
    Simple {
        first_char: u32,
        widths: Vec<f32>,
        missing: f32,
    },
    Cid {
        widths: std::collections::HashMap<u32, f32>,
        default: f32,
    },
}

/// Compares dictionary widths with the advances of an embedded TrueType program.
pub(crate) struct WidthCheck {
    dict: DictWidths,
    metrics: truetype::Metrics,
}

impl WidthCheck {
    /// Builds the check for fonts whose program is an embedded TrueType (`/FontFile2`):
    /// simple TrueType fonts and `CIDFontType2` descendants.
    pub(crate) fn new(dict: &Dict<'_>) -> Option<Self> {
        let composite = dict.get::<Name<'_>>(b"Subtype").as_deref() == Some(b"Type0".as_slice());
        let font = if composite {
            dict.get::<Array<'_>>(b"DescendantFonts")?
                .iter::<Dict<'_>>()
                .next()?
        } else {
            dict.clone()
        };
        let descriptor = font.get::<Dict<'_>>(b"FontDescriptor")?;
        let program = descriptor.get::<Stream<'_>>(b"FontFile2")?.decoded().ok()?;
        let metrics = truetype::metrics(&program)?;
        let widths = if composite {
            DictWidths::Cid {
                widths: cid_widths(font.get::<Array<'_>>(b"W")),
                default: font.get::<f32>(b"DW").unwrap_or(1000.0),
            }
        } else {
            DictWidths::Simple {
                first_char: font.get(b"FirstChar")?,
                widths: font.get::<Array<'_>>(b"Widths")?.iter::<f32>().collect(),
                missing: descriptor.get(b"MissingWidth").unwrap_or(0.0),
            }
        };
        Some(Self {
            dict: widths,
            metrics,
        })
    }

    /// Whether the dictionary width of `code` (CID `cid` for composite fonts) differs from
    /// the program advance of glyph `gid` by more than one unit.
    pub(crate) fn mismatch(&self, code: u32, cid: Option<u32>, gid: u32) -> bool {
        let dict = match &self.dict {
            DictWidths::Simple {
                first_char,
                widths,
                missing,
            } => code
                .checked_sub(*first_char)
                .and_then(|i| widths.get(i as usize).copied())
                .unwrap_or(*missing),
            DictWidths::Cid { widths, default } => cid
                .and_then(|c| widths.get(&c).copied())
                .unwrap_or(*default),
        };
        let Some(program) = self.metrics.advance(gid) else {
            return false;
        };
        (program - dict).abs() > 1.0
    }
}

/// Parses a `/W` array: `c [w1 w2 ...]` and `c_first c_last w` entries.
fn cid_widths(w: Option<Array<'_>>) -> std::collections::HashMap<u32, f32> {
    let mut out = std::collections::HashMap::new();
    let Some(w) = w else { return out };
    let items: Vec<Object<'_>> = w.iter::<Object<'_>>().collect();
    let mut i = 0;
    while i < items.len() {
        let Object::Number(first) = &items[i] else {
            break;
        };
        let first = first.as_f64() as u32;
        match items.get(i + 1) {
            Some(Object::Array(list)) => {
                for (k, v) in list.iter::<f32>().enumerate() {
                    out.insert(first + k as u32, v);
                }
                i += 2;
            }
            Some(Object::Number(last)) => {
                let Some(Object::Number(v)) = items.get(i + 2) else {
                    break;
                };
                let last = (last.as_f64() as u32).min(first.saturating_add(65_535));
                for c in first..=last {
                    out.insert(c, v.as_f32());
                }
                i += 3;
            }
            _ => break,
        }
    }
    out
}

/// Minimal TrueType table reading: `cmap` subtable list and horizontal metrics.
pub(crate) mod truetype {
    fn u16_at(d: &[u8], o: usize) -> Option<u16> {
        Some(u16::from_be_bytes(d.get(o..o + 2)?.try_into().ok()?))
    }

    fn u32_at(d: &[u8], o: usize) -> Option<u32> {
        Some(u32::from_be_bytes(d.get(o..o + 4)?.try_into().ok()?))
    }

    /// Offset and length of a table.
    fn table(d: &[u8], tag: &[u8; 4]) -> Option<(usize, usize)> {
        let base = if d.starts_with(b"ttcf") {
            u32_at(d, 12)? as usize
        } else {
            0
        };
        let count = u16_at(d, base + 4)? as usize;
        (0..count).find_map(|i| {
            let rec = base + 12 + 16 * i;
            (d.get(rec..rec + 4)? == tag)
                .then(|| Some((u32_at(d, rec + 8)? as usize, u32_at(d, rec + 12)? as usize)))
                .flatten()
        })
    }

    /// (platform, encoding) of every `cmap` subtable.
    pub(crate) fn cmap_subtables(d: &[u8]) -> Option<Vec<(u16, u16)>> {
        let (o, _) = table(d, b"cmap")?;
        let n = u16_at(d, o + 2)? as usize;
        (0..n.min(1024))
            .map(|i| Some((u16_at(d, o + 4 + 8 * i)?, u16_at(d, o + 6 + 8 * i)?)))
            .collect()
    }

    /// `numGlyphs` of the `maxp` table.
    pub(crate) fn num_glyphs(d: &[u8]) -> Option<u32> {
        let (o, _) = table(d, b"maxp")?;
        u16_at(d, o + 4).map(u32::from)
    }

    /// Advances in 1/1000 em.
    pub(crate) struct Metrics {
        units_per_em: f32,
        advances: Vec<u16>,
    }

    impl Metrics {
        pub(crate) fn advance(&self, gid: u32) -> Option<f32> {
            let a = self
                .advances
                .get(gid as usize)
                .or_else(|| self.advances.last())?;
            Some(f32::from(*a) * 1000.0 / self.units_per_em)
        }
    }

    pub(crate) fn metrics(d: &[u8]) -> Option<Metrics> {
        let (head, _) = table(d, b"head")?;
        let units_per_em = f32::from(u16_at(d, head + 18)?);
        let (hhea, _) = table(d, b"hhea")?;
        let count = u16_at(d, hhea + 34)? as usize;
        let (hmtx, len) = table(d, b"hmtx")?;
        let count = count.min(len / 4);
        let advances = (0..count)
            .map(|i| u16_at(d, hmtx + 4 * i))
            .collect::<Option<Vec<_>>>()?;
        (units_per_em > 0.0 && !advances.is_empty()).then_some(Metrics {
            units_per_em,
            advances,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_codes_are_two_bytes() {
        let codec = FontCodec::Composite {
            cmap: Some(Box::new(CMap::identity_h())),
            ucs2: None,
        };
        assert_eq!(
            codec.codes(&[0x00, 0x22, 0x01, 0x02, 0x7F]),
            vec![0x22, 0x0102, 0x7F]
        );
        assert_eq!(FontCodec::Simple.codes(b"AB"), vec![65, 66]);
    }

    #[test]
    fn japan1_collection_maps_cids_to_unicode() {
        let ucs2 = CMap::parse(
            hayro_cmap::load_embedded(CMapName::AdobeJapan1Ucs2).unwrap(),
            hayro_cmap::load_embedded,
        );
        let codec = FontCodec::Composite {
            cmap: Some(Box::new(CMap::identity_h())),
            ucs2: ucs2.map(Box::new),
        };
        // Adobe-Japan1 CID 34 is LATIN CAPITAL LETTER A.
        assert_eq!(codec.collection_unicode(34).as_deref(), Some("A"));
    }
}
