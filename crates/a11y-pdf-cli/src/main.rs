//! `a11y-pdf` command-line interface.
//!
//! Exit codes of `check`: 0 when no rule fails, 1 when at least one rule fails, 2 when the
//! file cannot be read. Exit codes of `render`: 0 when a PDF/UA-1 file was written, 1 when the
//! document has accessibility errors (no file is written unless `--allow-inaccessible`) or
//! cannot be the PDF/A asked for with `--pdf-a` (no file is written), 2 when it cannot be rendered or written.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use a11y_pdf_render::archival::{Date, PdfA};
use a11y_pdf_render::attachments::Attachment;
use a11y_pdf_render::pdf::{RenderOptions, render_html};
use a11y_pdf_render::tagging::Severity;
use clap::{Parser, Subcommand, ValueEnum};

/// Render accessible PDFs from HTML and check PDFs for accessibility (PDF/UA).
#[derive(Debug, Parser)]
#[command(name = "a11y-pdf", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

/// Report format.
#[derive(Debug, Clone, Copy, ValueEnum)]
enum Format {
    /// Human-readable text.
    Text,
    /// JSON with every rule result.
    Json,
}

/// Standard to check against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum StandardArg {
    /// PDF/UA-2 when the file says it conforms to it, PDF/UA-1 otherwise.
    Auto,
    /// PDF/UA-1 (ISO 14289-1).
    Ua1,
    /// PDF/UA-2 (ISO 14289-2).
    Ua2,
}

impl StandardArg {
    fn resolve(self, doc: &a11y_pdf_model::Document) -> a11y_pdf_check::Standard {
        match self {
            StandardArg::Auto => a11y_pdf_check::declared_standard(doc),
            StandardArg::Ua1 => a11y_pdf_check::Standard::Ua1,
            StandardArg::Ua2 => a11y_pdf_check::Standard::Ua2,
        }
    }
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Check a PDF against PDF/UA-1 or PDF/UA-2.
    Check {
        /// PDF file to check.
        input: PathBuf,
        /// Standard to check against.
        #[arg(short, long, value_enum, default_value_t = StandardArg::Auto)]
        standard: StandardArg,
        /// Report format.
        #[arg(short, long, value_enum, default_value_t = Format::Text)]
        format: Format,
    },
    /// List the rules of the checker.
    Rules {
        /// Standard whose rules are listed (`auto` lists those of PDF/UA-1).
        #[arg(short, long, value_enum, default_value_t = StandardArg::Auto)]
        standard: StandardArg,
    },
    /// Render an HTML document to a tagged PDF/UA-1 file.
    ///
    /// Style sheets, fonts and images are loaded from paths relative to the HTML file
    /// (or to `--base`) and from `file:` URLs; network URLs are not fetched. With
    /// `--root`, only files inside that directory load. Accessibility errors of the
    /// document (no title, no language, images without alternative text, skipped heading
    /// levels) are reported, and no file is written unless `--allow-inaccessible` is
    /// given. With `--pdf-a`, the file is PDF/A too, or it is not written. Exit codes: 0
    /// when a PDF/UA-1 file was written, 1 when the document has accessibility errors or
    /// cannot be PDF/A, 2 when it cannot be rendered or written.
    Render {
        /// HTML file to render.
        input: PathBuf,
        /// Output PDF file.
        #[arg(short, long)]
        output: PathBuf,
        /// Write a tagged PDF that is not PDF/UA-1 when the document has accessibility
        /// errors.
        #[arg(long)]
        allow_inaccessible: bool,
        /// Directory that relative URLs resolve against (default: the HTML file's).
        #[arg(long)]
        base: Option<PathBuf>,
        /// Load only files inside this directory (for documents you do not trust).
        #[arg(long)]
        root: Option<PathBuf>,
        /// Run the document's scripts before rendering (QuickJS, a minimal DOM, no
        /// network; external scripts load like the other resources). Off by default.
        #[arg(long)]
        scripts: bool,
        /// Write PDF/A (archiving) as well as PDF/UA-1: 2a, 2b, 2u, 3a, 3b or 3u.
        #[arg(long, value_name = "LEVEL")]
        pdf_a: Option<PdfA>,
        /// Creation date of the document: `2026-12-22` or `2026-12-22T10:30:00Z`. With
        /// `--pdf-a`, the default is `SOURCE_DATE_EPOCH`, or else now; without it, the
        /// document has no date.
        #[arg(long)]
        date: Option<Date>,
        /// Attach a file, with an optional description after `=`: `data.csv=Sales data`.
        /// Can be repeated. Documents attach files with `<link rel="attachment" href="..."
        /// title="...">` too. Of the PDF/A levels, only 3a, 3b and 3u allow them.
        #[arg(long, value_name = "FILE[=DESCRIPTION]")]
        attach: Vec<String>,
        /// Make text fields, menus, lists, check boxes and radio buttons fillable. Without
        /// it, they are drawn with their values.
        #[arg(long)]
        fillable_forms: bool,
        /// Report format, on standard output.
        #[arg(short, long, value_enum, default_value_t = Format::Text)]
        format: Format,
    },
}

fn check(input: &Path, standard: StandardArg, format: Format) -> ExitCode {
    let data = match std::fs::read(input) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("a11y-pdf: cannot read {}: {e}", input.display());
            return ExitCode::from(2);
        }
    };
    let doc = match a11y_pdf_model::Document::load(data) {
        Ok(doc) => doc,
        Err(e) => {
            eprintln!("a11y-pdf: {}: {e}", input.display());
            for d in &e.syntax.diagnostics {
                eprintln!("  [{}] {}", d.code.id(), d.message);
            }
            return ExitCode::from(2);
        }
    };
    let report = a11y_pdf_check::check_against(&doc, standard.resolve(&doc));
    match format {
        Format::Text => emit(&report.to_text()),
        Format::Json => emit(&format!("{}\n", report.to_json())),
    }
    if report.passed() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

/// Loads a resource referenced by the document: a path relative to `base` or a `file:`
/// URL. Network URLs are not fetched. With `root` (canonical), only files inside it load.
fn load_local(base: &Path, root: Option<&Path>, url: &str) -> Option<Vec<u8>> {
    let url = url.split(['#', '?']).next().unwrap_or(url);
    let path = if let Some(rest) = url.strip_prefix("file://") {
        file_url_path(rest)
    } else if url.contains("://") || url.starts_with("data:") || url.starts_with("//") {
        return None;
    } else {
        base.join(percent_decode(url))
    };
    if let Some(root) = root {
        let real = path.canonicalize().ok()?;
        if !real.starts_with(root) || !real.is_file() {
            return None;
        }
    }
    std::fs::read(path).ok()
}

/// The path of a `file:` URL, after `file://`: `/home/x` (an empty host), or `/C:/x` on
/// Windows.
fn file_url_path(rest: &str) -> PathBuf {
    // A host (`file://localhost/x`) is ignored.
    let rest = rest.find('/').map_or(rest, |i| &rest[i..]);
    let decoded = percent_decode(rest);
    let bytes = decoded.as_bytes();
    if bytes.len() > 2 && bytes[2] == b':' && bytes[1].is_ascii_alphabetic() {
        PathBuf::from(&decoded[1..])
    } else {
        PathBuf::from(decoded)
    }
}

/// Decodes `%XX` escapes (UTF-8); invalid escapes are kept as they are.
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Some(v) = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A URL cut to 80 characters for messages (`data:` URLs can be long).
fn shorten(url: &str) -> String {
    match url.char_indices().nth(80) {
        Some((i, _)) => format!("{}...", &url[..i]),
        None => url.to_owned(),
    }
}

struct RenderArgs<'a> {
    input: &'a Path,
    output: &'a Path,
    allow_inaccessible: bool,
    base: Option<&'a Path>,
    root: Option<&'a Path>,
    scripts: bool,
    pdf_a: Option<PdfA>,
    date: Option<Date>,
    attach: &'a [String],
    fillable_forms: bool,
    format: Format,
}

/// Reads the file of an `--attach` argument. A file with `=` in its name is found too.
fn read_attachment(arg: &str) -> Result<Attachment, String> {
    let (path, description) = match arg.split_once('=') {
        Some((path, description)) if !Path::new(arg).is_file() => (path, Some(description)),
        _ => (arg, None),
    };
    let data = std::fs::read(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    Ok(Attachment {
        name: Path::new(path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        data,
        description: description.map(str::to_owned),
        ..Attachment::default()
    })
}

/// The date of a PDF/A document without `--date`: `SOURCE_DATE_EPOCH` (seconds since the
/// Unix epoch, for reproducible builds) when set, or else now.
fn default_date(source_date_epoch: Option<&str>) -> Result<Date, String> {
    let seconds = match source_date_epoch {
        Some(s) => s.trim().parse().ok(),
        None => std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|d| i64::try_from(d.as_secs()).ok()),
    };
    seconds.and_then(Date::from_unix).ok_or_else(|| {
        source_date_epoch.map_or_else(
            || "the clock has no valid date (use --date)".to_owned(),
            |s| format!("invalid SOURCE_DATE_EPOCH `{s}`"),
        )
    })
}

fn render(args: &RenderArgs) -> ExitCode {
    let input = args.input;
    let html = match std::fs::read(input) {
        Ok(d) => String::from_utf8_lossy(&d).into_owned(),
        Err(e) => {
            eprintln!("a11y-pdf: cannot read {}: {e}", input.display());
            return ExitCode::from(2);
        }
    };
    let base = args
        .base
        .map(Path::to_path_buf)
        .or_else(|| input.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    let root = match args.root.map(Path::canonicalize).transpose() {
        Ok(root) => root,
        Err(e) => {
            eprintln!("a11y-pdf: --root: {e}");
            return ExitCode::from(2);
        }
    };
    let date = if args.date.is_none() && args.pdf_a.is_some() {
        match default_date(std::env::var("SOURCE_DATE_EPOCH").ok().as_deref()) {
            Ok(date) => Some(date),
            Err(e) => {
                eprintln!("a11y-pdf: {e}");
                return ExitCode::from(2);
            }
        }
    } else {
        args.date
    };
    let attachments = match args.attach.iter().map(|a| read_attachment(a)).collect() {
        Ok(attachments) => attachments,
        Err(e) => {
            eprintln!("a11y-pdf: --attach: {e}");
            return ExitCode::from(2);
        }
    };
    let load = |url: &str| load_local(&base, root.as_deref(), url);
    let options = RenderOptions {
        load: Some(&load),
        scripts: args.scripts,
        pdf_a: args.pdf_a,
        date,
        attachments,
        fillable_forms: args.fillable_forms,
        ..RenderOptions::default()
    };
    let out = match render_html(&html, &options) {
        Ok(out) => out,
        Err(e) => {
            eprintln!("a11y-pdf: cannot render {}: {e}", input.display());
            return ExitCode::from(2);
        }
    };
    let accessible = out.pdf_ua || args.allow_inaccessible;
    let archival = out.pdf_a == args.pdf_a;
    let write = accessible && archival;
    if write && let Err(e) = std::fs::write(args.output, &out.pdf) {
        eprintln!("a11y-pdf: cannot write {}: {e}", args.output.display());
        return ExitCode::from(2);
    }
    match args.format {
        Format::Json => emit(&format!("{}\n", render_report(&out, write))),
        Format::Text => {
            for issue in &out.accessibility {
                eprintln!(
                    "  {} [{}] {}",
                    severity(issue.severity),
                    issue.rule,
                    issue.message
                );
            }
            for issue in &out.archival_issues {
                eprintln!("  error [PDF/A] {issue}");
            }
            if write {
                let mut conformance = if out.pdf_ua {
                    "PDF/UA-1".to_owned()
                } else {
                    "tagged, not PDF/UA-1".to_owned()
                };
                if let Some(a) = out.pdf_a {
                    conformance += &format!(", {a}");
                }
                eprintln!(
                    "a11y-pdf: wrote {} ({conformance}, {} pages, {} bytes)",
                    args.output.display(),
                    out.pages,
                    out.pdf.len()
                );
            } else if let (false, Some(a)) = (archival, args.pdf_a) {
                eprintln!(
                    "a11y-pdf: {} cannot be {a} because of the errors above; nothing written",
                    input.display()
                );
            } else {
                eprintln!(
                    "a11y-pdf: {} cannot be PDF/UA-1 because of the errors above; nothing \
                     written (use --allow-inaccessible to write it anyway)",
                    input.display()
                );
            }
            for url in &out.unloaded_stylesheets {
                eprintln!("  style sheet not loaded: {}", shorten(url));
            }
            for url in &out.unloaded_images {
                eprintln!("  image not loaded: {}", shorten(url));
            }
            for reason in &out.unfillable {
                eprintln!("  not fillable: {reason}");
            }
            for url in &out.unloaded_attachments {
                eprintln!("  attachment not loaded: {}", shorten(url));
            }
            for (url, reason) in &out.fonts.unloaded {
                eprintln!("  font not loaded: {} ({reason})", shorten(url));
            }
            for error in &out.script_errors {
                eprintln!("  script error: {error}");
            }
        }
    }
    if out.pdf_ua && archival {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn severity(s: Severity) -> &'static str {
    match s {
        Severity::Error => "error",
        Severity::Warning => "warning",
    }
}

/// The JSON report of `render --format json`.
fn render_report(out: &a11y_pdf_render::pdf::RenderOutput, written: bool) -> String {
    let issues: Vec<serde_json::Value> = out
        .accessibility
        .iter()
        .map(|i| {
            serde_json::json!({
                "rule": i.rule,
                "severity": severity(i.severity),
                "message": i.message,
            })
        })
        .collect();
    let fonts: Vec<serde_json::Value> = out
        .fonts
        .unloaded
        .iter()
        .map(|(url, reason)| serde_json::json!({ "url": url, "reason": reason }))
        .collect();
    let report = serde_json::json!({
        "written": written,
        "pdf_ua": out.pdf_ua,
        "pdf_a": out.pdf_a.map(PdfA::level),
        "pages": out.pages,
        "bytes": out.pdf.len(),
        "issues": issues,
        "archival_issues": out.archival_issues,
        "missing_glyphs": out.missing_glyphs.iter().collect::<String>(),
        "lost_text": out.lost_text,
        "unloaded_stylesheets": out.unloaded_stylesheets,
        "unloaded_images": out.unloaded_images,
        "fields": out.fields,
        "unfillable": out.unfillable,
        "unloaded_attachments": out.unloaded_attachments,
        "unloaded_fonts": fonts,
        "script_errors": out.script_errors,
    });
    serde_json::to_string_pretty(&report).expect("report serializes")
}

/// Writes to standard output. A reader that goes away early (`a11y-pdf rules | head`) is not
/// an error: the rest of the output is dropped instead of panicking like `print!` does.
fn emit(text: &str) {
    let mut out = io::stdout().lock();
    if let Err(e) = out.write_all(text.as_bytes()).and_then(|()| out.flush())
        && e.kind() != io::ErrorKind::BrokenPipe
    {
        eprintln!("a11y-pdf: cannot write to standard output: {e}");
    }
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Check {
            input,
            standard,
            format,
        } => check(&input, standard, format),
        Command::Rules { standard } => {
            let standard = match standard {
                StandardArg::Ua2 => a11y_pdf_check::Standard::Ua2,
                StandardArg::Auto | StandardArg::Ua1 => a11y_pdf_check::Standard::Ua1,
            };
            let mut text = String::new();
            for r in a11y_pdf_check::catalogue_of(standard) {
                let matterhorn = r.matterhorn.join(",");
                text += &format!("{:<16} {matterhorn:<22} {}\n", r.id, r.summary);
            }
            emit(&text);
            ExitCode::SUCCESS
        }
        Command::Render {
            input,
            output,
            allow_inaccessible,
            base,
            root,
            scripts,
            pdf_a,
            date,
            attach,
            fillable_forms,
            format,
        } => render(&RenderArgs {
            input: &input,
            output: &output,
            allow_inaccessible,
            base: base.as_deref(),
            root: root.as_deref(),
            scripts,
            pdf_a,
            date,
            attach: &attach,
            fillable_forms,
            format,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn dates_of_archived_documents() {
        assert_eq!(
            default_date(Some("1798761599")),
            Ok("2026-12-31T23:59:59Z".parse().unwrap())
        );
        assert!(default_date(None).is_ok());
        assert!(default_date(Some("yesterday")).is_err());
    }

    #[test]
    fn file_urls_and_escapes() {
        assert_eq!(
            file_url_path("/tmp/a%20b.css"),
            PathBuf::from("/tmp/a b.css")
        );
        assert_eq!(file_url_path("localhost/tmp/x"), PathBuf::from("/tmp/x"));
        assert_eq!(
            file_url_path("/C:/fonts/x.ttf"),
            PathBuf::from("C:/fonts/x.ttf")
        );
        assert_eq!(percent_decode("%C3%A9t%C3%A9 100%"), "été 100%");
    }

    #[test]
    fn root_keeps_loads_inside() {
        let dir = std::env::temp_dir().join(format!("a11y-pdf-root-{}", std::process::id()));
        let inside = dir.join("static");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::write(inside.join("a.css"), "p{}").unwrap();
        std::fs::write(dir.join("secret.txt"), "no").unwrap();
        let root = inside.canonicalize().unwrap();
        let load = |url: &str| load_local(&inside, Some(&root), url);
        assert_eq!(load("a.css").as_deref(), Some(&b"p{}"[..]));
        let url = format!("file://{}", inside.join("a.css").display());
        assert!(load(&url).is_some());
        assert!(load("../secret.txt").is_none());
        let url = format!("file://{}", dir.join("secret.txt").display());
        assert!(load(&url).is_none());
        assert!(load("/etc/hostname").is_none());
        // Without a root, any local file loads.
        assert!(load_local(&inside, None, "../secret.txt").is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
