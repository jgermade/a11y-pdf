//! PAC results as recorded by the runner, independent of Windows.
//!
//! PAC's "Results in detail" window is a tree. Every row shows a check (or a group of
//! checks) and how many times it passed, produced a warning, or failed. The runner reads
//! the rows in display order together with their nesting depth; [`build_nodes`] turns them
//! into nodes that carry their full path, which is what the normalizers match against.

use serde::{Deserialize, Serialize};

/// Format version of [`PacResult`] files.
#[cfg_attr(not(windows), allow(dead_code))] // used by the Windows driver
pub const FORMAT_VERSION: u32 = 1;

/// One row of PAC's result tree, as read from the user interface.
#[cfg_attr(not(windows), allow(dead_code))] // used by the Windows driver
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawRow {
    /// Nesting depth, 0 for the top-level sections ("PDF/UA", "WCAG", "Quality").
    pub depth: usize,
    /// The row's accessible value: `name;passed;warned;failed`, with `-` for zero.
    pub value: String,
}

/// One node of PAC's result tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PacNode {
    /// Names from the top-level section down to this node, as PAC displays them.
    pub path: Vec<String>,
    /// Number of passed checks.
    pub passed: u32,
    /// Number of warnings.
    pub warned: u32,
    /// Number of failed checks.
    pub failed: u32,
}

/// PAC's results for one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PacResult {
    /// Format version ([`FORMAT_VERSION`]).
    pub format: u32,
    /// File name of the checked PDF.
    pub file: String,
    /// PAC version (file version of `PAC.exe`).
    pub pac_version: String,
    /// Messages PAC showed while checking. PAC reports internal errors as "One or more
    /// checks could not be completed."; the nodes are then partial.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pac_messages: Vec<String>,
    /// Every node of the result tree, in display order.
    pub nodes: Vec<PacNode>,
}

/// Splits a row value into its name and its three counts.
///
/// The name may itself contain `;`, so the counts are taken from the end.
#[cfg_attr(not(windows), allow(dead_code))] // used by the Windows driver
pub fn parse_value(value: &str) -> Result<(String, u32, u32, u32), String> {
    let mut parts = value.rsplitn(4, ';');
    let failed = parts.next();
    let warned = parts.next();
    let passed = parts.next();
    let name = parts.next();
    match (name, passed, warned, failed) {
        (Some(name), Some(p), Some(w), Some(f)) => Ok((
            name.trim().to_owned(),
            count(p, value)?,
            count(w, value)?,
            count(f, value)?,
        )),
        _ => Err(format!("row value without three counts: {value:?}")),
    }
}

#[cfg_attr(not(windows), allow(dead_code))] // used by the Windows driver
fn count(text: &str, value: &str) -> Result<u32, String> {
    let text = text.trim();
    if text == "-" || text.is_empty() {
        return Ok(0);
    }
    // PAC may group thousands depending on the UI language.
    let digits: String = text
        .chars()
        .filter(|c| !matches!(c, '.' | ',' | ' ' | '\u{a0}'))
        .collect();
    digits
        .parse()
        .map_err(|_| format!("invalid count {text:?} in row value {value:?}"))
}

/// Turns rows in display order into nodes with their full paths.
#[cfg_attr(not(windows), allow(dead_code))] // used by the Windows driver
pub fn build_nodes(rows: &[RawRow]) -> Result<Vec<PacNode>, String> {
    let mut stack: Vec<String> = Vec::new();
    let mut nodes = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        if row.depth > stack.len() {
            return Err(format!(
                "row {index} ({:?}) is at depth {} below a row at depth {}",
                row.value,
                row.depth,
                stack.len().saturating_sub(1)
            ));
        }
        let (name, passed, warned, failed) = parse_value(&row.value)?;
        stack.truncate(row.depth);
        stack.push(name);
        nodes.push(PacNode {
            path: stack.clone(),
            passed,
            warned,
            failed,
        });
    }
    Ok(nodes)
}

/// Maps the x coordinates of the rows' first cells to nesting depths.
///
/// The indentation step depends on the display scaling, so depths are the rank of each
/// distinct x value instead of a fixed number of pixels.
#[cfg_attr(not(windows), allow(dead_code))] // used by the Windows driver
pub fn depths_from_x(xs: &[i32]) -> Vec<usize> {
    let mut distinct: Vec<i32> = xs.to_vec();
    distinct.sort_unstable();
    distinct.dedup();
    xs.iter()
        .map(|x| distinct.binary_search(x).unwrap_or(0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(depth: usize, value: &str) -> RawRow {
        RawRow {
            depth,
            value: value.to_owned(),
        }
    }

    #[test]
    fn parses_counts_and_dashes() {
        assert_eq!(
            parse_value("PDF / UA;877;-;-").unwrap(),
            ("PDF / UA".into(), 877, 0, 0)
        );
        assert_eq!(
            parse_value("Fonts;-;2;1.234").unwrap(),
            ("Fonts".into(), 0, 2, 1234)
        );
    }

    #[test]
    fn name_may_contain_semicolons() {
        assert_eq!(parse_value("a;b;1;2;3").unwrap(), ("a;b".into(), 1, 2, 3));
    }

    #[test]
    fn rejects_rows_without_counts() {
        assert!(parse_value("only a name").is_err());
        assert!(parse_value("x;1;y;2").is_err());
    }

    #[test]
    fn builds_paths() {
        let rows = [
            row(0, "PDF / UA;10;-;1"),
            row(1, "Fonts;8;-;-"),
            row(2, "Font embedding;7;-;-"),
            row(1, "Content;2;-;1"),
            row(0, "WCAG;5;-;-"),
        ];
        let nodes = build_nodes(&rows).unwrap();
        assert_eq!(nodes[2].path, ["PDF / UA", "Fonts", "Font embedding"]);
        assert_eq!(nodes[3].path, ["PDF / UA", "Content"]);
        assert_eq!(nodes[3].failed, 1);
        assert_eq!(nodes[4].path, ["WCAG"]);
    }

    #[test]
    fn rejects_skipped_depths() {
        assert!(build_nodes(&[row(0, "a;-;-;-"), row(2, "b;-;-;-")]).is_err());
    }

    #[test]
    fn depths_follow_distinct_x_values() {
        assert_eq!(
            depths_from_x(&[34, 58, 82, 82, 58, 34, 106]),
            [0, 1, 2, 2, 1, 0, 3]
        );
        // 150 % scaling: 36 px per level.
        assert_eq!(depths_from_x(&[51, 87, 123]), [0, 1, 2]);
    }
}
