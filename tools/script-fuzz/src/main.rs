//! Renders documents changed at random by a seeded script (`generator.js`), with
//! the renderer's `scripts` option, to find panics, stack overflows and slow cases
//! in the scripting and in the renderer that the changed documents reach.
//!
//! Each case runs on a thread with a small stack (2 MiB by default, as threads of
//! servers often have). A panic is reported and its page saved; a stack overflow
//! aborts the process, after the case's seed was printed.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use a11y_pdf_render::pdf::{RenderOptions, render_html};
use clap::Parser;

const GENERATOR: &str = include_str!("generator.js");

#[derive(Parser)]
#[command(about = "Renders documents changed at random by a seeded script")]
struct Cli {
    /// How many seeds to run.
    #[arg(long, default_value_t = 200)]
    seeds: u64,
    /// The first seed.
    #[arg(long, default_value_t = 1)]
    start: u64,
    /// Operations of the generator per document.
    #[arg(long, default_value_t = 200)]
    ops: u32,
    /// Stack of each case's thread, in KiB.
    #[arg(long, default_value_t = 2048)]
    stack_kib: usize,
    /// Cases slower than this, in seconds, are reported.
    #[arg(long, default_value_t = 10.0)]
    slow: f64,
    /// Parallel cases (default: the machine's parallelism).
    #[arg(long)]
    jobs: Option<usize>,
    /// Where the pages of failing and slow cases are written.
    #[arg(long, default_value = ".tmp/script-fuzz")]
    out: PathBuf,
    /// Only write the seeds' pages to `--out`, without rendering them (to reproduce a
    /// case that aborted the process, with `a11y-pdf render --scripts`).
    #[arg(long)]
    write: bool,
}

/// The page of a case: a small document and the generator with its seed.
fn page(seed: u64, ops: u32) -> String {
    format!(
        "<!DOCTYPE html><html lang=\"en\"><head><title>Fuzz {seed}</title></head><body>\
         <h1 id=\"a\">Heading</h1><p class=\"a\">Some <em>text</em> with a <a href=\"#a\">link</a>.</p>\
         <ul><li>one</li><li>two</li></ul><table><tr><td>1</td><td>2</td></tr></table>\
         <script>const SEED = {seed}; const OPS = {ops};</script><script>{GENERATOR}</script>\
         </body></html>"
    )
}

/// What went wrong in a case.
enum Outcome {
    Ok(Duration),
    Failed(String),
}

fn run_case(seed: u64, ops: u32, stack: usize) -> Outcome {
    let html = page(seed, ops);
    let start = Instant::now();
    let handle = std::thread::Builder::new()
        .stack_size(stack)
        .spawn(move || {
            let options = RenderOptions {
                scripts: true,
                ..RenderOptions::default()
            };
            render_html(&html, &options).map(|_| ())
        })
        .expect("thread starts");
    match handle.join() {
        Ok(Ok(())) => Outcome::Ok(start.elapsed()),
        Ok(Err(e)) => Outcome::Failed(format!("render error: {e}")),
        Err(panic) => Outcome::Failed(format!(
            "panic: {}",
            panic
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_default()
        )),
    }
}

fn main() -> std::process::ExitCode {
    let cli = Cli::parse();
    if cli.write {
        if let Err(e) = std::fs::create_dir_all(&cli.out) {
            eprintln!("{}: {e}", cli.out.display());
            return std::process::ExitCode::FAILURE;
        }
        for seed in cli.start..cli.start + cli.seeds {
            let path = cli.out.join(format!("seed-{seed}.html"));
            if let Err(e) = std::fs::write(&path, page(seed, cli.ops)) {
                eprintln!("{}: {e}", path.display());
                return std::process::ExitCode::FAILURE;
            }
            println!("{}", path.display());
        }
        return std::process::ExitCode::SUCCESS;
    }
    let jobs = cli
        .jobs
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()));
    let next = AtomicU64::new(cli.start);
    let end = cli.start + cli.seeds;
    let failures = AtomicU64::new(0);
    std::thread::scope(|scope| {
        for _ in 0..jobs {
            scope.spawn(|| {
                loop {
                    let seed = next.fetch_add(1, Ordering::Relaxed);
                    if seed >= end {
                        break;
                    }
                    eprintln!("seed {seed}");
                    let outcome = run_case(seed, cli.ops, cli.stack_kib * 1024);
                    let problem = match outcome {
                        Outcome::Ok(t) if t.as_secs_f64() > cli.slow => {
                            Some(format!("slow: {:.1} s", t.as_secs_f64()))
                        }
                        Outcome::Ok(_) => None,
                        Outcome::Failed(why) => Some(why),
                    };
                    if let Some(problem) = problem {
                        failures.fetch_add(1, Ordering::Relaxed);
                        let _ = std::fs::create_dir_all(&cli.out);
                        let path = cli.out.join(format!("seed-{seed}.html"));
                        let _ = std::fs::write(&path, page(seed, cli.ops));
                        println!("FAIL seed {seed}: {problem} ({})", path.display());
                    }
                }
            });
        }
    });
    let failed = failures.load(Ordering::Relaxed);
    println!("{} seeds, {failed} failed", cli.seeds);
    if failed == 0 {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A few seeds, on a small stack: the renderer survives what the generator does.
    #[test]
    fn a_few_seeds_render() {
        for seed in 1..=6 {
            match run_case(seed, 120, 2 << 20) {
                Outcome::Ok(t) => assert!(t < Duration::from_secs(60), "seed {seed} took {t:?}"),
                Outcome::Failed(why) => panic!("seed {seed}: {why}"),
            }
        }
    }
}
