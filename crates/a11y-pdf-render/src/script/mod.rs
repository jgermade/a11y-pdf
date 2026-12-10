//! Runs the scripts of a document before it is styled (the `scripts` feature).
//!
//! The scripts run in QuickJS (through `rquickjs`) with a minimal DOM over the
//! renderer's [`Document`] (`prelude.js`): they can read and change the tree, its
//! attributes, inline styles and text. There is no network, file system or module
//! loading of their own: external scripts (`src`) come from the caller's loader, as
//! style sheets and images do. Layout is not known while they
//! run: geometry (`offsetTop`, `getBoundingClientRect()`…) reads as 0, and the
//! document is laid out once, as the scripts leave it. After the scripts, the
//! `DOMContentLoaded` and `load` events fire, then timers and animation frames run in
//! order on a virtual clock (no real waiting). A time and a memory limit stop scripts
//! that run away.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use rquickjs::context::EvalOptions;
use rquickjs::function::Func;
use rquickjs::{CatchResultExt, Context, Ctx, Function, Object, Runtime, Value};

use html5ever::Namespace;

use crate::dom::{Document, NodeData, NodeId};

/// Limits for [`run_scripts`].
#[derive(Debug, Clone, Copy)]
pub struct ScriptOptions {
    /// How long the scripts, events and timers may run together.
    pub time_limit: Duration,
    /// The most memory the JavaScript heap may use, in bytes.
    pub memory_limit: usize,
    /// The most timers and animation frames that run after the scripts.
    pub max_timers: usize,
}

impl Default for ScriptOptions {
    fn default() -> Self {
        ScriptOptions {
            time_limit: Duration::from_secs(5),
            memory_limit: 64 << 20,
            max_timers: 10_000,
        }
    }
}

/// What running the scripts did.
#[derive(Debug, Clone, Default)]
pub struct ScriptReport {
    /// How many scripts ran.
    pub scripts: usize,
    /// Uncaught exceptions, `console.error` messages and scripts that were skipped.
    pub errors: Vec<String>,
}

/// Loads the source of an external script or style sheet by URL.
pub type ScriptLoadFn<'a> = dyn Fn(&str) -> Option<String> + 'a;

/// The source of each script of the document to run, in document order: classic
/// scripts (a JavaScript type or none), inline or loaded with `load`. Scripts that
/// cannot be loaded are reported.
fn scripts(
    doc: &Document,
    load: Option<&ScriptLoadFn>,
    errors: &mut Vec<String>,
) -> Vec<(NodeId, String)> {
    let mut out = Vec::new();
    for id in doc.descendants(Document::ROOT) {
        let Some(e) = doc.element(id).filter(|e| e.is_html("script")) else {
            continue;
        };
        let kind = e.attr("type").unwrap_or("").trim().to_ascii_lowercase();
        let classic = kind.is_empty()
            || matches!(
                kind.as_str(),
                "text/javascript" | "application/javascript" | "text/ecmascript" | "module"
            );
        if !classic {
            continue;
        }
        if let Some(src) = e.attr("src") {
            match load.and_then(|f| f(src.trim())) {
                Some(source) => out.push((id, source)),
                None => errors.push(format!("external script not loaded: {src}")),
            }
            continue;
        }
        out.push((id, doc.text_content(id)));
    }
    out
}

/// The text of the style sheets linked from the document (`<link rel=stylesheet>`),
/// by `href`, for the CSSOM: host functions cannot call the loader.
fn linked_sheets(doc: &Document, load: Option<&ScriptLoadFn>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(load) = load else {
        return out;
    };
    for id in doc.descendants(Document::ROOT) {
        let Some(e) = doc.element(id).filter(|e| e.is_html("link")) else {
            continue;
        };
        let stylesheet = e.attr("rel").is_some_and(|r| {
            r.split_ascii_whitespace()
                .any(|t| t.eq_ignore_ascii_case("stylesheet"))
        });
        if let (true, Some(href)) = (stylesheet, e.attr("href"))
            && !out.contains_key(href)
            && let Some(text) = load(href.trim())
        {
            out.insert(href.to_owned(), text);
        }
    }
    out
}

/// Runs the scripts of `doc` on it (external ones loaded with `load`), then its load
/// events and timers; returns the document as they left it.
pub fn run_scripts(
    doc: Document,
    load: Option<&ScriptLoadFn>,
    options: &ScriptOptions,
) -> (Document, ScriptReport) {
    let mut report = ScriptReport::default();
    let sources = scripts(&doc, load, &mut report.errors);
    if sources.is_empty() {
        return (doc, report);
    }
    let sheets = linked_sheets(&doc, load);
    let doc = Rc::new(RefCell::new(doc));
    let errors = Rc::new(RefCell::new(Vec::new()));
    match run(&doc, &errors, sheets, &sources, options) {
        Ok(n) => report.scripts = n,
        Err(e) => report.errors.push(format!("script engine: {e}")),
    }
    report.errors.extend(errors.borrow_mut().drain(..));
    let doc = match Rc::try_unwrap(doc) {
        Ok(cell) => cell.into_inner(),
        Err(rc) => rc.borrow().clone(),
    };
    (doc, report)
}

fn run(
    doc: &Rc<RefCell<Document>>,
    errors: &Rc<RefCell<Vec<String>>>,
    sheets: HashMap<String, String>,
    sources: &[(NodeId, String)],
    options: &ScriptOptions,
) -> rquickjs::Result<usize> {
    let rt = Runtime::new()?;
    rt.set_memory_limit(options.memory_limit);
    rt.set_max_stack_size(1 << 20);
    let deadline = Instant::now() + options.time_limit;
    rt.set_interrupt_handler(Some(Box::new(move || Instant::now() > deadline)));
    let ctx = Context::full(&rt)?;
    let mut ran = 0;
    ctx.with(|ctx| -> rquickjs::Result<()> {
        let host = host(&ctx, doc, errors, sheets)?;
        ctx.globals().set("__host", host)?;
        let mut prelude = EvalOptions::default();
        prelude.strict = true;
        if let Err(e) = ctx
            .eval_with_options::<(), _>(include_str!("prelude.js"), prelude)
            .catch(&ctx)
        {
            errors.borrow_mut().push(format!("prelude: {e}"));
            return Ok(());
        }
        ctx.globals().remove("__host")?;
        let report = |e: String| errors.borrow_mut().push(e);
        let named: Function = ctx.globals().get("__defineNamed")?;
        let current: Function = ctx.globals().get("__currentScript")?;
        for (script, source) in sources {
            if let Err(e) = named.call::<_, ()>(()).catch(&ctx) {
                report(format!("named properties: {e}"));
            }
            let _ = current.call::<_, ()>((script.0 as i32,));
            let mut opts = EvalOptions::default();
            opts.strict = false;
            if let Err(e) = ctx
                .eval_with_options::<(), _>(source.as_str(), opts)
                .catch(&ctx)
            {
                report(format!("uncaught exception: {e}"));
            }
            ran += 1;
            let _ = current.call::<_, ()>((-1,));
            drain(&ctx, &report);
            if Instant::now() > deadline {
                report("scripts stopped: time limit".into());
                return Ok(());
            }
        }
        let _ = named.call::<_, ()>(());
        let finish: Function = ctx.globals().get("__finish")?;
        if let Err(e) = finish.call::<_, Value>(()).catch(&ctx) {
            report(format!("uncaught exception: {e}"));
        }
        drain(&ctx, &report);
        let next: Function = ctx.globals().get("__nextTimer")?;
        for _ in 0..options.max_timers {
            match next.call::<_, bool>(()).catch(&ctx) {
                Ok(true) => drain(&ctx, &report),
                Ok(false) => break,
                Err(e) => {
                    report(format!("uncaught exception: {e}"));
                    break;
                }
            }
            if Instant::now() > deadline {
                report("timers stopped: time limit".into());
                break;
            }
        }
        Ok(())
    })?;
    Ok(ran)
}

/// Runs the pending promise jobs.
fn drain(ctx: &Ctx<'_>, report: &dyn Fn(String)) {
    for _ in 0..10_000 {
        match ctx.drain_jobs() {
            Ok(()) => return,
            Err(e) => report(format!("uncaught exception in a promise job: {e:?}")),
        }
    }
}

/// The native functions of the DOM prelude. Nodes are numbers; -1 is none.
fn host<'js>(
    ctx: &Ctx<'js>,
    doc: &Rc<RefCell<Document>>,
    errors: &Rc<RefCell<Vec<String>>>,
    sheets: HashMap<String, String>,
) -> rquickjs::Result<Object<'js>> {
    let h = Object::new(ctx.clone())?;
    let id = |n: i32| NodeId(n.max(0) as usize);
    let num = |n: Option<NodeId>| n.map_or(-1, |n| n.0 as i32);
    // Whether `n` names a node of the document.
    let valid = |d: &Document, n: i32| n >= 0 && (n as usize) < d.len();

    macro_rules! def {
        ($name:literal, $f:expr) => {
            h.set($name, Func::from($f))?;
        };
    }

    let d = doc.clone();
    def!("kind", move |n: i32| -> i32 {
        let d = d.borrow();
        if !valid(&d, n) {
            return 0;
        }
        match &d.node(id(n)).data {
            NodeData::Element(_) => 1,
            NodeData::Text(_) => 3,
            NodeData::Comment(_) | NodeData::ProcessingInstruction => 8,
            NodeData::Document => 9,
            NodeData::Doctype => 10,
        }
    });
    macro_rules! link {
        ($name:literal, $field:ident) => {
            let d = doc.clone();
            def!($name, move |n: i32| -> i32 {
                let d = d.borrow();
                if !valid(&d, n) {
                    return -1;
                }
                num(d.node(id(n)).$field)
            });
        };
    }
    link!("parent", parent);
    link!("first", first_child);
    link!("last", last_child);
    link!("next", next_sibling);
    link!("prev", prev_sibling);

    let d = doc.clone();
    def!("tag", move |n: i32| -> String {
        let d = d.borrow();
        if !valid(&d, n) {
            return String::new();
        }
        d.element(id(n))
            .map(|e| e.name.local.to_string())
            .unwrap_or_default()
    });
    let d = doc.clone();
    def!("ns", move |n: i32| -> String {
        let d = d.borrow();
        if !valid(&d, n) {
            return String::new();
        }
        d.element(id(n))
            .map(|e| e.name.ns.to_string())
            .unwrap_or_default()
    });
    let d = doc.clone();
    def!("qname", move |n: i32| -> String {
        let d = d.borrow();
        if !valid(&d, n) {
            return String::new();
        }
        d.element(id(n))
            .map(|e| crate::dom::qualified(&e.name).into_owned())
            .unwrap_or_default()
    });
    let d = doc.clone();
    def!("attr", move |n: i32, name: String| -> Option<String> {
        let d = d.borrow();
        if !valid(&d, n) {
            return None;
        }
        d.attr_qualified(id(n), &name).map(str::to_owned)
    });
    let d = doc.clone();
    def!("attrNames", move |n: i32| -> Vec<String> {
        let d = d.borrow();
        if !valid(&d, n) {
            return Vec::new();
        }
        d.element(id(n))
            .map(|e| {
                e.attrs
                    .iter()
                    .map(|a| crate::dom::qualified(&a.name).into_owned())
                    .collect()
            })
            .unwrap_or_default()
    });
    // Every attribute as [namespace, prefix, local name, value].
    let d = doc.clone();
    def!("attrList", move |n: i32| -> Vec<Vec<String>> {
        let d = d.borrow();
        if !valid(&d, n) {
            return Vec::new();
        }
        d.element(id(n))
            .map(|e| {
                e.attrs
                    .iter()
                    .map(|a| {
                        vec![
                            a.name.ns.to_string(),
                            a.name
                                .prefix
                                .as_ref()
                                .map(|p| p.to_string())
                                .unwrap_or_default(),
                            a.name.local.to_string(),
                            a.value.to_string(),
                        ]
                    })
                    .collect()
            })
            .unwrap_or_default()
    });
    let d = doc.clone();
    def!("setAttr", move |n: i32, name: String, value: String| {
        let mut d = d.borrow_mut();
        if valid(&d, n) && is_name(&name) {
            d.set_attr_qualified(id(n), &name, &value);
        }
    });
    let d = doc.clone();
    def!("removeAttr", move |n: i32, name: String| {
        let mut d = d.borrow_mut();
        if valid(&d, n) {
            d.remove_attr_qualified(id(n), &name);
        }
    });
    let d = doc.clone();
    def!("attrNS", move |n: i32,
                         ns: String,
                         local: String|
          -> Option<String> {
        let d = d.borrow();
        if !valid(&d, n) {
            return None;
        }
        d.attr_ns(id(n), &Namespace::from(ns), &local)
            .map(str::to_owned)
    });
    let d = doc.clone();
    def!("setAttrNS", move |n: i32,
                            ns: String,
                            name: String,
                            value: String| {
        let mut d = d.borrow_mut();
        if valid(&d, n) && is_name(&name) {
            d.set_attr_ns(id(n), &Namespace::from(ns), &name, &value);
        }
    });
    let d = doc.clone();
    def!("removeAttrNS", move |n: i32, ns: String, local: String| {
        let mut d = d.borrow_mut();
        if valid(&d, n) {
            d.remove_attr_ns(id(n), &Namespace::from(ns), &local);
        }
    });
    let d = doc.clone();
    def!("text", move |n: i32| -> String {
        let d = d.borrow();
        if !valid(&d, n) {
            return String::new();
        }
        match &d.node(id(n)).data {
            NodeData::Text(t) | NodeData::Comment(t) => t.clone(),
            _ => String::new(),
        }
    });
    let d = doc.clone();
    def!("setText", move |n: i32, text: String| {
        let mut d = d.borrow_mut();
        if valid(&d, n) {
            d.set_text(id(n), &text);
        }
    });
    let d = doc.clone();
    def!("textContent", move |n: i32| -> String {
        let d = d.borrow();
        if !valid(&d, n) {
            return String::new();
        }
        d.text_content(id(n))
    });
    let d = doc.clone();
    def!("setTextContent", move |n: i32, text: String| {
        let mut d = d.borrow_mut();
        if valid(&d, n) && n != 0 {
            d.set_text_content(id(n), &text);
        }
    });
    let d = doc.clone();
    def!("create", move |name: String, ns: String| -> i32 {
        let name = if is_name(&name) { name } else { "div".into() };
        d.borrow_mut()
            .create_element_ns(&Namespace::from(ns), &name)
            .0 as i32
    });
    let d = doc.clone();
    def!("createText", move |text: String| -> i32 {
        d.borrow_mut().create_text(&text).0 as i32
    });
    let d = doc.clone();
    def!("createComment", move |text: String| -> i32 {
        d.borrow_mut().create_comment(&text).0 as i32
    });
    let d = doc.clone();
    def!("createFragment", move || -> i32 {
        d.borrow_mut().create_fragment().0 as i32
    });
    let d = doc.clone();
    def!("content", move |n: i32| -> i32 {
        let mut d = d.borrow_mut();
        if !valid(&d, n) {
            return -1;
        }
        num(d.template_contents(id(n)))
    });
    let d = doc.clone();
    def!("parseDocument", move |html: String| -> i32 {
        d.borrow_mut().parse_into(&html).0 as i32
    });
    let d = doc.clone();
    def!("append", move |parent: i32, child: i32| -> bool {
        let mut d = d.borrow_mut();
        valid(&d, parent) && valid(&d, child) && child != 0 && d.append_child(id(parent), id(child))
    });
    let d = doc.clone();
    def!("insertBefore", move |parent: i32,
                               child: i32,
                               reference: i32|
          -> bool {
        let mut d = d.borrow_mut();
        if !valid(&d, parent) || !valid(&d, child) || child == 0 {
            return false;
        }
        let reference = valid(&d, reference).then(|| id(reference));
        d.insert_before(id(parent), id(child), reference)
    });
    let d = doc.clone();
    def!("remove", move |n: i32| {
        let mut d = d.borrow_mut();
        if valid(&d, n) && n != 0 {
            d.remove(id(n));
        }
    });
    let d = doc.clone();
    def!("clone", move |n: i32, deep: bool| -> i32 {
        let mut d = d.borrow_mut();
        if !valid(&d, n) || n == 0 {
            return -1;
        }
        d.clone_node(id(n), deep).0 as i32
    });
    let d = doc.clone();
    def!("setInner", move |n: i32, html: String| {
        let mut d = d.borrow_mut();
        if !valid(&d, n) {
            return;
        }
        let Some(context) = d.element(id(n)).map(|e| e.name.clone()) else {
            return;
        };
        // A template's markup goes into its contents.
        let target = d.template_contents(id(n)).unwrap_or(id(n));
        let children: Vec<NodeId> = d.children(target).collect();
        for c in children {
            d.remove(c);
        }
        for c in d.parse_fragment(&context, &html) {
            d.append_child(target, c);
        }
    });
    let d = doc.clone();
    def!("query", move |n: i32,
                        selectors: String|
          -> Option<Vec<i32>> {
        let d = d.borrow();
        if !valid(&d, n) {
            return Some(Vec::new());
        }
        crate::css::selector::select_all(&d, id(n), &selectors)
            .map(|ids| ids.into_iter().map(|i| i.0 as i32).collect())
    });
    let d = doc.clone();
    def!("matches", move |n: i32,
                          selectors: String|
          -> Option<bool> {
        let d = d.borrow();
        if !valid(&d, n) {
            return Some(false);
        }
        crate::css::selector::element_matches(&d, id(n), &selectors)
    });
    let d = doc.clone();
    def!("ids", move || -> Vec<String> {
        let d = d.borrow();
        let mut out: Vec<String> = d
            .descendants(Document::ROOT)
            .filter_map(|n| d.element(n)?.attr("id"))
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .collect();
        out.dedup();
        out
    });
    def!("load", move |href: String| -> Option<String> {
        sheets.get(&href).cloned()
    });
    let e = errors.clone();
    def!("error", move |message: String| {
        let mut e = e.borrow_mut();
        if e.len() < 100 {
            e.push(message);
        }
    });
    Ok(h)
}

/// Whether `name` can name an element or attribute.
fn is_name(name: &str) -> bool {
    !name.is_empty()
        && !name
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '/' | '=' | '\0'))
}
