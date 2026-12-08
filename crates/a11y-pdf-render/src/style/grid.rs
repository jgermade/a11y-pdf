//! Grid property values (CSS Grid Layout 1): track lists with line names and
//! `repeat()`, implicit track sizes, line-based placement, template areas and
//! auto-placement.

use cssparser::{Parser, Token};

use super::properties::{ComputeContext, PResult, err, ident, non_negative_lp};
use super::values::LengthPercentage;

/// A track breadth: one side of a track sizing function.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TrackBreadth {
    /// A length or percentage of the grid container's content box.
    Length(LengthPercentage),
    /// A flexible length (`fr`).
    Fr(f32),
    /// `auto`.
    Auto,
    /// `min-content`.
    MinContent,
    /// `max-content`.
    MaxContent,
}

/// A track sizing function.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TrackSize {
    /// A single breadth.
    Breadth(TrackBreadth),
    /// `minmax(min, max)`.
    MinMax(TrackBreadth, TrackBreadth),
    /// `fit-content(limit)`.
    FitContent(LengthPercentage),
}

/// The repetition count of `repeat()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repeat {
    /// A number of times.
    Count(u16),
    /// `auto-fill`.
    AutoFill,
    /// `auto-fit`.
    AutoFit,
}

/// An entry of a track list.
#[derive(Debug, Clone, PartialEq)]
pub enum TrackListItem {
    /// One track.
    Track(TrackSize),
    /// `repeat()`: the tracks and the line names around them (one more set than tracks).
    Repeat {
        /// How many times.
        count: Repeat,
        /// The repeated tracks.
        tracks: Vec<TrackSize>,
        /// Line names before each track and after the last.
        names: Vec<Vec<String>>,
    },
}

/// `grid-template-columns` and `grid-template-rows`. No items is `none`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TrackList {
    /// Tracks and repetitions.
    pub items: Vec<TrackListItem>,
    /// Line names before each item and after the last (one more set than items).
    pub names: Vec<Vec<String>>,
}

/// A grid line reference of `grid-row-start` and the other placement properties.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum GridLine {
    /// `auto`.
    #[default]
    Auto,
    /// A line number (negative numbers count from the end).
    Line(i16),
    /// The nth line with a name; 0 when no number is given, which first matches the
    /// edge of an area with that name.
    Named(String, i16),
    /// `span n`.
    Span(u16),
    /// `span n name`.
    NamedSpan(String, u16),
}

/// A named area of `grid-template-areas`, as 1-based line numbers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GridArea {
    /// The area name.
    pub name: String,
    /// First row line.
    pub row_start: u16,
    /// Last row line.
    pub row_end: u16,
    /// First column line.
    pub column_start: u16,
    /// Last column line.
    pub column_end: u16,
}

/// `grid-template-areas`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GridAreas {
    /// The named areas.
    pub areas: Vec<GridArea>,
    /// Rows of the template.
    pub rows: u16,
    /// Columns of the template.
    pub columns: u16,
}

/// `grid-auto-flow`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GridAutoFlow {
    /// `column` (otherwise `row`).
    pub column: bool,
    /// `dense`.
    pub dense: bool,
}

/// `grid-lanes-direction` (CSS Grid Layout 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GridLanesDirection {
    /// `row` (`Some(true)`) or `column` (`Some(false)`); otherwise from the templates.
    pub row: Option<bool>,
    /// `fill-reverse`: items stack from the end of the stacking axis.
    pub fill_reverse: bool,
    /// `track-reverse`: lanes are filled from the end of the grid axis.
    pub track_reverse: bool,
}

fn line_names<'i>(input: &mut Parser<'i>) -> Vec<String> {
    input
        .try_parse(|i| -> PResult<Vec<String>> {
            i.expect_square_bracket_block()?;
            i.parse_nested_block(|i| {
                let mut names = Vec::new();
                while let Ok(name) = i.try_parse(|i| i.expect_ident_cloned()) {
                    names.push(name.to_string());
                }
                i.expect_exhausted()?;
                Ok(names)
            })
        })
        .unwrap_or_default()
}

fn breadth<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<TrackBreadth> {
    if let Ok(k) = input.try_parse(ident) {
        return match k.as_str() {
            "auto" => Ok(TrackBreadth::Auto),
            "min-content" => Ok(TrackBreadth::MinContent),
            "max-content" => Ok(TrackBreadth::MaxContent),
            _ => err(),
        };
    }
    let fr = input.try_parse(|i| -> PResult<f32> {
        match i.next()?.clone() {
            Token::Dimension { value, unit, .. }
                if unit.eq_ignore_ascii_case("fr") && value >= 0.0 =>
            {
                Ok(value)
            }
            _ => err(),
        }
    });
    if let Ok(v) = fr {
        return Ok(TrackBreadth::Fr(v));
    }
    Ok(TrackBreadth::Length(non_negative_lp(input, ctx)?))
}

fn track_size<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<TrackSize> {
    let function = input.try_parse(|i| -> PResult<TrackSize> {
        let name = i.expect_function()?.as_ref().to_ascii_lowercase();
        i.parse_nested_block(|i| match name.as_str() {
            "minmax" => {
                let min = breadth(i, ctx)?;
                i.expect_comma()?;
                let max = breadth(i, ctx)?;
                if matches!(min, TrackBreadth::Fr(_)) {
                    return err();
                }
                Ok(TrackSize::MinMax(min, max))
            }
            "fit-content" => Ok(TrackSize::FitContent(non_negative_lp(i, ctx)?)),
            _ => err(),
        })
    });
    if let Ok(t) = function {
        return Ok(t);
    }
    Ok(TrackSize::Breadth(breadth(input, ctx)?))
}

fn repeat<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<TrackListItem> {
    input.expect_function_matching("repeat")?;
    input.parse_nested_block(|i| {
        let count = match i.try_parse(ident) {
            Ok(k) if k == "auto-fill" => Repeat::AutoFill,
            Ok(k) if k == "auto-fit" => Repeat::AutoFit,
            Ok(_) => return err(),
            Err(_) => {
                let n = i.expect_integer()?;
                if n < 1 {
                    return err();
                }
                Repeat::Count(n.min(10_000) as u16)
            }
        };
        i.expect_comma()?;
        let mut tracks = Vec::new();
        let mut names = Vec::new();
        loop {
            names.push(line_names(i));
            if i.is_exhausted() {
                break;
            }
            tracks.push(track_size(i, ctx)?);
        }
        if tracks.is_empty() {
            return err();
        }
        Ok(TrackListItem::Repeat {
            count,
            tracks,
            names,
        })
    })
}

/// `grid-template-columns` and `grid-template-rows`.
pub(super) fn track_list<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<TrackList> {
    if input.try_parse(|i| i.expect_ident_matching("none")).is_ok() {
        return Ok(TrackList::default());
    }
    let mut list = TrackList::default();
    loop {
        list.names.push(line_names(input));
        if input.is_exhausted() {
            break;
        }
        let item = match input.try_parse(|i| repeat(i, ctx)) {
            Ok(r) => r,
            Err(_) => TrackListItem::Track(track_size(input, ctx)?),
        };
        list.items.push(item);
    }
    if list.items.is_empty() {
        return err();
    }
    Ok(list)
}

/// `grid-auto-columns` and `grid-auto-rows`.
pub(super) fn auto_tracks<'i>(
    input: &mut Parser<'i>,
    ctx: &ComputeContext,
) -> PResult<Vec<TrackSize>> {
    let mut tracks = vec![track_size(input, ctx)?];
    while !input.is_exhausted() {
        tracks.push(track_size(input, ctx)?);
    }
    Ok(tracks)
}

/// `grid-row-start`, `grid-row-end`, `grid-column-start` and `grid-column-end`.
pub(super) fn grid_line<'i>(input: &mut Parser<'i>, _ctx: &ComputeContext) -> PResult<GridLine> {
    if input.try_parse(|i| i.expect_ident_matching("auto")).is_ok() {
        return Ok(GridLine::Auto);
    }
    let mut span = false;
    let mut number: Option<i32> = None;
    let mut name: Option<String> = None;
    while !input.is_exhausted() {
        if !span && input.try_parse(|i| i.expect_ident_matching("span")).is_ok() {
            span = true;
        } else if let (None, Ok(n)) = (number, input.try_parse(|i| i.expect_integer())) {
            number = Some(n);
        } else if let (None, Ok(id)) = (&name, input.try_parse(|i| i.expect_ident_cloned())) {
            let id = id.to_string();
            if id.eq_ignore_ascii_case("span") || id.eq_ignore_ascii_case("auto") {
                return err();
            }
            name = Some(id);
        } else {
            return err();
        }
    }
    let clamp = |n: i32| n.clamp(-10_000, 10_000) as i16;
    match (span, number, name) {
        (_, None, None) | (false, Some(0), _) => err(),
        (false, Some(n), None) => Ok(GridLine::Line(clamp(n))),
        (false, n, Some(s)) => Ok(GridLine::Named(s, n.map_or(0, clamp))),
        (true, Some(n), _) if n < 1 => err(),
        (true, n, None) => Ok(GridLine::Span(n.unwrap_or(1).min(10_000) as u16)),
        (true, n, Some(s)) => Ok(GridLine::NamedSpan(s, n.unwrap_or(1).min(10_000) as u16)),
    }
}

/// Builds the areas of a template from its rows of cell names (`None` for `.`).
pub(super) fn areas_from_rows(rows: &[Vec<Option<String>>]) -> Option<GridAreas> {
    let columns = rows.first().map_or(0, Vec::len);
    if columns == 0 || rows.iter().any(|r| r.len() != columns) {
        return None;
    }
    let mut out = GridAreas {
        areas: Vec::new(),
        rows: rows.len() as u16,
        columns: columns as u16,
    };
    let mut seen: Vec<&str> = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            let Some(name) = cell.as_deref() else {
                continue;
            };
            if seen.contains(&name) {
                continue;
            }
            seen.push(name);
            // The area is the rectangle from its first cell; every cell inside must
            // carry the name and no cell outside may.
            let width = row[c..]
                .iter()
                .take_while(|x| x.as_deref() == Some(name))
                .count();
            let height = rows[r..]
                .iter()
                .take_while(|x| x[c].as_deref() == Some(name))
                .count();
            let count = rows
                .iter()
                .flatten()
                .filter(|x| x.as_deref() == Some(name))
                .count();
            let filled = rows[r..r + height]
                .iter()
                .all(|x| x[c..c + width].iter().all(|y| y.as_deref() == Some(name)));
            if !filled || count != width * height {
                return None;
            }
            out.areas.push(GridArea {
                name: name.to_owned(),
                row_start: r as u16 + 1,
                row_end: (r + height) as u16 + 1,
                column_start: c as u16 + 1,
                column_end: (c + width) as u16 + 1,
            });
        }
    }
    Some(out)
}

/// The cells of one row string of `grid-template-areas`.
pub(super) fn area_row(s: &str) -> Vec<Option<String>> {
    s.split_ascii_whitespace()
        .map(|t| (!t.chars().all(|c| c == '.')).then(|| t.to_owned()))
        .collect()
}

/// `grid-template-areas`.
pub(super) fn template_areas<'i>(
    input: &mut Parser<'i>,
    _ctx: &ComputeContext,
) -> PResult<Option<GridAreas>> {
    if input.try_parse(|i| i.expect_ident_matching("none")).is_ok() {
        return Ok(None);
    }
    let mut rows = Vec::new();
    while !input.is_exhausted() {
        rows.push(area_row(input.expect_string()?.as_ref()));
    }
    match areas_from_rows(&rows) {
        Some(a) => Ok(Some(a)),
        None => err(),
    }
}

/// `grid-lanes-direction`: `[row | column] || fill-reverse || track-reverse`.
pub(super) fn lanes_direction<'i>(
    input: &mut Parser<'i>,
    _ctx: &ComputeContext,
) -> PResult<GridLanesDirection> {
    let mut d = GridLanesDirection::default();
    let mut any = false;
    while !input.is_exhausted() {
        match ident(input)?.as_str() {
            "row" if d.row.is_none() => d.row = Some(true),
            "column" if d.row.is_none() => d.row = Some(false),
            "fill-reverse" if !d.fill_reverse => d.fill_reverse = true,
            "track-reverse" if !d.track_reverse => d.track_reverse = true,
            "normal" if !any => return Ok(d),
            _ => return err(),
        }
        any = true;
    }
    if !any {
        return err();
    }
    Ok(d)
}

/// `grid-auto-flow`.
pub(super) fn auto_flow<'i>(
    input: &mut Parser<'i>,
    _ctx: &ComputeContext,
) -> PResult<GridAutoFlow> {
    let mut flow = GridAutoFlow::default();
    let (mut direction, mut dense) = (false, false);
    while !input.is_exhausted() {
        match ident(input)?.as_str() {
            "row" if !direction => direction = true,
            "column" if !direction => {
                direction = true;
                flow.column = true;
            }
            "dense" if !dense => {
                dense = true;
                flow.dense = true;
            }
            _ => return err(),
        }
    }
    if !direction && !dense {
        return err();
    }
    Ok(flow)
}
