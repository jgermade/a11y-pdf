//! Minimal PDF tokenizer over raw bytes (ISO 32000-1, 7.2 and 7.3), used by the syntax
//! validator. It never allocates and never panics on malformed input.

/// A lexical token. Strings are skipped, not decoded.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Token<'a> {
    Int(i64),
    Real,
    Name(&'a [u8]),
    String,
    DictStart,
    DictEnd,
    ArrayStart,
    ArrayEnd,
    Keyword(&'a [u8]),
}

/// A dictionary value as far as the validator cares.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Value<'a> {
    Int(i64),
    Ref(u32, u16),
    Name(&'a [u8]),
    Other,
}

pub(crate) fn is_whitespace(b: u8) -> bool {
    matches!(b, 0 | 9 | 10 | 12 | 13 | 32)
}

fn is_delimiter(b: u8) -> bool {
    matches!(
        b,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

pub(crate) struct Lexer<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Lexer<'a> {
    pub(crate) fn new(data: &'a [u8], pos: usize) -> Self {
        Self { data, pos }
    }

    pub(crate) fn pos(&self) -> usize {
        self.pos
    }

    /// Skips whitespace and comments.
    pub(crate) fn skip_ws(&mut self) {
        while let Some(&b) = self.data.get(self.pos) {
            if is_whitespace(b) {
                self.pos += 1;
            } else if b == b'%' {
                while let Some(&c) = self.data.get(self.pos) {
                    if c == b'\n' || c == b'\r' {
                        break;
                    }
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    /// Whether the bytes at the current position (after whitespace) start with `kw`.
    pub(crate) fn at_keyword(&mut self, kw: &[u8]) -> bool {
        self.skip_ws();
        self.data[self.pos.min(self.data.len())..].starts_with(kw)
    }

    pub(crate) fn next_token(&mut self) -> Option<Token<'a>> {
        self.skip_ws();
        let b = *self.data.get(self.pos)?;
        match b {
            b'(' => {
                let mut depth = 0usize;
                while let Some(&c) = self.data.get(self.pos) {
                    self.pos += 1;
                    match c {
                        b'\\' => self.pos += 1,
                        b'(' => depth += 1,
                        b')' => {
                            depth -= 1;
                            if depth == 0 {
                                return Some(Token::String);
                            }
                        }
                        _ => {}
                    }
                }
                None
            }
            b'<' => {
                if self.data.get(self.pos + 1) == Some(&b'<') {
                    self.pos += 2;
                    Some(Token::DictStart)
                } else {
                    let end = self.data[self.pos..].iter().position(|&c| c == b'>')?;
                    self.pos += end + 1;
                    Some(Token::String)
                }
            }
            b'>' => {
                if self.data.get(self.pos + 1) == Some(&b'>') {
                    self.pos += 2;
                    Some(Token::DictEnd)
                } else {
                    self.pos += 1;
                    Some(Token::Keyword(b">"))
                }
            }
            b'[' => {
                self.pos += 1;
                Some(Token::ArrayStart)
            }
            b']' => {
                self.pos += 1;
                Some(Token::ArrayEnd)
            }
            b'{' | b'}' | b')' => {
                self.pos += 1;
                Some(Token::Keyword(&self.data[self.pos - 1..self.pos]))
            }
            b'/' => {
                let start = self.pos + 1;
                self.pos = start;
                self.advance_regular();
                Some(Token::Name(&self.data[start..self.pos]))
            }
            _ => {
                let start = self.pos;
                self.advance_regular();
                let tok = &self.data[start..self.pos];
                Some(classify(tok))
            }
        }
    }

    fn advance_regular(&mut self) {
        while let Some(&c) = self.data.get(self.pos) {
            if is_whitespace(c) || is_delimiter(c) {
                break;
            }
            self.pos += 1;
        }
    }

    /// Reads one value; `N G R` is returned as a reference.
    pub(crate) fn read_value(&mut self) -> Option<Value<'a>> {
        match self.next_token()? {
            Token::Int(n) => {
                let save = self.pos;
                if let (Some(Token::Int(g)), Some(Token::Keyword(b"R"))) =
                    (self.next_token(), self.next_token())
                    && let (Ok(num), Ok(generation)) = (u32::try_from(n), u16::try_from(g))
                {
                    return Some(Value::Ref(num, generation));
                }
                self.pos = save;
                Some(Value::Int(n))
            }
            Token::Name(n) => Some(Value::Name(n)),
            Token::DictStart => self.skip_container(1).then_some(Value::Other),
            Token::ArrayStart => self.skip_container(1).then_some(Value::Other),
            Token::Real | Token::String | Token::Keyword(_) => Some(Value::Other),
            Token::DictEnd | Token::ArrayEnd => None,
        }
    }

    /// Skips to the end of a dictionary or array whose opening token was consumed.
    fn skip_container(&mut self, mut depth: usize) -> bool {
        while depth > 0 {
            match self.next_token() {
                Some(Token::DictStart | Token::ArrayStart) => depth += 1,
                Some(Token::DictEnd | Token::ArrayEnd) => depth -= 1,
                Some(_) => {}
                None => return false,
            }
        }
        true
    }

    /// Parses a dictionary whose `<<` was consumed. Returns its top-level entries.
    pub(crate) fn read_dict(&mut self) -> Option<Vec<(&'a [u8], Value<'a>)>> {
        let mut entries = Vec::new();
        loop {
            match self.next_token()? {
                Token::DictEnd => return Some(entries),
                Token::Name(key) => {
                    let value = self.read_value()?;
                    entries.push((key, value));
                }
                _ => return None,
            }
        }
    }

    /// Parses an object header `N G obj` at the current position.
    pub(crate) fn read_obj_header(&mut self) -> Option<(u32, u16)> {
        let (Some(Token::Int(n)), Some(Token::Int(g)), Some(Token::Keyword(b"obj"))) =
            (self.next_token(), self.next_token(), self.next_token())
        else {
            return None;
        };
        Some((u32::try_from(n).ok()?, u16::try_from(g).ok()?))
    }
}

fn classify(tok: &[u8]) -> Token<'_> {
    let digits = tok
        .strip_prefix(b"+")
        .or_else(|| tok.strip_prefix(b"-"))
        .unwrap_or(tok);
    if !digits.is_empty() && digits.iter().all(u8::is_ascii_digit) {
        // Out-of-range integers degrade to reals.
        return std::str::from_utf8(tok)
            .ok()
            .and_then(|s| s.parse().ok())
            .map_or(Token::Real, Token::Int);
    }
    let dots = digits.iter().filter(|&&c| c == b'.').count();
    if dots == 1 && digits.len() > 1 && digits.iter().all(|&c| c == b'.' || c.is_ascii_digit()) {
        return Token::Real;
    }
    Token::Keyword(tok)
}

/// Looks up a key in entries returned by [`Lexer::read_dict`].
pub(crate) fn get<'a>(entries: &[(&[u8], Value<'a>)], key: &[u8]) -> Option<Value<'a>> {
    entries.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(src: &[u8]) -> Vec<Token<'_>> {
        let mut lx = Lexer::new(src, 0);
        std::iter::from_fn(|| lx.next_token()).collect()
    }

    #[test]
    fn tokenizes_basic_objects() {
        let toks = tokens(
            b"<< /Type /Page /Count 3 /R 1.5 /S (a (nested) \\) str) /H <414243> >> [1 2] % c\nobj",
        );
        assert_eq!(
            toks,
            vec![
                Token::DictStart,
                Token::Name(b"Type"),
                Token::Name(b"Page"),
                Token::Name(b"Count"),
                Token::Int(3),
                Token::Name(b"R"),
                Token::Real,
                Token::Name(b"S"),
                Token::String,
                Token::Name(b"H"),
                Token::String,
                Token::DictEnd,
                Token::ArrayStart,
                Token::Int(1),
                Token::Int(2),
                Token::ArrayEnd,
                Token::Keyword(b"obj"),
            ]
        );
    }

    #[test]
    fn reads_dict_with_references_and_nesting() {
        let src = b"<< /Root 1 0 R /Size 12 /ID [<ab> <cd>] /Sub << /A [1 [2]] >> /Prev 99 >>";
        let mut lx = Lexer::new(src, 0);
        assert_eq!(lx.next_token(), Some(Token::DictStart));
        let d = lx.read_dict().unwrap();
        assert_eq!(get(&d, b"Root"), Some(Value::Ref(1, 0)));
        assert_eq!(get(&d, b"Size"), Some(Value::Int(12)));
        assert_eq!(get(&d, b"ID"), Some(Value::Other));
        assert_eq!(get(&d, b"Sub"), Some(Value::Other));
        assert_eq!(get(&d, b"Prev"), Some(Value::Int(99)));
        assert_eq!(lx.pos(), src.len());
    }

    #[test]
    fn malformed_input_does_not_panic() {
        for src in [
            &b"<< /A (unterminated"[..],
            b"<< /A <abc",
            b"<< /A",
            b"1 0",
            b"((((",
            b">>",
        ] {
            let mut lx = Lexer::new(src, 0);
            while lx.next_token().is_some() {}
            let mut lx = Lexer::new(src, 0);
            let _ = lx.read_value();
            let _ = Lexer::new(src, 0).read_obj_header();
        }
    }
}
