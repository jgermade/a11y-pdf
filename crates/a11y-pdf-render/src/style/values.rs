//! Parsing of CSS values into computed values.

use std::collections::HashMap;

use cssparser::color::{parse_hash_color, parse_named_color};
use cssparser::{ParseError, Parser, Token};

/// What relative lengths are resolved against.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LengthContext {
    /// The element's computed `font-size`, for `em` (or the parent's, for `font-size`).
    pub em: f32,
    /// The root element's computed `font-size`, for `rem`.
    pub rem: f32,
    /// Width of the page area, for `vw`.
    pub vw: f32,
    /// Height of the page area, for `vh`.
    pub vh: f32,
}

/// A computed color, sRGB with alpha.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    /// Red, 0 to 255.
    pub r: u8,
    /// Green, 0 to 255.
    pub g: u8,
    /// Blue, 0 to 255.
    pub b: u8,
    /// Alpha, 0 to 1.
    pub a: f32,
}

impl Rgba {
    /// Opaque black.
    pub const BLACK: Rgba = Rgba::rgb(0, 0, 0);
    /// Fully transparent black.
    pub const TRANSPARENT: Rgba = Rgba {
        r: 0,
        g: 0,
        b: 0,
        a: 0.0,
    };

    /// An opaque color.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Rgba {
        Rgba { r, g, b, a: 1.0 }
    }
}

/// A length plus a percentage, the computed form of `<length-percentage>` (including
/// `calc()` sums such as `calc(100% - 2em)`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LengthPercentage {
    /// Absolute part in CSS pixels.
    pub px: f32,
    /// Percentage part, as a fraction of the reference (0.5 for 50%).
    pub fraction: f32,
}

impl LengthPercentage {
    /// Zero.
    pub const ZERO: LengthPercentage = LengthPercentage {
        px: 0.0,
        fraction: 0.0,
    };

    /// An absolute length.
    pub const fn px(px: f32) -> Self {
        LengthPercentage { px, fraction: 0.0 }
    }

    /// A percentage, given as a fraction.
    pub const fn fraction(fraction: f32) -> Self {
        LengthPercentage { px: 0.0, fraction }
    }

    /// Resolves against a reference length.
    pub fn resolve(&self, reference: f32) -> f32 {
        self.px + self.fraction * reference
    }

    /// Whether the value has a percentage part.
    pub fn has_percentage(&self) -> bool {
        self.fraction != 0.0
    }
}

/// `<length-percentage> | auto`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum LengthPercentageAuto {
    /// `auto`.
    #[default]
    Auto,
    /// A length or percentage.
    Value(LengthPercentage),
}

impl LengthPercentageAuto {
    /// Zero.
    pub const ZERO: LengthPercentageAuto = LengthPercentageAuto::Value(LengthPercentage::ZERO);
}

/// `<length-percentage> | none`, for `max-width` and `max-height`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum MaxSize {
    /// `none`.
    #[default]
    None,
    /// A length or percentage.
    Value(LengthPercentage),
}

/// A calc() sum: a length-percentage or a plain number.
#[derive(Debug, Clone, Copy, PartialEq)]
enum CalcValue {
    Number(f32),
    Length(LengthPercentage),
}

fn err<T>() -> Result<T, ParseError<()>> {
    Err(ParseError::custom(()))
}

/// Converts a dimension to pixels.
pub fn length_from_unit(value: f32, unit: &str, ctx: &LengthContext) -> Option<f32> {
    let px = match unit.to_ascii_lowercase().as_str() {
        "px" => value,
        "pt" => value * 96.0 / 72.0,
        "pc" => value * 16.0,
        "in" => value * 96.0,
        "cm" => value * 96.0 / 2.54,
        "mm" => value * 96.0 / 25.4,
        "q" => value * 96.0 / 101.6,
        "em" => value * ctx.em,
        "rem" => value * ctx.rem,
        // Without font metrics, ex and ch use common approximations.
        "ex" | "ch" => value * ctx.em * 0.5,
        "cap" => value * ctx.em * 0.7,
        "ic" => value * ctx.em,
        "lh" | "rlh" => value * ctx.em * 1.2,
        "vw" | "vi" => value * ctx.vw / 100.0,
        "vh" | "vb" => value * ctx.vh / 100.0,
        "vmin" => value * ctx.vw.min(ctx.vh) / 100.0,
        "vmax" => value * ctx.vw.max(ctx.vh) / 100.0,
        _ => return None,
    };
    Some(px)
}

/// Parses a `<length-percentage>`, including `calc()`, `min()`, `max()` and `clamp()`.
/// Unitless zero is accepted.
pub fn length_percentage<'i>(
    input: &mut Parser<'i>,
    ctx: &LengthContext,
) -> Result<LengthPercentage, ParseError<()>> {
    match calc_term_or_value(input, ctx)? {
        CalcValue::Length(l) => Ok(l),
        CalcValue::Number(0.0) => Ok(LengthPercentage::ZERO),
        CalcValue::Number(_) => err(),
    }
}

/// Parses a `<number>`, including `calc()`.
pub fn number<'i>(input: &mut Parser<'i>, ctx: &LengthContext) -> Result<f32, ParseError<()>> {
    match calc_term_or_value(input, ctx)? {
        CalcValue::Number(n) => Ok(n),
        CalcValue::Length(_) => err(),
    }
}

/// One value: a number, dimension, percentage or math function.
fn calc_term_or_value<'i>(
    input: &mut Parser<'i>,
    ctx: &LengthContext,
) -> Result<CalcValue, ParseError<()>> {
    let token = input.next()?.clone();
    match token {
        Token::Number { value, .. } => Ok(CalcValue::Number(value)),
        Token::Percentage { unit_value, .. } => {
            Ok(CalcValue::Length(LengthPercentage::fraction(unit_value)))
        }
        Token::Dimension {
            value, ref unit, ..
        } => match length_from_unit(value, unit, ctx) {
            Some(px) => Ok(CalcValue::Length(LengthPercentage::px(px))),
            None => err(),
        },
        Token::Function(ref name) => {
            let name = name.to_ascii_lowercase();
            input.parse_nested_block(|i| math_function(&name, i, ctx))
        }
        Token::ParenthesisBlock => input.parse_nested_block(|i| calc_sum(i, ctx)),
        _ => err(),
    }
}

fn math_function<'i>(
    name: &str,
    input: &mut Parser<'i>,
    ctx: &LengthContext,
) -> Result<CalcValue, ParseError<()>> {
    match name {
        "calc" | "-webkit-calc" => calc_sum(input, ctx),
        "min" | "max" | "clamp" => {
            let mut args = vec![calc_sum(input, ctx)?];
            while input.try_parse(|i| i.expect_comma()).is_ok() {
                args.push(calc_sum(input, ctx)?);
            }
            // Comparing a percentage with a length needs the reference, which is
            // only known at layout; such expressions are not supported yet.
            let plain: Option<Vec<(f32, bool)>> = args
                .iter()
                .map(|a| match a {
                    CalcValue::Number(n) => Some((*n, false)),
                    CalcValue::Length(l) if !l.has_percentage() => Some((l.px, true)),
                    CalcValue::Length(l) if l.px == 0.0 => None,
                    _ => None,
                })
                .collect();
            let Some(plain) = plain else { return err() };
            let is_length = plain.first().is_some_and(|p| p.1);
            if plain.iter().any(|p| p.1 != is_length) {
                return err();
            }
            let vals: Vec<f32> = plain.iter().map(|p| p.0).collect();
            let v = match name {
                "min" => vals.iter().copied().fold(f32::INFINITY, f32::min),
                "max" => vals.iter().copied().fold(f32::NEG_INFINITY, f32::max),
                _ if vals.len() == 3 => vals[1].clamp(vals[0], vals[2].max(vals[0])),
                _ => return err(),
            };
            Ok(if is_length {
                CalcValue::Length(LengthPercentage::px(v))
            } else {
                CalcValue::Number(v)
            })
        }
        _ => err(),
    }
}

fn calc_sum<'i>(input: &mut Parser<'i>, ctx: &LengthContext) -> Result<CalcValue, ParseError<()>> {
    let mut acc = calc_product(input, ctx)?;
    loop {
        let state = input.state();
        let sign = match input.next() {
            Ok(Token::Delim('+')) => 1.0,
            Ok(Token::Delim('-')) => -1.0,
            _ => {
                input.reset(&state);
                break;
            }
        };
        let rhs = calc_product(input, ctx)?;
        acc = match (acc, rhs) {
            (CalcValue::Number(a), CalcValue::Number(b)) => CalcValue::Number(a + sign * b),
            (CalcValue::Length(a), CalcValue::Length(b)) => CalcValue::Length(LengthPercentage {
                px: a.px + sign * b.px,
                fraction: a.fraction + sign * b.fraction,
            }),
            _ => return err(),
        };
    }
    Ok(acc)
}

fn calc_product<'i>(
    input: &mut Parser<'i>,
    ctx: &LengthContext,
) -> Result<CalcValue, ParseError<()>> {
    let mut acc = calc_term_or_value(input, ctx)?;
    loop {
        let state = input.state();
        let op = match input.next() {
            Ok(Token::Delim('*')) => '*',
            Ok(Token::Delim('/')) => '/',
            _ => {
                input.reset(&state);
                break;
            }
        };
        let rhs = calc_term_or_value(input, ctx)?;
        acc = match (op, acc, rhs) {
            ('*', CalcValue::Number(a), CalcValue::Number(b)) => CalcValue::Number(a * b),
            ('*', CalcValue::Length(l), CalcValue::Number(n))
            | ('*', CalcValue::Number(n), CalcValue::Length(l)) => {
                CalcValue::Length(LengthPercentage {
                    px: l.px * n,
                    fraction: l.fraction * n,
                })
            }
            ('/', CalcValue::Number(a), CalcValue::Number(b)) if b != 0.0 => {
                CalcValue::Number(a / b)
            }
            ('/', CalcValue::Length(l), CalcValue::Number(n)) if n != 0.0 => {
                CalcValue::Length(LengthPercentage {
                    px: l.px / n,
                    fraction: l.fraction / n,
                })
            }
            _ => return err(),
        };
    }
    Ok(acc)
}

/// Parses a color. `currentcolor` resolves to `current`.
pub fn color<'i>(input: &mut Parser<'i>, current: Rgba) -> Result<Rgba, ParseError<()>> {
    let token = input.next()?.clone();
    match token {
        Token::Hash(ref h) | Token::IDHash(ref h) => match parse_hash_color(h.as_bytes()) {
            Ok((r, g, b, a)) => Ok(Rgba { r, g, b, a }),
            Err(()) => err(),
        },
        Token::Ident(ref name) => {
            let name = name.to_ascii_lowercase();
            match name.as_str() {
                "transparent" => Ok(Rgba::TRANSPARENT),
                "currentcolor" => Ok(current),
                _ => match parse_named_color(&name) {
                    Ok((r, g, b)) => Ok(Rgba::rgb(r, g, b)),
                    Err(()) => system_color(&name).ok_or(ParseError::custom(())),
                },
            }
        }
        Token::Function(ref name) => {
            let name = name.to_ascii_lowercase();
            input.parse_nested_block(|i| match name.as_str() {
                "rgb" | "rgba" => rgb_function(i),
                "hsl" | "hsla" => hsl_function(i),
                _ => err(),
            })
        }
        _ => err(),
    }
}

/// CSS system colors, as rendered on a white page.
fn system_color(name: &str) -> Option<Rgba> {
    Some(match name {
        "canvas" | "field" | "buttonface" => Rgba::rgb(255, 255, 255),
        "canvastext" | "fieldtext" | "buttontext" => Rgba::BLACK,
        "linktext" => Rgba::rgb(0, 0, 238),
        "visitedtext" => Rgba::rgb(85, 26, 139),
        "graytext" => Rgba::rgb(109, 109, 109),
        "highlight" => Rgba::rgb(0, 120, 215),
        "highlighttext" => Rgba::rgb(255, 255, 255),
        "mark" => Rgba::rgb(255, 255, 0),
        "marktext" => Rgba::BLACK,
        _ => return None,
    })
}

/// A color channel or alpha: number, percentage or `none`.
fn channel<'i>(input: &mut Parser<'i>, percent_scale: f32) -> Result<f32, ParseError<()>> {
    match input.next()?.clone() {
        Token::Number { value, .. } => Ok(value),
        Token::Percentage { unit_value, .. } => Ok(unit_value * percent_scale),
        Token::Ident(ref n) if n.eq_ignore_ascii_case("none") => Ok(0.0),
        _ => err(),
    }
}

fn separator<'i>(input: &mut Parser<'i>, legacy: bool) -> Result<(), ParseError<()>> {
    if legacy {
        input.expect_comma()?;
    }
    Ok(())
}

/// The optional alpha after the channels: `, a` (legacy) or `/ a`.
fn alpha<'i>(input: &mut Parser<'i>, legacy: bool) -> Result<f32, ParseError<()>> {
    if input.is_exhausted() {
        return Ok(1.0);
    }
    if legacy {
        input.expect_comma()?;
    } else {
        input.expect_delim('/')?;
    }
    Ok(channel(input, 1.0)?.clamp(0.0, 1.0))
}

fn rgb_function<'i>(input: &mut Parser<'i>) -> Result<Rgba, ParseError<()>> {
    let r = channel(input, 255.0)?;
    let legacy = input.try_parse(|i| i.expect_comma()).is_ok();
    let g = channel(input, 255.0)?;
    separator(input, legacy)?;
    let b = channel(input, 255.0)?;
    let a = alpha(input, legacy)?;
    let c = |v: f32| v.round().clamp(0.0, 255.0) as u8;
    Ok(Rgba {
        r: c(r),
        g: c(g),
        b: c(b),
        a,
    })
}

fn hsl_function<'i>(input: &mut Parser<'i>) -> Result<Rgba, ParseError<()>> {
    let h = match input.next()?.clone() {
        Token::Number { value, .. } => value,
        Token::Dimension {
            value, ref unit, ..
        } => match unit.to_ascii_lowercase().as_str() {
            "deg" => value,
            "rad" => value.to_degrees(),
            "grad" => value * 0.9,
            "turn" => value * 360.0,
            _ => return err(),
        },
        _ => return err(),
    };
    let legacy = input.try_parse(|i| i.expect_comma()).is_ok();
    let s = channel(input, 100.0)? / 100.0;
    separator(input, legacy)?;
    let l = channel(input, 100.0)? / 100.0;
    let a = alpha(input, legacy)?;
    let (s, l) = (s.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
    let f = |n: f32| {
        let k = (n + h / 30.0).rem_euclid(12.0);
        let x = s * l.min(1.0 - l);
        l - x * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    let c = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    Ok(Rgba {
        r: c(f(0.0)),
        g: c(f(8.0)),
        b: c(f(4.0)),
        a,
    })
}

/// Parses `value` completely with `parse`; `None` if it fails or leaves tokens.
pub fn parse_all<T>(
    value: &str,
    parse: impl for<'i> FnOnce(&mut Parser<'i>) -> Result<T, ParseError<()>>,
) -> Option<T> {
    let mut input = Parser::new(value);
    let v = parse(&mut input).ok()?;
    input.expect_exhausted().ok()?;
    Some(v)
}

/// Splits a value into its top-level components, separated by whitespace (and kept
/// apart from top-level `/` and `,`, which become components of their own).
pub fn components(value: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    for c in value.chars() {
        if let Some(q) = quote {
            cur.push(c);
            if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => {
                quote = Some(c);
                cur.push(c);
            }
            '(' => {
                depth += 1;
                cur.push(c);
            }
            ')' => {
                depth -= 1;
                cur.push(c);
            }
            c if depth == 0 && c.is_whitespace() => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            '/' | ',' if depth == 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                out.push(c.to_string());
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Replaces `var()` references with custom property values. Returns `None` when a
/// reference has no value and no fallback (the declaration is then invalid at
/// computed-value time).
pub fn substitute_vars(value: &str, custom: &HashMap<String, String>) -> Option<String> {
    substitute(value, custom, 0)
}

fn substitute(value: &str, custom: &HashMap<String, String>, depth: usize) -> Option<String> {
    if depth > 32 {
        return None;
    }
    let lower = value.to_ascii_lowercase();
    let Some(start) = lower.find("var(") else {
        return Some(value.to_owned());
    };
    // `var(` must not be the end of a longer identifier, such as `somevar(`.
    let prefix_ok = lower[..start]
        .chars()
        .last()
        .is_none_or(|c| !(c.is_alphanumeric() || c == '-' || c == '_'));
    let open = start + 4;
    let close = matching_paren(value, open)?;
    let rest = substitute(&value[close + 1..], custom, depth)?;
    if !prefix_ok {
        let head = &value[..open];
        let inner = substitute(&value[open..=close], custom, depth)?;
        return Some(format!("{head}{inner}{rest}"));
    }
    let inner = &value[open..close];
    let (name, fallback) = match top_level_comma(inner) {
        Some(i) => (inner[..i].trim(), Some(&inner[i + 1..])),
        None => (inner.trim(), None),
    };
    let replacement = match custom.get(name) {
        Some(v) => substitute(v, custom, depth + 1)?,
        None => substitute(fallback?.trim(), custom, depth + 1)?,
    };
    Some(format!("{}{}{}", &value[..start], replacement, rest))
}

fn matching_paren(s: &str, open: usize) -> Option<usize> {
    let mut depth = 1;
    for (i, c) in s[open..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + i);
                }
            }
            _ => {}
        }
    }
    None
}

fn top_level_comma(s: &str) -> Option<usize> {
    let mut depth = 0;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => return Some(i),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTX: LengthContext = LengthContext {
        em: 20.0,
        rem: 16.0,
        vw: 1000.0,
        vh: 500.0,
    };

    fn lp(s: &str) -> Option<LengthPercentage> {
        parse_all(s, |i| length_percentage(i, &CTX))
    }

    #[test]
    fn lengths() {
        assert_eq!(lp("10px"), Some(LengthPercentage::px(10.0)));
        assert_eq!(lp("2em"), Some(LengthPercentage::px(40.0)));
        assert_eq!(lp("1rem"), Some(LengthPercentage::px(16.0)));
        assert_eq!(lp("72pt"), Some(LengthPercentage::px(96.0)));
        assert_eq!(lp("10vw"), Some(LengthPercentage::px(100.0)));
        assert_eq!(lp("50%"), Some(LengthPercentage::fraction(0.5)));
        assert_eq!(lp("0"), Some(LengthPercentage::ZERO));
        assert_eq!(lp("5"), None);
        assert_eq!(lp("10px 2px"), None);
    }

    #[test]
    fn calc() {
        assert_eq!(
            lp("calc(100% - 2em)"),
            Some(LengthPercentage {
                px: -40.0,
                fraction: 1.0
            })
        );
        assert_eq!(
            lp("calc((10px + 5px) * 2)"),
            Some(LengthPercentage::px(30.0))
        );
        assert_eq!(lp("calc(3 * 10px / 2)"), Some(LengthPercentage::px(15.0)));
        assert_eq!(lp("min(10px, 1em)"), Some(LengthPercentage::px(10.0)));
        assert_eq!(
            lp("clamp(1px, 50px, 30px)"),
            Some(LengthPercentage::px(30.0))
        );
        assert_eq!(lp("calc(10px + 2)"), None);
    }

    #[test]
    fn colors() {
        let c = |s: &str| parse_all(s, |i| color(i, Rgba::rgb(1, 2, 3)));
        assert_eq!(c("#f00"), Some(Rgba::rgb(255, 0, 0)));
        assert_eq!(
            c("#00ff0080").map(|c| (c.g, (c.a * 100.0).round())),
            Some((255, 50.0))
        );
        assert_eq!(c("navy"), Some(Rgba::rgb(0, 0, 128)));
        assert_eq!(c("currentColor"), Some(Rgba::rgb(1, 2, 3)));
        assert_eq!(c("rgb(10, 20, 30)"), Some(Rgba::rgb(10, 20, 30)));
        assert_eq!(c("rgb(10 20 30 / 50%)").map(|c| c.a), Some(0.5));
        assert_eq!(
            c("rgba(100%, 0%, 0%, 0.5)").map(|c| (c.r, c.a)),
            Some((255, 0.5))
        );
        assert_eq!(c("hsl(120 100% 50%)"), Some(Rgba::rgb(0, 255, 0)));
        assert_eq!(c("hsl(240deg, 100%, 25%)"), Some(Rgba::rgb(0, 0, 128)));
        assert_eq!(c("nonsense"), None);
    }

    #[test]
    fn vars() {
        let mut m = HashMap::new();
        m.insert("--a".to_owned(), "10px".to_owned());
        m.insert("--b".to_owned(), "var(--a) solid".to_owned());
        let s = |v: &str| substitute_vars(v, &m);
        assert_eq!(s("var(--a)").as_deref(), Some("10px"));
        assert_eq!(s("1px var(--b)").as_deref(), Some("1px 10px solid"));
        assert_eq!(s("var(--missing, red)").as_deref(), Some("red"));
        assert_eq!(s("var(--missing, var(--a))").as_deref(), Some("10px"));
        assert_eq!(s("calc(var(--a) * 2)").as_deref(), Some("calc(10px * 2)"));
        assert_eq!(s("var(--missing)"), None);
        m.insert("--loop".to_owned(), "var(--loop)".to_owned());
        assert_eq!(substitute_vars("var(--loop)", &m), None);
    }

    #[test]
    fn splits_components() {
        assert_eq!(
            components("bold 12px/1.5 \"Times New Roman\", serif"),
            [
                "bold",
                "12px",
                "/",
                "1.5",
                "\"Times New Roman\"",
                ",",
                "serif"
            ]
        );
        assert_eq!(
            components("1px solid rgb(1, 2, 3)"),
            ["1px", "solid", "rgb(1, 2, 3)"]
        );
    }
}
