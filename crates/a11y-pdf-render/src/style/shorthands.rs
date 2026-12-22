//! Shorthand properties, expanded into longhands after `var()` substitution.

use super::properties::BorderStyle;
use super::values::{LengthContext, Rgba, color, components, length_percentage, parse_all};

/// Expands a declaration into longhand declarations. A longhand is returned as is; an
/// unknown property returns `None`; an invalid shorthand value returns an empty list.
pub fn expand(name: &str, value: &str) -> Option<Vec<(String, String)>> {
    let parts = components(value);
    let one = |n: &str| vec![(n.to_owned(), value.to_owned())];
    let global = is_global_keyword(value);
    let out = match name {
        "margin" | "padding" => box_sides(name, "", &parts, global, value),
        "inset" => box_sides_named(["top", "right", "bottom", "left"], &parts, global, value),
        "border-width" | "border-style" | "border-color" => {
            let suffix = &name["border".len()..];
            box_sides("border", suffix, &parts, global, value)
        }
        "border" => {
            let sides = ["top", "right", "bottom", "left"];
            let mut out = Vec::new();
            for side in sides {
                out.extend(border_side(
                    &format!("border-{side}"),
                    &parts,
                    global,
                    value,
                )?);
            }
            out
        }
        "border-top" | "border-right" | "border-bottom" | "border-left" | "column-rule"
        | "outline" => border_side(name, &parts, global, value)?,
        "columns" => columns(&parts, global, value)?,
        "overflow" => match parts.as_slice() {
            _ if global => vec![
                ("overflow-x".into(), value.to_owned()),
                ("overflow-y".into(), value.to_owned()),
            ],
            [x] => vec![
                ("overflow-x".into(), x.clone()),
                ("overflow-y".into(), x.clone()),
            ],
            [x, y] => vec![
                ("overflow-x".into(), x.clone()),
                ("overflow-y".into(), y.clone()),
            ],
            _ => Vec::new(),
        },
        "border-block" | "border-inline" => {
            let sides = if name == "border-block" {
                ["top", "bottom"]
            } else {
                ["left", "right"]
            };
            let mut out = Vec::new();
            for side in sides {
                out.extend(border_side(
                    &format!("border-{side}"),
                    &parts,
                    global,
                    value,
                )?);
            }
            out
        }
        "margin-block" | "margin-inline" | "padding-block" | "padding-inline" => {
            let (prop, axis) = name.split_once('-').expect("hyphenated name");
            let sides = if axis == "block" {
                ["top", "bottom"]
            } else {
                ["left", "right"]
            };
            let (a, b) = match parts.as_slice() {
                [a] => (a.clone(), a.clone()),
                [a, b] => (a.clone(), b.clone()),
                _ if global => (value.to_owned(), value.to_owned()),
                _ => return Some(Vec::new()),
            };
            vec![
                (format!("{prop}-{}", sides[0]), a),
                (format!("{prop}-{}", sides[1]), b),
            ]
        }
        "border-block-start" | "border-block-end" | "border-inline-start" | "border-inline-end" => {
            border_side(
                &format!("border-{}", logical_side(name)?),
                &parts,
                global,
                value,
            )?
        }
        _ if name.starts_with("border-")
            && (name.starts_with("border-block-") || name.starts_with("border-inline-"))
            && (name.ends_with("-width")
                || name.ends_with("-style")
                || name.ends_with("-color")) =>
        {
            let (side, part) = name.rsplit_once('-').expect("hyphenated name");
            match logical_side(side) {
                Some(physical) => vec![(format!("border-{physical}-{part}"), value.into())],
                // `border-block-width` and the like: both sides.
                None => {
                    let sides = if side == "border-block" {
                        ["top", "bottom"]
                    } else if side == "border-inline" {
                        ["left", "right"]
                    } else {
                        return None;
                    };
                    let (a, b) = match parts.as_slice() {
                        [a, b] => (a.clone(), b.clone()),
                        _ => (value.to_owned(), value.to_owned()),
                    };
                    vec![
                        (format!("border-{}-{part}", sides[0]), a),
                        (format!("border-{}-{part}", sides[1]), b),
                    ]
                }
            }
        }
        "margin-block-start" => vec![("margin-top".into(), value.into())],
        "margin-block-end" => vec![("margin-bottom".into(), value.into())],
        "margin-inline-start" => vec![("margin-left".into(), value.into())],
        "margin-inline-end" => vec![("margin-right".into(), value.into())],
        "padding-block-start" => vec![("padding-top".into(), value.into())],
        "padding-block-end" => vec![("padding-bottom".into(), value.into())],
        "padding-inline-start" => vec![("padding-left".into(), value.into())],
        "padding-inline-end" => vec![("padding-right".into(), value.into())],
        "inset-block-start" => vec![("top".into(), value.into())],
        "inset-block-end" => vec![("bottom".into(), value.into())],
        "inset-inline-start" => vec![("left".into(), value.into())],
        "inset-inline-end" => vec![("right".into(), value.into())],
        "inset-block" | "inset-inline" => {
            let sides = if name == "inset-block" {
                ["top", "bottom"]
            } else {
                ["left", "right"]
            };
            let (a, b) = match parts.as_slice() {
                [a] => (a.clone(), a.clone()),
                [a, b] => (a.clone(), b.clone()),
                _ => return Some(Vec::new()),
            };
            vec![(sides[0].into(), a), (sides[1].into(), b)]
        }
        "inline-size" => vec![("width".into(), value.into())],
        "block-size" => vec![("height".into(), value.into())],
        "min-inline-size" => vec![("min-width".into(), value.into())],
        "min-block-size" => vec![("min-height".into(), value.into())],
        "max-inline-size" => vec![("max-width".into(), value.into())],
        "max-block-size" => vec![("max-height".into(), value.into())],
        "font" => font(&parts, global, value),
        "background" => background(&parts, global, value),
        "list-style" => list_style(&parts, global, value),
        "text-decoration" => text_decoration(&parts, global, value),
        "flex" => flex(&parts, global, value),
        "flex-flow" => flex_flow(&parts, global, value),
        "gap" | "grid-gap" => match parts.as_slice() {
            [a] => vec![
                ("row-gap".into(), a.clone()),
                ("column-gap".into(), a.clone()),
            ],
            [a, b] => vec![
                ("row-gap".into(), a.clone()),
                ("column-gap".into(), b.clone()),
            ],
            _ => Vec::new(),
        },
        "page-break-before" | "page-break-after" => {
            let target = name.trim_start_matches("page-");
            vec![(target.to_owned(), value.to_owned())]
        }
        "page-break-inside" => vec![("break-inside".into(), value.into())],
        "-webkit-appearance" | "-moz-appearance" => vec![("appearance".into(), value.into())],
        "word-wrap" => vec![("overflow-wrap".into(), value.into())],
        // `running(name)` (CSS GCPM 3) sets an internal keyword and the running name;
        // every other value clears the name.
        "position" => {
            let v = value.trim();
            let running = v
                .get(..8)
                .filter(|p| p.eq_ignore_ascii_case("running("))
                .and_then(|_| v[8..].strip_suffix(')'))
                .map(|n| n.trim().to_owned());
            match running {
                Some(name) => vec![
                    ("position".into(), "-a11y-running".into()),
                    (RUNNING_NAME.into(), name),
                ],
                None if global => vec![
                    ("position".into(), value.into()),
                    (RUNNING_NAME.into(), value.into()),
                ],
                None => vec![
                    ("position".into(), value.into()),
                    (RUNNING_NAME.into(), "none".into()),
                ],
            }
        }
        "grid-row" => grid_line_pair("grid-row", value, global),
        "grid-column" => grid_line_pair("grid-column", value, global),
        "grid-area" => grid_area(value, global),
        "grid-template" => grid_template(value, global),
        "grid" => {
            let mut out = grid_template(value, global);
            if !out.is_empty() {
                let reset = if global { value } else { "initial" };
                for n in ["grid-auto-rows", "grid-auto-columns", "grid-auto-flow"] {
                    out.push((n.into(), reset.into()));
                }
            }
            out
        }
        "place-items" => pair("align-items", "justify-items", &parts, value, global),
        "place-self" => pair("align-self", "justify-self", &parts, value, global),
        "place-content" => pair("align-content", "justify-content", &parts, value, global),
        "grid-row-gap" => vec![("row-gap".into(), value.into())],
        "grid-column-gap" => vec![("column-gap".into(), value.into())],
        _ if super::properties::is_inherited(name).is_some() => one(name),
        _ => return None,
    };
    Some(out)
}

/// The internal longhand that holds the name of `position: running(name)`.
pub const RUNNING_NAME: &str = "-a11y-running-name";

/// `inherit`, `initial`, `unset`, `revert` and `revert-layer`.
pub fn is_global_keyword(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "inherit" | "initial" | "unset" | "revert" | "revert-layer"
    )
}

fn box_sides(
    prefix: &str,
    suffix: &str,
    parts: &[String],
    global: bool,
    value: &str,
) -> Vec<(String, String)> {
    let names = ["top", "right", "bottom", "left"].map(|s| format!("{prefix}-{s}{suffix}"));
    box_values(names, parts, global, value)
}

fn box_sides_named(
    names: [&str; 4],
    parts: &[String],
    global: bool,
    value: &str,
) -> Vec<(String, String)> {
    box_values(names.map(str::to_owned), parts, global, value)
}

fn box_values(
    names: [String; 4],
    parts: &[String],
    global: bool,
    value: &str,
) -> Vec<(String, String)> {
    let values: [String; 4] = if global {
        [0, 0, 0, 0].map(|_| value.to_owned())
    } else {
        match parts {
            [a] => [a, a, a, a].map(Clone::clone),
            [a, b] => [a, b, a, b].map(Clone::clone),
            [a, b, c] => [a, b, c, b].map(Clone::clone),
            [a, b, c, d] => [a, b, c, d].map(Clone::clone),
            _ => return Vec::new(),
        }
    };
    names.into_iter().zip(values).collect()
}

const CTX: LengthContext = LengthContext {
    em: 16.0,
    rem: 16.0,
    vw: 800.0,
    vh: 1000.0,
};

fn is_length(s: &str) -> bool {
    parse_all(s, |i| length_percentage(i, &CTX)).is_some()
}

fn is_color(s: &str) -> bool {
    parse_all(s, |i| color(i, Rgba::BLACK)).is_some()
}

fn border_side(
    prefix: &str,
    parts: &[String],
    global: bool,
    value: &str,
) -> Option<Vec<(String, String)>> {
    let names = ["width", "style", "color"].map(|p| format!("{prefix}-{p}"));
    if global {
        return Some(names.into_iter().map(|n| (n, value.to_owned())).collect());
    }
    let (mut width, mut style, mut col) = (None, None, None);
    for p in parts {
        let lower = p.to_ascii_lowercase();
        if width.is_none()
            && (matches!(lower.as_str(), "thin" | "medium" | "thick") || is_length(p))
        {
            width = Some(p.clone());
        } else if style.is_none()
            && (BorderStyle::from_ident(&lower).is_some()
                || (prefix == "outline" && lower == "auto"))
        {
            style = Some(p.clone());
        } else if col.is_none() && is_color(p) {
            col = Some(p.clone());
        } else {
            return Some(Vec::new());
        }
    }
    Some(vec![
        (names[0].clone(), width.unwrap_or_else(|| "medium".into())),
        (names[1].clone(), style.unwrap_or_else(|| "none".into())),
        (
            names[2].clone(),
            col.unwrap_or_else(|| "currentcolor".into()),
        ),
    ])
}

/// `columns`: a `column-width` and a `column-count`, in any order, each may be `auto`.
fn columns(parts: &[String], global: bool, value: &str) -> Option<Vec<(String, String)>> {
    if global {
        return Some(vec![
            ("column-width".into(), value.to_owned()),
            ("column-count".into(), value.to_owned()),
        ]);
    }
    if parts.is_empty() || parts.len() > 2 {
        return Some(Vec::new());
    }
    let (mut width, mut count) = (None, None);
    for p in parts {
        if p.eq_ignore_ascii_case("auto") {
            continue;
        } else if count.is_none() && p.parse::<u32>().is_ok() {
            count = Some(p.clone());
        } else if width.is_none() && is_length(p) {
            width = Some(p.clone());
        } else {
            return Some(Vec::new());
        }
    }
    Some(vec![
        (
            "column-width".into(),
            width.unwrap_or_else(|| "auto".into()),
        ),
        (
            "column-count".into(),
            count.unwrap_or_else(|| "auto".into()),
        ),
    ])
}

fn font(parts: &[String], global: bool, value: &str) -> Vec<(String, String)> {
    let names = [
        "font-style",
        "font-weight",
        "font-size",
        "line-height",
        "font-family",
    ];
    if global {
        return names
            .iter()
            .map(|n| (n.to_string(), value.to_owned()))
            .collect();
    }
    let mut style = "normal".to_owned();
    let mut weight = "normal".to_owned();
    let mut i = 0;
    // Style, variant, weight and stretch, in any order, before the size.
    while i < parts.len() {
        let p = parts[i].to_ascii_lowercase();
        match p.as_str() {
            "normal" | "small-caps" => {}
            "italic" | "oblique" => style = p.clone(),
            "bold" | "bolder" | "lighter" => weight = p.clone(),
            _ if p.parse::<f32>().is_ok_and(|n| (1.0..=1000.0).contains(&n)) => weight = p.clone(),
            "ultra-condensed" | "extra-condensed" | "condensed" | "semi-condensed"
            | "semi-expanded" | "expanded" | "extra-expanded" | "ultra-expanded" => {}
            _ => break,
        }
        i += 1;
    }
    let Some(size) = parts.get(i) else {
        return Vec::new();
    };
    i += 1;
    let mut line_height = "normal".to_owned();
    if parts.get(i).is_some_and(|p| p == "/") {
        match parts.get(i + 1) {
            Some(lh) => line_height = lh.clone(),
            None => return Vec::new(),
        }
        i += 2;
    }
    let family: String = parts[i..]
        .iter()
        .map(|p| {
            if p == "," {
                ",".to_owned()
            } else {
                format!(" {p}")
            }
        })
        .collect::<String>()
        .trim()
        .to_owned();
    if family.is_empty() {
        return Vec::new();
    }
    vec![
        ("font-style".into(), style),
        ("font-weight".into(), weight),
        ("font-size".into(), size.clone()),
        ("line-height".into(), line_height),
        ("font-family".into(), family),
    ]
}

fn background(parts: &[String], global: bool, value: &str) -> Vec<(String, String)> {
    const NAMES: [&str; 7] = [
        "background-color",
        "background-origin",
        "background-clip",
        "background-image",
        "background-repeat",
        "background-position",
        "background-size",
    ];
    if global {
        return NAMES
            .iter()
            .map(|n| ((*n).into(), value.to_owned()))
            .collect();
    }
    // Only the first layer's image and the final layer's color are used; `/` separates
    // the position from the size.
    let mut tokens: Vec<String> = Vec::new();
    for p in parts {
        if p.contains('(') {
            tokens.push(p.clone());
            continue;
        }
        let mut first = true;
        for piece in p.split('/') {
            if !first {
                tokens.push("/".into());
            }
            first = false;
            if !piece.is_empty() {
                tokens.push(piece.to_owned());
            }
        }
    }
    let (mut color, mut image) = ("transparent".to_owned(), "none".to_owned());
    let (mut repeat, mut position, mut size) = (Vec::new(), Vec::new(), Vec::new());
    let mut origin: Option<String> = None;
    // The box keywords of the layer being read: the first is the origin and the clip,
    // a second one the clip. The final layer's clip clips the color.
    let mut boxes: Vec<String> = Vec::new();
    let mut in_size = false;
    let mut first_layer = true;
    for t in tokens {
        let lower = t.to_ascii_lowercase();
        let (t, ends_layer) = match lower.strip_suffix(',') {
            Some(rest) => (t[..rest.len()].to_owned(), true),
            None => (t, false),
        };
        let lower = t.to_ascii_lowercase();
        if t.is_empty() {
        } else if t == "/" {
            in_size = true;
        } else if lower.starts_with("url(") || lower.contains("gradient(") || lower == "none" {
            if first_layer {
                image = t;
            }
        } else if matches!(
            lower.as_str(),
            "repeat" | "no-repeat" | "repeat-x" | "repeat-y" | "space" | "round"
        ) {
            if first_layer {
                repeat.push(t);
            }
        } else if matches!(lower.as_str(), "border-box" | "padding-box" | "content-box") {
            // The first box keyword is the origin, a second one the clip.
            if first_layer && origin.is_none() {
                origin = Some(t.clone());
            }
            boxes.push(t);
        } else if matches!(lower.as_str(), "scroll" | "fixed" | "local" | "text") {
        } else if is_color(&t) {
            color = t;
        } else if in_size {
            if first_layer {
                size.push(t);
            }
        } else if first_layer {
            position.push(t);
        }
        if ends_layer {
            first_layer = false;
            in_size = false;
            boxes.clear();
        }
    }
    let or = |v: Vec<String>, d: &str| {
        if v.is_empty() {
            d.to_owned()
        } else {
            v.join(" ")
        }
    };
    vec![
        ("background-color".into(), color),
        ("background-image".into(), image),
        ("background-repeat".into(), or(repeat, "repeat")),
        ("background-position".into(), or(position, "0% 0%")),
        ("background-size".into(), or(size, "auto")),
        (
            "background-origin".into(),
            origin.unwrap_or_else(|| "padding-box".into()),
        ),
        (
            "background-clip".into(),
            boxes.last().cloned().unwrap_or_else(|| "border-box".into()),
        ),
    ]
}

fn list_style(parts: &[String], global: bool, value: &str) -> Vec<(String, String)> {
    if global {
        return vec![
            ("list-style-type".into(), value.to_owned()),
            ("list-style-position".into(), value.to_owned()),
        ];
    }
    let mut position = "outside".to_owned();
    let mut kind: Option<String> = None;
    let mut nones = 0;
    for p in parts {
        let lower = p.to_ascii_lowercase();
        match lower.as_str() {
            "inside" | "outside" => position = lower,
            "none" => nones += 1,
            _ if lower.starts_with("url(") || lower.contains("gradient(") => {}
            _ => kind = Some(p.clone()),
        }
    }
    let kind = match (kind, nones) {
        (Some(k), _) => k,
        (None, n) if n > 0 => "none".into(),
        (None, _) => "disc".into(),
    };
    vec![
        ("list-style-type".into(), kind),
        ("list-style-position".into(), position),
    ]
}

fn text_decoration(parts: &[String], global: bool, value: &str) -> Vec<(String, String)> {
    if global {
        return vec![
            ("text-decoration-line".into(), value.to_owned()),
            ("text-decoration-color".into(), value.to_owned()),
        ];
    }
    let mut lines = Vec::new();
    let mut col = "currentcolor".to_owned();
    for p in parts {
        let lower = p.to_ascii_lowercase();
        match lower.as_str() {
            "none" | "underline" | "overline" | "line-through" | "blink" => lines.push(lower),
            "solid" | "double" | "dotted" | "dashed" | "wavy" | "auto" | "from-font" => {}
            _ if is_color(p) => col = p.clone(),
            _ if is_length(p) => {}
            _ => return Vec::new(),
        }
    }
    let line = if lines.is_empty() {
        "none".to_owned()
    } else {
        lines.join(" ")
    };
    vec![
        ("text-decoration-line".into(), line),
        ("text-decoration-color".into(), col),
    ]
}

fn flex(parts: &[String], global: bool, value: &str) -> Vec<(String, String)> {
    let names = ["flex-grow", "flex-shrink", "flex-basis"];
    let set = |g: &str, s: &str, b: &str| {
        names
            .iter()
            .zip([g, s, b])
            .map(|(n, v)| (n.to_string(), v.to_owned()))
            .collect()
    };
    if global {
        return set(value, value, value);
    }
    let is_num = |s: &str| s.parse::<f32>().is_ok();
    match parts {
        [n] if n.eq_ignore_ascii_case("none") => set("0", "0", "auto"),
        [n] if n.eq_ignore_ascii_case("auto") => set("1", "1", "auto"),
        [g] if is_num(g) => set(g, "1", "0%"),
        [b] => set("1", "1", b),
        [g, s] if is_num(g) && is_num(s) => set(g, s, "0%"),
        [g, b] if is_num(g) => set(g, "1", b),
        [g, s, b] if is_num(g) && is_num(s) => set(g, s, b),
        _ => Vec::new(),
    }
}

fn flex_flow(parts: &[String], global: bool, value: &str) -> Vec<(String, String)> {
    if global {
        return vec![
            ("flex-direction".into(), value.to_owned()),
            ("flex-wrap".into(), value.to_owned()),
        ];
    }
    let mut dir = "row".to_owned();
    let mut wrap = "nowrap".to_owned();
    for p in parts {
        let lower = p.to_ascii_lowercase();
        match lower.as_str() {
            "row" | "row-reverse" | "column" | "column-reverse" => dir = lower,
            "nowrap" | "wrap" | "wrap-reverse" => wrap = lower,
            _ => return Vec::new(),
        }
    }
    vec![("flex-direction".into(), dir), ("flex-wrap".into(), wrap)]
}

/// `place-*`: the first value for the first longhand, the second (or the first) for
/// the other.
fn pair(a: &str, b: &str, parts: &[String], value: &str, global: bool) -> Vec<(String, String)> {
    match parts {
        _ if global => vec![(a.into(), value.into()), (b.into(), value.into())],
        [x] => vec![(a.into(), x.clone()), (b.into(), x.clone())],
        [x, y] => vec![(a.into(), x.clone()), (b.into(), y.clone())],
        _ => Vec::new(),
    }
}

/// Whether a grid line value is a lone custom identifier, which an omitted end copies.
fn lone_ident(v: &str) -> bool {
    let v = v.trim();
    !v.is_empty()
        && !v.contains(char::is_whitespace)
        && v.starts_with(|c: char| c.is_alphabetic() || c == '_' || c == '-')
        && v.parse::<i32>().is_err()
        && !v.eq_ignore_ascii_case("auto")
        && !v.eq_ignore_ascii_case("span")
}

/// Splits at the top-level slashes (outside quotes and parentheses).
fn slash_parts(value: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    for c in value.chars() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(' | '[') => depth += 1,
            (None, ')' | ']') => depth -= 1,
            (None, '/') if depth == 0 => {
                out.push(String::new());
                continue;
            }
            _ => {}
        }
        if let Some(last) = out.last_mut() {
            last.push(c);
        }
    }
    out.into_iter().map(|s| s.trim().to_owned()).collect()
}

/// `grid-row` and `grid-column`.
fn grid_line_pair(name: &str, value: &str, global: bool) -> Vec<(String, String)> {
    let (start, end) = (format!("{name}-start"), format!("{name}-end"));
    if global {
        return vec![(start, value.into()), (end, value.into())];
    }
    match slash_parts(value).as_slice() {
        [a] => {
            let e = if lone_ident(a) {
                a.clone()
            } else {
                "auto".into()
            };
            vec![(start, a.clone()), (end, e)]
        }
        [a, b] => vec![(start, a.clone()), (end, b.clone())],
        _ => Vec::new(),
    }
}

/// `grid-area`: row start, column start, row end, column end; omitted identifiers are
/// copied from the start lines.
fn grid_area(value: &str, global: bool) -> Vec<(String, String)> {
    let names = [
        "grid-row-start",
        "grid-column-start",
        "grid-row-end",
        "grid-column-end",
    ];
    if global {
        return names.iter().map(|n| ((*n).into(), value.into())).collect();
    }
    let parts = slash_parts(value);
    if parts.is_empty() || parts.len() > 4 || parts.iter().any(String::is_empty) {
        return Vec::new();
    }
    let copy = |v: &String| {
        if lone_ident(v) {
            v.clone()
        } else {
            "auto".to_owned()
        }
    };
    let rs = parts[0].clone();
    let cs = parts.get(1).cloned().unwrap_or_else(|| copy(&rs));
    let re = parts.get(2).cloned().unwrap_or_else(|| copy(&rs));
    let ce = parts.get(3).cloned().unwrap_or_else(|| copy(&cs));
    names
        .iter()
        .map(|n| (*n).to_owned())
        .zip([rs, cs, re, ce])
        .collect()
}

/// `grid-template` (and the template part of `grid`): `none`, `<rows> / <columns>`, or
/// area strings each followed by an optional row size, then `/ <columns>`. Line names
/// around area strings are not supported and make the declaration invalid.
fn grid_template(value: &str, global: bool) -> Vec<(String, String)> {
    let names = [
        "grid-template-rows",
        "grid-template-columns",
        "grid-template-areas",
    ];
    let all = |v: &str| names.iter().map(|n| ((*n).into(), v.into())).collect();
    if global {
        return all(value);
    }
    if value.trim().eq_ignore_ascii_case("none") {
        return all("none");
    }
    let parts = slash_parts(value);
    let (rows, columns) = match parts.as_slice() {
        [r] => (r.clone(), None),
        [r, c] => (r.clone(), Some(c.clone())),
        _ => return Vec::new(),
    };
    if !rows.contains(['"', '\'']) {
        let Some(columns) = columns else {
            return Vec::new();
        };
        return vec![
            (names[0].into(), rows),
            (names[1].into(), columns),
            (names[2].into(), "none".into()),
        ];
    }
    let mut strings: Vec<String> = Vec::new();
    let mut sizes: Vec<String> = Vec::new();
    for token in components(&rows) {
        if token.starts_with(['"', '\'']) {
            strings.push(token);
            sizes.push("auto".into());
        } else if token.starts_with('[') || token.ends_with(']') || strings.is_empty() {
            return Vec::new();
        } else if let Some(last) = sizes.last_mut() {
            *last = token;
        }
    }
    vec![
        (names[0].into(), sizes.join(" ")),
        (names[1].into(), columns.unwrap_or_else(|| "none".into())),
        (names[2].into(), strings.join(" ")),
    ]
}

/// The physical side of a logical border property name (`border-block-start` and the
/// like) in a horizontal writing mode, left to right.
fn logical_side(name: &str) -> Option<&'static str> {
    Some(match name {
        "border-block-start" => "top",
        "border-block-end" => "bottom",
        "border-inline-start" => "left",
        "border-inline-end" => "right",
        _ => return None,
    })
}
