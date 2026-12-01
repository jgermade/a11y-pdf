//! Document loading and catalog-level information.

use std::sync::Arc;

use hayro_syntax::object::{Array, Dict, Name, Stream, String as PdfString};
use hayro_syntax::{DecryptionError, LoadPdfError, Pdf, PdfData};

use crate::annotations::{self, Annotation, Field};
use crate::content::{self, ContentAnalysis, Fonts, PageContent};
use crate::objref::ObjRef;
use crate::structure::StructTree;
use crate::syntax::{self, SyntaxReport};
use crate::text::decode_text_string;

/// Why a document could not be loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadErrorKind {
    /// Encrypted with a user password, which was not provided.
    PasswordProtected,
    /// Encrypted with an unsupported or invalid security handler.
    Encryption,
    /// Not a readable PDF.
    Invalid,
}

/// A document that could not be loaded, with the file-structure diagnostics that explain why.
#[derive(Debug, Clone)]
pub struct LoadError {
    /// What went wrong.
    pub kind: LoadErrorKind,
    /// File-structure validation of the bytes.
    pub syntax: Box<SyntaxReport>,
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let what = match self.kind {
            LoadErrorKind::PasswordProtected => "the document is password-protected",
            LoadErrorKind::Encryption => "the document uses unsupported or invalid encryption",
            LoadErrorKind::Invalid => "the file is not a readable PDF",
        };
        write!(
            f,
            "{what} ({} file-structure diagnostics)",
            self.syntax.diagnostics.len()
        )
    }
}

impl std::error::Error for LoadError {}

/// Catalog-level information relevant to accessibility.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Catalog {
    /// The catalog object.
    pub obj: Option<ObjRef>,
    /// Natural language (`/Lang`).
    pub lang: Option<String>,
    /// `/MarkInfo /Marked`.
    pub marked: Option<bool>,
    /// `/MarkInfo /Suspects`.
    pub suspects: Option<bool>,
    /// `/ViewerPreferences /DisplayDocTitle`.
    pub display_doc_title: Option<bool>,
    /// Whether `/StructTreeRoot` is present.
    pub has_struct_tree: bool,
    /// Whether `/Outlines` is present.
    pub has_outlines: bool,
    /// Whether `/AcroForm` is present.
    pub has_acroform: bool,
    /// Whether `/AcroForm /XFA` is present.
    pub has_xfa: bool,
    /// `/NeedsRendering` in the catalog (dynamic XFA).
    pub needs_rendering: Option<bool>,
    /// Decoded XMP metadata stream (`/Metadata`).
    pub xmp: Option<Vec<u8>>,
}

/// Page-level information relevant to accessibility.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PageInfo {
    /// Zero-based page index.
    pub index: usize,
    /// The page object.
    pub obj: Option<ObjRef>,
    /// `/StructParents` (key into the parent tree for the page's MCIDs).
    pub struct_parents: Option<i64>,
    /// `/Tabs` (tab order).
    pub tabs: Option<String>,
    /// Number of entries in `/Annots`.
    pub annotation_count: usize,
}

/// Encryption dictionary entries relevant to accessibility.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Encryption {
    /// The encryption dictionary.
    pub obj: ObjRef,
    /// `/Filter` (security handler).
    pub filter: Option<String>,
    /// `/P` permission flags.
    pub permissions: Option<i64>,
}

/// A loaded PDF document.
pub struct Document {
    data: Arc<Vec<u8>>,
    pdf: Pdf,
    syntax: SyntaxReport,
}

impl std::fmt::Debug for Document {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Document")
            .field("bytes", &self.data.len())
            .field("syntax", &self.syntax)
            .finish_non_exhaustive()
    }
}

impl Document {
    /// Loads a document and validates its file structure.
    pub fn load(data: impl Into<Vec<u8>>) -> Result<Self, LoadError> {
        let data = Arc::new(data.into());
        match Pdf::new(PdfData::from(data.clone())) {
            Ok(pdf) => {
                let syntax = syntax::validate(&data, Some(&pdf));
                Ok(Self { data, pdf, syntax })
            }
            Err(e) => {
                let kind = match e {
                    LoadPdfError::Decryption(DecryptionError::PasswordProtected) => {
                        LoadErrorKind::PasswordProtected
                    }
                    LoadPdfError::Decryption(_) => LoadErrorKind::Encryption,
                    LoadPdfError::Invalid => LoadErrorKind::Invalid,
                };
                Err(LoadError {
                    kind,
                    syntax: Box::new(syntax::validate(&data, None)),
                })
            }
        }
    }

    /// The raw bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.data
    }

    /// The underlying parser, for checks the model does not cover yet.
    pub fn pdf(&self) -> &Pdf {
        &self.pdf
    }

    /// File-structure validation report.
    pub fn syntax(&self) -> &SyntaxReport {
        &self.syntax
    }

    /// Resolves a dictionary (or the dictionary of a stream) by reference.
    pub fn dict(&self, r: ObjRef) -> Option<Dict<'_>> {
        let xref = self.pdf.xref();
        xref.get::<Dict<'_>>(r.to_hayro()).or_else(|| {
            xref.get::<Stream<'_>>(r.to_hayro())
                .map(|s| s.dict().clone())
        })
    }

    fn catalog_dict(&self) -> Option<Dict<'_>> {
        self.pdf.xref().get(self.pdf.xref().root_id())
    }

    /// Catalog-level information.
    pub fn catalog(&self) -> Catalog {
        let Some(cat) = self.catalog_dict() else {
            return Catalog::default();
        };
        let mark_info = cat.get::<Dict<'_>>(b"MarkInfo");
        let acroform = cat.get::<Dict<'_>>(b"AcroForm");
        Catalog {
            obj: cat.obj_id().map(ObjRef::from),
            lang: cat
                .get::<PdfString<'_>>(b"Lang")
                .map(|s| decode_text_string(s.as_bytes())),
            marked: mark_info.as_ref().and_then(|m| m.get(b"Marked")),
            suspects: mark_info.as_ref().and_then(|m| m.get(b"Suspects")),
            display_doc_title: cat
                .get::<Dict<'_>>(b"ViewerPreferences")
                .and_then(|v| v.get(b"DisplayDocTitle")),
            has_struct_tree: cat.contains_key(b"StructTreeRoot"),
            has_outlines: cat.contains_key(b"Outlines"),
            has_acroform: acroform.is_some(),
            has_xfa: acroform.as_ref().is_some_and(|a| a.contains_key(b"XFA")),
            needs_rendering: cat.get(b"NeedsRendering"),
            xmp: cat
                .get::<Stream<'_>>(b"Metadata")
                .and_then(|s| s.decoded().ok())
                .map(|d| d.into_owned()),
        }
    }

    /// Title from the document information dictionary (`/Info /Title`).
    pub fn info_title(&self) -> Option<String> {
        self.pdf.metadata().title.as_deref().map(decode_text_string)
    }

    /// Encryption dictionary, if the document is encrypted.
    pub fn encryption(&self) -> Option<Encryption> {
        let obj = self.syntax.trailer.encrypt?;
        let d: Dict<'_> = self.pdf.xref().get(obj.to_hayro())?;
        Some(Encryption {
            obj,
            filter: d.get::<Name<'_>>(b"Filter").map(|n| n.as_str().to_string()),
            permissions: d.get(b"P"),
        })
    }

    /// Pages in order.
    pub fn pages(&self) -> Vec<PageInfo> {
        self.pdf
            .pages()
            .iter()
            .enumerate()
            .map(|(index, page)| {
                let raw = page.raw();
                PageInfo {
                    index,
                    obj: raw.obj_id().map(ObjRef::from),
                    struct_parents: raw.get(b"StructParents"),
                    tabs: raw.get::<Name<'_>>(b"Tabs").map(|n| n.as_str().to_string()),
                    annotation_count: raw
                        .get::<Array<'_>>(b"Annots")
                        .map_or(0, |a| a.iter::<Dict<'_>>().count()),
                }
            })
            .collect()
    }

    /// Annotations of every page, in page order.
    pub fn annotations(&self) -> Vec<Annotation> {
        self.pdf
            .pages()
            .iter()
            .enumerate()
            .flat_map(|(i, page)| annotations::read_page(page, i))
            .collect()
    }

    /// Every field of the interactive form (`/AcroForm /Fields`, recursively).
    pub fn form_fields(&self) -> Vec<Field> {
        self.catalog_dict()
            .map(|c| annotations::read_fields(&c, self.pdf.xref()))
            .unwrap_or_default()
    }

    /// Number of items in the document outline (bookmarks).
    pub fn outline_items(&self) -> usize {
        self.catalog_dict()
            .map_or(0, |c| annotations::count_outline_items(&c, self.pdf.xref()))
    }

    /// Marked content and text of every page.
    pub fn page_contents(&self) -> Vec<PageContent> {
        self.analyze_content().pages
    }

    /// Interprets the content of every page once: classified content per page, and the
    /// fonts used to show text with their glyph-level usage.
    pub fn analyze_content(&self) -> ContentAnalysis {
        let cache = hayro_interpret::InterpreterCache::new();
        let mut fonts = Fonts::default();
        let pages = self
            .pdf
            .pages()
            .iter()
            .enumerate()
            .map(|(i, page)| content::read_page(page, i, &cache, &mut fonts))
            .collect();
        ContentAnalysis {
            pages,
            fonts: fonts.infos,
        }
    }

    /// The logical structure tree, if the document has one.
    pub fn structure(&self) -> Option<StructTree> {
        StructTree::read(&self.catalog_dict()?, self.pdf.xref())
    }
}
