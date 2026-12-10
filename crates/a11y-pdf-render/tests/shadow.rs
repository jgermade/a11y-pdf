//! Shadow DOM: declarative shadow roots, the flat tree and scoped styles.

use a11y_pdf_render::css::selector::PseudoElement;
use a11y_pdf_render::dom::{Document, NodeId};
use a11y_pdf_render::style::properties::{Content, ContentItem, FontStyle};
use a11y_pdf_render::style::values::Rgba;
use a11y_pdf_render::style::{ComputedStyle, StyleOptions, StyledDocument, style_document};

fn styled(html: &str) -> StyledDocument {
    style_document(
        Document::parse_with_scripting(html, true),
        &StyleOptions::default(),
    )
}

/// The element with the given `id`, in the document or in any shadow tree.
fn by_id(doc: &Document, id: &str) -> NodeId {
    let mut trees = vec![Document::ROOT];
    trees.extend(doc.shadow_roots());
    trees
        .into_iter()
        .flat_map(|t| doc.descendants(t).collect::<Vec<_>>())
        .find(|&n| doc.element(n).and_then(|e| e.attr("id")) == Some(id))
        .unwrap_or_else(|| panic!("no element #{id}"))
}

fn style<'a>(s: &'a StyledDocument, id: &str) -> &'a ComputedStyle {
    s.style(by_id(&s.document, id)).expect("styled")
}

const RED: Rgba = Rgba::rgb(255, 0, 0);
const GREEN: Rgba = Rgba::rgb(0, 128, 0);
const BLUE: Rgba = Rgba::rgb(0, 0, 255);

#[test]
fn declarative_shadow_roots_attach_to_their_host() {
    let s = styled(
        "<div id=host><template shadowrootmode=open><p id=inner>in</p><slot></slot></template>\
         <span id=light>light</span></div>\
         <div id=closed><template shadowrootmode=closed><b>x</b></template></div>\
         <div id=bad><template shadowrootmode=sideways><b>x</b></template></div>",
    );
    let doc = &s.document;
    let host = by_id(doc, "host");
    let root = doc.shadow_root(host).expect("open root");
    assert!(doc.shadow(root).unwrap().open);
    assert!(
        !doc.shadow(doc.shadow_root(by_id(doc, "closed")).unwrap())
            .unwrap()
            .open
    );
    // An invalid mode leaves an ordinary template.
    assert!(doc.shadow_root(by_id(doc, "bad")).is_none());
    // The template is not in the host's children.
    assert!(
        doc.descendants(host)
            .all(|n| doc.element(n).is_none_or(|e| !e.is_html("template")))
    );
    // The flat tree: the host shows its shadow tree, the slot its assigned node.
    assert_eq!(doc.flat_children(host), doc.flat_children(root));
    let light = by_id(doc, "light");
    let slot = doc.assigned_slot(light).expect("assigned");
    assert_eq!(doc.flat_parent(light), Some(slot));
    assert_eq!(doc.containing_shadow_host(by_id(doc, "inner")), Some(host));
}

#[test]
fn styles_are_scoped_to_their_tree() {
    let s = styled(
        "<style>p { color: blue } #host { color: green }</style>\
         <div id=host><template shadowrootmode=open>\
           <style>p { color: red; font-style: italic }</style>\
           <p id=inner>in</p><slot></slot>\
         </template><p id=light>light</p></div><p id=outside>out</p>",
    );
    // Document rules do not reach into the shadow tree, shadow rules do not leak out.
    assert_eq!(style(&s, "inner").color, RED);
    assert_eq!(style(&s, "inner").font_style, FontStyle::Italic);
    assert_eq!(style(&s, "light").color, BLUE);
    assert_eq!(style(&s, "light").font_style, FontStyle::Normal);
    assert_eq!(style(&s, "outside").color, BLUE);
}

#[test]
fn host_rules_lose_to_the_document_unless_important() {
    let s = styled(
        "<style>#a { color: green } #b { color: red }</style>\
         <div id=a><template shadowrootmode=open><style>:host { color: red }</style>\
         </template></div>\
         <div id=b><template shadowrootmode=open><style>:host { color: green !important }</style>\
         </template></div>\
         <div id=c><template shadowrootmode=open><style>:host(.x) { color: green }</style>\
         <span id=in>t</span></template></div>",
    );
    assert_eq!(style(&s, "a").color, GREEN);
    assert_eq!(style(&s, "b").color, GREEN);
    // `:host(.x)` does not match a host without the class; descendants inherit from the host.
    assert_ne!(style(&s, "c").color, GREEN);
    assert_eq!(style(&s, "in").color, style(&s, "c").color);
}

#[test]
fn slotted_rules_style_assigned_elements() {
    let s = styled(
        "<div id=host><template shadowrootmode=open>\
           <style>::slotted(p) { color: green } ::slotted(p)::before { content: 'A' }\
           slot { color: blue }</style>\
           <slot></slot></template>\
         <p id=p>p</p><span id=span>s</span></div>",
    );
    assert_eq!(style(&s, "p").color, GREEN);
    // Slotted elements inherit from their slot.
    assert_eq!(style(&s, "span").color, BLUE);
    let before = s
        .pseudo_style(by_id(&s.document, "p"), PseudoElement::Before)
        .expect("::before");
    assert_eq!(
        before.content,
        Content::Items(vec![ContentItem::String("A".into())], None)
    );
}

#[test]
fn fallback_content_shows_only_for_empty_slots() {
    let s = styled(
        "<div id=h1><template shadowrootmode=open><slot><b id=fb1>fallback</b></slot>\
         </template></div>\
         <div id=h2><template shadowrootmode=open><slot><b id=fb2>fallback</b></slot>\
         <slot name=n></slot></template><i id=un slot=missing>x</i><i id=named slot=n>y</i></div>",
    );
    let doc = &s.document;
    assert!(doc.in_flat_tree(by_id(doc, "fb1")));
    // h2's default slot gets no node (the light children name other slots): its fallback
    // shows; the node for a slot that does not exist is not rendered.
    assert!(doc.in_flat_tree(by_id(doc, "fb2")));
    assert!(!doc.in_flat_tree(by_id(doc, "un")));
    assert!(doc.in_flat_tree(by_id(doc, "named")));
}
