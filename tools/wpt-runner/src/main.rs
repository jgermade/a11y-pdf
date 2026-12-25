//! Runs the reftests of the Web Platform Tests (WPT) through the renderer.
//!
//! Each reftest (a test with `<link rel="match">` or `<link rel="mismatch">`) and its
//! reference are rendered to PDF, the pages rasterized with hayro at one pixel per CSS
//! pixel, and compared pixel by pixel within the test's `<meta name="fuzzy">` allowance.
//! Print reftests (`-print` in the name) get the WPT print page (5in × 3in, 0.5in
//! margins); the others a page the size of the WPT viewport (800px × 600px, no margins).
//!
//! The results are compared with the expected ones (`expectations.json`): a test that
//! passed before and does not now is a regression, and makes the run fail. `--update`
//! records the results of the run as the new expectations.

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use a11y_pdf_render::pdf::{RenderOptions, render_html};
use a11y_pdf_render::text::FontDb;
use clap::Parser;
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::Pixmap;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use serde::{Deserialize, Serialize};

/// Command-line arguments.
#[derive(Parser)]
#[command(about = "Runs WPT reftests through the a11y-pdf renderer")]
struct Args {
    /// A WPT checkout (`tools/wpt-runner/fetch-wpt.sh` makes one).
    #[arg(long, default_value = ".tmp/wpt")]
    wpt: PathBuf,
    /// Directories of the checkout to run, relative to it.
    #[arg(
        long = "suite",
        default_values = ["css/css-page", "css/css-break", "css/css-content", "css/css-multicol", "css/css-shadow", "shadow-dom"]
    )]
    suites: Vec<String>,
    /// Only the tests whose path contains this.
    #[arg(long)]
    filter: Option<String>,
    /// The expected results.
    #[arg(long, default_value = "tools/wpt-runner/expectations.json")]
    expectations: PathBuf,
    /// Records the results of this run as the expected ones.
    #[arg(long)]
    update: bool,
    /// Writes every result, with the reason of failures, as JSON.
    #[arg(long)]
    results: Option<PathBuf>,
    /// Writes a Markdown summary.
    #[arg(long)]
    summary: Option<PathBuf>,
    /// Writes the pages of failing tests and their references as PNG files here.
    #[arg(long)]
    artifacts: Option<PathBuf>,
    /// Seconds a test may take.
    #[arg(long, default_value_t = 30)]
    timeout: u64,
    /// Tests run at the same time (default: the number of CPUs).
    #[arg(long)]
    jobs: Option<usize>,
    /// Does not run the tests' scripts.
    #[arg(long)]
    no_scripts: bool,
}

/// Whether the tests' scripts run (`--no-scripts` turns them off).
static SCRIPTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// A reftest.
#[derive(Debug, Clone)]
struct Test {
    /// Path from the checkout root, with `/`.
    path: String,
    /// The reference, from the checkout root, and whether it must match.
    reference: String,
    matches: bool,
    fuzzy: Fuzzy,
    print: bool,
}

/// The allowed difference: the largest difference of a channel, and the number of
/// pixels that may differ.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Fuzzy {
    max_difference: u8,
    total_pixels: usize,
}

/// The outcome of a test.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
enum Status {
    Pass,
    Fail,
    Error,
    Timeout,
}

impl Status {
    const ALL: [Status; 4] = [Status::Pass, Status::Fail, Status::Error, Status::Timeout];

    fn name(self) -> &'static str {
        match self {
            Status::Pass => "PASS",
            Status::Fail => "FAIL",
            Status::Error => "ERROR",
            Status::Timeout => "TIMEOUT",
        }
    }
}

/// The result of a test, with what went wrong.
#[derive(Debug, Clone, Serialize)]
struct Outcome {
    status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

/// The expectations file.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Expectations {
    /// The WPT commit the results are for.
    wpt: String,
    results: BTreeMap<String, Status>,
}

fn main() -> ExitCode {
    let args = Args::parse();
    SCRIPTS.store(!args.no_scripts, std::sync::atomic::Ordering::Relaxed);
    let Ok(root) = args.wpt.canonicalize() else {
        eprintln!(
            "wpt-runner: no WPT checkout at {} (run tools/wpt-runner/fetch-wpt.sh)",
            args.wpt.display()
        );
        return ExitCode::from(2);
    };
    let commit = std::fs::read_to_string(root.join(".git/HEAD"))
        .map(|s| s.trim().to_owned())
        .unwrap_or_default();
    let tests = discover(&root, &args.suites, args.filter.as_deref());
    eprintln!("wpt-runner: {} reftests", tests.len());

    // Panics are results of the test that caused them, not messages.
    std::panic::set_hook(Box::new(|_| {}));
    let results = run_all(&root, tests, &args);

    let expected: Option<Expectations> = std::fs::read(&args.expectations)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    let report = Report::new(&results, expected.as_ref().map(|e| &e.results));
    print!("{}", report.text());
    if let Some(path) = &args.summary {
        write(path, report.markdown(&commit).as_bytes());
    }
    if let Some(path) = &args.results {
        let json = serde_json::to_vec_pretty(&results).expect("results serialize");
        write(path, &json);
    }
    if args.update {
        let mut expectations = expected.unwrap_or_default();
        expectations.wpt = commit;
        // A filtered run updates only the tests it ran.
        if args.filter.is_none() {
            expectations
                .results
                .retain(|path, _| !args.suites.iter().any(|s| in_suite(path, s)));
        }
        for (path, outcome) in &results {
            expectations.results.insert(path.clone(), outcome.status);
        }
        let mut json = serde_json::to_vec_pretty(&expectations).expect("expectations serialize");
        json.push(b'\n');
        write(&args.expectations, &json);
        eprintln!("wpt-runner: wrote {}", args.expectations.display());
        return ExitCode::SUCCESS;
    }
    if expected.is_some_and(|e| !commit.is_empty() && e.wpt != commit) {
        eprintln!("wpt-runner: the expectations are for another WPT commit");
    }
    if report.regressions.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn write(path: &Path, bytes: &[u8]) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = std::fs::write(path, bytes) {
        eprintln!("wpt-runner: {}: {e}", path.display());
    }
}

fn in_suite(path: &str, suite: &str) -> bool {
    path.strip_prefix(suite.trim_end_matches('/'))
        .is_some_and(|rest| rest.starts_with('/'))
}

// ----- Discovery -----

/// The reftests under the suites, in path order.
fn discover(root: &Path, suites: &[String], filter: Option<&str>) -> Vec<Test> {
    let mut files = Vec::new();
    for suite in suites {
        walk(&root.join(suite), &mut files);
    }
    files.sort();
    files
        .iter()
        .filter_map(|f| {
            let rel = relative(root, f)?;
            if filter.is_some_and(|s| !rel.contains(s)) {
                return None;
            }
            let html = std::fs::read(f).ok()?;
            reftest(&rel, &String::from_utf8_lossy(&html))
        })
        .collect()
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            // Support files and references are not tests; crash tests have no reference.
            if !matches!(
                name.as_str(),
                "support" | "reference" | "references" | "resources" | "crashtests"
            ) {
                walk(&path, out);
            }
        } else if is_test_file(&name) {
            out.push(path);
        }
    }
}

fn is_test_file(name: &str) -> bool {
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    matches!(ext, "html" | "htm" | "xht" | "xhtml")
        && !stem.ends_with("-ref")
        && !stem.ends_with("-notref")
        && !stem.contains("-ref-")
        && !stem.ends_with("-manual")
}

fn relative(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    Some(parts.join("/"))
}

/// The test in `html`, at `path`, if it is a reftest.
fn reftest(path: &str, html: &str) -> Option<Test> {
    let mut reference = None;
    let mut fuzzy = Fuzzy::default();
    for tag in tags(html, "link") {
        let rel = attr(tag, "rel").unwrap_or_default().to_ascii_lowercase();
        let matches = match rel.trim() {
            "match" => true,
            "mismatch" => false,
            _ => continue,
        };
        if reference.is_none()
            && let Some(href) = attr(tag, "href")
        {
            reference = Some((resolve(path, &href)?, matches));
        }
    }
    for tag in tags(html, "meta") {
        if attr(tag, "name").is_some_and(|n| n.eq_ignore_ascii_case("fuzzy"))
            && let Some(f) = attr(tag, "content").and_then(|c| parse_fuzzy(&c))
        {
            fuzzy.max_difference = fuzzy.max_difference.max(f.max_difference);
            fuzzy.total_pixels = fuzzy.total_pixels.max(f.total_pixels);
        }
    }
    let (reference, matches) = reference?;
    Some(Test {
        path: path.to_owned(),
        reference,
        matches,
        fuzzy,
        print: path.contains("-print") || path.contains("/print/"),
    })
}

/// The tags named `name` in `html`: the text from `<name` to `>`.
fn tags<'a>(html: &'a str, name: &str) -> Vec<&'a str> {
    let lower = html.to_ascii_lowercase();
    let open = format!("<{name}");
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = lower[from..].find(&open) {
        let start = from + i;
        let after = start + open.len();
        let boundary = lower[after..]
            .chars()
            .next()
            .is_some_and(|c| c.is_whitespace() || c == '/' || c == '>');
        let Some(end) = lower[after..].find('>') else {
            break;
        };
        if boundary {
            out.push(&html[start..after + end]);
        }
        from = after + end;
    }
    out
}

/// The value of attribute `name` of a tag.
fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find(name) {
        let start = from + i;
        from = start + name.len();
        let before = lower[..start].chars().next_back();
        if !before.is_some_and(char::is_whitespace) {
            continue;
        }
        let rest = lower[from..].trim_start();
        let Some(value) = rest.strip_prefix('=') else {
            continue;
        };
        let offset = tag.len() - value.len();
        let value = tag[offset..].trim_start();
        let v = match value.chars().next() {
            Some(q @ ('"' | '\'')) => value[1..].split(q).next().unwrap_or(""),
            _ => value
                .split(|c: char| c.is_whitespace() || c == '>' || c == '/')
                .next()
                .unwrap_or(""),
        };
        return Some(v.replace("&amp;", "&"));
    }
    None
}

/// A URL of a test file resolved to a path from the checkout root.
fn resolve(from: &str, href: &str) -> Option<String> {
    let href = href.split(['?', '#']).next()?.trim();
    if href.is_empty() || href.contains("://") {
        return None;
    }
    let joined = match href.strip_prefix('/') {
        Some(abs) => PathBuf::from(abs),
        None => Path::new(from).parent()?.join(href),
    };
    let mut parts: Vec<String> = Vec::new();
    for c in joined.components() {
        match c {
            Component::Normal(p) => parts.push(p.to_string_lossy().into_owned()),
            Component::ParentDir => {
                parts.pop()?;
            }
            _ => {}
        }
    }
    Some(parts.join("/"))
}

/// `maxDifference=0-2;totalPixels=0-300`, `0-2;0-300`, `ref.html:2;300`: the upper
/// bounds.
fn parse_fuzzy(content: &str) -> Option<Fuzzy> {
    let content = match content.split_once(':') {
        Some((url, rest)) if !url.contains('=') => rest,
        _ => content,
    };
    let mut values = [None, None];
    for (i, part) in content.split(';').enumerate() {
        let (key, range) = match part.split_once('=') {
            Some((k, v)) => (k.trim(), v.trim()),
            None => ("", part.trim()),
        };
        let slot = match key {
            "maxDifference" => 0,
            "totalPixels" => 1,
            "" if i < 2 => i,
            _ => continue,
        };
        let upper = range.rsplit('-').next()?.trim();
        values[slot] = Some(upper.parse::<usize>().ok()?);
    }
    Some(Fuzzy {
        max_difference: u8::try_from(values[0]?).unwrap_or(u8::MAX),
        total_pixels: values[1]?,
    })
}

// ----- Running -----

/// Runs every test, `jobs` at a time; a test that takes too long is left behind.
fn run_all(root: &Path, tests: Vec<Test>, args: &Args) -> BTreeMap<String, Outcome> {
    let jobs = args
        .jobs
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()))
        .max(1);
    let tests = Arc::new(tests);
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let results = Mutex::new(BTreeMap::new());
    let timeout = Duration::from_secs(args.timeout);
    std::thread::scope(|scope| {
        for _ in 0..jobs {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(test) = tests.get(i).cloned() else {
                        break;
                    };
                    let (tx, rx) = mpsc::channel();
                    let owned_root = root.to_owned();
                    let t = test.clone();
                    std::thread::spawn(move || {
                        let result = catch_unwind(AssertUnwindSafe(|| run_test(&owned_root, &t)))
                            .unwrap_or_else(|panic| {
                                let message = panic
                                    .downcast_ref::<String>()
                                    .cloned()
                                    .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                                    .unwrap_or_default();
                                Err((Status::Error, format!("panic: {message}")))
                            });
                        let _ = tx.send(result);
                    });
                    let outcome = match rx.recv_timeout(timeout) {
                        Ok(Ok(())) => Outcome {
                            status: Status::Pass,
                            detail: None,
                        },
                        Ok(Err((status, detail))) => {
                            if status == Status::Fail
                                && let Some(dir) = &args.artifacts
                            {
                                save_artifacts(root, dir, &test);
                            }
                            Outcome {
                                status,
                                detail: Some(detail),
                            }
                        }
                        Err(_) => Outcome {
                            status: Status::Timeout,
                            detail: Some(format!("over {} s", args.timeout)),
                        },
                    };
                    results
                        .lock()
                        .expect("results lock")
                        .insert(test.path.clone(), outcome);
                    let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                    if n.is_multiple_of(100) {
                        eprintln!("wpt-runner: {n}/{}", tests.len());
                    }
                }
            });
        }
    });
    results.into_inner().expect("results lock")
}

/// Renders the test and its reference and compares them.
fn run_test(root: &Path, test: &Test) -> Result<(), (Status, String)> {
    fn error(what: &'static str) -> impl Fn(String) -> (Status, String) {
        move |e| (Status::Error, format!("{what}: {e}"))
    }
    let pages = render_pages(root, &test.path, test.print).map_err(error("test"))?;
    let reference = render_pages(root, &test.reference, test.print).map_err(error("reference"))?;
    let difference = compare(&pages, &reference, test.fuzzy);
    match (difference, test.matches) {
        (None, true) => Ok(()),
        (Some(_), false) => Ok(()),
        (Some(d), true) => Err((Status::Fail, d)),
        (None, false) => Err((Status::Fail, "same as the mismatch reference".to_owned())),
    }
}

/// The pages of a file of the checkout, rendered and rasterized.
fn render_pages(root: &Path, path: &str, print: bool) -> Result<Vec<Pixmap>, String> {
    let file = root.join(path);
    let html = std::fs::read(&file).map_err(|e| e.to_string())?;
    let html = with_page_style(&String::from_utf8_lossy(&html), print);
    let dir = file.parent().unwrap_or(root).to_owned();
    let load = |url: &str| load(root, &dir, url);
    // WPT expects the Ahem test font to be installed, as a system font.
    let mut fonts = FontDb::new();
    if let Ok(ahem) = std::fs::read(root.join("fonts/Ahem.ttf")) {
        fonts.add_font(ahem, Some("Ahem"), None, None);
    }
    let options = RenderOptions {
        load: Some(&load),
        fonts: Some(fonts),
        scripts: SCRIPTS.load(std::sync::atomic::Ordering::Relaxed),
        ..RenderOptions::default()
    };
    let out = render_html(&html, &options)?;
    if std::env::var_os("WPT_SCRIPT_ERRORS").is_some() {
        for e in &out.script_errors {
            eprintln!("{path}: {e}");
        }
    }
    if std::env::var_os("WPT_LOST_TEXT").is_some() {
        for t in &out.lost_text {
            eprintln!("{path}: lost text: {t}");
        }
    }
    let pages = rasterize(out.pdf)?;
    // `<meta name="reftest-pages">` picks the pages to compare.
    let selected = tags(&html, "meta").into_iter().find_map(|tag| {
        attr(tag, "name")
            .is_some_and(|n| n.eq_ignore_ascii_case("reftest-pages"))
            .then(|| attr(tag, "content"))
            .flatten()
    });
    Ok(match selected {
        Some(list) => select_pages(pages, &list),
        None => pages,
    })
}

/// The pages listed in a `reftest-pages` value: page numbers (from 1) and ranges
/// (`1-3`, `-2`, `3-`), separated by commas. Pages that do not exist are left out.
fn select_pages<T>(pages: Vec<T>, list: &str) -> Vec<T> {
    let count = pages.len();
    let mut wanted = vec![false; count];
    for item in list.split(',').map(str::trim).filter(|i| !i.is_empty()) {
        let number = |s: &str| s.trim().parse::<usize>().ok();
        let (first, last) = match item.split_once('-') {
            Some((a, b)) => (
                if a.trim().is_empty() {
                    Some(1)
                } else {
                    number(a)
                },
                if b.trim().is_empty() {
                    Some(count)
                } else {
                    number(b)
                },
            ),
            None => (number(item), number(item)),
        };
        if let (Some(first), Some(last)) = (first, last) {
            for n in first.max(1)..=last.min(count) {
                wanted[n - 1] = true;
            }
        }
    }
    pages
        .into_iter()
        .zip(wanted)
        .filter_map(|(p, w)| w.then_some(p))
        .collect()
}

/// The WPT page: the print reftest page, or the size of the viewport of the other tests.
/// It comes first, in an anonymous cascade layer, so the test's own `@page` rules win,
/// layered or not.
fn with_page_style(html: &str, print: bool) -> String {
    let css = if print {
        "@layer { @page { size: 5in 3in; margin: 0.5in } }"
    } else {
        "@layer { @page { size: 800px 600px; margin: 0 } }"
    };
    let lower = html.to_ascii_lowercase();
    let at = lower
        .find("<!doctype")
        .and_then(|i| lower[i..].find('>').map(|j| i + j + 1))
        .unwrap_or(0);
    format!("{}<style>{css}</style>{}", &html[..at], &html[at..])
}

/// A resource of a test: a path inside the checkout (`/` is its root).
fn load(root: &Path, dir: &Path, url: &str) -> Option<Vec<u8>> {
    let url = url.split(['?', '#']).next()?;
    if url.is_empty() || url.contains(':') {
        return None;
    }
    let path = match url.strip_prefix('/') {
        Some(abs) => root.join(abs),
        None => dir.join(url),
    };
    let real = path.canonicalize().ok()?;
    if !real.starts_with(root) || !real.is_file() {
        return None;
    }
    std::fs::read(real).ok()
}

/// The pages of a PDF at one pixel per CSS pixel, on white.
fn rasterize(pdf: Vec<u8>) -> Result<Vec<Pixmap>, String> {
    let pdf = Pdf::new(pdf).map_err(|e| format!("unreadable PDF: {e:?}"))?;
    let cache = RenderCache::new();
    let interpreter = InterpreterSettings::default();
    // Without anti-aliasing: the result then does not depend on the SIMD level of the CPU.
    let settings = RenderSettings {
        aliasing_threshold: Some(128),
        ..RenderSettings::default()
    };
    let scale = 96.0 / 72.0;
    let pixmap = PixmapSettings {
        x_scale: scale,
        y_scale: scale,
        bg_color: WHITE,
    };
    Ok(pdf
        .pages()
        .iter()
        .map(|page| hayro::render(page, &cache, &interpreter, &settings, &pixmap))
        .collect())
}

/// What differs between two renderings beyond the allowance, if anything.
fn compare(a: &[Pixmap], b: &[Pixmap], fuzzy: Fuzzy) -> Option<String> {
    if a.len() != b.len() {
        return Some(format!("{} pages, the reference has {}", a.len(), b.len()));
    }
    for (i, (pa, pb)) in a.iter().zip(b).enumerate() {
        if (pa.width(), pa.height()) != (pb.width(), pb.height()) {
            return Some(format!(
                "page {}: {}×{} px, the reference is {}×{}",
                i + 1,
                pa.width(),
                pa.height(),
                pb.width(),
                pb.height()
            ));
        }
        let (mut pixels, mut max) = (0usize, 0u8);
        for (x, y) in pa
            .data_as_u8_slice()
            .as_chunks::<4>()
            .0
            .iter()
            .zip(pb.data_as_u8_slice().as_chunks::<4>().0)
        {
            let d = x
                .iter()
                .zip(y)
                .map(|(p, q)| p.abs_diff(*q))
                .max()
                .unwrap_or(0);
            if d > 0 {
                pixels += 1;
                max = max.max(d);
            }
        }
        if pixels > 0 && (max > fuzzy.max_difference || pixels > fuzzy.total_pixels) {
            return Some(format!(
                "page {}: {pixels} pixels differ, by up to {max}",
                i + 1
            ));
        }
    }
    None
}

/// Writes the pages of a failing test and of its reference as PNG files.
fn save_artifacts(root: &Path, dir: &Path, test: &Test) {
    let name = test.path.replace('/', "__");
    for (path, kind) in [(&test.path, "test"), (&test.reference, "ref")] {
        let Ok(pages) = render_pages(root, path, test.print) else {
            continue;
        };
        for (i, page) in pages.into_iter().enumerate() {
            if let Ok(png) = page.into_png() {
                write(&dir.join(format!("{name}.{kind}-{}.png", i + 1)), &png);
            }
        }
    }
}

// ----- Reporting -----

/// Counts by suite, and the changes from the expected results.
struct Report {
    /// Suite (the first two path segments) → count of each status.
    suites: BTreeMap<String, [usize; 4]>,
    regressions: Vec<(String, Status, Status)>,
    improvements: Vec<String>,
    /// Tests without an expected result.
    new: usize,
}

impl Report {
    fn new(
        results: &BTreeMap<String, Outcome>,
        expected: Option<&BTreeMap<String, Status>>,
    ) -> Report {
        let mut suites: BTreeMap<String, [usize; 4]> = BTreeMap::new();
        let (mut regressions, mut improvements, mut new) = (Vec::new(), Vec::new(), 0);
        for (path, outcome) in results {
            let suite: Vec<&str> = path.split('/').take(2).collect();
            let index = Status::ALL
                .iter()
                .position(|s| *s == outcome.status)
                .expect("a status");
            suites.entry(suite.join("/")).or_default()[index] += 1;
            match expected.and_then(|e| e.get(path)) {
                None => new += 1,
                Some(&Status::Pass) if outcome.status != Status::Pass => {
                    regressions.push((path.clone(), Status::Pass, outcome.status));
                }
                Some(&was) if was != Status::Pass && outcome.status == Status::Pass => {
                    improvements.push(path.clone());
                }
                _ => {}
            }
        }
        Report {
            suites,
            regressions,
            improvements,
            new,
        }
    }

    fn rows(&self) -> Vec<(String, [usize; 4])> {
        let mut total = [0; 4];
        let mut rows: Vec<(String, [usize; 4])> = Vec::new();
        for (suite, counts) in &self.suites {
            for (t, c) in total.iter_mut().zip(counts) {
                *t += c;
            }
            rows.push((suite.clone(), *counts));
        }
        rows.push(("total".to_owned(), total));
        rows
    }

    fn text(&self) -> String {
        let mut out = String::new();
        for (suite, c) in self.rows() {
            let all: usize = c.iter().sum();
            out.push_str(&format!(
                "{suite:<20} {:>5} / {all:<5} pass ({:.1}%)  fail {}  error {}  timeout {}\n",
                c[0],
                percent(c[0], all),
                c[1],
                c[2],
                c[3]
            ));
        }
        for (path, was, now) in &self.regressions {
            out.push_str(&format!(
                "REGRESSION {path}: {} → {}\n",
                was.name(),
                now.name()
            ));
        }
        if !self.improvements.is_empty() {
            out.push_str(&format!(
                "{} tests pass that were expected not to (run with --update)\n",
                self.improvements.len()
            ));
        }
        if self.new > 0 {
            out.push_str(&format!(
                "{} tests have no expected result (run with --update)\n",
                self.new
            ));
        }
        out
    }

    fn markdown(&self, commit: &str) -> String {
        let mut out = String::from("# WPT reftests\n\n");
        if !commit.is_empty() {
            out.push_str(&format!("WPT commit `{commit}`.\n\n"));
        }
        out.push_str("| Suite | Pass | Fail | Error | Timeout | Total | Pass rate |\n");
        out.push_str("|---|---:|---:|---:|---:|---:|---:|\n");
        for (suite, c) in self.rows() {
            let all: usize = c.iter().sum();
            out.push_str(&format!(
                "| {suite} | {} | {} | {} | {} | {all} | {:.1}% |\n",
                c[0],
                c[1],
                c[2],
                c[3],
                percent(c[0], all)
            ));
        }
        if !self.regressions.is_empty() {
            out.push_str("\n## Regressions\n\n");
            for (path, was, now) in &self.regressions {
                out.push_str(&format!("- `{path}`: {} → {}\n", was.name(), now.name()));
            }
        }
        out
    }
}

fn percent(part: usize, all: usize) -> f64 {
    if all == 0 {
        0.0
    } else {
        part as f64 * 100.0 / all as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reftests_are_found_with_their_reference_and_allowance() {
        let html = r#"<!DOCTYPE html><link rel="help" href="x"><LINK REL=match HREF="../ref/a-ref.html?x">
            <meta name="fuzzy" content="maxDifference=0-3;totalPixels=0-40">"#;
        let t = reftest("css/css-page/sub/a-print.html", html).expect("a reftest");
        assert_eq!(t.reference, "css/css-page/ref/a-ref.html");
        assert!(t.matches && t.print);
        assert_eq!(
            t.fuzzy,
            Fuzzy {
                max_difference: 3,
                total_pixels: 40
            }
        );
        let t = reftest("a/b.html", "<link rel='mismatch' href='/x/y.html'>").expect("mismatch");
        assert_eq!(
            (t.reference.as_str(), t.matches, t.print),
            ("x/y.html", false, false)
        );
        assert!(reftest("a/b.html", "<link rel=stylesheet href=s.css>").is_none());
    }

    #[test]
    fn reftest_pages() {
        let pages = || vec![1, 2, 3, 4, 5];
        assert_eq!(select_pages(pages(), "2"), vec![2]);
        assert_eq!(select_pages(pages(), "1, 3-4"), vec![1, 3, 4]);
        assert_eq!(select_pages(pages(), "-2,5-"), vec![1, 2, 5]);
        assert_eq!(select_pages(pages(), "4-9"), vec![4, 5]);
    }

    #[test]
    fn fuzzy_forms() {
        let f = |max_difference, total_pixels| {
            Some(Fuzzy {
                max_difference,
                total_pixels,
            })
        };
        assert_eq!(parse_fuzzy("0-2;0-300"), f(2, 300));
        assert_eq!(parse_fuzzy("ref.html:5;10"), f(5, 10));
        assert_eq!(parse_fuzzy("totalPixels=7;maxDifference=1"), f(1, 7));
        assert_eq!(parse_fuzzy("nonsense"), None);
    }

    #[test]
    fn page_style_goes_after_the_doctype() {
        assert_eq!(
            with_page_style("<!DOCTYPE html><p>x", false),
            "<!DOCTYPE html><style>@layer { @page { size: 800px 600px; margin: 0 } }</style><p>x"
        );
        assert!(with_page_style("<p>x", true).starts_with("<style>@layer { @page { size: 5in 3in"));
    }

    #[test]
    fn test_files_and_suites() {
        assert!(is_test_file("a-print.html") && is_test_file("b.xht"));
        assert!(!is_test_file("a-ref.html") && !is_test_file("a-notref.xht"));
        assert!(!is_test_file("style.css"));
        assert!(in_suite("css/css-page/a.html", "css/css-page"));
        assert!(!in_suite("css/css-page-x/a.html", "css/css-page"));
    }
}
