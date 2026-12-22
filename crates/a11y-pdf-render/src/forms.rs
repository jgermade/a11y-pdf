//! Form controls: what they show, their state and their labels.
//!
//! Text fields, menus and buttons are boxes with text, styled by the user-agent style
//! sheet. Check boxes, radio buttons, sliders and color wells have no content in HTML:
//! they are replaced elements ([`ControlKind`]) drawn by the PDF output, unless the
//! document styles them itself (`appearance: none`).

use crate::acroform::FieldKind;
use crate::dom::{Document, Element, NodeId};
use crate::style::values::Rgba;

/// A control that is drawn, with its state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlKind {
    /// `<input type="checkbox">`.
    Checkbox {
        /// Whether it is checked.
        checked: bool,
    },
    /// `<input type="radio">`.
    Radio {
        /// Whether it is chosen.
        checked: bool,
    },
    /// `<input type="range">`.
    Range {
        /// The position of the thumb, in thousandths of the track.
        position: u16,
    },
    /// `<input type="color">`: red, green and blue.
    Color(u8, u8, u8),
}

impl ControlKind {
    /// The control of an `<input>`, when it is one of these.
    pub(crate) fn of(e: &Element) -> Option<Self> {
        let checked = e.attr("checked").is_some();
        match &*input_type(e)? {
            "checkbox" => Some(ControlKind::Checkbox { checked }),
            "radio" => Some(ControlKind::Radio { checked }),
            "range" => {
                let (min, max, value) = range(e);
                let position = if max > min {
                    (value - min) / (max - min) * 1000.0
                } else {
                    0.0
                };
                Some(ControlKind::Range {
                    position: position.round() as u16,
                })
            }
            "color" => {
                let c = color(e);
                Some(ControlKind::Color(c.r, c.g, c.b))
            }
            _ => None,
        }
    }

    /// Its size without any style, in CSS pixels.
    pub(crate) fn natural_size(self) -> (f32, f32) {
        match self {
            ControlKind::Checkbox { .. } | ControlKind::Radio { .. } => (13.0, 13.0),
            ControlKind::Range { .. } => (129.0, 16.0),
            ControlKind::Color(..) => (44.0, 23.0),
        }
    }

    /// Its state as text, in no particular language.
    pub(crate) fn text(self, e: &Element) -> String {
        match self {
            ControlKind::Checkbox { checked } => check_mark(checked).to_owned(),
            ControlKind::Radio { checked: true } => "\u{25C9}".to_owned(),
            ControlKind::Radio { checked: false } => "\u{25CB}".to_owned(),
            ControlKind::Range { .. } => range(e).2.to_string(),
            ControlKind::Color(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        }
    }
}

/// A piece of an outline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Segment {
    Move(f32, f32),
    Line(f32, f32),
    /// Two control points and the end.
    Curve([f32; 6]),
    Close,
}

/// The color of the lines of controls.
const LINE: Rgba = Rgba {
    r: 118,
    g: 118,
    b: 118,
    a: 1.0,
};

const WHITE: Rgba = Rgba {
    r: 255,
    g: 255,
    b: 255,
    a: 1.0,
};

/// The filled shapes a control is drawn with, in the area at `x`, `y` of size `w`, `h`.
/// Marks are dark on white, so that they are clear in print.
pub(crate) fn shapes(
    control: ControlKind,
    (x, y, w, h): (f32, f32, f32, f32),
    color: Rgba,
) -> Vec<(Vec<Segment>, Rgba)> {
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let side = w.min(h);
    // (The line is 1px of the 13px of a check box.)
    let line = side / 13.0;
    let mut out = Vec::new();
    match control {
        ControlKind::Checkbox { checked } => {
            let (left, top) = (cx - side / 2.0, cy - side / 2.0);
            let inner = side - 2.0 * line;
            out.push((rectangle(left, top, side, side), LINE));
            out.push((rectangle(left + line, top + line, inner, inner), WHITE));
            if checked {
                let at = |px: f32, py: f32| (left + px * side, top + py * side);
                let points = [
                    at(0.18, 0.54),
                    at(0.28, 0.44),
                    at(0.42, 0.58),
                    at(0.72, 0.22),
                    at(0.83, 0.31),
                    at(0.43, 0.79),
                ];
                out.push((polygon(&points), color));
            }
        }
        ControlKind::Radio { checked } => {
            out.push((circle(cx, cy, side / 2.0), LINE));
            out.push((circle(cx, cy, side / 2.0 - line), WHITE));
            if checked {
                out.push((circle(cx, cy, side * 0.27), color));
            }
        }
        ControlKind::Range { position } => {
            let radius = side / 2.0;
            let at = x + radius + (w - side) * f32::from(position) / 1000.0;
            out.push((rectangle(x, cy - side / 8.0, w, side / 4.0), LINE));
            out.push((circle(at, cy, radius), color));
        }
        ControlKind::Color(r, g, b) => {
            out.push((rectangle(x, y, w, h), Rgba { r, g, b, a: 1.0 }));
        }
    }
    out
}

fn polygon(points: &[(f32, f32)]) -> Vec<Segment> {
    let mut out: Vec<Segment> = points.iter().map(|p| Segment::Line(p.0, p.1)).collect();
    if let (Some(first), Some(p)) = (out.first_mut(), points.first()) {
        *first = Segment::Move(p.0, p.1);
    }
    out.push(Segment::Close);
    out
}

fn rectangle(x: f32, y: f32, w: f32, h: f32) -> Vec<Segment> {
    polygon(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)])
}

fn circle(cx: f32, cy: f32, r: f32) -> Vec<Segment> {
    // Four Bezier curves.
    let k = r * 0.552_284_8;
    vec![
        Segment::Move(cx + r, cy),
        Segment::Curve([cx + r, cy + k, cx + k, cy + r, cx, cy + r]),
        Segment::Curve([cx - k, cy + r, cx - r, cy + k, cx - r, cy]),
        Segment::Curve([cx - r, cy - k, cx - k, cy - r, cx, cy - r]),
        Segment::Curve([cx + k, cy - r, cx + r, cy - k, cx + r, cy]),
        Segment::Close,
    ]
}

/// A box with or without its check mark.
pub(crate) fn check_mark(checked: bool) -> &'static str {
    if checked { "\u{2611}" } else { "\u{2610}" }
}

/// The type of an `<input>`, in lower case; `None` for other elements.
fn input_type(e: &Element) -> Option<String> {
    e.is_html("input")
        .then(|| e.attr("type").unwrap_or("text").trim().to_ascii_lowercase())
}

/// The minimum, maximum and value of a slider (HTML, section 4.10.5.1.13).
fn range(e: &Element) -> (f32, f32, f32) {
    let number = |name: &str| {
        e.attr(name)
            .and_then(|v| v.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite())
    };
    let min = number("min").unwrap_or(0.0);
    let max = number("max").unwrap_or(100.0);
    let value = number("value").unwrap_or(min + (max - min) / 2.0);
    // (Not `clamp`, which panics when `max` is below `min`.)
    (min, max, value.min(max).max(min))
}

/// The color of a color well: `#rrggbb`, or else black.
fn color(e: &Element) -> Rgba {
    let value = e.attr("value").unwrap_or("").trim();
    let digits = value
        .strip_prefix('#')
        .filter(|d| d.len() == 6 && d.bytes().all(|b| b.is_ascii_hexdigit()));
    let rgb = digits
        .and_then(|d| u32::from_str_radix(d, 16).ok())
        .unwrap_or(0);
    let [_, r, g, b] = rgb.to_be_bytes();
    Rgba { r, g, b, a: 1.0 }
}

/// What an `<input>` that is a box shows, and whether it is only its placeholder.
pub(crate) fn input_text(e: &Element) -> (String, bool) {
    let value = e.attr("value").filter(|v| !v.is_empty());
    let text = match &*input_type(e).unwrap_or_default() {
        // The file is chosen by the reader.
        "file" => return (String::new(), false),
        "submit" => e.attr("value").unwrap_or("Submit").to_owned(),
        "reset" => e.attr("value").unwrap_or("Reset").to_owned(),
        "button" => value.unwrap_or("").to_owned(),
        // Its characters are not shown on screen, so they are not in the PDF either.
        "password" => "\u{2022}".repeat(value.unwrap_or("").chars().count()),
        _ => value.unwrap_or("").to_owned(),
    };
    if !text.is_empty() {
        return (text, false);
    }
    let placeholder = e.attr("placeholder").unwrap_or("");
    (placeholder.to_owned(), true)
}

/// Whether a `<select>` shows all its options, instead of the chosen one.
pub(crate) fn is_list_box(e: &Element) -> bool {
    e.is_html("select")
        && (e.attr("multiple").is_some()
            || e.attr("size")
                .and_then(|s| s.trim().parse::<u32>().ok())
                .is_some_and(|n| n > 1))
}

/// Whether the content of a control is centered in its height.
pub(crate) fn centers_content(e: &Element) -> bool {
    e.is_html("input") || e.is_html("button") || (e.is_html("select") && !is_list_box(e))
}

/// Whether the element is a control that needs a label.
pub(crate) fn needs_label(e: &Element) -> bool {
    match input_type(e) {
        // (An image button has alternative text, checked with the images.)
        Some(t) => !matches!(&*t, "hidden" | "image"),
        None => e.is_html("select") || e.is_html("textarea") || e.is_html("button"),
    }
}

fn words(s: &str) -> Option<String> {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    (!s.is_empty()).then_some(s)
}

/// The text of a label, without that of the controls inside it, and with the alternative
/// text of its images.
fn label_text(doc: &Document, label: NodeId) -> Option<String> {
    let mut text = String::new();
    let mut stack = vec![label];
    while let Some(n) = stack.pop() {
        if let Some(e) = doc.element(n) {
            if n != label && needs_label(e) {
                continue;
            }
            if e.is_html("img") {
                text.push_str(e.attr("alt").unwrap_or(""));
            }
            let children: Vec<NodeId> = doc.children(n).collect();
            stack.extend(children.into_iter().rev());
        } else {
            text.push_str(&doc.text_content(n));
        }
    }
    words(&text)
}

/// The accessible name of a control: `aria-labelledby`, `aria-label`, its `<label>`s, its
/// text for a button, `title` or `placeholder`, in this order (HTML-AAM, section 4.1).
pub(crate) fn name(doc: &Document, node: NodeId) -> Option<String> {
    let e = doc.element(node)?;
    let by_id = |id: &str| {
        doc.descendants(Document::ROOT)
            .find(|&n| doc.element(n).is_some_and(|e| e.attr("id") == Some(id)))
    };
    let labelled_by = || {
        let ids = e.attr("aria-labelledby")?;
        let texts: Vec<String> = ids
            .split_whitespace()
            .filter_map(|id| label_text(doc, by_id(id)?))
            .collect();
        words(&texts.join(" "))
    };
    let labels = || {
        let mut found = Vec::new();
        if let Some(id) = e.attr("id").filter(|id| !id.is_empty()) {
            found.extend(doc.descendants(Document::ROOT).filter(|&n| {
                doc.element(n)
                    .is_some_and(|l| l.is_html("label") && l.attr("for") == Some(id))
            }));
        }
        let mut parent = doc.node(node).parent;
        while let Some(p) = parent {
            // (A label with `for` belongs to that control only.)
            if doc
                .element(p)
                .is_some_and(|l| l.is_html("label") && l.attr("for").is_none())
            {
                found.push(p);
                break;
            }
            parent = doc.node(p).parent;
        }
        let texts: Vec<String> = found.iter().filter_map(|&l| label_text(doc, l)).collect();
        words(&texts.join(" "))
    };
    let own_text = || {
        if e.is_html("button") {
            return label_text(doc, node);
        }
        matches!(&*input_type(e)?, "submit" | "reset" | "button")
            .then(|| words(&input_text(e).0))
            .flatten()
    };
    let attr = |name: &str| words(e.attr(name)?);
    labelled_by()
        .or_else(|| attr("aria-label"))
        .or_else(labels)
        .or_else(own_text)
        .or_else(|| attr("title"))
        .or_else(|| attr("placeholder"))
}

/// A fillable field, for the control `node`: what it holds, and whether it is read-only
/// and required. `None` for controls without a field: buttons (there is nowhere to send
/// the form), disabled ones, and the types PDF does not have.
pub(crate) fn field(doc: &Document, node: NodeId) -> Option<(FieldKind, bool, bool)> {
    let e = doc.element(node)?;
    let has = |name: &str| e.attr(name).is_some();
    if has("disabled") || in_disabled_fieldset(doc, node) {
        return None;
    }
    let max_length = || e.attr("maxlength")?.trim().parse().ok();
    let kind = if e.is_html("textarea") {
        FieldKind::Text {
            value: doc.text_content(node).replace("\r\n", "\n"),
            multiline: true,
            password: false,
            max_length: max_length(),
        }
    } else if e.is_html("select") {
        let mut options = Vec::new();
        let mut selected = Vec::new();
        for n in doc.descendants(node) {
            let Some(o) = doc.element(n).filter(|o| o.is_html("option")) else {
                continue;
            };
            let text = words(&doc.text_content(n)).unwrap_or_default();
            if o.attr("selected").is_some() {
                selected.push(options.len());
            }
            options.push((o.attr("value").map_or(text.clone(), str::to_owned), text));
        }
        let multiple = has("multiple");
        let list = is_list_box(e);
        if !multiple && selected.len() > 1 {
            selected.drain(..selected.len() - 1);
        }
        if !list && selected.is_empty() && !options.is_empty() {
            selected.push(0);
        }
        FieldKind::Choice {
            options,
            selected,
            list,
            multiple,
        }
    } else {
        let value = e.attr("value").unwrap_or("").to_owned();
        match &*input_type(e)? {
            "checkbox" => FieldKind::Checkbox {
                value,
                checked: has("checked"),
            },
            "radio" => FieldKind::Radio {
                value,
                checked: has("checked"),
                group: e
                    .attr("name")
                    .filter(|n| !n.is_empty())
                    .map(|n| (ancestor(doc, node, "form"), n.to_owned())),
                group_label: ancestor(doc, node, "fieldset").and_then(|f| {
                    let legend = doc
                        .element_children(f)
                        .find(|&c| doc.element(c).is_some_and(|c| c.is_html("legend")))?;
                    label_text(doc, legend)
                }),
            },
            "submit" | "reset" | "button" | "image" | "range" | "color" | "file" | "hidden" => {
                return None;
            }
            kind => FieldKind::Text {
                // (Values are one line, and that of a password is not written.)
                value: if kind == "password" {
                    String::new()
                } else {
                    value.replace(['\r', '\n'], "")
                },
                multiline: false,
                password: kind == "password",
                max_length: max_length(),
            },
        }
    };
    Some((kind, has("readonly"), has("required")))
}

fn ancestor(doc: &Document, node: NodeId, local: &str) -> Option<NodeId> {
    let mut parent = doc.node(node).parent;
    while let Some(p) = parent {
        if doc.element(p).is_some_and(|e| e.is_html(local)) {
            return Some(p);
        }
        parent = doc.node(p).parent;
    }
    None
}

/// Whether a `<fieldset disabled>` around the control disables it. (Its legend does not
/// count, which is rare enough to leave out.)
fn in_disabled_fieldset(doc: &Document, node: NodeId) -> bool {
    let mut fieldset = ancestor(doc, node, "fieldset");
    while let Some(f) = fieldset {
        if doc.element(f).is_some_and(|e| e.attr("disabled").is_some()) {
            return true;
        }
        fieldset = ancestor(doc, f, "fieldset");
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(html: &str) -> (Document, NodeId) {
        let doc = Document::parse(html);
        let node = doc
            .descendants(Document::ROOT)
            .find(|&n| doc.element(n).is_some_and(needs_label))
            .expect("a control");
        (doc, node)
    }

    #[test]
    fn names() {
        for (html, expected) in [
            (
                "<label for=a>Your  name</label><input id=a>",
                Some("Your name"),
            ),
            (
                "<label><input type=checkbox> I agree</label>",
                Some("I agree"),
            ),
            (
                "<label>Size <select><option>Big</select></label>",
                Some("Size"),
            ),
            ("<label for=b>Other<input></label>", None),
            (
                "<b id=x>One</b><b id=y>Two</b><input aria-labelledby='x y'>",
                Some("One Two"),
            ),
            ("<input aria-label=Search placeholder=Find>", Some("Search")),
            ("<input placeholder=Find>", Some("Find")),
            ("<button><img alt=Send> now</button>", Some("Send now")),
            ("<input type=submit>", Some("Submit")),
            ("<input value=x>", None),
        ] {
            let (doc, node) = first(html);
            assert_eq!(name(&doc, node).as_deref(), expected, "{html}");
        }
    }

    #[test]
    fn states() {
        for (html, expected) in [
            ("<input type=CheckBox checked>", "\u{2611}"),
            ("<input type=radio>", "\u{25CB}"),
            ("<input type=range>", "50"),
            ("<input type=range min=2 max=4 value=2.5>", "2.5"),
            ("<input type=range min=9 max=1 value=5>", "9"),
            ("<input type=color value='#ff8000'>", "#ff8000"),
            ("<input type=color value=red>", "#000000"),
        ] {
            let (doc, node) = first(html);
            let e = doc.element(node).unwrap();
            assert_eq!(ControlKind::of(e).unwrap().text(e), expected, "{html}");
        }
    }

    #[test]
    fn text() {
        let shown = |html: &str| {
            let (doc, node) = first(html);
            input_text(doc.element(node).unwrap())
        };
        assert_eq!(shown("<input value=a placeholder=b>"), ("a".into(), false));
        assert_eq!(shown("<input value='' placeholder=b>"), ("b".into(), true));
        assert_eq!(
            shown("<input type=password value=abc>").0,
            "\u{2022}\u{2022}\u{2022}"
        );
        assert_eq!(shown("<input type=file value=x>").0, "");
    }
}
