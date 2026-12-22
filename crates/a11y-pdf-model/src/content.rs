//! Marked content and text per page (ISO 32000-1, 14.6, 14.7.4 and 14.8.2.2).
//!
//! Content is classified as tagged (inside marked content with an MCID), artifact, or
//! untagged, with its text decoded to Unicode by `hayro-interpret`.
//!
//! `hayro-interpret` does not report when it enters or leaves a form XObject, nor which
//! font dictionary a glyph comes from. An own walk over the operators records, in
//! execution order, the content stream of every marked-content sequence and the font and
//! character codes of every text-showing operator. The interpreter's events are matched
//! against those lists: marked content one by one, glyph runs by their character codes.

use std::collections::{BTreeMap, HashMap};

use hayro_interpret::font::{Glyph, GlyphRun};
use hayro_interpret::hayro_cmap::BfString;
use hayro_interpret::kurbo::{Affine, BezPath, Rect};
use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, RenderContent, SoftMask, interpret_page,
};
use hayro_syntax::content::TypedIter;
use hayro_syntax::content::ops::TypedInstruction;
use hayro_syntax::object::{Dict, Name, Object};
use hayro_syntax::page::{Page, Resources};

use crate::diagnostic::{Diagnostic, DiagnosticCode as Code};
use crate::fonts::{FontCodec, FontInfo, FontKey, WidthCheck, read_font};
use crate::objref::ObjRef;
use crate::text::{decode_text_string, has_private_use};

const MAX_FORM_DEPTH: usize = 32;
/// How many text-showing operators ahead a glyph run may match (skipping hidden ones).
const SHOW_LOOKAHEAD: usize = 64;

/// The content stream a marked-content sequence belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ContentStream {
    /// The page's own content (`/Contents`).
    Page,
    /// A form XObject.
    Form(ObjRef),
}

/// Totals for a group of content.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContentStats {
    /// Text, decoded to Unicode (unmapped glyphs are omitted).
    pub text: String,
    /// Number of glyphs drawn.
    pub glyphs: usize,
    /// Glyphs without a Unicode mapping (Matterhorn checkpoint 10).
    pub unmapped_glyphs: usize,
    /// Paths filled or stroked.
    pub paths: usize,
    /// Images drawn.
    pub images: usize,
    /// Glyphs inside marked content whose property list declares a `Lang`.
    pub glyphs_with_lang: usize,
    /// Glyphs that map to the private use area of Unicode, outside marked content whose
    /// property list has `ActualText` or `Alt`.
    pub private_use_glyphs: usize,
}

impl ContentStats {
    /// Whether nothing was drawn.
    pub fn is_empty(&self) -> bool {
        self.glyphs == 0 && self.paths == 0 && self.images == 0
    }
}

/// Content of one marked-content sequence with an MCID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkedContent {
    /// Stream the MCID belongs to.
    pub stream: ContentStream,
    /// Marked-content identifier.
    pub mcid: i64,
    /// Marked-content tag (`/P`, `/Span`, ...).
    pub tag: String,
    /// What was drawn inside it.
    pub stats: ContentStats,
}

/// Classified content of a page.
#[derive(Debug, Clone, Default)]
pub struct PageContent {
    /// Zero-based page index.
    pub index: usize,
    /// Marked-content sequences with an MCID, in order of appearance.
    pub marked: Vec<MarkedContent>,
    /// Content inside `Artifact` sequences.
    pub artifacts: ContentStats,
    /// Content outside any MCID or artifact (Matterhorn checkpoint 01).
    pub untagged: ContentStats,
    /// Sequences with an MCID opened inside an artifact.
    pub mcid_inside_artifact: usize,
    /// Artifact sequences opened inside content with an MCID.
    pub artifact_inside_mcid: usize,
    /// Artifact sequences that carry an MCID themselves, as (stream, MCID). PDF 2.0 uses
    /// them for Artifact structure elements; whether one is also real content depends on
    /// the element that claims the MCID.
    pub artifacts_with_mcid: Vec<(ContentStream, i64)>,
    /// MCIDs used more than once in the same stream.
    pub duplicate_mcids: Vec<(ContentStream, i64)>,
    /// `Lang` values of marked-content property lists, as (tag, language).
    pub property_langs: Vec<(String, String)>,
    /// `Alt`, `ActualText` and `E` entries of `Span` property lists.
    pub span_texts: Vec<SpanText>,
    /// Problems found while reading the content.
    pub diagnostics: Vec<Diagnostic>,
}

impl PageContent {
    /// Finds the content of an MCID.
    pub fn mcid(&self, stream: ContentStream, mcid: i64) -> Option<&MarkedContent> {
        self.marked
            .iter()
            .find(|m| m.stream == stream && m.mcid == mcid)
    }
}

/// Pages and fonts read from the content of a document.
#[derive(Debug, Clone, Default)]
pub struct ContentAnalysis {
    /// Classified content per page.
    pub pages: Vec<PageContent>,
    /// Fonts used to show text, in order of first use.
    pub fonts: Vec<FontInfo>,
}

impl ContentAnalysis {
    /// Finds a font by key.
    pub fn font(&self, key: &FontKey) -> Option<&FontInfo> {
        self.fonts.iter().find(|f| &f.key == key)
    }
}

/// Fonts seen so far, shared across pages.
#[derive(Default)]
pub(crate) struct Fonts {
    pub(crate) infos: Vec<FontInfo>,
    codecs: Vec<FontCodec>,
    widths: Vec<Option<WidthCheck>>,
    index: HashMap<FontKey, usize>,
}

/// An `Alt`, `ActualText` or `E` entry in the property list of a `Span` sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpanText {
    /// `Alt`, `ActualText` or `E`.
    pub key: &'static str,
    /// Whether the property list itself has a `Lang`.
    pub has_lang: bool,
    /// Whether an enclosing marked-content sequence declares a `Lang`.
    pub inherits_lang: bool,
    /// The innermost enclosing MCID (including this sequence's own), to find the
    /// structure element whose language applies.
    pub mcid: Option<(ContentStream, i64)>,
    /// Whether the value has characters of the private use area of Unicode.
    pub private_use: bool,
}

/// A marked-content sequence as seen by the operator walk.
#[derive(Debug, Clone, PartialEq, Eq)]
struct MarkEvent {
    stream: ContentStream,
    tag: String,
    mcid: Option<i64>,
}

/// A text-showing operator as seen by the operator walk.
struct ShowEvent {
    font: Option<usize>,
    codes: Vec<u32>,
    /// The shown strings, concatenated.
    bytes: Vec<u8>,
}

impl ShowEvent {
    /// Whether a glyph run with these codes comes from this operator. Besides the codes
    /// computed by the walk, the raw bytes read one or two at a time are accepted, so that
    /// runs still match when the interpreter splits codes differently (for example with an
    /// invalid CMap).
    fn matches(&self, codes: &[u32]) -> bool {
        let one_byte = || {
            codes.len() == self.bytes.len()
                && codes
                    .iter()
                    .zip(&self.bytes)
                    .all(|(&c, &b)| c == u32::from(b))
        };
        let two_bytes = || {
            codes.len() * 2 == self.bytes.len()
                && codes
                    .iter()
                    .zip(self.bytes.as_chunks::<2>().0)
                    .all(|(&c, b)| c == u32::from(u16::from_be_bytes(*b)))
        };
        self.codes == codes || one_byte() || two_bytes()
    }
}

/// The part of the graphics state the walk tracks.
#[derive(Debug, Clone, Copy, Default)]
struct TextState {
    font: Option<usize>,
    render_mode: i64,
}

fn mcid_of(properties: &Object<'_>, resources: &Resources<'_>) -> Option<i64> {
    match properties {
        Object::Dict(d) => d.get(b"MCID"),
        Object::Name(n) => resources
            .properties
            .get::<Dict<'_>>(n.as_ref())?
            .get(b"MCID"),
        _ => None,
    }
}

fn is_form(dict: &Dict<'_>) -> bool {
    dict.get::<Name<'_>>(b"Subtype").as_deref() == Some(b"Form".as_slice())
}

struct Walker<'f> {
    page: usize,
    fonts: &'f mut Fonts,
    marks: Vec<MarkEvent>,
    shows: Vec<ShowEvent>,
    visiting: Vec<ObjRef>,
}

impl Walker<'_> {
    fn walk(
        &mut self,
        data: &[u8],
        resources: &Resources<'_>,
        stream: ContentStream,
        mut state: TextState,
    ) {
        let mut saved = Vec::new();
        let mut ops = TypedIter::new(data);
        while let Some(op) = ops.next() {
            match op {
                TypedInstruction::SaveState(_) => saved.push(state),
                TypedInstruction::RestoreState(_) => {
                    if let Some(s) = saved.pop() {
                        state = s;
                    }
                }
                TypedInstruction::TextFont(tf) => state.font = self.font(resources, tf.0, stream),
                TypedInstruction::TextRenderingMode(tr) => state.render_mode = tr.0.as_i64(),
                TypedInstruction::ShowText(t) => self.show(state, &[t.0.as_bytes()]),
                TypedInstruction::NextLineAndShowText(t) => self.show(state, &[t.0.as_bytes()]),
                TypedInstruction::ShowTextWithParameters(t) => self.show(state, &[t.2.as_bytes()]),
                TypedInstruction::ShowTexts(items) => {
                    let strings: Vec<_> = items
                        .0
                        .iter::<Object<'_>>()
                        .filter_map(|o| match o {
                            Object::String(s) => Some(s),
                            _ => None,
                        })
                        .collect();
                    let parts: Vec<&[u8]> = strings.iter().map(|s| s.as_bytes()).collect();
                    self.show(state, &parts);
                }
                TypedInstruction::BeginMarkedContent(bmc) => self.marks.push(MarkEvent {
                    stream,
                    tag: bmc.0.as_str().to_string(),
                    mcid: None,
                }),
                TypedInstruction::BeginMarkedContentWithProperties(bdc) => {
                    self.marks.push(MarkEvent {
                        stream,
                        tag: bdc.0.as_str().to_string(),
                        mcid: mcid_of(bdc.1, resources),
                    })
                }
                TypedInstruction::XObject(x) => {
                    let Some(form) = resources.get_x_object(x.0) else {
                        continue;
                    };
                    let id = ObjRef::from(form.obj_id());
                    if !is_form(form.dict())
                        || self.visiting.contains(&id)
                        || self.visiting.len() >= MAX_FORM_DEPTH
                    {
                        continue;
                    }
                    let Ok(form_data) = form.decoded() else {
                        continue;
                    };
                    let form_resources = form
                        .dict()
                        .get::<Dict<'_>>(b"Resources")
                        .map_or_else(|| resources.clone(), Resources::new);
                    self.visiting.push(id);
                    self.walk(&form_data, &form_resources, ContentStream::Form(id), state);
                    self.visiting.pop();
                }
                _ => {}
            }
        }
    }

    fn font(
        &mut self,
        resources: &Resources<'_>,
        name: &Name<'_>,
        stream: ContentStream,
    ) -> Option<usize> {
        let key = match resources.fonts.get_ref(name.as_ref()) {
            Some(r) => FontKey::Obj(ObjRef::from(r)),
            None => FontKey::Direct {
                page: self.page,
                stream,
                name: name.as_str().to_string(),
            },
        };
        if let Some(&i) = self.fonts.index.get(&key) {
            return Some(i);
        }
        let dict = resources.fonts.get::<Dict<'_>>(name.as_ref())?;
        let i = self.fonts.infos.len();
        self.fonts
            .infos
            .push(read_font(&dict, key.clone(), name.as_str()));
        self.fonts.codecs.push(FontCodec::new(&dict));
        self.fonts.widths.push(WidthCheck::new(&dict));
        self.fonts.index.insert(key, i);
        Some(i)
    }

    fn show(&mut self, state: TextState, parts: &[&[u8]]) {
        let codes: Vec<u32> = parts
            .iter()
            .flat_map(|bytes| match state.font {
                Some(i) => self.fonts.codecs[i].codes(bytes),
                None => bytes.iter().map(|&b| u32::from(b)).collect(),
            })
            .collect();
        if codes.is_empty() {
            return;
        }
        if let Some(i) = state.font {
            let usage = &mut self.fonts.infos[i].usage;
            usage.pages.insert(self.page);
            usage.codes += codes.len();
            if state.render_mode == 3 {
                usage.invisible_codes += codes.len();
            }
        }
        self.shows.push(ShowEvent {
            font: state.font,
            codes,
            bytes: parts.concat(),
        });
    }
}

/// Reads and classifies the content of a page, adding the fonts it uses to `fonts`.
pub(crate) fn read_page<'a>(
    page: &Page<'a>,
    index: usize,
    cache: &InterpreterCache<'a>,
    fonts: &mut Fonts,
) -> PageContent {
    let mut walker = Walker {
        page: index,
        fonts,
        marks: Vec::new(),
        shows: Vec::new(),
        visiting: Vec::new(),
    };
    if let Some(data) = page.page_stream() {
        walker.walk(
            data,
            page.resources(),
            ContentStream::Page,
            TextState::default(),
        );
    }
    let Walker {
        marks,
        shows,
        fonts,
        ..
    } = walker;

    let mut device = Classifier {
        content: PageContent {
            index,
            ..Default::default()
        },
        fonts,
        marks,
        next_mark: 0,
        aligned: true,
        shows,
        next_show: 0,
        last_run: None,
        unattributed_runs: 0,
        stack: Vec::new(),
        by_key: BTreeMap::new(),
    };
    let settings = InterpreterSettings {
        render_content: RenderContent::PAGE,
        ..InterpreterSettings::default()
    };
    let bbox = page.intersected_crop_box();
    let mut ctx = Context::new(
        Affine::IDENTITY,
        Rect::new(bbox.x0, bbox.y0, bbox.x1, bbox.y1),
        cache,
        page.xref(),
        settings,
    );
    interpret_page(page, &mut ctx, &mut device);
    if device.aligned && device.next_mark != device.marks.len() {
        device.misaligned();
    }
    if device.unattributed_runs > 0 {
        device.content.diagnostics.push(Diagnostic::new(
            Code::FontUnresolved,
            format!(
                "page {}: {} glyph runs could not be attributed to a font dictionary",
                index, device.unattributed_runs
            ),
        ));
    }
    device.content
}

/// An open marked-content sequence.
struct Open {
    tag: String,
    mcid: Option<i64>,
    stream: ContentStream,
    has_lang: bool,
    /// Whether its property list has `ActualText` or `Alt`.
    replaced: bool,
}

/// Where drawn content goes.
#[derive(Clone, Copy)]
enum Target {
    Marked(usize),
    Artifact,
    Untagged,
}

fn stats_of(content: &mut PageContent, target: Target) -> &mut ContentStats {
    match target {
        Target::Marked(i) => &mut content.marked[i].stats,
        Target::Artifact => &mut content.artifacts,
        Target::Untagged => &mut content.untagged,
    }
}

/// Signature of the last glyph run, to recognize the stroke half of fill-and-stroke text.
struct LastRun {
    codes: Vec<u32>,
    transforms: Vec<[f64; 6]>,
    fill: bool,
}

struct Classifier<'f> {
    content: PageContent,
    fonts: &'f mut Fonts,
    marks: Vec<MarkEvent>,
    next_mark: usize,
    aligned: bool,
    shows: Vec<ShowEvent>,
    next_show: usize,
    last_run: Option<LastRun>,
    unattributed_runs: usize,
    stack: Vec<Open>,
    by_key: BTreeMap<(ContentStream, i64), usize>,
}

impl Classifier<'_> {
    fn misaligned(&mut self) {
        self.aligned = false;
        self.content.diagnostics.push(Diagnostic::new(
            Code::ContentStreamUnresolved,
            format!(
                "page {}: marked content could not be attributed to its content streams; MCIDs in form XObjects are attributed to the page",
                self.content.index
            ),
        ));
    }

    fn in_artifact(&self) -> bool {
        self.stack.iter().any(|o| o.tag == "Artifact")
    }

    fn target(&self) -> Target {
        if self.in_artifact() {
            return Target::Artifact;
        }
        self.stack
            .iter()
            .rev()
            .find_map(|o| o.mcid.map(|m| (o.stream, m)))
            .and_then(|key| self.by_key.get(&key))
            .map_or(Target::Untagged, |&i| Target::Marked(i))
    }

    /// Finds the text-showing operator that produced a run with these codes.
    fn attribute(&mut self, codes: &[u32]) -> Option<Option<usize>> {
        let end = (self.next_show + SHOW_LOOKAHEAD).min(self.shows.len());
        let j = (self.next_show..end).find(|&j| self.shows[j].matches(codes))?;
        self.next_show = j + 1;
        Some(self.shows[j].font)
    }
}

impl<'a> Device<'a> for Classifier<'_> {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {
        let target = self.target();
        stats_of(&mut self.content, target).paths += 1;
    }

    fn push_clip_path(&mut self, _: &ClipPath) {}

    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, _: DrawProps<'a>, mode: &DrawMode) {
        let codes: Vec<u32> = run.glyphs().iter().map(|g| g.char_code()).collect();
        let transforms: Vec<[f64; 6]> = run
            .glyphs()
            .iter()
            .map(|g| g.transform().as_coeffs())
            .collect();
        // Fill-and-stroke modes draw the same run twice; count it once.
        if matches!(mode, DrawMode::Stroke(_))
            && let Some(last) = &self.last_run
            && last.fill
            && last.codes == codes
            && last.transforms == transforms
        {
            self.last_run = None;
            return;
        }
        let font = match self.attribute(&codes) {
            Some(font) => font,
            None => {
                self.unattributed_runs += 1;
                None
            }
        };
        self.last_run = Some(LastRun {
            codes,
            transforms,
            fill: matches!(mode, DrawMode::Fill(_)),
        });

        let target = self.target();
        let in_lang = self.stack.iter().any(|o| o.has_lang);
        let replaced = self.stack.iter().any(|o| o.replaced);
        let stats = stats_of(&mut self.content, target);
        for glyph in run.glyphs() {
            stats.glyphs += 1;
            stats.glyphs_with_lang += usize::from(in_lang);
            let mut from_collection = false;
            let unicode = match glyph.as_unicode() {
                Some(BfString::Char(c)) => Some(c.to_string()),
                Some(BfString::String(s)) => Some(s),
                None => font
                    .and_then(|i| self.fonts.codecs[i].collection_unicode(glyph.char_code()))
                    .inspect(|_| from_collection = true),
            };
            match &unicode {
                Some(s) => stats.text.push_str(s),
                None => stats.unmapped_glyphs += 1,
            }
            if !replaced && unicode.as_deref().is_some_and(has_private_use) {
                stats.private_use_glyphs += 1;
            }
            if let Some(i) = font {
                let width_mismatch = match (&self.fonts.widths[i], &**glyph) {
                    (Some(check), Glyph::Outline(o)) if !matches!(mode, DrawMode::Invisible) => {
                        let code = glyph.char_code();
                        check.mismatch(code, self.fonts.codecs[i].cid(code), o.glyph_id().to_u32())
                    }
                    _ => false,
                };
                let invalid_unicode = unicode
                    .as_deref()
                    .is_some_and(|u| u.contains(['\u{0}', '\u{FEFF}', '\u{FFFE}']));
                let usage = &mut self.fonts.infos[i].usage;
                usage.glyphs += 1;
                usage.unmapped_glyphs += usize::from(unicode.is_none());
                usage.collection_mapped_glyphs += usize::from(from_collection);
                usage.notdef_glyphs += usize::from(
                    matches!(&**glyph, Glyph::Outline(o) if o.glyph_id().to_u32() == 0),
                );
                usage.width_mismatches += usize::from(width_mismatch);
                usage.rendered_notdef_glyphs += usize::from(
                    !matches!(mode, DrawMode::Invisible)
                        && matches!(&**glyph, Glyph::Outline(o) if o.glyph_id().to_u32() == 0),
                );
                usage.invalid_unicode_glyphs += usize::from(invalid_unicode);
            }
        }
    }

    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {
        let target = self.target();
        stats_of(&mut self.content, target).images += 1;
    }

    fn pop_clip(&mut self) {}

    fn pop_transparency_group(&mut self) {}

    fn begin_marked_content(&mut self, tag: &[u8], properties: Option<&Dict<'_>>) {
        let tag = String::from_utf8_lossy(tag).into_owned();
        let mcid = properties.and_then(|p| p.get::<i64>(b"MCID"));
        let lang = properties.and_then(|p| p.get::<hayro_syntax::object::String<'_>>(b"Lang"));
        if let Some(lang) = &lang {
            self.content
                .property_langs
                .push((tag.clone(), decode_text_string(lang.as_bytes())));
        }
        let stream = match self.marks.get(self.next_mark) {
            Some(e) if self.aligned && e.tag == tag && e.mcid == mcid => {
                self.next_mark += 1;
                e.stream
            }
            _ => {
                if self.aligned {
                    self.misaligned();
                }
                ContentStream::Page
            }
        };
        let in_artifact = self.in_artifact();
        let in_mcid = self.stack.iter().any(|o| o.mcid.is_some());
        if tag == "Artifact" && in_mcid {
            self.content.artifact_inside_mcid += 1;
        }
        if tag == "Artifact"
            && let Some(m) = mcid
        {
            self.content.artifacts_with_mcid.push((stream, m));
        }
        if let Some(m) = mcid {
            if in_artifact {
                self.content.mcid_inside_artifact += 1;
            }
            if self.by_key.contains_key(&(stream, m)) {
                self.content.duplicate_mcids.push((stream, m));
            } else {
                self.by_key.insert((stream, m), self.content.marked.len());
                self.content.marked.push(MarkedContent {
                    stream,
                    mcid: m,
                    tag: tag.clone(),
                    stats: ContentStats::default(),
                });
            }
        }
        if tag == "Span"
            && let Some(p) = properties
        {
            let inherits_lang = self.stack.iter().any(|o| o.has_lang);
            let enclosing_mcid = mcid.map(|m| (stream, m)).or_else(|| {
                self.stack
                    .iter()
                    .rev()
                    .find_map(|o| o.mcid.map(|m| (o.stream, m)))
            });
            for key in ["Alt", "ActualText", "E"] {
                if p.contains_key(key.as_bytes()) {
                    self.content.span_texts.push(SpanText {
                        key,
                        has_lang: lang.is_some(),
                        inherits_lang,
                        mcid: enclosing_mcid,
                        private_use: p
                            .get::<hayro_syntax::object::String<'_>>(key.as_bytes())
                            .is_some_and(|s| has_private_use(&decode_text_string(s.as_bytes()))),
                    });
                }
            }
        }
        self.stack.push(Open {
            tag,
            mcid,
            stream,
            has_lang: lang.is_some(),
            replaced: properties
                .is_some_and(|p| p.contains_key(b"ActualText") || p.contains_key(b"Alt")),
        });
    }

    fn end_marked_content(&mut self) {
        self.stack.pop();
    }
}
