//! Annotation and form rules (ISO 14289-1, 7.18).

use a11y_pdf_model::{Annotation, StructKid};

use super::{Context, Rule, Sink, rule};
use crate::report::Finding;

pub(super) fn rules() -> Vec<Rule> {
    vec![
        rule!(
            "7.18.1",
            1,
            "Annotations other than Widget, PrinterMark and Link are inside an Annot structure element.",
            in_annot
        ),
        rule!(
            "7.18.1",
            2,
            "Annotations other than widgets have Contents or an Alt on their structure element.",
            annot_description
        ),
        rule!(
            "7.18.1",
            3,
            "Form fields have TU, or their widgets have an Alt on their structure element.",
            field_description
        ),
        rule!(
            "7.18.2",
            1,
            "There are no visible TrapNet annotations.",
            trapnet
        ),
        rule!(
            "7.18.4",
            1,
            "Widget annotations are inside a Form structure element.",
            widget_in_form
        ),
        rule!(
            "7.18.4",
            2,
            "A Form structure element without a PrintField Role has exactly one kid: the widget's object reference.",
            form_kid
        ),
        rule!(
            "7.18.5",
            1,
            "Link annotations are inside a Link structure element.",
            link_in_link
        ),
        rule!(
            "7.18.5",
            2,
            "Link annotations have Contents.",
            link_contents
        ),
        rule!(
            "7.18.8",
            1,
            "PrinterMark annotations are not part of the structure tree.",
            printer_mark
        ),
    ]
}

/// Visible annotations: not hidden and not entirely outside the crop box.
fn visible<'a>(c: &'a Context<'_>) -> impl Iterator<Item = &'a Annotation> {
    c.annotations
        .iter()
        .filter(|a| !a.is_hidden() && !a.outside_crop_box)
}

/// Annotations that need their own tagging and description. A Popup only displays the text
/// of its parent markup annotation, which carries the description.
fn described<'a>(c: &'a Context<'_>) -> impl Iterator<Item = &'a Annotation> {
    visible(c).filter(|a| !a.is("Popup"))
}

fn label(a: &Annotation) -> String {
    format!("{} annotation", a.subtype.as_deref().unwrap_or("untyped"))
}

fn finding(a: &Annotation, message: String) -> Finding {
    Finding::new(format!("{}: {message}", label(a)))
        .object(a.obj)
        .page(a.page)
}

fn parent_type<'c>(c: &'c Context<'_>, a: &Annotation) -> Option<&'c str> {
    let tree = c.tree.as_ref()?;
    let e = tree.elem(c.annotation_parent(a)?);
    Some(e.standard_type.as_deref().unwrap_or(&e.raw_type))
}

fn parent_alt<'c>(c: &'c Context<'_>, a: &Annotation) -> Option<&'c str> {
    let tree = c.tree.as_ref()?;
    tree.elem(c.annotation_parent(a)?)
        .alt
        .as_deref()
        .filter(|s| !s.is_empty())
}

fn nested_in(c: &Context<'_>, s: &mut Sink, a: &Annotation, ty: &str) {
    let parent = parent_type(c, a);
    s.check(parent == Some(ty), || {
        finding(
            a,
            match parent {
                None => format!("not inside any structure element (expected {ty})"),
                Some(p) => format!("inside {p}, expected {ty}"),
            },
        )
    });
}

fn in_annot(c: &Context<'_>, s: &mut Sink) {
    for a in described(c).filter(|a| !a.is("Widget") && !a.is("PrinterMark") && !a.is("Link")) {
        nested_in(c, s, a, "Annot");
    }
}

fn annot_description(c: &Context<'_>, s: &mut Sink) {
    for a in described(c).filter(|a| !a.is("Widget")) {
        let contents = a.contents.as_ref().is_some_and(|t| !t.value.is_empty());
        s.check(contents || parent_alt(c, a).is_some(), || {
            finding(
                a,
                "no Contents and no Alt on its structure element".to_string(),
            )
        });
    }
}

fn field_description(c: &Context<'_>, s: &mut Sink) {
    for a in visible(c).filter(|a| a.is("Widget")) {
        let Some(field) = &a.field else { continue };
        let tu = field.tu.as_ref().is_some_and(|t| !t.value.is_empty());
        s.check(tu || parent_alt(c, a).is_some(), || {
            let name = field.name.as_deref().unwrap_or("unnamed");
            finding(
                a,
                format!("form field \"{name}\" has no TU and its widget no Alt"),
            )
        });
    }
}

fn trapnet(c: &Context<'_>, s: &mut Sink) {
    for a in visible(c).filter(|a| a.is("TrapNet")) {
        s.check(false, || {
            finding(a, "TrapNet annotations are not allowed".to_string())
        });
    }
}

fn widget_in_form(c: &Context<'_>, s: &mut Sink) {
    for a in visible(c).filter(|a| a.is("Widget")) {
        nested_in(c, s, a, "Form");
    }
}

fn form_kid(c: &Context<'_>, s: &mut Sink) {
    let Some(tree) = &c.tree else { return };
    for (i, e) in tree.elements.iter().enumerate() {
        if e.standard_type.as_deref() != Some("Form") {
            continue;
        }
        let one_objr = e.kids.len() == 1 && matches!(e.kids[0], StructKid::Object { .. });
        s.check(e.print_field_role.is_some() || one_objr, || {
            Finding::new(format!(
                "Form has no PrintField Role and {} kids instead of a single object reference",
                e.kids.len()
            ))
            .object(e.obj)
            .path(tree.path(a11y_pdf_model::ElemId(i)))
        });
    }
}

fn link_in_link(c: &Context<'_>, s: &mut Sink) {
    for a in visible(c).filter(|a| a.is("Link")) {
        nested_in(c, s, a, "Link");
    }
}

fn link_contents(c: &Context<'_>, s: &mut Sink) {
    for a in visible(c).filter(|a| a.is("Link")) {
        let ok = a.contents.as_ref().is_some_and(|t| !t.value.is_empty());
        s.check(ok, || {
            finding(a, "no Contents (alternate description)".to_string())
        });
    }
}

fn printer_mark(c: &Context<'_>, s: &mut Sink) {
    for a in visible(c).filter(|a| a.is("PrinterMark")) {
        s.check(c.annotation_parent(a).is_none(), || {
            finding(
                a,
                "is part of the structure tree; it must be an artifact".to_string(),
            )
        });
    }
}
