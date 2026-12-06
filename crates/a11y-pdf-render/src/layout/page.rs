//! Page boxes: `@page` size and margins (CSS Paged Media 3).

use crate::css::{Declaration, PageRule};
use crate::style::shorthands;
use crate::style::values::{LengthContext, length_percentage, parse_all};

/// CSS pixels per millimetre.
const PX_PER_MM: f32 = 96.0 / 25.4;

/// The size and margins of one page, in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageGeometry {
    /// Page width.
    pub width: f32,
    /// Page height.
    pub height: f32,
    /// Top margin.
    pub margin_top: f32,
    /// Right margin.
    pub margin_right: f32,
    /// Bottom margin.
    pub margin_bottom: f32,
    /// Left margin.
    pub margin_left: f32,
}

impl Default for PageGeometry {
    /// A4 with 2 cm margins, matching the default [`MediaContext`](crate::css::MediaContext).
    fn default() -> Self {
        let margin = 20.0 * PX_PER_MM;
        PageGeometry {
            width: 210.0 * PX_PER_MM,
            height: 297.0 * PX_PER_MM,
            margin_top: margin,
            margin_right: margin,
            margin_bottom: margin,
            margin_left: margin,
        }
    }
}

impl PageGeometry {
    /// Width of the page area.
    pub fn content_width(&self) -> f32 {
        (self.width - self.margin_left - self.margin_right).max(0.0)
    }

    /// Height of the page area.
    pub fn content_height(&self) -> f32 {
        (self.height - self.margin_top - self.margin_bottom).max(0.0)
    }
}

/// Which pages a page selector pseudo-class matches.
fn pseudo_matches(pseudo: &str, index: usize, blank: bool) -> bool {
    // The first page is a right page in left-to-right documents.
    match pseudo {
        "first" => index == 0,
        "right" | "recto" => index.is_multiple_of(2),
        "left" | "verso" => !index.is_multiple_of(2),
        "blank" => blank,
        _ => false,
    }
}

/// Page selector specificity per CSS Paged Media 3: (name, :first/:blank, :left/:right).
type Specificity = (u32, u32, u32);

/// The specificity of the most specific selector of a rule that matches the page;
/// `name` is the page's name (the `page` property of its content), if any.
pub(super) fn rule_applies(
    rule: &PageRule,
    index: usize,
    blank: bool,
    name: Option<&str>,
) -> Option<Specificity> {
    if rule.selectors.is_empty() {
        return Some((0, 0, 0));
    }
    rule.selectors
        .iter()
        .filter(|s| s.name.is_none() || s.name.as_deref() == name)
        .filter(|s| {
            s.pseudo_classes
                .iter()
                .all(|p| pseudo_matches(p, index, blank))
        })
        .map(|s| {
            let count = |names: &[&str]| {
                s.pseudo_classes
                    .iter()
                    .filter(|p| names.contains(&p.as_str()))
                    .count() as u32
            };
            (
                u32::from(s.name.is_some()),
                count(&["first", "blank"]),
                count(&["left", "right", "recto", "verso"]),
            )
        })
        .max()
}

/// The geometry of an unnamed page `index` (0-based) from the `@page` rules, in
/// cascade order.
pub fn page_geometry(rules: &[PageRule], index: usize, blank: bool) -> PageGeometry {
    page_geometry_named(rules, index, blank, None)
}

/// The geometry of page `index` (0-based) named `name` from the `@page` rules, in
/// cascade order.
pub fn page_geometry_named(
    rules: &[PageRule],
    index: usize,
    blank: bool,
    name: Option<&str>,
) -> PageGeometry {
    let mut matching: Vec<(bool, Specificity, usize, &Declaration)> = Vec::new();
    for (order, rule) in rules.iter().enumerate() {
        if let Some(spec) = rule_applies(rule, index, blank, name) {
            for d in &rule.declarations {
                matching.push((d.important, spec, order, d));
            }
        }
    }
    matching.sort_by_key(|(important, spec, order, _)| (*important, *spec, *order));

    let mut geometry = PageGeometry::default();
    let mut margins: [Option<String>; 4] = Default::default();
    for (_, _, _, d) in matching {
        let name = d.name.to_ascii_lowercase();
        if name == "size" {
            if let Some((w, h)) = parse_size(&d.value) {
                geometry.width = w;
                geometry.height = h;
            }
            continue;
        }
        let expanded =
            shorthands::expand(&name, &d.value).unwrap_or_else(|| vec![(name, d.value.clone())]);
        for (longhand, value) in expanded {
            let side = match longhand.as_str() {
                "margin-top" => 0,
                "margin-right" => 1,
                "margin-bottom" => 2,
                "margin-left" => 3,
                _ => continue,
            };
            margins[side] = Some(value);
        }
    }
    let ctx = LengthContext {
        em: 16.0,
        rem: 16.0,
        vw: geometry.width,
        vh: geometry.height,
    };
    let resolve = |value: &Option<String>, reference: f32, default: f32| {
        value
            .as_deref()
            .and_then(|v| parse_all(v, |p| length_percentage(p, &ctx)))
            .map_or(default, |l| l.resolve(reference))
    };
    let m = geometry.margin_top;
    geometry.margin_top = resolve(&margins[0], geometry.height, m);
    geometry.margin_right = resolve(&margins[1], geometry.width, m);
    geometry.margin_bottom = resolve(&margins[2], geometry.height, m);
    geometry.margin_left = resolve(&margins[3], geometry.width, m);
    geometry
}

/// The `page` counter of each page (CSS Paged Media 3, section 4.5; CSS Lists 3).
///
/// `pages` gives the name and whether it is blank of each page; `element_values` the
/// `counter-reset: page N` / `counter-set: page N` of elements, by the page where the
/// element starts. For each page, the `counter-reset`, `counter-increment` and
/// `counter-set` descriptors of the matching `@page` rules apply in that order (the counter
/// is incremented by 1 when no rule increments it); then an element starting on the page
/// sets the number shown on it (as Prince does: `counter-reset: page 1` on a chapter
/// numbers its first page 1). Every page counts, blank ones included.
pub fn page_numbers(
    rules: &[PageRule],
    pages: &[(Option<String>, bool)],
    element_values: &std::collections::HashMap<usize, i32>,
) -> Vec<i32> {
    let mut counter: i32 = 0;
    let mut out = Vec::with_capacity(pages.len());
    for (index, (name, blank)) in pages.iter().enumerate() {
        let value = |property: &str| page_counter(rules, index, *blank, name.as_deref(), property);
        if let Some(v) = value("counter-reset") {
            counter = v;
        }
        counter = counter.saturating_add(value("counter-increment").unwrap_or(1));
        if let Some(v) = value("counter-set") {
            counter = v;
        }
        if let Some(&v) = element_values.get(&index) {
            counter = v;
        }
        out.push(counter);
    }
    out
}

/// The value the cascaded `property` (`counter-reset`, `counter-increment` or
/// `counter-set`) of the `@page` rules matching a page gives the `page` counter, if it
/// names it.
fn page_counter(
    rules: &[PageRule],
    index: usize,
    blank: bool,
    name: Option<&str>,
    property: &str,
) -> Option<i32> {
    let mut best: Option<((bool, Specificity, usize), &Declaration)> = None;
    for (order, rule) in rules.iter().enumerate() {
        let Some(spec) = rule_applies(rule, index, blank, name) else {
            continue;
        };
        for d in &rule.declarations {
            if !d.name.eq_ignore_ascii_case(property) {
                continue;
            }
            let key = (d.important, spec, order);
            if best.as_ref().is_none_or(|(k, _)| key >= *k) {
                best = Some((key, d));
            }
        }
    }
    let (_, d) = best?;
    let mut style = crate::style::ComputedStyle::initial();
    let ctx = crate::style::properties::ComputeContext {
        lengths: LengthContext {
            em: 16.0,
            rem: 16.0,
            vw: 0.0,
            vh: 0.0,
        },
        parent_font_size: 16.0,
        parent_font_weight: 400,
        color: style.color,
    };
    if style.set_property(property, &d.value, &ctx) != Some(true) {
        return None;
    }
    let list = match property {
        "counter-reset" => &style.counter_reset,
        "counter-increment" => &style.counter_increment,
        _ => &style.counter_set,
    };
    list.iter()
        .rev()
        .find(|(n, _)| n == "page")
        .map(|&(_, v)| v)
}

/// The `size` descriptor: `auto`, a page size name, one or two lengths, and an
/// orientation.
fn parse_size(value: &str) -> Option<(f32, f32)> {
    let ctx = LengthContext {
        em: 16.0,
        rem: 16.0,
        vw: 0.0,
        vh: 0.0,
    };
    let mut lengths = Vec::new();
    let mut named = None;
    let mut orientation = None;
    for part in value.split_whitespace() {
        let lower = part.to_ascii_lowercase();
        if let Some(size) = named_size(&lower) {
            named = Some(size);
        } else if lower == "portrait" || lower == "landscape" {
            orientation = Some(lower);
        } else if lower == "auto" {
            named = Some(named_size("a4")?);
        } else {
            let l = parse_all(part, |p| length_percentage(p, &ctx))?;
            if l.has_percentage() || l.px <= 0.0 {
                return None;
            }
            lengths.push(l.px);
        }
    }
    let (w, h) = match (lengths.as_slice(), named) {
        ([], Some(size)) => size,
        ([], None) => named_size("a4")?,
        ([s], None) => (*s, *s),
        ([w, h], None) => (*w, *h),
        _ => return None,
    };
    Some(match orientation.as_deref() {
        Some("landscape") => (w.max(h), w.min(h)),
        Some(_) => (w.min(h), w.max(h)),
        None => (w, h),
    })
}

/// Page size names (portrait width and height in pixels).
fn named_size(name: &str) -> Option<(f32, f32)> {
    let mm = |w: f32, h: f32| Some((w * PX_PER_MM, h * PX_PER_MM));
    let inch = |w: f32, h: f32| Some((w * 96.0, h * 96.0));
    match name {
        "a5" => mm(148.0, 210.0),
        "a4" => mm(210.0, 297.0),
        "a3" => mm(297.0, 420.0),
        "b5" => mm(176.0, 250.0),
        "b4" => mm(250.0, 353.0),
        "jis-b5" => mm(182.0, 257.0),
        "jis-b4" => mm(257.0, 364.0),
        "letter" => inch(8.5, 11.0),
        "legal" => inch(8.5, 14.0),
        "ledger" => inch(11.0, 17.0),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::{MediaContext, Stylesheet};

    fn pages(css: &str) -> Vec<PageRule> {
        Stylesheet::parse(css, &MediaContext::default()).page_rules
    }

    #[test]
    fn sizes_and_margins() {
        let g = page_geometry(&[], 0, false);
        assert!((g.width - 793.7).abs() < 0.1 && (g.height - 1122.5).abs() < 0.1);
        let rules = pages(
            "@page { size: letter landscape; margin: 1in 10% }
             @page :first { margin-top: 2in }
             @page :left { margin-left: 0 }",
        );
        let first = page_geometry(&rules, 0, false);
        assert_eq!((first.width, first.height), (1056.0, 816.0));
        assert_eq!(first.margin_top, 192.0);
        assert!((first.margin_left - 105.6).abs() < 0.01);
        let second = page_geometry(&rules, 1, false);
        assert_eq!(second.margin_top, 96.0);
        assert_eq!(second.margin_left, 0.0);
        assert!((page_geometry(&rules, 2, false).margin_left - 105.6).abs() < 0.01);
        let rules = pages("@page { size: 100px 200px } @page { size: a5 landscape }");
        let g = page_geometry(&rules, 0, false);
        assert!((g.width - 793.7).abs() < 0.1 && (g.height - 559.4).abs() < 0.1);
        assert_eq!(parse_size("100px"), Some((100.0, 100.0)));
        assert_eq!(parse_size("10%"), None);
    }
}
