//! Page boxes: `@page` size and margins (CSS Paged Media 3).

use crate::css::{Declaration, PageRule};
use crate::style::ComputedStyle;
use crate::style::properties::{BorderStyle, ComputeContext, Visibility};
use crate::style::shorthands;
use crate::style::values::{
    LengthContext, LengthPercentageAuto, Rgba, length_percentage, parse_all,
};

/// CSS pixels per millimetre.
const PX_PER_MM: f32 = 96.0 / 25.4;

/// A side of the page box's border: width, style and color.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageBorder {
    /// Width (0 when the style is `none` or `hidden`).
    pub width: f32,
    /// Style.
    pub style: BorderStyle,
    /// Color.
    pub color: Rgba,
}

impl Default for PageBorder {
    fn default() -> Self {
        PageBorder {
            width: 0.0,
            style: BorderStyle::None,
            color: Rgba::TRANSPARENT,
        }
    }
}

/// The footnote area of a page (`@footnote`, CSS GCPM 3, section 2.4): what lies above
/// the notes (its top margin, border and padding) and how high it may grow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FootnoteArea {
    /// Top margin: space between the page content and the area.
    pub margin_top: f32,
    /// Top border: the footnote separator.
    pub border_top: PageBorder,
    /// Top padding.
    pub padding_top: f32,
    /// Background of the area (its border box).
    pub background: Rgba,
    /// `max-height` of the area (its border box), if any: notes beyond it wait for the
    /// next page.
    pub max_height: Option<f32>,
}

impl Default for FootnoteArea {
    fn default() -> Self {
        FootnoteArea {
            margin_top: 0.0,
            border_top: PageBorder::default(),
            padding_top: 0.0,
            background: Rgba::TRANSPARENT,
            max_height: None,
        }
    }
}

impl FootnoteArea {
    /// Height above the notes: top margin, border and padding.
    pub fn head(&self) -> f32 {
        self.margin_top + self.border_top.width + self.padding_top
    }
}

/// The size, margins and decoration of one page box, in CSS pixels.
#[derive(Debug, Clone, PartialEq)]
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
    /// Border of the page box: top, right, bottom, left.
    pub border: [PageBorder; 4],
    /// Padding of the page box: top, right, bottom, left.
    pub padding: [f32; 4],
    /// The outline around the page box (its border box) and its offset.
    pub outline: Option<(PageBorder, f32)>,
    /// Background color of the page box (painted over the whole page).
    pub background: Rgba,
    /// Background image of the page box (positioned in, and painted over, the whole page).
    pub background_image: Option<crate::style::properties::BackgroundLayer>,
    /// Whether the page box's own background and border are painted (`visibility`).
    pub visible: bool,
    /// `page-orientation`: a clockwise quarter turn of the page on the sheet, in
    /// degrees (0, 90 or 270).
    pub rotation: u16,
    /// The footnote area.
    pub footnote: FootnoteArea,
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
            border: [PageBorder::default(); 4],
            padding: [0.0; 4],
            outline: None,
            background: Rgba::TRANSPARENT,
            background_image: None,
            visible: true,
            rotation: 0,
            footnote: FootnoteArea::default(),
        }
    }
}

impl PageGeometry {
    /// Left edge of the page area: inside the margin, border and padding.
    pub fn area_left(&self) -> f32 {
        self.margin_left + self.border[3].width + self.padding[3]
    }

    /// Top edge of the page area.
    pub fn area_top(&self) -> f32 {
        self.margin_top + self.border[0].width + self.padding[0]
    }

    /// Width of the page area.
    pub fn content_width(&self) -> f32 {
        (self.width - self.area_left() - self.margin_right - self.border[1].width - self.padding[1])
            .max(0.0)
    }

    /// Height of the page area.
    pub fn content_height(&self) -> f32 {
        (self.height
            - self.area_top()
            - self.margin_bottom
            - self.border[2].width
            - self.padding[2])
            .max(0.0)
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

/// The cascade rank of a page rule after importance: its layer ([`PageRule::layer_key`])
/// and its specificity.
type Rank = (i64, Specificity);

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
    page_context(rules, index, blank, name, None).0
}

/// The geometry of a page and the computed style of its page context, which inherits
/// from `root`, the root element's style (CSS Paged Media 3, section 3.3), or from the
/// initial values without one.
pub fn page_context(
    rules: &[PageRule],
    index: usize,
    blank: bool,
    name: Option<&str>,
    root: Option<&ComputedStyle>,
) -> (PageGeometry, ComputedStyle) {
    let mut matching: Vec<(bool, Rank, usize, &Declaration)> = Vec::new();
    for (order, rule) in rules.iter().enumerate() {
        if let Some(spec) = rule_applies(rule, index, blank, name) {
            for d in &rule.declarations {
                matching.push((d.important, (rule.layer_key(d.important), spec), order, d));
            }
        }
    }
    matching.sort_by_key(|(important, spec, order, _)| (*important, *spec, *order));

    let mut geometry = PageGeometry::default();
    let mut margins: [Option<String>; 4] = Default::default();
    // The other properties of the page context, computed as for an element.
    let initial = ComputedStyle::initial();
    let parent = root.unwrap_or(&initial);
    let mut style = ComputedStyle::inherit_from(parent);
    let mut ctx = ComputeContext {
        lengths: LengthContext {
            em: parent.font_size,
            rem: parent.font_size,
            vw: geometry.width,
            vh: geometry.height,
        },
        parent_font_size: parent.font_size,
        parent_font_weight: parent.font_weight,
        color: parent.color,
    };
    let mut longhands = Vec::new();
    // Cascade positions of the last `size`, `width` and `height`: the later of `size`
    // and `width`/`height` sizes the page.
    let (mut size_at, mut width_at, mut height_at) = (None, None, None);
    for (at, (_, _, _, d)) in matching.into_iter().enumerate() {
        let name = d.name.to_ascii_lowercase();
        if name == "size" {
            if let Some((w, h)) = parse_size(&d.value, (geometry.width, geometry.height)) {
                geometry.width = w;
                geometry.height = h;
                size_at = (!d.value.trim().eq_ignore_ascii_case("auto")).then_some(at);
            }
            continue;
        }
        if name == "page-orientation" {
            match d.value.trim().to_ascii_lowercase().as_str() {
                "upright" => geometry.rotation = 0,
                "rotate-right" => geometry.rotation = 90,
                "rotate-left" => geometry.rotation = 270,
                _ => {}
            }
            continue;
        }
        match name.as_str() {
            "width" => width_at = Some(at),
            "height" => height_at = Some(at),
            _ => {}
        }
        let expanded =
            shorthands::expand(&name, &d.value).unwrap_or_else(|| vec![(name, d.value.clone())]);
        for (longhand, value) in expanded {
            let side = match longhand.as_str() {
                "margin-top" => 0,
                "margin-right" => 1,
                "margin-bottom" => 2,
                "margin-left" => 3,
                _ => {
                    longhands.push((longhand, value));
                    continue;
                }
            };
            margins[side] = Some(value);
        }
    }
    // The font first: `em` in the other properties refers to it.
    let apply = |style: &mut ComputedStyle, name: &str, value: &str, ctx: &ComputeContext| {
        if shorthands::is_global_keyword(value) {
            let inherits = match value.trim().to_ascii_lowercase().as_str() {
                "inherit" => true,
                "initial" => false,
                _ => crate::style::properties::is_inherited(name).unwrap_or(false),
            };
            style.copy_property(name, if inherits { parent } else { &initial });
        } else {
            style.set_property(name, value, ctx);
        }
    };
    for (name, value) in &longhands {
        if name.starts_with("font") {
            apply(&mut style, name, value, &ctx);
        }
    }
    ctx.lengths.em = style.font_size;
    for (name, value) in &longhands {
        if name == "color" {
            apply(&mut style, name, value, &ctx);
        }
    }
    ctx.color = style.color;
    for (name, value) in &longhands {
        if !name.starts_with("font") && name != "color" {
            apply(&mut style, name, value, &ctx);
        }
    }
    let ctx = LengthContext {
        em: style.font_size,
        rem: parent.font_size,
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
    let auto = |i: usize| {
        margins[i]
            .as_deref()
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("auto"))
    };
    let autos = [auto(0), auto(1), auto(2), auto(3)];
    // (`auto` margins are 0 until the page area is centered below.)
    let margins = margins.map(|v| {
        v.map(|v| {
            if v.trim().eq_ignore_ascii_case("auto") {
                "0".to_owned()
            } else {
                v
            }
        })
    });
    // `inherit` takes the root element's margin.
    let inherited = [
        &parent.margin_top,
        &parent.margin_right,
        &parent.margin_bottom,
        &parent.margin_left,
    ];
    let resolve = |i: usize, reference: f32| match margins[i].as_deref() {
        Some(v) if v.trim().eq_ignore_ascii_case("inherit") => {
            super::lpa(inherited[i], reference).unwrap_or(0.0)
        }
        _ => resolve(&margins[i], reference, m),
    };
    geometry.margin_top = resolve(0, geometry.height);
    geometry.margin_right = resolve(1, geometry.width);
    geometry.margin_bottom = resolve(2, geometry.height);
    geometry.margin_left = resolve(3, geometry.width);

    let widths = super::border_widths(&style);
    let side = |width: f32, style_: BorderStyle, color: Option<Rgba>| PageBorder {
        width,
        style: style_,
        color: color.unwrap_or(style.color),
    };
    geometry.border = [
        side(widths.top, style.border_top_style, style.border_top_color),
        side(
            widths.right,
            style.border_right_style,
            style.border_right_color,
        ),
        side(
            widths.bottom,
            style.border_bottom_style,
            style.border_bottom_color,
        ),
        side(
            widths.left,
            style.border_left_style,
            style.border_left_color,
        ),
    ];
    // Vertical percentages refer to the page height, as for the page margins.
    let padding = super::paddings(&style, geometry.width);
    geometry.padding = [
        style.padding_top.resolve(geometry.height),
        padding.right,
        style.padding_bottom.resolve(geometry.height),
        padding.left,
    ];
    geometry.outline = Some((
        side(
            style.outline_width,
            style.outline_style,
            style.outline_color,
        ),
        style.outline_offset,
    ))
    .filter(|(o, _)| !matches!(o.style, BorderStyle::None | BorderStyle::Hidden));
    geometry.background = style.background_color;
    geometry.background_image = style.background_layer();
    geometry.visible = style.visibility == Visibility::Visible;
    // `width` and `height` give the page area (as in Chromium) unless a `size` comes
    // after them: the page is then the area with its padding, border and margins.
    {
        let after_size = |at: Option<usize>| at.is_some_and(|a| size_at.is_none_or(|s| a > s));
        // (Percentages refer to the page size.)
        let fixed = |v: &LengthPercentageAuto, reference: f32| match v {
            LengthPercentageAuto::Value(l) => Some(l.resolve(reference)).filter(|v| *v >= 0.0),
            _ => None,
        };
        let w = fixed(&style.width, geometry.width).filter(|_| width_at.is_some());
        let h = fixed(&style.height, geometry.height).filter(|_| height_at.is_some());
        // With a page size, `auto` margins center a page area of a given size in it.
        if size_at.is_some()
            && let Some(w) = w
            && (autos[1] || autos[3])
        {
            let free = geometry.width
                - w
                - geometry.border[1].width
                - geometry.border[3].width
                - geometry.padding[1]
                - geometry.padding[3]
                - if autos[1] { 0.0 } else { geometry.margin_right }
                - if autos[3] { 0.0 } else { geometry.margin_left };
            let share = free / if autos[1] && autos[3] { 2.0 } else { 1.0 };
            if autos[1] {
                geometry.margin_right = share;
            }
            if autos[3] {
                geometry.margin_left = share;
            }
        } else if after_size(width_at)
            && let Some(w) = w
        {
            geometry.width = geometry.margin_left
                + geometry.margin_right
                + geometry.border[1].width
                + geometry.border[3].width
                + geometry.padding[1]
                + geometry.padding[3]
                + w;
        }
        if size_at.is_some()
            && let Some(h) = h
            && (autos[0] || autos[2])
        {
            let free = geometry.height
                - h
                - geometry.border[0].width
                - geometry.border[2].width
                - geometry.padding[0]
                - geometry.padding[2]
                - if autos[0] { 0.0 } else { geometry.margin_top }
                - if autos[2] {
                    0.0
                } else {
                    geometry.margin_bottom
                };
            let share = free / if autos[0] && autos[2] { 2.0 } else { 1.0 };
            if autos[0] {
                geometry.margin_top = share;
            }
            if autos[2] {
                geometry.margin_bottom = share;
            }
        } else if after_size(height_at)
            && let Some(h) = h
        {
            geometry.height = geometry.margin_top
                + geometry.margin_bottom
                + geometry.border[0].width
                + geometry.border[2].width
                + geometry.padding[0]
                + geometry.padding[2]
                + h;
        }
    }
    geometry.footnote = footnote_area(rules, index, blank, name, &style, &geometry);
    (geometry, style)
}

/// The footnote area of a page: the `@footnote` rules of the matching `@page` rules, in
/// cascade order, applied to a child of the page context.
fn footnote_area(
    rules: &[PageRule],
    index: usize,
    blank: bool,
    name: Option<&str>,
    page: &ComputedStyle,
    geometry: &PageGeometry,
) -> FootnoteArea {
    let mut matching: Vec<(bool, Rank, usize, usize, &Declaration)> = Vec::new();
    for (order, rule) in rules.iter().enumerate() {
        let Some(spec) = rule_applies(rule, index, blank, name) else {
            continue;
        };
        for (box_name, decls) in &rule.margin_boxes {
            if box_name == "footnote" {
                for (i, d) in decls.iter().enumerate() {
                    matching.push((
                        d.important,
                        (rule.layer_key(d.important), spec),
                        order,
                        i,
                        d,
                    ));
                }
            }
        }
    }
    if matching.is_empty() {
        return FootnoteArea::default();
    }
    matching.sort_by_key(|&(important, spec, order, i, _)| (important, spec, order, i));
    let (width, height) = (geometry.content_width(), geometry.content_height());
    let mut style = ComputedStyle::inherit_from(page);
    let ctx = ComputeContext {
        lengths: LengthContext {
            em: page.font_size,
            rem: page.font_size,
            vw: geometry.width,
            vh: geometry.height,
        },
        parent_font_size: page.font_size,
        parent_font_weight: page.font_weight,
        color: page.color,
    };
    for (_, _, _, _, d) in matching {
        let name = d.name.to_ascii_lowercase();
        let expanded =
            shorthands::expand(&name, &d.value).unwrap_or_else(|| vec![(name, d.value.clone())]);
        for (longhand, value) in expanded {
            style.set_property(&longhand, &value, &ctx);
        }
    }
    let border = super::border_widths(&style);
    let padding = super::paddings(&style, width);
    let margin_top = match &style.margin_top {
        LengthPercentageAuto::Value(l) => l.resolve(width),
        LengthPercentageAuto::Auto => 0.0,
    };
    FootnoteArea {
        margin_top,
        border_top: PageBorder {
            width: border.top,
            style: style.border_top_style,
            color: style.border_top_color.unwrap_or(style.color),
        },
        padding_top: padding.top,
        background: style.background_color,
        max_height: match &style.max_height {
            crate::style::values::MaxSize::Value(l) => Some(l.resolve(height)),
            crate::style::values::MaxSize::None => None,
        },
    }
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
        let value =
            |property: &str| page_counter(rules, index, *blank, name.as_deref(), property, "page");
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
pub(crate) fn page_counter(
    rules: &[PageRule],
    index: usize,
    blank: bool,
    name: Option<&str>,
    property: &str,
    counter: &str,
) -> Option<i32> {
    let mut best: Option<((bool, Rank, usize), &Declaration)> = None;
    for (order, rule) in rules.iter().enumerate() {
        let Some(spec) = rule_applies(rule, index, blank, name) else {
            continue;
        };
        for d in &rule.declarations {
            if !d.name.eq_ignore_ascii_case(property) {
                continue;
            }
            let key = (d.important, (rule.layer_key(d.important), spec), order);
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
        .find(|(n, _)| n == counter)
        .map(|&(_, v)| v)
}

/// The `size` descriptor: `auto`, a page size name, one or two lengths, and an
/// orientation.
fn parse_size(value: &str, current: (f32, f32)) -> Option<(f32, f32)> {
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
        // An orientation alone turns the size the page has so far.
        ([], None) => current,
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
        assert_eq!(parse_size("100px", (1.0, 2.0)), Some((100.0, 100.0)));
    }

    #[test]
    fn page_orientation_and_root_inheritance() {
        let rules = pages(
            "@page { size: 300px 200px; margin: 2em } @page :first { page-orientation: rotate-left }
             @page :right { page-orientation: rotate-right } @page :left { color: inherit }",
        );
        assert_eq!(page_geometry(&rules, 0, false).rotation, 270);
        assert_eq!(page_geometry(&rules, 2, false).rotation, 90);
        assert_eq!(page_geometry(&rules, 1, false).rotation, 0);
        // `em` in the page context refers to the root's font size.
        let mut root = ComputedStyle::initial();
        root.font_size = 10.0;
        root.color = Rgba::BLACK;
        let (g, style) = page_context(&rules, 1, false, None, Some(&root));
        assert_eq!(g.margin_top, 20.0);
        assert_eq!(style.color, Rgba::BLACK);
        assert_eq!(page_geometry(&rules, 1, false).margin_top, 32.0);
    }

    #[test]
    fn page_box_border_padding_background_and_area_size() {
        let rules = pages(
            "@page { margin: 10px 20px; border: 5px solid green; padding: 1em 2px;
                     background: yellow; width: 300px; height: 200px; font-size: 10px }",
        );
        let g = page_geometry(&rules, 0, false);
        // Without `size`, the page is the area with its padding, border and margins.
        assert_eq!(
            (g.width, g.height),
            (300.0 + 4.0 + 10.0 + 40.0, 200.0 + 20.0 + 10.0 + 20.0)
        );
        assert_eq!((g.area_left(), g.area_top()), (27.0, 25.0));
        assert_eq!((g.content_width(), g.content_height()), (300.0, 200.0));
        assert_eq!(g.border[0].width, 5.0);
        assert_eq!(g.border[0].style, BorderStyle::Solid);
        assert!(g.background.a > 0.0 && g.visible);
        // A later `size` wins over `width` and `height`; a later `width` over `size`.
        let rules =
            pages("@page { width: 10px; size: 400px 300px; margin: 0; visibility: hidden }");
        let g = page_geometry(&rules, 0, false);
        assert_eq!((g.width, g.content_width()), (400.0, 400.0));
        assert!(!g.visible);
        let rules = pages("@page { size: 400px 300px; margin: 0 } @page { width: 10px }");
        let g = page_geometry(&rules, 0, false);
        assert_eq!((g.width, g.height), (10.0, 300.0));
        assert_eq!(parse_size("10%", (1.0, 2.0)), None);
    }
}
