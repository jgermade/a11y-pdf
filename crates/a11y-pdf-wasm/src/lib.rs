//! The WebAssembly module of the @a11y-pdf/render-wasm package (`packages/render-wasm`).
//!
//! Built for `wasm32-unknown-unknown` without bundled fonts: the host adds them
//! (`a11y_add_font`). Plain exports, no `wasm-bindgen`; options and reports are JSON.
//!
//! Imports (module `env`):
//! - `__rquickjs_host_now_us() -> f64`: microseconds since the Unix epoch (QuickJS
//!   needs it for `Date`; it also measures the scripts' time limit unless the options
//!   ask to count work instead);
//! - `a11y_load(url_ptr, url_len) -> i32`: the size of the resource at that URL, or a
//!   negative number when the host does not have it (the URL is then listed in the
//!   report's `missing`, so that the host can fetch it and render again);
//! - `a11y_load_into(dst_ptr)`: copies the resource last sized to `dst_ptr`.
//!
//! The module is empty on other targets; [`Options`] and [`report`] are shared with
//! the tests.

#[cfg(target_arch = "wasm32")]
mod wasm;

use a11y_pdf_render::archival::{Date, PdfA};
use a11y_pdf_render::attachments::Attachment;
use serde::Deserialize;

/// Render options, as JSON from the host.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Options {
    /// Run the document's scripts.
    pub scripts: bool,
    /// Extra author style sheets, after the document's own.
    pub stylesheets: Vec<String>,
    /// The scripts' time limit, in milliseconds (5000 when absent).
    pub time_limit_ms: Option<u64>,
    /// Count work instead of reading the host clock for the time limit, so that the
    /// same document stops at the same point everywhere.
    pub count_work: bool,
    /// The PDF/A level to write, as `2a`.
    #[serde(rename = "pdfA")]
    pub pdf_a: Option<String>,
    /// The creation date, as `2026-12-22` or `2026-12-22T10:30:00Z`. PDF/A needs one.
    pub date: Option<String>,
    /// Files to attach.
    pub attachments: Vec<AttachmentOptions>,
    /// Make the form controls fillable.
    pub fillable_forms: bool,
}

/// A file to attach: the host gives its bytes as those of a resource.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct AttachmentOptions {
    /// The file name.
    pub name: String,
    /// The URL the host has the file at.
    pub url: String,
    /// Its media type.
    pub mime_type: Option<String>,
    /// What it is, for people.
    pub description: Option<String>,
    /// `source`, `data`, `alternative`, `supplement` or `unspecified`.
    pub relationship: Option<String>,
}

impl Options {
    /// The PDF/A level and the date, or why they are not valid.
    pub fn archival(&self) -> Result<(Option<PdfA>, Option<Date>), String> {
        Ok((
            self.pdf_a.as_deref().map(str::parse).transpose()?,
            self.date.as_deref().map(str::parse).transpose()?,
        ))
    }

    /// The files to attach, or why they are not valid.
    pub fn attachments(
        &self,
        load: &dyn Fn(&str) -> Option<Vec<u8>>,
    ) -> Result<Vec<Attachment>, String> {
        self.attachments
            .iter()
            .map(|a| {
                Ok(Attachment {
                    name: a.name.clone(),
                    data: load(&a.url)
                        .ok_or_else(|| format!("the attachment `{}` has no data", a.name))?,
                    mime_type: a.mime_type.clone(),
                    description: a.description.clone(),
                    relationship: a
                        .relationship
                        .as_deref()
                        .map(str::parse)
                        .transpose()?
                        .unwrap_or_default(),
                })
            })
            .collect()
    }
}

/// The report of a render, as JSON for the host.
pub fn report(out: &a11y_pdf_render::pdf::RenderOutput, missing: &[String]) -> serde_json::Value {
    use a11y_pdf_render::tagging::Severity;
    serde_json::json!({
        "pages": out.pages,
        "pdfUa": out.pdf_ua,
        "pdfA": out.pdf_a.map(PdfA::level),
        "accessibility": out.accessibility.iter().map(|i| serde_json::json!({
            "rule": i.rule,
            "severity": match i.severity { Severity::Error => "error", Severity::Warning => "warning" },
            "message": i.message,
        })).collect::<Vec<_>>(),
        "archivalIssues": out.archival_issues,
        "scriptErrors": out.script_errors,
        "missingGlyphs": out.missing_glyphs.iter().collect::<String>(),
        "lostText": out.lost_text,
        "unloadedImages": out.unloaded_images,
        "unloadedStylesheets": out.unloaded_stylesheets,
        "fields": out.fields,
        "unfillable": out.unfillable,
        "unloadedAttachments": out.unloaded_attachments,
        "unloadedFonts": out.fonts.unloaded.iter().map(|(u, why)| serde_json::json!({"url": u, "reason": why})).collect::<Vec<_>>(),
        "missing": missing,
    })
}
