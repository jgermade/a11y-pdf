//! Running a document's scripts before it is styled (the `scripts` feature).
#![cfg(feature = "scripts")]

use std::time::Duration;

use a11y_pdf_render::dom::Document;
use a11y_pdf_render::script::{ScriptOptions, run_scripts};

fn run(html: &str) -> (Document, Vec<String>) {
    let doc = Document::parse_with_scripting(html, true);
    let (doc, report) = run_scripts(doc, None, &ScriptOptions::default());
    (doc, report.errors)
}

fn attr(doc: &Document, id: &str, name: &str) -> Option<String> {
    doc.descendants(Document::ROOT)
        .find(|&n| doc.element(n).and_then(|e| e.attr("id")) == Some(id))
        .and_then(|n| doc.element(n)?.attr(name).map(str::to_owned))
}

#[test]
fn scripts_change_attributes_styles_and_classes() {
    let (doc, errors) = run(
        "<html class='reftest-wait'><div id=a style='color: red'></div>\
         <script>\
           a.style.backgroundColor = 'green';\
           a.style.color = '';\
           document.getElementById('a').classList.add('x', 'y');\
           document.documentElement.classList.remove('reftest-wait');\
         </script>",
    );
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(
        attr(&doc, "a", "style").as_deref(),
        Some("background-color: green")
    );
    assert_eq!(attr(&doc, "a", "class").as_deref(), Some("x y"));
    let html = doc.document_element().unwrap();
    assert_eq!(doc.element(html).unwrap().attr("class"), Some(""));
}

#[test]
fn scripts_build_and_move_nodes() {
    let (doc, errors) = run("<body><p id=p>old</p><div id=d></div><script>\
           const s = document.createElement('span');\
           s.textContent = 'new';\
           d.appendChild(s);\
           d.insertAdjacentHTML('beforeend', '<b id=b>bold</b>');\
           p.remove();\
           document.querySelector('#b').setAttribute('data-x', '1');\
         </script>");
    assert!(errors.is_empty(), "{errors:?}");
    assert!(attr(&doc, "p", "id").is_none());
    assert_eq!(attr(&doc, "b", "data-x").as_deref(), Some("1"));
    let body = doc.find_html("body").unwrap();
    assert!(doc.text_content(body).contains("newbold"));
}

#[test]
fn load_events_timers_and_promises_run_in_order() {
    let (doc, errors) = run("<div id=log></div><script>\
           const add = (s) => log.setAttribute('data-log', (log.getAttribute('data-log') || '') + s);\
           setTimeout(() => add('t2'), 20);\
           requestAnimationFrame(() => add('raf'));\
           Promise.resolve().then(() => add('p'));\
           window.addEventListener('load', () => add('load'));\
           document.addEventListener('DOMContentLoaded', () => add('dcl'));\
           add('s');\
         </script>");
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(
        attr(&doc, "log", "data-log").as_deref(),
        Some("spdclloadraft2")
    );
}

#[test]
fn exceptions_are_reported_and_runaway_scripts_stopped() {
    let (_, errors) =
        run("<script>throw new Error('boom')</script><script>undefinedThing()</script>");
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors[0].contains("boom"));

    let doc = Document::parse_with_scripting("<script>for(;;){}</script>", true);
    let options = ScriptOptions {
        time_limit: Duration::from_millis(100),
        ..ScriptOptions::default()
    };
    let (_, report) = run_scripts(doc, None, &options);
    assert!(!report.errors.is_empty());
}

#[test]
fn external_scripts_come_from_the_loader() {
    let doc = Document::parse_with_scripting(
        "<div id=a></div><script src='x.js'></script><script src='missing.js'></script>",
        true,
    );
    let load = |url: &str| (url == "x.js").then(|| "a.setAttribute('title', 'loaded')".to_owned());
    let (doc, report) = run_scripts(doc, Some(&load), &ScriptOptions::default());
    assert_eq!(attr(&doc, "a", "title").as_deref(), Some("loaded"));
    assert_eq!(report.errors, ["external script not loaded: missing.js"]);
}
