//! Font rules (ISO 14289-1, 7.21).

use a11y_pdf_model::{CidToGidMap, FontEncoding, FontInfo, FontKey, ObjRef, agl};

use super::{Context, Rule, Sink, rule};
use crate::report::Finding;

pub(super) fn rules() -> Vec<Rule> {
    vec![
        rule!(
            "7.21.3.1",
            1,
            "The CIDSystemInfo of a composite font's CIDFont is compatible with its CMap.",
            cid_system_info
        ),
        rule!(
            "7.21.3.2",
            1,
            "Embedded CIDFontType2 fonts have a CIDToGIDMap.",
            cid_to_gid_map
        ),
        rule!(
            "7.21.3.3",
            1,
            "CMaps are either predefined (ISO 32000-1, Table 118) or embedded.",
            cmap_embedded
        ),
        rule!(
            "7.21.4.1",
            1,
            "Fonts used for rendering are embedded.",
            embedded
        ),
        rule!(
            "7.21.6",
            2,
            "Non-symbolic TrueType fonts use MacRomanEncoding or WinAnsiEncoding.",
            truetype_encoding
        ),
        rule!(
            "7.21.6",
            3,
            "Symbolic TrueType fonts have no Encoding entry.",
            symbolic_truetype_encoding
        ),
        rule!(
            "7.21.7",
            1,
            "Every character code used maps to Unicode.",
            unicode
        ),
        rule!("7.21.8", 1, "The .notdef glyph is not used.", notdef),
    ]
}

/// Predefined CMaps of ISO 32000-1, 9.7.5.2, Table 118.
const PREDEFINED_CMAPS: &[&str] = &[
    "GB-EUC-H",
    "GB-EUC-V",
    "GBpc-EUC-H",
    "GBpc-EUC-V",
    "GBK-EUC-H",
    "GBK-EUC-V",
    "GBKp-EUC-H",
    "GBKp-EUC-V",
    "GBK2K-H",
    "GBK2K-V",
    "UniGB-UCS2-H",
    "UniGB-UCS2-V",
    "UniGB-UTF16-H",
    "UniGB-UTF16-V",
    "B5pc-H",
    "B5pc-V",
    "HKscs-B5-H",
    "HKscs-B5-V",
    "ETen-B5-H",
    "ETen-B5-V",
    "ETenms-B5-H",
    "ETenms-B5-V",
    "CNS-EUC-H",
    "CNS-EUC-V",
    "UniCNS-UCS2-H",
    "UniCNS-UCS2-V",
    "UniCNS-UTF16-H",
    "UniCNS-UTF16-V",
    "83pv-RKSJ-H",
    "90ms-RKSJ-H",
    "90ms-RKSJ-V",
    "90msp-RKSJ-H",
    "90msp-RKSJ-V",
    "90pv-RKSJ-H",
    "Add-RKSJ-H",
    "Add-RKSJ-V",
    "EUC-H",
    "EUC-V",
    "Ext-RKSJ-H",
    "Ext-RKSJ-V",
    "H",
    "V",
    "UniJIS-UCS2-H",
    "UniJIS-UCS2-V",
    "UniJIS-UCS2-HW-H",
    "UniJIS-UCS2-HW-V",
    "UniJIS-UTF16-H",
    "UniJIS-UTF16-V",
    "KSC-EUC-H",
    "KSC-EUC-V",
    "KSCms-UHC-H",
    "KSCms-UHC-V",
    "KSCms-UHC-HW-H",
    "KSCms-UHC-HW-V",
    "KSCpc-EUC-H",
    "UniKS-UCS2-H",
    "UniKS-UCS2-V",
    "UniKS-UTF16-H",
    "UniKS-UTF16-V",
    "Identity-H",
    "Identity-V",
];

fn obj(f: &FontInfo) -> Option<ObjRef> {
    match &f.key {
        FontKey::Obj(r) => Some(*r),
        FontKey::Direct { .. } => None,
    }
}

fn label(f: &FontInfo) -> String {
    format!(
        "{} font {} ({})",
        f.subtype.as_deref().unwrap_or("?"),
        f.base_font.as_deref().unwrap_or("without BaseFont"),
        f.resource_name
    )
}

fn found(f: &FontInfo, message: String) -> Finding {
    let mut finding = Finding::new(format!("{}: {message}", label(f))).object(obj(f));
    if let Some(&p) = f.usage.pages.iter().next() {
        finding = finding.page(p);
    }
    finding
}

fn composite<'a>(c: &'a Context<'_>) -> impl Iterator<Item = &'a FontInfo> {
    c.content.fonts.iter().filter(|f| f.is_composite())
}

fn cmap_name(f: &FontInfo) -> Option<&str> {
    match &f.encoding {
        FontEncoding::Named(n) => Some(n),
        FontEncoding::CMapStream { name, .. } => name.as_deref(),
        _ => None,
    }
}

fn cid_system_info(c: &Context<'_>, s: &mut Sink) {
    for f in composite(c) {
        if matches!(cmap_name(f), Some("Identity-H" | "Identity-V")) {
            s.pass();
            continue;
        }
        let cid = f.descendant.as_ref().and_then(|d| d.system_info.as_ref());
        let cmap = f.cmap_system_info.as_ref();
        let ok = match (cid, cmap) {
            (Some(a), Some(b)) => {
                a.registry == b.registry
                    && a.ordering == b.ordering
                    && matches!((a.supplement, b.supplement), (Some(x), Some(y)) if x <= y)
            }
            _ => false,
        };
        s.check(ok, || {
            let show = |i: Option<&a11y_pdf_model::CidSystemInfo>| {
                i.map_or("missing".to_string(), |i| {
                    format!(
                        "{}-{}-{}",
                        i.registry,
                        i.ordering,
                        i.supplement.map_or("?".into(), |s| s.to_string())
                    )
                })
            };
            found(
                f,
                format!(
                    "CIDFont CIDSystemInfo {} does not match CMap {}",
                    show(cid),
                    show(cmap)
                ),
            )
        });
    }
}

fn cid_to_gid_map(c: &Context<'_>, s: &mut Sink) {
    for f in composite(c) {
        let Some(d) = &f.descendant else { continue };
        if d.subtype.as_deref() == Some("CIDFontType2") && d.embedded.is_some() {
            let ok = matches!(
                d.cid_to_gid_map,
                CidToGidMap::Identity | CidToGidMap::Stream(_)
            );
            s.check(ok, || {
                found(f, format!("the embedded CIDFontType2 has CIDToGIDMap {:?} (must be Identity or a stream)", d.cid_to_gid_map))
            });
        }
    }
}

fn cmap_embedded(c: &Context<'_>, s: &mut Sink) {
    for f in composite(c) {
        let ok = match &f.encoding {
            FontEncoding::Named(n) => PREDEFINED_CMAPS.contains(&n.as_str()),
            FontEncoding::CMapStream { .. } => true,
            _ => false,
        };
        s.check(ok, || {
            found(
                f,
                format!(
                    "the CMap {:?} is neither predefined nor embedded",
                    f.encoding
                ),
            )
        });
    }
}

fn embedded(c: &Context<'_>, s: &mut Sink) {
    for f in &c.content.fonts {
        let rendered = f.usage.codes > f.usage.invisible_codes;
        if !rendered || f.subtype.as_deref() == Some("Type3") {
            continue;
        }
        s.check(f.program().is_some(), || {
            found(f, "the font program is not embedded".to_string())
        });
    }
}

fn is_truetype(f: &FontInfo) -> bool {
    f.subtype.as_deref() == Some("TrueType")
}

fn truetype_encoding(c: &Context<'_>, s: &mut Sink) {
    for f in c
        .content
        .fonts
        .iter()
        .filter(|f| is_truetype(f) && f.is_symbolic() != Some(true))
    {
        let standard = |n: &str| n == "MacRomanEncoding" || n == "WinAnsiEncoding";
        let ok = match &f.encoding {
            FontEncoding::Named(n) => standard(n),
            FontEncoding::Dict {
                base: Some(b),
                differences,
            } => standard(b) && differences.iter().all(|n| agl::contains(n)),
            _ => false,
        };
        s.check(ok, || {
            found(
                f,
                format!("non-symbolic TrueType font with encoding {:?}", f.encoding),
            )
        });
    }
}

fn symbolic_truetype_encoding(c: &Context<'_>, s: &mut Sink) {
    for f in c
        .content
        .fonts
        .iter()
        .filter(|f| is_truetype(f) && f.is_symbolic() == Some(true))
    {
        s.check(f.encoding == FontEncoding::None, || {
            found(
                f,
                format!("symbolic TrueType font with encoding {:?}", f.encoding),
            )
        });
    }
}

fn unicode(c: &Context<'_>, s: &mut Sink) {
    for f in c.content.fonts.iter().filter(|f| f.usage.glyphs > 0) {
        s.check(f.usage.unmapped_glyphs == 0, || {
            found(
                f,
                format!(
                    "{} of {} glyphs have no Unicode value",
                    f.usage.unmapped_glyphs, f.usage.glyphs
                ),
            )
        });
    }
}

fn notdef(c: &Context<'_>, s: &mut Sink) {
    for f in c.content.fonts.iter().filter(|f| f.usage.glyphs > 0) {
        s.check(f.usage.notdef_glyphs == 0, || {
            found(
                f,
                format!("{} glyphs resolve to .notdef", f.usage.notdef_glyphs),
            )
        });
    }
}
