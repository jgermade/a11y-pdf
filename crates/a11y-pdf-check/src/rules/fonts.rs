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
            "7.21.3.3",
            2,
            "Embedded CMaps declare the same WMode in the stream dictionary and in the CMap program.",
            cmap_wmode
        ),
        rule!(
            "7.21.3.3",
            3,
            "Embedded CMaps only reference (usecmap) predefined CMaps.",
            cmap_use
        ),
        rule!(
            "7.21.4.1",
            1,
            "Fonts used for rendering are embedded.",
            embedded
        ),
        rule!(
            "7.21.4.1",
            2,
            "Embedded fonts define every glyph used for rendering.",
            glyphs_present
        ),
        rule!(
            "7.21.4.2",
            1,
            "The CharSet of an embedded subset Type 1 font lists exactly the glyphs of its program.",
            charset
        ),
        rule!(
            "7.21.4.2",
            2,
            "The CIDSet of an embedded subset CIDFont identifies every CID of its program.",
            cid_set
        ),
        rule!(
            "7.21.5",
            1,
            "Glyph widths in the font dictionary match the embedded font program.",
            widths
        ),
        rule!(
            "7.21.6",
            1,
            "Non-symbolic TrueType programs have a cmap subtable other than (3,0).",
            nonsymbolic_cmap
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
            "7.21.6",
            4,
            "Symbolic TrueType programs have exactly one cmap subtable or a (3,0) subtable.",
            symbolic_cmap
        ),
        rule!(
            "7.21.7",
            1,
            "Every character code used maps to Unicode.",
            unicode
        ),
        rule!(
            "7.21.7",
            2,
            "Unicode values from ToUnicode are not U+0000, U+FEFF or U+FFFE.",
            unicode_values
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

pub(super) fn cid_system_info(c: &Context<'_>, s: &mut Sink) {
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

pub(super) fn cid_to_gid_map(c: &Context<'_>, s: &mut Sink) {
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

pub(super) fn cmap_embedded(c: &Context<'_>, s: &mut Sink) {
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

pub(super) fn embedded(c: &Context<'_>, s: &mut Sink) {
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

pub(super) fn truetype_encoding(c: &Context<'_>, s: &mut Sink) {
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

pub(super) fn symbolic_truetype_encoding(c: &Context<'_>, s: &mut Sink) {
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

pub(super) fn unicode(c: &Context<'_>, s: &mut Sink) {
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

pub(super) fn notdef(c: &Context<'_>, s: &mut Sink) {
    for f in c.content.fonts.iter().filter(|f| f.usage.glyphs > 0) {
        s.check(f.usage.notdef_glyphs == 0, || {
            found(
                f,
                format!("{} glyphs resolve to .notdef", f.usage.notdef_glyphs),
            )
        });
    }
}

pub(super) fn cmap_wmode(c: &Context<'_>, s: &mut Sink) {
    for f in composite(c) {
        if let FontEncoding::CMapStream {
            dict_wmode,
            program_wmode,
            ..
        } = &f.encoding
        {
            let (d, p) = (dict_wmode.unwrap_or(0), program_wmode.unwrap_or(0));
            s.check(d == p, || {
                found(
                    f,
                    format!(
                        "the CMap stream dictionary has WMode {d} but the CMap program defines {p}"
                    ),
                )
            });
        }
    }
}

pub(super) fn cmap_use(c: &Context<'_>, s: &mut Sink) {
    for f in composite(c) {
        if let FontEncoding::CMapStream {
            use_cmap,
            program_use_cmap,
            ..
        } = &f.encoding
        {
            for used in use_cmap.iter().chain(program_use_cmap) {
                s.check(PREDEFINED_CMAPS.contains(&used.as_str()), || {
                    found(
                        f,
                        format!("the embedded CMap uses {used}, which is not a predefined CMap"),
                    )
                });
            }
        }
    }
}

pub(super) fn widths(c: &Context<'_>, s: &mut Sink) {
    for f in c
        .content
        .fonts
        .iter()
        .filter(|f| f.usage.glyphs > 0 && f.program().is_some())
    {
        s.check(f.usage.width_mismatches == 0, || {
            found(
                f,
                format!(
                    "{} glyphs have a dictionary width that differs from the font program",
                    f.usage.width_mismatches
                ),
            )
        });
    }
}

fn truetype_programs<'a>(
    c: &'a Context<'_>,
    symbolic: bool,
) -> impl Iterator<Item = (&'a FontInfo, &'a [(u16, u16)])> {
    c.content
        .fonts
        .iter()
        .filter(move |f| {
            is_truetype(f)
                && (f.is_symbolic() == Some(true)) == symbolic
                && f.usage.codes > f.usage.invisible_codes
        })
        .filter_map(|f| Some((f, f.program()?.cmap_subtables.as_deref()?)))
}

pub(super) fn nonsymbolic_cmap(c: &Context<'_>, s: &mut Sink) {
    for (f, tables) in truetype_programs(c, false) {
        let has30 = tables.contains(&(3, 0));
        let ok = if has30 {
            tables.len() > 1
        } else {
            !tables.is_empty()
        };
        s.check(ok, || {
            found(
                f,
                format!("the TrueType program has cmap subtables {tables:?}"),
            )
        });
    }
}

pub(super) fn symbolic_cmap(c: &Context<'_>, s: &mut Sink) {
    for (f, tables) in truetype_programs(c, true) {
        s.check(tables.len() == 1 || tables.contains(&(3, 0)), || {
            found(
                f,
                format!("the symbolic TrueType program has cmap subtables {tables:?}"),
            )
        });
    }
}

pub(super) fn unicode_values(c: &Context<'_>, s: &mut Sink) {
    for f in c
        .content
        .fonts
        .iter()
        .filter(|f| f.usage.glyphs > 0 && f.to_unicode.is_some())
    {
        s.check(f.usage.invalid_unicode_glyphs == 0, || {
            found(
                f,
                format!(
                    "{} glyphs map to U+0000, U+FEFF or U+FFFE",
                    f.usage.invalid_unicode_glyphs
                ),
            )
        });
    }
}

/// Subset fonts have a name prefixed with six uppercase letters and `+`.
fn is_subset(name: Option<&str>) -> bool {
    name.is_some_and(|n| {
        let b = n.as_bytes();
        b.len() > 7 && b[..6].iter().all(u8::is_ascii_uppercase) && b[6] == b'+'
    })
}

fn charset(c: &Context<'_>, s: &mut Sink) {
    for f in &c.content.fonts {
        let Some(diff) = &f.charset else { continue };
        if !is_subset(f.base_font.as_deref()) {
            continue;
        }
        s.check(diff.missing.is_empty() && diff.extra.is_empty(), || {
            found(
                f,
                format!(
                    "CharSet misses {:?} and lists {:?} that the program lacks",
                    diff.missing, diff.extra
                ),
            )
        });
    }
}

fn cid_set(c: &Context<'_>, s: &mut Sink) {
    for f in composite(c) {
        let Some(d) = &f.descendant else { continue };
        let Some(missing) = d.cid_set_missing else {
            continue;
        };
        if !is_subset(d.base_font.as_deref().or(f.base_font.as_deref())) {
            continue;
        }
        s.check(missing == 0, || {
            found(
                f,
                format!("CIDSet does not identify {missing} CIDs of the program"),
            )
        });
    }
}

pub(super) fn glyphs_present(c: &Context<'_>, s: &mut Sink) {
    for f in c
        .content
        .fonts
        .iter()
        .filter(|f| f.program().is_some() && f.usage.glyphs > 0)
    {
        s.check(f.usage.rendered_notdef_glyphs == 0, || {
            found(
                f,
                format!(
                    "{} rendered glyphs are not defined in the embedded program",
                    f.usage.rendered_notdef_glyphs
                ),
            )
        });
    }
}
