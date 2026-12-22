//! The parts of the XMP metadata packet that PDF/UA-1 cares about.

use roxmltree::{Document, Node, ParsingOptions};

const PDFUAID: &str = "http://www.aiim.org/pdfua/ns/id/";
const DC: &str = "http://purl.org/dc/elements/1.1/";
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const XML: &str = "http://www.w3.org/XML/1998/namespace";

/// A simple XMP property.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Property {
    pub value: String,
    /// Namespace prefix used in the packet.
    pub prefix: Option<String>,
}

/// Parsed XMP packet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Xmp {
    pub part: Option<Property>,
    pub amd: Option<Property>,
    pub corr: Option<Property>,
    /// Revision year (PDF/UA-2).
    pub rev: Option<Property>,
    /// `dc:title` alternatives as (language, value).
    pub dc_title: Option<Vec<(Option<String>, String)>>,
    /// Number of language alternatives with an `x-default` entry.
    pub x_default_alternatives: usize,
}

/// The prefix of the qualified name at a position. Several prefixes may be bound to the same
/// namespace, so looking one up by its URL is not enough.
fn prefix_at(node: Node<'_, '_>, start: usize) -> Option<String> {
    let name = node.document().input_text().get(start..)?;
    let end = name.find(|c: char| c.is_whitespace() || matches!(c, '=' | '>' | '/'))?;
    let (prefix, _) = name[..end].split_once(':')?;
    Some(prefix.to_string())
}

fn property(node: Node<'_, '_>, local: &str) -> Option<Property> {
    // Element form: <pdfuaid:part>1</pdfuaid:part>
    if let Some(e) = node.descendants().find(|n| {
        n.is_element() && n.tag_name().namespace() == Some(PDFUAID) && n.tag_name().name() == local
    }) {
        return Some(Property {
            value: e.text().unwrap_or_default().trim().to_string(),
            prefix: prefix_at(node, e.range().start + 1),
        });
    }
    // Attribute form: <rdf:Description pdfuaid:part="1">
    node.descendants().filter(Node::is_element).find_map(|e| {
        let a = e
            .attributes()
            .find(|a| a.namespace() == Some(PDFUAID) && a.name() == local)?;
        Some(Property {
            value: a.value().trim().to_string(),
            prefix: prefix_at(node, a.range_qname().start),
        })
    })
}

/// Parses an XMP packet. Returns an error message when it is not well-formed XML.
pub(crate) fn parse(bytes: &[u8]) -> Result<Xmp, String> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_start_matches('\u{feff}');
    let options = ParsingOptions {
        allow_dtd: true,
        ..ParsingOptions::default()
    };
    let doc = Document::parse_with_options(text, options).map_err(|e| e.to_string())?;
    let root = doc.root();
    let dc_title = root
        .descendants()
        .find(|n| {
            n.is_element() && n.tag_name().namespace() == Some(DC) && n.tag_name().name() == "title"
        })
        .map(|t| {
            t.descendants()
                .filter(|n| {
                    n.is_element()
                        && n.tag_name().namespace() == Some(RDF)
                        && n.tag_name().name() == "li"
                })
                .map(|li| {
                    (
                        li.attribute((XML, "lang")).map(str::to_string),
                        li.text().unwrap_or_default().trim().to_string(),
                    )
                })
                .collect()
        });
    let x_default_alternatives = root
        .descendants()
        .filter(|n| {
            n.is_element() && n.tag_name().namespace() == Some(RDF) && n.tag_name().name() == "Alt"
        })
        .filter(|alt| {
            alt.children()
                .any(|li| li.is_element() && li.attribute((XML, "lang")) == Some("x-default"))
        })
        .count();
    Ok(Xmp {
        part: property(root, "part"),
        amd: property(root, "amd"),
        corr: property(root, "corr"),
        rev: property(root, "rev"),
        dc_title,
        x_default_alternatives,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_identification_and_title() {
        let xmp = br#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:pdfuaid="http://www.aiim.org/pdfua/ns/id/" pdfuaid:part="1"/>
<rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:title><rdf:Alt><rdf:li xml:lang="x-default">Report</rdf:li></rdf:Alt></dc:title>
</rdf:Description></rdf:RDF></x:xmpmeta><?xpacket end="w"?>"#;
        let x = parse(xmp).unwrap();
        assert_eq!(
            x.part,
            Some(Property {
                value: "1".into(),
                prefix: Some("pdfuaid".into())
            })
        );
        assert_eq!(
            x.dc_title,
            Some(vec![(Some("x-default".into()), "Report".into())])
        );
        assert_eq!(x.x_default_alternatives, 1);
    }

    #[test]
    fn element_form_and_other_prefix() {
        let xmp = br#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:ua="http://www.aiim.org/pdfua/ns/id/"><ua:part> 2 </ua:part></rdf:Description>
</rdf:RDF></x:xmpmeta>"#;
        let x = parse(xmp).unwrap();
        assert_eq!(
            x.part,
            Some(Property {
                value: "2".into(),
                prefix: Some("ua".into())
            })
        );
        assert_eq!(x.dc_title, None);
        assert!(parse(b"<not closed").is_err());
    }
}
