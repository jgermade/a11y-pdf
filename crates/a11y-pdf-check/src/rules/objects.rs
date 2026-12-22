//! Rules about objects anywhere in the file: optional content configurations, embedded
//! file specifications, media clips and reference XObjects.

use a11y_pdf_model::ObjRef;
use a11y_pdf_model::hayro_syntax::object::{
    Array, Dict, MaybeRef, Name, Object, String as PdfString,
};

use super::{Context, Rule, Sink, rule};
use crate::report::Finding;

pub(super) fn rules() -> Vec<Rule> {
    vec![
        rule!(
            "7.10",
            1,
            "Optional content configurations (D and Configs) have a non-empty Name.",
            oc_name
        ),
        rule!(
            "7.10",
            2,
            "Optional content configurations have no AS entry.",
            oc_as
        ),
        rule!(
            "7.11",
            1,
            "File specifications of embedded files have non-empty F and UF entries.",
            file_specs
        ),
        rule!(
            "7.18.6.2",
            1,
            "Media clip data dictionaries have a CT (content type) entry.",
            media_ct
        ),
        rule!(
            "7.18.6.2",
            2,
            "Media clip data dictionaries have Alt text in every language pair.",
            media_alt
        ),
        rule!(
            "7.20",
            1,
            "There are no reference XObjects (form XObjects with Ref).",
            reference_xobjects
        ),
    ]
}

const MAX_DEPTH: usize = 8;

/// Calls `f` for every dictionary in the file: indirect objects (and stream dictionaries)
/// and the direct dictionaries nested in them. References are not followed.
pub(super) fn each_dict(c: &Context<'_>, mut f: impl FnMut(&Dict<'_>, Option<ObjRef>)) {
    fn visit(
        d: &Dict<'_>,
        obj: Option<ObjRef>,
        depth: usize,
        f: &mut dyn FnMut(&Dict<'_>, Option<ObjRef>),
    ) {
        f(d, obj);
        if depth >= MAX_DEPTH {
            return;
        }
        for (_, value) in d.entries() {
            if let MaybeRef::NotRef(o) = value {
                visit_object(o, obj, depth + 1, f);
            }
        }
    }
    fn visit_object(
        o: Object<'_>,
        obj: Option<ObjRef>,
        depth: usize,
        f: &mut dyn FnMut(&Dict<'_>, Option<ObjRef>),
    ) {
        match o {
            Object::Dict(d) => visit(&d, obj, depth, f),
            Object::Array(a) => {
                for item in a.raw_iter() {
                    if let MaybeRef::NotRef(o) = item {
                        visit_object(o, obj, depth + 1, f);
                    }
                }
            }
            _ => {}
        }
    }
    for o in c.doc.pdf().objects() {
        match o {
            Object::Dict(d) => {
                let obj = d.obj_id().map(ObjRef::from);
                visit(&d, obj, 0, &mut f);
            }
            Object::Stream(s) => visit(s.dict(), Some(ObjRef::from(s.obj_id())), 0, &mut f),
            _ => {}
        }
    }
}

fn non_empty_string(d: &Dict<'_>, key: &[u8]) -> bool {
    d.get::<PdfString<'_>>(key)
        .is_some_and(|s| !s.as_bytes().is_empty())
}

/// The optional content configuration dictionaries: `/D` and the entries of `/Configs`.
fn oc_configs<'a>(c: &'a Context<'_>) -> Vec<(Dict<'a>, &'static str)> {
    let xref = c.doc.pdf().xref();
    let Some(catalog) = xref.get::<Dict<'_>>(xref.root_id()) else {
        return Vec::new();
    };
    let Some(oc) = catalog.get::<Dict<'_>>(b"OCProperties") else {
        return Vec::new();
    };
    let mut out: Vec<(Dict<'_>, &'static str)> = oc
        .get::<Dict<'_>>(b"D")
        .map(|d| (d, "D"))
        .into_iter()
        .collect();
    if let Some(configs) = oc.get::<Array<'_>>(b"Configs") {
        out.extend(configs.iter::<Dict<'_>>().map(|d| (d, "Configs")));
    }
    out
}

pub(super) fn oc_name(c: &Context<'_>, s: &mut Sink) {
    for (d, place) in oc_configs(c) {
        s.check(non_empty_string(&d, b"Name"), || {
            Finding::new(format!(
                "an optional content configuration in {place} has no Name"
            ))
            .object(d.obj_id().map(ObjRef::from))
        });
    }
}

pub(super) fn oc_as(c: &Context<'_>, s: &mut Sink) {
    for (d, place) in oc_configs(c) {
        s.check(!d.contains_key(b"AS"), || {
            Finding::new(format!(
                "an optional content configuration in {place} has an AS entry"
            ))
            .object(d.obj_id().map(ObjRef::from))
        });
    }
}

fn file_specs(c: &Context<'_>, s: &mut Sink) {
    each_dict(c, |d, obj| {
        if d.contains_key(b"EF") {
            s.check(
                non_empty_string(d, b"F") && non_empty_string(d, b"UF"),
                || {
                    let missing: Vec<&str> = [("F", b"F".as_slice()), ("UF", b"UF")]
                        .iter()
                        .filter(|(_, k)| !non_empty_string(d, k))
                        .map(|(n, _)| *n)
                        .collect();
                    Finding::new(format!(
                        "embedded file specification without non-empty {}",
                        missing.join(" and ")
                    ))
                    .object(obj)
                },
            );
        }
    });
}

fn is_media_clip_data(d: &Dict<'_>) -> bool {
    d.get::<Name<'_>>(b"S").as_deref() == Some(b"MCD".as_slice())
        || (d.get::<Name<'_>>(b"Type").as_deref() == Some(b"MediaClip".as_slice())
            && !d.contains_key(b"S"))
}

fn media_ct(c: &Context<'_>, s: &mut Sink) {
    each_dict(c, |d, obj| {
        if is_media_clip_data(d) {
            s.check(d.contains_key(b"CT"), || {
                Finding::new("media clip data dictionary without CT").object(obj)
            });
        }
    });
}

/// `Alt` is a multi-language text array: (language, text) pairs, every text non-empty.
fn correct_alt(d: &Dict<'_>) -> bool {
    let Some(alt) = d.get::<Array<'_>>(b"Alt") else {
        return false;
    };
    let items: Vec<Object<'_>> = alt.iter::<Object<'_>>().collect();
    !items.is_empty()
        && items.len().is_multiple_of(2)
        && items.chunks(2).all(|pair| {
            matches!(&pair[0], Object::String(_))
                && matches!(&pair[1], Object::String(t) if !t.as_bytes().is_empty())
        })
}

fn media_alt(c: &Context<'_>, s: &mut Sink) {
    each_dict(c, |d, obj| {
        if is_media_clip_data(d) {
            s.check(correct_alt(d), || {
                Finding::new("media clip data dictionary without valid Alt text (language and non-empty text pairs)").object(obj)
            });
        }
    });
}

fn reference_xobjects(c: &Context<'_>, s: &mut Sink) {
    for o in c.doc.pdf().objects() {
        let Object::Stream(st) = o else { continue };
        let d = st.dict();
        if d.get::<Name<'_>>(b"Subtype").as_deref() == Some(b"Form".as_slice()) {
            s.check(!d.contains_key(b"Ref"), || {
                Finding::new("form XObject with a Ref entry (reference XObject)")
                    .object(Some(ObjRef::from(st.obj_id())))
            });
        }
    }
}
