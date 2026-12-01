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
        Some(EmbeddedProgram {
            key,
            subtype: name(stream.dict(), b"Subtype"),
            obj: descriptor.get_ref(k).map(ObjRef::from),
            decodable: stream.decoded().is_ok(),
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
        Some(Object::Stream(s)) => FontEncoding::CMapStream {
            obj: dict.get_ref(b"Encoding").map(ObjRef::from),
            name: name(s.dict(), b"CMapName"),
            use_cmap: name(s.dict(), b"UseCMap"),
        },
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
