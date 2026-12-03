//! Media query evaluation for print.
//!
//! The renderer is a print medium: `print` and `all` match, `screen` does not. Width and
//! height features are evaluated against the page area, as browsers do when printing.

/// The medium style sheets are evaluated for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MediaContext {
    /// Width of the page area in CSS pixels.
    pub width: f32,
    /// Height of the page area in CSS pixels.
    pub height: f32,
}

impl Default for MediaContext {
    /// A4 with 2 cm margins: 170 mm by 257 mm.
    fn default() -> Self {
        MediaContext {
            width: 170.0 * 96.0 / 25.4,
            height: 257.0 * 96.0 / 25.4,
        }
    }
}

impl MediaContext {
    /// Whether a media query list (as in `@media` or a `media` attribute) matches.
    /// An empty list matches.
    pub fn matches_query_list(&self, list: &str) -> bool {
        let list = list.trim();
        if list.is_empty() {
            return true;
        }
        split_top_level(list, ',')
            .iter()
            .any(|q| self.matches_query(q))
    }

    fn matches_query(&self, query: &str) -> bool {
        let lower = query.trim().to_ascii_lowercase();
        let mut rest = lower.as_str();
        let mut negate = false;
        if let Some(r) = strip_word(rest, "not") {
            negate = true;
            rest = r;
        } else if let Some(r) = strip_word(rest, "only") {
            rest = r;
        }
        let parts = split_and(rest);
        let mut result = true;
        for (i, part) in parts.iter().enumerate() {
            let part = part.trim();
            let ok = if let Some(inner) = part.strip_prefix('(').and_then(|p| p.strip_suffix(')')) {
                self.matches_feature(inner)
            } else if i == 0 {
                matches!(part, "print" | "all")
            } else {
                false
            };
            result &= ok;
        }
        result != negate
    }

    fn matches_feature(&self, feature: &str) -> bool {
        let feature = feature.trim();
        if let Some((name, value)) = feature.split_once(':') {
            let (name, value) = (name.trim(), value.trim());
            return match name {
                "width" => length(value).is_some_and(|v| (self.width - v).abs() < 0.5),
                "min-width" => length(value).is_some_and(|v| self.width >= v),
                "max-width" => length(value).is_some_and(|v| self.width <= v),
                "height" => length(value).is_some_and(|v| (self.height - v).abs() < 0.5),
                "min-height" => length(value).is_some_and(|v| self.height >= v),
                "max-height" => length(value).is_some_and(|v| self.height <= v),
                "orientation" => match value {
                    "portrait" => self.height >= self.width,
                    "landscape" => self.width > self.height,
                    _ => false,
                },
                "prefers-reduced-motion" => value == "reduce",
                "prefers-color-scheme" => value == "light",
                "hover" | "any-hover" | "pointer" | "any-pointer" => value == "none",
                _ => false,
            };
        }
        // Range syntax: `width >= 600px`, `600px < width`.
        for op in [">=", "<=", ">", "<", "="] {
            if let Some((l, r)) = feature.split_once(op) {
                let (l, r) = (l.trim(), r.trim());
                let (size, value, op) = match (self.dimension(l), length(r)) {
                    (Some(s), Some(v)) => (s, v, op),
                    _ => match (length(l), self.dimension(r)) {
                        (Some(v), Some(s)) => (s, v, flip(op)),
                        _ => return false,
                    },
                };
                return match op {
                    ">=" => size >= value,
                    "<=" => size <= value,
                    ">" => size > value,
                    "<" => size < value,
                    _ => (size - value).abs() < 0.5,
                };
            }
        }
        matches!(feature, "color" | "grid")
    }

    fn dimension(&self, name: &str) -> Option<f32> {
        match name {
            "width" => Some(self.width),
            "height" => Some(self.height),
            _ => None,
        }
    }
}

fn flip(op: &str) -> &str {
    match op {
        ">=" => "<=",
        "<=" => ">=",
        ">" => "<",
        "<" => ">",
        _ => op,
    }
}

/// A length in a media feature, in CSS pixels. `em` and `rem` use the initial 16px.
fn length(value: &str) -> Option<f32> {
    let value = value.trim();
    let split = value
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+'))
        .unwrap_or(value.len());
    let (num, unit) = value.split_at(split);
    let n: f32 = num.parse().ok()?;
    let factor = match unit.trim() {
        "px" => 1.0,
        "" if n == 0.0 => 1.0,
        "em" | "rem" => 16.0,
        "pt" => 96.0 / 72.0,
        "pc" => 16.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 96.0 / 25.4,
        "q" => 96.0 / 101.6,
        _ => return None,
    };
    Some(n * factor)
}

fn strip_word<'a>(s: &'a str, word: &str) -> Option<&'a str> {
    let r = s.strip_prefix(word)?;
    r.starts_with(char::is_whitespace).then_some(r.trim_start())
}

/// Splits on ` and ` outside parentheses.
fn split_and(s: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0;
    let mut cur = String::new();
    let words: Vec<&str> = s.split_whitespace().collect();
    for w in words {
        depth += w.matches('(').count() as i32 - w.matches(')').count() as i32;
        if w == "and" && depth == 0 {
            parts.push(std::mem::take(&mut cur));
        } else {
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(w);
        }
    }
    parts.push(cur);
    parts
}

fn split_top_level(s: &str, sep: char) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0;
    let mut start = 0;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            c if c == sep && depth == 0 => {
                out.push(&s[start..i]);
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn print_media() {
        let m = MediaContext::default();
        assert!(m.matches_query_list(""));
        assert!(m.matches_query_list("print"));
        assert!(m.matches_query_list("screen, print"));
        assert!(!m.matches_query_list("screen"));
        assert!(m.matches_query_list("not screen"));
        assert!(!m.matches_query_list("not print"));
        assert!(m.matches_query_list("only print and (min-width: 300px)"));
        assert!(!m.matches_query_list("(min-width: 1024px)"));
        assert!(m.matches_query_list("(max-width: 768px)"));
        assert!(m.matches_query_list("(width >= 600px)"));
        assert!(m.matches_query_list("(400px < width)"));
        assert!(m.matches_query_list("(orientation: portrait)"));
        assert!(!m.matches_query_list("(unknown-feature: 1)"));
    }
}
