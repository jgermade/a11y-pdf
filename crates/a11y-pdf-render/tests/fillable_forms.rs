//! Fillable form fields.
#![cfg(any(feature = "noto", feature = "dejavu"))]

use a11y_pdf_render::archival::PdfA;
use a11y_pdf_render::pdf::{RenderOptions, RenderOutput, render_html};

fn render_as(body: &str, pdf_a: Option<PdfA>) -> RenderOutput {
    let options = RenderOptions {
        fillable_forms: true,
        pdf_a,
        date: Some("2026-12-22".parse().unwrap()),
        ..RenderOptions::default()
    };
    let html = format!("<!doctype html><html lang=en><title>T</title>{body}");
    let out = render_html(&html, &options).expect("render");
    let again = render_html(&html, &options).expect("render");
    assert!(out.pdf == again.pdf, "the same input gives the same file");
    out
}

fn render(body: &str) -> RenderOutput {
    render_as(body, None)
}

fn count(out: &RenderOutput, text: &str) -> usize {
    out.pdf
        .windows(text.len())
        .filter(|w| *w == text.as_bytes())
        .count()
}

#[track_caller]
fn assert_has(out: &RenderOutput, text: &str) {
    assert!(count(out, text) > 0, "{text}");
}

#[track_caller]
fn assert_passes(out: &RenderOutput) {
    assert!(out.pdf_ua, "{:?}", out.accessibility);
    let doc = a11y_pdf_model::Document::load(out.pdf.clone()).expect("valid");
    let report = a11y_pdf_check::check(&doc);
    assert!(report.passed(), "{}", report.to_text());
}

const FORM: &str = "<form>
    <p><label for=n>Name</label> <input id=n name=person.name value='Ana (1)' required maxlength=20>
    <label>Notes <textarea name=notes readonly>One\nTwo</textarea></label>
    <label>Key <input type=password name=key value=secret></label>
    <label>Code <input name=code placeholder=08001></label></p>
    <p><label><input type=checkbox name=agree value='yes sir' checked> I agree</label>
    <label><input type=checkbox name=news> News</label></p>
    <fieldset><legend>Plan</legend>
    <label><input type=radio name=plan value=basic> Basic</label>
    <label><input type=radio name=plan value=pro checked> Pro</label></fieldset>
    <p><label>Size <select name=size><option value=s>Small<option value=l selected>Large</select></label>
    <label>Days <select name=days multiple><option selected>Mon<option>Tue<option selected>Wed</select></label>
    <button>Send</button></p></form>";

#[test]
fn controls_become_fields() {
    let out = render(FORM);
    assert_eq!(out.fields, 10);
    assert!(out.unfillable.is_empty(), "{:?}", out.unfillable);
    assert!(out.accessibility.is_empty(), "{:?}", out.accessibility);
    assert_passes(&out);
    assert_eq!(count(&out, "/Subtype/Widget"), 10);
    assert_eq!(count(&out, "a11y-pdf-field"), 0);
    for text in [
        // Periods separate the parts of a name.
        "/T(person_name)/TU(Name)/Ff 2",
        "/MaxLen 20",
        "/T(notes)/TU(Notes)/Ff 4097",
        "/T(key)/TU(Key)/Ff 8192",
        "/T(code)/TU<FEFF0043006F0064006500200028003000380030003000310029>",
        "/T(agree)/TU(I agree)/Ff 0/V/yes#20sir",
        "/T(news)/TU(News)/Ff 0/V/Off",
        "/FT/Btn/Ff 49152/T(plan)/TU(Plan)/V/pro",
        "/TU(Basic)",
        "/AS/Off",
        "/AS/pro",
        "/T(size)/TU(Size)/Ff 131072",
        "/Opt[[(s)(Small)][(l)(Large)]]",
        "/V(l)",
        "/V[(Mon)(Wed)]",
        "/I[0 2]",
    ] {
        assert_has(&out, text);
    }
    assert_eq!(count(&out, "secret"), 0);
    // One field for the group, and none for the button.
    assert_eq!(count(&out, "/T(plan)"), 1);
}

#[test]
fn fields_in_pdf_a() {
    for level in PdfA::ALL {
        let out = render_as(FORM, Some(level));
        assert_eq!(out.pdf_a, Some(level), "{:?}", out.archival_issues);
        assert_passes(&out);
    }
}

#[test]
fn fields_only_when_asked_for() {
    let html = format!("<!doctype html><html lang=en><title>T</title>{FORM}");
    let out = render_html(&html, &RenderOptions::default()).expect("render");
    assert_eq!((out.fields, count(&out, "/AcroForm")), (0, 0));
    // And only when there are any.
    let out = render("<p>Text <button>Go</button></p>");
    assert_eq!((out.fields, count(&out, "/AcroForm")), (0, 0));
    assert_passes(&out);
}

#[test]
fn controls_that_cannot_be_fields_are_drawn() {
    let out = render(
        "<p><label>A <input name=a value=Łódź></label>
         <label>B <input name=b disabled></label>
         <label>C <input name=c type=range></label></p>
         <fieldset disabled><label>D <input name=d></label></fieldset>
         <p style='transform: rotate(5deg)'><label>E <input name=e></label></p>",
    );
    assert_eq!(out.fields, 0);
    // Disabled controls, and those that are never fields, are as expected.
    assert_eq!(out.unfillable.len(), 2, "{:?}", out.unfillable);
    assert!(out.unfillable[0].starts_with("form field a: its text"));
    assert!(out.unfillable[1].starts_with("form field e: it is in rotated"));
    assert_passes(&out);
}

#[test]
fn names_and_values_are_not_shared_by_mistake() {
    let out = render(
        "<p><label>A <input name=x></label> <label>B <input name=x></label></p>
         <form><label><input type=radio name=r checked> One</label>
         <label><input type=radio name=r> Two</label></form>
         <form><label><input type=radio name=r> Three</label></form>",
    );
    assert_eq!(out.fields, 5);
    for text in [
        "/T(x)",
        "/T(x-2)",
        "/T(r)",
        "/T(r-2)",
        "/V/on/",
        "/AP<</N<</on-2 ",
    ] {
        assert_eq!(count(&out, text), 1, "{text}");
    }
    assert_passes(&out);
}

#[test]
fn links_and_attachments_are_not_taken_for_fields() {
    let out = render(
        "<link rel=attachment title=x download=a.txt
            href='data:text/plain,1 0 obj /Subtype/Link(a11y-pdf-field:0) endobj'>
         <p><a href='a11y-pdf-field:0'>A link</a> <label>A <input name=a></label></p>",
    );
    assert_eq!(out.fields, 1);
    assert_eq!(count(&out, "/Subtype/Widget"), 1);
    assert_has(&out, "/T(a)/TU(A)");
    assert_passes(&out);
}
