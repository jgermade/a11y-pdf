//! Matterhorn Protocol 1.1 failure conditions and their relation to the rules.
//!
//! The table in `data/matterhorn-1.1.tsv` comes from the Matterhorn Protocol 1.1
//! (© 2021 PDF Association, CC BY 4.0; see `NOTICE.md`). It has 137 failure conditions:
//! the document's introduction still says 136 and 47 human ones, but version 1.1 added
//! 13-008 without updating those numbers.
//!
//! The rule identifiers follow the veraPDF test numbering (`ua1-7.21.6-2` is the second
//! test of clause 7.21.6), while Matterhorn sections cite paragraphs of ISO 14289-1
//! (`UA1:7.21.6-2` is the second paragraph). The numbers after the hyphen do not match, so
//! [`MAPPING`] relates rules and failure conditions by meaning.

use std::sync::OnceLock;

/// How a failure condition is decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum How {
    /// By software.
    Machine,
    /// Usually requires human judgment.
    Human,
    /// No specific test (23-001, 27-001).
    None,
}

/// One Matterhorn failure condition.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct FailureCondition {
    /// Index, for example `31-022`.
    pub id: &'static str,
    /// ISO 14289-1 clause and paragraph, for example `UA1:7.21.6-6`.
    pub section: &'static str,
    /// Tested item: `Doc`, `Page`, `Object`, `JS`, `All` or `--`.
    pub kind: &'static str,
    /// Machine or human.
    pub how: How,
    /// Failure conditions that cover this one.
    pub see: Vec<&'static str>,
    /// The failure condition (without its notes).
    pub text: &'static str,
}

const TABLE: &str = include_str!("../data/matterhorn-1.1.tsv");

/// All failure conditions, in index order.
pub fn failure_conditions() -> &'static [FailureCondition] {
    static PARSED: OnceLock<Vec<FailureCondition>> = OnceLock::new();
    PARSED.get_or_init(|| {
        TABLE
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|line| {
                let f: Vec<&'static str> = line.split('\t').collect();
                assert_eq!(f.len(), 6, "malformed Matterhorn row: {line}");
                FailureCondition {
                    id: f[0],
                    section: f[1],
                    kind: f[2],
                    how: match f[3] {
                        "M" => How::Machine,
                        "H" => How::Human,
                        _ => How::None,
                    },
                    see: f[4].split(',').filter(|s| !s.is_empty()).collect(),
                    text: f[5],
                }
            })
            .collect()
    })
}

/// The failure condition with index `id`.
pub fn failure_condition(id: &str) -> Option<&'static FailureCondition> {
    failure_conditions().iter().find(|fc| fc.id == id)
}

/// Rule → Matterhorn failure conditions it tests.
///
/// Every rule is listed, also those without a failure condition (PDF syntax rules of
/// ISO 14289-1 clauses 5 and 6 that Matterhorn does not cover). Entries marked "nearest"
/// have no exact counterpart.
pub const MAPPING: &[(&str, &[&str])] = &[
    // Clause 5: PDF/UA identification.
    ("ua1-5-1", &["06-002"]),
    ("ua1-5-2", &["06-002"]),
    ("ua1-5-3", &["06-002"]),
    ("ua1-5-4", &["06-002"]),
    ("ua1-5-5", &["06-002"]),
    // Clause 6: file format (ISO 32000-1 syntax), not in Matterhorn.
    ("ua1-6.1-1", &[]),
    ("ua1-6.2-1", &[]),
    // 7.1: general.
    ("ua1-7.1-1", &["01-003"]),
    ("ua1-7.1-2", &["01-004"]),
    ("ua1-7.1-3", &["01-005"]),
    ("ua1-7.1-4", &["01-007"]),
    ("ua1-7.1-5", &["02-001"]),
    ("ua1-7.1-6", &["02-003"]),
    ("ua1-7.1-7", &["02-004"]),
    ("ua1-7.1-8", &["06-001"]),
    ("ua1-7.1-9", &["06-003"]),
    ("ua1-7.1-10", &["07-001", "07-002"]),
    // A missing structure tree leaves all content untagged.
    ("ua1-7.1-11", &["01-005"]),
    // P entries of structure elements: ISO 32000-1 syntax, not in Matterhorn.
    ("ua1-7.1-12", &[]),
    // 7.2: tables (ISO 32000-1 Table 337).
    ("ua1-7.2-3", &["09-004"]),
    ("ua1-7.2-4", &["09-004"]),
    ("ua1-7.2-5", &["09-004"]),
    ("ua1-7.2-6", &["09-004"]),
    ("ua1-7.2-7", &["09-004"]),
    ("ua1-7.2-8", &["09-004"]),
    ("ua1-7.2-9", &["09-004"]),
    ("ua1-7.2-10", &["09-004"]),
    ("ua1-7.2-11", &["09-004"]),
    ("ua1-7.2-12", &["09-004"]),
    ("ua1-7.2-13", &["09-004"]),
    ("ua1-7.2-14", &["09-004"]),
    ("ua1-7.2-16", &["09-004"]),
    ("ua1-7.2-36", &["09-004"]),
    ("ua1-7.2-37", &["09-004"]),
    ("ua1-7.2-38", &["09-004"]),
    ("ua1-7.2-39", &["09-004"]),
    // Table geometry: nearest; Matterhorn discusses regular tables in a note to 01-006
    // but has no machine condition for them.
    ("ua1-7.2-15", &["09-004"]),
    ("ua1-7.2-41", &["09-004"]),
    ("ua1-7.2-42", &["09-004"]),
    ("ua1-7.2-43", &["09-004"]),
    // 7.2: lists (Table 336) and TOC (Table 333).
    ("ua1-7.2-17", &["09-005"]),
    ("ua1-7.2-18", &["09-005"]),
    ("ua1-7.2-19", &["09-005"]),
    ("ua1-7.2-20", &["09-005"]),
    ("ua1-7.2-40", &["09-005"]),
    ("ua1-7.2-26", &["09-006"]),
    ("ua1-7.2-27", &["09-006"]),
    ("ua1-7.2-28", &["09-006"]),
    ("ua1-7.2-101", &["09-004"]),
    // 7.2: natural language.
    ("ua1-7.2-2", &["11-003"]),
    ("ua1-7.2-21", &["11-002"]),
    ("ua1-7.2-22", &["11-002"]),
    ("ua1-7.2-23", &["11-002"]),
    ("ua1-7.2-24", &["11-004"]),
    ("ua1-7.2-25", &["11-005"]),
    // An invalid language tag leaves the language undetermined.
    ("ua1-7.2-29", &["11-001"]),
    ("ua1-7.2-30", &["11-002"]),
    ("ua1-7.2-31", &["11-002"]),
    ("ua1-7.2-32", &["11-002"]),
    ("ua1-7.2-33", &["11-006"]),
    ("ua1-7.2-34", &["11-001"]),
    // 7.3 to 7.11.
    ("ua1-7.3-1", &["13-004"]),
    // ISO 32000-1 Table 344 (BBox of illustrations); no failure condition, checked by PAC.
    ("ua1-7.3-101", &[]),
    ("ua1-7.4.2-1", &["14-002", "14-003"]),
    ("ua1-7.4.4-1", &["14-006"]),
    ("ua1-7.4.4-2", &["14-007"]),
    ("ua1-7.4.4-3", &["14-007"]),
    ("ua1-7.5-1", &["15-003"]),
    ("ua1-7.5-2", &["15-005"]),
    ("ua1-7.7-1", &["17-002"]),
    ("ua1-7.9-1", &["19-003"]),
    ("ua1-7.9-2", &["19-004"]),
    ("ua1-7.10-1", &["20-001", "20-002"]),
    ("ua1-7.10-2", &["20-003"]),
    ("ua1-7.11-1", &["21-001", "28-016"]),
    // 7.15 to 7.20.
    ("ua1-7.15-1", &["25-001"]),
    ("ua1-7.16-1", &["26-001", "26-002"]),
    ("ua1-7.18.1-1", &["28-002"]),
    ("ua1-7.18.1-2", &["28-004"]),
    ("ua1-7.18.1-3", &["28-005"]),
    ("ua1-7.18.2-1", &["28-007"]),
    ("ua1-7.18.3-1", &["28-008", "28-009"]),
    ("ua1-7.18.4-1", &["28-010"]),
    // Nearest: Form elements whose only kid is the widget.
    ("ua1-7.18.4-2", &["28-010"]),
    ("ua1-7.18.5-1", &["28-011"]),
    ("ua1-7.18.5-2", &["28-012"]),
    ("ua1-7.18.6.2-1", &["28-014"]),
    ("ua1-7.18.6.2-2", &["28-015"]),
    ("ua1-7.18.8-1", &["28-017"]),
    ("ua1-7.20-1", &["30-001"]),
    ("ua1-7.20-2", &["30-002"]),
    // 7.21: fonts.
    // 31-003 fails a CIDFont Supplement *less* than the CMap's; the rule follows ISO 14289-1 as
    // the veraPDF corpus reads it, which fails a CIDFont Supplement *greater* than the CMap's
    // (7.21.3.1-t01-pass-d and -fail-c). The condition is the same; the direction differs.
    ("ua1-7.21.3.1-1", &["31-001", "31-002", "31-003"]),
    ("ua1-7.21.3.2-1", &["31-004", "31-005"]),
    ("ua1-7.21.3.3-1", &["31-006"]),
    ("ua1-7.21.3.3-2", &["31-007"]),
    ("ua1-7.21.3.3-3", &["31-008"]),
    ("ua1-7.21.4.1-1", &["31-009"]),
    ("ua1-7.21.4.1-2", &["31-011"]),
    ("ua1-7.21.4.2-1", &["31-012", "31-013"]),
    ("ua1-7.21.4.2-2", &["31-014", "31-015"]),
    ("ua1-7.21.5-1", &["31-016"]),
    ("ua1-7.21.6-1", &["31-017"]),
    ("ua1-7.21.6-2", &["31-021", "31-022"]),
    ("ua1-7.21.6-3", &["31-024"]),
    ("ua1-7.21.6-4", &["31-025", "31-026"]),
    ("ua1-7.21.7-1", &["10-001", "31-027"]),
    ("ua1-7.21.7-2", &["31-028", "31-029"]),
    ("ua1-7.21.8-1", &["31-030"]),
];

/// The Matterhorn failure conditions a rule tests (empty if none or unknown).
pub fn for_rule(rule_id: &str) -> &'static [&'static str] {
    MAPPING
        .iter()
        .find(|(id, _)| *id == rule_id)
        .map_or(&[], |(_, fcs)| fcs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_has_every_failure_condition() {
        let fcs = failure_conditions();
        assert_eq!(fcs.len(), 137);
        assert_eq!(fcs.iter().filter(|f| f.how == How::Machine).count(), 87);
        assert_eq!(fcs.iter().filter(|f| f.how == How::Human).count(), 48);
        assert_eq!(fcs.iter().filter(|f| f.how == How::None).count(), 2);
        let mut ids: Vec<_> = fcs.iter().map(|f| f.id).collect();
        ids.dedup();
        assert_eq!(ids.len(), 137, "indices are sorted and unique");
        assert_eq!(failure_condition("06-002").unwrap().section, "UA1:5");
        assert_eq!(
            failure_condition("28-002").unwrap().see,
            ["28-010", "28-011", "28-017", "28-018"]
        );
    }

    #[test]
    fn mapping_covers_every_rule_exactly_once() {
        let catalogue: Vec<&str> = crate::catalogue().iter().map(|r| r.id).collect();
        for id in &catalogue {
            assert_eq!(
                MAPPING.iter().filter(|(r, _)| r == id).count(),
                1,
                "{id} must be mapped once"
            );
        }
        for (id, _) in MAPPING {
            assert!(
                catalogue.contains(id),
                "{id} is mapped but not in the catalogue"
            );
        }
    }

    #[test]
    fn mapping_only_uses_machine_failure_conditions() {
        // A rule may detect the machine-decidable cases of a human failure condition:
        // `Headers` pointing to IDs that do not exist leave a cell's header undetermined.
        const MACHINE_PART_OF_HUMAN: &[(&str, &str)] = &[("ua1-7.5-2", "15-005")];
        for (rule, fcs) in MAPPING {
            for fc in *fcs {
                let found = failure_condition(fc).unwrap_or_else(|| panic!("{rule}: unknown {fc}"));
                if !MACHINE_PART_OF_HUMAN.contains(&(rule, fc)) {
                    assert_eq!(
                        found.how,
                        How::Machine,
                        "{rule} maps to {fc}, which is not a machine check"
                    );
                }
            }
        }
    }

    #[test]
    fn report_coverage_of_machine_failure_conditions() {
        // Machine failure conditions no rule maps to yet. Keep this list in step with
        // MAPPING: it documents the gaps instead of hiding them.
        const NOT_COVERED: &[&str] = &[
            "09-007", "09-008", "17-003", "28-006", "28-018", "31-018", "31-019", "31-020",
            "31-023",
        ];
        let mapped: Vec<&str> = MAPPING
            .iter()
            .flat_map(|(_, fcs)| fcs.iter().copied())
            .collect();
        let uncovered: Vec<&str> = failure_conditions()
            .iter()
            .filter(|f| f.how == How::Machine && !mapped.contains(&f.id))
            .map(|f| f.id)
            .collect();
        assert_eq!(uncovered, NOT_COVERED);
    }
}
