//! `a11y-pdf` command-line interface.
//!
//! Exit codes of `check`: 0 when no rule fails, 1 when at least one rule fails, 2 when the
//! file cannot be read.

use std::path::PathBuf;
use std::process::ExitCode;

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
    /// Render an HTML document to a PDF/UA-1 file.
    Render {
        /// HTML file to render.
        input: PathBuf,
        /// Output PDF file.
        #[arg(short, long)]
        output: PathBuf,
    },
}

fn check(input: &PathBuf, format: Format) -> ExitCode {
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
        Format::Text => print!("{}", report.to_text()),
        Format::Json => println!("{}", report.to_json()),
    }
    if report.passed() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Check { input, format } => check(&input, format),
        Command::Rules => {
            for r in a11y_pdf_check::catalogue() {
                println!("{:<16} {:<22} {}", r.id, r.matterhorn.join(","), r.summary);
            }
            ExitCode::SUCCESS
        }
        Command::Render { .. } => {
            eprintln!(
                "a11y-pdf render: not implemented yet (milestone M3, see ROADMAP/2026-11-30/overview.md)"
            );
            ExitCode::from(2)
        }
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
