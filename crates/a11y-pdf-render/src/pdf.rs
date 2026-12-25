//! PDF output with `krilla`: pages, text, backgrounds, borders, images, the structure
//! tree, link annotations and the outline.
//!
//! The output is tagged PDF built from the semantics of the HTML (see [`crate::tagging`]).
//! When the document has no accessibility errors it is written as PDF/UA-1 and checked
//! by `krilla`'s PDF/UA-1 validator as well. Text is written with real fonts (subset and
//! embedded by `krilla`) and with the source text of every glyph cluster, so it can be
//! extracted and searched.

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::sync::Arc;

use krilla::annotation::Annotation;
use krilla::color::rgb;
use krilla::configure::{Accessibility, ConfigurationBuilder, ValidationError, Validators};
use krilla::error::KrillaError;
use krilla::geom::{PathBuilder, Point, Rect as KRect, Size, Transform};
use krilla::image::Image;
use krilla::metadata::Metadata;
use krilla::num::NormalizedF32;
use krilla::page::{NumberingStyle, PageLabel, PageSettings};
use krilla::paint::{Fill, FillRule, Stroke, StrokeDash};
use krilla::surface::Surface;
use krilla::tagging::ArtifactType;
use krilla::text::{Font, GlyphId, KrillaGlyph, Tag};
use krilla::{Data, Document, SerializeSettings};
use krilla_svg::{SurfaceExt, SvgSettings};

use crate::acroform::{Field, FieldKind, FormFont, Mark, write_fields};
use crate::archival::{Date, PdfA, archival_issue};
use crate::attachments::{self, Attachment};
use crate::boxes::{BoxId, BoxKind, BoxTree, Replaced, inline_svg_key};
use crate::forms::{ControlKind, Segment, shapes};
use crate::layout::{
    Fragment, FragmentKind, LayoutOptions, PagedLayout, border_widths, layout_document,
    layout_margin_boxes, paddings, targets,
};
use crate::style::properties::{
    Appearance, BackgroundImage, BackgroundLayer, BackgroundOrigin, BackgroundSize, BorderCollapse,
    BorderStyle, BoxDecorationBreak, Float, GradientDirection, Position, TextAlign, Visibility,
};
use crate::style::values::Rgba;
use crate::style::{ComputedStyle, StyleOptions, StyledDocument, style_document};
use crate::tagging::{AccessibilityIssue, Severity, Tagger, UNTAGGED};
use crate::text::{FontDb, FontFaceDiagnostics, GlyphRun, LineItem, TextContext};

/// CSS pixels to PDF points.
const PT_PER_PX: f32 = 0.75;

/// Loads a resource (style sheet, font or image) by URL, as written in the document.
pub type ResourceLoadFn<'a> = dyn Fn(&str) -> Option<Vec<u8>> + 'a;

/// Inputs to PDF output besides the layout.
#[derive(Default)]
pub struct PdfOptions<'a> {
    /// Decoded images by `src`; images not in the map are left empty.
    pub images: Option<&'a HashMap<String, LoadedImage>>,
    /// Write PDF/UA-1 when the document has no accessibility errors.
    pub pdf_ua: bool,
    /// Write this PDF/A level, when the document can be written as PDF/A.
    pub pdf_a: Option<PdfA>,
    /// The creation date. PDF/A needs one.
    pub date: Option<Date>,
    /// Make the form controls fillable, with this font.
    pub form_font: Option<&'a FormFont>,
    /// Files to attach, each with a different name.
    pub attachments: &'a [Attachment],
}

/// A written PDF.
#[derive(Debug, Clone, Default)]
pub struct PdfOutput {
    /// The PDF file.
    pub pdf: Vec<u8>,
    /// Whether it was written (and validated) as PDF/UA-1.
    pub pdf_ua: bool,
    /// The PDF/A level it was written (and validated) as.
    pub pdf_a: Option<PdfA>,
    /// Accessibility problems of the document.
    pub issues: Vec<AccessibilityIssue>,
    /// Why it was not written as PDF/A, when that was asked for.
    pub archival_issues: Vec<String>,
    /// The number of fillable fields.
    pub fields: usize,
    /// The controls that could not be fillable, and why.
    pub unfillable: Vec<String>,
}

/// Writes a laid-out document as tagged PDF.
///
/// With [`PdfOptions::pdf_ua`], a document without accessibility errors is written as
/// PDF/UA-1, and with [`PdfOptions::pdf_a`] as PDF/A. When `krilla`'s validator rejects
/// it, the PDF is written again without the standard that failed (the other one is kept)
/// and the reasons are reported.
pub fn write_pdf(
    doc: &StyledDocument,
    tree: &BoxTree,
    layout: &PagedLayout,
    options: &PdfOptions,
) -> Result<PdfOutput, String> {
    crate::with_phase_stack(|| {
        let out = write_pdf_in(doc, tree, layout, options)?;
        // Some errors are only found while painting: the PDF cannot say it is PDF/UA-1.
        let error = |i: &AccessibilityIssue| i.severity == Severity::Error;
        let inaccessible = out.issues.iter().any(error);
        // Level A of PDF/A needs the structure of all the content, but no more than that:
        // other accessibility errors do not count against it.
        let untagged = out.issues.iter().any(|i| error(i) && i.rule == UNTAGGED);
        let not_a = out.pdf_a.filter(|a| a.is_tagged() && untagged);
        if !(out.pdf_ua && inaccessible) && not_a.is_none() {
            return Ok(out);
        }
        let options = PdfOptions {
            pdf_ua: options.pdf_ua && !inaccessible,
            pdf_a: options.pdf_a.filter(|_| not_a.is_none()),
            ..*options
        };
        let mut out = write_pdf_in(doc, tree, layout, &options)?;
        if let Some(a) = not_a {
            out.archival_issues.push(format!(
                "content is missing from the structure tree, which {a} needs (level b or u does not)"
            ));
        }
        Ok(out)
    })
}

fn write_pdf_in(
    doc: &StyledDocument,
    tree: &BoxTree,
    layout: &PagedLayout,
    options: &PdfOptions,
) -> Result<PdfOutput, String> {
    let (mut pdf_ua, mut pdf_a) = (options.pdf_ua, options.pdf_a);
    let mut rejected = Vec::new();
    // Each round drops at least one standard: at most three.
    loop {
        match write(doc, tree, layout, options, pdf_ua, pdf_a) {
            Ok((mut out, fields)) => {
                if let Some(font) = options.form_font.filter(|_| !fields.is_empty()) {
                    out.pdf = write_fields(&out.pdf, &fields, font)
                        .ok_or("the form fields could not be added to the PDF")?;
                }
                for (e, by) in &rejected {
                    report_rejection(&mut out, e, *by);
                }
                return Ok(out);
            }
            Err(KrillaError::Validation(errors)) if pdf_ua || pdf_a.is_some() => {
                pdf_ua &= !errors.iter().any(|(_, by)| by.accessibility().is_some());
                if errors.iter().any(|(_, by)| by.archival().is_some()) {
                    pdf_a = None;
                }
                rejected.extend(errors);
            }
            Err(e) => return Err(describe_error(e)),
        }
    }
}

/// Adds a validation error to the issues of the standards that do not allow it.
fn report_rejection(out: &mut PdfOutput, e: &ValidationError, by: Validators) {
    if by.accessibility().is_some() {
        let issue = validation_issue(e);
        if !out.issues.contains(&issue) {
            out.issues.push(issue);
        }
    }
    if by.archival().is_some() {
        let issue = archival_issue(e);
        if !out.archival_issues.contains(&issue) {
            out.archival_issues.push(issue);
        }
    }
}

fn describe_error(e: KrillaError) -> String {
    match e {
        KrillaError::Font(_, message) => format!("font error: {message}"),
        KrillaError::Validation(errors) => {
            let reasons: Vec<String> = errors
                .iter()
                .map(|(e, _)| validation_issue(e).message)
                .collect();
            format!("validation failed: {}", reasons.join("; "))
        }
        other => format!("{other:?}"),
    }
}

/// An error of `krilla`'s PDF/UA-1 validator as an accessibility issue.
fn validation_issue(e: &ValidationError) -> AccessibilityIssue {
    let (rule, message) = match e {
        ValidationError::RestrictedLicense(_) => (
            "ua1-7.21.4.1",
            "a font's license does not allow embedding it".to_owned(),
        ),
        ValidationError::NoDocumentTitle => ("ua1-7.1-9", "the document has no title".to_owned()),
        ValidationError::MissingHeadingTitle => ("ua1-7.4.2-1", "a heading has no text".to_owned()),
        ValidationError::MissingAltText(_) => {
            ("ua1-7.3-1", "a figure has no alternative text".to_owned())
        }
        ValidationError::MissingAnnotationAltText(_) => {
            ("ua1-7.18.1-2", "a link has no text or label".to_owned())
        }
        other => {
            let debug = format!("{other:?}");
            let kind = debug.split('(').next().unwrap_or(&debug).to_owned();
            ("ua1", format!("rejected by the PDF/UA-1 validator: {kind}"))
        }
    };
    AccessibilityIssue {
        rule,
        severity: Severity::Error,
        message,
    }
}

fn write(
    doc: &StyledDocument,
    tree: &BoxTree,
    layout: &PagedLayout,
    options: &PdfOptions,
    pdf_ua: bool,
    pdf_a: Option<PdfA>,
) -> Result<(PdfOutput, Vec<Field>), KrillaError> {
    let mut tagger = Tagger::new(doc, tree, layout);
    let pdf_ua = pdf_ua && !tagger.issues.iter().any(|i| i.severity == Severity::Error);
    let mut settings = SerializeSettings {
        enable_tagging: true,
        ..SerializeSettings::default()
    };
    let mut configuration = ConfigurationBuilder::new();
    if pdf_ua {
        configuration = configuration.with_accessibility_validator(Accessibility::UA1);
    }
    if let Some(a) = pdf_a {
        configuration = configuration.with_archival_validator(a.validator());
    }
    settings.configuration = configuration
        .finish()
        .expect("PDF/UA-1, PDF/A-2 and PDF/A-3 are all PDF 1.7");
    let mut document = Document::new_with(settings);
    let mut painter = Painter {
        tree,
        fonts: HashMap::new(),
        images: options.images,
        tagger: &mut tagger,
        artifact: false,
        pagination: None,
        collapsed: false,
        canvas_box: None,
        page_index: 0,
        slices: background_slices(tree, &layout.pages),
        table_slices: table_slices(tree, &layout.pages),
        cell_layers: layout.cell_layers.clone(),
        table_stack: Vec::new(),
        transformed: HashMap::new(),
        paged_transforms: paged_transforms(tree, &layout.pages),
        page_tops: layout.pages.iter().map(|p| p.geometry.margin_top).collect(),
        applied: Vec::new(),
        faded: Vec::new(),
        clippers: HashMap::new(),
        applied_clips: Vec::new(),
        outlines: Vec::new(),
        form_font: options.form_font,
        fields: Vec::new(),
        field_annotations: Vec::new(),
        unfillable: Vec::new(),
        rotated: false,
    };
    let (canvas, canvas_image, canvas_box) = canvas_background(doc, tree);
    painter.canvas_box = canvas_box;
    // The canvas image is positioned over the root box, which runs through the page
    // areas of every page.
    let canvas_heights: Vec<f32> = layout
        .pages
        .iter()
        .map(|p| p.geometry.height - p.geometry.margin_top - p.geometry.margin_bottom)
        .collect();
    // Page labels when the numbering is not the page index (a `page` counter reset): PDF
    // viewers then show the numbers the document prints.
    let labels = layout
        .pages
        .iter()
        .enumerate()
        .any(|(i, p)| i64::from(p.number) != i as i64 + 1);
    for (index, page) in layout.pages.iter().enumerate() {
        let g = &page.geometry;
        // Sizes are checked by the caller of `start_page_with`; fall back to A4.
        let (w, h) = (g.width * PT_PER_PX, g.height * PT_PER_PX);
        // `page-orientation` turns the page on the sheet (CSS Paged Media 3, section
        // 6.4): the PDF page gets the turned size and the content a quarter turn.
        let (sheet, rotation) = match g.rotation {
            90 => ((h, w), Transform::from_row(0.0, 1.0, -1.0, 0.0, h, 0.0)),
            270 => ((h, w), Transform::from_row(0.0, -1.0, 1.0, 0.0, 0.0, w)),
            _ => ((w, h), Transform::identity()),
        };
        let mut settings = PageSettings::from_wh(sheet.0, sheet.1)
            .unwrap_or_else(|| PageSettings::from_wh(595.0, 842.0).unwrap());
        if labels {
            // Numbers below 1 have no decimal label: the page gets an empty one.
            let label = match u32::try_from(page.number).ok().and_then(NonZeroU32::new) {
                Some(n) => PageLabel::new(Some(NumberingStyle::Arabic), None, Some(n)),
                None => PageLabel::new(None, None, None),
            };
            settings = settings.with_page_label(label);
        }
        painter.tagger.set_page(index, rotation);
        painter.page_index = index;
        painter.rotated = g.rotation != 0;
        let mut pdf_page = document.start_page_with(settings);
        let mut surface = pdf_page.surface();
        surface.push_transform(&rotation);
        surface.push_transform(&Transform::from_scale(PT_PER_PX, PT_PER_PX));
        // A document whose root generates no box prints blank pages.
        let canvas_image = canvas_image.as_ref().map(|layer| {
            let before: f32 = canvas_heights[..index].iter().sum();
            (layer, before, canvas_heights.iter().sum::<f32>())
        });
        let has_root = tree.root.is_some();
        if has_root {
            paint_page_box(&mut surface, g, canvas, canvas_image, options.images, false);
        }
        painter.paint_page(&mut surface, &page.fragments, g.width, |surface| {
            if has_root {
                paint_page_box(surface, g, canvas, canvas_image, options.images, true);
            }
            if let Some(area) = page.footnote_area {
                paint_footnote_area(surface, area, &g.footnote);
            }
        });
        surface.pop();
        surface.pop();
        surface.finish();
        let mut annotations = painter.tagger.take_link_annotations();
        annotations.append(&mut painter.field_annotations);
        for (node, order, annotation) in annotations {
            let id = pdf_page.add_tagged_annotation(annotation);
            painter.tagger.add_annotation(node, order, id);
        }
        pdf_page.finish();
    }
    let (fields, unfillable) = (painter.fields, painter.unfillable);
    for a in options.attachments {
        let file = a.to_krilla(options.date.map(Date::to_krilla));
        // (`None` for a repeated name, which the caller does not give.)
        let _ = document.embed_file(file);
        if a.description().is_none() {
            tagger.issues.push(AccessibilityIssue::warning(
                "ua1-7.11",
                format!(
                    "the attachment \"{}\" has no description: add a title to its <link>",
                    a.name
                ),
            ));
        }
    }
    document.set_metadata(metadata(doc, tagger.lang(), options.date));
    document.set_outline(tagger.outline());
    document.set_tag_tree(tagger.tag_tree());
    let pdf = document.finish()?;
    let out = PdfOutput {
        pdf,
        pdf_ua,
        pdf_a,
        issues: tagger.issues,
        archival_issues: Vec::new(),
        fields: fields.len(),
        unfillable,
    };
    Ok((out, fields))
}

/// The footnote area's background and top border (the footnote separator), as an
/// artifact: `area` is its border box.
fn paint_footnote_area(
    surface: &mut Surface,
    area: crate::layout::Rect,
    style: &crate::layout::FootnoteArea,
) {
    let border = style.border_top;
    let has_border = border.width > 0.0 && border.color.a > 0.0;
    if style.background.a <= 0.0 && !has_border {
        return;
    }
    Tagger::start_artifact(surface);
    fill_rect(
        surface,
        area.x,
        area.y,
        area.width,
        area.height,
        style.background,
    );
    if has_border {
        let y = area.y + border.width / 2.0;
        stroke_line(
            surface,
            (area.x, y),
            (area.x + area.width, y),
            border.width,
            border.color,
            border.style,
        );
    }
    surface.end_tagged();
}

/// The page box (CSS Paged Media 3, section 3.1): its background over the whole page
/// (without `area`), or the document canvas over its border box, then its border (with
/// `area`; margin boxes with a negative z-index come between the two). All artifacts.
fn paint_page_box(
    surface: &mut Surface,
    g: &crate::layout::PageGeometry,
    canvas: Option<Rgba>,
    canvas_image: Option<(&BackgroundLayer, f32, f32)>,
    images: Option<&HashMap<String, LoadedImage>>,
    area: bool,
) {
    let [top, right, bottom, left] = g.border;
    let (x, y) = (g.margin_left, g.margin_top);
    let w = g.width - g.margin_left - g.margin_right;
    let h = g.height - g.margin_top - g.margin_bottom;
    let (canvas, canvas_image) = if area {
        (canvas, canvas_image)
    } else {
        (None, None)
    };
    // `visibility: hidden` on the page hides its own background and border, not the
    // document's.
    let background = if g.visible && !area {
        g.background
    } else {
        Rgba::TRANSPARENT
    };
    let has_border = area && g.visible && g.border.iter().any(|b| b.width > 0.0 && b.color.a > 0.0);
    let outline = g
        .outline
        .filter(|(o, _)| area && g.visible && o.width > 0.0 && o.color.a > 0.0);
    let page_image = g
        .background_image
        .as_ref()
        .filter(|_| g.visible && !area)
        .and_then(|l| Some((l, background_source(l, images)?)));
    let canvas_image = canvas_image
        .and_then(|(l, before, total)| Some((l, background_source(l, images)?, before, total)));
    if background.a <= 0.0
        && canvas.is_none()
        && !has_border
        && page_image.is_none()
        && canvas_image.is_none()
        && outline.is_none()
    {
        return;
    }
    Tagger::start_artifact(surface);
    fill_rect(surface, 0.0, 0.0, g.width, g.height, background);
    if let Some((layer, img)) = page_image {
        // Positioned in the page box (by `background-origin`), painted over the page.
        let [bt, br, bb, bl] = g.border.map(|b| b.width);
        let [pt, pr, pb, pl] = g.padding;
        let area = match layer.origin {
            BackgroundOrigin::BorderBox => [x, y, w, h],
            BackgroundOrigin::PaddingBox => [x + bl, y + bt, w - bl - br, h - bt - bb],
            BackgroundOrigin::ContentBox => [
                x + bl + pl,
                y + bt + pt,
                w - bl - br - pl - pr,
                h - bt - bb - pt - pb,
            ],
        };
        paint_background_image(surface, img, layer, area, [0.0, 0.0, g.width, g.height]);
    }
    if let Some(color) = canvas {
        fill_rect(surface, x, y, w, h, color);
    }
    if let Some((layer, img, before, total)) = canvas_image {
        paint_background_image(surface, img, layer, [x, y - before, w, total], [x, y, w, h]);
    }
    let sides = [
        (top, (x, y + top.width / 2.0), (x + w, y + top.width / 2.0)),
        (
            right,
            (x + w - right.width / 2.0, y),
            (x + w - right.width / 2.0, y + h),
        ),
        (
            bottom,
            (x, y + h - bottom.width / 2.0),
            (x + w, y + h - bottom.width / 2.0),
        ),
        (
            left,
            (x + left.width / 2.0, y),
            (x + left.width / 2.0, y + h),
        ),
    ];
    for (b, from, to) in sides {
        if has_border && b.width > 0.0 && b.color.a > 0.0 {
            stroke_line(surface, from, to, b.width, b.color, b.style);
        }
    }
    if let Some((o, offset)) = outline {
        let r = crate::layout::Rect {
            x,
            y,
            width: w,
            height: h,
        };
        paint_outline(surface, r, o.width, o.style, o.color, offset);
    }
    surface.end_tagged();
}

/// The document title (`<title>`), language (`lang` of the root element) and date.
fn metadata(doc: &StyledDocument, lang: Option<&str>, date: Option<Date>) -> Metadata {
    let d = &doc.document;
    let mut m = Metadata::new().producer("a11y-pdf".to_owned());
    if let Some(title) = d.find_html("title") {
        let title = d.text_content(title);
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        if !title.is_empty() {
            m = m.title(title);
        }
    }
    if let Some(lang) = lang {
        m = m.language(lang.to_owned());
    }
    if let Some(date) = date {
        m = m.creation_date(date.to_krilla());
    }
    m
}
/// The root's background (or the body's, when the root has none): the document canvas,
/// painted on the page area of every page; and the box it comes from, which does not
/// paint it again.
fn canvas_background(
    doc: &StyledDocument,
    tree: &BoxTree,
) -> (Option<Rgba>, Option<BackgroundLayer>, Option<BoxId>) {
    let Some(root) = tree.root else {
        return (None, None, None);
    };
    let has = |id: BoxId| {
        let s = &tree.get(id).style;
        s.background_color.a > 0.0 || s.background_image.is_some()
    };
    let body = tree.get(root).children.iter().copied().find(|&c| {
        tree.get(c)
            .node
            .and_then(|n| doc.document.element(n))
            .is_some_and(|e| e.is_html("body"))
    });
    let from = if has(root) {
        root
    } else {
        match body {
            Some(body) if has(body) => body,
            _ => return (None, None, None),
        }
    };
    let s = &tree.get(from).style;
    let color = (s.background_color.a > 0.0).then_some(s.background_color);
    (color, s.background_layer(), Some(from))
}

/// For each box with a background image that is sliced across fragments (not cloned),
/// its fragments in order: page index, x, y and height.
/// The fragments on every page of each box with a transform to paint.
fn paged_transforms(
    tree: &BoxTree,
    pages: &[crate::layout::Page],
) -> HashMap<BoxId, Vec<(usize, crate::layout::Rect)>> {
    fn walk(
        tree: &BoxTree,
        f: &Fragment,
        page: usize,
        out: &mut HashMap<BoxId, Vec<(usize, crate::layout::Rect)>>,
    ) {
        if matches!(f.kind, FragmentKind::Box)
            && !f.repeated
            && paint_transform(&tree.get(f.id).style, f.rect).is_some()
        {
            out.entry(f.id).or_default().push((page, f.rect));
        }
        for c in &f.children {
            walk(tree, c, page, out);
        }
    }
    let mut out = HashMap::new();
    for (i, p) in pages.iter().enumerate() {
        for f in &p.fragments {
            walk(tree, f, i, &mut out);
        }
    }
    out
}

fn background_slices(
    tree: &BoxTree,
    pages: &[crate::layout::Page],
) -> HashMap<BoxId, Vec<(usize, f32, f32, f32)>> {
    // (Not inside repeated copies, of table headers and footers: each is whole.)
    fn walk(
        tree: &BoxTree,
        f: &Fragment,
        page: usize,
        out: &mut HashMap<BoxId, Vec<(usize, f32, f32, f32)>>,
    ) {
        if f.repeated {
            return;
        }
        if matches!(f.kind, FragmentKind::Box) {
            let s = &tree.get(f.id).style;
            if s.background_image.is_some() && s.box_decoration_break != BoxDecorationBreak::Clone {
                let r = f.rect;
                out.entry(f.id)
                    .or_default()
                    .push((page, r.x, r.y, r.height));
            }
        }
        for c in &f.children {
            walk(tree, c, page, out);
        }
    }
    let mut out = HashMap::new();
    for (i, p) in pages.iter().enumerate() {
        for f in &p.fragments {
            walk(tree, f, i, &mut out);
        }
    }
    out.retain(|_, v| v.len() > 1);
    out
}

/// The fragments of the tables whose columns, column groups or row groups have a
/// background, as [`background_slices`] gives them.
fn table_slices(
    tree: &BoxTree,
    pages: &[crate::layout::Page],
) -> HashMap<BoxId, Vec<(usize, f32, f32, f32)>> {
    fn walk(
        tree: &BoxTree,
        f: &Fragment,
        page: usize,
        out: &mut HashMap<BoxId, Vec<(usize, f32, f32, f32)>>,
    ) {
        let b = tree.get(f.id);
        if matches!(f.kind, FragmentKind::Box) && !f.repeated && b.kind == BoxKind::Table {
            let decorated = b.children.iter().any(|&c| {
                let k = tree.get(c);
                matches!(
                    k.kind,
                    BoxKind::TableColumn | BoxKind::TableColumnGroup | BoxKind::TableRowGroup
                ) && (has_background(&k.style)
                    || k.children
                        .iter()
                        .any(|&g| has_background(&tree.get(g).style)))
            });
            if decorated {
                let r = f.rect;
                out.entry(f.id)
                    .or_default()
                    .push((page, r.x, r.y, r.height));
            }
        }
        for c in &f.children {
            walk(tree, c, page, out);
        }
    }
    fn has_background(s: &ComputedStyle) -> bool {
        s.background_color.a > 0.0 || s.background_image.is_some()
    }
    let mut out = HashMap::new();
    for (i, p) in pages.iter().enumerate() {
        for f in &p.fragments {
            walk(tree, f, i, &mut out);
        }
    }
    out
}

/// What a background layer draws: a decoded image or a gradient.
#[derive(Clone, Copy)]
enum BackgroundSource<'a> {
    Image(&'a LoadedImage),
    Linear(&'a crate::style::properties::LinearGradient),
}

fn background_source<'a>(
    layer: &'a BackgroundLayer,
    images: Option<&'a HashMap<String, LoadedImage>>,
) -> Option<BackgroundSource<'a>> {
    match &layer.image {
        BackgroundImage::Url(url) => match images?.get(url)? {
            LoadedImage::Gradient(g) => Some(BackgroundSource::Linear(g)),
            image => Some(BackgroundSource::Image(image)),
        },
        BackgroundImage::Linear(g) => Some(BackgroundSource::Linear(g)),
    }
}

/// Paints a background image, positioned in `area` and drawn over `clip` (x, y, width,
/// height), inside an artifact the caller opened.
fn paint_background_image(
    surface: &mut Surface,
    source: BackgroundSource,
    layer: &BackgroundLayer,
    area: [f32; 4],
    clip: [f32; 4],
) {
    let [ax, ay, aw, ah] = area;
    // A gradient has no natural size: it fills the area unless sized.
    let (iw, ih) = match source {
        BackgroundSource::Image(image) => image.size(),
        BackgroundSource::Linear(_) => (aw, ah),
    };
    if iw <= 0.0 || ih <= 0.0 || clip[2] <= 0.0 || clip[3] <= 0.0 {
        return;
    }
    let (tw, th) = match layer.size {
        BackgroundSize::Cover => {
            let k = (aw / iw).max(ah / ih);
            (iw * k, ih * k)
        }
        BackgroundSize::Contain => {
            let k = (aw / iw).min(ah / ih);
            (iw * k, ih * k)
        }
        BackgroundSize::Explicit(w, h) => match (w, h) {
            (Some(w), Some(h)) => (w.resolve(aw), h.resolve(ah)),
            (Some(w), None) => {
                let w = w.resolve(aw);
                (w, w * ih / iw)
            }
            (None, Some(h)) => {
                let h = h.resolve(ah);
                (h * iw / ih, h)
            }
            (None, None) => (iw, ih),
        },
    };
    let Some(size) = Size::from_wh(tw, th) else {
        return;
    };
    let x0 = ax + layer.position.x.resolve(aw - tw);
    let y0 = ay + layer.position.y.resolve(ah - th);
    // Tile positions covering the clip; a pathological tile size is drawn once.
    let tiles = |start: f32, tile: f32, repeat: bool, from: f32, len: f32| -> Vec<f32> {
        if !repeat || (len / tile) > 2000.0 {
            return vec![start];
        }
        let mut v = start - ((start - from) / tile).ceil() * tile;
        let mut out = Vec::new();
        while v < from + len {
            out.push(v);
            v += tile;
        }
        out
    };
    let xs = tiles(x0, tw, layer.repeat.x, clip[0], clip[2]);
    let ys = tiles(y0, th, layer.repeat.y, clip[1], clip[3]);
    let Some(rect) = KRect::from_xywh(clip[0], clip[1], clip[2], clip[3]) else {
        return;
    };
    let mut pb = PathBuilder::new();
    pb.push_rect(rect);
    let Some(path) = pb.finish() else {
        return;
    };
    surface.push_clip_path(&path, &FillRule::NonZero);
    for &y in &ys {
        for &x in &xs {
            if x + tw <= clip[0] || y + th <= clip[1] {
                continue;
            }
            surface.push_transform(&Transform::from_translate(x, y));
            match source {
                BackgroundSource::Image(LoadedImage::Raster(image)) => {
                    surface.draw_image(image.clone(), size);
                }
                BackgroundSource::Image(LoadedImage::Svg(tree)) => {
                    crate::with_large_stack(|| {
                        surface.draw_svg(tree, size, SvgSettings::default())
                    });
                }
                BackgroundSource::Image(LoadedImage::Gradient(g)) => {
                    paint_linear_gradient(surface, g, tw, th);
                }
                BackgroundSource::Linear(g) => paint_linear_gradient(surface, g, tw, th),
            }
            surface.pop();
        }
    }
    surface.pop();
}

/// Paints a linear gradient over the rectangle (0, 0, w, h). Bands between stops are
/// painted one by one, so hard stops have exact edges: a solid band when its two colors
/// are the same, a two-stop gradient otherwise.
fn paint_linear_gradient(
    surface: &mut Surface,
    g: &crate::style::properties::LinearGradient,
    w: f32,
    h: f32,
) {
    // The direction (0 degrees points up, clockwise) and the gradient line's length,
    // whose ends are where perpendiculars through the corners cross it.
    let angle = match g.direction {
        GradientDirection::Angle(a) => a.to_radians(),
        GradientDirection::Corner { right, bottom } => {
            let (sx, sy) = (
                if right { 1.0 } else { -1.0 },
                if bottom { 1.0 } else { -1.0 },
            );
            (sx * h).atan2(-(sy * w))
        }
    };
    let (dx, dy) = (angle.sin(), -angle.cos());
    let len = (w * dx).abs() + (h * dy).abs();
    if len <= 0.0 {
        return;
    }
    let (cx, cy) = (w / 2.0, h / 2.0);
    let start = (cx - dx * len / 2.0, cy - dy * len / 2.0);
    // Stop positions: missing ones are spread evenly between known ones (the first
    // defaults to 0 and the last to the full length), and none is before an earlier one.
    let n = g.stops.len();
    let mut pos: Vec<Option<f32>> = g
        .stops
        .iter()
        .map(|(_, p)| p.map(|p| p.resolve(len)))
        .collect();
    if pos[0].is_none() {
        pos[0] = Some(0.0);
    }
    if pos[n - 1].is_none() {
        pos[n - 1] = Some(len);
    }
    let mut max = f32::MIN;
    for p in pos.iter_mut().flatten() {
        max = max.max(*p);
        *p = max;
    }
    let mut i = 0;
    while i < n {
        if pos[i].is_none() {
            let a = i - 1;
            let b = (i..n).find(|&j| pos[j].is_some()).unwrap_or(n - 1);
            let (pa, pb) = (pos[a].unwrap_or(0.0), pos[b].unwrap_or(len));
            for (k, p) in pos.iter_mut().enumerate().take(b).skip(a + 1) {
                *p = Some(pa + (pb - pa) * (k - a) as f32 / (b - a) as f32);
            }
            i = b;
        }
        i += 1;
    }
    let pos: Vec<f32> = pos.into_iter().map(|p| p.unwrap_or(0.0)).collect();
    let Some(tile) = KRect::from_xywh(0.0, 0.0, w, h) else {
        return;
    };
    let mut clip = PathBuilder::new();
    clip.push_rect(tile);
    let Some(clip) = clip.finish() else {
        return;
    };
    surface.push_clip_path(&clip, &FillRule::NonZero);
    // Each band is a rectangle along the gradient line, turned to its direction.
    let far = w + h;
    let band = |surface: &mut Surface, from: f32, to: f32, paint: Fill| {
        if to <= from {
            return;
        }
        let Some(r) = KRect::from_xywh(from, -far, to - from, 2.0 * far) else {
            return;
        };
        let mut pb = PathBuilder::new();
        pb.push_rect(r);
        if let Some(path) = pb.finish() {
            // Along x is along the gradient line.
            let t = Transform::from_row(dx, dy, -dy, dx, start.0, start.1);
            surface.push_transform(&t);
            surface.set_fill(Some(paint));
            surface.set_stroke(None);
            surface.draw_path(&path);
            surface.pop();
        }
    };
    let (first, last) = (g.stops[0].0, g.stops[n - 1].0);
    // A repeating gradient repeats its stops, from the first to the last, over the
    // whole line (CSS Images 3, section 3.6).
    let period = pos[n - 1] - pos[0];
    let repeats: Vec<f32> = if g.repeating && period > 0.01 {
        let from = ((-far - pos[0]) / period).floor() as i64;
        let to = ((far + len - pos[0]) / period).ceil() as i64;
        if to - from > 100_000 {
            Vec::new()
        } else {
            (from..=to).map(|k| k as f32 * period).collect()
        }
    } else {
        Vec::new()
    };
    if repeats.is_empty() {
        band(surface, -far, pos[0], fill(first));
    }
    let segments = (0..n - 1).flat_map(|k| {
        let shifts = if repeats.is_empty() {
            vec![0.0]
        } else {
            repeats.clone()
        };
        shifts.into_iter().map(move |d| (k, d))
    });
    for (k, shift) in segments {
        let (c0, c1) = (g.stops[k].0, g.stops[k + 1].0);
        let (p0, p1) = (pos[k] + shift, pos[k + 1] + shift);
        if c0 == c1 || p1 - p0 < 0.01 {
            band(surface, p0, p1, fill(c0));
            continue;
        }
        let stop = |c: Rgba, offset: f32| krilla::paint::Stop {
            offset: NormalizedF32::new(offset).unwrap_or(NormalizedF32::ZERO),
            color: rgb::Color::new(c.r, c.g, c.b).into(),
            opacity: NormalizedF32::new(c.a.clamp(0.0, 1.0)).unwrap_or(NormalizedF32::ONE),
        };
        let gradient = krilla::paint::LinearGradient {
            x1: p0,
            y1: 0.0,
            x2: p1,
            y2: 0.0,
            transform: Transform::identity(),
            spread_method: krilla::paint::SpreadMethod::Pad,
            stops: vec![stop(c0, 0.0), stop(c1, 1.0)],
            anti_alias: false,
        };
        band(
            surface,
            p0,
            p1,
            Fill {
                paint: gradient.into(),
                opacity: NormalizedF32::ONE,
                rule: FillRule::NonZero,
            },
        );
    }
    if repeats.is_empty() {
        band(surface, pos[n - 1], far + len, fill(last));
    }
    surface.pop();
}

/// A float or positioned box painted on its own.
struct Layer<'f> {
    fragment: &'f Fragment,
    cb_width: f32,
    /// The z-index of a positioned box; `None` for a float.
    z: Option<i32>,
    /// Whether it is inside a repeated copy.
    artifact: bool,
}

/// A font as it is embedded: the file, the index in it, and the axes of a variable font.
type FontKey = (u64, u32, Vec<([u8; 4], u32)>);

struct Painter<'a, 't> {
    tree: &'a BoxTree,
    fonts: HashMap<FontKey, Option<Font>>,
    images: Option<&'a HashMap<String, LoadedImage>>,
    tagger: &'t mut Tagger<'a>,
    /// Inside a repeated copy: everything is an artifact.
    artifact: bool,
    /// Inside a page-margin box: the type of its artifacts (header, footer).
    pagination: Option<ArtifactType>,
    /// The boxes with `opacity` below 1 that are being painted, outermost first.
    faded: Vec<crate::boxes::BoxId>,
    /// Inside a table with collapsed borders: rows and cells were decorated with the
    /// table.
    collapsed: bool,
    /// The box whose background is the document canvas (the root, or the body).
    canvas_box: Option<BoxId>,
    /// The index of the page being painted.
    page_index: usize,
    /// The fragments of sliced boxes with a background image, in order: their page,
    /// position and height (the image is positioned over the whole box).
    slices: HashMap<BoxId, Vec<(usize, f32, f32, f32)>>,
    /// The fragments of tables with columns or row groups that have backgrounds, the
    /// same way.
    table_slices: HashMap<BoxId, Vec<(usize, f32, f32, f32)>>,
    /// See [`PagedLayout::cell_layers`].
    cell_layers: HashMap<BoxId, Vec<(BoxId, crate::layout::Rect)>>,
    /// The fragments (without children) of the table, row group and row being
    /// painted, outermost first: the backgrounds of row groups and rows are painted
    /// in their cells.
    table_stack: Vec<Fragment>,
    /// The fragments on this page of each box with a transform to paint.
    transformed: HashMap<BoxId, Vec<crate::layout::Rect>>,
    /// The fragments on every page (page index, rect) of each box with a transform
    /// to paint.
    paged_transforms: HashMap<BoxId, Vec<(usize, crate::layout::Rect)>>,
    /// The top of the page area of each page.
    page_tops: Vec<f32>,
    /// The boxes whose transform is applied to what is being painted.
    applied: Vec<BoxId>,
    /// The fragments (without children) on this page of each box that clips.
    clippers: HashMap<BoxId, Vec<Fragment>>,
    /// The boxes whose clip is applied to what is being painted.
    applied_clips: Vec<BoxId>,
    /// Outlines to paint over the rest of the page: boxes and their border boxes.
    outlines: Vec<(BoxId, crate::layout::Rect)>,
    /// The font of the fillable fields, when they were asked for.
    form_font: Option<&'a FormFont>,
    /// The fillable fields so far.
    fields: Vec<Field>,
    /// The annotations that stand for those of this page.
    field_annotations: Vec<(usize, (usize, usize), Annotation)>,
    /// Why some controls are not fillable.
    unfillable: Vec<String>,
    /// Whether the page is turned (`page-orientation`).
    rotated: bool,
}

/// The clip of a fragment of a box that clips its overflow (`overflow` other than
/// `visible`, paint containment): its padding box, on the axes it clips.
fn clip_path(s: &ComputedStyle, f: &Fragment) -> Option<krilla::geom::Path> {
    let (clip_x, clip_y) = (
        s.overflow_x.clips() || s.contain.paint,
        s.overflow_y.clips() || s.contain.paint,
    );
    if !clip_x && !clip_y {
        return None;
    }
    let border = border_widths(s);
    let r = f.rect;
    let far = 1.0e6;
    let (x, w) = if clip_x {
        (r.x + border.left, r.width - border.left - border.right)
    } else {
        (r.x - far, r.width + 2.0 * far)
    };
    let (y, h) = if clip_y {
        let clone = cloned(s, f);
        let top = if f.continues_before && !clone {
            0.0
        } else {
            border.top
        };
        let bottom = if f.continues_after && !clone {
            0.0
        } else {
            border.bottom
        };
        (r.y + top, r.height - top - bottom)
    } else {
        (r.y - far, r.height + 2.0 * far)
    };
    // An empty box still paints its content, clipped away: text hidden this way
    // (visually hidden text for screen readers) stays in the tagged content.
    let mut pb = PathBuilder::new();
    pb.push_rect(KRect::from_xywh(x, y, w.max(0.001), h.max(0.001))?);
    pb.finish()
}

/// `t`, or no transform when it would take the current one out of range: nested
/// transforms each of them finite (`scale(10)` a few dozen levels deep) can compose to
/// one that overflows, and the PDF writer cannot place anything under it. Such a box
/// would be too large to see; it is painted untransformed instead.
fn bounded(surface: &Surface, t: &Transform) -> Transform {
    // The current transform times `t` (`t` applies first).
    let m = surface.ctm();
    let composed = [
        m.sx() * t.sx() + m.kx() * t.ky(),
        m.ky() * t.sx() + m.sy() * t.ky(),
        m.sx() * t.kx() + m.kx() * t.sy(),
        m.ky() * t.kx() + m.sy() * t.sy(),
        m.sx() * t.tx() + m.kx() * t.ty() + m.tx(),
        m.ky() * t.tx() + m.sy() * t.ty() + m.ty(),
    ];
    let ok = composed.iter().all(|v| v.is_finite() && v.abs() < 1e12);
    if ok { *t } else { Transform::identity() }
}

/// The transform of box style `s` for its fragment at `r`, if it has one to paint
/// (translations are applied by layout).
fn paint_transform(s: &ComputedStyle, r: crate::layout::Rect) -> Option<Transform> {
    if !s.transform.is_some() || s.transform.translation().is_some() {
        return None;
    }
    let origin = (
        s.transform_origin.x.resolve(r.width),
        s.transform_origin.y.resolve(r.height),
    );
    // (Rounding noise of quarter-turn rotations is dropped, so an axis-aligned
    // result stays axis-aligned.)
    let snap = |v: f32| if v.abs() < 1e-5 { 0.0 } else { v };
    let [a, b, c, d, e, g] = s.transform.matrix(r.width, r.height, origin);
    let (a, b, c, d) = (snap(a), snap(b), snap(c), snap(d));
    Some(Transform::from_row(
        a,
        b,
        c,
        d,
        r.x + e - a * r.x - c * r.y,
        r.y + g - b * r.x - d * r.y,
    ))
}

fn fill(color: Rgba) -> Fill {
    Fill {
        paint: rgb::Color::new(color.r, color.g, color.b).into(),
        opacity: NormalizedF32::new(color.a.clamp(0.0, 1.0)).unwrap_or(NormalizedF32::ONE),
        rule: FillRule::NonZero,
    }
}

fn fill_rect(surface: &mut Surface, x: f32, y: f32, w: f32, h: f32, color: Rgba) {
    if color.a <= 0.0 || w <= 0.0 || h <= 0.0 {
        return;
    }
    let Some(rect) = KRect::from_xywh(x, y, w, h) else {
        return;
    };
    let mut pb = PathBuilder::new();
    pb.push_rect(rect);
    if let Some(path) = pb.finish() {
        surface.set_fill(Some(fill(color)));
        surface.set_stroke(None);
        surface.draw_path(&path);
    }
}

/// The content area of a box with border box `r`.
fn content_area(s: &ComputedStyle, r: crate::layout::Rect, cb_width: f32) -> Option<KRect> {
    let border = border_widths(s);
    let padding = paddings(s, cb_width);
    KRect::from_xywh(
        r.x + border.left + padding.left,
        r.y + border.top + padding.top,
        r.width - border.left - border.right - padding.left - padding.right,
        r.height - border.top - border.bottom - padding.top - padding.bottom,
    )
}

/// Draws a form control in `area`.
fn paint_control(surface: &mut Surface, control: ControlKind, area: KRect, color: Rgba) {
    let area = (area.left(), area.top(), area.width(), area.height());
    for (segments, color) in shapes(control, area, color) {
        let mut pb = PathBuilder::new();
        for s in segments {
            match s {
                Segment::Move(x, y) => pb.move_to(x, y),
                Segment::Line(x, y) => pb.line_to(x, y),
                Segment::Curve([a, b, c, d, e, f]) => pb.cubic_to(a, b, c, d, e, f),
                Segment::Close => pb.close(),
            }
        }
        if let Some(path) = pb.finish() {
            surface.set_fill(Some(fill(color)));
            surface.set_stroke(None);
            surface.draw_path(&path);
        }
    }
}

/// Draws the arrow of a menu, in the padding on the right of its content.
fn paint_menu_arrow(surface: &mut Surface, content: KRect, padding: f32, color: Rgba) {
    if padding < 10.0 {
        return;
    }
    let x = content.right() + padding / 2.0;
    let y = (content.top() + content.bottom()) / 2.0;
    let mut pb = PathBuilder::new();
    pb.move_to(x - 4.0, y - 2.0);
    pb.line_to(x + 4.0, y - 2.0);
    pb.line_to(x, y + 3.0);
    pb.close();
    if let Some(path) = pb.finish() {
        surface.set_fill(Some(fill(color)));
        surface.set_stroke(None);
        surface.draw_path(&path);
    }
}

fn stroke_line(
    surface: &mut Surface,
    from: (f32, f32),
    to: (f32, f32),
    width: f32,
    color: Rgba,
    style: BorderStyle,
) {
    let mut pb = PathBuilder::new();
    pb.move_to(from.0, from.1);
    pb.line_to(to.0, to.1);
    let Some(path) = pb.finish() else { return };
    let dash = match style {
        BorderStyle::Dashed => Some(StrokeDash {
            array: vec![3.0 * width, 3.0 * width],
            offset: 0.0,
        }),
        BorderStyle::Dotted => Some(StrokeDash {
            array: vec![width, width],
            offset: 0.0,
        }),
        _ => None,
    };
    surface.set_fill(None);
    surface.set_stroke(Some(Stroke {
        paint: rgb::Color::new(color.r, color.g, color.b).into(),
        width,
        opacity: NormalizedF32::new(color.a.clamp(0.0, 1.0)).unwrap_or(NormalizedF32::ONE),
        dash,
        ..Stroke::default()
    }));
    surface.draw_path(&path);
    surface.set_stroke(None);
}

impl Painter<'_, '_> {
    fn font(&mut self, run: &GlyphRun) -> Option<Font> {
        self.fonts
            .entry((
                run.font.id(),
                run.font_index,
                run.variations
                    .iter()
                    .map(|(tag, value)| (*tag, value.to_bits()))
                    .collect(),
            ))
            .or_insert_with(|| {
                let data: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(run.font.clone());
                let variations: Vec<_> = run
                    .variations
                    .iter()
                    .map(|(tag, value)| (Tag::new(tag), *value))
                    .collect();
                Font::new_variable(Data::from(data), run.font_index, &variations)
            })
            .clone()
    }

    /// Whether a fragment is painted as a layer of its own (CSS 2.1 appendix E): floats
    /// and positioned boxes, with their z-index (floats have none).
    fn layer(&self, f: &Fragment) -> Option<Option<i32>> {
        if !matches!(f.kind, FragmentKind::Box) || self.tree.root == Some(f.id) {
            return None;
        }
        let b = self.tree.get(f.id);
        // Flex and grid items, and page-margin boxes, take a z-index without being
        // positioned (CSS Flexbox 1 section 4.3, CSS Grid 1 section 9.1).
        let item = b.style.z_index.is_some()
            && (b
                .parent
                .is_some_and(|p| matches!(self.tree.get(p).kind, BoxKind::Flex | BoxKind::Grid))
                || self.tree.margin_box(f.id).is_some());
        if b.style.position != Position::Static || item {
            Some(Some(b.style.z_index.unwrap_or(0)))
        } else if b.style.float != Float::None && b.is_out_of_flow() {
            Some(None)
        } else {
            None
        }
    }

    /// The z-index of a positioned box placed at the page level, out of its
    /// ancestors' fragments: with `auto`, it is painted in the stacking context of the
    /// nearest positioned ancestor with a z-index.
    fn hoisted_z(&self, id: BoxId, z: i32) -> i32 {
        if self.tree.get(id).style.z_index.is_some() {
            return z;
        }
        let mut cur = self.tree.get(id).parent;
        while let Some(p) = cur {
            let s = &self.tree.get(p).style;
            if s.position != Position::Static
                && let Some(z) = s.z_index
            {
                return z;
            }
            cur = self.tree.get(p).parent;
        }
        z
    }

    /// The layers below `f` that are not inside another layer, in tree order;
    /// `artifact` tells whether `f` is inside a repeated copy.
    fn collect_layers<'f>(&self, f: &'f Fragment, artifact: bool, out: &mut Vec<Layer<'f>>) {
        let artifact = artifact || f.repeated;
        for c in &f.children {
            match self.layer(c) {
                Some(z) => out.push(Layer {
                    fragment: c,
                    cb_width: f.rect.width,
                    z,
                    artifact: artifact || c.repeated,
                }),
                None => self.collect_layers(c, artifact, out),
            }
        }
    }

    /// Paints the fragments of a page in painting order: margin boxes with a negative
    /// z-index, the page area (`area`), positioned layers with a negative z-index, the
    /// normal flow, floats, then the other positioned layers by z-index (tree order
    /// among equals).
    fn paint_page(
        &mut self,
        surface: &mut Surface,
        fragments: &[Fragment],
        cb_width: f32,
        area: impl FnOnce(&mut Surface),
    ) {
        fn find(tree: &BoxTree, f: &Fragment, out: &mut HashMap<BoxId, Vec<crate::layout::Rect>>) {
            if matches!(f.kind, FragmentKind::Box)
                && paint_transform(&tree.get(f.id).style, f.rect).is_some()
            {
                out.entry(f.id).or_default().push(f.rect);
            }
            for c in &f.children {
                find(tree, c, out);
            }
        }
        fn clippers(tree: &BoxTree, f: &Fragment, out: &mut HashMap<BoxId, Vec<Fragment>>) {
            if matches!(f.kind, FragmentKind::Box)
                && tree.root != Some(f.id)
                && clip_path(&tree.get(f.id).style, f).is_some()
            {
                out.entry(f.id).or_default().push(Fragment {
                    id: f.id,
                    rect: f.rect,
                    kind: FragmentKind::Box,
                    children: Vec::new(),
                    continues_before: f.continues_before,
                    continues_after: f.continues_after,
                    repeated: f.repeated,
                });
            }
            for c in &f.children {
                clippers(tree, c, out);
            }
        }
        self.transformed.clear();
        self.clippers.clear();
        for f in fragments {
            find(self.tree, f, &mut self.transformed);
            clippers(self.tree, f, &mut self.clippers);
        }
        let mut layers = Vec::new();
        for f in fragments {
            match self.layer(f) {
                Some(z) => layers.push(Layer {
                    fragment: f,
                    cb_width,
                    z: z.map(|z| self.hoisted_z(f.id, z)),
                    artifact: f.repeated,
                }),
                None => self.collect_layers(f, false, &mut layers),
            }
        }
        let (below, layers): (Vec<Layer>, Vec<Layer>) = layers.into_iter().partition(|l| {
            l.z.is_some_and(|z| z < 0) && self.tree.margin_box(l.fragment.id).is_some()
        });
        self.paint_layers(surface, &below, true);
        area(surface);
        self.paint_layers(surface, &layers, true);
        for f in fragments {
            if self.layer(f).is_none() {
                self.paint(surface, f, cb_width);
            }
        }
        self.paint_layers(surface, &layers, false);
        // Outlines go over everything else (CSS 2.1 appendix E, step 10).
        let outlines = std::mem::take(&mut self.outlines);
        if !outlines.is_empty() {
            Tagger::start_artifact(surface);
            for (id, r) in outlines {
                paint_box_outline(surface, &self.tree.get(id).style, r);
            }
            surface.end_tagged();
        }
    }

    /// The box whose padding box is the containing block of layer box `id` (its parent
    /// for floats and relatively positioned boxes); `None` for the page.
    fn containing_box(&self, id: BoxId) -> Option<BoxId> {
        let s = &self.tree.get(id).style;
        let parent = self.tree.get(id).parent;
        match s.position {
            Position::Absolute | Position::Fixed => {
                let fixed = s.position == Position::Fixed;
                let mut cur = parent;
                while let Some(a) = cur {
                    let st = &self.tree.get(a).style;
                    if if fixed {
                        st.contains_fixed()
                    } else {
                        st.contains_positioned()
                    } {
                        return Some(a);
                    }
                    cur = self.tree.get(a).parent;
                }
                None
            }
            _ => parent,
        }
    }

    /// Whether box `id` is inside a multi-column container.
    fn in_columns(&self, id: BoxId) -> bool {
        let mut cur = self.tree.get(id).parent;
        while let Some(a) = cur {
            let s = &self.tree.get(a).style;
            if s.column_count.is_some() || s.column_width.is_some() {
                return true;
            }
            cur = self.tree.get(a).parent;
        }
        false
    }

    /// Paints the layers below (`negative`) or above the normal flow.
    fn paint_layers(&mut self, surface: &mut Surface, layers: &[Layer], negative: bool) {
        let mut order: Vec<&Layer> = layers
            .iter()
            .filter(|l| l.z.is_some_and(|z| z < 0) == negative)
            .collect();
        // Floats first, then positioned layers by z-index; the sort is stable.
        order.sort_by_key(|l| l.z.map_or((0, 0), |z| (1, z)));
        for l in order {
            let saved = (self.artifact, self.collapsed);
            self.artifact = l.artifact;
            self.collapsed = false;
            // The transforms of its ancestors, when it is painted apart from them.
            let mut chain = Vec::new();
            // (The fragments of its ancestors in the same column: the nearest ones.)
            let at = l.fragment.rect;
            let near = |r: &crate::layout::Rect| {
                // (A fragment that only touches it is farther than one it overlaps.)
                let dx = if at.x + at.width <= r.x + 0.01 {
                    r.x - at.x - at.width + 1.0
                } else if at.x + 0.01 >= r.x + r.width {
                    at.x - r.x - r.width + 1.0
                } else {
                    0.0
                };
                let dy = if at.y > r.y + r.height {
                    at.y - r.y - r.height
                } else if at.y + at.height < r.y {
                    r.y - at.y - at.height
                } else {
                    0.0
                };
                dx * 1000.0 + dy
            };
            // (Where the layer starts before its own translation.)
            let start_y = at.y
                - self
                    .tree
                    .get(l.fragment.id)
                    .style
                    .transform
                    .translation()
                    .map_or(0.0, |(_, ty)| ty.resolve(at.height));
            let mut cur = self.tree.get(l.fragment.id).parent;
            while let Some(a) = cur {
                // On a page where the box has no fragment, it has an empty one: at the
                // top of the page area after the box, where the layer starts before it.
                let elsewhere = || {
                    let v = self.paged_transforms.get(&a)?;
                    let page = self.page_index;
                    let (p, r) = if v.iter().all(|(p, _)| *p < page) {
                        let (p, r) = *v.last()?;
                        (
                            p,
                            crate::layout::Rect {
                                y: self.page_tops.get(page).copied().unwrap_or(r.y),
                                height: 0.0,
                                ..r
                            },
                        )
                    } else if v.iter().all(|(p, _)| *p > page) {
                        let (p, r) = *v.first()?;
                        (
                            p,
                            crate::layout::Rect {
                                y: start_y,
                                height: 0.0,
                                ..r
                            },
                        )
                    } else {
                        return None;
                    };
                    (p != page).then_some(r)
                };
                let rect = self.transformed.get(&a).and_then(|v| {
                    let r = v
                        .iter()
                        .copied()
                        .min_by(|p, q| near(p).total_cmp(&near(q)))?;
                    // In a later column where the box has no fragment, it has an empty
                    // one at the top of that column.
                    let top = v.iter().map(|f| f.y).fold(f32::INFINITY, f32::min);
                    // (The column step: between two of its fragments, else its width.)
                    let step = {
                        let mut xs: Vec<f32> = v.iter().map(|f| f.x).collect();
                        xs.sort_by(f32::total_cmp);
                        xs.windows(2)
                            .map(|w| w[1] - w[0])
                            .find(|d| *d > 0.01)
                            .unwrap_or(r.width)
                    };
                    if step > 0.0 && at.x + 0.01 >= r.x + r.width && self.in_columns(a) {
                        let n = ((at.x - r.x) / step).round().max(1.0);
                        return Some(crate::layout::Rect {
                            x: r.x + n * step,
                            y: top,
                            width: r.width,
                            height: 0.0,
                        });
                    }
                    // In an earlier column, it has an empty one where the layer starts.
                    if step > 0.0 && at.x + at.width <= r.x + 0.01 && self.in_columns(a) {
                        let n = ((r.x - at.x) / step).round().max(1.0);
                        return Some(crate::layout::Rect {
                            x: r.x - n * step,
                            y: start_y,
                            width: r.width,
                            height: 0.0,
                        });
                    }
                    Some(r)
                });
                let rect = rect.or_else(elsewhere);
                if !self.applied.contains(&a)
                    && let Some(r) = rect
                    && let Some(t) = paint_transform(&self.tree.get(a).style, r)
                {
                    chain.push((a, t));
                }
                cur = self.tree.get(a).parent;
            }
            for (a, t) in chain.iter().rev() {
                surface.push_transform(&bounded(surface, t));
                self.applied.push(*a);
            }
            // The clips of the boxes around its containing block.
            let mut clips = Vec::new();
            let mut cur = self.containing_box(l.fragment.id);
            while let Some(a) = cur {
                if !self.applied_clips.contains(&a)
                    && let Some(path) = self.clippers.get(&a).and_then(|v| {
                        // (Only in a column where it has a fragment.)
                        v.iter()
                            .filter(|f| {
                                f.rect.x < at.x + at.width && at.x < f.rect.x + f.rect.width
                            })
                            .min_by(|p, q| near(&p.rect).total_cmp(&near(&q.rect)))
                            .and_then(|f| clip_path(&self.tree.get(a).style, f))
                    })
                {
                    clips.push((a, path));
                }
                cur = self.tree.get(a).parent;
            }
            for (a, path) in clips.iter().rev() {
                surface.push_clip_path(path, &krilla::paint::FillRule::NonZero);
                self.applied_clips.push(*a);
            }
            self.paint_layer(surface, l.fragment, l.cb_width);
            for _ in &clips {
                surface.pop();
                self.applied_clips.pop();
            }
            for _ in &chain {
                surface.pop();
                self.applied.pop();
            }
            (self.artifact, self.collapsed) = saved;
        }
    }

    /// Paints a layer: its own normal flow, then the layers inside it.
    fn paint_layer(&mut self, surface: &mut Surface, f: &Fragment, cb_width: f32) {
        let mut layers = Vec::new();
        self.collect_layers(f, self.artifact, &mut layers);
        self.paint_layers(surface, &layers, true);
        self.paint(surface, f, cb_width);
        self.paint_layers(surface, &layers, false);
    }

    /// Paints a fragment and its descendants, except layers (painted on their own);
    /// `cb_width` is the containing block width (for percentage paddings).
    /// How far down the border of fieldset fragment `f` starts: half the amount its
    /// rendered legend is taller than its top border, on its first fragment.
    fn legend_shift(&self, f: &Fragment) -> Option<f32> {
        if f.continues_before {
            return None;
        }
        let legend = self.tree.rendered_legend(f.id)?;
        let l = f.children.iter().find(|c| c.id == legend)?;
        let top = border_widths(&self.tree.get(f.id).style).top;
        // (The legend's top edge is at the fragment's top when it is the taller.)
        let height = l.rect.y + l.rect.height - f.rect.y;
        // (Snapped to whole pixels, as browsers draw it.)
        (height > top + 0.01).then(|| ((height - top) / 2.0).round())
    }

    /// The horizontal extent (x, width) of the rendered legend of fieldset fragment
    /// `f`, whose border box is at `r`, on its first fragment with a top border.
    fn legend_gap(&self, f: &Fragment, r: crate::layout::Rect) -> Option<(f32, f32)> {
        if f.continues_before || border_widths(&self.tree.get(f.id).style).top <= 0.0 {
            return None;
        }
        let legend = self.tree.rendered_legend(f.id)?;
        let l = f.children.iter().find(|c| c.id == legend)?;
        let x = l.rect.x.max(r.x);
        let end = (l.rect.x + l.rect.width).min(r.x + r.width);
        (end > x).then_some((x, end - x))
    }

    fn paint(&mut self, surface: &mut Surface, f: &Fragment, cb_width: f32) {
        if matches!(f.kind, FragmentKind::Slice) {
            self.paint_slice(surface, f, cb_width);
            return;
        }
        let b = self.tree.get(f.id);
        let s = &b.style;
        let opacity = s.opacity.clamp(0.0, 1.0);
        if opacity < 1.0 {
            surface.push_opacity(NormalizedF32::new(opacity).unwrap_or(NormalizedF32::ONE));
            self.faded.push(f.id);
        }
        // Transforms other than translations (applied by layout, like relative offsets)
        // apply to the fragment and its content, about its center.
        let transform = matches!(f.kind, FragmentKind::Box)
            .then(|| paint_transform(s, f.rect))
            .flatten();
        let transformed = transform.is_some();
        if let Some(t) = transform {
            surface.push_transform(&bounded(surface, &t));
            self.applied.push(f.id);
        }
        let visible = s.visibility == Visibility::Visible;
        let saved = (self.artifact, self.collapsed, self.pagination);
        if f.repeated {
            self.artifact = true;
        }
        if let Some(name) = self.tree.margin_box(f.id) {
            self.pagination = Some(if name.starts_with("top") {
                ArtifactType::Header
            } else if name.starts_with("bottom") {
                ArtifactType::Footer
            } else {
                ArtifactType::PaginationOther
            });
        }
        let table_part = matches!(
            b.kind,
            BoxKind::TableRow | BoxKind::TableCell | BoxKind::TableRowGroup
        );
        let field = visible && matches!(f.kind, FragmentKind::Box) && self.add_field(f);
        let drawn_by_field = field
            && self
                .tagger
                .element(b.node)
                .is_some_and(|e| ControlKind::of(e).is_some());
        match &f.kind {
            FragmentKind::Line { line, .. } => {
                // The backgrounds and borders of inline boxes, under their text.
                for b in &line.inline_boxes {
                    let s = &self.tree.get(b.id).style;
                    if s.visibility != Visibility::Visible {
                        continue;
                    }
                    let r = crate::layout::Rect {
                        x: f.rect.x + b.x,
                        y: f.rect.y + b.y,
                        width: b.width,
                        height: b.height,
                    };
                    let w = border_widths(s);
                    let clone = s.box_decoration_break == BoxDecorationBreak::Clone;
                    let left = if b.first || clone { w.left } else { 0.0 };
                    let right = if b.last || clone { w.right } else { 0.0 };
                    self.start_artifact(surface);
                    fill_rect(surface, r.x, r.y, r.width, r.height, s.background_color);
                    paint_border_sides(surface, s, r, [w.top, right, w.bottom, left]);
                    surface.end_tagged();
                }
                for item in &line.items {
                    if let LineItem::Glyphs(run) = item {
                        self.paint_run(surface, f, run);
                    }
                }
            }
            // Replaced by the positioned box after layout; slices are painted apart.
            FragmentKind::Placeholder | FragmentKind::Slice => {}
            FragmentKind::ColumnRule { color, style } => {
                if visible {
                    let r = f.rect;
                    let x = r.x + r.width / 2.0;
                    self.start_artifact(surface);
                    stroke_line(
                        surface,
                        (x, r.y),
                        (x, r.y + r.height),
                        r.width,
                        *color,
                        *style,
                    );
                    surface.end_tagged();
                }
            }
            FragmentKind::Box => {
                // A fieldset's border and background start lower, centered on its
                // rendered legend when that is taller than the top border.
                let shifted = self.legend_shift(f).map(|d| Fragment {
                    id: f.id,
                    rect: crate::layout::Rect {
                        y: f.rect.y + d,
                        height: (f.rect.height - d).max(0.0),
                        ..f.rect
                    },
                    kind: FragmentKind::Box,
                    children: Vec::new(),
                    continues_before: f.continues_before,
                    continues_after: f.continues_after,
                    repeated: f.repeated,
                });
                let deco = shifted.as_ref().unwrap_or(f);
                let r = deco.rect;
                let is_root = self.tree.root == Some(f.id);
                if visible && !(self.collapsed && table_part) && !drawn_by_field {
                    self.start_artifact(surface);
                    if !is_root && self.canvas_box != Some(f.id) {
                        let c = background_clip_rect(s, deco, cb_width);
                        // (Edges snapped to whole pixels, as browsers paint them: boxes
                        // that meet at a fraction of a pixel leave no seam.)
                        // (Not under a transform: its pixels are not these.)
                        let snap = |v: f32| {
                            if self.applied.is_empty() {
                                v.round()
                            } else {
                                v
                            }
                        };
                        let (x0, y0) = (snap(c.x), snap(c.y));
                        let (x1, y1) = (snap(c.x + c.width), snap(c.y + c.height));
                        // Row groups and rows are painted in their cells.
                        if !matches!(b.kind, BoxKind::TableRow | BoxKind::TableRowGroup) {
                            if b.kind == BoxKind::TableCell {
                                let of = |k: BoxKind| {
                                    self.table_stack
                                        .iter()
                                        .rev()
                                        .find(|t| self.tree.get(t.id).kind == k)
                                };
                                let (table, row) = (of(BoxKind::Table), of(BoxKind::TableRow));
                                self.paint_cell_layers(surface, f, cb_width, table, row);
                            }
                            fill_rect(surface, x0, y0, x1 - x0, y1 - y0, s.background_color);
                            self.paint_box_image(surface, deco, cb_width, None);
                        }
                    }
                    if b.kind == BoxKind::Table && s.border_collapse == BorderCollapse::Collapse {
                        // Collapsed borders go over every background of the table.
                        self.paint_table_parts(surface, f, f, None, false);
                        self.paint_table_parts(surface, f, f, None, true);
                    }
                    // The top border leaves a gap for the rendered legend.
                    let gap = self.legend_gap(f, r).and_then(|(x, w)| {
                        let top = border_widths(s).top;
                        let far = 1.0e5;
                        let mut pb = PathBuilder::new();
                        pb.push_rect(KRect::from_xywh(
                            r.x - far,
                            r.y - far,
                            2.0 * far,
                            2.0 * far,
                        )?);
                        pb.push_rect(KRect::from_xywh(x, r.y, w.max(0.001), top.max(0.001))?);
                        pb.finish()
                    });
                    if let Some(path) = &gap {
                        surface.push_clip_path(path, &FillRule::EvenOdd);
                    }
                    self.paint_borders(surface, deco);
                    if gap.is_some() {
                        surface.pop();
                    }
                    surface.end_tagged();
                }
                if b.kind == BoxKind::Table {
                    self.collapsed = s.border_collapse == BorderCollapse::Collapse;
                }
                if visible
                    && !drawn_by_field
                    && let Some(area) = content_area(s, r, cb_width)
                {
                    if let BoxKind::Replaced(Replaced::Control(control)) = &b.kind {
                        self.mark(surface, f.id, area);
                        paint_control(surface, *control, area, s.color);
                        surface.end_tagged();
                    } else if b.pseudo.is_none()
                        && self
                            .tagger
                            .element(b.node)
                            .is_some_and(|e| ControlKind::of(e).is_some())
                    {
                        // Drawn with its background and borders: empty content for its state.
                        self.mark(surface, f.id, area);
                        surface.end_tagged();
                    } else if self.is_menu(f.id) {
                        self.start_artifact(surface);
                        paint_menu_arrow(surface, area, paddings(s, cb_width).right, s.color);
                        surface.end_tagged();
                    }
                }
                let key = match &b.kind {
                    BoxKind::Replaced(Replaced::Image { src: Some(src), .. }) => Some(src.clone()),
                    BoxKind::Replaced(Replaced::Svg) => b.node.map(inline_svg_key),
                    _ => None,
                };
                if visible
                    && let Some(key) = key
                    && let Some(image) = self.images.and_then(|m| m.get(&key))
                {
                    let border = border_widths(s);
                    let padding = paddings(s, cb_width);
                    let x = r.x + border.left + padding.left;
                    let y = r.y + border.top + padding.top;
                    let w = r.width - border.left - border.right - padding.left - padding.right;
                    let h = r.height - border.top - border.bottom - padding.top - padding.bottom;
                    if let Some(size) = Size::from_wh(w, h)
                        && let Some(rect) = KRect::from_xywh(x, y, w, h)
                    {
                        self.mark(surface, f.id, rect);
                        surface.push_transform(&Transform::from_translate(x, y));
                        match image {
                            LoadedImage::Raster(image) => surface.draw_image(image.clone(), size),
                            LoadedImage::Svg(tree) => {
                                crate::with_large_stack(|| {
                                    surface.draw_svg(tree, size, SvgSettings::default())
                                });
                            }
                            LoadedImage::Gradient(g) => paint_linear_gradient(surface, g, w, h),
                        }
                        surface.pop();
                        surface.end_tagged();
                    }
                }
            }
        }
        // `overflow` other than `visible` and paint containment clip the content to the
        // padding box (the root's applies to the page, which clips anyway).
        let (clip_x, clip_y) = (
            s.overflow_x.clips() || s.contain.paint,
            s.overflow_y.clips() || s.contain.paint,
        );
        let clip = matches!(f.kind, FragmentKind::Box)
            && self.tree.root != Some(f.id)
            && b.parent
                .is_some_and(|p| self.tree.root != Some(p) || b.kind != BoxKind::Block)
            && (clip_x || clip_y);
        let clip = clip.then(|| clip_path(s, f)).flatten();
        if let Some(path) = &clip {
            surface.push_clip_path(path, &krilla::paint::FillRule::NonZero);
            self.applied_clips.push(f.id);
        }
        let part = matches!(f.kind, FragmentKind::Box)
            && matches!(
                b.kind,
                BoxKind::Table | BoxKind::TableRowGroup | BoxKind::TableRow
            );
        if part {
            self.table_stack.push(Fragment {
                id: f.id,
                rect: f.rect,
                kind: FragmentKind::Box,
                children: Vec::new(),
                continues_before: f.continues_before,
                continues_after: f.continues_after,
                repeated: f.repeated,
            });
        }
        for c in &f.children {
            if !field && self.layer(c).is_none() {
                self.paint(surface, c, f.rect.width);
            }
        }
        if part {
            self.table_stack.pop();
        }
        if clip.is_some() {
            surface.pop();
            self.applied_clips.pop();
        }
        // The outline (each fragment gets one): over the rest of the page, unless it
        // is transformed or clipped here.
        if matches!(f.kind, FragmentKind::Box)
            && visible
            && s.outline_width > 0.0
            && !matches!(s.outline_style, BorderStyle::None | BorderStyle::Hidden)
        {
            if self.applied.is_empty() && self.applied_clips.is_empty() && opacity >= 1.0 {
                self.outlines.push((f.id, f.rect));
            } else {
                self.start_artifact(surface);
                paint_box_outline(surface, s, f.rect);
                surface.end_tagged();
            }
        }
        if matches!(f.kind, FragmentKind::Box)
            && !self.artifact
            && let Some(rect) = KRect::from_xywh(f.rect.x, f.rect.y, f.rect.width, f.rect.height)
        {
            self.tagger.mark_empty_cell(surface, f.id, rect);
        }
        (self.artifact, self.collapsed, self.pagination) = saved;
        if transformed {
            surface.pop();
            self.applied.pop();
        }
        if opacity < 1.0 {
            surface.pop();
            self.faded.pop();
        }
    }

    /// Leaves a fillable field in the place of a form control, when it can be one. Its
    /// value is then drawn by the field, not by the page.
    fn add_field(&mut self, f: &Fragment) -> bool {
        let Some(font) = self.form_font else {
            return false;
        };
        let b = self.tree.get(f.id);
        let (None, Some(node)) = (b.pseudo, b.node) else {
            return false;
        };
        let doc = self.tagger.document();
        let Some((kind, read_only, required)) = crate::forms::field(doc, node) else {
            return false;
        };
        let e = self.tagger.element(b.node);
        let attr = |name: &str| {
            e.and_then(|e| e.attr(name))
                .filter(|v| !v.trim().is_empty())
                .map(str::to_owned)
        };
        let name = attr("name").or_else(|| attr("id"));
        let shown = match &kind {
            FieldKind::Text { value, .. } => font.can_show(value),
            FieldKind::Choice { options, .. } => options
                .iter()
                .all(|(v, t)| font.can_show(v) && font.can_show(t)),
            _ => true,
        };
        let reason = if self.artifact || self.pagination.is_some() {
            "it is in repeated content"
        } else if f.continues_before || f.continues_after {
            "it breaks across pages"
        } else if !self.applied.is_empty() || self.rotated {
            "it is in rotated or transformed content"
        } else if !shown {
            "its text has characters that fields do not support (only those of Western \
             European languages)"
        } else {
            ""
        };
        if !reason.is_empty() {
            let name = name.as_deref().unwrap_or("without a name");
            let message = format!("form field {name}: {reason}");
            if !self.unfillable.contains(&message) {
                self.unfillable.push(message);
            }
            return false;
        }

        let s = &b.style;
        let control = matches!(kind, FieldKind::Checkbox { .. } | FieldKind::Radio { .. });
        let list = matches!(kind, FieldKind::Choice { list: true, .. });
        let empty = match &kind {
            // (Placeholders and the dots of passwords are not values.)
            FieldKind::Text { value, .. } => value.is_empty(),
            _ => control,
        };
        let mut marks = Vec::new();
        if !empty {
            self.field_marks(f, f.rect, list, &mut marks);
        }
        let label = crate::forms::name(doc, node);
        // The placeholder is not shown: it goes with the label.
        let label = match (label, attr("placeholder")) {
            (Some(l), Some(p)) if l != p.trim() => Some(format!("{l} ({})", p.trim())),
            (l, _) => l,
        };
        let r = f.rect;
        let Some(rect) = KRect::from_xywh(r.x, r.y, r.width, r.height) else {
            return false;
        };
        let index = self.fields.len();
        let Some(annotation) = self.tagger.add_field(f.id, node, rect, index) else {
            return false;
        };
        self.field_annotations.push(annotation);
        self.fields.push(Field {
            kind,
            name,
            label,
            read_only,
            required,
            width: r.width * PT_PER_PX,
            height: r.height * PT_PER_PX,
            font_size: s.font_size * PT_PER_PX,
            color: s.color,
            align: match s.text_align {
                TextAlign::Center => 1,
                TextAlign::Right => 2,
                _ => 0,
            },
            marks,
        });
        true
    }

    /// The text of a field and the highlights of its chosen options, from its fragments.
    fn field_marks(
        &self,
        f: &Fragment,
        field: crate::layout::Rect,
        list: bool,
        out: &mut Vec<Mark>,
    ) {
        for c in &f.children {
            if let FragmentKind::Line { line, .. } = &c.kind {
                let mut text = String::new();
                let mut x = f32::INFINITY;
                for item in &line.items {
                    if let LineItem::Glyphs(run) = item {
                        text.extend(run.text.chars().filter(|c| !c.is_control()));
                        x = run.glyphs.iter().map(|g| g.x).fold(x, f32::min);
                    }
                }
                if !text.trim().is_empty() && x.is_finite() {
                    out.push(Mark::Text {
                        x: (c.rect.x + x - field.x) * PT_PER_PX,
                        baseline: (c.rect.y + line.baseline - field.y) * PT_PER_PX,
                        text,
                    });
                }
                continue;
            }
            let chosen = list
                && self
                    .tagger
                    .element(self.tree.get(c.id).node)
                    .is_some_and(|e| e.is_html("option") && e.attr("selected").is_some());
            if chosen && matches!(c.kind, FragmentKind::Box) {
                out.push(Mark::Highlight {
                    x: (c.rect.x - field.x) * PT_PER_PX,
                    y: (c.rect.y - field.y) * PT_PER_PX,
                    w: c.rect.width * PT_PER_PX,
                    h: c.rect.height * PT_PER_PX,
                });
            }
            self.field_marks(c, field, list, out);
        }
    }

    /// Whether a box is a `<select>` that shows one option.
    fn is_menu(&self, id: BoxId) -> bool {
        let b = self.tree.get(id);
        b.pseudo.is_none()
            && b.style.appearance == Appearance::Auto
            && matches!(b.kind, BoxKind::Block | BoxKind::InlineBlock)
            && self
                .tagger
                .element(b.node)
                .is_some_and(|e| e.is_html("select") && !crate::forms::is_list_box(e))
    }

    /// Starts an artifact: a pagination artifact inside a page-margin box, a layout
    /// artifact elsewhere.
    fn start_artifact(&self, surface: &mut Surface) {
        Tagger::start_artifact_as(surface, self.pagination.unwrap_or(ArtifactType::Layout));
    }

    /// Starts marking content: tagged, or an artifact inside a repeated copy.
    fn mark(&mut self, surface: &mut Surface, id: crate::boxes::BoxId, rect: KRect) {
        if self.artifact {
            self.start_artifact(surface);
        } else {
            self.tagger.check_faded(id, &self.faded);
            self.tagger.start(surface, id, rect);
        }
    }

    /// Backgrounds (`borders` false) or borders of the rows and cells of a table with
    /// collapsed borders.
    /// `table` is the table's fragment and `row` the row `f` is in.
    fn paint_table_parts(
        &self,
        surface: &mut Surface,
        f: &Fragment,
        table: &Fragment,
        row: Option<&Fragment>,
        borders: bool,
    ) {
        for c in &f.children {
            let b = self.tree.get(c.id);
            if !matches!(c.kind, FragmentKind::Box)
                || !matches!(
                    b.kind,
                    BoxKind::TableRow | BoxKind::TableCell | BoxKind::TableRowGroup
                )
            {
                continue;
            }
            if b.style.visibility == Visibility::Visible {
                if borders {
                    self.paint_borders(surface, c);
                } else if b.kind == BoxKind::TableCell {
                    // Row groups and rows are painted in their cells, over the
                    // columns.
                    self.paint_cell_layers(surface, c, f.rect.width, Some(table), row);
                    let r = c.rect;
                    fill_rect(
                        surface,
                        r.x,
                        r.y,
                        r.width,
                        r.height,
                        b.style.background_color,
                    );
                    self.paint_box_image(surface, c, f.rect.width, None);
                }
            }
            let row = if b.kind == BoxKind::TableRow {
                Some(c)
            } else {
                row
            };
            self.paint_table_parts(surface, c, table, row, borders);
        }
    }

    /// A slice of content taller than a page: its children clipped to its rectangle.
    fn paint_slice(&mut self, surface: &mut Surface, f: &Fragment, cb_width: f32) {
        let r = f.rect;
        let Some(rect) = KRect::from_xywh(r.x - 1.0e5, r.y, 2.0e5, r.height.max(0.001)) else {
            return;
        };
        let mut pb = PathBuilder::new();
        pb.push_rect(rect);
        let Some(path) = pb.finish() else {
            return;
        };
        let saved = self.artifact;
        self.artifact |= f.repeated;
        surface.push_clip_path(&path, &FillRule::NonZero);
        for c in &f.children {
            if self.layer(c).is_none() {
                self.paint(surface, c, cb_width);
            }
        }
        surface.pop();
        self.artifact = saved;
    }

    /// The background image of a box fragment: positioned in the padding box (of the
    /// whole box when it is sliced across fragments) and drawn over the border box.
    /// The backgrounds of the column groups, columns, row groups and row over cell
    /// fragment `f`, in that order, painted in it (CSS 2.1, section 17.5.1).
    /// `table` and `row` are the fragments of its table and row it is painted in.
    fn paint_cell_layers(
        &self,
        surface: &mut Surface,
        f: &Fragment,
        cb_width: f32,
        table: Option<&Fragment>,
        row: Option<&Fragment>,
    ) {
        let r = f.rect;
        let clip = [r.x, r.y, r.width, r.height];
        if let Some(parts) = self.cell_layers.get(&f.id)
            && let Some(table) = table
        {
            // The table as laid out in one piece, from its fragments.
            let mut top = table.rect.y;
            if let Some(list) = self.table_slices.get(&table.id)
                && let Some(at) = list.iter().position(|&(p, x, y, _)| {
                    p == self.page_index
                        && (x - table.rect.x).abs() < 0.01
                        && (y - table.rect.y).abs() < 0.01
                })
            {
                top -= list[..at].iter().map(|p| p.3).sum::<f32>();
            }
            for &(id, rect) in parts {
                let s = &self.tree.get(id).style;
                if s.visibility != Visibility::Visible {
                    continue;
                }
                fill_rect(surface, r.x, r.y, r.width, r.height, s.background_color);
                if let Some(layer) = s.background_layer()
                    && let Some(image) = background_source(&layer, self.images)
                {
                    let area = [table.rect.x + rect.x, top + rect.y, rect.width, rect.height];
                    paint_background_image(surface, image, &layer, area, clip);
                }
            }
        }
        if let Some(part) = row
            && self.tree.get(part.id).style.visibility == Visibility::Visible
        {
            let s = &self.tree.get(part.id).style;
            fill_rect(surface, r.x, r.y, r.width, r.height, s.background_color);
            self.paint_box_image(surface, part, cb_width, Some(r));
        }
    }

    /// The background image of fragment `f`, positioned over the whole box when it is
    /// sliced, and painted over its border box or `clip`.
    fn paint_box_image(
        &self,
        surface: &mut Surface,
        f: &Fragment,
        cb_width: f32,
        clip: Option<crate::layout::Rect>,
    ) {
        let s = &self.tree.get(f.id).style;
        let Some(layer) = s.background_layer() else {
            return;
        };
        let Some(image) = background_source(&layer, self.images) else {
            return;
        };
        let r = f.rect;
        let border = border_widths(s);
        let (mut y, mut height) = (r.y, r.height);
        if let Some(parts) = self.slices.get(&f.id) {
            let at = parts.iter().position(|&(p, x, py, _)| {
                p == self.page_index && (x - r.x).abs() < 0.01 && (py - r.y).abs() < 0.01
            });
            if let Some(at) = at {
                y -= parts[..at].iter().map(|p| p.3).sum::<f32>();
                height = parts.iter().map(|p| p.3).sum();
            }
        } else {
            let clone = cloned(s, f);
            if f.continues_before && !clone {
                y -= border.top;
                height += border.top;
            }
            if f.continues_after && !clone {
                height += border.bottom;
            }
        }
        let padding = paddings(s, cb_width);
        let (l, t, rr, b) = match layer.origin {
            BackgroundOrigin::BorderBox => (0.0, 0.0, 0.0, 0.0),
            BackgroundOrigin::PaddingBox => (border.left, border.top, border.right, border.bottom),
            BackgroundOrigin::ContentBox => (
                border.left + padding.left,
                border.top + padding.top,
                border.right + padding.right,
                border.bottom + padding.bottom,
            ),
        };
        let area = [r.x + l, y + t, r.width - l - rr, height - t - b];
        let c = clip.unwrap_or(r);
        paint_background_image(surface, image, &layer, area, [c.x, c.y, c.width, c.height]);
    }

    fn paint_borders(&self, surface: &mut Surface, f: &Fragment) {
        let s = &self.tree.get(f.id).style;
        let w = border_widths(s);
        let r = f.rect;
        // Sliced boxes have no border where they continue; cloned ones repeat it.
        let clone = cloned(s, f);
        let top = if f.continues_before && !clone {
            0.0
        } else {
            w.top
        };
        let bottom = if f.continues_after && !clone {
            0.0
        } else {
            w.bottom
        };
        paint_border_sides(surface, s, r, [top, w.right, bottom, w.left]);
    }

    fn paint_run(&mut self, surface: &mut Surface, line: &Fragment, run: &GlyphRun) {
        let (x, y) = (line.rect.x, line.rect.y);
        let s = &self.tree.get(run.id).style;
        // A zero font size (MJML puts `font-size: 0` between inline blocks) draws nothing,
        // and its glyph advances would divide by zero.
        if s.visibility != Visibility::Visible || run.glyphs.is_empty() || run.font_size <= 0.0 {
            return;
        }
        let Some(font) = self.font(run) else { return };
        let size = run.font_size;
        let baseline = y + run.baseline;
        let start_x = x + run.glyphs[0].x;
        let mut cursor = run.glyphs[0].x;
        let glyphs: Vec<KrillaGlyph> = run
            .glyphs
            .iter()
            .map(|g| {
                let glyph = KrillaGlyph {
                    glyph_id: GlyphId::new(g.id),
                    text_range: g.cluster.clone(),
                    x_advance: g.advance / size,
                    x_offset: (g.x - cursor) / size,
                    y_offset: -g.y / size,
                    y_advance: 0.0,
                    location: None,
                };
                cursor = g.x + g.advance;
                glyph
            })
            .collect();

        surface.set_fill(Some(fill(s.color)));
        surface.set_stroke(run.synthetic_bold.then(|| Stroke {
            paint: rgb::Color::new(s.color.r, s.color.g, s.color.b).into(),
            width: size * 0.03,
            opacity: NormalizedF32::new(s.color.a.clamp(0.0, 1.0)).unwrap_or(NormalizedF32::ONE),
            ..Stroke::default()
        }));
        let left = start_x;
        let right = x + run
            .glyphs
            .iter()
            .map(|g| g.x + g.advance)
            .fold(f32::MIN, f32::max);
        let area = KRect::from_xywh(
            left,
            y,
            (right - left).max(0.01),
            line.rect.height.max(0.01),
        );
        // A leader's dots are decoration: an artifact, not text read aloud.
        let leader = matches!(self.tree.get(run.id).kind, BoxKind::Leader(_));
        let area = if leader {
            self.start_artifact(surface);
            None
        } else {
            area
        };
        if let Some(area) = area {
            self.mark(surface, run.id, area);
        }
        let skew = run.synthetic_skew.map(|deg| deg.to_radians().tan());
        if let Some(k) = skew {
            surface.push_transform(&Transform::from_row(1.0, 0.0, -k, 1.0, k * baseline, 0.0));
        }
        surface.draw_glyphs(
            Point::from_xy(start_x, baseline),
            &glyphs,
            font,
            &run.text,
            size,
            false,
        );
        if skew.is_some() {
            surface.pop();
        }
        surface.set_stroke(None);
        if area.is_some() || leader {
            surface.end_tagged();
        }

        let color = s.text_decoration_color.unwrap_or(s.color);
        let decorations = [run.underline, run.strikethrough];
        if decorations.iter().any(Option::is_some) {
            self.start_artifact(surface);
        }
        for (offset, thickness) in [run.underline, run.strikethrough].into_iter().flatten() {
            fill_rect(
                surface,
                left,
                baseline + offset - thickness / 2.0,
                right - left,
                thickness,
                color,
            );
        }
        if decorations.iter().any(Option::is_some) {
            surface.end_tagged();
        }
    }
}

/// Everything [`render_html`] needs besides the HTML.
#[derive(Default)]
pub struct RenderOptions<'a> {
    /// Extra author style sheets, applied after the document's own.
    pub stylesheets: Vec<String>,
    /// Loads linked style sheets, `@font-face` fonts and images by URL.
    pub load: Option<&'a ResourceLoadFn<'a>>,
    /// Bundled and added fonts; [`FontDb::new`] when `None`.
    pub fonts: Option<FontDb>,
    /// Run the document's inline scripts before styling it (off by default; needs the
    /// `scripts` feature: see `crate::script`).
    pub scripts: bool,
    /// Limits for the scripts, and the clock they are measured with.
    #[cfg(feature = "scripts")]
    pub script_options: crate::script::ScriptOptions,
    /// Also write this PDF/A level. [`RenderOutput::pdf_a`] says whether it was possible.
    pub pdf_a: Option<PdfA>,
    /// The creation date, written when given. PDF/A needs one.
    pub date: Option<Date>,
    /// Files to attach, besides those of the document (`<link rel="attachment">`). Of the
    /// PDF/A levels, only 3a, 3b and 3u allow them.
    pub attachments: Vec<Attachment>,
    /// Make text fields, menus, lists, check boxes and radio buttons fillable (off by
    /// default). The other controls are drawn.
    pub fillable_forms: bool,
}

/// What [`render_html`] produced and what it could not use.
#[derive(Debug, Clone, Default)]
pub struct RenderOutput {
    /// The PDF file.
    pub pdf: Vec<u8>,
    /// Number of pages.
    pub pages: usize,
    /// Characters no font had.
    pub missing_glyphs: Vec<char>,
    /// Text of the document that is not in the PDF, by a bug or a limit of the renderer:
    /// see [`crate::lost_text`].
    pub lost_text: Vec<String>,
    /// `@font-face` fonts that could not be loaded.
    pub fonts: FontFaceDiagnostics,
    /// Image URLs that could not be loaded or decoded.
    pub unloaded_images: Vec<String>,
    /// Style sheets that could not be loaded.
    pub unloaded_stylesheets: Vec<String>,
    /// Attachments of the document that could not be loaded.
    pub unloaded_attachments: Vec<String>,
    /// Whether the PDF was written (and validated) as PDF/UA-1.
    pub pdf_ua: bool,
    /// The PDF/A level the PDF was written (and validated) as.
    pub pdf_a: Option<PdfA>,
    /// Accessibility problems of the document.
    pub accessibility: Vec<AccessibilityIssue>,
    /// Why the PDF is not PDF/A, when that was asked for.
    pub archival_issues: Vec<String>,
    /// The number of fillable fields, when they were asked for.
    pub fields: usize,
    /// The controls that could not be fillable, and why. They are drawn with their values.
    pub unfillable: Vec<String>,
    /// Uncaught exceptions and other problems of the document's scripts, when they
    /// were run.
    pub script_errors: Vec<String>,
}

/// Parses the document and, when asked to, runs its scripts on it.
fn parse_and_run_scripts(
    html: &str,
    options: &RenderOptions,
    load: &dyn Fn(&str) -> Option<String>,
) -> (crate::dom::Document, Vec<String>) {
    if !options.scripts {
        return (crate::dom::Document::parse(html), Vec::new());
    }
    #[cfg(feature = "scripts")]
    {
        let dom = crate::dom::Document::parse_with_scripting(html, true);
        let (dom, report) = crate::script::run_scripts(dom, Some(load), &options.script_options);
        (dom, report.errors)
    }
    #[cfg(not(feature = "scripts"))]
    {
        let _ = load;
        (
            crate::dom::Document::parse(html),
            vec!["scripts were not run: built without the `scripts` feature".to_owned()],
        )
    }
}

/// Renders an HTML document to PDF: parse, style, build boxes, lay out into pages and
/// write tagged PDF, as PDF/UA-1 when the document has no accessibility errors.
pub fn render_html(html: &str, options: &RenderOptions) -> Result<RenderOutput, String> {
    crate::with_phase_stack(|| render_html_in(html, options))
}

fn render_html_in(html: &str, options: &RenderOptions) -> Result<RenderOutput, String> {
    // `data:` URLs are decoded here; other URLs go to the caller's loader.
    let load = |url: &str| {
        if url
            .trim_start()
            .get(..5)
            .is_some_and(|s| s.eq_ignore_ascii_case("data:"))
        {
            decode_data_url(url)
        } else {
            options.load.and_then(|f| f(url))
        }
    };
    let load_text = |url: &str| load(url).map(|b| String::from_utf8_lossy(&b).into_owned());
    let style_options = StyleOptions {
        stylesheets: options.stylesheets.clone(),
        load: Some(&load_text),
        ..StyleOptions::default()
    };
    let (dom, script_errors) = parse_and_run_scripts(html, options, &load_text);
    let doc = style_document(dom, &style_options);
    let mut tree = crate::boxes::build_box_tree(&doc);

    let mut fonts = options.fonts.clone().unwrap_or_default();
    let font_faces = fonts.add_font_faces(&doc.font_faces, &load);

    // PDF/A does not allow images to ask for smoothing when they are enlarged.
    let smooth = options.pdf_a.is_none();
    // Decode every image once: their sizes are needed by layout.
    let mut images = HashMap::new();
    let mut unloaded_images = Vec::new();
    let in_tree = tree
        .root
        .map(|r| tree.descendants(r))
        .unwrap_or_default()
        .into_iter()
        .flat_map(|id| {
            let b = tree.get(id);
            let src = match &b.kind {
                BoxKind::Replaced(Replaced::Image { src: Some(src), .. }) => Some(src.clone()),
                _ => None,
            };
            let bg = match &b.style.background_image {
                Some(BackgroundImage::Url(u)) => Some(u.clone()),
                _ => None,
            };
            src.into_iter().chain(bg)
        });
    for src in in_tree.chain(margin_box_images(&doc)).collect::<Vec<_>>() {
        if !images.contains_key(&src) && !unloaded_images.contains(&src) {
            let decoded = match crate::style::properties::parse_gradient_url(&src) {
                Some(g) => Some(LoadedImage::Gradient(g)),
                None => load(&src).and_then(|d| decode_image_with(d, &fonts, smooth)),
            };
            match decoded {
                Some(image) => {
                    images.insert(src, image);
                }
                None => unloaded_images.push(src),
            }
        }
    }
    // Inline `<svg>` elements, drawn in the color of their element (`currentColor`).
    for id in tree.root.map(|r| tree.descendants(r)).unwrap_or_default() {
        let b = tree.get(id);
        if let BoxKind::Replaced(Replaced::Svg) = &b.kind
            && let Some(node) = b.node
        {
            let c = b.style.color;
            let style = format!("color:rgba({},{},{},{})", c.r, c.g, c.b, c.a);
            if let Some(svg) = decode_svg(
                doc.document.to_xml(node, &style).as_bytes(),
                fonts.svg_fonts(),
            ) {
                images.insert(inline_svg_key(node), LoadedImage::Svg(svg));
            }
        }
    }
    let image_size = |src: &str| images.get(src).map(LoadedImage::size);

    let mut text = TextContext::new(fonts);
    let layout_options = LayoutOptions {
        image_size: Some(&image_size),
    };
    let mut layout = layout_document(&doc, &tree, &mut text, &layout_options);
    // `target-counter()` needs the pages of its targets: lay out again with the pages
    // found, until they no longer change (the numbers can move line and page breaks).
    // So does a footnote counter reset by `@page` rules (per-page numbering).
    let footnote_resets = doc.page_rules.iter().any(|r| {
        r.declarations.iter().any(|d| {
            d.name.eq_ignore_ascii_case("counter-reset")
                && d.value.to_ascii_lowercase().contains("footnote")
        })
    });
    if tree.uses_targets || footnote_resets {
        let mut known = crate::boxes::Targets::default();
        for _ in 0..3 {
            let found = targets(&doc, &tree, &layout);
            if found == known {
                break;
            }
            tree = crate::boxes::build_box_tree_with(&doc, &found);
            layout = layout_document(&doc, &tree, &mut text, &layout_options);
            known = found;
        }
    }
    layout_margin_boxes(&doc, &mut tree, &mut layout, &mut text, &layout_options);
    layout.unfonted = std::mem::take(&mut text.unfonted);
    let missing_glyphs = missing_glyphs(&layout);
    let form_font = if options.fillable_forms {
        text.fonts.form_font()
    } else {
        None
    };
    let (attachments, unloaded_attachments) =
        attachments::collect(&doc.document, &options.attachments, &load);
    let out = write_pdf(
        &doc,
        &tree,
        &layout,
        &PdfOptions {
            images: Some(&images),
            pdf_ua: true,
            pdf_a: options.pdf_a,
            date: options.date,
            attachments: &attachments,
            form_font: form_font.as_ref(),
        },
    )?;
    let mut unfillable = out.unfillable;
    if options.fillable_forms && form_font.is_none() {
        unfillable.push("form fields: they need a TrueType sans-serif font".to_owned());
    }
    Ok(RenderOutput {
        unloaded_attachments,
        pdf: out.pdf,
        pdf_ua: out.pdf_ua,
        pdf_a: out.pdf_a,
        accessibility: out.issues,
        archival_issues: out.archival_issues,
        fields: out.fields,
        unfillable,
        pages: layout.pages.len(),
        missing_glyphs,
        lost_text: crate::lost_text::lost_text(&doc, &tree, &layout),
        fonts: font_faces,
        unloaded_images,
        unloaded_stylesheets: doc.diagnostics.unloaded_stylesheets.clone(),
        script_errors,
    })
}

/// The images in the `content` of page-margin boxes (`url()`), which are only
/// generated after layout.
fn margin_box_images(doc: &StyledDocument) -> Vec<String> {
    let mut out = Vec::new();
    let mut scan = |value: &str| {
        let mut rest = value;
        while let Some(i) = rest.find("url(") {
            rest = &rest[i + 4..];
            let Some(end) = rest.find(')') else { break };
            let url = rest[..end].trim().trim_matches(['"', '\'']);
            if !url.is_empty() && !out.iter().any(|u| u == url) {
                out.push(url.to_owned());
            }
            rest = &rest[end..];
        }
    };
    for rule in &doc.page_rules {
        // Backgrounds of the page box and of margin boxes, and margin boxes' content.
        for d in &rule.declarations {
            if d.name.to_ascii_lowercase().starts_with("background") {
                scan(&d.value);
            }
        }
        for (_, decls) in &rule.margin_boxes {
            for d in decls {
                let name = d.name.to_ascii_lowercase();
                if name == "content" || name.starts_with("background") {
                    scan(&d.value);
                }
            }
        }
    }
    out
}

/// Decodes a PNG, JPEG, GIF, WebP or SVG image (text in SVG drawn with the bundled
/// fonts).
pub fn decode_image(data: Vec<u8>) -> Option<LoadedImage> {
    static BUNDLED: std::sync::OnceLock<FontDb> = std::sync::OnceLock::new();
    decode_image_with(data, BUNDLED.get_or_init(FontDb::new), true)
}

/// [`decode_image`], with text in SVG drawn with `fonts`; `smooth` images are interpolated
/// when they are enlarged.
fn decode_image_with(data: Vec<u8>, fonts: &FontDb, smooth: bool) -> Option<LoadedImage> {
    if is_svg(&data) {
        return decode_svg(&data, fonts.svg_fonts()).map(LoadedImage::Svg);
    }
    let kind = match data.get(..12)? {
        [0x89, b'P', b'N', b'G', ..] => 0,
        [0xff, 0xd8, 0xff, ..] => 1,
        [b'G', b'I', b'F', b'8', ..] => 2,
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P'] => 3,
        _ => return None,
    };
    let data = Data::from(data);
    match kind {
        0 => Image::from_png(data, smooth),
        1 => Image::from_jpeg(data, smooth),
        2 => Image::from_gif(data, smooth),
        _ => Image::from_webp(data, smooth),
    }
    .ok()
    .map(LoadedImage::Raster)
}

/// A decoded image: raster images are embedded as they are, SVG images are drawn as
/// vector graphics.
#[derive(Clone)]
pub enum LoadedImage {
    /// A PNG, JPEG, GIF or WebP image.
    Raster(Image),
    /// An SVG image.
    Svg(Arc<usvg::Tree>),
    /// A `linear-gradient()` from `content`: no natural size.
    Gradient(crate::style::properties::LinearGradient),
}

impl LoadedImage {
    /// The natural size of the image, in CSS pixels.
    pub fn size(&self) -> (f32, f32) {
        match self {
            LoadedImage::Raster(i) => {
                let (w, h) = i.size();
                (w as f32, h as f32)
            }
            LoadedImage::Svg(t) => (t.size().width(), t.size().height()),
            // The default object size.
            LoadedImage::Gradient(_) => (300.0, 150.0),
        }
    }
}

/// Whether `data` looks like an SVG document (optionally gzip-compressed).
fn is_svg(data: &[u8]) -> bool {
    if data.starts_with(&[0x1f, 0x8b]) {
        return true;
    }
    let head = &data[..data.len().min(1024)];
    let head = String::from_utf8_lossy(head);
    let head = head.trim_start_matches('\u{feff}').trim_start();
    head.starts_with('<') && head.contains("<svg")
}

/// Parses an SVG image; text in it is drawn with `fonts`.
fn decode_svg(data: &[u8], fonts: Arc<usvg::fontdb::Database>) -> Option<Arc<usvg::Tree>> {
    let options = usvg::Options {
        fontdb: fonts,
        ..usvg::Options::default()
    };
    crate::with_large_stack(|| usvg::Tree::from_data(data, &options).ok().map(Arc::new))
}

/// The characters without a glyph in a laid-out document, without repeats.
pub(crate) fn missing_glyphs(layout: &PagedLayout) -> Vec<char> {
    // Glyph id 0 is `.notdef`.
    let mut out = Vec::new();
    fn walk(f: &Fragment, out: &mut Vec<char>) {
        if let FragmentKind::Line { line, .. } = &f.kind {
            for item in &line.items {
                if let LineItem::Glyphs(run) = item {
                    for g in run.glyphs.iter().filter(|g| g.id == 0) {
                        for c in run.text.get(g.cluster.clone()).unwrap_or_default().chars() {
                            if !c.is_whitespace() && !c.is_control() && !out.contains(&c) {
                                out.push(c);
                            }
                        }
                    }
                }
            }
        }
        for c in &f.children {
            walk(c, out);
        }
    }
    for page in &layout.pages {
        for f in &page.fragments {
            walk(f, &mut out);
        }
    }
    for &c in &layout.unfonted {
        if !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

/// Decodes a `data:` URL (RFC 2397), base64 or percent-encoded.
pub fn decode_data_url(url: &str) -> Option<Vec<u8>> {
    let rest = url.trim().get(5..)?;
    let (header, payload) = rest.split_once(',')?;
    if header.to_ascii_lowercase().ends_with(";base64") {
        decode_base64(payload)
    } else {
        Some(percent_decode(payload))
    }
}

fn decode_base64(s: &str) -> Option<Vec<u8>> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    };
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0;
    for c in percent_decode(s) {
        if c == b'=' || c.is_ascii_whitespace() {
            continue;
        }
        acc = (acc << 6) | u32::from(value(c)?);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

pub(crate) fn percent_decode(s: &str) -> Vec<u8> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = s.get(i + 1..i + 3)
            && let Ok(b) = u8::from_str_radix(hex, 16)
        {
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

/// Whether a fragment repeats its box's edges (`box-decoration-break: clone`); an
/// empty continuation (overflow alone) has none.
/// The area of box fragment `f` its background color is painted in
/// (`background-clip`); `cb_width` resolves percentage padding.
fn background_clip_rect(s: &ComputedStyle, f: &Fragment, cb_width: f32) -> crate::layout::Rect {
    let r = f.rect;
    if s.background_clip == BackgroundOrigin::BorderBox {
        return r;
    }
    let b = border_widths(s);
    let mut inset = [b.top, b.right, b.bottom, b.left];
    if s.background_clip == BackgroundOrigin::ContentBox {
        let p = [
            s.padding_top.resolve(cb_width),
            s.padding_right.resolve(cb_width),
            s.padding_bottom.resolve(cb_width),
            s.padding_left.resolve(cb_width),
        ];
        for (i, v) in p.into_iter().enumerate() {
            inset[i] += v;
        }
    }
    // (Not at the edges a fragment is broken at, unless they are cloned.)
    let clone = cloned(s, f);
    if f.continues_before && !clone {
        inset[0] = 0.0;
    }
    if f.continues_after && !clone {
        inset[2] = 0.0;
    }
    crate::layout::Rect {
        x: r.x + inset[3],
        y: r.y + inset[0],
        width: (r.width - inset[1] - inset[3]).max(0.0),
        height: (r.height - inset[0] - inset[2]).max(0.0),
    }
}

fn cloned(s: &ComputedStyle, f: &Fragment) -> bool {
    s.box_decoration_break == BoxDecorationBreak::Clone && f.rect.height > 0.0
}

/// Paints the borders of a box with style `s` around border box `r`, with these widths
/// (top, right, bottom, left; zero where a fragment has no border).
/// An outline (CSS UI 4, section 4): `width` wide, `offset` outside the border box
/// `r`.
fn paint_outline(
    surface: &mut Surface,
    r: crate::layout::Rect,
    width: f32,
    style: BorderStyle,
    color: Rgba,
    offset: f32,
) {
    if width <= 0.0 || color.a <= 0.0 || matches!(style, BorderStyle::None | BorderStyle::Hidden) {
        return;
    }
    let d = offset + width;
    let (x0, y0) = (r.x - d, r.y - d);
    let (x1, y1) = (r.x + r.width + d, r.y + r.height + d);
    let h = width / 2.0;
    for (from, to) in [
        ((x0, y0 + h), (x1, y0 + h)),
        ((x1 - h, y0), (x1 - h, y1)),
        ((x0, y1 - h), (x1, y1 - h)),
        ((x0 + h, y0), (x0 + h, y1)),
    ] {
        stroke_line(surface, from, to, width, color, style);
    }
}

/// The outline of a box with style `s` around its border box `r`.
fn paint_box_outline(surface: &mut Surface, s: &ComputedStyle, r: crate::layout::Rect) {
    let color = s.outline_color.unwrap_or(s.color);
    paint_outline(
        surface,
        r,
        s.outline_width,
        s.outline_style,
        color,
        s.outline_offset,
    );
}

fn paint_border_sides(
    surface: &mut Surface,
    s: &ComputedStyle,
    r: crate::layout::Rect,
    w: [f32; 4],
) {
    let color = |c: Option<Rgba>| c.unwrap_or(s.color);
    let [top, right, bottom, left] = w;
    let sides = [
        (
            top,
            s.border_top_style,
            color(s.border_top_color),
            (r.x, r.y + top / 2.0),
            (r.x + r.width, r.y + top / 2.0),
        ),
        (
            right,
            s.border_right_style,
            color(s.border_right_color),
            (r.x + r.width - right / 2.0, r.y),
            (r.x + r.width - right / 2.0, r.y + r.height),
        ),
        (
            bottom,
            s.border_bottom_style,
            color(s.border_bottom_color),
            (r.x, r.y + r.height - bottom / 2.0),
            (r.x + r.width, r.y + r.height - bottom / 2.0),
        ),
        (
            left,
            s.border_left_style,
            color(s.border_left_color),
            (r.x + left / 2.0, r.y),
            (r.x + left / 2.0, r.y + r.height),
        ),
    ];
    for (width, style, color, from, to) in sides {
        if width <= 0.0 || color.a <= 0.0 {
            continue;
        }
        if style == BorderStyle::Double && width >= 3.0 {
            // Two lines of a third of the width each.
            let third = width / 3.0;
            let (dx, dy) = if from.1 == to.1 {
                (0.0, third)
            } else {
                (third, 0.0)
            };
            let line = |p: (f32, f32), k: f32| (p.0 + dx * k, p.1 + dy * k);
            stroke_line(
                surface,
                line(from, -1.0),
                line(to, -1.0),
                third,
                color,
                style,
            );
            stroke_line(surface, line(from, 1.0), line(to, 1.0), third, color, style);
        } else {
            stroke_line(surface, from, to, width, color, style);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_urls() {
        assert_eq!(decode_data_url("data:,a%20b").unwrap(), b"a b");
        assert_eq!(
            decode_data_url("data:text/plain;base64,SGVsbG8sIFdvcmxkIQ==").unwrap(),
            b"Hello, World!"
        );
        assert_eq!(decode_data_url("data:;base64,YQ").unwrap(), b"a");
        assert!(decode_data_url("data:;base64,*").is_none());
    }
}
