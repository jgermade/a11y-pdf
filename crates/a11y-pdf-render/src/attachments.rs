//! Files attached to the PDF, from `<link rel="attachment">` or [`RenderOptions`].
//!
//! [`RenderOptions`]: crate::pdf::RenderOptions

use std::collections::HashSet;
use std::str::FromStr;

use krilla::Data;
use krilla::embed::{AssociationKind, EmbeddedFile, MimeType};
use krilla::metadata::DateTime;

use crate::dom::Document;

/// A file to attach to the PDF.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Attachment {
    /// The file name readers show. A number is added when two attachments have the same.
    pub name: String,
    /// The file.
    pub data: Vec<u8>,
    /// Its media type, as `text/xml`; from the extension of the name when `None`.
    pub mime_type: Option<String>,
    /// What it is, for people. Without one, the name is used, with a warning.
    pub description: Option<String>,
    /// How it relates to the document.
    pub relationship: Relationship,
}

/// How an attachment relates to the document (`AFRelationship`; only PDF/A-3 has it).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Relationship {
    /// The document was made from it.
    Source,
    /// The data shown in the document, for example in a table or a chart.
    Data,
    /// The same content in another form.
    Alternative,
    /// More material for the document.
    Supplement,
    /// None of the others, or not known.
    #[default]
    Unspecified,
}

/// Reads `source`, `data`, `alternative`, `supplement` or `unspecified`, in any case.
impl FromStr for Relationship {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "source" => Ok(Relationship::Source),
            "data" => Ok(Relationship::Data),
            "alternative" => Ok(Relationship::Alternative),
            "supplement" => Ok(Relationship::Supplement),
            "unspecified" => Ok(Relationship::Unspecified),
            _ => Err(format!(
                "unknown relationship `{s}` (one of source, data, alternative, supplement, \
                 unspecified)"
            )),
        }
    }
}

impl Attachment {
    /// The file for `krilla`, dated as the document. Everything PDF/A-3 needs is given
    /// but the date, which the document may not have.
    pub(crate) fn to_krilla(&self, date: Option<DateTime>) -> EmbeddedFile {
        let mime = self
            .mime_type
            .as_deref()
            .and_then(|m| MimeType::new(m.split(';').next().unwrap_or(m).trim()))
            .or_else(|| MimeType::new(mime_type_of(&self.name)));
        EmbeddedFile {
            path: self.name.clone(),
            mime_type: mime,
            description: Some(self.description().unwrap_or(&self.name).to_owned()),
            association_kind: match self.relationship {
                Relationship::Source => AssociationKind::Source,
                Relationship::Data => AssociationKind::Data,
                Relationship::Alternative => AssociationKind::Alternative,
                Relationship::Supplement => AssociationKind::Supplement,
                Relationship::Unspecified => AssociationKind::Unspecified,
            },
            data: Data::from(self.data.clone()),
            modification_date: date,
            compress: None,
            location: None,
        }
    }

    /// The description, when there is one with text.
    pub(crate) fn description(&self) -> Option<&str> {
        self.description
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty())
    }
}

/// The attachments of a document: those of its `<link rel="attachment">` elements, with
/// their URLs that could not be loaded, and the `extra` ones after them.
///
/// `href` is the file, `title` its description, `type` its media type, `download` its
/// name (or else the last part of the URL) and `data-relationship` its [`Relationship`].
pub(crate) fn collect(
    doc: &Document,
    extra: &[Attachment],
    load: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> (Vec<Attachment>, Vec<String>) {
    let mut out = Vec::new();
    let mut unloaded = Vec::new();
    for node in doc.descendants(Document::ROOT) {
        let Some(e) = doc.element(node).filter(|e| e.is_html("link")) else {
            continue;
        };
        let is_attachment = e.attr("rel").is_some_and(|r| {
            r.split_ascii_whitespace()
                .any(|w| w.eq_ignore_ascii_case("attachment"))
        });
        let Some(href) = e.attr("href").map(str::trim).filter(|h| !h.is_empty()) else {
            continue;
        };
        if !is_attachment {
            continue;
        }
        let Some(data) = load(href) else {
            unloaded.push(href.to_owned());
            continue;
        };
        let media_type = e
            .attr("type")
            .or_else(|| data_url_type(href))
            .map(str::to_owned);
        out.push(Attachment {
            name: e
                .attr("download")
                .map(str::to_owned)
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| name_of(href)),
            data,
            mime_type: media_type,
            description: e.attr("title").map(str::to_owned),
            relationship: e
                .attr("data-relationship")
                .and_then(|r| r.parse().ok())
                .unwrap_or_default(),
        });
    }
    out.extend_from_slice(extra);
    let mut used = HashSet::new();
    for a in &mut out {
        a.name = unique(&clean_name(&a.name), &mut used);
    }
    (out, unloaded)
}

/// The media type of a `data:` URL, without parameters.
fn data_url_type(url: &str) -> Option<&str> {
    let rest = url
        .get(..5)
        .filter(|s| s.eq_ignore_ascii_case("data:"))
        .and(url.get(5..))?;
    let header = rest.split_once(',')?.0;
    header.split(';').next().filter(|t| !t.is_empty())
}

/// The file name in a URL: the last part of its path.
fn name_of(url: &str) -> String {
    if url
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("data:"))
    {
        return String::new();
    }
    let path = url.split(['#', '?']).next().unwrap_or(url);
    let last = path.rsplit('/').next().unwrap_or(path);
    String::from_utf8_lossy(&crate::pdf::percent_decode(last)).into_owned()
}

/// A file name that is only a name: readers save attachments under it, so it cannot lead
/// to another directory.
fn clean_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let clean: String = last.chars().filter(|c| !c.is_control()).collect();
    match clean.trim() {
        "" | "." | ".." => "attachment".to_owned(),
        s => s.to_owned(),
    }
}

/// `name`, or `name-2.ext`, `name-3.ext`... when it is already used.
fn unique(name: &str, used: &mut HashSet<String>) -> String {
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name, ""),
    };
    let mut candidate = name.to_owned();
    let mut n = 2;
    // Some systems do not tell upper and lower case apart.
    while !used.insert(candidate.to_lowercase()) {
        candidate = format!("{stem}-{n}{ext}");
        n += 1;
    }
    candidate
}

/// The media type for a file name.
fn mime_type_of(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    match ext.to_ascii_lowercase().as_str() {
        "xml" => "text/xml",
        "csv" => "text/csv",
        "txt" | "md" => "text/plain",
        "html" | "htm" => "text/html",
        "json" => "application/json",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        "mp3" => "audio/mpeg",
        "mp4" => "video/mp4",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "odt" => "application/vnd.oasis.opendocument.text",
        "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(name_of("a/b/my%20data.csv?x=1#y"), "my data.csv");
        assert_eq!(name_of("data:text/csv,a"), "");
        assert_eq!(clean_name("..\\..\\x\u{0}.exe"), "x.exe");
        assert_eq!(clean_name("%2e%2e/.."), "attachment");
        assert_eq!(clean_name("ñandú.xml"), "ñandú.xml");
        let mut used = HashSet::new();
        let names = ["a.xml", "A.xml", "a.xml", ".rc", ".rc"].map(|n| unique(n, &mut used));
        assert_eq!(names, ["a.xml", "A-2.xml", "a-3.xml", ".rc", ".rc-2"]);
    }

    #[test]
    fn media_types() {
        assert_eq!(mime_type_of("a.XML"), "text/xml");
        assert_eq!(mime_type_of("noext"), "application/octet-stream");
        assert_eq!(data_url_type("data:text/csv;base64,eA=="), Some("text/csv"));
        assert_eq!(data_url_type("data:,x"), None);
        assert_eq!(data_url_type("a.csv"), None);
    }
}
