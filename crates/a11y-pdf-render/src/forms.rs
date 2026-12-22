//! Form controls: what they show, their state and their labels.
//!
//! Text fields, menus and buttons are boxes with text, styled by the user-agent style
//! sheet. Check boxes, radio buttons, sliders and color wells have no content in HTML:
//! they are replaced elements ([`ControlKind`]) drawn by the PDF output, unless the
//! document styles them itself (`appearance: none`).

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
