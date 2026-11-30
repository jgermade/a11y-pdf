//! Marked content and text per page (ISO 32000-1, 14.6, 14.7.4 and 14.8.2.2).
//!
//! Content is classified as tagged (inside marked content with an MCID), artifact, or
//! untagged, with its text decoded to Unicode by `hayro-interpret`.
//!
//! `hayro-interpret` does not report when it enters or leaves a form XObject, but MCIDs
//! are scoped per content stream (`StructParents` of the page or of the form). An own walk
//! over the operators records, in execution order, which stream every marked-content
//! sequence belongs to; the interpreter's marked-content events are then matched against
//! that list one by one.

use std::collections::BTreeMap;

use hayro_interpret::font::GlyphRun;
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
use crate::objref::ObjRef;

const MAX_FORM_DEPTH: usize = 32;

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
    /// MCIDs used more than once in the same stream.
    pub duplicate_mcids: Vec<(ContentStream, i64)>,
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

/// A marked-content sequence as seen by the operator walk.
#[derive(Debug, Clone, PartialEq, Eq)]
struct WalkEvent {
    stream: ContentStream,
    tag: String,
    mcid: Option<i64>,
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

fn walk(
    data: &[u8],
    resources: &Resources<'_>,
    stream: ContentStream,
    visiting: &mut Vec<ObjRef>,
    out: &mut Vec<WalkEvent>,
) {
    let mut ops = TypedIter::new(data);
    while let Some(op) = ops.next() {
        match op {
            TypedInstruction::BeginMarkedContent(bmc) => out.push(WalkEvent {
                stream,
                tag: bmc.0.as_str().to_string(),
                mcid: None,
            }),
            TypedInstruction::BeginMarkedContentWithProperties(bdc) => out.push(WalkEvent {
                stream,
                tag: bdc.0.as_str().to_string(),
                mcid: mcid_of(bdc.1, resources),
            }),
            TypedInstruction::XObject(x) => {
                let Some(form) = resources.get_x_object(x.0) else {
                    continue;
                };
                let id = ObjRef::from(form.obj_id());
                if !is_form(form.dict())
                    || visiting.contains(&id)
                    || visiting.len() >= MAX_FORM_DEPTH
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
                visiting.push(id);
                walk(
                    &form_data,
                    &form_resources,
                    ContentStream::Form(id),
                    visiting,
                    out,
                );
                visiting.pop();
            }
            _ => {}
        }
    }
}

/// Reads and classifies the content of a page.
pub(crate) fn read_page<'a>(
    page: &Page<'a>,
    index: usize,
    cache: &InterpreterCache<'a>,
) -> PageContent {
    let mut events = Vec::new();
    if let Some(data) = page.page_stream() {
        walk(
            data,
            page.resources(),
            ContentStream::Page,
            &mut Vec::new(),
            &mut events,
        );
    }

    let mut device = Classifier {
        content: PageContent {
            index,
            ..Default::default()
        },
        events,
        next_event: 0,
        aligned: true,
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
    if device.aligned && device.next_event != device.events.len() {
        device.misaligned();
    }
    device.content
}

/// An open marked-content sequence.
struct Open {
    tag: String,
    mcid: Option<i64>,
    stream: ContentStream,
}

/// Where drawn content goes.
enum Target {
    Marked(usize),
    Artifact,
    Untagged,
}

struct Classifier {
    content: PageContent,
    events: Vec<WalkEvent>,
    next_event: usize,
    aligned: bool,
    stack: Vec<Open>,
    by_key: BTreeMap<(ContentStream, i64), usize>,
}

impl Classifier {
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

    fn stats(&mut self) -> &mut ContentStats {
        match self.target() {
            Target::Marked(i) => &mut self.content.marked[i].stats,
            Target::Artifact => &mut self.content.artifacts,
            Target::Untagged => &mut self.content.untagged,
        }
    }
}

impl<'a> Device<'a> for Classifier {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {
        self.stats().paths += 1;
    }

    fn push_clip_path(&mut self, _: &ClipPath) {}

    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, _: DrawProps<'a>, _: &DrawMode) {
        let stats = self.stats();
        for glyph in run.glyphs() {
            stats.glyphs += 1;
            match glyph.as_unicode() {
                Some(BfString::Char(c)) => stats.text.push(c),
                Some(BfString::String(s)) => stats.text.push_str(&s),
                None => stats.unmapped_glyphs += 1,
            }
        }
    }

    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {
        self.stats().images += 1;
    }

    fn pop_clip(&mut self) {}

    fn pop_transparency_group(&mut self) {}

    fn begin_marked_content(&mut self, tag: &[u8], properties: Option<&Dict<'_>>) {
        let tag = String::from_utf8_lossy(tag).into_owned();
        let mcid = properties.and_then(|p| p.get::<i64>(b"MCID"));
        let stream = match self.events.get(self.next_event) {
            Some(e) if self.aligned && e.tag == tag && e.mcid == mcid => {
                self.next_event += 1;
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
        self.stack.push(Open { tag, mcid, stream });
    }

    fn end_marked_content(&mut self) {
        self.stack.pop();
    }
}
