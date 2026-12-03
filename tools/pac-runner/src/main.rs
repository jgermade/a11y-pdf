//! `pac-runner`: checks PDF files with PAC (PDF Accessibility Checker, Windows only) through
//! its user interface and stores PAC's result tree as JSON, one file per PDF.
//!
//! These results are the reference for PAC parity (see `ROADMAP/2026-12-01/checker-scope.md`).
//! PAC has no command-line interface, so the runner opens each file in PAC's window and reads
//! the "Results in detail" tree. It uses window messages instead of real mouse input, so the
//! machine stays usable while it runs.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

mod compare;
mod result;
#[cfg(windows)]
mod win;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Check PDF files (or every PDF in the given directories) with PAC.
    Check {
        /// PDF files or directories (searched recursively).
        #[arg(required = true)]
        inputs: Vec<PathBuf>,
        /// Directory for the result files (`<name>.pac.json`).
        #[arg(long, short)]
        out: PathBuf,
        /// Path of PAC.exe (default: `%LOCALAPPDATA%\PAC\PAC.exe`).
        #[arg(long)]
        pac: Option<PathBuf>,
        /// Maximum seconds PAC may take for one file.
        #[arg(long, default_value_t = 600)]
        timeout: u64,
        /// Check files again even if their result file exists.
        #[arg(long)]
        force: bool,
        /// Expand only the rows above the checks of the bundled mapping: the findings below
        /// each check and the WCAG and Quality sections are not read. Enough for `compare`,
        /// and much faster on files with many findings.
        #[arg(long)]
        checks_only: bool,
    },
    /// Compare stored PAC results with the checker, file by file (any platform).
    Compare {
        /// Directory with `<name>.pac.json` files written by `check`.
        #[arg(long)]
        results: PathBuf,
        /// Directory with the PDF files (searched recursively by file name).
        #[arg(long)]
        corpus: PathBuf,
        /// PAC check → rule mapping (default: the bundled one for PAC 2026, English UI).
        #[arg(long)]
        mapping: Option<PathBuf>,
        /// Known deviations (default: the bundled ones for the veraPDF PDF/UA-1 corpus).
        #[arg(long)]
        deviations: Option<PathBuf>,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Cmd::Check {
            inputs,
            out,
            pac,
            timeout,
            force,
            checks_only,
        } => run_check(inputs, out, pac, timeout, force, checks_only),
        Cmd::Compare {
            results,
            corpus,
            mapping,
            deviations,
        } => run_compare(&results, &corpus, mapping.as_deref(), deviations.as_deref()),
    }
}

/// Reads `path`, or returns `default` when no path is given.
fn read_or(path: Option<&std::path::Path>, default: &str) -> Result<String, String> {
    match path {
        Some(p) => {
            std::fs::read_to_string(p).map_err(|e| format!("cannot read {}: {e}", p.display()))
        }
        None => Ok(default.to_owned()),
    }
}

fn run_compare(
    results: &std::path::Path,
    corpus: &std::path::Path,
    mapping: Option<&std::path::Path>,
    deviations: Option<&std::path::Path>,
) -> ExitCode {
    let outcome = read_or(mapping, compare::DEFAULT_MAPPING).and_then(|text| {
        let m = compare::parse_mapping(&text)?;
        let text = read_or(deviations, compare::DEFAULT_DEVIATIONS)?;
        let deviations = compare::parse_deviations(&text)?;
        compare::compare(results, corpus, &m, &deviations)
    });
    match outcome {
        Ok(cmp) => {
            print!("{}", cmp.to_text());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(2)
        }
    }
}

/// Collects PDF files from files and directories, sorted for a stable order.
#[cfg_attr(not(windows), allow(dead_code))] // used by the Windows driver
fn collect_pdfs(inputs: &[PathBuf]) -> std::io::Result<Vec<PathBuf>> {
    fn visit(path: &std::path::Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
        if path.is_dir() {
            for entry in std::fs::read_dir(path)? {
                visit(&entry?.path(), out)?;
            }
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
        {
            out.push(path.to_path_buf());
        }
        Ok(())
    }
    let mut files = Vec::new();
    for input in inputs {
        if input.is_file() {
            files.push(input.clone());
        } else {
            visit(input, &mut files)?;
        }
    }
    files.sort();
    Ok(files)
}

#[cfg(not(windows))]
fn run_check(
    _: Vec<PathBuf>,
    _: PathBuf,
    _: Option<PathBuf>,
    _: u64,
    _: bool,
    _: bool,
) -> ExitCode {
    eprintln!("pac-runner needs Windows: PAC is a Windows application");
    ExitCode::from(2)
}

#[cfg(windows)]
fn run_check(
    inputs: Vec<PathBuf>,
    out: PathBuf,
    pac: Option<PathBuf>,
    timeout: u64,
    force: bool,
    checks_only: bool,
) -> ExitCode {
    use std::time::{Duration, Instant};

    use result::{FORMAT_VERSION, PacResult, build_nodes};
    use win::pac::{Pac, file_version};

    let exe = pac.unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default())
            .join("PAC")
            .join("PAC.exe")
    });
    let fail = |msg: String| {
        eprintln!("error: {msg}");
        ExitCode::from(2)
    };
    let pac_version = match file_version(&exe) {
        Ok(v) => v,
        Err(e) => return fail(e),
    };
    let expand_only = if checks_only {
        match compare::parse_mapping(compare::DEFAULT_MAPPING) {
            Ok(m) => Some(compare::expansion_paths(&m)),
            Err(e) => return fail(format!("bundled mapping: {e}")),
        }
    } else {
        None
    };
    let files = match collect_pdfs(&inputs) {
        Ok(f) => f,
        Err(e) => return fail(format!("cannot list inputs: {e}")),
    };
    if let Err(e) = std::fs::create_dir_all(&out) {
        return fail(format!("cannot create {}: {e}", out.display()));
    }
    let pac = match Pac::attach_or_launch(&exe) {
        Ok(p) => p,
        Err(e) => return fail(e),
    };
    eprintln!("PAC {pac_version}, {} file(s)", files.len());

    let mut failures = 0;
    for (n, pdf) in files.iter().enumerate() {
        let stem = pdf
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let target = out.join(format!("{stem}.pac.json"));
        if target.exists() && !force {
            continue;
        }
        let absolute = std::path::absolute(pdf).unwrap_or_else(|_| pdf.clone());
        let started = Instant::now();
        let outcome = pac
            .check(
                &absolute,
                Duration::from_secs(timeout),
                expand_only.as_ref(),
            )
            .and_then(|(rows, messages)| Ok((build_nodes(&rows)?, messages)))
            .and_then(|(nodes, pac_messages)| {
                let result = PacResult {
                    format: FORMAT_VERSION,
                    file: pdf
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    pac_version: pac_version.clone(),
                    pac_messages,
                    nodes,
                };
                let json = serde_json::to_string_pretty(&result).map_err(|e| e.to_string())?;
                std::fs::write(&target, json + "\n")
                    .map_err(|e| format!("cannot write {}: {e}", target.display()))?;
                Ok((result.nodes.len(), result.pac_messages.len()))
            });
        match outcome {
            Ok((count, messages)) => eprintln!(
                "[{}/{}] {} ({count} nodes, {:.1} s{})",
                n + 1,
                files.len(),
                pdf.display(),
                started.elapsed().as_secs_f64(),
                if messages > 0 {
                    format!(", {messages} PAC message(s): results may be partial")
                } else {
                    String::new()
                }
            ),
            Err(e) => {
                failures += 1;
                eprintln!("[{}/{}] {}: {e}", n + 1, files.len(), pdf.display());
            }
        }
    }
    if failures > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
