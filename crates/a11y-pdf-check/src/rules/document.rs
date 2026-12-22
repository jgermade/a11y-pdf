//! Document-level rules: identification, metadata, catalog entries, language, forms,
//! encryption, page tab order.

use a11y_pdf_model::hayro_syntax::object::{Array, Dict, Object};

use super::{Context, Rule, Sink, rule};
use crate::report::Finding;

pub(super) fn rules() -> Vec<Rule> {
    vec![
        rule!(
            "5",
            1,
            "The XMP metadata identifies the file as PDF/UA (pdfuaid:part).",
            identification
        ),
        rule!("5", 2, "pdfuaid:part is 1.", part_is_one),
        rule!(
            "5",
            3,
            "pdfuaid:part uses the namespace prefix pdfuaid.",
            part_prefix
        ),
        rule!(
            "5",
            4,
            "pdfuaid:amd, if present, uses the namespace prefix pdfuaid.",
            amd_prefix
        ),
        rule!(
            "5",
            5,
            "pdfuaid:corr, if present, uses the namespace prefix pdfuaid.",
            corr_prefix
        ),
        rule!(
            "6.1",
            1,
            "The file header is %PDF-1.n (n from 0 to 7) followed by a single end-of-line marker.",
            header
        ),
        rule!(
            "6.2",
            1,
            "The catalog has MarkInfo with Marked set to true.",
            marked
        ),
        rule!("7.1", 4, "MarkInfo Suspects is not true.", suspects),
        rule!("7.1", 8, "The catalog has a Metadata stream.", metadata),
        rule!("7.1", 9, "The XMP metadata has a dc:title.", dc_title),
        rule!(
            "7.1",
            10,
            "ViewerPreferences DisplayDocTitle is true.",
            display_doc_title
        ),
        rule!(
            "7.1",
            11,
            "The catalog has a StructTreeRoot.",
            struct_tree_root
        ),
        rule!(
            "7.2",
            29,
            "Every Lang value is a valid language tag.",
            lang_syntax
        ),
        rule!(
            "7.2",
            33,
            "Metadata with an x-default language alternative is backed by a catalog Lang.",
            metadata_lang
        ),
        rule!(
            "7.15",
            1,
            "XFA forms are not dynamic (dynamicRender is not required).",
            dynamic_xfa
        ),
        rule!(
            "7.16",
            1,
            "An encrypted file has P permissions with bit 10 (accessibility) set.",
            encryption
        ),
        rule!(
            "7.18.3",
            1,
            "Pages with annotations have Tabs set to S.",
            tabs
        ),
    ]
}

/// Clause 5 and 7.1 (paragraph 8) require properties *in* the XMP metadata, so a file
/// without a Metadata stream, or with malformed XMP, fails them instead of being exempt
/// (PAC reports these files the same way).
pub(super) fn identification(c: &Context<'_>, s: &mut Sink) {
    match &c.xmp {
        None => s.check(false, || {
            Finding::new(
                "the catalog has no Metadata stream, so the file is not identified as PDF/UA",
            )
            .object(c.catalog.obj)
        }),
        Some(Err(e)) => s.check(false, || {
            Finding::new(format!("the XMP metadata is not well-formed: {e}"))
        }),
        Some(Ok(x)) => s.check(x.part.is_some(), || {
            Finding::new("the XMP metadata has no pdfuaid:part")
        }),
    }
}

fn part_is_one(c: &Context<'_>, s: &mut Sink) {
    if let Some(p) = c.xmp().and_then(|x| x.part.as_ref()) {
        s.check(p.value == "1", || {
            Finding::new(format!("pdfuaid:part is \"{}\"", p.value))
        });
    }
}

pub(super) fn prefix_rule(prop: Option<&crate::xmp::Property>, name: &str, s: &mut Sink) {
    if let Some(p) = prop {
        let prefix = p.prefix.as_deref().unwrap_or("");
        s.check(prefix == "pdfuaid", || {
            Finding::new(format!(
                "the {name} property uses the prefix \"{prefix}\" instead of \"pdfuaid\""
            ))
        });
    }
}

pub(super) fn part_prefix(c: &Context<'_>, s: &mut Sink) {
    prefix_rule(c.xmp().and_then(|x| x.part.as_ref()), "part", s);
}

fn amd_prefix(c: &Context<'_>, s: &mut Sink) {
    prefix_rule(c.xmp().and_then(|x| x.amd.as_ref()), "amd", s);
}

fn corr_prefix(c: &Context<'_>, s: &mut Sink) {
    prefix_rule(c.xmp().and_then(|x| x.corr.as_ref()), "corr", s);
}

fn header(c: &Context<'_>, s: &mut Sink) {
    let bytes = c.doc.bytes();
    let line_end = bytes
        .iter()
        .position(|&b| b == b'\n' || b == b'\r')
        .unwrap_or(bytes.len());
    let line = &bytes[..line_end];
    let ok = line.len() == 8 && line.starts_with(b"%PDF-1.") && (b'0'..=b'7').contains(&line[7]);
    s.check(ok, || {
        Finding::new(format!(
            "the first line is \"{}\"",
            String::from_utf8_lossy(&line[..line.len().min(32)])
        ))
    });
}

pub(super) fn marked(c: &Context<'_>, s: &mut Sink) {
    s.check(c.catalog.marked == Some(true), || {
        Finding::new(match c.catalog.marked {
            None => "the catalog has no MarkInfo Marked entry".to_string(),
            Some(v) => format!("MarkInfo Marked is {v}"),
        })
        .object(c.catalog.obj)
    });
}

fn suspects(c: &Context<'_>, s: &mut Sink) {
    s.check(c.catalog.suspects != Some(true), || {
        Finding::new("MarkInfo Suspects is true").object(c.catalog.obj)
    });
}

pub(super) fn metadata(c: &Context<'_>, s: &mut Sink) {
    s.check(c.catalog.xmp.is_some(), || {
        Finding::new("the catalog has no Metadata stream").object(c.catalog.obj)
    });
}

pub(super) fn dc_title(c: &Context<'_>, s: &mut Sink) {
    match &c.xmp {
        None => s.check(false, || {
            Finding::new("the catalog has no Metadata stream, so there is no dc:title")
                .object(c.catalog.obj)
        }),
        Some(Err(e)) => s.check(false, || {
            Finding::new(format!("the XMP metadata is not well-formed: {e}"))
        }),
        Some(Ok(x)) => s.check(x.dc_title.is_some(), || {
            Finding::new("the XMP metadata has no dc:title")
        }),
    }
}

pub(super) fn display_doc_title(c: &Context<'_>, s: &mut Sink) {
    s.check(c.catalog.display_doc_title == Some(true), || {
        Finding::new(match c.catalog.display_doc_title {
            None => "the catalog has no ViewerPreferences DisplayDocTitle entry".to_string(),
            Some(v) => format!("DisplayDocTitle is {v}"),
        })
        .object(c.catalog.obj)
    });
}

pub(super) fn struct_tree_root(c: &Context<'_>, s: &mut Sink) {
    s.check(c.catalog.has_struct_tree, || {
        Finding::new("the catalog has no StructTreeRoot").object(c.catalog.obj)
    });
}

/// `[a-zA-Z]{1,8}(-[a-zA-Z0-9]{1,8})*` (RFC 3066 language tag syntax).
pub(super) fn is_language_tag(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let primary = parts.next().unwrap_or("");
    let valid = |p: &str, alpha_only: bool| {
        (1..=8).contains(&p.len())
            && p.chars().all(|ch| {
                if alpha_only {
                    ch.is_ascii_alphabetic()
                } else {
                    ch.is_ascii_alphanumeric()
                }
            })
    };
    valid(primary, true) && parts.all(|p| valid(p, false))
}

pub(super) fn lang_syntax(c: &Context<'_>, s: &mut Sink) {
    if let Some(lang) = &c.catalog.lang {
        s.check(is_language_tag(lang), || {
            Finding::new(format!(
                "the catalog Lang \"{lang}\" is not a valid language tag"
            ))
            .object(c.catalog.obj)
        });
    }
    if let Some(tree) = &c.tree {
        for (i, e) in tree.elements.iter().enumerate() {
            if let Some(lang) = &e.lang {
                s.check(is_language_tag(lang), || {
                    Finding::new(format!("Lang \"{lang}\" is not a valid language tag"))
                        .object(e.obj)
                        .path(tree.path(a11y_pdf_model::ElemId(i)))
                });
            }
        }
    }
    for p in &c.content.pages {
        for (tag, lang) in &p.property_langs {
            s.check(is_language_tag(lang), || {
                Finding::new(format!(
                    "marked content /{tag} has Lang \"{lang}\", which is not a valid language tag"
                ))
                .page(p.index)
            });
        }
    }
}

fn metadata_lang(c: &Context<'_>, s: &mut Sink) {
    if let Some(x) = c.xmp() {
        for _ in 0..x.x_default_alternatives {
            s.check(c.has_catalog_lang(), || {
                Finding::new("the metadata has an x-default language alternative but the catalog has no Lang")
            });
        }
    }
}

/// Concatenated XFA packets of the AcroForm, if any.
fn xfa_data(c: &Context<'_>) -> Option<Vec<u8>> {
    let xref = c.doc.pdf().xref();
    let catalog: Dict<'_> = xref.get(xref.root_id())?;
    let acroform = catalog.get::<Dict<'_>>(b"AcroForm")?;
    match acroform.get::<Object<'_>>(b"XFA")? {
        Object::Stream(s) => s.decoded().ok().map(|d| d.into_owned()),
        Object::Array(a) => Some(packets(&a)),
        _ => None,
    }
}

fn packets(a: &Array<'_>) -> Vec<u8> {
    a.iter::<Object<'_>>()
        .filter_map(|o| match o {
            Object::Stream(s) => s.decoded().ok().map(|d| d.into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .concat()
}

fn dynamic_xfa(c: &Context<'_>, s: &mut Sink) {
    let Some(xfa) = xfa_data(c) else { return };
    let text = String::from_utf8_lossy(&xfa);
    let dynamic = text
        .match_indices("<dynamicRender")
        .filter_map(|(i, _)| {
            let rest = &text[i..];
            let open_end = rest.find('>')?;
            let close = rest.find("</dynamicRender")?;
            Some(rest[open_end + 1..close].trim().to_string())
        })
        .any(|v| v == "required");
    s.check(!dynamic, || {
        Finding::new("the XFA configuration sets dynamicRender to required")
    });
}

fn encryption(c: &Context<'_>, s: &mut Sink) {
    if let Some(e) = c.doc.encryption() {
        s.check(e.permissions.is_some_and(|p| p & 512 != 0), || {
            Finding::new(match e.permissions {
                None => "the encryption dictionary has no P entry".to_string(),
                Some(p) => format!("P is {p}: bit 10 (extract for accessibility) is not set"),
            })
            .object(Some(e.obj))
        });
    }
}

fn tabs(c: &Context<'_>, s: &mut Sink) {
    for p in c.pages.iter().filter(|p| p.annotation_count > 0) {
        s.check(p.tabs.as_deref() == Some("S"), || {
            Finding::new(match &p.tabs {
                None => format!(
                    "page has {} annotations and no Tabs entry",
                    p.annotation_count
                ),
                Some(t) => format!(
                    "page has {} annotations and Tabs is {t}",
                    p.annotation_count
                ),
            })
            .page(p.index)
            .object(p.obj)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::is_language_tag;

    #[test]
    fn language_tags() {
        for ok in [
            "en",
            "en-US",
            "zh-Hant-TW",
            "x-default",
            "i-klingon",
            "abcdefgh-12345678",
        ] {
            assert!(is_language_tag(ok), "{ok}");
        }
        for bad in ["", "-", "en_US", "en-", "abcdefghi", "e1", "en-toolongsub"] {
            assert!(!is_language_tag(bad), "{bad}");
        }
    }
}
