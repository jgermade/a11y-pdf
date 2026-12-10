// A minimal DOM over the renderer's document, for the scripts of a document run
// before it is styled and laid out. `__host` holds the native functions (nodes are
// numbers; -1 is none). Layout is not known while scripts run: geometry reads as 0.
(function (h) {
  "use strict";
  const g = globalThis;
  const cache = new Map();
  const listeners = [];
  const timers = [];
  let timerId = 0;
  let now = 0;

  function wrap(id) {
    if (id === undefined || id === null || id < 0) return null;
    let w = cache.get(id);
    if (w) return w;
    const k = h.kind(id);
    w = k === 1 ? new Element(id) : k === 3 ? new Text(id) : k === 8 ? new Comment(id) : new Node(id);
    cache.set(id, w);
    return w;
  }
  const idOf = (n) => {
    if (!(n instanceof Node)) throw new TypeError("not a node");
    return n.__id;
  };
  const toNode = (n) => (n instanceof Node ? n : document.createTextNode(String(n)));

  class DOMException extends Error {
    constructor(message, name) {
      super(message);
      this.name = name || "Error";
    }
  }

  class EventTarget {
    addEventListener(type, fn) {
      if (typeof fn === "function" || (fn && typeof fn.handleEvent === "function")) {
        listeners.push({ target: this, type: String(type), fn });
      }
    }
    removeEventListener(type, fn) {
      const i = listeners.findIndex((l) => l.target === this && l.type === type && l.fn === fn);
      if (i >= 0) listeners.splice(i, 1);
    }
    dispatchEvent(event) {
      fire(this, event.type, event);
      return true;
    }
  }

  class Event {
    constructor(type, init) {
      this.type = String(type);
      this.bubbles = !!(init && init.bubbles);
      this.defaultPrevented = false;
      this.timeStamp = now;
    }
    preventDefault() {
      this.defaultPrevented = true;
    }
    stopPropagation() {}
    stopImmediatePropagation() {}
  }

  function fire(target, type, event) {
    event = event || new Event(type);
    event.target = event.target || target;
    event.currentTarget = target;
    for (const l of listeners.slice()) {
      if (l.target === target && l.type === type) {
        try {
          if (typeof l.fn === "function") l.fn.call(target, event);
          else l.fn.handleEvent(event);
        } catch (e) {
          h.error(String(e && e.stack ? e + "\n" + e.stack : e));
        }
      }
    }
    const handler = target["on" + type];
    if (typeof handler === "function") {
      try {
        handler.call(target, event);
      } catch (e) {
        h.error(String(e));
      }
    }
  }

  class Node extends EventTarget {
    constructor(id) {
      super();
      Object.defineProperty(this, "__id", { value: id });
    }
    get nodeType() {
      return h.kind(this.__id);
    }
    get nodeName() {
      return "#node";
    }
    get ownerDocument() {
      return this === document ? null : document;
    }
    get parentNode() {
      return wrap(h.parent(this.__id));
    }
    get parentElement() {
      const p = this.parentNode;
      return p && p.nodeType === 1 ? p : null;
    }
    get firstChild() {
      return wrap(h.first(this.__id));
    }
    get lastChild() {
      return wrap(h.last(this.__id));
    }
    get nextSibling() {
      return wrap(h.next(this.__id));
    }
    get previousSibling() {
      return wrap(h.prev(this.__id));
    }
    get childNodes() {
      const out = [];
      for (let c = h.first(this.__id); c >= 0; c = h.next(c)) out.push(wrap(c));
      out.item = (i) => out[i] || null;
      return out;
    }
    get children() {
      const out = this.childNodes.filter((n) => n.nodeType === 1);
      out.item = (i) => out[i] || null;
      return out;
    }
    get childElementCount() {
      return this.children.length;
    }
    get firstElementChild() {
      return this.children[0] || null;
    }
    get lastElementChild() {
      const c = this.children;
      return c[c.length - 1] || null;
    }
    get nextElementSibling() {
      let n = this.nextSibling;
      while (n && n.nodeType !== 1) n = n.nextSibling;
      return n;
    }
    get previousElementSibling() {
      let n = this.previousSibling;
      while (n && n.nodeType !== 1) n = n.previousSibling;
      return n;
    }
    get isConnected() {
      for (let n = this; n; n = n.parentNode) if (n === document) return true;
      return false;
    }
    get textContent() {
      return h.textContent(this.__id);
    }
    set textContent(v) {
      h.setTextContent(this.__id, v === null || v === undefined ? "" : String(v));
    }
    get nodeValue() {
      return null;
    }
    hasChildNodes() {
      return h.first(this.__id) >= 0;
    }
    contains(other) {
      for (let n = other; n; n = n.parentNode) if (n === this) return true;
      return false;
    }
    appendChild(child) {
      if (child instanceof DocumentFragment) {
        for (const c of child.childNodes) this.appendChild(c);
        return child;
      }
      if (!h.append(this.__id, idOf(child))) throw new DOMException("hierarchy", "HierarchyRequestError");
      return child;
    }
    insertBefore(child, ref) {
      if (child instanceof DocumentFragment) {
        for (const c of child.childNodes) this.insertBefore(c, ref);
        return child;
      }
      if (!h.insertBefore(this.__id, idOf(child), ref ? idOf(ref) : -1))
        throw new DOMException("not a child", "NotFoundError");
      return child;
    }
    removeChild(child) {
      if (h.parent(idOf(child)) !== this.__id) throw new DOMException("not a child", "NotFoundError");
      h.remove(child.__id);
      return child;
    }
    replaceChild(child, old) {
      this.insertBefore(child, old);
      return this.removeChild(old);
    }
    cloneNode(deep) {
      return wrap(h.clone(this.__id, !!deep));
    }
    append(...nodes) {
      for (const n of nodes) this.appendChild(toNode(n));
    }
    prepend(...nodes) {
      const first = this.firstChild;
      for (const n of nodes) this.insertBefore(toNode(n), first);
    }
    replaceChildren(...nodes) {
      while (this.firstChild) this.removeChild(this.firstChild);
      this.append(...nodes);
    }
    // ChildNode
    remove() {
      h.remove(this.__id);
    }
    before(...nodes) {
      const p = this.parentNode;
      if (p) for (const n of nodes) p.insertBefore(toNode(n), this);
    }
    after(...nodes) {
      const p = this.parentNode;
      if (!p) return;
      const next = this.nextSibling;
      for (const n of nodes) p.insertBefore(toNode(n), next);
    }
    replaceWith(...nodes) {
      const p = this.parentNode;
      if (!p) return;
      this.before(...nodes);
      if (this.parentNode === p) p.removeChild(this);
    }
    getRootNode() {
      let n = this;
      while (n.parentNode) n = n.parentNode;
      return n;
    }
  }
  Node.ELEMENT_NODE = 1;
  Node.TEXT_NODE = 3;
  Node.COMMENT_NODE = 8;
  Node.DOCUMENT_NODE = 9;

  class CharacterData extends Node {
    get data() {
      return h.text(this.__id);
    }
    set data(v) {
      h.setText(this.__id, String(v));
    }
    get nodeValue() {
      return this.data;
    }
    set nodeValue(v) {
      this.data = v;
    }
    get length() {
      return this.data.length;
    }
    appendData(s) {
      this.data += String(s);
    }
  }
  class Text extends CharacterData {
    get nodeName() {
      return "#text";
    }
    get wholeText() {
      return this.data;
    }
    splitText(offset) {
      const d = this.data;
      this.data = d.slice(0, offset);
      const rest = document.createTextNode(d.slice(offset));
      this.after(rest);
      return rest;
    }
  }
  class Comment extends CharacterData {
    get nodeName() {
      return "#comment";
    }
  }

  // `class` as a list of tokens.
  class DOMTokenList {
    constructor(el, attr) {
      this._el = el;
      this._attr = attr;
    }
    get _list() {
      return (this._el.getAttribute(this._attr) || "").split(/\s+/).filter(Boolean);
    }
    _set(list) {
      this._el.setAttribute(this._attr, list.join(" "));
    }
    get length() {
      return this._list.length;
    }
    get value() {
      return this._el.getAttribute(this._attr) || "";
    }
    item(i) {
      return this._list[i] || null;
    }
    contains(t) {
      return this._list.includes(String(t));
    }
    add(...tokens) {
      const l = this._list;
      for (const t of tokens.map(String)) if (!l.includes(t)) l.push(t);
      this._set(l);
    }
    remove(...tokens) {
      const r = tokens.map(String);
      this._set(this._list.filter((t) => !r.includes(t)));
    }
    toggle(t, force) {
      t = String(t);
      const has = this.contains(t);
      const want = force === undefined ? !has : !!force;
      if (want && !has) this.add(t);
      if (!want && has) this.remove(t);
      return want;
    }
    replace(a, b) {
      const l = this._list;
      const i = l.indexOf(String(a));
      if (i < 0) return false;
      l[i] = String(b);
      this._set(l.filter((t, j) => l.indexOf(t) === j));
      return true;
    }
    forEach(fn) {
      this._list.forEach(fn);
    }
    toString() {
      return this.value;
    }
    [Symbol.iterator]() {
      return this._list[Symbol.iterator]();
    }
  }

  // The `style` attribute as declarations.
  const kebab = (name) =>
    name.startsWith("--") ? name : name.replace(/^css/, "").replace(/[A-Z]/g, (c) => "-" + c.toLowerCase()).replace(/^webkit-/, "-webkit-");
  function parseDecls(text) {
    const out = [];
    let depth = 0, quote = null, start = 0;
    const s = text || "";
    const push = (part) => {
      const i = part.indexOf(":");
      if (i < 0) return;
      const name = part.slice(0, i).trim().toLowerCase();
      let value = part.slice(i + 1).trim();
      let priority = "";
      const m = /!\s*important\s*$/i.exec(value);
      if (m) {
        priority = "important";
        value = value.slice(0, m.index).trim();
      }
      if (name) out.push([name.startsWith("--") ? part.slice(0, i).trim() : name, value, priority]);
    };
    for (let i = 0; i < s.length; i++) {
      const c = s[i];
      if (quote) {
        if (c === quote) quote = null;
      } else if (c === '"' || c === "'") quote = c;
      else if (c === "(") depth++;
      else if (c === ")") depth--;
      else if (c === ";" && depth <= 0) {
        push(s.slice(start, i));
        start = i + 1;
      }
    }
    push(s.slice(start));
    return out;
  }
  function styleOf(el) {
    const read = () => parseDecls(el.getAttribute("style"));
    const write = (decls) =>
      el.setAttribute("style", decls.map(([n, v, p]) => n + ": " + v + (p ? " !important" : "")).join("; "));
    const api = {
      getPropertyValue(name) {
        name = String(name).trim();
        const d = read().filter(([n]) => n === name.toLowerCase() || n === name).pop();
        return d ? d[1] : "";
      },
      getPropertyPriority(name) {
        const d = read().filter(([n]) => n === String(name).toLowerCase()).pop();
        return d ? d[2] : "";
      },
      setProperty(name, value, priority) {
        name = String(name).trim();
        if (!name.startsWith("--")) name = name.toLowerCase();
        const decls = read().filter(([n]) => n !== name);
        if (value !== null && value !== undefined && String(value) !== "") {
          decls.push([name, String(value), priority ? "important" : ""]);
        }
        write(decls);
      },
      removeProperty(name) {
        const old = api.getPropertyValue(name);
        api.setProperty(name, "");
        return old;
      },
      item(i) {
        const d = read()[i];
        return d ? d[0] : "";
      },
      get length() {
        return read().length;
      },
      get cssText() {
        return el.getAttribute("style") || "";
      },
      set cssText(v) {
        el.setAttribute("style", String(v));
      },
    };
    return new Proxy(api, {
      get(t, p) {
        if (typeof p !== "string" || p in t) return t[p];
        if (/^\d+$/.test(p)) return t.item(+p);
        return t.getPropertyValue(kebab(p));
      },
      set(t, p, v) {
        if (p === "cssText") t.cssText = v;
        else if (typeof p === "string") t.setProperty(kebab(p), v === null ? "" : String(v));
        return true;
      },
    });
  }

  const VOID = new Set(["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"]);
  const RAW = new Set(["style", "script", "xmp", "iframe", "noembed", "noframes", "plaintext"]);
  const escapeText = (s) => s.replace(/&/g, "&amp;").replace(/\u00a0/g, "&nbsp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  const escapeAttr = (s) => s.replace(/&/g, "&amp;").replace(/\u00a0/g, "&nbsp;").replace(/"/g, "&quot;");
  function serialize(node, parentTag) {
    switch (node.nodeType) {
      case 3:
        return RAW.has(parentTag) ? node.data : escapeText(node.data);
      case 8:
        return "<!--" + node.data + "-->";
      case 1: {
        const tag = h.tag(node.__id);
        let out = "<" + tag;
        for (const n of h.attrNames(node.__id)) out += " " + n + '="' + escapeAttr(h.attr(node.__id, n) || "") + '"';
        out += ">";
        if (VOID.has(tag)) return out;
        for (const c of node.childNodes) out += serialize(c, tag);
        return out + "</" + tag + ">";
      }
      default:
        return "";
    }
  }

  const ZERO_RECT = () => ({ x: 0, y: 0, top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0 });

  class Element extends Node {
    get tagName() {
      return h.tag(this.__id).toUpperCase();
    }
    get nodeName() {
      return this.tagName;
    }
    get localName() {
      return h.tag(this.__id);
    }
    get namespaceURI() {
      return "http://www.w3.org/1999/xhtml";
    }
    getAttribute(name) {
      const v = h.attr(this.__id, String(name).toLowerCase());
      return v === undefined || v === null ? null : v;
    }
    setAttribute(name, value) {
      h.setAttr(this.__id, String(name).toLowerCase(), String(value));
    }
    removeAttribute(name) {
      h.removeAttr(this.__id, String(name).toLowerCase());
    }
    hasAttribute(name) {
      return this.getAttribute(name) !== null;
    }
    toggleAttribute(name, force) {
      const has = this.hasAttribute(name);
      const want = force === undefined ? !has : !!force;
      if (want && !has) this.setAttribute(name, "");
      if (!want && has) this.removeAttribute(name);
      return want;
    }
    getAttributeNames() {
      return h.attrNames(this.__id);
    }
    get attributes() {
      return h.attrNames(this.__id).map((name) => ({ name, value: this.getAttribute(name) }));
    }
    setAttributeNS(ns, name, value) {
      this.setAttribute(String(name).replace(/^.*:/, ""), value);
    }
    getAttributeNS(ns, name) {
      return this.getAttribute(name);
    }
    removeAttributeNS(ns, name) {
      this.removeAttribute(name);
    }
    get id() {
      return this.getAttribute("id") || "";
    }
    set id(v) {
      this.setAttribute("id", v);
    }
    get className() {
      return this.getAttribute("class") || "";
    }
    set className(v) {
      this.setAttribute("class", v);
    }
    get classList() {
      return new DOMTokenList(this, "class");
    }
    get style() {
      return styleOf(this);
    }
    set style(v) {
      this.setAttribute("style", v);
    }
    get dataset() {
      const el = this;
      const attr = (p) => "data-" + p.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase());
      return new Proxy({}, {
        get: (t, p) => (typeof p === "string" ? el.getAttribute(attr(p)) ?? undefined : undefined),
        set: (t, p, v) => (el.setAttribute(attr(p), v), true),
        deleteProperty: (t, p) => (el.removeAttribute(attr(p)), true),
      });
    }
    get hidden() {
      return this.hasAttribute("hidden");
    }
    set hidden(v) {
      this.toggleAttribute("hidden", !!v);
    }
    get lang() {
      return this.getAttribute("lang") || "";
    }
    set lang(v) {
      this.setAttribute("lang", v);
    }
    get title() {
      return this.getAttribute("title") || "";
    }
    set title(v) {
      this.setAttribute("title", v);
    }
    get src() {
      return this.getAttribute("src") || "";
    }
    set src(v) {
      this.setAttribute("src", v);
    }
    get href() {
      return this.getAttribute("href") || "";
    }
    set href(v) {
      this.setAttribute("href", v);
    }
    get innerHTML() {
      const tag = h.tag(this.__id);
      return this.childNodes.map((c) => serialize(c, tag)).join("");
    }
    set innerHTML(v) {
      h.setInner(this.__id, String(v));
    }
    get outerHTML() {
      return serialize(this, "");
    }
    set outerHTML(v) {
      const p = this.parentNode;
      if (!p) return;
      const box = document.createElement(p.nodeType === 1 ? p.localName : "div");
      box.innerHTML = String(v);
      this.replaceWith(...box.childNodes);
    }
    get innerText() {
      return this.textContent;
    }
    set innerText(v) {
      this.textContent = v;
    }
    insertAdjacentHTML(position, html) {
      const box = document.createElement("div");
      box.innerHTML = String(html);
      this.insertAdjacent(position, box.childNodes);
    }
    insertAdjacentElement(position, el) {
      this.insertAdjacent(position, [el]);
      return el;
    }
    insertAdjacentText(position, text) {
      this.insertAdjacent(position, [document.createTextNode(text)]);
    }
    insertAdjacent(position, nodes) {
      switch (String(position).toLowerCase()) {
        case "beforebegin":
          this.before(...nodes);
          break;
        case "afterbegin":
          this.prepend(...nodes);
          break;
        case "beforeend":
          this.append(...nodes);
          break;
        case "afterend":
          this.after(...nodes);
          break;
      }
    }
    querySelectorAll(selectors) {
      const ids = h.query(this.__id, String(selectors));
      if (ids === null || ids === undefined) throw new DOMException("bad selector", "SyntaxError");
      const out = ids.map(wrap);
      out.item = (i) => out[i] || null;
      return out;
    }
    querySelector(selectors) {
      return this.querySelectorAll(selectors)[0] || null;
    }
    getElementsByTagName(name) {
      return name === "*" ? this.querySelectorAll("*") : this.querySelectorAll(String(name).replace(/[^\w-]/g, ""));
    }
    getElementsByClassName(names) {
      const sel = String(names).split(/\s+/).filter(Boolean).map((c) => "." + CSS.escape(c)).join("");
      return sel ? this.querySelectorAll(sel) : [];
    }
    matches(selectors) {
      const r = h.matches(this.__id, String(selectors));
      if (r === null || r === undefined) throw new DOMException("bad selector", "SyntaxError");
      return r;
    }
    closest(selectors) {
      for (let n = this; n && n.nodeType === 1; n = n.parentNode) if (n.matches(selectors)) return n;
      return null;
    }
    // Layout is not known while scripts run.
    get offsetTop() {
      return 0;
    }
    get offsetLeft() {
      return 0;
    }
    get offsetWidth() {
      return 0;
    }
    get offsetHeight() {
      return 0;
    }
    get offsetParent() {
      return null;
    }
    get clientTop() {
      return 0;
    }
    get clientLeft() {
      return 0;
    }
    get clientWidth() {
      return 0;
    }
    get clientHeight() {
      return 0;
    }
    get scrollWidth() {
      return 0;
    }
    get scrollHeight() {
      return 0;
    }
    get scrollTop() {
      return 0;
    }
    set scrollTop(v) {}
    get scrollLeft() {
      return 0;
    }
    set scrollLeft(v) {}
    getBoundingClientRect() {
      return ZERO_RECT();
    }
    getClientRects() {
      return [];
    }
    scrollIntoView() {}
    scrollTo() {}
    focus() {}
    blur() {}
    click() {
      fire(this, "click");
    }
    animate() {
      return { finished: Promise.resolve(), cancel() {}, finish() {}, play() {}, pause() {} };
    }
    attachShadow() {
      throw new DOMException("shadow trees are not supported", "NotSupportedError");
    }
  }

  class DocumentFragment extends Node {
    get nodeName() {
      return "#document-fragment";
    }
    querySelectorAll(s) {
      return Element.prototype.querySelectorAll.call(this, s);
    }
    querySelector(s) {
      return this.querySelectorAll(s)[0] || null;
    }
    getElementById(id) {
      return this.querySelector("#" + CSS.escape(id));
    }
  }

  class Document extends Node {
    get nodeName() {
      return "#document";
    }
    get documentElement() {
      for (let c = h.first(0); c >= 0; c = h.next(c)) if (h.kind(c) === 1) return wrap(c);
      return null;
    }
    get head() {
      return this.querySelector("head");
    }
    get body() {
      const root = this.documentElement;
      return root ? root.children.find((c) => c.localName === "body" || c.localName === "frameset") || null : null;
    }
    get title() {
      const t = this.querySelector("title");
      return t ? t.textContent.trim() : "";
    }
    set title(v) {
      let t = this.querySelector("title");
      if (!t && this.head) this.head.appendChild((t = this.createElement("title")));
      if (t) t.textContent = v;
    }
    get readyState() {
      return state.ready;
    }
    get defaultView() {
      return g;
    }
    get compatMode() {
      return "CSS1Compat";
    }
    get styleSheets() {
      return [];
    }
    get fonts() {
      return fonts;
    }
    get scrollingElement() {
      return this.documentElement;
    }
    get activeElement() {
      return this.body;
    }
    createElement(name) {
      return wrap(h.create(String(name)));
    }
    createElementNS(ns, name) {
      return wrap(h.create(String(name).replace(/^.*:/, "")));
    }
    createTextNode(text) {
      return wrap(h.createText(String(text)));
    }
    createComment(text) {
      const c = wrap(h.createComment());
      h.setText(c.__id, String(text));
      return c;
    }
    createDocumentFragment() {
      const id = h.create("template");
      const f = new DocumentFragment(id);
      cache.set(id, f);
      return f;
    }
    createEvent() {
      return new Event("");
    }
    createRange() {
      return { setStart() {}, setEnd() {}, selectNode() {}, selectNodeContents() {}, getBoundingClientRect: ZERO_RECT, getClientRects: () => [] };
    }
    getElementById(id) {
      return this.querySelector("#" + CSS.escape(String(id)));
    }
    querySelectorAll(s) {
      return Element.prototype.querySelectorAll.call(this, s);
    }
    querySelector(s) {
      return this.querySelectorAll(s)[0] || null;
    }
    getElementsByTagName(name) {
      return Element.prototype.getElementsByTagName.call(this, name);
    }
    getElementsByClassName(names) {
      return Element.prototype.getElementsByClassName.call(this, names);
    }
    getElementsByName(name) {
      return this.querySelectorAll('[name="' + String(name).replace(/"/g, '\\"') + '"]');
    }
    elementFromPoint() {
      return null;
    }
    write(html) {
      if (this.body) this.body.insertAdjacentHTML("beforeend", String(html));
    }
    writeln(html) {
      this.write(String(html) + "\n");
    }
    open() {}
    close() {}
    hasFocus() {
      return false;
    }
    execCommand() {
      return false;
    }
  }

  const state = { ready: "loading" };
  const document = new Document(0);
  cache.set(0, document);
  const fonts = {
    ready: Promise.resolve(),
    status: "loaded",
    load: () => Promise.resolve([]),
    check: () => true,
    add() {},
    forEach() {},
    addEventListener() {},
  };

  function addTimer(fn, delay, args, raf) {
    if (typeof fn !== "function") {
      const code = String(fn);
      fn = () => (0, eval)(code);
    }
    const id = ++timerId;
    timers.push({ id, at: now + Math.max(0, +delay || 0), fn, args: args || [], raf });
    return id;
  }
  function clearTimer(id) {
    const i = timers.findIndex((t) => t.id === id);
    if (i >= 0) timers.splice(i, 1);
  }

  const CSS = {
    escape: (s) => String(s).replace(/([^\w-])/g, "\\$1").replace(/^(\d)/, "\\3$1 "),
    supports: () => true,
  };

  const style = (el) => {
    // No computed values while scripts run: the inline style stands in for them.
    return el instanceof Element ? styleOf(el) : styleOf(document.createElement("div"));
  };

  Object.assign(g, {
    window: g,
    self: g,
    globalThis: g,
    document,
    Node,
    Element,
    HTMLElement: Element,
    SVGElement: Element,
    Text,
    Comment,
    CharacterData,
    Document,
    HTMLDocument: Document,
    DocumentFragment,
    DOMTokenList,
    DOMException,
    EventTarget,
    Event,
    CustomEvent: class CustomEvent extends Event {
      constructor(type, init) {
        super(type, init);
        this.detail = init && init.detail;
      }
    },
    CSS,
    getComputedStyle: style,
    setTimeout: (fn, delay, ...args) => addTimer(fn, delay, args, false),
    clearTimeout: clearTimer,
    setInterval: (fn, delay, ...args) => addTimer(fn, delay, args, false),
    clearInterval: clearTimer,
    requestAnimationFrame: (fn) => addTimer(() => fn(now), 16, [], true),
    cancelAnimationFrame: clearTimer,
    requestIdleCallback: (fn) => addTimer(() => fn({ didTimeout: false, timeRemaining: () => 50 }), 1, [], false),
    cancelIdleCallback: clearTimer,
    queueMicrotask: (fn) => Promise.resolve().then(fn),
    matchMedia: (q) => ({ matches: /print/.test(String(q)), media: String(q), addListener() {}, removeListener() {}, addEventListener() {}, removeEventListener() {} }),
    scrollTo() {},
    scrollBy() {},
    scroll() {},
    print() {},
    alert() {},
    confirm: () => false,
    prompt: () => null,
    innerWidth: 800,
    innerHeight: 600,
    devicePixelRatio: 1,
    scrollX: 0,
    scrollY: 0,
    pageXOffset: 0,
    pageYOffset: 0,
    location: { href: "about:blank", protocol: "about:", host: "", hostname: "", pathname: "blank", search: "", hash: "", origin: "null", reload() {}, assign() {}, replace() {} },
    navigator: { userAgent: "a11y-pdf", language: "en", languages: ["en"], platform: "", onLine: false },
    performance: { now: () => now, mark() {}, measure() {} },
    console: {
      log() {},
      info() {},
      debug() {},
      warn() {},
      error: (...a) => h.error(a.map(String).join(" ")),
      assert: (c, ...a) => {
        if (!c) h.error("Assertion failed: " + a.map(String).join(" "));
      },
    },
    addEventListener: EventTarget.prototype.addEventListener,
    removeEventListener: EventTarget.prototype.removeEventListener,
    dispatchEvent: EventTarget.prototype.dispatchEvent,
  });

  // Called by the host after the scripts: the document is loaded. Then it runs the
  // timers and animation frames one by one (`__nextTimer`), on a virtual clock.
  Object.defineProperty(g, "__finish", {
    value() {
      state.ready = "interactive";
      fire(document, "readystatechange");
      fire(document, "DOMContentLoaded");
      state.ready = "complete";
      fire(document, "readystatechange");
      const body = document.body;
      if (body && body.hasAttribute("onload") && typeof g.onload !== "function") {
        try {
          new Function("event", body.getAttribute("onload")).call(g, new Event("load"));
        } catch (e) {
          h.error(String(e));
        }
      }
      fire(g, "load");
    },
  });
  // Elements with an `id` are named properties of the window (HTML, section 7.2.2.3),
  // unless a global of that name exists. Called by the host before each script.
  const named = new Set();
  Object.defineProperty(g, "__defineNamed", {
    value() {
      for (const name of h.ids()) {
        if (named.has(name)) continue;
        if (Object.prototype.hasOwnProperty.call(g, name)) continue;
        named.add(name);
        Object.defineProperty(g, name, {
          configurable: true,
          enumerable: false,
          get: () => document.getElementById(name),
          set(v) {
            Object.defineProperty(g, name, { value: v, writable: true, configurable: true, enumerable: true });
          },
        });
      }
    },
  });
  Object.defineProperty(g, "__nextTimer", {
    value() {
      if (!timers.length) return false;
      let k = 0;
      for (let i = 1; i < timers.length; i++) if (timers[i].at < timers[k].at) k = i;
      const t = timers.splice(k, 1)[0];
      now = Math.max(now, t.at);
      try {
        t.fn(...t.args);
      } catch (e) {
        h.error(String(e && e.stack ? e + "\n" + e.stack : e));
      }
      return true;
    },
  });
})(__host);
