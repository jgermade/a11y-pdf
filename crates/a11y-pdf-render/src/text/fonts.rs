//! The font database: the bundled fonts, `@font-face` fonts and font fallback.

use std::sync::{Arc, OnceLock};

use a11y_pdf_fonts::{BundledFont, Generic};
use cssparser::{Parser, Token};
use parley::FontContext;
use parley::fontique::{
    Blob, Collection, CollectionOptions, FontInfoOverride, FontStyle, FontWeight, GenericFamily,
    SourceCache,
};

use crate::css::Declaration;

/// Loads a font file by URL (as written in the style sheet); `None` if it cannot be
/// loaded.
pub type FontLoadFn<'a> = dyn Fn(&str) -> Option<Vec<u8>> + 'a;

/// What could not be loaded from `@font-face` rules.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FontFaceDiagnostics {
    /// Rules without a usable `font-family` or `src`.
    pub invalid_rules: usize,
    /// Font URLs that could not be loaded or are not in a supported format, with the
    /// reason.
    pub unloaded: Vec<(String, &'static str)>,
}

/// The fonts available to the renderer.
///
/// Only bundled fonts and fonts added explicitly (including `@font-face` fonts) are
/// used; system fonts never are, so output is the same on every machine and in wasm.
#[derive(Clone)]
pub struct FontDb {
    pub(crate) cx: FontContext,
    /// The bundled family names, used as the fallback list after every font stack.
    fallback: Vec<String>,
    /// The families serving each generic family, in preference order.
    generics: Vec<(Generic, String)>,
    /// Every font file added (shared with the collection), for the SVG text renderer.
    files: Vec<Blob<u8>>,
    /// The font database for SVG text, made when first needed after a change.
    svg: Arc<OnceLock<Arc<usvg::fontdb::Database>>>,
}

impl Default for FontDb {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for FontDb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FontDb")
            .field("fallback", &self.fallback)
            .finish_non_exhaustive()
    }
}

impl FontDb {
    /// A database with the fonts bundled by the enabled Cargo features.
    pub fn new() -> Self {
        let mut db = Self::empty();
        for font in a11y_pdf_fonts::bundled() {
            db.add_bundled(&font);
        }
        db.set_generics();
        db
    }

    /// A database without any font.
    pub fn empty() -> Self {
        Self {
            cx: FontContext {
                collection: Collection::new(CollectionOptions {
                    shared: false,
                    system_fonts: false,
                }),
                source_cache: SourceCache::default(),
            },
            fallback: Vec::new(),
            generics: Vec::new(),
            files: Vec::new(),
            svg: Arc::default(),
        }
    }

    fn add_bundled(&mut self, font: &BundledFont) {
        let data = Blob::new(Arc::new(font.data));
        self.cx.collection.register_fonts(data.clone(), None);
        self.files.push(data);
        self.svg = Arc::default();
        self.serve(font.generic, font.family);
    }

    /// Makes `family` serve `generic` (after the families already serving it) and the
    /// fallback list.
    fn serve(&mut self, generic: Generic, family: &str) {
        if !self.fallback.iter().any(|f| f == family) {
            self.fallback.push(family.to_owned());
        }
        if !self
            .generics
            .iter()
            .any(|(g, f)| *g == generic && f == family)
        {
            self.generics.push((generic, family.to_owned()));
            self.svg = Arc::default();
        }
    }

    /// The fonts for text in SVG images: the same files, with the generic families
    /// mapped to the first family serving each.
    pub(crate) fn svg_fonts(&self) -> Arc<usvg::fontdb::Database> {
        self.svg
            .get_or_init(|| {
                let mut db = usvg::fontdb::Database::new();
                for file in &self.files {
                    db.load_font_source(usvg::fontdb::Source::Binary(Arc::new(file.clone())));
                }
                let first = |generic: Generic| {
                    self.generics
                        .iter()
                        .find(|(g, _)| *g == generic)
                        .map(|(_, f)| f.clone())
                };
                if let Some(f) = first(Generic::Serif) {
                    db.set_serif_family(f);
                }
                if let Some(f) = first(Generic::SansSerif) {
                    db.set_sans_serif_family(f);
                }
                if let Some(f) = first(Generic::Monospace) {
                    db.set_monospace_family(f);
                }
                Arc::new(db)
            })
            .clone()
    }

    /// Adds a TrueType, OpenType, WOFF or WOFF2 font that serves a generic family, as
    /// the bundled fonts do: CSS `serif`, `sans-serif` or `monospace` (and the generic
    /// families mapped to them) use it, and every font stack falls back to it. For a
    /// build without bundled fonts (WebAssembly pages that load their own), call it for
    /// each face before rendering; the first family added for a generic family is the
    /// one it means. Returns the family names it was registered under; empty if the
    /// data is not a supported font.
    pub fn add_generic_font(&mut self, data: Vec<u8>, generic: Generic) -> Vec<String> {
        let data = match font_format(&data) {
            Some(FontFormat::Sfnt) => data,
            Some(FontFormat::Woff) => match decode_woff(&data, wuff::decompress_woff1) {
                Some(sfnt) => sfnt,
                None => return Vec::new(),
            },
            Some(FontFormat::Woff2) => match decode_woff(&data, wuff::decompress_woff2) {
                Some(sfnt) => sfnt,
                None => return Vec::new(),
            },
            None => return Vec::new(),
        };
        let names = self.add_font(data, None, None, None);
        for name in &names {
            self.serve(generic, name);
        }
        self.set_generics();
        names
    }

    /// The font of fillable form fields: the regular sans-serif one, if it is TrueType.
    pub(crate) fn form_font(&mut self) -> Option<crate::acroform::FormFont> {
        let families: Vec<_> = self
            .cx
            .collection
            .generic_families(GenericFamily::SansSerif)
            .collect();
        families.into_iter().find_map(|id| {
            let family = self.cx.collection.family(id)?;
            let info = family.default_font()?;
            let data = info.load(Some(&mut self.cx.source_cache))?;
            crate::acroform::FormFont::new(data.as_ref(), info.index())
        })
    }

    /// Maps the CSS generic families to the bundled families.
    fn set_generics(&mut self) {
        let ids = |db: &mut Self, generic: Generic| {
            let names: Vec<String> = db
                .generics
                .iter()
                .filter(|(g, _)| *g == generic)
                .map(|(_, f)| f.clone())
                .collect();
            names
                .iter()
                .filter_map(|name| db.cx.collection.family_id(name))
                .collect::<Vec<_>>()
        };
        let serif = ids(self, Generic::Serif);
        let sans = ids(self, Generic::SansSerif);
        let mono = ids(self, Generic::Monospace);
        let c = &mut self.cx.collection;
        for g in [
            GenericFamily::Serif,
            GenericFamily::Cursive,
            GenericFamily::Fantasy,
            GenericFamily::UiSerif,
        ] {
            c.set_generic_families(g, serif.iter().copied());
        }
        for g in [
            GenericFamily::SansSerif,
            GenericFamily::SystemUi,
            GenericFamily::UiSansSerif,
            GenericFamily::UiRounded,
            GenericFamily::Emoji,
            GenericFamily::Math,
            GenericFamily::FangSong,
        ] {
            c.set_generic_families(g, sans.iter().copied());
        }
        for g in [GenericFamily::Monospace, GenericFamily::UiMonospace] {
            c.set_generic_families(g, mono.iter().copied());
        }
    }

    /// Adds a TrueType or OpenType font (or collection), optionally under another
    /// family name and with a given weight and style. Returns the family names it was
    /// registered under; empty if the data is not a supported font.
    pub fn add_font(
        &mut self,
        data: Vec<u8>,
        family: Option<&str>,
        weight: Option<u16>,
        italic: Option<bool>,
    ) -> Vec<String> {
        if font_format(&data) != Some(FontFormat::Sfnt) {
            return Vec::new();
        }
        let info = FontInfoOverride {
            family_name: family,
            weight: weight.map(|w| FontWeight::new(f32::from(w))),
            style: italic.map(|i| {
                if i {
                    FontStyle::Italic
                } else {
                    FontStyle::Normal
                }
            }),
            ..Default::default()
        };
        let blob = Blob::from(data);
        let added = self.cx.collection.register_fonts(blob.clone(), Some(info));
        if !added.is_empty() {
            self.files.push(blob);
            self.svg = Arc::default();
        }
        let mut names = Vec::new();
        for (id, _) in added {
            if let Some(name) = self.cx.collection.family_name(id)
                && !names.iter().any(|n| n == name)
            {
                names.push(name.to_owned());
            }
        }
        names
    }

    /// Adds the fonts of `@font-face` rules, loading their `src` URLs with `load`.
    /// The first source of each rule that loads and is supported is used.
    pub fn add_font_faces(
        &mut self,
        faces: &[Vec<Declaration>],
        load: &FontLoadFn<'_>,
    ) -> FontFaceDiagnostics {
        let mut diagnostics = FontFaceDiagnostics::default();
        for face in faces {
            let get = |name: &str| {
                face.iter()
                    .rev()
                    .find(|d| d.name.eq_ignore_ascii_case(name))
                    .map(|d| d.value.as_str())
            };
            let Some(family) = get("font-family").and_then(parse_family_name) else {
                diagnostics.invalid_rules += 1;
                continue;
            };
            let sources = get("src").map(parse_src).unwrap_or_default();
            if sources.is_empty() {
                diagnostics.invalid_rules += 1;
                continue;
            }
            let weight = get("font-weight").and_then(parse_weight);
            let italic = get("font-style").map(|s| {
                let s = s.trim().to_ascii_lowercase();
                s.starts_with("italic") || s.starts_with("oblique")
            });
            let mut failures = Vec::new();
            let mut added = false;
            for source in sources {
                let url = match source {
                    Source::Url(url) => url,
                    // System fonts are never used.
                    Source::Local => continue,
                };
                let Some(data) = load(&url) else {
                    failures.push((url, "not found"));
                    continue;
                };
                let data = match font_format(&data) {
                    Some(FontFormat::Sfnt) => data,
                    Some(FontFormat::Woff) => match decode_woff(&data, wuff::decompress_woff1) {
                        Some(sfnt) => sfnt,
                        None => {
                            failures.push((url, "invalid WOFF font"));
                            continue;
                        }
                    },
                    Some(FontFormat::Woff2) => match decode_woff(&data, wuff::decompress_woff2) {
                        Some(sfnt) => sfnt,
                        None => {
                            failures.push((url, "invalid WOFF2 font"));
                            continue;
                        }
                    },
                    None => {
                        failures.push((url, "not a font"));
                        continue;
                    }
                };
                added = !self
                    .add_font(data, Some(&family), weight, italic)
                    .is_empty();
                if added {
                    break;
                }
                failures.push((url, "invalid font"));
            }
            if !added {
                diagnostics.unloaded.extend(failures);
            }
        }
        diagnostics
    }

    /// The family names of every font in the database.
    pub fn family_names(&mut self) -> Vec<String> {
        let mut names: Vec<String> = self
            .cx
            .collection
            .family_names()
            .map(str::to_owned)
            .collect();
        names.sort();
        names
    }

    /// The bundled family names and those added with
    /// [`FontDb::add_generic_font`], in fallback order.
    pub fn fallback_families(&self) -> &[String] {
        &self.fallback
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FontFormat {
    /// TrueType or OpenType, or a collection of them.
    Sfnt,
    Woff,
    Woff2,
}

/// The largest uncompressed font a WOFF or WOFF2 file may declare (64 MiB): a small file
/// cannot make the decoder allocate more.
const MAX_SFNT_SIZE: u32 = 64 << 20;

/// TrueType or OpenType data of a WOFF or WOFF2 file, `None` when it is invalid or declares
/// a font larger than [`MAX_SFNT_SIZE`].
fn decode_woff(
    data: &[u8],
    decode: fn(&[u8]) -> Result<Vec<u8>, wuff::WuffErr>,
) -> Option<Vec<u8>> {
    // Both headers hold `totalSfntSize` at offset 16.
    let total = u32::from_be_bytes(data.get(16..20)?.try_into().ok()?);
    if total > MAX_SFNT_SIZE {
        return None;
    }
    let sfnt = decode(data).ok()?;
    (matches!(font_format(&sfnt), Some(FontFormat::Sfnt)) && sfnt.len() <= MAX_SFNT_SIZE as usize)
        .then_some(sfnt)
}

fn font_format(data: &[u8]) -> Option<FontFormat> {
    match data.get(..4)? {
        [0, 1, 0, 0] | b"OTTO" | b"true" | b"ttcf" => Some(FontFormat::Sfnt),
        b"wOFF" => Some(FontFormat::Woff),
        b"wOF2" => Some(FontFormat::Woff2),
        _ => None,
    }
}

enum Source {
    Url(String),
    Local,
}

/// The `font-family` descriptor: one family name.
fn parse_family_name(value: &str) -> Option<String> {
    let mut parser = Parser::new(value);
    let name = family_name(&mut parser)?;
    parser.is_exhausted().then_some(name)
}

/// A quoted family name or a sequence of identifiers.
fn family_name(parser: &mut Parser) -> Option<String> {
    if let Ok(s) = parser.try_parse(|p| p.expect_string().map(|s| s.to_string())) {
        return Some(s);
    }
    let mut words: Vec<String> = Vec::new();
    while let Ok(w) = parser.try_parse(|p| p.expect_ident().map(|s| s.to_string())) {
        words.push(w);
    }
    (!words.is_empty()).then(|| words.join(" "))
}

/// The `src` descriptor: `url(...)` and `local(...)` sources, in order. Format hints
/// are ignored; the data is sniffed instead.
fn parse_src(value: &str) -> Vec<Source> {
    let mut parser = Parser::new(value);
    let mut sources = Vec::new();
    loop {
        let source = parser.parse_until_before(cssparser::Delimiter::Comma, |p| {
            let mut found = None;
            while let Ok(token) = p.next() {
                match token.clone() {
                    Token::UnquotedUrl(url) if found.is_none() => {
                        found = Some(Source::Url(url.to_string()));
                    }
                    Token::Function(name) if found.is_none() => {
                        let name = name.to_ascii_lowercase();
                        found = p
                            .parse_nested_block(|p| {
                                Ok::<_, cssparser::ParseError<()>>(match name.as_str() {
                                    "url" => {
                                        p.expect_string().ok().map(|s| Source::Url(s.to_string()))
                                    }
                                    "local" => family_name(p).map(|_| Source::Local),
                                    _ => None,
                                })
                            })
                            .ok()
                            .flatten();
                    }
                    _ => {}
                }
            }
            Ok::<_, cssparser::ParseError<()>>(found)
        });
        if let Ok(Some(source)) = source {
            sources.push(source);
        }
        if parser.next().is_err() {
            break;
        }
    }
    sources
}

/// The `font-weight` descriptor; for a range, its start.
fn parse_weight(value: &str) -> Option<u16> {
    let first = value.split_whitespace().next()?.to_ascii_lowercase();
    match first.as_str() {
        "normal" => Some(400),
        "bold" => Some(700),
        n => n
            .parse::<f32>()
            .ok()
            .filter(|w| (1.0..=1000.0).contains(w))
            .map(|w| w as u16),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn src_descriptor() {
        let sources = parse_src(
            "local('Foo Bar'), url(a.woff2) format('woff2'), url(\"b.ttf\") format(truetype)",
        );
        let urls: Vec<String> = sources
            .into_iter()
            .map(|s| match s {
                Source::Url(u) => format!("url {u}"),
                Source::Local => "local".to_owned(),
            })
            .collect();
        assert_eq!(urls, ["local", "url a.woff2", "url b.ttf"]);
    }

    #[test]
    fn descriptors() {
        assert_eq!(parse_family_name("'My Font'").as_deref(), Some("My Font"));
        assert_eq!(parse_family_name("My  Font").as_deref(), Some("My Font"));
        assert_eq!(parse_family_name("a, b"), None);
        assert_eq!(parse_weight("bold"), Some(700));
        assert_eq!(parse_weight("300 700"), Some(300));
    }
}
