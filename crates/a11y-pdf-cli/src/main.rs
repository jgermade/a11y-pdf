//! `a11y-pdf` command-line interface.
//!
//! Exit codes of `check`: 0 when no rule fails, 1 when at least one rule fails, 2 when the
//! file cannot be read. Exit codes of `render`: 0 when a PDF/UA-1 file was written, 1 when the
//! document has accessibility errors (no file is written unless `--allow-inaccessible`),
//! 2 when it cannot be rendered or written.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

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

#[derive(Debug, Subcommand)]
enum Command {
    /// Check a PDF against PDF/UA-1.
    Check {
        /// PDF file to check.
        input: PathBuf,
        /// Report format.
        #[arg(short, long, value_enum, default_value_t = Format::Text)]
        format: Format,
    },
    /// List the rules of the checker.
    Rules,
    /// Render an HTML document to a tagged PDF/UA-1 file.
    ///
    /// Style sheets, fonts and images are loaded from paths relative to the HTML file;
    /// network URLs are not fetched. Accessibility errors of the document (no title, no
    /// language, images without alternative text, skipped heading levels) are reported,
    /// and no file is written unless `--allow-inaccessible` is given.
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
    },
}

fn check(input: &Path, format: Format) -> ExitCode {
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
    let report = a11y_pdf_check::check(&doc);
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

/// Loads a resource referenced by the document: a path relative to the document's
/// directory or a `file:` URL. Network URLs are not fetched.
fn load_local(base: &Path, url: &str) -> Option<Vec<u8>> {
    let url = url.split(['#', '?']).next().unwrap_or(url);
    let path = if let Some(rest) = url.strip_prefix("file://") {
        PathBuf::from(rest.trim_start_matches('/').replace("%20", " "))
    } else if url.contains("://") || url.starts_with("data:") || url.starts_with("//") {
        return None;
    } else {
        base.join(url.replace("%20", " "))
    };
    std::fs::read(path).ok()
}

/// A URL cut to 80 characters for messages (`data:` URLs can be long).
fn shorten(url: &str) -> String {
    match url.char_indices().nth(80) {
        Some((i, _)) => format!("{}...", &url[..i]),
        None => url.to_owned(),
    }
}

fn render(input: &Path, output: &Path, allow_inaccessible: bool) -> ExitCode {
    let html = match std::fs::read(input) {
        Ok(d) => String::from_utf8_lossy(&d).into_owned(),
        Err(e) => {
            eprintln!("a11y-pdf: cannot read {}: {e}", input.display());
            return ExitCode::from(2);
        }
    };
    let base = input.parent().map(Path::to_path_buf).unwrap_or_default();
    let load = |url: &str| load_local(&base, url);
    let options = RenderOptions {
        load: Some(&load),
        ..RenderOptions::default()
    };
    let out = match render_html(&html, &options) {
        Ok(out) => out,
        Err(e) => {
            eprintln!("a11y-pdf: cannot render {}: {e}", input.display());
            return ExitCode::from(2);
        }
    };
    for issue in &out.accessibility {
        let severity = match issue.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        eprintln!("  {severity} [{}] {}", issue.rule, issue.message);
    }
    if !out.pdf_ua && !allow_inaccessible {
        eprintln!(
            "a11y-pdf: {} cannot be PDF/UA-1 because of the errors above; nothing written \n             (use --allow-inaccessible to write it anyway)",
            input.display()
        );
        return ExitCode::from(1);
    }
    if let Err(e) = std::fs::write(output, &out.pdf) {
        eprintln!("a11y-pdf: cannot write {}: {e}", output.display());
        return ExitCode::from(2);
    }
    let conformance = if out.pdf_ua {
        "PDF/UA-1"
    } else {
        "tagged, not PDF/UA-1"
    };
    eprintln!(
        "a11y-pdf: wrote {} ({conformance}, {} pages, {} bytes)",
        output.display(),
        out.pages,
        out.pdf.len()
    );
    for url in &out.unloaded_stylesheets {
        eprintln!("  style sheet not loaded: {}", shorten(url));
    }
    for url in &out.unloaded_images {
        eprintln!("  image not loaded: {}", shorten(url));
    }
    for (url, reason) in &out.fonts.unloaded {
        eprintln!("  font not loaded: {} ({reason})", shorten(url));
    }
    if out.pdf_ua {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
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
        Command::Check { input, format } => check(&input, format),
        Command::Rules => {
            let mut text = String::new();
            for r in a11y_pdf_check::catalogue() {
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
        } => render(&input, &output, allow_inaccessible),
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
}
