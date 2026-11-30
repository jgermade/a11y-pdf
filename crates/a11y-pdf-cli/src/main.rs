//! `a11y-pdf` command-line interface.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// Render accessible PDFs from HTML and check PDFs for accessibility (PDF/UA).
#[derive(Debug, Parser)]
#[command(name = "a11y-pdf", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Check a PDF against PDF/UA-1.
    Check {
        /// PDF file to check.
        input: PathBuf,
    },
    /// Render an HTML document to a PDF/UA-1 file.
    Render {
        /// HTML file to render.
        input: PathBuf,
        /// Output PDF file.
        #[arg(short, long)]
        output: PathBuf,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let name = match cli.command {
        Command::Check { .. } => "check",
        Command::Render { .. } => "render",
    };
    eprintln!("a11y-pdf {name}: not implemented yet (see ROADMAP/2026-11-30/overview.md)");
    ExitCode::from(2)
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
