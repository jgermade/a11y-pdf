//! Compares stored PAC results with the checker, file by file.
//!
//! The unit of comparison is a PAC check (a node of the "PDF/UA" section such as
//! "Fonts > Font embedding"). PAC fails a check when its node has failed > 0. The checker
//! fails it when any rule mapped to it in `data/pac-checks.tsv` fails. Failure details that
//! PAC adds below a failed check (for example "Font not embedded") are not checks.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use a11y_pdf_check::check;
use a11y_pdf_model::Document;

use crate::result::PacResult;

/// The bundled mapping for PAC 2026 (English UI).
pub const DEFAULT_MAPPING: &str = include_str!("../data/pac-checks.tsv");

/// Name of PAC's top-level section the comparison covers.
const SECTION: &str = "PDF/UA";

/// One PAC check and the rules that test it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MappedCheck {
    /// Path below the section, levels joined by `" > "`.
    pub path: String,
    /// Rules that test the check (empty when none does yet).
    pub rules: Vec<String>,
    /// Comparison group. Checks of one group are compared as a unit: PAC and the checker
    /// sometimes attribute the same problem to different checks of the group.
    pub group: Option<String>,
}

/// The rows `check --checks-only` expands: the "PDF/UA" section and every node above a
/// mapped check, as full paths. The checks themselves stay collapsed, so the findings
/// below them are not read.
#[cfg_attr(not(windows), allow(dead_code))] // used by the Windows driver
pub fn expansion_paths(mapping: &[MappedCheck]) -> HashSet<Vec<String>> {
    let mut paths = HashSet::new();
    for check in mapping {
        let mut path = vec![SECTION.to_owned()];
        paths.insert(path.clone());
        let names: Vec<&str> = check.path.split(" > ").collect();
        for name in &names[..names.len() - 1] {
            path.push((*name).to_owned());
            paths.insert(path.clone());
        }
    }
    paths
}

/// Parses a mapping file (see `data/pac-checks.tsv`).
pub fn parse_mapping(text: &str) -> Result<Vec<MappedCheck>, String> {
    let mut checks = Vec::new();
    for (n, line) in text.lines().enumerate() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let mut cols = line.split('\t');
        let (Some(path), Some(rules)) = (cols.next(), cols.next()) else {
            return Err(format!(
                "mapping line {}: expected at least two tab-separated columns",
                n + 1
            ));
        };
        let rules = match rules.trim() {
            "-" => Vec::new(),
            r => r.split(',').map(|s| s.trim().to_owned()).collect(),
        };
        let group = cols
            .next()
            .map(str::trim)
            .filter(|g| !g.is_empty())
            .map(str::to_owned);
        checks.push(MappedCheck {
            path: path.trim().to_owned(),
            rules,
            group,
        });
    }
    Ok(checks)
}

/// A unit of comparison: one check, or all checks of a group.
struct Unit<'m> {
    name: String,
    checks: Vec<&'m MappedCheck>,
}

fn units(mapping: &[MappedCheck]) -> Vec<Unit<'_>> {
    let mut units: Vec<Unit<'_>> = Vec::new();
    for c in mapping {
        let name = c
            .group
            .as_ref()
            .map_or_else(|| c.path.clone(), |g| format!("[group] {g}"));
        match units.iter_mut().find(|u| u.name == name) {
            Some(u) => u.checks.push(c),
            None => units.push(Unit {
                name,
                checks: vec![c],
            }),
        }
    }
    units
}

/// The bundled known deviations for PAC 2026 on the veraPDF PDF/UA-1 corpus.
pub const DEFAULT_DEVIATIONS: &str = include_str!("../data/deviations.tsv");

/// Which side fails in a disagreement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// Only PAC fails the check.
    PacOnly,
    /// Only the checker fails the check.
    CheckerOnly,
}

/// A known, justified difference (see `data/deviations.tsv`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deviation {
    /// Comparison unit name, `*` for all units of the file, or `rule <id>` for one rule of
    /// the checker (see [`Deviation::explains_rule`]).
    pub unit: String,
    /// File name pattern; `*` matches any run of characters.
    pub file: String,
    /// Side it explains (`None`: either).
    pub side: Option<Side>,
    /// Kind of deviation.
    pub kind: String,
    /// Justification.
    pub reason: String,
}

impl Deviation {
    fn explains(&self, unit: &str, file: &str, side: Side) -> bool {
        let unit_ok = self.unit == "*" || self.unit == unit;
        unit_ok && glob(&self.file, file) && self.side.is_none_or(|s| s == side)
    }

    /// Whether this is a `rule <id>` entry for `rule` and `file`. Such an entry explains a
    /// failure of that rule which PAC does not report, in whichever check it is mapped to:
    /// a check that only the checker fails is explained when every rule failing in it is.
    fn explains_rule(&self, rule: &str, file: &str) -> bool {
        self.unit.strip_prefix("rule ") == Some(rule)
            && glob(&self.file, file)
            && self.side.is_none_or(|s| s == Side::CheckerOnly)
    }
}

/// Matches `text` against `pattern`, where `*` stands for any run of characters.
fn glob(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or("");
    let Some(mut rest) = text.strip_prefix(first) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else {
        return rest.is_empty();
    };
    for p in middle {
        match rest.find(p) {
            Some(i) => rest = &rest[i + p.len()..],
            None => return false,
        }
    }
    rest.len() >= last.len() && rest.ends_with(last)
}

/// Parses a deviations file.
pub fn parse_deviations(text: &str) -> Result<Vec<Deviation>, String> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').map(str::trim).collect();
        let [unit, file, side, kind, reason] = cols.as_slice() else {
            return Err(format!(
                "deviations line {}: expected 5 tab-separated columns",
                n + 1
            ));
        };
        let side = match *side {
            "pac-only" => Some(Side::PacOnly),
            "checker-only" => Some(Side::CheckerOnly),
            "any" => None,
            other => return Err(format!("deviations line {}: unknown side {other:?}", n + 1)),
        };
        out.push(Deviation {
            unit: (*unit).to_owned(),
            file: (*file).to_owned(),
            side,
            kind: (*kind).to_owned(),
            reason: (*reason).to_owned(),
        });
    }
    Ok(out)
}

/// Agreement counts for one PAC check.
#[derive(Debug, Default)]
pub struct CheckTally {
    /// Files both fail.
    pub both_fail: usize,
    /// Files both pass.
    pub both_pass: usize,
    /// Files only PAC fails, not explained by a known deviation.
    pub pac_only: Vec<String>,
    /// Files only the checker fails, not explained by a known deviation.
    pub ours_only: Vec<String>,
    /// Disagreements explained by a known deviation.
    pub explained: usize,
}

/// Result of comparing a set of files.
#[derive(Debug, Default)]
pub struct Comparison {
    /// Files compared.
    pub files: usize,
    /// Files whose PAC results are partial (PAC reported an internal error).
    pub partial: Vec<String>,
    /// Files where every mapped check agrees.
    pub matching_files: usize,
    /// Files where every mapped check agrees or the difference is a known deviation.
    pub explained_files: usize,
    /// Known deviations by kind (number of explained disagreements).
    pub deviation_kinds: BTreeMap<String, usize>,
    /// Known deviations that explained nothing (stale entries), as "unit | file".
    pub unused_deviations: Vec<String>,
    /// Per mapped check (with rules).
    pub checks: BTreeMap<String, CheckTally>,
    /// PAC failures of checks no rule tests yet: check → files.
    pub unimplemented: BTreeMap<String, Vec<String>>,
    /// PAC failures on nodes the mapping does not know: path → files.
    pub unknown: BTreeMap<String, Vec<String>>,
    /// Checker failures of rules no PAC check is mapped to: rule → files.
    pub rules_without_pac_check: BTreeMap<String, Vec<String>>,
    /// Mapped checks missing from PAC's output, with the number of files.
    pub missing_checks: BTreeMap<String, usize>,
    /// Files that could not be compared, with the reason.
    pub skipped: Vec<String>,
}

fn pdfs_by_name(corpus: &Path) -> std::io::Result<HashMap<String, PathBuf>> {
    fn visit(dir: &Path, out: &mut HashMap<String, PathBuf>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            if path.is_dir() {
                visit(&path, out)?;
            } else if let Some(name) = path.file_name().and_then(|n| n.to_str())
                && name.to_ascii_lowercase().ends_with(".pdf")
            {
                out.insert(name.to_owned(), path);
            }
        }
        Ok(())
    }
    let mut out = HashMap::new();
    visit(corpus, &mut out)?;
    Ok(out)
}

/// Compares every `*.pac.json` in `results` with the checker run on the same file in
/// `corpus`. Disagreements that `deviations` explains are counted apart.
pub fn compare(
    results: &Path,
    corpus: &Path,
    mapping: &[MappedCheck],
    deviations: &[Deviation],
) -> Result<Comparison, String> {
    let mut used = vec![false; deviations.len()];
    let pdfs =
        pdfs_by_name(corpus).map_err(|e| format!("cannot read {}: {e}", corpus.display()))?;
    let mut result_files: Vec<PathBuf> = std::fs::read_dir(results)
        .map_err(|e| format!("cannot read {}: {e}", results.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.to_string_lossy().ends_with(".pac.json"))
        .collect();
    result_files.sort();

    let mapped_rules: BTreeSet<&str> = mapping
        .iter()
        .flat_map(|c| c.rules.iter().map(String::as_str))
        .collect();
    let mut cmp = Comparison::default();
    for file in result_files {
        let pac: PacResult = match std::fs::read_to_string(&file)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
        {
            Ok(p) => p,
            Err(e) => {
                cmp.skipped.push(format!("{}: {e}", file.display()));
                continue;
            }
        };
        let Some(pdf) = pdfs.get(&pac.file) else {
            cmp.skipped
                .push(format!("{}: not found in the corpus", pac.file));
            continue;
        };
        let report = match std::fs::read(pdf)
            .map_err(|e| e.to_string())
            .and_then(|bytes| Document::load(bytes).map_err(|e| e.to_string()))
        {
            Ok(doc) => check(&doc),
            Err(e) => {
                cmp.skipped
                    .push(format!("{}: checker cannot read it: {e}", pac.file));
                continue;
            }
        };
        cmp.files += 1;
        if !pac.pac_messages.is_empty() {
            cmp.partial.push(pac.file.clone());
        }

        // PAC: failed nodes of the section, keyed by path below the section.
        let section: Vec<(String, u32)> = pac
            .nodes
            .iter()
            .filter(|n| n.path.len() > 1 && n.path[0] == SECTION)
            .map(|n| (n.path[1..].join(" > "), n.failed))
            .collect();
        let present: BTreeSet<&str> = section.iter().map(|(p, _)| p.as_str()).collect();
        let is_known = |p: &str| {
            mapping.iter().any(|c| {
                c.path == p
                    || p.starts_with(&format!("{} > ", c.path))
                    || c.path.starts_with(&format!("{p} > "))
            })
        };
        for (path, failed) in &section {
            if *failed > 0 && !is_known(path) {
                cmp.unknown
                    .entry(path.clone())
                    .or_default()
                    .push(pac.file.clone());
            }
        }

        // Checker: failed rules.
        let ours: BTreeSet<&str> = report.failures().map(|r| r.rule).collect();
        for rule in &ours {
            if !mapped_rules.contains(rule) {
                cmp.rules_without_pac_check
                    .entry((*rule).to_owned())
                    .or_default()
                    .push(pac.file.clone());
            }
        }

        let mut file_matches = true;
        let mut file_explained = true;
        for unit in units(mapping) {
            let checks: Vec<&MappedCheck> = unit
                .checks
                .iter()
                .copied()
                .filter(|c| {
                    let here = present.contains(c.path.as_str());
                    if !here {
                        *cmp.missing_checks.entry(c.path.clone()).or_default() += 1;
                    }
                    here
                })
                .collect();
            if checks.is_empty() {
                continue;
            }
            let pac_fail = checks
                .iter()
                .any(|c| section.iter().any(|(p, f)| *p == c.path && *f > 0));
            let rules: Vec<&str> = checks
                .iter()
                .flat_map(|c| c.rules.iter().map(String::as_str))
                .collect();
            if rules.is_empty() {
                if pac_fail {
                    cmp.unimplemented
                        .entry(unit.name.clone())
                        .or_default()
                        .push(pac.file.clone());
                }
                continue;
            }
            let ours_fail = rules.iter().any(|r| ours.contains(r));
            let side = match (pac_fail, ours_fail) {
                (true, false) => Side::PacOnly,
                (false, true) => Side::CheckerOnly,
                (both, _) => {
                    let t = cmp.checks.entry(unit.name.clone()).or_default();
                    if both {
                        t.both_fail += 1;
                    } else {
                        t.both_pass += 1;
                    }
                    continue;
                }
            };
            file_matches = false;
            let mut by_rule = || -> Option<usize> {
                let failing: Vec<Option<usize>> = rules
                    .iter()
                    .filter(|r| ours.contains(*r))
                    .map(|r| {
                        deviations
                            .iter()
                            .position(|d| d.explains_rule(r, &pac.file))
                    })
                    .collect();
                let found: Option<Vec<usize>> = failing.into_iter().collect();
                let found = found?;
                for &i in &found {
                    used[i] = true;
                }
                found.first().copied()
            };
            let known = deviations
                .iter()
                .position(|d| d.explains(&unit.name, &pac.file, side))
                .or_else(|| {
                    if side == Side::CheckerOnly {
                        by_rule()
                    } else {
                        None
                    }
                });
            let t = cmp.checks.entry(unit.name.clone()).or_default();
            match known {
                Some(i) => {
                    t.explained += 1;
                    used[i] = true;
                    *cmp.deviation_kinds
                        .entry(deviations[i].kind.clone())
                        .or_default() += 1;
                }
                None => {
                    file_explained = false;
                    match side {
                        Side::PacOnly => t.pac_only.push(pac.file.clone()),
                        Side::CheckerOnly => t.ours_only.push(pac.file.clone()),
                    }
                }
            }
        }
        if file_matches {
            cmp.matching_files += 1;
        }
        if file_explained {
            cmp.explained_files += 1;
        }
    }
    cmp.unused_deviations = deviations
        .iter()
        .zip(&used)
        .filter(|(_, u)| !**u)
        .map(|(d, _)| format!("{} | {}", d.unit, d.file))
        .collect();
    Ok(cmp)
}

fn list(files: &[String], max: usize) -> String {
    let mut s = files
        .iter()
        .take(max)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if files.len() > max {
        let _ = write!(s, ", … ({} more)", files.len() - max);
    }
    s
}

impl Comparison {
    /// Renders the comparison as text.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        let disagreements: Vec<_> = self
            .checks
            .iter()
            .filter(|(_, t)| !t.pac_only.is_empty() || !t.ours_only.is_empty())
            .collect();
        let _ = writeln!(out, "Files compared: {}", self.files);
        let _ = writeln!(
            out,
            "Files where every mapped PAC check agrees: {} / {}",
            self.matching_files, self.files
        );
        let _ = writeln!(
            out,
            "Files that agree or differ only by known deviations: {} / {}",
            self.explained_files, self.files
        );
        let _ = writeln!(
            out,
            "Mapped PAC checks: {} ({} with unexplained disagreements)",
            self.checks.len(),
            disagreements.len()
        );
        if !self.deviation_kinds.is_empty() {
            let kinds: Vec<String> = self
                .deviation_kinds
                .iter()
                .map(|(k, n)| format!("{k} {n}"))
                .collect();
            let _ = writeln!(out, "Known deviations used: {}", kinds.join(", "));
        }
        if !self.unused_deviations.is_empty() {
            let _ = writeln!(
                out,
                "Known deviations that explain nothing (stale): {}",
                self.unused_deviations.join("; ")
            );
        }
        if !self.partial.is_empty() {
            let _ = writeln!(
                out,
                "Partial PAC results (internal PAC error): {}",
                list(&self.partial, 10)
            );
        }
        if !disagreements.is_empty() {
            let _ = writeln!(
                out,
                "\nUnexplained disagreements (check: both fail / PAC only / checker only)"
            );
            for (path, t) in disagreements {
                let _ = writeln!(
                    out,
                    "  {path}: {} / {} / {}",
                    t.both_fail,
                    t.pac_only.len(),
                    t.ours_only.len()
                );
                if !t.pac_only.is_empty() {
                    let _ = writeln!(out, "      PAC only: {}", list(&t.pac_only, 8));
                }
                if !t.ours_only.is_empty() {
                    let _ = writeln!(out, "      checker only: {}", list(&t.ours_only, 8));
                }
            }
        }
        if !self.unimplemented.is_empty() {
            let _ = writeln!(out, "\nPAC failures of checks no rule tests yet");
            for (path, files) in &self.unimplemented {
                let _ = writeln!(out, "  {path}: {} file(s): {}", files.len(), list(files, 6));
            }
        }
        if !self.unknown.is_empty() {
            let _ = writeln!(out, "\nPAC failures the mapping does not know");
            for (path, files) in &self.unknown {
                let _ = writeln!(out, "  {path}: {}", list(files, 6));
            }
        }
        if !self.rules_without_pac_check.is_empty() {
            let _ = writeln!(out, "\nChecker failures of rules no PAC check is mapped to");
            for (rule, files) in &self.rules_without_pac_check {
                let _ = writeln!(out, "  {rule}: {} file(s): {}", files.len(), list(files, 6));
            }
        }
        if !self.missing_checks.is_empty() {
            let _ = writeln!(
                out,
                "\nMapped checks missing from PAC's output (file count)"
            );
            for (path, n) in &self.missing_checks {
                let _ = writeln!(out, "  {path}: {n}");
            }
        }
        if !self.skipped.is_empty() {
            let _ = writeln!(out, "\nSkipped: {}", list(&self.skipped, 10));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expansion_stops_above_the_checks() {
        let mapping = parse_mapping(
            "A > B > C	ua1-1-1
A > D	-
",
        )
        .unwrap();
        let paths = expansion_paths(&mapping);
        let has =
            |p: &[&str]| paths.contains(&p.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
        assert!(has(&["PDF/UA"]) && has(&["PDF/UA", "A"]) && has(&["PDF/UA", "A", "B"]));
        assert!(!has(&["PDF/UA", "A", "B", "C"]) && !has(&["PDF/UA", "A", "D"]));
        assert_eq!(paths.len(), 3);
    }

    #[test]
    fn bundled_mapping_parses_and_uses_known_rules() {
        let mapping = parse_mapping(DEFAULT_MAPPING).unwrap();
        assert!(mapping.len() > 100);
        let rules: Vec<&str> = a11y_pdf_check::catalogue().iter().map(|r| r.id).collect();
        for c in &mapping {
            for r in &c.rules {
                assert!(rules.contains(&r.as_str()), "{}: unknown rule {r}", c.path);
            }
        }
        let mut paths: Vec<&str> = mapping.iter().map(|c| c.path.as_str()).collect();
        paths.sort_unstable();
        let before = paths.len();
        paths.dedup();
        assert_eq!(before, paths.len(), "duplicate PAC checks in the mapping");
    }

    #[test]
    fn bundled_deviations_parse_and_match() {
        let mapping = parse_mapping(DEFAULT_MAPPING).unwrap();
        let unit_names: Vec<String> = units(&mapping).into_iter().map(|u| u.name).collect();
        let mapped_rules: Vec<&str> = mapping
            .iter()
            .flat_map(|c| c.rules.iter().map(String::as_str))
            .collect();
        for text in [
            DEFAULT_DEVIATIONS,
            include_str!("../data/deviations-html.tsv"),
            include_str!("../data/deviations-benchmark.tsv"),
            include_str!("../data/deviations-latex.tsv"),
        ] {
            let d = parse_deviations(text).unwrap();
            assert!(!d.is_empty());
            for dev in &d {
                let known = match dev.unit.strip_prefix("rule ") {
                    Some(rule) => mapped_rules.contains(&rule),
                    None => dev.unit == "*" || unit_names.contains(&dev.unit),
                };
                assert!(known, "deviation for unknown check {:?}", dev.unit);
            }
        }
        let prefix = Deviation {
            unit: "*".into(),
            file: "7.2-t4*".into(),
            side: Some(Side::CheckerOnly),
            kind: "k".into(),
            reason: "r".into(),
        };
        assert!(prefix.explains("x", "7.2-t42-fail-a.pdf", Side::CheckerOnly));
        assert!(!prefix.explains("x", "7.2-t42-fail-a.pdf", Side::PacOnly));
        assert!(!prefix.explains("x", "7.2-t15-pass-a.pdf", Side::CheckerOnly));

        assert!(glob("a.*.W1_*", "a.passed.W1_3.pdf"));
        assert!(!glob("a.*.W1_*", "a.passed.W2_3.pdf"));
        assert!(glob("*", "") && glob("x.pdf", "x.pdf") && !glob("x.pdf", "x.pdfa"));
        assert!(glob("*b*b", "abab") && !glob("ab*ba", "aba"));

        let rule = Deviation {
            unit: "rule ua1-7.10-1".into(),
            file: "*".into(),
            side: Some(Side::CheckerOnly),
            kind: "k".into(),
            reason: "r".into(),
        };
        assert!(rule.explains_rule("ua1-7.10-1", "f.pdf"));
        assert!(!rule.explains_rule("ua1-7.10-2", "f.pdf"));
        assert!(!rule.explains("ua1-7.10-1", "f.pdf", Side::CheckerOnly));
    }

    #[test]
    fn dash_means_no_rule() {
        let m = parse_mapping("a > b\t-\nc\tua1-7.1-1,ua1-7.1-2\n").unwrap();
        assert!(m[0].rules.is_empty());
        assert_eq!(m[1].rules, ["ua1-7.1-1", "ua1-7.1-2"]);
    }
}
