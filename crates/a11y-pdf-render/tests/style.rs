//! HTML parsing and style computation.

use a11y_pdf_render::css::selector::PseudoElement;
use a11y_pdf_render::css::{MediaContext, Stylesheet};
use a11y_pdf_render::dom::{Document, NodeData, NodeId};
use a11y_pdf_render::style::properties::{
    BreakBetween, Content, ContentItem, Display, FlexBasis, FontStyle, LineHeight, ListStyleType,
    TextAlign, WhiteSpace,
};
use a11y_pdf_render::style::values::{LengthPercentage, LengthPercentageAuto, Rgba};
use a11y_pdf_render::style::{ComputedStyle, StyleOptions, StyledDocument, style_document};

fn styled(html: &str) -> StyledDocument {
    style_document(Document::parse(html), &StyleOptions::default())
}

/// The element with the given `id` attribute.
fn by_id(s: &StyledDocument, id: &str) -> NodeId {
    let doc = &s.document;
    doc.descendants(Document::ROOT)
        .find(|&n| doc.element(n).and_then(|e| e.attr("id")) == Some(id))
        .unwrap_or_else(|| panic!("no element #{id}"))
}

fn style<'a>(s: &'a StyledDocument, id: &str) -> &'a ComputedStyle {
    s.style(by_id(s, id)).expect("styled")
}

fn px(v: f32) -> LengthPercentageAuto {
    LengthPercentageAuto::Value(LengthPercentage::px(v))
}

#[test]
fn parses_html_with_scripting_disabled() {
    let doc = Document::parse(
        "<!doctype html><title>T</title><p id=a>One<p>Two<script>x()</script>\
         <noscript><em>No script</em></noscript>",
    );
    let html = doc.document_element().expect("root");
    assert!(doc.element(html).unwrap().is_html("html"));
    let body = doc.find_html("body").unwrap();
    let names: Vec<String> = doc
        .element_children(body)
        .map(|c| doc.element(c).unwrap().name.local.to_string())
        .collect();
    assert_eq!(names, ["p", "p"]);
    // With scripting disabled, <noscript> content is parsed as elements.
    assert!(doc.find_html("em").is_some());
    assert_eq!(doc.text_content(doc.find_html("title").unwrap()), "T");
    let first_p = doc.element_children(body).next().unwrap();
    assert!(matches!(
        &doc.node(doc.node(first_p).first_child.unwrap()).data,
        NodeData::Text(t) if t == "One"
    ));
}

#[test]
fn user_agent_defaults() {
    let s = styled(
        "<html><body><h1 id=h>T</h1><p id=p>x <b id=b>y</b> <em id=em>z</em></p>\
         <ul><li id=li>i</li></ul><table><tr><th id=th>h</th></tr></table>\
         <pre id=pre>a</pre><span id=span>s</span><div hidden id=hidden></div></body></html>",
    );
    let h = style(&s, "h");
    assert_eq!(h.display, Display::Block);
    assert_eq!(h.font_size, 32.0);
    assert_eq!(h.font_weight, 700);
    assert_eq!(h.margin_top, px(32.0 * 0.67));
    assert_eq!(h.break_after, BreakBetween::Avoid);
    let p = style(&s, "p");
    assert_eq!(p.margin_top, px(16.0));
    assert_eq!(style(&s, "b").font_weight, 700);
    assert_eq!(style(&s, "em").font_style, FontStyle::Italic);
    assert_eq!(style(&s, "li").display, Display::ListItem);
    assert_eq!(
        style(&s, "li").list_style_type,
        ListStyleType::Named("disc".into())
    );
    assert_eq!(style(&s, "th").display, Display::TableCell);
    assert_eq!(style(&s, "th").text_align, TextAlign::Center);
    assert_eq!(style(&s, "pre").white_space, WhiteSpace::Pre);
    assert_eq!(style(&s, "pre").font_family, ["monospace"]);
    assert_eq!(style(&s, "span").display, Display::Inline);
    assert_eq!(style(&s, "hidden").display, Display::None);
    let body = s.style(s.document.find_html("body").unwrap()).unwrap();
    assert_eq!(body.margin_left, px(8.0));
    let head = s.style(s.document.find_html("head").unwrap()).unwrap();
    assert_eq!(head.display, Display::None);
}

#[test]
fn cascade_order_specificity_and_importance() {
    let s = styled(
        "<style>
           p { color: red }
           .c { color: green }
           #i { color: blue }
           p { color: yellow }
           div p { margin-top: 1px !important }
           #i { margin-top: 2px }
         </style>
         <div><p id=i class=c style='color: rgb(1,2,3); margin-top: 3px'>x</p>
         <p id=j class=c>y</p><p id=k>z</p></div>",
    );
    let i = style(&s, "i");
    assert_eq!(i.color, Rgba::rgb(1, 2, 3), "style attribute wins");
    assert_eq!(
        i.margin_top,
        px(1.0),
        "!important beats the style attribute"
    );
    assert_eq!(
        style(&s, "j").color,
        Rgba::rgb(0, 128, 0),
        "class beats type"
    );
    assert_eq!(
        style(&s, "k").color,
        Rgba::rgb(255, 255, 0),
        "later rule wins"
    );
}

#[test]
fn inheritance_and_keywords() {
    let s = styled(
        "<style>
           #outer { color: navy; font-size: 20px; line-height: 1.5; border: 1px solid;
                    padding: 1em }
           #inner { font-size: 2em; padding: inherit; color: initial }
           #unset { border-top-width: unset; line-height: unset }
         </style>
         <div id=outer><div id=inner><span id=unset>x</span></div></div>",
    );
    let outer = style(&s, "outer");
    assert_eq!(outer.padding_top, LengthPercentage::px(20.0));
    assert_eq!(
        outer.border_top_color,
        Some(Rgba::rgb(0, 0, 128)),
        "currentcolor"
    );
    let inner = style(&s, "inner");
    assert_eq!(
        inner.font_size, 40.0,
        "em on font-size uses the parent's size"
    );
    assert_eq!(
        inner.line_height,
        LineHeight::Number(1.5),
        "numbers inherit as numbers"
    );
    assert_eq!(inner.line_height_px(), 60.0);
    assert_eq!(
        inner.padding_top,
        LengthPercentage::px(20.0),
        "inherit copies computed"
    );
    assert_eq!(inner.color, Rgba::BLACK, "initial");
    assert_eq!(inner.border_top_width, 0.0, "border is not inherited");
    let unset = style(&s, "unset");
    assert_eq!(unset.border_top_width, 0.0);
    assert_eq!(unset.line_height, LineHeight::Number(1.5));
}

#[test]
fn invalid_declarations_fall_back() {
    let s = styled(
        "<style>
           p { color: green }
           p { color: notacolor; widht: 3px; display: blok }
         </style><p id=p>x</p>",
    );
    let p = style(&s, "p");
    assert_eq!(p.color, Rgba::rgb(0, 128, 0));
    assert_eq!(p.display, Display::Block);
    let d = &s.diagnostics;
    assert_eq!(d.unsupported_properties.get("widht"), Some(&1));
    assert!(d.invalid_declarations.contains_key("color: notacolor"));
    assert!(d.invalid_declarations.contains_key("display: blok"));
}

#[test]
fn custom_properties_and_calc() {
    let s = styled(
        "<style>
           :root { --gap: 10px; --main: #336699; --pad: var(--gap) }
           #a { --gap: 4px; margin: calc(var(--gap) * 2) var(--missing, 5px);
                color: var(--main); padding-left: var(--pad); width: calc(100% - 2em) }
           #b { color: var(--nothing) }
         </style><div id=a><span id=b>x</span></div>",
    );
    let a = style(&s, "a");
    assert_eq!(a.margin_top, px(8.0));
    assert_eq!(a.margin_left, px(5.0));
    assert_eq!(a.color, Rgba::rgb(0x33, 0x66, 0x99));
    // --pad was resolved on :root, where --gap was 10px.
    assert_eq!(a.padding_left, LengthPercentage::px(10.0));
    assert_eq!(
        a.width,
        LengthPercentageAuto::Value(LengthPercentage {
            px: -32.0,
            fraction: 1.0
        })
    );
    // An unresolvable var() makes the declaration `unset`: color inherits.
    assert_eq!(style(&s, "b").color, Rgba::rgb(0x33, 0x66, 0x99));
}

#[test]
fn shorthands() {
    let s = styled(
        "<style>
           #f { font: italic bold 12px/30px Georgia, 'Times New Roman', serif }
           #b { border-left: thick dashed red; background: url(x.png) #fafafa no-repeat }
           #l { list-style: square inside }
           #x { display: flex; flex: 1; gap: 4px 8px }
         </style>
         <p id=f>x</p><p id=b>y</p><ul id=l></ul><div id=x><span id=item>i</span></div>",
    );
    let f = style(&s, "f");
    assert_eq!(f.font_style, FontStyle::Italic);
    assert_eq!(f.font_weight, 700);
    assert_eq!(f.font_size, 12.0);
    assert_eq!(f.line_height, LineHeight::Length(30.0));
    assert_eq!(f.font_family, ["Georgia", "Times New Roman", "serif"]);
    let b = style(&s, "b");
    assert_eq!(b.border_left_width, 5.0);
    assert_eq!(b.border_left_color, Some(Rgba::rgb(255, 0, 0)));
    assert_eq!(b.background_color, Rgba::rgb(0xfa, 0xfa, 0xfa));
    assert_eq!(
        style(&s, "l").list_style_type,
        ListStyleType::Named("square".into())
    );
    let x = style(&s, "x");
    assert_eq!(x.flex_grow, 1.0);
    assert_eq!(
        x.flex_basis,
        FlexBasis::Size(LengthPercentageAuto::Value(LengthPercentage::fraction(0.0))),
        "flex: 1 sets a basis of 0%"
    );
    assert_eq!(x.row_gap, LengthPercentage::px(4.0));
    assert_eq!(x.column_gap, Some(LengthPercentage::px(8.0)));
    // Flex items are blockified.
    assert_eq!(style(&s, "item").display, Display::Block);
}

#[test]
fn media_queries_are_evaluated_for_print() {
    let s = styled(
        "<style>
           p { color: black }
           @media screen { p { color: red } }
           @media print { p { margin-top: 7px } }
           @media (min-width: 2000px) { p { color: blue } }
         </style>
         <style media=screen>p { color: purple }</style>
         <p id=p>x</p>",
    );
    let p = style(&s, "p");
    assert_eq!(p.color, Rgba::BLACK);
    assert_eq!(p.margin_top, px(7.0));
}

#[test]
fn pseudo_elements() {
    let s = styled(
        "<style>
           h2::before { content: counter(chapter) '. ' attr(title); color: gray }
           h2::after { color: red }
           li::marker { color: blue }
         </style>
         <h2 id=h title=T>x</h2><ul><li id=li>i</li></ul>",
    );
    let h = by_id(&s, "h");
    let before = s.pseudo_style(h, PseudoElement::Before).expect("::before");
    assert_eq!(
        before.content,
        Content::Items(
            vec![
                ContentItem::Counter("chapter".into(), None),
                ContentItem::String(". ".into()),
                ContentItem::Attr("title".into()),
            ],
            None
        )
    );
    assert_eq!(before.font_size, 24.0, "inherits from the element");
    assert!(
        s.pseudo_style(h, PseudoElement::After).is_none(),
        "no content, no box"
    );
    let li = by_id(&s, "li");
    let marker = s.pseudo_style(li, PseudoElement::Marker).expect("::marker");
    assert_eq!(marker.color, Rgba::rgb(0, 0, 255));
}

#[test]
fn selectors_and_pseudo_classes() {
    let s = styled(
        "<html lang=en-GB><style>
           li:first-child { color: red }
           li:nth-child(2n+3) { color: green }
           li:not(.x):last-child { color: blue }
           :is(ul, ol) > li[data-k^=pre] { font-weight: 900 }
           p:lang(en) { font-style: italic }
           a:link { margin-top: 1px }
           a:hover { margin-top: 99px }
           section:has(> h2) { margin-top: 2px }
         </style>
         <ul><li id=1>a</li><li id=2 data-k=prefix>b</li><li id=3>c</li><li id=4>d</li></ul>
         <p id=p>x</p><a id=a href=#>l</a><section id=s><h2>t</h2></section>",
    );
    assert_eq!(style(&s, "1").color, Rgba::rgb(255, 0, 0));
    assert_eq!(style(&s, "2").font_weight, 900);
    assert_eq!(style(&s, "3").color, Rgba::rgb(0, 128, 0));
    assert_eq!(style(&s, "4").color, Rgba::rgb(0, 0, 255));
    assert_eq!(style(&s, "p").font_style, FontStyle::Italic);
    assert_eq!(style(&s, "a").margin_top, px(1.0));
    assert_eq!(style(&s, "a").color, Rgba::rgb(0, 0, 0xee));
    assert_eq!(style(&s, "s").margin_top, px(2.0));
}

#[test]
fn page_rules_and_linked_sheets() {
    let load = |href: &str| match href {
        "print.css" => Some("@import 'base.css'; p { color: teal }".to_owned()),
        "base.css" => Some("p { margin-top: 3px; color: red }".to_owned()),
        _ => None,
    };
    let options = StyleOptions {
        load: Some(&load),
        stylesheets: vec!["@page :first { margin: 1in; @top-center { content: 'T' } }".into()],
        ..StyleOptions::default()
    };
    let s = style_document(
        Document::parse(
            "<link rel=stylesheet href=print.css><link rel=stylesheet href=missing.css>\
             <p id=p>x</p>",
        ),
        &options,
    );
    let p = style(&s, "p");
    assert_eq!(p.color, Rgba::rgb(0, 128, 128));
    assert_eq!(p.margin_top, px(3.0));
    assert_eq!(s.diagnostics.unloaded_stylesheets, ["missing.css"]);
    assert_eq!(s.page_rules.len(), 1);
    let page = &s.page_rules[0];
    assert_eq!(page.selectors[0].pseudo_classes, ["first"]);
    assert_eq!(page.declarations[0].name, "margin");
    assert_eq!(page.margin_boxes[0].0, "top-center");
}

#[test]
fn presentational_hints() {
    let s = styled(
        "<table id=t border=1 cellspacing=0 width=50%><tr><td id=c align=right valign=top \
         bgcolor=ff0000 nowrap>x</td></tr></table><img id=i width=100 height=50 alt=''>",
    );
    let t = style(&s, "t");
    assert_eq!(
        t.width,
        LengthPercentageAuto::Value(LengthPercentage::fraction(0.5))
    );
    assert_eq!(t.border_spacing, (0.0, 0.0));
    let c = style(&s, "c");
    assert_eq!(c.text_align, TextAlign::Right);
    assert_eq!(c.background_color, Rgba::rgb(255, 0, 0));
    assert_eq!(c.white_space, WhiteSpace::Nowrap);
    let i = style(&s, "i");
    assert_eq!(i.width, px(100.0));
    assert_eq!(i.height, px(50.0));
}

#[test]
fn stylesheet_parser_keeps_page_and_font_face_rules() {
    let sheet = Stylesheet::parse(
        "@font-face { font-family: X; src: url(x.woff2) }
         @page chapter:left, :blank { size: A4; @bottom-right { content: counter(page) } }
         @media print { @page { margin: 2cm } }
         @supports (display: grid) { p { color: red } }
         @unknown foo { p { color: blue } }
         p { color: red !important; ; margin: 0 }",
        &MediaContext::default(),
    );
    assert_eq!(sheet.font_faces.len(), 1);
    assert_eq!(sheet.page_rules.len(), 2);
    let named = &sheet.page_rules[0];
    assert_eq!(named.selectors[0].name.as_deref(), Some("chapter"));
    assert_eq!(named.selectors[0].pseudo_classes, ["left"]);
    assert_eq!(named.selectors[1].pseudo_classes, ["blank"]);
    assert_eq!(sheet.rules.len(), 2);
    let last = &sheet.rules[1].declarations;
    assert!(last[0].important);
    assert_eq!(last[0].value, "red");
    assert_eq!(last[1].value, "0");
}

#[test]
fn table_headers_center_unless_an_alignment_is_inherited() {
    // `th` centers its text (HTML's UA style sheet), but an alignment set on the table
    // or the row is inherited instead, as in browsers (MJML relies on it).
    let s = styled(
        "<table><tr><th id=a>a</th></tr></table>\
         <table style='text-align: right'><tr><th id=b>b</th></tr></table>\
         <table><tr style='text-align: left'><th id=c>c</th><th id=d style='text-align: \
         right'>d</th></tr></table>",
    );
    assert_eq!(style(&s, "a").text_align, TextAlign::Center);
    assert_eq!(style(&s, "b").text_align, TextAlign::Right);
    assert_eq!(style(&s, "c").text_align, TextAlign::Left);
    assert_eq!(style(&s, "d").text_align, TextAlign::Right);
}

#[test]
fn viewport_units_and_media_features_use_the_page_area_of_page_rules() {
    // A 400×300 page with 50px margins: a 300×200 page area.
    let s = styled(
        "<!doctype html><style>@page { size: 400px 300px; margin: 50px }
           #a { height: 50vh; width: 10vw }
           @media (max-width: 300px) { #a { margin-top: 3px } }</style><div id=a></div>",
    );
    let a = style(&s, "a");
    assert_eq!(a.height, px(100.0));
    assert_eq!(a.width, px(30.0));
    assert_eq!(a.margin_top, px(3.0));
    // Without page rules, the default page area (A4 with 2 cm margins) applies.
    let s = styled("<!doctype html><style>#a { height: 100vh }</style><div id=a></div>");
    let LengthPercentageAuto::Value(h) = style(&s, "a").height else {
        panic!("a length")
    };
    assert!((h.px - 257.0 * 96.0 / 25.4).abs() < 0.01);
}

#[test]
fn style_sheets_in_cdata_sections_apply() {
    // XHTML documents wrap style sheets in CDATA sections.
    let s = styled("<style><![CDATA[ #a { width: 7px } ]]></style><div id=a></div>");
    assert_eq!(style(&s, "a").width, px(7.0));
}

#[test]
fn overflow_shorthand_and_computed_values() {
    use a11y_pdf_render::style::properties::Overflow;
    let s = styled(
        "<div id=a style='overflow: hidden visible'></div><div id=b style='overflow: clip'></div>",
    );
    // `visible` next to a scrolling value computes to `auto`.
    assert_eq!(style(&s, "a").overflow_x, Overflow::Hidden);
    assert_eq!(style(&s, "a").overflow_y, Overflow::Auto);
    assert_eq!(style(&s, "b").overflow_y, Overflow::Clip);
}

#[test]
fn background_shorthand_sets_image_repeat_position_size_and_origin() {
    use a11y_pdf_render::style::properties::{
        BackgroundImage, BackgroundOrigin, BackgroundSize, GradientDirection,
    };
    let s = styled(
        "<div id=a style='background: red url(cat.png) no-repeat right 10px bottom / 50% auto \
         content-box'></div>\
         <div id=b style='background: url(x.png) repeat-y; background-position: center'></div>\
         <div id=c style='background-image: linear-gradient(to right, green 80px, red 80px)'>\
         </div>\
         <div id=d style='background: linear-gradient(45deg, red, blue 50%, green)'></div>",
    );
    let a = style(&s, "a");
    assert_eq!(a.background_color, Rgba::rgb(255, 0, 0));
    assert_eq!(
        a.background_image,
        Some(BackgroundImage::Url("cat.png".into()))
    );
    assert!(!a.background_repeat.x && !a.background_repeat.y);
    // `right 10px` is 10px from the right edge; `bottom` alone is 100%.
    assert_eq!(
        a.background_position.x,
        LengthPercentage {
            px: -10.0,
            fraction: 1.0
        }
    );
    assert_eq!(
        a.background_position.y,
        LengthPercentage {
            px: 0.0,
            fraction: 1.0
        }
    );
    assert_eq!(
        a.background_size,
        BackgroundSize::Explicit(
            Some(LengthPercentage {
                px: 0.0,
                fraction: 0.5
            }),
            None
        )
    );
    assert_eq!(a.background_origin, BackgroundOrigin::ContentBox);

    let b = style(&s, "b");
    assert!(!b.background_repeat.x && b.background_repeat.y);
    let center = LengthPercentage {
        px: 0.0,
        fraction: 0.5,
    };
    assert_eq!(
        (b.background_position.x, b.background_position.y),
        (center, center)
    );
    assert_eq!(b.background_color.a, 0.0);

    let Some(BackgroundImage::Linear(c)) = &style(&s, "c").background_image else {
        panic!("a gradient");
    };
    assert_eq!(c.direction, GradientDirection::Angle(90.0));
    assert_eq!(
        c.stops,
        [
            (Rgba::rgb(0, 128, 0), Some(LengthPercentage::px(80.0))),
            (Rgba::rgb(255, 0, 0), Some(LengthPercentage::px(80.0)))
        ]
    );
    let Some(BackgroundImage::Linear(d)) = &style(&s, "d").background_image else {
        panic!("a gradient");
    };
    assert_eq!(d.direction, GradientDirection::Angle(45.0));
    assert_eq!(d.stops.len(), 3);
    assert_eq!(
        d.stops[1].1,
        Some(LengthPercentage {
            px: 0.0,
            fraction: 0.5
        })
    );
}

#[test]
fn transform_functions_and_origin() {
    use a11y_pdf_render::style::properties::TransformFunction as T;
    let d = styled("<p id=t style='transform: translate(10px, 50%) translateY(5px)'>x</p>");
    let s = style(&d, "t");
    let (x, y) = s.transform.translation().expect("only translations");
    assert_eq!((x.px, y.px, y.fraction), (10.0, 5.0, 0.5));
    let d = styled(
        "<p id=t style='transform: rotate(90deg) scale(2); transform-origin: top left'>x</p>",
    );
    let s = style(&d, "t");
    assert_eq!(s.transform.0, [T::Rotate(90.0), T::Scale(2.0, 2.0)]);
    assert!(s.transform.translation().is_none());
    let origin = (
        s.transform_origin.x.resolve(100.0),
        s.transform_origin.y.resolve(50.0),
    );
    assert_eq!(origin, (0.0, 0.0));
    // A quarter turn about the top left corner: (1, 0) goes to (0, 2) after the scale.
    let m = s.transform.matrix(100.0, 50.0, origin);
    let (px, py) = (m[0] + m[4], m[1] + m[5]);
    assert!(px.abs() < 1e-5 && (py - 2.0).abs() < 1e-5, "{m:?}");
    let d = styled("<p id=t style='transform: none'>x</p>");
    assert!(!style(&d, "t").transform.is_some());
}

#[test]
fn cascade_layers() {
    let s = styled(
        "<style>\
         @layer base, utilities;\
         @layer utilities { #a { width: 3px } #b { width: 3px !important } }\
         @layer base { #a { width: 2px } #b { width: 2px !important } #c { width: 9px } }\
         @layer base.reset { #c { width: 8px } }\
         #a { width: 1px } #b { width: 1px }\
         @layer { #d { width: 5px } }\
         #d { width: 4px }\
         </style><p id=a><p id=b><p id=c><p id=d>",
    );
    // Normal declarations: unlayered beats layered, later layers beat earlier ones.
    assert_eq!(style(&s, "a").width, px(1.0));
    // Important ones: earlier layers win.
    assert_eq!(style(&s, "b").width, px(2.0));
    // A layer's own rules beat those of its sublayers.
    assert_eq!(style(&s, "c").width, px(9.0));
    assert_eq!(style(&s, "d").width, px(4.0));
}

#[test]
fn repeating_gradients_and_logical_insets() {
    let s = styled(
        "<div id=g style='background: repeating-linear-gradient(lime, lime 20px, blue 20px, blue 40px)'></div>\
         <div id=i style='position: absolute; inset-block-start: 5px; inset-inline-end: 6px; inset-inline: 1px 2px'></div>\
         <div id=b style='position: absolute; inset-block: 7px'></div>",
    );
    use a11y_pdf_render::style::properties::BackgroundImage;
    let Some(BackgroundImage::Linear(g)) = &style(&s, "g").background_image else {
        panic!("a gradient");
    };
    assert!(g.repeating);
    assert_eq!(g.stops.len(), 4);
    let i = style(&s, "i");
    assert_eq!(i.top, px(5.0));
    assert_eq!((i.left.clone(), i.right.clone()), (px(1.0), px(2.0)));
    let b = style(&s, "b");
    assert_eq!((b.top.clone(), b.bottom.clone()), (px(7.0), px(7.0)));
}
