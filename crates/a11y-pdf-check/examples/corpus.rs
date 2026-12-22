//! Measures the checker against a corpus whose files are named
//! `<clause>-t<NN>-<pass|fail>-<x>.pdf`, such as the PDF/UA sections of the veraPDF corpus:
//!
//! ```text
//! cargo run --release -p a11y-pdf-check --example corpus -- <dir> [--ua2] [--verbose]
//! ```
//!
//! A `fail` file must make rule `ua1-<clause>-<NN>` (`ua2-...` with `--ua2`) fail; a `pass`
//! file must not. The other rules that fail in `pass` files are listed at the end.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use a11y_pdf_check::{Outcome, Standard, check_against};
use a11y_pdf_model::Document;

#[derive(Default)]
struct Tally {
    implemented: bool,
    fail_files: usize,
    detected: usize,
    pass_files: usize,
    clean: usize,
    misses: Vec<String>,
    false_alarms: Vec<String>,
}

fn pdfs(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir)
        .expect("readable directory")
        .flatten()
    {
        let p = entry.path();
        if p.is_dir() {
            pdfs(&p, out);
        } else if p.extension().is_some_and(|e| e == "pdf") {
            out.push(p);
        }
    }
}

/// `7.1-t03-fail-a` → (`ua1-7.1-3`, false)
fn parse_name(stem: &str, prefix: &str) -> Option<(String, bool)> {
    let (clause, rest) = stem.split_once("-t")?;
    // One corpus file is named `7-18.3-t01-...` instead of `7.18.3-t01-...`.
    let clause = clause.replace('-', ".");
    let mut parts = rest.split('-');
    let n: u16 = parts.next()?.parse().ok()?;
    let pass = match parts.next()? {
        "pass" => true,
        "fail" => false,
        _ => return None,
    };
    Some((format!("{prefix}-{clause}-{n}"), pass))
}

/// Corpus tests whose condition is split over several rules in the current numbering
/// (veraPDF later moved the Caption checks out of 7.2-3, 7.2-19 and 7.2-27).
fn rules_for(test: &str) -> Vec<String> {
    let extra: &[&str] = match test {
        "ua1-7.2-3" => &["ua1-7.2-16", "ua1-7.2-39"],
        "ua1-7.2-19" => &["ua1-7.2-40"],
        "ua1-7.2-27" => &["ua1-7.2-28"],
        // ISO 14289-1 7.18.7 (file attachments) defers to 7.11 (embedded files).
        "ua1-7.18.7-1" => &["ua1-7.11-1"],
        // The configuration of 8.7-t02-fail-a has no Name: it is a test of 8.7-1.
        "ua2-8.7-2" => &["ua2-8.7-1"],
        _ => &[],
    };
    std::iter::once(test.to_string())
        .chain(extra.iter().map(|s| s.to_string()))
        .collect()
}

fn sort_key(rule: &str) -> (Vec<u32>, u32) {
    let body = rule.split_once('-').map_or(rule, |(_, r)| r);
    let (clause, test) = body.rsplit_once('-').unwrap_or((body, "0"));
    (
        clause.split('.').filter_map(|p| p.parse().ok()).collect(),
        test.parse().unwrap_or(0),
    )
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let Some(dir) = args.get(1) else {
        eprintln!("usage: corpus <dir> [--ua2] [--verbose]");
        std::process::exit(2);
    };
    let verbose = args.iter().any(|a| a == "--verbose");
    let (standard, prefix) = if args.iter().any(|a| a == "--ua2") {
        (Standard::Ua2, "ua2")
    } else {
        (Standard::Ua1, "ua1")
    };
    let mut files = Vec::new();
    pdfs(Path::new(dir), &mut files);
    files.sort();

    let mut tallies: BTreeMap<String, Tally> = BTreeMap::new();
    let mut load_errors = Vec::new();
    let mut others: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for f in &files {
        let stem = f.file_stem().unwrap().to_string_lossy().to_string();
        let Some((rule, pass)) = parse_name(&stem, prefix) else {
            continue;
        };
        let doc = match Document::load(std::fs::read(f).unwrap()) {
            Ok(doc) => doc,
            Err(e) => {
                load_errors.push(format!("{stem}: {e}"));
                continue;
            }
        };
        let report = check_against(&doc, standard);
        let t = tallies.entry(rule.clone()).or_default();
        let result = report.result(&rule);
        t.implemented = rules_for(&rule).iter().any(|r| report.result(r).is_some());
        let failed = rules_for(&rule)
            .iter()
            .any(|r| report.result(r).is_some_and(|r| r.outcome == Outcome::Fail));
        if pass {
            t.pass_files += 1;
            let tested = rules_for(&rule);
            for r in &report.results {
                if r.outcome == Outcome::Fail && !tested.iter().any(|t| t == r.rule) {
                    others.entry(r.rule).or_default().push(stem.clone());
                }
            }
            if failed {
                let why = result
                    .and_then(|r| r.findings.first())
                    .map_or(String::new(), |f| f.message.clone());
                t.false_alarms.push(format!("{stem}: {why}"));
            } else {
                t.clean += 1;
            }
        } else {
            t.fail_files += 1;
            if failed {
                t.detected += 1;
            } else {
                t.misses.push(stem);
            }
        }
    }

    let mut rules: Vec<_> = tallies.into_iter().collect();
    rules.sort_by_key(|(r, _)| sort_key(r));
    let (mut implemented, mut exact) = (0, 0);
    let (mut fail_total, mut detected, mut pass_total, mut clean) = (0, 0, 0, 0);
    println!(
        "{:<14} {:>10} {:>10}  status",
        "rule", "fail det.", "pass clean"
    );
    for (rule, t) in &rules {
        if !t.implemented {
            println!("{rule:<14} {:>10} {:>10}  not implemented", "-", "-");
            continue;
        }
        implemented += 1;
        fail_total += t.fail_files;
        detected += t.detected;
        pass_total += t.pass_files;
        clean += t.clean;
        let ok = t.detected == t.fail_files && t.clean == t.pass_files;
        exact += usize::from(ok);
        println!(
            "{rule:<14} {:>10} {:>10}  {}",
            format!("{}/{}", t.detected, t.fail_files),
            format!("{}/{}", t.clean, t.pass_files),
            if ok { "ok" } else { "MISMATCH" }
        );
        if verbose || !ok {
            for m in &t.misses {
                println!("    missed failure: {m}");
            }
            for m in &t.false_alarms {
                println!("    false alarm:    {m}");
            }
        }
    }
    println!(
        "\n{} corpus tests, {implemented} implemented, {exact} matching every file",
        rules.len()
    );
    println!(
        "fail files detected: {detected}/{fail_total}; pass files clean: {clean}/{pass_total}"
    );
    if verbose {
        println!("\nother rules that fail in pass files:");
        for (rule, stems) in &others {
            println!("{rule:<18} {:>4}  {}", stems.len(), stems.join(" "));
        }
    }
    for e in &load_errors {
        println!("load error: {e}");
    }
}
