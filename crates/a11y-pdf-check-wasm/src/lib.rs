//! The WebAssembly module of the @a11y-pdf/checker package (`packages/checker`).
//!
//! Built for `wasm32-unknown-unknown`, with plain exports and no imports: the host
//! allocates a buffer, writes the PDF into it, calls `a11y_check` and reads the JSON
//! answer. The host makes a new instance for each document, so nothing is ever freed.
//!
//! The exports are empty on other targets; [`check`] is shared with the tests.

#[cfg(target_arch = "wasm32")]
mod wasm;

use a11y_pdf_check::{Report, ReportDiagnostic, Standard, check_against, declared_standard};
use a11y_pdf_model::{Document, LoadErrorKind};
use serde::Serialize;

#[derive(Serialize)]
struct Checked {
    passed: bool,
    #[serde(flatten)]
    report: Report,
}

#[derive(Serialize)]
struct Unreadable {
    code: &'static str,
    error: String,
    diagnostics: Vec<ReportDiagnostic>,
}

/// Checks a PDF against `standard`, or against the one it declares. Gives the report as
/// JSON (that of `a11y-pdf check --format json`, with `passed`), or, for a file that cannot
/// be read, a JSON object with `code`, `error` and `diagnostics`.
pub fn check(pdf: Vec<u8>, standard: Option<Standard>) -> Result<String, String> {
    let doc = Document::load(pdf).map_err(|e| {
        json(&Unreadable {
            code: match e.kind {
                LoadErrorKind::PasswordProtected => "password-protected",
                LoadErrorKind::Encryption => "encryption",
                LoadErrorKind::Invalid => "invalid",
            },
            error: e.to_string(),
            diagnostics: e
                .syntax
                .diagnostics
                .iter()
                .map(|d| ReportDiagnostic {
                    code: d.code.id(),
                    severity: d.code.severity(),
                    message: d.message.clone(),
                    offset: d.offset,
                    object: d.object,
                })
                .collect(),
        })
    })?;
    let report = check_against(&doc, standard.unwrap_or_else(|| declared_standard(&doc)));
    Ok(json(&Checked {
        passed: report.passed(),
        report,
    }))
}

fn json(value: &impl Serialize) -> String {
    serde_json::to_string(value).expect("reports serialize")
}

#[cfg(test)]
mod tests {
    use super::*;
    use a11y_pdf_testkit::{XrefStyle, tagged_document};

    #[test]
    fn reports_as_json() {
        let pdf = tagged_document(XrefStyle::Table);
        let doc = Document::load(pdf.clone()).unwrap();
        for (standard, name) in [
            (None, "PDF/UA-1"),
            (Some(Standard::Ua1), "PDF/UA-1"),
            (Some(Standard::Ua2), "PDF/UA-2"),
        ] {
            let report = check_against(&doc, standard.unwrap_or(Standard::Ua1));
            let mut got: serde_json::Value =
                serde_json::from_str(&check(pdf.clone(), standard).unwrap()).unwrap();
            assert_eq!(got["standard"], name);
            let passed = got.as_object_mut().unwrap().remove("passed").unwrap();
            assert_eq!(passed, report.passed());
            assert_eq!(got, serde_json::to_value(&report).unwrap());
        }
    }

    #[test]
    fn says_why_a_file_cannot_be_read() {
        let error = check(b"not a PDF".to_vec(), None).unwrap_err();
        let error: serde_json::Value = serde_json::from_str(&error).unwrap();
        assert_eq!(error["code"], "invalid");
        assert!(error["error"].as_str().unwrap().contains("not a readable"));
        assert!(error["diagnostics"].is_array());
    }
}
