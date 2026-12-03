//! Predefined counter styles (CSS Counter Styles 3) used by list markers and
//! `counter()`.

/// Formats a counter value in a counter style. Unknown styles fall back to `decimal`,
/// as the specification requires.
pub fn format(value: i32, style: &str) -> String {
    match style {
        "none" => String::new(),
        "disc" => "\u{2022}".into(),
        "circle" => "\u{25e6}".into(),
        "square" => "\u{25aa}".into(),
        "disclosure-open" => "\u{25be}".into(),
        "disclosure-closed" => "\u{25b8}".into(),
        "decimal-leading-zero" if (0..10).contains(&value) => format!("0{value}"),
        "lower-roman" => roman(value).map_or_else(|| value.to_string(), |r| r.to_lowercase()),
        "upper-roman" => roman(value).unwrap_or_else(|| value.to_string()),
        "lower-alpha" | "lower-latin" => alphabetic(value, 'a', 26),
        "upper-alpha" | "upper-latin" => alphabetic(value, 'A', 26),
        "lower-greek" => greek(value),
        _ => value.to_string(),
    }
}

/// Whether the style is a symbol (bullet) rather than a number; numeric markers get a
/// `. ` suffix and symbols a space.
pub fn is_symbolic(style: &str) -> bool {
    matches!(
        style,
        "disc" | "circle" | "square" | "disclosure-open" | "disclosure-closed"
    )
}

/// The marker text of a list item for a counter style.
pub fn marker_text(value: i32, style: &str) -> String {
    if style == "none" {
        String::new()
    } else if is_symbolic(style) {
        format!("{} ", format(value, style))
    } else {
        format!("{}. ", format(value, style))
    }
}

/// Additive Roman numerals, 1 to 3999.
fn roman(value: i32) -> Option<String> {
    if !(1..=3999).contains(&value) {
        return None;
    }
    const TABLE: [(i32, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut n = value;
    let mut out = String::new();
    for (v, s) in TABLE {
        while n >= v {
            out.push_str(s);
            n -= v;
        }
    }
    Some(out)
}

/// Bijective base-n numbering (`a`, ..., `z`, `aa`, ...); decimal below 1.
fn alphabetic(value: i32, first: char, len: u32) -> String {
    if value < 1 {
        return value.to_string();
    }
    let mut n = value as u32;
    let mut chars = Vec::new();
    while n > 0 {
        n -= 1;
        chars.push(char::from_u32(first as u32 + n % len).unwrap_or('?'));
        n /= len;
    }
    chars.iter().rev().collect()
}

fn greek(value: i32) -> String {
    const LETTERS: [char; 24] = [
        'α', 'β', 'γ', 'δ', 'ε', 'ζ', 'η', 'θ', 'ι', 'κ', 'λ', 'μ', 'ν', 'ξ', 'ο', 'π', 'ρ', 'σ',
        'τ', 'υ', 'φ', 'χ', 'ψ', 'ω',
    ];
    if value < 1 {
        return value.to_string();
    }
    let mut n = value as usize;
    let mut chars = Vec::new();
    while n > 0 {
        n -= 1;
        chars.push(LETTERS[n % 24]);
        n /= 24;
    }
    chars.iter().rev().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles() {
        assert_eq!(format(3, "decimal"), "3");
        assert_eq!(format(-2, "decimal"), "-2");
        assert_eq!(format(7, "decimal-leading-zero"), "07");
        assert_eq!(format(1994, "upper-roman"), "MCMXCIV");
        assert_eq!(format(4, "lower-roman"), "iv");
        assert_eq!(format(4000, "lower-roman"), "4000");
        assert_eq!(format(1, "lower-alpha"), "a");
        assert_eq!(format(27, "lower-alpha"), "aa");
        assert_eq!(format(28, "upper-alpha"), "AB");
        assert_eq!(format(2, "lower-greek"), "β");
        assert_eq!(format(5, "unknown-style"), "5");
        assert_eq!(marker_text(2, "decimal"), "2. ");
        assert_eq!(marker_text(2, "disc"), "\u{2022} ");
    }
}
