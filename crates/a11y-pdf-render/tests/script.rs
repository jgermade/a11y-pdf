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

/// Runs `script` (which leaves its findings in `out`) after `body`; returns them.
fn out(body: &str, script: &str) -> String {
    let (doc, errors) = run(&format!(
        "<!DOCTYPE html><body>{body}<p id=log></p><script>let out = [];\n{script}\n\
         document.getElementById('log').setAttribute('data-out', out.join(' '));</script>"
    ));
    assert!(errors.is_empty(), "{errors:?}");
    attr(&doc, "log", "data-out").unwrap_or_default()
}

#[test]
fn elements_keep_their_namespace_and_attribute_case() {
    let (doc, errors) = run("<div id=c></div><script>\
           const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');\
           svg.setAttribute('viewBox', '0 0 10 10');\
           svg.setAttributeNS('http://www.w3.org/1999/xlink', 'xlink:href', '#a');\
           c.appendChild(svg);\
           c.setAttribute('DATA-X', '1');\
           c.innerHTML += '<svg><linearGradient id=g /></svg>';\
         </script>");
    assert!(errors.is_empty(), "{errors:?}");
    let svgs: Vec<_> = doc
        .descendants(Document::ROOT)
        .filter_map(|n| doc.element(n))
        .filter(|e| &*e.name.local == "svg")
        .collect();
    assert_eq!(svgs.len(), 2);
    for svg in &svgs {
        assert_eq!(&*svg.name.ns, "http://www.w3.org/2000/svg");
    }
    assert_eq!(svgs[0].attr("viewBox"), Some("0 0 10 10"));
    let xlink = svgs[0]
        .attrs
        .iter()
        .find(|a| &*a.name.local == "href")
        .unwrap();
    assert_eq!(&*xlink.name.ns, "http://www.w3.org/1999/xlink");
    // HTML attribute names are lowercased; SVG element names keep their case.
    assert_eq!(attr(&doc, "c", "data-x").as_deref(), Some("1"));
    assert!(
        doc.descendants(Document::ROOT)
            .filter_map(|n| doc.element(n))
            .any(|e| &*e.name.local == "linearGradient")
    );
}

#[test]
fn style_sheet_changes_are_written_back() {
    let (doc, errors) = run(
        "<style id=s>@page { } h1 { color: red } @media print { p { color: blue } }</style>\
         <script>\
           const sheet = document.getElementById('s').sheet;\
           sheet.cssRules[1].style.color = 'green';\
           sheet.cssRules[0].insertRule('@top-center { content: \"T\" }');\
           sheet.cssRules[0].style.setProperty('margin', '1cm');\
           sheet.cssRules[2].insertRule('a { color: navy }', 1);\
           sheet.deleteRule(sheet.insertRule('b { x: y }', 3));\
           document.title = [document.styleSheets.length, sheet.cssRules.length,\
             sheet.cssRules[2].media.mediaText, sheet.cssRules[2].cssRules.length].join();\
         </script>",
    );
    assert!(errors.is_empty(), "{errors:?}");
    let style = doc
        .descendants(Document::ROOT)
        .find(|&n| doc.element(n).is_some_and(|e| e.is_html("style")))
        .unwrap();
    assert_eq!(
        doc.text_content(style),
        "@page { margin: 1cm; @top-center { content: \"T\"; } }\n\
         h1 { color: green; }\n\
         @media print { p { color: blue; } a { color: navy; } }"
    );
    let title = doc
        .descendants(Document::ROOT)
        .find(|&n| doc.element(n).is_some_and(|e| e.is_html("title")))
        .unwrap();
    assert_eq!(doc.text_content(title), "1,3,print,2");
}

#[test]
fn templates_fragments_and_parsers() {
    let found = out(
        "<template id=t><li>a</li><li>b</li></template><ul id=u></ul>",
        "const t = document.getElementById('t');\
         out.push(t.content.childNodes.length, t.innerHTML);\
         document.getElementById('u').append(t.content.cloneNode(true));\
         out.push(document.querySelectorAll('#u li').length);\
         const f = document.createDocumentFragment(); f.append('x', document.createElement('i'));\
         out.push(f.nodeType, f.childNodes.length);\
         const d = new DOMParser().parseFromString('<title>T</title><p>p</p>', 'text/html');\
         out.push(d.title, d.body.innerHTML);\
         const s = new DOMParser().parseFromString('<svg><circle r=\"1\"/></svg>', 'image/svg+xml');\
         out.push(s.documentElement.namespaceURI === 'http://www.w3.org/2000/svg');\
         out.push(new XMLSerializer().serializeToString(s.documentElement));",
    );
    assert_eq!(
        found,
        "2 <li>a</li><li>b</li> 2 11 2 T <p>p</p> true \
         <svg xmlns=\"http://www.w3.org/2000/svg\"><circle r=\"1\"></circle></svg>"
    );
}

#[test]
fn events_capture_and_bubble() {
    let found = out(
        "<div id=a><b id=b></b></div>",
        "const log = (s) => () => out.push(s);\
         a.addEventListener('x', log('capture'), true);\
         a.addEventListener('x', log('bubble'));\
         b.addEventListener('x', log('target'), { once: true });\
         b.dispatchEvent(new Event('x', { bubbles: true }));\
         b.dispatchEvent(new Event('x'));",
    );
    assert_eq!(found, "capture target bubble capture");
}

#[test]
fn ranges_and_tree_walkers() {
    let found = out(
        "<p id=p>one <b>two</b> three</p>",
        "const p = document.getElementById('p');\
         const r = document.createRange();\
         r.setStart(p.firstChild, 2); r.setEnd(p.lastChild, 3);\
         out.push(JSON.stringify(r.toString()));\
         const f = r.extractContents();\
         out.push(f.childNodes.length, JSON.stringify(p.textContent));\
         const w = document.createTreeWalker(document.body, NodeFilter.SHOW_ELEMENT);\
         const names = []; while (w.nextNode()) names.push(w.currentNode.localName);\
         out.push(names.join('/'));\
         out.push(p.compareDocumentPosition(document.getElementById('log')));\
         const sel = document.createElement('select'); sel.innerHTML = '<option>a<option value=v>b';\
         sel.value = 'v'; out.push(sel.value, sel.selectedIndex);",
    );
    // The `<b>` went out with the extracted contents.
    assert_eq!(found, "\"e two th\" 3 \"onree\" p/p/script 4 v 1");
}

#[test]
fn locale_formatting_without_intl_is_reported() {
    let (_, errors) = run("<script>\
         const d = new Date(2026, 0, 5);\
         d.toLocaleDateString(); d.toLocaleDateString('en-US');\
         d.toLocaleDateString('es-ES'); d.toLocaleDateString('fr-FR');\
         (1234.5).toLocaleString('de-DE');\
       </script>");
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors[0].starts_with("Date.toLocaleDateString(es-ES)"));
    assert!(errors[1].starts_with("Number.toLocaleString(de-DE)"));
}

#[test]
fn trees_cannot_grow_too_deep() {
    let (doc, errors) = run("<div id=a></div><div id=b></div><script>\
         let e = document.getElementById('a'), depth = 0;\
         try { for (;;) { e = e.appendChild(document.createElement('div')); depth++; } }\
         catch (x) { document.title = x.name + ' ' + depth; }\
         try { b.innerHTML = '<b>'.repeat(1000); } catch (x) { document.title += ' ' + x.name; }\
       </script>");
    assert!(errors.is_empty(), "{errors:?}");
    let title = doc
        .descendants(Document::ROOT)
        .find(|&n| doc.element(n).is_some_and(|e| e.is_html("title")))
        .map(|t| doc.text_content(t));
    // html (1), body (2), div#a (3): 509 more levels fit.
    assert_eq!(
        title.as_deref(),
        Some("HierarchyRequestError 509 HierarchyRequestError")
    );
    let deepest = doc
        .descendants(Document::ROOT)
        .map(|n| {
            let mut d = 0;
            let mut p = doc.node(n).parent;
            while let Some(q) = p {
                d += 1;
                p = doc.node(q).parent;
            }
            d
        })
        .max();
    assert_eq!(deepest, Some(a11y_pdf_render::dom::MAX_DEPTH));
}

#[test]
fn scripts_cannot_grow_the_document_past_the_limits() {
    let options = ScriptOptions {
        max_nodes: 1000,
        max_text: 10_000,
        ..ScriptOptions::default()
    };
    let doc = Document::parse_with_scripting(
        "<body><script>\
           const names = [];\
           for (const f of [\
             () => { for (;;) document.body.append(document.createElement('p')); },\
             () => { for (;;) document.body.append('x'.repeat(100)); },\
             () => { document.body.setAttribute('data-x', 'y'.repeat(20000)); },\
             () => { document.body.innerHTML = '<i></i>'.repeat(5000); },\
           ]) { try { f(); } catch (e) { names.push(e.name); } }\
           console.error(names.join());\
         </script>",
        true,
    );
    let before = doc.len();
    let (doc, report) = run_scripts(doc, None, &options);
    // The limit, once; then what each attempt threw (reported by the script).
    assert_eq!(report.errors.len(), 2, "{:#?}", report.errors);
    assert!(report.errors[0].contains("limit"));
    assert_eq!(
        report.errors[1],
        "QuotaExceededError,QuotaExceededError,QuotaExceededError,QuotaExceededError"
    );
    assert!(doc.len() <= before + 1000);
}

#[test]
fn nodes_go_only_where_the_dom_allows() {
    let found = out(
        "",
        "const t = document.createTextNode('t');\
         for (const [parent, child] of [[t, document.createElement('i')],\
             [document, document.createElement('html')], [document, t],\
             [document.body, new DOMParser().parseFromString('', 'text/html')],\
             [document.body, document.body.parentNode]]) {\
           try { parent.appendChild(child); out.push('ok'); } catch (e) { out.push(e.name); }\
         }",
    );
    assert_eq!(
        found,
        "HierarchyRequestError HierarchyRequestError HierarchyRequestError \
         HierarchyRequestError HierarchyRequestError"
    );
}

#[test]
fn made_up_nodes_reach_nothing() {
    // The native functions are not reachable from the page, and a wrapper made with a
    // node id of its own is refused by them instead of reaching memory.
    let found = out(
        "<i id=keep>keep</i>",
        "out.push(typeof __host);\
         for (const id of [1e9, -5, 2 ** 31 - 1, 2 ** 40, NaN, 0.5]) {\
           const f = Object.create(Element.prototype);\
           Object.defineProperty(f, '__id', { value: id });\
           for (const op of [() => f.appendChild(document.createElement('b')),\
               () => document.body.appendChild(f), () => { f.textContent = 'x'; },\
               () => f.setAttribute('id', 'y'), () => { f.innerHTML = '<b>'; }]) {\
             try { op(); } catch (e) {}\
           }\
           out.push(String(f.firstChild));\
         }\
         out.push(document.getElementById('keep').textContent);",
    );
    // NaN and 0.5 convert to 0, the document itself: a real node, so its first child.
    assert_eq!(
        found,
        "undefined null null null null [object Object] [object Object] keep"
    );
}

#[test]
fn scripts_attach_shadow_roots() {
    let (doc, errors) = run("<body><div id=h><span id=s>light</span></div>\
         <div id=c></div><a id=p></a><script>\
           const r = h.attachShadow({mode: 'open'});\
           r.innerHTML = '<b id=inner>in</b><slot></slot>';\
           const closed = c.attachShadow({mode: 'closed'});\
           const out = [\
             h.shadowRoot === r, r.host === h, r.mode, c.shadowRoot,\
             r.getElementById ? 1 : 1,\
             document.querySelectorAll('#inner').length,\
             r.querySelectorAll('#inner').length,\
             s.assignedSlot === r.querySelector('slot'),\
             r.querySelector('slot').assignedNodes().length,\
             r.querySelector('#inner').getRootNode() === r,\
             r.querySelector('#inner').getRootNode({composed: true}) === document,\
             r.querySelector('#inner').isConnected,\
           ];\
           try { h.attachShadow({mode: 'open'}); } catch (e) { out.push(e.name); }\
           try { p.attachShadow({mode: 'open'}); } catch (e) { out.push(e.name); }\
           console.error(out.join());\
         </script>");
    assert_eq!(
        errors,
        ["true,true,open,,1,0,1,true,1,true,true,true,NotSupportedError,NotSupportedError"]
    );
    let host = doc
        .descendants(Document::ROOT)
        .find(|&n| doc.element(n).and_then(|e| e.attr("id")) == Some("h"))
        .unwrap();
    let root = doc.shadow_root(host).expect("shadow root");
    assert!(doc.text_content(root).contains("in"));
}

#[test]
fn custom_elements_upgrade_and_react() {
    let (doc, errors) = run("<body><x-card id=a title=First></x-card><script>\
           const log = [];\
           class Card extends HTMLElement {\
             static observedAttributes = ['title'];\
             constructor() { super(); this.attachShadow({mode: 'open'}).innerHTML = '<h2></h2><slot></slot>'; }\
             connectedCallback() { log.push('connected ' + this.id); }\
             attributeChangedCallback(n, o, v) { this.shadowRoot.querySelector('h2').textContent = v; log.push(n + '=' + v); }\
           }\
           customElements.define('x-card', Card);\
           const b = document.createElement('x-card');\
           b.id = 'b';\
           b.setAttribute('title', 'Second');\
           document.body.appendChild(b);\
           log.push(a instanceof Card, customElements.get('x-card') === Card);\
           try { customElements.define('nodash', Card); } catch (e) { log.push(e.name); }\
           console.error(log.join('|'));\
         </script>");
    assert_eq!(
        errors,
        ["title=First|connected a|title=Second|connected b|true|true|SyntaxError"]
    );
    let titles: Vec<String> = doc
        .shadow_roots()
        .into_iter()
        .map(|r| doc.text_content(r))
        .collect();
    assert_eq!(titles, ["First", "Second"]);
}
