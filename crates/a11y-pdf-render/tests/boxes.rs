//! Box tree construction.

use a11y_pdf_render::boxes::{BoxKind, build_box_tree};
use a11y_pdf_render::dom::Document;
use a11y_pdf_render::style::{StyleOptions, style_document};

/// The outline of the body's boxes, without the `html` and `body` lines and with the
/// indentation of the body's children removed.
fn boxes(html: &str) -> String {
    let s = style_document(Document::parse(html), &StyleOptions::default());
    let tree = build_box_tree(&s);
    let dump = tree.dump(&s);
    let mut lines = dump.lines();
    assert_eq!(lines.next(), Some("Block html"));
    assert_eq!(lines.next(), Some("  Block body"));
    lines
        .map(|l| l.strip_prefix("    ").unwrap_or(l))
        .collect::<Vec<_>>()
        .join("\n")
}

fn check(html: &str, expected: &str) {
    let got = boxes(html);
    let expected = expected
        .trim_matches('\n')
        .lines()
        .map(|l| l.strip_prefix("        ").unwrap_or(l))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        got, expected,
        "\n--- got ---\n{got}\n--- expected ---\n{expected}\n"
    );
}

#[test]
fn whitespace_is_collapsed_across_inline_boxes() {
    check(
        "<p>  Hello  <b> big\n   world</b> </p>  <p style='white-space: pre'>  x  y </p>",
        r#"
        Block p
          Text "Hello "
          Inline b
            Text "big world"
        Block p
          Text "  x  y ""#,
    );
}

#[test]
fn anonymous_blocks_wrap_inline_runs() {
    check(
        "<div>a<p>block</p>b <!-- c --> </div>",
        r#"
        Block div
          Block (anonymous)
            Text "a"
          Block p
            Text "block"
          Block (anonymous)
            Text "b""#,
    );
}

#[test]
fn inline_boxes_split_around_blocks() {
    check(
        "<span>x<div>y</div>z</span>",
        r#"
        Block (anonymous)
          Inline span (split after)
            Text "x"
        Block div
          Text "y"
        Block (anonymous)
          Inline span (split before)
            Text "z""#,
    );
}

#[test]
fn display_none_and_contents() {
    check(
        "<p>a<span style='display:none'>hidden</span><span style='display:contents'>b</span></p>",
        r#"
        Block p
          Text "a"
          Text "b""#,
    );
}

#[test]
fn list_markers_and_numbering() {
    check(
        "<ol start=3><li>a</li><li value=10>b</li><li>c</li></ol>\
         <ul><li>d<ul><li>e</ul></ul>\
         <ol reversed><li>r1<li>r2</ol>\
         <ol style='list-style: upper-roman inside'><li>i</ol>",
        r#"
        Block ol
          Block li
            Marker outside li ::marker
              Text "3. "
            Text "a"
          Block li
            Marker outside li ::marker
              Text "10. "
            Text "b"
          Block li
            Marker outside li ::marker
              Text "11. "
            Text "c"
        Block ul
          Block li
            Block (anonymous)
              Marker outside li ::marker
                Text "• "
              Text "d"
            Block ul
              Block li
                Marker outside li ::marker
                  Text "◦ "
                Text "e"
        Block ol
          Block li
            Marker outside li ::marker
              Text "2. "
            Text "r1"
          Block li
            Marker outside li ::marker
              Text "1. "
            Text "r2"
        Block ol
          Block li
            Marker inside li ::marker
              Text "I. "
            Text "i""#,
    );
}

#[test]
fn generated_content_counters_and_quotes() {
    check(
        "<style>
           body { counter-reset: chapter 4 }
           h2 { counter-increment: chapter }
           h2::before { content: counter(chapter, lower-alpha) ') ' attr(data-x) }
           li::marker { content: counters(list-item, '.') ' ' }
         </style>
         <h2 data-x='!'>T</h2><ol><li>a<ol><li>b</ol></ol><p><q>a <q>b</q></q></p>",
        r#"
        Block h2
          Inline h2 ::before
            Text "e) !"
          Text "T"
        Block ol
          Block li
            Block (anonymous)
              Marker outside li ::marker
                Text "1 "
              Text "a"
            Block ol
              Block li
                Marker outside li ::marker
                  Text "1.1 "
                Text "b"
        Block p
          Inline q
            Inline q ::before
              Text "“"
            Text "a "
            Inline q
              Inline q ::before
                Text "‘"
              Text "b"
              Inline q ::after
                Text "’"
            Inline q ::after
              Text "”""#,
    );
}

#[test]
fn tables_get_anonymous_parts() {
    check(
        "<table><tr><td>a</td> <td>b</td></tr></table>\
         <div style='display:table-cell'>c</div> x\
         <div style='display:table-row'>loose text</div>",
        r#"
        Table table
          TableRowGroup tbody
            TableRow tr
              TableCell td
                Text "a"
              TableCell td
                Text "b"
        Table (anonymous)
          TableRow (anonymous)
            TableCell div
              Text "c"
        Block (anonymous)
          Text "x"
        Table (anonymous)
          TableRow div
            TableCell (anonymous)
              Text "loose text""#,
    );
}

#[test]
fn flex_items_replaced_elements_and_breaks() {
    check(
        "<div style='display:flex'> t <span>s</span> <p>p</p> </div>\
         <p>a<br> b <img src=i.png alt=I><img src=d.png alt=''></p>",
        r#"
        Flex div
          Block (anonymous)
            Text "t"
          Block span
            Text "s"
          Block p
            Text "p"
        Block p
          Text "a"
          LineBreak br
          Text "b "
          Image src=i.png alt="I" img
          Image src=d.png alt="" img"#,
    );
}

#[test]
fn text_transform_and_floats() {
    check(
        "<p style='text-transform: capitalize'>hello world \
         <span style='float:left'>f</span> again</p>",
        r#"
        Block p
          Text "Hello World "
          Block span
            Text "F"
          Text "Again""#,
    );
    // A float between blocks does not create an anonymous block of its own.
    let s = style_document(
        Document::parse("<div><p>a</p> <img style='float:right' src=x> <p>b</p></div>"),
        &StyleOptions::default(),
    );
    let tree = build_box_tree(&s);
    let kinds: Vec<String> = tree
        .descendants(tree.root.unwrap())
        .into_iter()
        .map(|b| match &tree.get(b).kind {
            BoxKind::Replaced(_) => "replaced".to_owned(),
            k => format!("{k:?}"),
        })
        .collect();
    assert!(kinds.contains(&"replaced".to_owned()));
    assert!(!kinds.iter().any(|k| k.starts_with("Text(\" ")));
}

/// The generated text of the document's quotes, in order.
fn quote_marks(html: &str) -> String {
    boxes(html)
        .lines()
        .filter_map(|l| l.trim().strip_prefix("Text \""))
        .filter_map(|t| t.strip_suffix('"'))
        .filter(|t| t.chars().all(|c| !c.is_alphanumeric()))
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn quotes_follow_the_property_and_the_language() {
    let nested = "<p><q>a <q>b <q>c</q></q></q></p>";
    // Pairs by nesting level; the last pair repeats deeper.
    assert_eq!(
        quote_marks(&format!(
            "<style>p {{ quotes: '<' '>' '[' ']' }}</style>{nested}"
        )),
        "< [ [ ] ] >"
    );
    // `auto`: the marks of the language around the quotation.
    assert_eq!(
        quote_marks(&format!("<div lang=de>{nested}</div>")),
        "„ ‚ ‚ ‘ ‘ “"
    );
    assert_eq!(
        quote_marks("<div lang=fr-CH><q lang=en>a <q>b</q></q></div>"),
        "« ‘ ’ »"
    );
    // `none` generates no marks, but the nesting still counts.
    assert_eq!(
        quote_marks("<p><q style='quotes: none'>a <q style='quotes: auto'>b</q></q></p>"),
        "‘ ’"
    );
    // `match-parent`: the parent's marks.
    assert_eq!(
        quote_marks(
            "<style>q q { quotes: match-parent }</style>
             <div lang=fr><q lang=de>a <q lang=en>b</q></q></div>"
        ),
        "« « » »"
    );
}

#[test]
fn content_with_an_image_replaces_an_element() {
    use a11y_pdf_render::boxes::Replaced;
    let s = style_document(
        Document::parse(
            "<div id=a style='content: url(x.png) / \"A cat\"'>text</div>\
             <div style='display: contents; content: url(y.png)'>kept</div>",
        ),
        &StyleOptions::default(),
    );
    let tree = build_box_tree(&s);
    let ids = tree.descendants(tree.root.unwrap());
    let images: Vec<_> = ids
        .iter()
        .filter_map(|&b| match &tree.get(b).kind {
            BoxKind::Replaced(Replaced::Image { src, alt }) => Some((src.clone(), alt.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        images,
        [(Some("x.png".to_owned()), Some("A cat".to_owned()))]
    );
    // The replaced element's text is gone; `display: contents` keeps its children.
    let texts: Vec<_> = ids
        .iter()
        .filter_map(|&b| match &tree.get(b).kind {
            BoxKind::Text(t) => Some(t.trim().to_owned()),
            _ => None,
        })
        .filter(|t| !t.is_empty())
        .collect();
    assert_eq!(texts, ["kept"]);
}

#[test]
fn form_controls() {
    let dump = boxes(
        "<input value=a><input type=password value=abc><input type=checkbox>\
         <input type=checkbox style='appearance: none'><select><option>x<option selected>y</select>\
         <textarea placeholder=p></textarea>",
    );
    for shown in [
        "\"a\"",
        "\"\u{2022}\u{2022}\u{2022}\"",
        "Replaced",
        "\"y\"",
        "\"p\"",
    ] {
        assert!(dump.contains(shown), "{shown} in\n{dump}");
    }
    assert!(!dump.contains("\"x\"") && !dump.contains("abc"), "{dump}");
    assert_eq!(dump.matches("Replaced").count(), 1, "{dump}");
}
