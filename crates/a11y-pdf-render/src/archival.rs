//! PDF/A: the levels the renderer writes, and the date they need.

use std::fmt;
use std::str::FromStr;

use krilla::configure::{Archival, ValidationError};
use krilla::embed::EmbedError;
use krilla::metadata::DateTime;

/// A PDF/A level that can be written together with PDF/UA-1.
///
/// PDF/A-1 (PDF 1.4) and PDF/A-4 (PDF 2.0) are not here: PDF/UA-1 needs features newer
/// than the first and does not allow the second.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PdfA {
    /// PDF/A-2a: tagged, with Unicode text.
    A2a,
    /// PDF/A-2b: only the appearance is preserved.
    A2b,
    /// PDF/A-2u: the appearance, and text as Unicode.
    A2u,
    /// PDF/A-3a: PDF/A-2a that may have attachments.
    A3a,
    /// PDF/A-3b: PDF/A-2b that may have attachments.
    A3b,
    /// PDF/A-3u: PDF/A-2u that may have attachments.
    A3u,
}

impl PdfA {
    /// Every level.
    pub const ALL: [PdfA; 6] = [
        PdfA::A2a,
        PdfA::A2b,
        PdfA::A2u,
        PdfA::A3a,
        PdfA::A3b,
        PdfA::A3u,
    ];

    /// The level without the standard's name: `2a`.
    pub fn level(self) -> &'static str {
        match self {
            PdfA::A2a => "2a",
            PdfA::A2b => "2b",
            PdfA::A2u => "2u",
            PdfA::A3a => "3a",
            PdfA::A3b => "3b",
            PdfA::A3u => "3u",
        }
    }

    /// Whether it is a level "a", which needs the structure tree.
    pub(crate) fn is_tagged(self) -> bool {
        matches!(self, PdfA::A2a | PdfA::A3a)
    }

    pub(crate) fn validator(self) -> Archival {
        match self {
            PdfA::A2a => Archival::A2_A,
            PdfA::A2b => Archival::A2_B,
            PdfA::A2u => Archival::A2_U,
            PdfA::A3a => Archival::A3_A,
            PdfA::A3b => Archival::A3_B,
            PdfA::A3u => Archival::A3_U,
        }
    }
}

/// `PDF/A-2a`.
impl fmt::Display for PdfA {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PDF/A-{}", self.level())
    }
}

/// Reads `2a`, in any case.
impl FromStr for PdfA {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        PdfA::ALL
            .into_iter()
            .find(|a| a.level().eq_ignore_ascii_case(s))
            .ok_or_else(|| {
                let levels = PdfA::ALL.map(PdfA::level).join(", ");
                format!("unknown PDF/A level `{s}` (one of {levels})")
            })
    }
}

/// The creation date of a document. The renderer never reads the clock: the same input,
/// date included, gives the same file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Date {
    year: u16,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    second: u8,
    /// Minutes east of UTC.
    offset: i16,
}

impl Date {
    /// The date `seconds` after the Unix epoch, in UTC; `None` before the year 1 or
    /// after 9999.
    pub fn from_unix(seconds: i64) -> Option<Self> {
        let days = seconds.div_euclid(86_400);
        let time = seconds.rem_euclid(86_400);
        // Civil date from days, in eras of 400 years that start on 1 March.
        let z = days.checked_add(719_468)?;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = yoe + era * 400 + i64::from(month <= 2);
        if !(1..=9999).contains(&year) {
            return None;
        }
        let small = |v: i64| u8::try_from(v).ok();
        Some(Self {
            year: u16::try_from(year).ok()?,
            month: small(month)?,
            day: small(doy - (153 * mp + 2) / 5 + 1)?,
            hour: small(time / 3600)?,
            minute: small(time / 60 % 60)?,
            second: small(time % 60)?,
            offset: 0,
        })
    }

    /// Every field is written, with its offset: some readers reject partial dates.
    pub(crate) fn to_krilla(self) -> DateTime {
        // `krilla` takes the sign of the minutes from the hours: an offset between
        // -00:59 and -00:01 cannot be written, and no time zone has one.
        let hours = i8::try_from(self.offset / 60).unwrap_or(0);
        let minutes = u8::try_from((self.offset % 60).abs()).unwrap_or(0);
        DateTime::new(self.year)
            .month(self.month)
            .day(self.day)
            .hour(self.hour)
            .minute(self.minute)
            .second(self.second)
            .utc_offset_hour(hours)
            .utc_offset_minute(minutes)
    }
}

fn days_in_month(year: u16, month: u8) -> u8 {
    match month {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Reads an ISO 8601 date (`2026-12-22`, midnight UTC) or date and time with its offset
/// (`2026-12-22T10:30:00Z`, `2026-12-22T10:30:00.250+01:00`; fractions are dropped).
impl FromStr for Date {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        parse_date(s).ok_or_else(|| {
            format!("invalid date `{s}` (expected `2026-12-22` or `2026-12-22T10:30:00Z`)")
        })
    }
}

fn parse_date(s: &str) -> Option<Date> {
    // The digits at `from..to`, and nothing but digits.
    fn number<T: FromStr>(s: &str, from: usize, to: usize) -> Option<T> {
        let digits = s.get(from..to)?;
        digits
            .bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| digits.parse().ok())?
    }
    let is = |s: &str, at: usize, c: u8| s.as_bytes().get(at) == Some(&c);

    if !is(s, 4, b'-') || !is(s, 7, b'-') {
        return None;
    }
    let mut date = Date {
        year: number(s, 0, 4)?,
        month: number(s, 5, 7)?,
        day: number(s, 8, 10)?,
        hour: 0,
        minute: 0,
        second: 0,
        offset: 0,
    };
    if date.year == 0
        || !(1..=12).contains(&date.month)
        || date.day == 0
        || date.day > days_in_month(date.year, date.month)
    {
        return None;
    }
    let rest = s.get(10..)?;
    if rest.is_empty() {
        return Some(date);
    }
    if !is(rest, 0, b'T') || !is(rest, 3, b':') || !is(rest, 6, b':') {
        return None;
    }
    date.hour = number(rest, 1, 3)?;
    date.minute = number(rest, 4, 6)?;
    date.second = number(rest, 7, 9)?;
    if date.hour > 23 || date.minute > 59 || date.second > 59 {
        return None;
    }
    let mut zone = rest.get(9..)?;
    if let Some(fraction) = zone.strip_prefix('.') {
        zone = fraction.trim_start_matches(|c: char| c.is_ascii_digit());
        if zone.len() == fraction.len() {
            return None;
        }
    }
    if zone == "Z" {
        return Some(date);
    }
    let sign = match zone.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    if zone.len() != 6 || !is(zone, 3, b':') {
        return None;
    }
    let (hours, minutes): (i16, i16) = (number(zone, 1, 3)?, number(zone, 4, 6)?);
    if hours > 23 || minutes > 59 || (sign < 0 && hours == 0 && minutes > 0) {
        return None;
    }
    date.offset = sign * (hours * 60 + minutes);
    Some(date)
}

/// Why `krilla` did not write a document as PDF/A.
pub(crate) fn archival_issue(e: &ValidationError) -> String {
    match e {
        ValidationError::MissingDocumentDate => "the document has no date".to_owned(),
        ValidationError::EmbeddedFile(EmbedError::Existence, _) => {
            "PDF/A-2 does not allow attachments (PDF/A-3 does: 3a, 3b or 3u)".to_owned()
        }
        ValidationError::EmbeddedFile(EmbedError::MissingDate, _) => {
            "the document has no date".to_owned()
        }
        ValidationError::NoDocumentLanguage => "the document has no language".to_owned(),
        ValidationError::MissingAltText(_) => "a figure has no alternative text".to_owned(),
        ValidationError::MissingAnnotationAltText(_) => "a link has no text or label".to_owned(),
        ValidationError::RestrictedLicense(_) => {
            "a font's license does not allow embedding it".to_owned()
        }
        ValidationError::ContainsNotDefGlyph(_, _, text) => {
            format!("no font has a glyph for {text:?}")
        }
        ValidationError::UnicodePrivateArea(_, _, c, _) => {
            format!(
                "text in the private use area of Unicode (U+{:04X})",
                *c as u32
            )
        }
        ValidationError::InvalidCodepointMapping(_, _, c, _) => {
            format!("text that PDF/A does not allow (U+{:04X})", *c as u32)
        }
        ValidationError::TooHighQNestingLevel => {
            "clipping and transforms are nested too deeply (at most 28 levels)".to_owned()
        }
        other => {
            let debug = format!("{other:?}");
            let kind = debug.split('(').next().unwrap_or(&debug);
            format!("rejected by the PDF/A validator: {kind}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(d: Date) -> (u16, u8, u8, u8, u8, u8, i16) {
        (d.year, d.month, d.day, d.hour, d.minute, d.second, d.offset)
    }

    #[test]
    fn levels() {
        for a in PdfA::ALL {
            assert_eq!(a.level().parse(), Ok(a));
        }
        assert_eq!("3U".parse(), Ok(PdfA::A3u));
        assert_eq!(PdfA::A2a.to_string(), "PDF/A-2a");
        assert!("1a".parse::<PdfA>().is_err());
        assert!("4".parse::<PdfA>().is_err());
    }

    #[test]
    fn dates() {
        let parse = |s: &str| s.parse::<Date>().ok().map(fields);
        assert_eq!(parse("2026-12-22"), Some((2026, 12, 22, 0, 0, 0, 0)));
        assert_eq!(
            parse("2024-02-29T23:05:09Z"),
            Some((2024, 2, 29, 23, 5, 9, 0))
        );
        assert_eq!(
            parse("2026-12-22T10:30:00.250-03:30"),
            Some((2026, 12, 22, 10, 30, 0, -210))
        );
        for bad in [
            "",
            "2026",
            "2026-13-01",
            "2026-02-29",
            "2026-1-1",
            "+026-01-01",
            "2026-12-22 10:30:00Z",
            "2026-12-22T10:30:00",
            "2026-12-22T10:30Z",
            "2026-12-22T24:00:00Z",
            "2026-12-22T10:30:00.Z",
            "2026-12-22T10:30:00+1:00",
            "2026-12-22T10:30:00-00:30",
            "2026-12-é2",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn dates_from_the_clock() {
        let at = |s| Date::from_unix(s).map(fields);
        assert_eq!(at(0), Some((1970, 1, 1, 0, 0, 0, 0)));
        assert_eq!(at(-1), Some((1969, 12, 31, 23, 59, 59, 0)));
        assert_eq!(at(951_782_400), Some((2000, 2, 29, 0, 0, 0, 0)));
        assert_eq!(at(1_798_761_599), Some((2026, 12, 31, 23, 59, 59, 0)));
        assert_eq!(at(i64::MAX), None);
        assert_eq!(at(i64::MIN), None);
    }
}
