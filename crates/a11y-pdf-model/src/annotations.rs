//! Annotations, interactive form fields and outlines (ISO 32000-1, 12.3.3, 12.5, 12.7).

use std::collections::HashSet;

use hayro_syntax::object::{Array, Dict, MaybeRef, Name, Object, Rect, String as PdfString};
use hayro_syntax::page::Page;
use hayro_syntax::xref::XRef;

use crate::objref::ObjRef;
use crate::text::{decode_text_string, has_language_escape};

/// A text string with whether it declares its language through an escape sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    /// Decoded value.
    pub value: String,
    /// Whether the string contains a language escape (ISO 32000-1, 7.9.2.2).
    pub has_language_escape: bool,
}

fn text(d: &Dict<'_>, key: &[u8]) -> Option<Text> {
    d.get::<PdfString<'_>>(key).map(|s| Text {
        value: decode_text_string(s.as_bytes()),
        has_language_escape: has_language_escape(s.as_bytes()),
    })
}

/// An interactive form field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// The field dictionary.
    pub obj: Option<ObjRef>,
    /// `/T`, the partial field name.
    pub name: Option<String>,
    /// `/TU`, the alternate field name used by assistive technology.
    pub tu: Option<Text>,
}

fn field(d: &Dict<'_>) -> Field {
    Field {
        obj: d.obj_id().map(ObjRef::from),
        name: d
            .get::<PdfString<'_>>(b"T")
            .map(|s| decode_text_string(s.as_bytes())),
        tu: text(d, b"TU"),
    }
}

/// An annotation on a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Annotation {
    /// Zero-based page index.
    pub page: usize,
    /// The annotation dictionary.
    pub obj: Option<ObjRef>,
    /// `/Subtype` (`Link`, `Widget`, `Text`, ...).
    pub subtype: Option<String>,
    /// `/F` annotation flags.
    pub flags: i64,
    /// `/Contents`.
    pub contents: Option<Text>,
    /// `/StructParent` (key into the parent tree).
    pub struct_parent: Option<i64>,
    /// Whether `/Rect` lies entirely outside the page's crop box.
    pub outside_crop_box: bool,
    /// For widget annotations, the form field they belong to.
    pub field: Option<Field>,
}

impl Annotation {
    /// Whether the `Hidden` flag (bit 2) is set.
    pub fn is_hidden(&self) -> bool {
        self.flags & 2 != 0
    }

    /// Whether the subtype is `subtype`.
    pub fn is(&self, subtype: &str) -> bool {
        self.subtype.as_deref() == Some(subtype)
    }
}

fn outside(rect: Rect, crop: Rect) -> bool {
    let (ax0, ax1) = (rect.x0.min(rect.x1), rect.x0.max(rect.x1));
    let (ay0, ay1) = (rect.y0.min(rect.y1), rect.y0.max(rect.y1));
    let (cx0, cx1) = (crop.x0.min(crop.x1), crop.x0.max(crop.x1));
    let (cy0, cy1) = (crop.y0.min(crop.y1), crop.y0.max(crop.y1));
    ax1 < cx0 || ax0 > cx1 || ay1 < cy0 || ay0 > cy1
}

/// Reads the annotations of a page.
pub(crate) fn read_page(page: &Page<'_>, index: usize) -> Vec<Annotation> {
    let Some(annots) = page.raw().get::<Array<'_>>(b"Annots") else {
        return Vec::new();
    };
    let crop = page.crop_box();
    annots
        .iter::<Dict<'_>>()
        .map(|d| {
            let subtype = d
                .get::<Name<'_>>(b"Subtype")
                .map(|n| n.as_str().to_string());
            let widget_field = if subtype.as_deref() == Some("Widget") {
                if d.contains_key(b"FT") || d.contains_key(b"T") {
                    Some(field(&d))
                } else {
                    d.get::<Dict<'_>>(b"Parent").map(|p| field(&p))
                }
            } else {
                None
            };
            Annotation {
                page: index,
                obj: d.obj_id().map(ObjRef::from),
                subtype,
                flags: d.get(b"F").unwrap_or(0),
                contents: text(&d, b"Contents"),
                struct_parent: d.get(b"StructParent"),
                outside_crop_box: d.get::<Rect>(b"Rect").is_some_and(|r| outside(r, crop)),
                field: widget_field,
            }
        })
        .collect()
}

/// Reads every field of the AcroForm field tree.
pub(crate) fn read_fields(catalog: &Dict<'_>, xref: &XRef) -> Vec<Field> {
    let mut out = Vec::new();
    let Some(fields) = catalog
        .get::<Dict<'_>>(b"AcroForm")
        .and_then(|a| a.get::<Array<'_>>(b"Fields"))
    else {
        return out;
    };
    let mut visited = HashSet::new();
    walk_fields(&fields, xref, &mut visited, &mut out, 0);
    out
}

fn walk_fields(
    kids: &Array<'_>,
    xref: &XRef,
    visited: &mut HashSet<ObjRef>,
    out: &mut Vec<Field>,
    depth: usize,
) {
    if depth > 64 {
        return;
    }
    for kid in kids.raw_iter() {
        let d = match kid {
            MaybeRef::Ref(r) => {
                let r = ObjRef::from(r);
                if !visited.insert(r) {
                    continue;
                }
                match xref.get::<Dict<'_>>(r.to_hayro()) {
                    Some(d) => d,
                    None => continue,
                }
            }
            MaybeRef::NotRef(Object::Dict(d)) => d,
            MaybeRef::NotRef(_) => continue,
        };
        // Pure widget kids (no field entries) are not fields.
        if d.contains_key(b"T")
            || d.contains_key(b"FT")
            || d.contains_key(b"TU")
            || d.contains_key(b"Kids")
        {
            out.push(field(&d));
        }
        if let Some(sub) = d.get::<Array<'_>>(b"Kids") {
            walk_fields(&sub, xref, visited, out, depth + 1);
        }
    }
}

/// Counts the items of the document outline.
pub(crate) fn count_outline_items(catalog: &Dict<'_>, xref: &XRef) -> usize {
    let Some(outlines) = catalog.get::<Dict<'_>>(b"Outlines") else {
        return 0;
    };
    let mut visited = HashSet::new();
    let mut count = 0;
    let mut stack: Vec<ObjRef> = outlines
        .get_ref(b"First")
        .map(ObjRef::from)
        .into_iter()
        .collect();
    while let Some(r) = stack.pop() {
        if !visited.insert(r) || visited.len() > 100_000 {
            continue;
        }
        let Some(item) = xref.get::<Dict<'_>>(r.to_hayro()) else {
            continue;
        };
        count += 1;
        stack.extend(item.get_ref(b"Next").map(ObjRef::from));
        stack.extend(item.get_ref(b"First").map(ObjRef::from));
    }
    count
}
