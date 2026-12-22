//! Longhand properties: computed value types, initial values, inheritance and parsing.

use cssparser::{ParseError, Parser, Token};

use super::grid::{
    self, GridAreas, GridAutoFlow, GridLanesDirection, GridLine, TrackList, TrackSize,
};
use super::values::{
    LengthContext, LengthPercentage, LengthPercentageAuto, MaxSize, Rgba, color, length_percentage,
    number,
};

/// Context for computing one element's values.
#[derive(Debug, Clone, Copy)]
pub struct ComputeContext {
    /// Relative length references; `em` is this element's font size.
    pub lengths: LengthContext,
    /// The parent's computed `font-size` (the reference for `font-size` itself).
    pub parent_font_size: f32,
    /// The parent's computed `font-weight` (for `bolder` and `lighter`).
    pub parent_font_weight: u16,
    /// The element's computed `color` (for `currentcolor`).
    pub color: Rgba,
}

pub(super) type PResult<T> = Result<T, ParseError<()>>;

pub(super) fn err<T>() -> PResult<T> {
    Err(ParseError::custom(()))
}

pub(super) fn ident<'i>(input: &mut Parser<'i>) -> PResult<String> {
    Ok(input.expect_ident()?.to_ascii_lowercase())
}

/// Declares a keyword enum with its CSS names; the first variant is the default.
macro_rules! keywords {
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $variant:ident = $($css:literal)|+,)+ }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name {
            $($(#[$vmeta])* $variant,)+
        }

        impl $name {
            /// Parses the keyword.
            pub fn parse<'i>(input: &mut Parser<'i>, _ctx: &ComputeContext) -> PResult<Self> {
                Self::from_ident(&ident(input)?).ok_or(ParseError::custom(()))
            }

            /// The keyword for a lowercase identifier.
            pub fn from_ident(s: &str) -> Option<Self> {
                match s {
                    $($($css)|+ => Some($name::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

keywords! {
    /// `display`, with legacy two-keyword forms reduced to the common values.
    Display {
        /// `inline`.
        Inline = "inline",
        /// `block`.
        Block = "block",
        /// `inline-block`.
        InlineBlock = "inline-block",
        /// `list-item`.
        ListItem = "list-item",
        /// `flow-root`.
        FlowRoot = "flow-root",
        /// `none`.
        None = "none",
        /// `contents`.
        Contents = "contents",
        /// `table`.
        Table = "table",
        /// `inline-table`.
        InlineTable = "inline-table",
        /// `table-row-group`.
        TableRowGroup = "table-row-group",
        /// `table-header-group`.
        TableHeaderGroup = "table-header-group",
        /// `table-footer-group`.
        TableFooterGroup = "table-footer-group",
        /// `table-row`.
        TableRow = "table-row",
        /// `table-cell`.
        TableCell = "table-cell",
        /// `table-column-group`.
        TableColumnGroup = "table-column-group",
        /// `table-column`.
        TableColumn = "table-column",
        /// `table-caption`.
        TableCaption = "table-caption",
        /// `flex`.
        Flex = "flex",
        /// `inline-flex`.
        InlineFlex = "inline-flex",
        /// `grid`.
        Grid = "grid",
        /// `inline-grid`.
        InlineGrid = "inline-grid",
        /// `grid-lanes` (CSS Grid Layout 3: masonry).
        GridLanes = "grid-lanes",
        /// `inline-grid-lanes`.
        InlineGridLanes = "inline-grid-lanes",
    }
}

impl Display {
    /// Parses one or two keywords (`block flow`, `inline flex`, `block list-item`).
    fn parse_full<'i>(input: &mut Parser<'i>, _ctx: &ComputeContext) -> PResult<Self> {
        let first = ident(input)?;
        let second = input.try_parse(ident).ok();
        let third = input.try_parse(ident).ok();
        let mut words: Vec<&str> = [Some(first.as_str()), second.as_deref(), third.as_deref()]
            .into_iter()
            .flatten()
            .collect();
        if words.len() == 1 {
            return Display::from_ident(words[0]).ok_or(ParseError::custom(()));
        }
        words.sort_unstable();
        Ok(match words.as_slice() {
            ["block", "flow"] => Display::Block,
            ["flow", "inline"] => Display::Inline,
            ["flow-root", "inline"] => Display::InlineBlock,
            ["block", "flow-root"] => Display::FlowRoot,
            ["block", "flex"] => Display::Flex,
            ["flex", "inline"] => Display::InlineFlex,
            ["block", "grid"] => Display::Grid,
            ["grid", "inline"] => Display::InlineGrid,
            ["block", "grid-lanes"] => Display::GridLanes,
            ["grid-lanes", "inline"] => Display::InlineGridLanes,
            ["block", "table"] => Display::Table,
            ["inline", "table"] => Display::InlineTable,
            ["block", "list-item"] | ["flow", "list-item"] | ["block", "flow", "list-item"] => {
                Display::ListItem
            }
            _ => return err(),
        })
    }

    /// The block-level equivalent, applied to floats, absolutely positioned boxes,
    /// the root element and flex and grid items.
    pub fn blockify(self) -> Display {
        match self {
            Display::Inline | Display::InlineBlock => Display::Block,
            Display::InlineTable => Display::Table,
            Display::InlineFlex => Display::Flex,
            Display::InlineGrid => Display::Grid,
            Display::InlineGridLanes => Display::GridLanes,
            Display::TableRowGroup
            | Display::TableHeaderGroup
            | Display::TableFooterGroup
            | Display::TableRow
            | Display::TableCell
            | Display::TableColumnGroup
            | Display::TableColumn
            | Display::TableCaption => Display::Block,
            other => other,
        }
    }

    /// Whether boxes of this display type are block-level.
    pub fn is_block_level(self) -> bool {
        matches!(
            self,
            Display::Block
                | Display::ListItem
                | Display::FlowRoot
                | Display::Table
                | Display::Flex
                | Display::Grid
                | Display::GridLanes
        )
    }
}

keywords! {
    /// `position`.
    Position {
        /// `static`.
        Static = "static",
        /// `relative`.
        Relative = "relative",
        /// `absolute`.
        Absolute = "absolute",
        /// `fixed` (repeated on every page in paged media).
        Fixed = "fixed",
        /// `sticky` (behaves as relative in paged media).
        Sticky = "sticky",
        /// `running(name)` (CSS GCPM 3): out of the flow, shown in page-margin boxes by
        /// `content: element(name)`; the name is [`ComputedStyle::running`].
        Running = "-a11y-running",
    }
}

keywords! {
    /// `float`.
    Float {
        /// `none`.
        None = "none",
        /// `left` or `inline-start`.
        Left = "left" | "inline-start",
        /// `right` or `inline-end`.
        Right = "right" | "inline-end",
        /// `footnote` (CSS GCPM 3): moved to the footnote area at the bottom of the page,
        /// leaving a `::footnote-call` in its place.
        Footnote = "footnote",
    }
}

keywords! {
    /// `clear`.
    Clear {
        /// `none`.
        None = "none",
        /// `left`.
        Left = "left" | "inline-start",
        /// `right`.
        Right = "right" | "inline-end",
        /// `both`.
        Both = "both",
    }
}

keywords! {
    /// `visibility`.
    Visibility {
        /// `visible`.
        Visible = "visible",
        /// `hidden`.
        Hidden = "hidden",
        /// `collapse`.
        Collapse = "collapse",
    }
}

keywords! {
    /// `font-style`.
    FontStyle {
        /// `normal`.
        Normal = "normal",
        /// `italic`.
        Italic = "italic",
        /// `oblique`.
        Oblique = "oblique",
    }
}

keywords! {
    /// `text-align`.
    TextAlign {
        /// `start`.
        Start = "start",
        /// `end`.
        End = "end",
        /// `left`.
        Left = "left" | "-webkit-left",
        /// `right`.
        Right = "right" | "-webkit-right",
        /// `center`.
        Center = "center" | "-webkit-center",
        /// `justify`.
        Justify = "justify",
        /// `match-parent`.
        MatchParent = "match-parent",
        /// The UA style of `th` (HTML, section 15.3.8): `center`, unless the parent's
        /// `text-align` is not `start`, which is then inherited. Resolved by the cascade.
        ThCenter = "-a11y-th-center",
    }
}

keywords! {
    /// `text-transform`.
    TextTransform {
        /// `none`.
        None = "none",
        /// `uppercase`.
        Uppercase = "uppercase",
        /// `lowercase`.
        Lowercase = "lowercase",
        /// `capitalize`.
        Capitalize = "capitalize",
    }
}

keywords! {
    /// `white-space`, with the CSS Text 4 shorthand values reduced to the CSS 2 set.
    WhiteSpace {
        /// `normal`.
        Normal = "normal",
        /// `nowrap`.
        Nowrap = "nowrap",
        /// `pre`.
        Pre = "pre",
        /// `pre-wrap`.
        PreWrap = "pre-wrap",
        /// `pre-line`.
        PreLine = "pre-line",
        /// `break-spaces`.
        BreakSpaces = "break-spaces",
    }
}

impl WhiteSpace {
    /// Whether white space is preserved (not collapsed).
    pub fn preserves_spaces(self) -> bool {
        matches!(self, Self::Pre | Self::PreWrap | Self::BreakSpaces)
    }

    /// Whether lines may wrap.
    pub fn wraps(self) -> bool {
        !matches!(self, Self::Nowrap | Self::Pre)
    }
}

keywords! {
    /// `direction`.
    Direction {
        /// `ltr`.
        Ltr = "ltr",
        /// `rtl`.
        Rtl = "rtl",
    }
}

keywords! {
    /// `unicode-bidi`.
    UnicodeBidi {
        /// `normal`.
        Normal = "normal",
        /// `embed`.
        Embed = "embed",
        /// `isolate`.
        Isolate = "isolate",
        /// `bidi-override`.
        BidiOverride = "bidi-override",
        /// `isolate-override`.
        IsolateOverride = "isolate-override",
        /// `plaintext`.
        Plaintext = "plaintext",
    }
}

keywords! {
    /// `border-*-style`.
    BorderStyle {
        /// `none`.
        None = "none",
        /// `hidden`.
        Hidden = "hidden",
        /// `solid`.
        Solid = "solid",
        /// `dashed`.
        Dashed = "dashed",
        /// `dotted`.
        Dotted = "dotted",
        /// `double`.
        Double = "double",
        /// `groove`.
        Groove = "groove",
        /// `ridge`.
        Ridge = "ridge",
        /// `inset`.
        Inset = "inset",
        /// `outset`.
        Outset = "outset",
    }
}

keywords! {
    /// `box-sizing`.
    BoxSizing {
        /// `content-box`.
        ContentBox = "content-box",
        /// `border-box`.
        BorderBox = "border-box",
    }
}

keywords! {
    /// `list-style-position`.
    ListStylePosition {
        /// `outside`.
        Outside = "outside",
        /// `inside`.
        Inside = "inside",
    }
}

keywords! {
    /// `break-before` and `break-after` (and the legacy `page-break-*`).
    BreakBetween {
        /// `auto`.
        Auto = "auto",
        /// `avoid`.
        Avoid = "avoid",
        /// `avoid-page`.
        AvoidPage = "avoid-page",
        /// `page` (and legacy `always`).
        Page = "page" | "always",
        /// `left`.
        Left = "left",
        /// `right`.
        Right = "right",
        /// `recto`.
        Recto = "recto",
        /// `verso`.
        Verso = "verso",
        /// `column`, which has no effect without multi-column layout.
        Column = "column",
        /// `avoid-column`.
        AvoidColumn = "avoid-column",
    }
}

keywords! {
    /// `break-inside`.
    BreakInside {
        /// `auto`.
        Auto = "auto",
        /// `avoid`.
        Avoid = "avoid",
        /// `avoid-page`.
        AvoidPage = "avoid-page",
        /// `avoid-column`.
        AvoidColumn = "avoid-column",
    }
}

keywords! {
    /// `column-fill`.
    ColumnFill {
        /// `balance`.
        Balance = "balance",
        /// `balance-all`.
        BalanceAll = "balance-all",
        /// `auto`.
        Auto = "auto",
    }
}

keywords! {
    /// `column-wrap` (CSS Multi-column Layout 2).
    ColumnWrap {
        /// `auto`: `wrap` with a `column-height`, `nowrap` otherwise.
        Auto = "auto",
        /// `nowrap`.
        Nowrap = "nowrap",
        /// `wrap`.
        Wrap = "wrap",
    }
}

keywords! {
    /// `column-span`.
    ColumnSpan {
        /// `none`.
        None = "none",
        /// `all`.
        All = "all",
    }
}

keywords! {
    /// `appearance`: whether controls are drawn as such. Every other value is `auto`.
    Appearance {
        /// `none`.
        None = "none",
        /// `auto`.
        Auto = "auto" | "textfield" | "menulist-button" | "searchfield" | "textarea" | "checkbox" | "radio" | "menulist" | "listbox" | "meter" | "progress-bar" | "button",
    }
}

keywords! {
    /// `box-decoration-break`.
    BoxDecorationBreak {
        /// `slice`.
        Slice = "slice",
        /// `clone`.
        Clone = "clone",
    }
}

keywords! {
    /// `border-collapse`.
    BorderCollapse {
        /// `separate`.
        Separate = "separate",
        /// `collapse`.
        Collapse = "collapse",
    }
}

keywords! {
    /// `caption-side`.
    CaptionSide {
        /// `top`.
        Top = "top",
        /// `bottom`.
        Bottom = "bottom",
    }
}

keywords! {
    /// `table-layout`.
    TableLayout {
        /// `auto`.
        Auto = "auto",
        /// `fixed`.
        Fixed = "fixed",
    }
}

keywords! {
    /// `flex-direction`.
    FlexDirection {
        /// `row`.
        Row = "row",
        /// `row-reverse`.
        RowReverse = "row-reverse",
        /// `column`.
        Column = "column",
        /// `column-reverse`.
        ColumnReverse = "column-reverse",
    }
}

keywords! {
    /// `flex-wrap`.
    FlexWrap {
        /// `nowrap`.
        Nowrap = "nowrap",
        /// `wrap`.
        Wrap = "wrap",
        /// `wrap-reverse`.
        WrapReverse = "wrap-reverse",
    }
}

keywords! {
    /// `justify-content` and `align-content`.
    ContentAlign {
        /// `normal`.
        Normal = "normal",
        /// `flex-start` or `start`.
        Start = "flex-start" | "start" | "left",
        /// `flex-end` or `end`.
        End = "flex-end" | "end" | "right",
        /// `center`.
        Center = "center",
        /// `space-between`.
        SpaceBetween = "space-between",
        /// `space-around`.
        SpaceAround = "space-around",
        /// `space-evenly`.
        SpaceEvenly = "space-evenly",
        /// `stretch`.
        Stretch = "stretch",
    }
}

keywords! {
    /// `align-items` and `align-self` (`auto` only applies to `align-self`).
    ItemAlign {
        /// `normal` (or `auto` for `align-self`).
        Normal = "normal" | "auto",
        /// `stretch`.
        Stretch = "stretch",
        /// `flex-start` or `start`.
        Start = "flex-start" | "start" | "self-start",
        /// `flex-end` or `end`.
        End = "flex-end" | "end" | "self-end",
        /// `center`.
        Center = "center",
        /// `baseline`.
        Baseline = "baseline",
    }
}

keywords! {
    /// `overflow-x` and `overflow-y`.
    Overflow {
        /// `visible`.
        Visible = "visible",
        /// `hidden`.
        Hidden = "hidden",
        /// `clip`.
        Clip = "clip",
        /// `scroll`.
        Scroll = "scroll",
        /// `auto`.
        Auto = "auto",
    }
}

impl Overflow {
    /// Whether the box clips its content (in paged media, every value but `visible`).
    pub fn clips(self) -> bool {
        self != Overflow::Visible
    }

    /// Whether the box is a scroll container (which establishes a block formatting
    /// context): `hidden`, `scroll` and `auto`.
    pub fn scrolls(self) -> bool {
        matches!(self, Overflow::Hidden | Overflow::Scroll | Overflow::Auto)
    }
}

keywords! {
    /// `overflow-wrap` (and the legacy `word-wrap`).
    OverflowWrap {
        /// `normal`.
        Normal = "normal",
        /// `anywhere`.
        Anywhere = "anywhere",
        /// `break-word`.
        BreakWord = "break-word",
    }
}

keywords! {
    /// `hyphens`.
    Hyphens {
        /// `manual`.
        Manual = "manual",
        /// `none`.
        None = "none",
        /// `auto`.
        Auto = "auto",
    }
}

/// `font-weight`, 1 to 1000.
fn font_weight<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<u16> {
    let parent = ctx.parent_font_weight;
    if let Ok(w) = input.try_parse(ident) {
        return Ok(match w.as_str() {
            "normal" => 400,
            "bold" => 700,
            // CSS Fonts 4, table of relative weights.
            "bolder" => match parent {
                0..350 => 400,
                350..550 => 700,
                _ => 900,
            },
            "lighter" => match parent {
                0..550 => 100,
                550..750 => 400,
                _ => 700,
            },
            _ => return err(),
        });
    }
    let n = number(input, &ctx.lengths)?;
    if (1.0..=1000.0).contains(&n) {
        Ok(n.round() as u16)
    } else {
        err()
    }
}

/// `font-size`; relative units and percentages refer to the parent's font size.
fn font_size<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<f32> {
    let parent = ctx.parent_font_size;
    if let Ok(k) = input.try_parse(ident) {
        // CSS Fonts 4 absolute-size scale with a 16px medium.
        return Ok(match k.as_str() {
            "xx-small" => 9.0,
            "x-small" => 10.0,
            "small" => 13.0,
            "medium" => 16.0,
            "large" => 18.0,
            "x-large" => 24.0,
            "xx-large" => 32.0,
            "xxx-large" => 48.0,
            "larger" => parent * 1.2,
            "smaller" => parent / 1.2,
            "math" => parent,
            _ => return err(),
        });
    }
    let lengths = LengthContext {
        em: parent,
        ..ctx.lengths
    };
    let l = length_percentage(input, &lengths)?;
    let v = l.resolve(parent);
    if v < 0.0 { err() } else { Ok(v) }
}

/// `font-family`: a list of family names, lowercased generic families kept as is.
fn font_family<'i>(input: &mut Parser<'i>, _ctx: &ComputeContext) -> PResult<Vec<String>> {
    let mut families = Vec::new();
    loop {
        let name = if let Ok(s) =
            input.try_parse(|i| i.expect_string().map(|s| s.as_ref().to_owned()))
        {
            s
        } else {
            let mut words = vec![input.expect_ident()?.as_ref().to_owned()];
            while let Ok(w) = input.try_parse(|i| i.expect_ident().map(|s| s.as_ref().to_owned())) {
                words.push(w);
            }
            words.join(" ")
        };
        families.push(name);
        if input.try_parse(|i| i.expect_comma()).is_err() {
            break;
        }
    }
    Ok(families)
}

/// `line-height`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LineHeight {
    /// `normal`.
    Normal,
    /// A multiple of the font size (inherited as the number).
    Number(f32),
    /// An absolute line height in pixels.
    Length(f32),
}

fn line_height<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<LineHeight> {
    if input
        .try_parse(|i| i.expect_ident_matching("normal"))
        .is_ok()
    {
        return Ok(LineHeight::Normal);
    }
    if let Ok(n) = input.try_parse(|i| number(i, &ctx.lengths)) {
        return if n < 0.0 {
            err()
        } else {
            Ok(LineHeight::Number(n))
        };
    }
    let l = length_percentage(input, &ctx.lengths)?;
    Ok(LineHeight::Length(l.resolve(ctx.lengths.em)))
}

/// `vertical-align`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VerticalAlign {
    /// A keyword (`baseline`, `middle`, `top`, `sub`, ...), lowercased.
    Keyword(&'static str),
    /// A length, or a percentage of the line height.
    Length(LengthPercentage),
}

fn vertical_align<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<VerticalAlign> {
    if let Ok(k) = input.try_parse(ident) {
        const KEYWORDS: [&str; 8] = [
            "baseline",
            "sub",
            "super",
            "text-top",
            "text-bottom",
            "middle",
            "top",
            "bottom",
        ];
        return KEYWORDS
            .iter()
            .find(|&&w| w == k)
            .map(|&w| VerticalAlign::Keyword(w))
            .ok_or(ParseError::custom(()));
    }
    Ok(VerticalAlign::Length(length_percentage(
        input,
        &ctx.lengths,
    )?))
}

/// `text-decoration-line` as flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TextDecorationLine {
    /// `underline`.
    pub underline: bool,
    /// `overline`.
    pub overline: bool,
    /// `line-through`.
    pub line_through: bool,
}

fn text_decoration_line<'i>(
    input: &mut Parser<'i>,
    _ctx: &ComputeContext,
) -> PResult<TextDecorationLine> {
    let mut d = TextDecorationLine::default();
    let first = ident(input)?;
    if first == "none" {
        return Ok(d);
    }
    let mut word = Some(first);
    while let Some(w) = word {
        match w.as_str() {
            "underline" => d.underline = true,
            "overline" => d.overline = true,
            "line-through" => d.line_through = true,
            "blink" => {}
            _ => return err(),
        }
        word = input.try_parse(ident).ok();
    }
    Ok(d)
}

/// `contain` as flags (CSS Containment 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Contain {
    /// Size containment: the box is sized as if empty, and is monolithic.
    pub size: bool,
    /// Inline-size containment.
    pub inline_size: bool,
    /// Layout containment: an independent formatting context and the containing
    /// block of positioned descendants.
    pub layout: bool,
    /// Paint containment: like layout containment, and descendants are clipped.
    pub paint: bool,
    /// Style containment.
    pub style: bool,
}

/// One 2D transform function.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TransformFunction {
    /// `translate()` and its variants; percentages of the border box.
    Translate(LengthPercentage, LengthPercentage),
    /// `scale()` and its variants.
    Scale(f32, f32),
    /// `rotate()`, in degrees, clockwise.
    Rotate(f32),
    /// `skew()` and its variants, in degrees.
    Skew(f32, f32),
    /// `matrix(a, b, c, d, e, f)`.
    Matrix([f32; 6]),
}

/// `transform`: a list of 2D functions (3D ones keep their 2D part or are ignored).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Transform(pub Vec<TransformFunction>);

impl Transform {
    /// Whether there is a transform (it makes a containing block for positioned
    /// descendants, even when it does nothing, as `translate(0)`).
    pub fn is_some(&self) -> bool {
        !self.0.is_empty()
    }

    /// The translation, when the transform is only translations.
    pub fn translation(&self) -> Option<(LengthPercentage, LengthPercentage)> {
        let mut x = LengthPercentage::ZERO;
        let mut y = LengthPercentage::ZERO;
        for f in &self.0 {
            let TransformFunction::Translate(tx, ty) = f else {
                return None;
            };
            x = LengthPercentage {
                px: x.px + tx.px,
                fraction: x.fraction + tx.fraction,
            };
            y = LengthPercentage {
                px: y.px + ty.px,
                fraction: y.fraction + ty.fraction,
            };
        }
        Some((x, y))
    }

    /// The matrix `(a, b, c, d, e, f)` for a border box of `width` x `height`, about
    /// `origin` (from its top left corner).
    pub fn matrix(&self, width: f32, height: f32, origin: (f32, f32)) -> [f32; 6] {
        let mul = |m: [f32; 6], n: [f32; 6]| {
            [
                m[0] * n[0] + m[2] * n[1],
                m[1] * n[0] + m[3] * n[1],
                m[0] * n[2] + m[2] * n[3],
                m[1] * n[2] + m[3] * n[3],
                m[0] * n[4] + m[2] * n[5] + m[4],
                m[1] * n[4] + m[3] * n[5] + m[5],
            ]
        };
        let (ox, oy) = origin;
        let mut m = [1.0, 0.0, 0.0, 1.0, ox, oy];
        for f in &self.0 {
            let n = match *f {
                TransformFunction::Translate(x, y) => {
                    [1.0, 0.0, 0.0, 1.0, x.resolve(width), y.resolve(height)]
                }
                TransformFunction::Scale(x, y) => [x, 0.0, 0.0, y, 0.0, 0.0],
                TransformFunction::Rotate(deg) => {
                    let (sin, cos) = deg.to_radians().sin_cos();
                    [cos, sin, -sin, cos, 0.0, 0.0]
                }
                TransformFunction::Skew(x, y) => [
                    1.0,
                    y.to_radians().tan(),
                    x.to_radians().tan(),
                    1.0,
                    0.0,
                    0.0,
                ],
                TransformFunction::Matrix(n) => n,
            };
            m = mul(m, n);
        }
        mul(m, [1.0, 0.0, 0.0, 1.0, -ox, -oy])
    }
}

fn transform<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<Transform> {
    if input.try_parse(|i| i.expect_ident_matching("none")).is_ok() {
        return Ok(Transform::default());
    }
    let angle = |i: &mut Parser<'i>| -> PResult<f32> {
        match i.next()?.clone() {
            Token::Dimension { value, unit, .. } => Ok(match unit.to_ascii_lowercase().as_str() {
                "deg" => value,
                "rad" => value.to_degrees(),
                "grad" => value * 0.9,
                "turn" => value * 360.0,
                _ => return err(),
            }),
            Token::Number { value: 0.0, .. } => Ok(0.0),
            _ => err(),
        }
    };
    let number = |i: &mut Parser<'i>| -> PResult<f32> {
        match i.next()?.clone() {
            Token::Number { value, .. } => Ok(value),
            Token::Percentage { unit_value, .. } => Ok(unit_value),
            _ => err(),
        }
    };
    let comma = |i: &mut Parser<'i>| i.try_parse(|i| i.expect_comma()).is_ok();
    let mut out = Vec::new();
    while !input.is_exhausted() {
        let name = match input.next()?.clone() {
            Token::Function(name) => name.to_ascii_lowercase(),
            _ => return err(),
        };
        let f = input.parse_nested_block(|i| {
            use TransformFunction as T;
            let zero = LengthPercentage::ZERO;
            Ok(match name.as_str() {
                "translate" => {
                    let x = lp(i, ctx)?;
                    let y = if comma(i) { lp(i, ctx)? } else { zero };
                    Some(T::Translate(x, y))
                }
                "translatex" => Some(T::Translate(lp(i, ctx)?, zero)),
                "translatey" => Some(T::Translate(zero, lp(i, ctx)?)),
                "translate3d" => {
                    let x = lp(i, ctx)?;
                    comma(i);
                    let y = lp(i, ctx)?;
                    while i.next().is_ok() {}
                    Some(T::Translate(x, y))
                }
                "translatez" | "perspective" => {
                    while i.next().is_ok() {}
                    None
                }
                "scale" => {
                    let x = number(i)?;
                    let y = if comma(i) { number(i)? } else { x };
                    Some(T::Scale(x, y))
                }
                "scalex" => Some(T::Scale(number(i)?, 1.0)),
                "scaley" => Some(T::Scale(1.0, number(i)?)),
                "rotate" | "rotatez" => Some(T::Rotate(angle(i)?)),
                "skew" => {
                    let x = angle(i)?;
                    let y = if comma(i) { angle(i)? } else { 0.0 };
                    Some(T::Skew(x, y))
                }
                "skewx" => Some(T::Skew(angle(i)?, 0.0)),
                "skewy" => Some(T::Skew(0.0, angle(i)?)),
                "matrix" => {
                    let mut m = [0.0; 6];
                    for (k, v) in m.iter_mut().enumerate() {
                        if k > 0 {
                            i.expect_comma()?;
                        }
                        *v = number(i)?;
                    }
                    Some(T::Matrix(m))
                }
                _ => return err(),
            })
        })?;
        // (A no-op function still makes a containing block.)
        out.push(f.unwrap_or(TransformFunction::Translate(
            LengthPercentage::ZERO,
            LengthPercentage::ZERO,
        )));
    }
    if out.is_empty() {
        err()
    } else {
        Ok(Transform(out))
    }
}

fn contain<'i>(input: &mut Parser<'i>, _ctx: &ComputeContext) -> PResult<Contain> {
    let mut c = Contain::default();
    let first = ident(input)?;
    match first.as_str() {
        "none" => return Ok(c),
        "strict" | "content" => {
            c.size = first == "strict";
            c.layout = true;
            c.paint = true;
            c.style = true;
            return Ok(c);
        }
        _ => {}
    }
    let mut word = Some(first);
    while let Some(w) = word {
        match w.as_str() {
            "size" => c.size = true,
            "inline-size" => c.inline_size = true,
            "layout" => c.layout = true,
            "paint" => c.paint = true,
            "style" => c.style = true,
            _ => return err(),
        }
        word = input.try_parse(ident).ok();
    }
    if c.size && c.inline_size {
        return err();
    }
    Ok(c)
}

/// `list-style-type`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListStyleType {
    /// `none`.
    None,
    /// A counter style name, lowercased (`disc`, `decimal`, `lower-roman`, ...).
    Named(String),
    /// A string used as the marker.
    String(String),
}

fn list_style_type<'i>(input: &mut Parser<'i>, _ctx: &ComputeContext) -> PResult<ListStyleType> {
    if let Ok(s) = input.try_parse(|i| i.expect_string().map(|s| s.as_ref().to_owned())) {
        return Ok(ListStyleType::String(s));
    }
    let name = ident(input)?;
    Ok(if name == "none" {
        ListStyleType::None
    } else {
        ListStyleType::Named(name)
    })
}

/// `quotes` (CSS Generated Content 3, section 3.1).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Quotes {
    /// `auto`: the marks of the content's language.
    #[default]
    Auto,
    /// `none`: quotes generate no marks.
    None,
    /// `match-parent`: the parent's marks (with `auto` for the parent's language).
    MatchParent,
    /// Pairs of open and close marks, by nesting level.
    Pairs(Vec<(String, String)>),
}

/// The quote marks of a language (`auto`, from CLDR as browsers use them): the open and
/// close marks of the outer and of the nested level.
pub fn language_quotes(lang: Option<&str>) -> [(&'static str, &'static str); 2] {
    const EN: [(&str, &str); 2] = [("\u{201c}", "\u{201d}"), ("\u{2018}", "\u{2019}")];
    const GUILLEMETS: [(&str, &str); 2] = [("\u{ab}", "\u{bb}"), ("\u{2039}", "\u{203a}")];
    const LOW: [(&str, &str); 2] = [("\u{201e}", "\u{201c}"), ("\u{201a}", "\u{2018}")];
    const CORNER: [(&str, &str); 2] = [("\u{300c}", "\u{300d}"), ("\u{300e}", "\u{300f}")];
    let Some(lang) = lang else { return EN };
    let lang = lang.to_ascii_lowercase().replace('_', "-");
    let mut tag = lang.as_str();
    loop {
        let found = match tag {
            "fr-ch" | "de-ch" | "it-ch" | "am" | "fa" | "rm" => Some(GUILLEMETS),
            "fr" => Some([("\u{ab}", "\u{bb}"), ("\u{ab}", "\u{bb}")]),
            "el" | "es" | "it" | "ca" | "pt-pt" | "sq" | "hy" => {
                Some([("\u{ab}", "\u{bb}"), ("\u{201c}", "\u{201d}")])
            }
            "ru" | "uk" | "be" => Some([("\u{ab}", "\u{bb}"), ("\u{201e}", "\u{201c}")]),
            "nb" | "nn" | "no" => Some([("\u{ab}", "\u{bb}"), ("\u{2018}", "\u{2019}")]),
            "de" | "cs" | "sk" | "sl" | "lt" | "is" | "et" | "lb" => Some(LOW),
            "pl" | "ro" | "hr" | "bs" => Some([("\u{201e}", "\u{201d}"), ("\u{ab}", "\u{bb}")]),
            "bg" | "ka" => Some([("\u{201e}", "\u{201c}"), ("\u{201e}", "\u{201c}")]),
            "hu" => Some([("\u{201e}", "\u{201d}"), ("\u{bb}", "\u{ab}")]),
            "sv" | "fi" => Some([("\u{201d}", "\u{201d}"), ("\u{2019}", "\u{2019}")]),
            "he" => Some([("\u{201d}", "\u{201d}"), ("\u{2019}", "\u{2019}")]),
            "ar" => Some([("\u{201d}", "\u{201c}"), ("\u{2019}", "\u{2018}")]),
            "nl" => Some([("\u{2018}", "\u{2019}"), ("\u{2018}", "\u{2019}")]),
            "ja" | "zh-hant" | "zh-tw" | "zh-hk" | "zh-mo" => Some(CORNER),
            _ => None,
        };
        if let Some(q) = found {
            return q;
        }
        match tag.rfind('-') {
            Some(i) => tag = &tag[..i],
            None => return EN,
        }
    }
}

fn quotes<'i>(input: &mut Parser<'i>, _ctx: &ComputeContext) -> PResult<Quotes> {
    if input.try_parse(|i| i.expect_ident_matching("auto")).is_ok() {
        return Ok(Quotes::Auto);
    }
    if input.try_parse(|i| i.expect_ident_matching("none")).is_ok() {
        return Ok(Quotes::None);
    }
    if input
        .try_parse(|i| i.expect_ident_matching("match-parent"))
        .is_ok()
    {
        return Ok(Quotes::MatchParent);
    }
    let mut pairs = Vec::new();
    while !input.is_exhausted() {
        let open = input.expect_string()?.as_ref().to_owned();
        let close = input.expect_string()?.as_ref().to_owned();
        pairs.push((open, close));
    }
    if pairs.is_empty() {
        return err();
    }
    Ok(Quotes::Pairs(pairs))
}

/// One item of the `content` property.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContentItem {
    /// A string.
    String(String),
    /// `attr(name)`.
    Attr(String),
    /// `counter(name, style)`.
    Counter(String, Option<String>),
    /// `counters(name, separator, style)`.
    Counters(String, String, Option<String>),
    /// `open-quote`, `close-quote`, `no-open-quote` or `no-close-quote`.
    Quote(String),
    /// `url(...)`, an image.
    Url(String),
    /// `element(name, policy)` (CSS GCPM 3), in page-margin boxes: a running element.
    Element(String, Option<String>),
    /// `string(name, policy)` (CSS GCPM 3), in page-margin boxes: a named string.
    NamedString(String, Option<String>),
    /// `content(text | before | after | first-letter | marker)`, in `string-set`.
    ContentOf(String),
    /// `target-counter(target, name, style)` (CSS GCPM 3).
    TargetCounter(TargetRef, String, Option<String>),
    /// `target-counters(target, name, separator, style)`.
    TargetCounters(TargetRef, String, String, Option<String>),
    /// `target-text(target, content | before | after | first-letter)`.
    TargetText(TargetRef, String),
    /// `leader(dotted | solid | space | <string>)` (CSS GCPM 3): the pattern that fills the
    /// rest of the line.
    Leader(String),
}

/// The element a `target-counter()` or `target-text()` refers to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetRef {
    /// `attr(name)`: the URL in an attribute of the element (`href`).
    Attr(String),
    /// A URL (`url(#id)` or a string).
    Url(String),
}

/// `content`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Content {
    /// `normal`.
    #[default]
    Normal,
    /// `none`.
    None,
    /// A list of items, with optional alternative text after `/`.
    Items(Vec<ContentItem>, Option<String>),
}

fn content<'i>(input: &mut Parser<'i>, _ctx: &ComputeContext) -> PResult<Content> {
    let keyword = input.try_parse(|i| match ident(i)?.as_str() {
        "normal" => Ok(Content::Normal),
        "none" => Ok(Content::None),
        _ => err(),
    });
    if let Ok(k) = keyword {
        return Ok(k);
    }
    let mut items = Vec::new();
    let mut alt = None;
    while !input.is_exhausted() {
        if input.try_parse(|i| i.expect_delim('/')).is_ok() {
            let mut text = String::new();
            while let Ok(s) = input.try_parse(|i| i.expect_string().map(|s| s.as_ref().to_owned()))
            {
                text.push_str(&s);
            }
            alt = Some(text);
            break;
        }
        items.push(content_item(input)?);
    }
    if items.is_empty() {
        return err();
    }
    Ok(Content::Items(items, alt))
}

/// An optional `, <ident>` argument.
fn optional_ident<'i>(input: &mut Parser<'i>) -> Option<String> {
    input
        .try_parse(|i| -> PResult<String> {
            i.expect_comma()?;
            ident(i)
        })
        .ok()
}

/// The first argument of `target-counter()` and friends: `attr(name)`, `url(...)` or a
/// string.
fn target_ref<'i>(input: &mut Parser<'i>) -> PResult<TargetRef> {
    let token = input.next()?.clone();
    match token {
        Token::QuotedString(s) | Token::UnquotedUrl(s) => Ok(TargetRef::Url(s.as_ref().to_owned())),
        Token::Function(f) if f.eq_ignore_ascii_case("url") => {
            input.parse_nested_block(|i| Ok(TargetRef::Url(i.expect_string()?.as_ref().to_owned())))
        }
        Token::Function(f) if f.eq_ignore_ascii_case("attr") => input.parse_nested_block(|i| {
            let name = i.expect_ident()?.as_ref().to_owned();
            // An optional type (`attr(href url)`).
            let _ = i.try_parse(|i| i.expect_ident().map(|_| ()));
            Ok(TargetRef::Attr(name))
        }),
        _ => err(),
    }
}

/// One item of `content` or of a `string-set` value.
/// The prefix of the image source a `linear-gradient()` in `content` becomes; the rest is
/// the gradient's CSS text ([`parse_gradient_url`]).
pub const GRADIENT_URL_PREFIX: &str = "a11y-pdf-gradient:";

/// The gradient of an image source made from a `linear-gradient()` in `content`. Relative
/// lengths use the initial font size and `currentcolor` is black.
pub fn parse_gradient_url(src: &str) -> Option<LinearGradient> {
    let css = src.strip_prefix(GRADIENT_URL_PREFIX)?;
    let ctx = ComputeContext {
        lengths: LengthContext {
            em: 16.0,
            rem: 16.0,
            vw: 0.0,
            vh: 0.0,
        },
        parent_font_size: 16.0,
        parent_font_weight: 400,
        color: Rgba::BLACK,
    };
    super::values::parse_all(css, |i| {
        i.expect_function_matching("linear-gradient")?;
        i.parse_nested_block(|i| linear_gradient(i, &ctx))
    })
}

fn content_item<'i>(input: &mut Parser<'i>) -> PResult<ContentItem> {
    let start = input.position();
    let token = input.next()?.clone();
    Ok(match token {
        Token::QuotedString(s) => ContentItem::String(s.as_ref().to_owned()),
        Token::UnquotedUrl(u) => ContentItem::Url(u.as_ref().to_owned()),
        Token::Ident(k) => match k.to_ascii_lowercase().as_str() {
            q @ ("open-quote" | "close-quote" | "no-open-quote" | "no-close-quote") => {
                ContentItem::Quote(q.to_owned())
            }
            _ => return err(),
        },
        Token::Function(f) if f.eq_ignore_ascii_case("linear-gradient") => {
            input.parse_nested_block(|i| {
                rest_of_layers(i);
                Ok(())
            })?;
            ContentItem::Url(format!("{GRADIENT_URL_PREFIX}{}", input.slice_from(start)))
        }
        Token::Function(f) => {
            let f = f.to_ascii_lowercase();
            input.parse_nested_block(|i| -> PResult<ContentItem> {
                match f.as_str() {
                    // The first image of the set.
                    "image-set" | "-webkit-image-set" => {
                        let item = content_item(i)?;
                        rest_of_layers(i);
                        match item {
                            ContentItem::Url(_) => Ok(item),
                            ContentItem::String(u) => Ok(ContentItem::Url(u)),
                            _ => err(),
                        }
                    }
                    "attr" => Ok(ContentItem::Attr(i.expect_ident()?.as_ref().to_owned())),
                    "url" => Ok(ContentItem::Url(i.expect_string()?.as_ref().to_owned())),
                    "counter" => {
                        let name = i.expect_ident()?.as_ref().to_owned();
                        Ok(ContentItem::Counter(name, optional_ident(i)))
                    }
                    "counters" => {
                        let name = i.expect_ident()?.as_ref().to_owned();
                        i.expect_comma()?;
                        let sep = i.expect_string()?.as_ref().to_owned();
                        Ok(ContentItem::Counters(name, sep, optional_ident(i)))
                    }
                    "element" => {
                        let name = i.expect_ident()?.as_ref().to_owned();
                        Ok(ContentItem::Element(name, optional_ident(i)))
                    }
                    "string" => {
                        let name = i.expect_ident()?.as_ref().to_owned();
                        Ok(ContentItem::NamedString(name, optional_ident(i)))
                    }
                    "content" => {
                        let what = i.try_parse(ident).unwrap_or_else(|_| "text".to_owned());
                        match what.as_str() {
                            "text" | "before" | "after" | "first-letter" | "marker" => {
                                Ok(ContentItem::ContentOf(what))
                            }
                            _ => err(),
                        }
                    }
                    "target-counter" => {
                        let target = target_ref(i)?;
                        i.expect_comma()?;
                        let name = i.expect_ident()?.as_ref().to_owned();
                        Ok(ContentItem::TargetCounter(target, name, optional_ident(i)))
                    }
                    "target-counters" => {
                        let target = target_ref(i)?;
                        i.expect_comma()?;
                        let name = i.expect_ident()?.as_ref().to_owned();
                        i.expect_comma()?;
                        let sep = i.expect_string()?.as_ref().to_owned();
                        Ok(ContentItem::TargetCounters(
                            target,
                            name,
                            sep,
                            optional_ident(i),
                        ))
                    }
                    "leader" => {
                        let pattern = match i.next()?.clone() {
                            Token::QuotedString(s) => s.as_ref().to_owned(),
                            Token::Ident(k) => match k.to_ascii_lowercase().as_str() {
                                "dotted" => ". ".to_owned(),
                                "solid" => "_".to_owned(),
                                "space" => " ".to_owned(),
                                _ => return err(),
                            },
                            _ => return err(),
                        };
                        if pattern.is_empty() {
                            return err();
                        }
                        Ok(ContentItem::Leader(pattern))
                    }
                    "target-text" => {
                        let target = target_ref(i)?;
                        let what = optional_ident(i).unwrap_or_else(|| "content".to_owned());
                        match what.as_str() {
                            "content" | "before" | "after" | "first-letter" => {
                                Ok(ContentItem::TargetText(target, what))
                            }
                            _ => err(),
                        }
                    }
                    _ => err(),
                }
            })?
        }
        _ => return err(),
    })
}

/// `string-set` (CSS GCPM 3): named strings and their values; `none` is empty.
fn string_set<'i>(
    input: &mut Parser<'i>,
    _ctx: &ComputeContext,
) -> PResult<Vec<(String, Vec<ContentItem>)>> {
    if input.try_parse(|i| i.expect_ident_matching("none")).is_ok() {
        return Ok(Vec::new());
    }
    input.parse_comma_separated(|i| {
        let name = i.expect_ident()?.as_ref().to_owned();
        let mut items = Vec::new();
        while !i.is_exhausted() {
            items.push(content_item(i)?);
        }
        if items.is_empty() {
            return err();
        }
        Ok((name, items))
    })
}

/// `counter-reset`, `counter-increment` and `counter-set`: names with values.
fn counters<'i>(input: &mut Parser<'i>, default: i32) -> PResult<Vec<(String, i32)>> {
    if input.try_parse(|i| i.expect_ident_matching("none")).is_ok() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    while !input.is_exhausted() {
        let name = input.expect_ident()?.as_ref().to_owned();
        let value = input.try_parse(|i| i.expect_integer()).unwrap_or(default);
        out.push((name, value));
    }
    if out.is_empty() { err() } else { Ok(out) }
}

fn counter_reset<'i>(input: &mut Parser<'i>, _ctx: &ComputeContext) -> PResult<Vec<(String, i32)>> {
    counters(input, 0)
}

fn counter_increment<'i>(
    input: &mut Parser<'i>,
    _ctx: &ComputeContext,
) -> PResult<Vec<(String, i32)>> {
    counters(input, 1)
}

fn lp<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<LengthPercentage> {
    length_percentage(input, &ctx.lengths)
}

pub(super) fn non_negative_lp<'i>(
    input: &mut Parser<'i>,
    ctx: &ComputeContext,
) -> PResult<LengthPercentage> {
    let v = length_percentage(input, &ctx.lengths)?;
    // A mixed `calc()` such as `100% - 2em` may be negative only at layout, where it
    // is clamped; only values that are negative for every reference are invalid.
    let negative = (v.px < 0.0 && v.fraction <= 0.0) || (v.fraction < 0.0 && v.px <= 0.0);
    if negative { err() } else { Ok(v) }
}

fn lp_auto<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<LengthPercentageAuto> {
    if input.try_parse(|i| i.expect_ident_matching("auto")).is_ok() {
        return Ok(LengthPercentageAuto::Auto);
    }
    Ok(LengthPercentageAuto::Value(lp(input, ctx)?))
}

/// `width`, `height`, `min-*`: non-negative; intrinsic keywords are treated as `auto`.
fn size<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<LengthPercentageAuto> {
    if let Ok(k) = input.try_parse(ident) {
        return match k.as_str() {
            "auto"
            | "min-content"
            | "max-content"
            | "fit-content"
            | "-webkit-fill-available"
            | "stretch" => Ok(LengthPercentageAuto::Auto),
            _ => err(),
        };
    }
    Ok(LengthPercentageAuto::Value(non_negative_lp(input, ctx)?))
}

fn max_size<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<MaxSize> {
    if let Ok(k) = input.try_parse(ident) {
        return match k.as_str() {
            "none" | "min-content" | "max-content" | "fit-content" => Ok(MaxSize::None),
            _ => err(),
        };
    }
    Ok(MaxSize::Value(non_negative_lp(input, ctx)?))
}

/// `border-*-width`: `thin`, `medium`, `thick` or a non-negative length.
fn border_width<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<f32> {
    if let Ok(k) = input.try_parse(ident) {
        return match k.as_str() {
            "thin" => Ok(1.0),
            "medium" => Ok(3.0),
            "thick" => Ok(5.0),
            _ => err(),
        };
    }
    let v = lp(input, ctx)?;
    if v.has_percentage() || v.px < 0.0 {
        err()
    } else {
        Ok(v.px)
    }
}

keywords! {
    /// `background-origin` and `background-clip`: the box the background image is
    /// positioned in, or the background is painted in.
    BackgroundOrigin {
        /// `padding-box`.
        PaddingBox = "padding-box",
        /// `border-box`.
        BorderBox = "border-box",
        /// `content-box`.
        ContentBox = "content-box",
    }
}

/// `background-repeat`: whether the image repeats along each axis (`space` and `round`
/// repeat it as `repeat` does).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackgroundRepeat {
    /// Repeats horizontally.
    pub x: bool,
    /// Repeats vertically.
    pub y: bool,
}

impl BackgroundRepeat {
    /// `repeat`.
    pub const REPEAT: BackgroundRepeat = BackgroundRepeat { x: true, y: true };
}

/// `background-position`: offsets of the image in its positioning area, where
/// percentages refer to the area's size minus the image's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackgroundPosition {
    /// Horizontal offset.
    pub x: LengthPercentage,
    /// Vertical offset.
    pub y: LengthPercentage,
}

/// `background-size`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BackgroundSize {
    /// `cover`.
    Cover,
    /// `contain`.
    Contain,
    /// Width and height; `None` is `auto`.
    Explicit(Option<LengthPercentage>, Option<LengthPercentage>),
}

/// A background image.
#[derive(Debug, Clone, PartialEq)]
pub enum BackgroundImage {
    /// `url()`.
    Url(String),
    /// `linear-gradient()`.
    Linear(LinearGradient),
}

/// The direction of a linear gradient.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GradientDirection {
    /// An angle in degrees, clockwise from "to top".
    Angle(f32),
    /// `to <corner>`: towards the right (else left) and the bottom (else top).
    Corner {
        /// Towards the right side.
        right: bool,
        /// Towards the bottom side.
        bottom: bool,
    },
}

/// A `linear-gradient()`.
#[derive(Debug, Clone, PartialEq)]
pub struct LinearGradient {
    /// Its direction.
    pub direction: GradientDirection,
    /// Color stops, with their positions on the gradient line when given.
    pub stops: Vec<(Rgba, Option<LengthPercentage>)>,
    /// `repeating-linear-gradient()`: the stops repeat along the gradient line.
    pub repeating: bool,
}

/// The image of the bottom background layer and how it is laid out.
#[derive(Debug, Clone, PartialEq)]
pub struct BackgroundLayer {
    /// The image.
    pub image: BackgroundImage,
    /// `background-repeat`.
    pub repeat: BackgroundRepeat,
    /// `background-position`.
    pub position: BackgroundPosition,
    /// `background-size`.
    pub size: BackgroundSize,
    /// `background-origin`.
    pub origin: BackgroundOrigin,
}

impl ComputedStyle {
    /// The background image with its layout, if the box has one.
    pub fn background_layer(&self) -> Option<BackgroundLayer> {
        self.background_image.as_ref().map(|image| BackgroundLayer {
            image: image.clone(),
            repeat: self.background_repeat,
            position: self.background_position,
            size: self.background_size,
            origin: self.background_origin,
        })
    }
}

/// Skips the rest of a comma-separated list: only the first layer is used.
fn rest_of_layers(input: &mut Parser<'_>) {
    while input.next().is_ok() {}
}

/// `background-image`: the first layer, a `url()` or a (`repeating-`)`linear-gradient()`; other
/// gradients give no image.
fn background_image<'i>(
    input: &mut Parser<'i>,
    ctx: &ComputeContext,
) -> PResult<Option<BackgroundImage>> {
    let image = match input.next()?.clone() {
        Token::UnquotedUrl(u) => Some(BackgroundImage::Url(u.as_ref().to_owned())),
        Token::Ident(k) if k.eq_ignore_ascii_case("none") => None,
        Token::Function(f) if f.eq_ignore_ascii_case("url") => {
            Some(BackgroundImage::Url(input.parse_nested_block(|i| {
                Ok(i.expect_string()?.as_ref().to_owned())
            })?))
        }
        Token::Function(f) if f.eq_ignore_ascii_case("linear-gradient") => Some(
            BackgroundImage::Linear(input.parse_nested_block(|i| linear_gradient(i, ctx))?),
        ),
        Token::Function(f) if f.eq_ignore_ascii_case("repeating-linear-gradient") => {
            let mut g = input.parse_nested_block(|i| linear_gradient(i, ctx))?;
            g.repeating = true;
            Some(BackgroundImage::Linear(g))
        }
        Token::Function(f) if f.to_ascii_lowercase().ends_with("gradient") => {
            input.parse_nested_block(|i| {
                rest_of_layers(i);
                Ok(())
            })?;
            None
        }
        _ => return err(),
    };
    if !input.is_exhausted() {
        input.expect_comma()?;
        rest_of_layers(input);
    }
    Ok(image.filter(|i| !matches!(i, BackgroundImage::Url(u) if u.is_empty())))
}

/// The arguments of `linear-gradient()`.
fn linear_gradient<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<LinearGradient> {
    let angle = |i: &mut Parser<'i>| -> PResult<f32> {
        match i.next()?.clone() {
            Token::Dimension { value, unit, .. } => Ok(match unit.to_ascii_lowercase().as_str() {
                "deg" => value,
                "rad" => value.to_degrees(),
                "grad" => value * 0.9,
                "turn" => value * 360.0,
                _ => return err(),
            }),
            Token::Number { value: 0.0, .. } => Ok(0.0),
            _ => err(),
        }
    };
    let to = |i: &mut Parser<'i>| -> PResult<GradientDirection> {
        i.expect_ident_matching("to")?;
        let (mut h, mut v) = (None, None);
        for _ in 0..2 {
            match i.try_parse(ident).as_deref() {
                Ok("left") if h.is_none() => h = Some(false),
                Ok("right") if h.is_none() => h = Some(true),
                Ok("top") if v.is_none() => v = Some(false),
                Ok("bottom") if v.is_none() => v = Some(true),
                Ok(_) => return err(),
                Err(_) => break,
            }
        }
        Ok(match (h, v) {
            (Some(right), Some(bottom)) => GradientDirection::Corner { right, bottom },
            (Some(right), None) => GradientDirection::Angle(if right { 90.0 } else { 270.0 }),
            (None, Some(bottom)) => GradientDirection::Angle(if bottom { 180.0 } else { 0.0 }),
            (None, None) => return err(),
        })
    };
    let direction = if let Ok(a) = input.try_parse(angle) {
        input.expect_comma()?;
        GradientDirection::Angle(a)
    } else if let Ok(d) = input.try_parse(to) {
        input.expect_comma()?;
        d
    } else {
        GradientDirection::Angle(180.0)
    };
    let mut stops = Vec::new();
    loop {
        let c = color(input, ctx.color)?;
        let first = input.try_parse(|i| lp(i, ctx)).ok();
        stops.push((c, first));
        if first.is_some()
            && let Ok(second) = input.try_parse(|i| lp(i, ctx))
        {
            stops.push((c, Some(second)));
        }
        if input.is_exhausted() {
            break;
        }
        input.expect_comma()?;
    }
    if stops.len() < 2 {
        return err();
    }
    Ok(LinearGradient {
        direction,
        stops,
        repeating: false,
    })
}

fn background_repeat<'i>(
    input: &mut Parser<'i>,
    _ctx: &ComputeContext,
) -> PResult<BackgroundRepeat> {
    let axis = |k: &str| match k {
        "repeat" | "space" | "round" => Some(true),
        "no-repeat" => Some(false),
        _ => None,
    };
    let first = ident(input)?;
    let v = match first.as_str() {
        "repeat-x" => BackgroundRepeat { x: true, y: false },
        "repeat-y" => BackgroundRepeat { x: false, y: true },
        k => {
            let x = axis(k).ok_or(ParseError::custom(()))?;
            let y = input
                .try_parse(|i| ident(i).ok().and_then(|k| axis(&k)).ok_or(()))
                .unwrap_or(x);
            BackgroundRepeat { x, y }
        }
    };
    if !input.is_exhausted() {
        input.expect_comma()?;
        rest_of_layers(input);
    }
    Ok(v)
}

/// One keyword of `background-position`: its axis (`None` for `center`) and fraction.
fn position_keyword(k: &str) -> Option<(Option<bool>, f32)> {
    match k {
        "left" => Some((Some(true), 0.0)),
        "right" => Some((Some(true), 1.0)),
        "top" => Some((Some(false), 0.0)),
        "bottom" => Some((Some(false), 1.0)),
        "center" => Some((None, 0.5)),
        _ => None,
    }
}

fn background_position<'i>(
    input: &mut Parser<'i>,
    ctx: &ComputeContext,
) -> PResult<BackgroundPosition> {
    // Keywords and lengths; in the three- and four-value forms a keyword may be
    // followed by an offset from that side.
    enum Item {
        Key(Option<bool>, f32),
        Len(LengthPercentage),
    }
    let mut items = Vec::new();
    while items.len() < 4 {
        if let Ok(k) = input.try_parse(ident) {
            let (axis, f) = position_keyword(&k).ok_or(ParseError::custom(()))?;
            items.push(Item::Key(axis, f));
        } else if let Ok(l) = input.try_parse(|i| lp(i, ctx)) {
            items.push(Item::Len(l));
        } else {
            break;
        }
    }
    if items.is_empty() {
        return err();
    }
    enum Part {
        Key(Option<bool>, f32, Option<LengthPercentage>),
        Len(LengthPercentage),
    }
    let offsets = items.len() > 2;
    let mut parts = Vec::new();
    let mut it = items.into_iter().peekable();
    while let Some(item) = it.next() {
        match item {
            Item::Key(axis, f) => {
                let offset = match it.peek() {
                    Some(Item::Len(l)) if offsets && axis.is_some() => {
                        let l = *l;
                        it.next();
                        Some(l)
                    }
                    _ => None,
                };
                parts.push(Part::Key(axis, f, offset));
            }
            Item::Len(l) => parts.push(Part::Len(l)),
        }
    }
    let from = |f: f32, offset: Option<LengthPercentage>| {
        let o = offset.unwrap_or(LengthPercentage::ZERO);
        if f == 1.0 {
            LengthPercentage {
                px: -o.px,
                fraction: 1.0 - o.fraction,
            }
        } else {
            LengthPercentage {
                px: o.px,
                fraction: f + o.fraction,
            }
        }
    };
    let center = LengthPercentage {
        px: 0.0,
        fraction: 0.5,
    };
    let (mut x, mut y) = (None, None);
    let mut centers = 0;
    for (i, part) in parts.iter().enumerate() {
        match *part {
            Part::Len(l) if i == 0 => x = Some(l),
            Part::Len(l) => y = Some(l),
            Part::Key(Some(true), f, o) => x = Some(from(f, o)),
            Part::Key(Some(false), f, o) => y = Some(from(f, o)),
            Part::Key(None, _, _) => centers += 1,
        }
    }
    // `center` fills whichever axis is left.
    for _ in 0..centers {
        if x.is_none() {
            x = Some(center);
        } else if y.is_none() {
            y = Some(center);
        }
    }
    if !input.is_exhausted() {
        input.expect_comma()?;
        rest_of_layers(input);
    }
    Ok(BackgroundPosition {
        x: x.unwrap_or(center),
        y: y.unwrap_or(center),
    })
}

fn background_size<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<BackgroundSize> {
    let one = |i: &mut Parser<'i>| -> PResult<Option<LengthPercentage>> {
        if i.try_parse(|i| i.expect_ident_matching("auto")).is_ok() {
            Ok(None)
        } else {
            non_negative_lp(i, ctx).map(Some)
        }
    };
    let v = if input
        .try_parse(|i| i.expect_ident_matching("cover"))
        .is_ok()
    {
        BackgroundSize::Cover
    } else if input
        .try_parse(|i| i.expect_ident_matching("contain"))
        .is_ok()
    {
        BackgroundSize::Contain
    } else {
        let w = one(input)?;
        let h = input.try_parse(one).unwrap_or(None);
        BackgroundSize::Explicit(w, h)
    };
    if !input.is_exhausted() {
        input.expect_comma()?;
        rest_of_layers(input);
    }
    Ok(v)
}

fn rgba<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<Rgba> {
    color(input, ctx.color)
}

/// `color` itself: `currentcolor` means the inherited color.
fn color_property<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<Rgba> {
    color(input, ctx.color)
}

fn opacity<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<f32> {
    let v = match input.try_parse(|i| i.expect_percentage()) {
        Ok(p) => p,
        Err(_) => number(input, &ctx.lengths)?,
    };
    Ok(v.clamp(0.0, 1.0))
}

fn spacing<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<f32> {
    if input
        .try_parse(|i| i.expect_ident_matching("normal"))
        .is_ok()
    {
        return Ok(0.0);
    }
    let v = lp(input, ctx)?;
    if v.has_percentage() { err() } else { Ok(v.px) }
}

fn positive_integer<'i>(input: &mut Parser<'i>, _ctx: &ComputeContext) -> PResult<u32> {
    let n = input.expect_integer()?;
    if n >= 1 { Ok(n as u32) } else { err() }
}

fn integer<'i>(input: &mut Parser<'i>, _ctx: &ComputeContext) -> PResult<i32> {
    Ok(input.expect_integer()?)
}

fn non_negative_number<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<f32> {
    let n = number(input, &ctx.lengths)?;
    if n < 0.0 { err() } else { Ok(n) }
}

/// `filter`: whether there is one (`none` or not). Filters are not applied; they
/// only make containing blocks.
fn filter<'i>(input: &mut Parser<'i>, _ctx: &ComputeContext) -> PResult<bool> {
    if input.try_parse(|i| i.expect_ident_matching("none")).is_ok() {
        return Ok(false);
    }
    let mut any = false;
    while input.next().is_ok() {
        any = true;
    }
    if any { Ok(true) } else { err() }
}

fn page_name<'i>(input: &mut Parser<'i>, _ctx: &ComputeContext) -> PResult<Option<String>> {
    let name = input.expect_ident()?.as_ref().to_owned();
    Ok((!name.eq_ignore_ascii_case("auto")).then_some(name))
}

fn running_name<'i>(input: &mut Parser<'i>, _ctx: &ComputeContext) -> PResult<Option<String>> {
    let name = input.expect_ident()?.as_ref().to_owned();
    Ok((!name.eq_ignore_ascii_case("none")).then_some(name))
}

fn border_spacing<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<(f32, f32)> {
    let h = lp(input, ctx)?;
    let v = input.try_parse(|i| lp(i, ctx)).unwrap_or(h);
    if h.has_percentage() || v.has_percentage() || h.px < 0.0 || v.px < 0.0 {
        return err();
    }
    Ok((h.px, v.px))
}

fn gap<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<LengthPercentage> {
    if input
        .try_parse(|i| i.expect_ident_matching("normal"))
        .is_ok()
    {
        return Ok(LengthPercentage::ZERO);
    }
    non_negative_lp(input, ctx)
}

/// `column-gap`: `normal` (`None`) is 0 in flex and grid containers and 1em in
/// multi-column ones.
fn column_gap<'i>(
    input: &mut Parser<'i>,
    ctx: &ComputeContext,
) -> PResult<Option<LengthPercentage>> {
    if input
        .try_parse(|i| i.expect_ident_matching("normal"))
        .is_ok()
    {
        return Ok(None);
    }
    non_negative_lp(input, ctx).map(Some)
}

/// `column-count`: `auto` or a positive integer.
fn column_count<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<Option<u32>> {
    if input.try_parse(|i| i.expect_ident_matching("auto")).is_ok() {
        return Ok(None);
    }
    positive_integer(input, ctx).map(Some)
}

/// `column-width` and `column-height`: `auto` or a non-negative length.
fn column_width<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<Option<f32>> {
    if input.try_parse(|i| i.expect_ident_matching("auto")).is_ok() {
        return Ok(None);
    }
    let v = non_negative_lp(input, ctx)?;
    if v.has_percentage() {
        err()
    } else {
        Ok(Some(v.px))
    }
}

/// `fit-tolerance` (CSS Grid Layout 3): `normal` (1em, resolved at layout) or a length.
fn fit_tolerance<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<Option<f32>> {
    if input
        .try_parse(|i| i.expect_ident_matching("normal"))
        .is_ok()
    {
        return Ok(None);
    }
    column_width(input, ctx)
}

/// `justify-items`: `legacy` behaves as `normal` (it only matters for `text-align`
/// values this engine does not have).
fn justify_items<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<ItemAlign> {
    if input
        .try_parse(|i| i.expect_ident_matching("legacy"))
        .is_ok()
    {
        return Ok(ItemAlign::Normal);
    }
    ItemAlign::parse(input, ctx)
}

/// `flex-basis`: `content`, or a size (`auto` uses the item's main size).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FlexBasis {
    /// `content`: the size of the item's content, whatever its main size.
    Content,
    /// `auto` or a length or percentage.
    Size(LengthPercentageAuto),
}

fn flex_basis<'i>(input: &mut Parser<'i>, ctx: &ComputeContext) -> PResult<FlexBasis> {
    if input
        .try_parse(|i| i.expect_ident_matching("content"))
        .is_ok()
    {
        return Ok(FlexBasis::Content);
    }
    size(input, ctx).map(FlexBasis::Size)
}

/// Declares the longhand properties: the [`ComputedStyle`] struct, initial values,
/// inheritance, and parsing by name.
macro_rules! longhands {
    ($($name:literal => $field:ident: $ty:ty = $initial:expr, $inherited:literal, $parse:expr;)+) => {
        /// Computed values of every supported longhand property.
        #[derive(Debug, Clone, PartialEq)]
        pub struct ComputedStyle {
            $(
                #[doc = concat!("`", $name, "`.")]
                pub $field: $ty,
            )+
        }

        impl ComputedStyle {
            /// Initial values of every property.
            pub fn initial() -> ComputedStyle {
                ComputedStyle { $($field: $initial,)+ }
            }

            /// Initial values, with inherited properties taken from `parent`.
            pub fn inherit_from(parent: &ComputedStyle) -> ComputedStyle {
                ComputedStyle {
                    $($field: if $inherited { parent.$field.clone() } else { $initial },)+
                }
            }

            /// Copies one property from another style. Returns false for unknown names.
            pub fn copy_property(&mut self, name: &str, from: &ComputedStyle) -> bool {
                match name {
                    $($name => self.$field = from.$field.clone(),)+
                    _ => return false,
                }
                true
            }

            /// Parses and sets one property. Returns `None` for an unknown property and
            /// `Some(false)` for an invalid value (which leaves the style unchanged).
            pub fn set_property(&mut self, name: &str, value: &str, ctx: &ComputeContext) -> Option<bool> {
                match name {
                    $($name => {
                        match super::values::parse_all(value, |i| ($parse)(i, ctx)) {
                            Some(v) => { self.$field = v; Some(true) }
                            None => Some(false),
                        }
                    })+
                    _ => None,
                }
            }
        }

        /// Whether a longhand property is inherited; `None` if it is unknown.
        pub fn is_inherited(name: &str) -> Option<bool> {
            match name {
                $($name => Some($inherited),)+
                _ => None,
            }
        }

        /// Every supported longhand property name.
        pub const LONGHANDS: &[&str] = &[$($name,)+];
    };
}

longhands! {
    "display" => display: Display = Display::Inline, false, Display::parse_full;
    "position" => position: Position = Position::Static, false, Position::parse;
    "float" => float: Float = Float::None, false, Float::parse;
    "clear" => clear: Clear = Clear::None, false, Clear::parse;
    "top" => top: LengthPercentageAuto = LengthPercentageAuto::Auto, false, lp_auto;
    "right" => right: LengthPercentageAuto = LengthPercentageAuto::Auto, false, lp_auto;
    "bottom" => bottom: LengthPercentageAuto = LengthPercentageAuto::Auto, false, lp_auto;
    "left" => left: LengthPercentageAuto = LengthPercentageAuto::Auto, false, lp_auto;
    "z-index" => z_index: Option<i32> = None, false, |i: &mut Parser, c| {
        if i.try_parse(|i| i.expect_ident_matching("auto")).is_ok() { Ok(None) } else { integer(i, c).map(Some) }
    };
    "color" => color: Rgba = Rgba::BLACK, true, color_property;
    "background-color" => background_color: Rgba = Rgba::TRANSPARENT, false, rgba;
    "background-image" => background_image: Option<BackgroundImage> = None, false, background_image;
    "background-repeat" => background_repeat: BackgroundRepeat = BackgroundRepeat::REPEAT, false, background_repeat;
    "transform-origin" => transform_origin: BackgroundPosition = BackgroundPosition {
        x: LengthPercentage { px: 0.0, fraction: 0.5 }, y: LengthPercentage { px: 0.0, fraction: 0.5 },
    }, false, |i: &mut Parser, c| {
        let v = background_position(i, c)?;
        // (A z offset is ignored.)
        let _ = i.try_parse(|i| lp(i, c));
        Ok(v)
    };
    "background-position" => background_position: BackgroundPosition = BackgroundPosition {
        x: LengthPercentage::ZERO, y: LengthPercentage::ZERO,
    }, false, background_position;
    "background-origin" => background_origin: BackgroundOrigin = BackgroundOrigin::PaddingBox, false, |i: &mut Parser, c| {
        let v = BackgroundOrigin::parse(i, c)?;
        if !i.is_exhausted() { i.expect_comma()?; rest_of_layers(i); }
        Ok(v)
    };
    // (The color is clipped by the final layer's box.)
    "background-clip" => background_clip: BackgroundOrigin = BackgroundOrigin::BorderBox, false, |i: &mut Parser, c| {
        let mut v = BackgroundOrigin::parse(i, c)?;
        while !i.is_exhausted() {
            i.expect_comma()?;
            v = BackgroundOrigin::parse(i, c)?;
        }
        Ok(v)
    };
    "background-size" => background_size: BackgroundSize = BackgroundSize::Explicit(None, None), false, background_size;
    "opacity" => opacity: f32 = 1.0, false, opacity;
    "transform" => transform: Transform = Transform::default(), false, transform;
    "filter" => filter: bool = false, false, filter;
    "visibility" => visibility: Visibility = Visibility::Visible, true, Visibility::parse;
    "font-family" => font_family: Vec<String> = vec!["serif".to_owned()], true, font_family;
    "font-size" => font_size: f32 = 16.0, true, font_size;
    "font-weight" => font_weight: u16 = 400, true, font_weight;
    "font-style" => font_style: FontStyle = FontStyle::Normal, true, |i: &mut Parser, c| {
        let s = FontStyle::parse(i, c)?;
        // `oblique <angle>`: the angle is accepted and ignored.
        if s == FontStyle::Oblique { let _ = i.try_parse(|i| i.next().map(|_| ())); }
        Ok(s)
    };
    "line-height" => line_height: LineHeight = LineHeight::Normal, true, line_height;
    "text-align" => text_align: TextAlign = TextAlign::Start, true, TextAlign::parse;
    "text-indent" => text_indent: LengthPercentage = LengthPercentage::ZERO, true, lp;
    "text-transform" => text_transform: TextTransform = TextTransform::None, true, TextTransform::parse;
    "text-decoration-line" => text_decoration_line: TextDecorationLine = TextDecorationLine::default(), false, text_decoration_line;
    "text-decoration-color" => text_decoration_color: Option<Rgba> = None, false, |i: &mut Parser, c: &ComputeContext| {
        if i.try_parse(|i| i.expect_ident_matching("currentcolor")).is_ok() { Ok(None) } else { rgba(i, c).map(Some) }
    };
    "white-space" => white_space: WhiteSpace = WhiteSpace::Normal, true, WhiteSpace::parse;
    "letter-spacing" => letter_spacing: f32 = 0.0, true, spacing;
    "word-spacing" => word_spacing: f32 = 0.0, true, spacing;
    "overflow-x" => overflow_x: Overflow = Overflow::Visible, false, Overflow::parse;
    "overflow-y" => overflow_y: Overflow = Overflow::Visible, false, Overflow::parse;
    "overflow-wrap" => overflow_wrap: OverflowWrap = OverflowWrap::Normal, true, OverflowWrap::parse;
    "hyphens" => hyphens: Hyphens = Hyphens::Manual, true, Hyphens::parse;
    "vertical-align" => vertical_align: VerticalAlign = VerticalAlign::Keyword("baseline"), false, vertical_align;
    "direction" => direction: Direction = Direction::Ltr, true, Direction::parse;
    "unicode-bidi" => unicode_bidi: UnicodeBidi = UnicodeBidi::Normal, false, UnicodeBidi::parse;
    "margin-top" => margin_top: LengthPercentageAuto = LengthPercentageAuto::ZERO, false, lp_auto;
    "margin-right" => margin_right: LengthPercentageAuto = LengthPercentageAuto::ZERO, false, lp_auto;
    "margin-bottom" => margin_bottom: LengthPercentageAuto = LengthPercentageAuto::ZERO, false, lp_auto;
    "margin-left" => margin_left: LengthPercentageAuto = LengthPercentageAuto::ZERO, false, lp_auto;
    "padding-top" => padding_top: LengthPercentage = LengthPercentage::ZERO, false, non_negative_lp;
    "padding-right" => padding_right: LengthPercentage = LengthPercentage::ZERO, false, non_negative_lp;
    "padding-bottom" => padding_bottom: LengthPercentage = LengthPercentage::ZERO, false, non_negative_lp;
    "padding-left" => padding_left: LengthPercentage = LengthPercentage::ZERO, false, non_negative_lp;
    "border-top-width" => border_top_width: f32 = 3.0, false, border_width;
    "border-right-width" => border_right_width: f32 = 3.0, false, border_width;
    "border-bottom-width" => border_bottom_width: f32 = 3.0, false, border_width;
    "border-left-width" => border_left_width: f32 = 3.0, false, border_width;
    "border-top-style" => border_top_style: BorderStyle = BorderStyle::None, false, BorderStyle::parse;
    "border-right-style" => border_right_style: BorderStyle = BorderStyle::None, false, BorderStyle::parse;
    "border-bottom-style" => border_bottom_style: BorderStyle = BorderStyle::None, false, BorderStyle::parse;
    "border-left-style" => border_left_style: BorderStyle = BorderStyle::None, false, BorderStyle::parse;
    "border-top-color" => border_top_color: Option<Rgba> = None, false, |i: &mut Parser, c: &ComputeContext| {
        if i.try_parse(|i| i.expect_ident_matching("currentcolor")).is_ok() { Ok(None) } else { rgba(i, c).map(Some) }
    };
    "border-right-color" => border_right_color: Option<Rgba> = None, false, |i: &mut Parser, c: &ComputeContext| {
        if i.try_parse(|i| i.expect_ident_matching("currentcolor")).is_ok() { Ok(None) } else { rgba(i, c).map(Some) }
    };
    "border-bottom-color" => border_bottom_color: Option<Rgba> = None, false, |i: &mut Parser, c: &ComputeContext| {
        if i.try_parse(|i| i.expect_ident_matching("currentcolor")).is_ok() { Ok(None) } else { rgba(i, c).map(Some) }
    };
    "border-left-color" => border_left_color: Option<Rgba> = None, false, |i: &mut Parser, c: &ComputeContext| {
        if i.try_parse(|i| i.expect_ident_matching("currentcolor")).is_ok() { Ok(None) } else { rgba(i, c).map(Some) }
    };
    "width" => width: LengthPercentageAuto = LengthPercentageAuto::Auto, false, size;
    "height" => height: LengthPercentageAuto = LengthPercentageAuto::Auto, false, size;
    "min-width" => min_width: LengthPercentageAuto = LengthPercentageAuto::Auto, false, size;
    "min-height" => min_height: LengthPercentageAuto = LengthPercentageAuto::Auto, false, size;
    "max-width" => max_width: MaxSize = MaxSize::None, false, max_size;
    "max-height" => max_height: MaxSize = MaxSize::None, false, max_size;
    "box-sizing" => box_sizing: BoxSizing = BoxSizing::ContentBox, false, BoxSizing::parse;
    "list-style-type" => list_style_type: ListStyleType = ListStyleType::Named("disc".to_owned()), true, list_style_type;
    "list-style-position" => list_style_position: ListStylePosition = ListStylePosition::Outside, true, ListStylePosition::parse;
    "content" => content: Content = Content::Normal, false, content;
    "quotes" => quotes: Quotes = Quotes::Auto, true, quotes;
    "string-set" => string_set: Vec<(String, Vec<ContentItem>)> = Vec::new(), false, string_set;
    "counter-reset" => counter_reset: Vec<(String, i32)> = Vec::new(), false, counter_reset;
    "counter-increment" => counter_increment: Vec<(String, i32)> = Vec::new(), false, counter_increment;
    "counter-set" => counter_set: Vec<(String, i32)> = Vec::new(), false, counter_reset;
    "break-before" => break_before: BreakBetween = BreakBetween::Auto, false, BreakBetween::parse;
    "break-after" => break_after: BreakBetween = BreakBetween::Auto, false, BreakBetween::parse;
    "break-inside" => break_inside: BreakInside = BreakInside::Auto, false, BreakInside::parse;
    "contain" => contain: Contain = Contain::default(), false, contain;
    "orphans" => orphans: u32 = 2, true, positive_integer;
    "widows" => widows: u32 = 2, true, positive_integer;
    "page" => page: Option<String> = None, false, page_name;
    "-a11y-running-name" => running: Option<String> = None, false, running_name;
    "border-collapse" => border_collapse: BorderCollapse = BorderCollapse::Separate, true, BorderCollapse::parse;
    "border-spacing" => border_spacing: (f32, f32) = (0.0, 0.0), true, border_spacing;
    "caption-side" => caption_side: CaptionSide = CaptionSide::Top, true, CaptionSide::parse;
    "table-layout" => table_layout: TableLayout = TableLayout::Auto, false, TableLayout::parse;
    "flex-direction" => flex_direction: FlexDirection = FlexDirection::Row, false, FlexDirection::parse;
    "flex-wrap" => flex_wrap: FlexWrap = FlexWrap::Nowrap, false, FlexWrap::parse;
    "flex-grow" => flex_grow: f32 = 0.0, false, non_negative_number;
    "flex-shrink" => flex_shrink: f32 = 1.0, false, non_negative_number;
    "flex-basis" => flex_basis: FlexBasis = FlexBasis::Size(LengthPercentageAuto::Auto), false, flex_basis;
    "order" => order: i32 = 0, false, integer;
    "justify-content" => justify_content: ContentAlign = ContentAlign::Normal, false, ContentAlign::parse;
    "align-content" => align_content: ContentAlign = ContentAlign::Normal, false, ContentAlign::parse;
    "align-items" => align_items: ItemAlign = ItemAlign::Normal, false, ItemAlign::parse;
    "align-self" => align_self: ItemAlign = ItemAlign::Normal, false, ItemAlign::parse;
    "row-gap" => row_gap: LengthPercentage = LengthPercentage::ZERO, false, gap;
    "column-gap" => column_gap: Option<LengthPercentage> = None, false, column_gap;
    "column-count" => column_count: Option<u32> = None, false, column_count;
    "column-width" => column_width: Option<f32> = None, false, column_width;
    "column-height" => column_height: Option<f32> = None, false, column_width;
    "column-wrap" => column_wrap: ColumnWrap = ColumnWrap::Auto, false, ColumnWrap::parse;
    "column-fill" => column_fill: ColumnFill = ColumnFill::Balance, false, ColumnFill::parse;
    "column-span" => column_span: ColumnSpan = ColumnSpan::None, false, ColumnSpan::parse;
    "appearance" => appearance: Appearance = Appearance::None, false, Appearance::parse;
    "box-decoration-break" => box_decoration_break: BoxDecorationBreak = BoxDecorationBreak::Slice, false, BoxDecorationBreak::parse;
    "outline-width" => outline_width: f32 = 3.0, false, border_width;
    "outline-style" => outline_style: BorderStyle = BorderStyle::None, false, |i: &mut Parser, _c: &ComputeContext| {
        // (`auto` is drawn as a solid line.)
        if i.try_parse(|i| i.expect_ident_matching("auto")).is_ok() { Ok(BorderStyle::Solid) } else { BorderStyle::parse(i, _c) }
    };
    "outline-color" => outline_color: Option<Rgba> = None, false, |i: &mut Parser, c: &ComputeContext| {
        if i.try_parse(|i| i.expect_ident_matching("currentcolor")).is_ok() { Ok(None) } else { rgba(i, c).map(Some) }
    };
    "outline-offset" => outline_offset: f32 = 0.0, false, |i: &mut Parser, c: &ComputeContext| {
        let v = lp(i, c)?;
        if v.has_percentage() { err() } else { Ok(v.px) }
    };
    "column-rule-width" => column_rule_width: f32 = 3.0, false, border_width;
    "column-rule-style" => column_rule_style: BorderStyle = BorderStyle::None, false, BorderStyle::parse;
    "column-rule-color" => column_rule_color: Option<Rgba> = None, false, |i: &mut Parser, c: &ComputeContext| {
        if i.try_parse(|i| i.expect_ident_matching("currentcolor")).is_ok() { Ok(None) } else { rgba(i, c).map(Some) }
    };
    "justify-items" => justify_items: ItemAlign = ItemAlign::Normal, false, justify_items;
    "justify-self" => justify_self: ItemAlign = ItemAlign::Normal, false, ItemAlign::parse;
    "grid-template-columns" => grid_template_columns: TrackList = TrackList::default(), false, grid::track_list;
    "grid-template-rows" => grid_template_rows: TrackList = TrackList::default(), false, grid::track_list;
    "grid-template-areas" => grid_template_areas: Option<GridAreas> = None, false, grid::template_areas;
    "grid-auto-columns" => grid_auto_columns: Vec<TrackSize> = Vec::new(), false, grid::auto_tracks;
    "grid-auto-rows" => grid_auto_rows: Vec<TrackSize> = Vec::new(), false, grid::auto_tracks;
    "grid-lanes-direction" => grid_lanes_direction: GridLanesDirection = GridLanesDirection::default(), false, grid::lanes_direction;
    "grid-auto-flow" => grid_auto_flow: GridAutoFlow = GridAutoFlow::default(), false, grid::auto_flow;
    "grid-lanes-pack" => grid_lanes_dense: bool = false, false, |i: &mut Parser, _c: &ComputeContext| {
        if i.try_parse(|i| i.expect_ident_matching("dense")).is_ok() {
            Ok(true)
        } else {
            i.expect_ident_matching("normal")?;
            Ok(false)
        }
    };
    "fit-tolerance" => fit_tolerance: Option<f32> = None, false, fit_tolerance;
    "grid-row-start" => grid_row_start: GridLine = GridLine::Auto, false, grid::grid_line;
    "grid-row-end" => grid_row_end: GridLine = GridLine::Auto, false, grid::grid_line;
    "grid-column-start" => grid_column_start: GridLine = GridLine::Auto, false, grid::grid_line;
    "grid-column-end" => grid_column_end: GridLine = GridLine::Auto, false, grid::grid_line;
}

impl Default for ComputedStyle {
    fn default() -> Self {
        Self::initial()
    }
}

impl ComputedStyle {
    /// The used line height in pixels (`normal` is taken as 1.2).
    pub fn line_height_px(&self) -> f32 {
        match self.line_height {
            LineHeight::Normal => self.font_size * 1.2,
            LineHeight::Number(n) => self.font_size * n,
            LineHeight::Length(l) => l,
        }
    }

    /// Whether the box is the containing block of its absolutely positioned
    /// descendants: it is positioned, or has layout or paint containment.
    pub fn contains_positioned(&self) -> bool {
        self.position != Position::Static || self.contains_fixed()
    }

    /// Whether the box is the containing block of its fixed positioned descendants: with
    /// a transform, a filter, or layout or paint containment.
    pub fn contains_fixed(&self) -> bool {
        self.transform.is_some() || self.filter || self.contain.layout || self.contain.paint
    }

    /// Whether the box is monolithic in the block direction (CSS Fragmentation 3,
    /// section 4.1): with size containment.
    pub fn monolithic(&self) -> bool {
        self.contain.size
    }
}
