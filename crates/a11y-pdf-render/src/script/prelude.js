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
    if (k === 1 && h.ns(id) === HTML_NS) {
      // (HTMLElement's constructor is for custom elements: wrappers are made without it.)
      w = Object.create(HTMLElement.prototype);
      Object.defineProperty(w, "__id", { value: id });
    } else {
      w =
        k === 1
          ? new Element(id)
          : k === 3
            ? new Text(id)
            : k === 8
              ? new Comment(id)
              : k === 9
                ? h.shadowHost(id) >= 0
                  ? new ShadowRoot(id)
                  : new DocumentFragment(id)
                : new Node(id);
    }
    cache.set(id, w);
    return w;
  }
  const idOf = (n) => {
    if (!(n instanceof Node)) throw new TypeError("not a node");
    return n.__id;
  };
  const toNode = (n) => (n instanceof Node ? n : document.createTextNode(String(n)));
  // A node made by the host, or the error when the scripts may not add more.
  const made = (id) => {
    if (id === -2) throw new DOMException("the document is too large: the scripts' limit was reached", "QuotaExceededError");
    return wrap(id);
  };
  const stored = (ok) => {
    if (ok === false || ok === -2) throw new DOMException("the document is too large: the scripts' limit was reached", "QuotaExceededError");
  };
  const HTML_NS = "http://www.w3.org/1999/xhtml";
  const SVG_NS = "http://www.w3.org/2000/svg";
  const MATHML_NS = "http://www.w3.org/1998/Math/MathML";
  const XLINK_NS = "http://www.w3.org/1999/xlink";
  const XML_NS = "http://www.w3.org/XML/1998/namespace";
  const XMLNS_NS = "http://www.w3.org/2000/xmlns/";
  // Attribute names of HTML elements are lowercased; those of SVG and MathML are not.
  const attrName = (el, name) => (h.ns(el.__id) === HTML_NS ? String(name).toLowerCase() : String(name));
  const indexOf = (node) => {
    let i = 0;
    for (let n = node.previousSibling; n; n = n.previousSibling) i++;
    return i;
  };
  const nodeLength = (node) => (node instanceof CharacterData ? node.data.length : node.childNodes.length);

  class DOMException extends Error {
    constructor(message, name) {
      super(message);
      this.name = name || "Error";
    }
  }

  const captureOf = (options) => (typeof options === "boolean" ? options : !!(options && options.capture));
  class EventTarget {
    addEventListener(type, fn, options) {
      if (typeof fn !== "function" && !(fn && typeof fn.handleEvent === "function")) return;
      type = String(type);
      const capture = captureOf(options);
      if (listeners.some((l) => l.target === this && l.type === type && l.fn === fn && l.capture === capture)) return;
      listeners.push({ target: this, type, fn, capture, once: !!(options && options.once) });
    }
    removeEventListener(type, fn, options) {
      const capture = captureOf(options);
      const i = listeners.findIndex((l) => l.target === this && l.type === String(type) && l.fn === fn && l.capture === capture);
      if (i >= 0) listeners.splice(i, 1);
    }
    dispatchEvent(event) {
      fire(this, event.type, event);
      return !event.defaultPrevented;
    }
  }

  class Event {
    constructor(type, init) {
      this.type = String(type);
      this.bubbles = !!(init && init.bubbles);
      this.cancelable = !!(init && init.cancelable);
      this.composed = !!(init && init.composed);
      this.defaultPrevented = false;
      this.isTrusted = false;
      this.timeStamp = now;
      this.eventPhase = 0;
      this.target = this.currentTarget = null;
      this._path = [];
    }
    preventDefault() {
      if (this.cancelable) this.defaultPrevented = true;
    }
    stopPropagation() {
      this._stop = true;
    }
    stopImmediatePropagation() {
      this._stop = this._stopNow = true;
    }
    composedPath() {
      return this._path.slice();
    }
    get returnValue() {
      return !this.defaultPrevented;
    }
  }
  Object.assign(Event, { NONE: 0, CAPTURING_PHASE: 1, AT_TARGET: 2, BUBBLING_PHASE: 3 });

  // Dispatches `event` (by default a new one of `type`) to `target`: capture from the
  // window down, at the target, then bubbling up when the event bubbles.
  function fire(target, type, event) {
    event = event || new Event(type, { bubbles: type === "DOMContentLoaded" || type === "click" });
    event.target = target;
    const path = [];
    // (A composed event goes on from a shadow root to its host.)
    const up = (n) => n.parentNode || (event.composed && n instanceof ShadowRoot ? n.host : null);
    for (let n = target; n; n = n instanceof Node ? up(n) : null) path.push(n);
    // An event at the document reaches the window, except `load` (HTML, 8.1.8.1).
    if (path[path.length - 1] === document && event.type !== "load") path.push(g);
    event._path = path;
    event._stop = event._stopNow = false;
    const invoke = (node, phase) => {
      event.currentTarget = node;
      event.eventPhase = phase;
      for (const l of listeners.slice()) {
        if (event._stopNow) break;
        if (l.target !== node || l.type !== event.type) continue;
        if ((phase === 1 && !l.capture) || (phase === 3 && l.capture)) continue;
        if (l.once) {
          const i = listeners.indexOf(l);
          if (i >= 0) listeners.splice(i, 1);
        }
        try {
          if (typeof l.fn === "function") l.fn.call(node, event);
          else l.fn.handleEvent(event);
        } catch (e) {
          h.error(String(e && e.stack ? e + "\n" + e.stack : e));
        }
      }
      const handler = phase !== 1 && !event._stopNow ? node["on" + event.type] : null;
      if (typeof handler === "function") {
        try {
          if (handler.call(node, event) === false) event.preventDefault();
        } catch (e) {
          h.error(String(e && e.stack ? e + "\n" + e.stack : e));
        }
      }
    };
    for (let i = path.length - 1; i > 0 && !event._stop; i--) invoke(path[i], 1);
    if (!event._stop) invoke(target, 2);
    if (event.bubbles) for (let i = 1; i < path.length && !event._stop; i++) invoke(path[i], 3);
    event.eventPhase = 0;
    event.currentTarget = null;
    return !event.defaultPrevented;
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
      // (Shadow-including: a shadow tree is connected when its host is.)
      for (let n = this; n; n = n.parentNode || (n instanceof ShadowRoot ? n.host : null)) if (n === document) return true;
      return false;
    }
    get assignedSlot() {
      const s = wrap(h.assignedSlot(this.__id));
      return s && h.shadowOpen(h.root(s.__id)) ? s : null;
    }
    get textContent() {
      return h.textContent(this.__id);
    }
    set textContent(v) {
      stored(h.setTextContent(this.__id, v === null || v === undefined ? "" : String(v)));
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
      if (!h.append(this.__id, idOf(child)))
        throw new DOMException("the node cannot go there (inside itself, too deep, or not a child this node can hold)", "HierarchyRequestError");
      connected(child);
      return child;
    }
    insertBefore(child, ref) {
      if (child instanceof DocumentFragment) {
        for (const c of child.childNodes) this.insertBefore(c, ref);
        return child;
      }
      if (ref && ref.parentNode !== this) throw new DOMException("the reference node is not a child of this node", "NotFoundError");
      if (!h.insertBefore(this.__id, idOf(child), ref ? idOf(ref) : -1))
        throw new DOMException("the node cannot go there (inside itself, too deep, or not a child this node can hold)", "HierarchyRequestError");
      connected(child);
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
      return made(h.clone(this.__id, !!deep));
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
    getRootNode(options) {
      let n = this;
      for (;;) {
        while (n.parentNode) n = n.parentNode;
        if (!(options && options.composed && n instanceof ShadowRoot)) return n;
        n = n.host;
      }
    }
    get baseURI() {
      return g.location.href;
    }
    isSameNode(other) {
      return this === other;
    }
    isEqualNode(other) {
      if (!other || other.nodeType !== this.nodeType || other.nodeName !== this.nodeName) return false;
      if (this instanceof CharacterData) return this.data === other.data;
      if (this instanceof Element) {
        if (this.namespaceURI !== other.namespaceURI) return false;
        const a = h.attrList(this.__id), b = h.attrList(other.__id);
        if (a.length !== b.length) return false;
        for (const [ns, , local, value] of a) if (h.attrNS(other.__id, ns, local) !== value) return false;
      }
      const x = this.childNodes, y = other.childNodes;
      return x.length === y.length && x.every((c, i) => c.isEqualNode(y[i]));
    }
    compareDocumentPosition(other) {
      if (this === other) return 0;
      const chain = (n) => {
        const out = [];
        for (; n; n = n.parentNode) out.unshift(n);
        return out;
      };
      const a = chain(this), b = chain(other);
      if (a[0] !== b[0]) return 1 | 32 | (this.__id < other.__id ? 4 : 2);
      let i = 0;
      while (i < a.length && i < b.length && a[i] === b[i]) i++;
      if (i === a.length) return 16 | 4; // other is inside this
      if (i === b.length) return 8 | 2; // other contains this
      for (let n = a[i].nextSibling; n; n = n.nextSibling) if (n === b[i]) return 4;
      return 2;
    }
    normalize() {
      for (let c = this.firstChild; c; ) {
        const next = c.nextSibling;
        if (c.nodeType === 3) {
          let n = next;
          while (n && n.nodeType === 3) {
            const after = n.nextSibling;
            c.data += n.data;
            n.remove();
            n = after;
          }
          if (!c.data) c.remove();
          c = n;
        } else {
          c.normalize();
          c = next;
        }
      }
    }
    lookupNamespaceURI(prefix) {
      if (!prefix) return this instanceof Element ? this.namespaceURI : HTML_NS;
      return { svg: SVG_NS, xlink: XLINK_NS, xml: XML_NS, xmlns: XMLNS_NS, math: MATHML_NS }[prefix] || null;
    }
    isDefaultNamespace(ns) {
      return ns === this.lookupNamespaceURI(null);
    }
  }
  Object.assign(Node, {
    ELEMENT_NODE: 1,
    ATTRIBUTE_NODE: 2,
    TEXT_NODE: 3,
    CDATA_SECTION_NODE: 4,
    PROCESSING_INSTRUCTION_NODE: 7,
    COMMENT_NODE: 8,
    DOCUMENT_NODE: 9,
    DOCUMENT_TYPE_NODE: 10,
    DOCUMENT_FRAGMENT_NODE: 11,
    DOCUMENT_POSITION_DISCONNECTED: 1,
    DOCUMENT_POSITION_PRECEDING: 2,
    DOCUMENT_POSITION_FOLLOWING: 4,
    DOCUMENT_POSITION_CONTAINS: 8,
    DOCUMENT_POSITION_CONTAINED_BY: 16,
    DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC: 32,
  });
  for (const [k, v] of Object.entries(Node)) Object.defineProperty(Node.prototype, k, { value: v });

  class CharacterData extends Node {
    get data() {
      return h.text(this.__id);
    }
    set data(v) {
      stored(h.setText(this.__id, String(v)));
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
    get textContent() {
      return this.data;
    }
    set textContent(v) {
      this.data = v === null || v === undefined ? "" : String(v);
    }
    appendData(s) {
      this.data += String(s);
    }
    substringData(offset, count) {
      return this.data.substr(offset, count);
    }
    insertData(offset, s) {
      this.replaceData(offset, 0, s);
    }
    deleteData(offset, count) {
      this.replaceData(offset, count, "");
    }
    replaceData(offset, count, s) {
      const d = this.data;
      this.data = d.slice(0, offset) + String(s) + d.slice(offset + count);
    }
  }
  class Text extends CharacterData {
    get nodeName() {
      return "#text";
    }
    get wholeText() {
      let first = this;
      while (first.previousSibling && first.previousSibling.nodeType === 3) first = first.previousSibling;
      let out = "";
      for (let n = first; n && n.nodeType === 3; n = n.nextSibling) out += n.data;
      return out;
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
    name.startsWith("--") || name.includes("-")
      ? name
      : name === "cssFloat"
        ? "float"
        : name.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase()).replace(/^(webkit|moz|ms|o)-/, "-$1-");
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
  const declsText = (decls) => decls.map(([n, v, p]) => n + ": " + v + (p ? " !important" : "")).join("; ");
  function styleOf(el) {
    return declarations(
      () => el.getAttribute("style") || "",
      (text) => el.setAttribute("style", text),
    );
  }
  // A CSSStyleDeclaration over declarations kept as text (`getText` / `setText`).
  function declarations(getText, setText, parentRule) {
    const read = () => parseDecls(getText());
    const write = (decls) => setText(declsText(decls));
    const api = {
      parentRule: parentRule || null,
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
        return getText();
      },
      set cssText(v) {
        setText(String(v));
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
        const html = h.ns(node.__id) === HTML_NS;
        const tag = h.qname(node.__id);
        let out = "<" + tag;
        for (const [ns, prefix, local, value] of h.attrList(node.__id)) {
          let name = local;
          if (ns === XLINK_NS) name = "xlink:" + local;
          else if (ns === XML_NS) name = "xml:" + local;
          else if (ns === XMLNS_NS) name = local === "xmlns" ? "xmlns" : "xmlns:" + local;
          else if (prefix) name = prefix + ":" + local;
          out += " " + name + '="' + escapeAttr(value) + '"';
        }
        out += ">";
        if (html && VOID.has(tag)) return out;
        const content = html && tag === "template" ? node.content : node;
        for (const c of content.childNodes) out += serialize(c, html ? tag : "");
        return out + "</" + tag + ">";
      }
      case 9:
      case 11:
        return node.childNodes.map((c) => serialize(c, "")).join("");
      default:
        return "";
    }
  }

  const ZERO_RECT = () => ({ x: 0, y: 0, top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0 });

  class Element extends Node {
    get tagName() {
      const q = h.qname(this.__id);
      return h.ns(this.__id) === HTML_NS ? q.toUpperCase() : q;
    }
    get nodeName() {
      return this.tagName;
    }
    get localName() {
      return h.tag(this.__id);
    }
    get prefix() {
      const q = h.qname(this.__id);
      const i = q.indexOf(":");
      return i < 0 ? null : q.slice(0, i);
    }
    get namespaceURI() {
      return h.ns(this.__id) || null;
    }
    getAttribute(name) {
      const v = h.attr(this.__id, attrName(this, name));
      return v === undefined || v === null ? null : v;
    }
    setAttribute(name, value) {
      name = attrName(this, name);
      if (!name || /[\s"'>\/=]/.test(name)) throw new DOMException("invalid attribute name", "InvalidCharacterError");
      const old = upgraded.has(this.__id) ? this.getAttribute(name) : null;
      stored(h.setAttr(this.__id, name, String(value)));
      attributeChanged(this, name, old, String(value));
    }
    removeAttribute(name) {
      name = attrName(this, name);
      const old = upgraded.has(this.__id) ? this.getAttribute(name) : null;
      h.removeAttr(this.__id, name);
      if (old !== null) attributeChanged(this, name, old, null);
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
      const el = this;
      const list = h.attrList(this.__id).map(([ns, prefix, localName]) => ({
        namespaceURI: ns || null,
        prefix: prefix || null,
        localName,
        name: prefix ? prefix + ":" + localName : localName,
        ownerElement: el,
        specified: true,
        get value() {
          return h.attrNS(el.__id, ns, localName) ?? "";
        },
        set value(v) {
          stored(h.setAttrNS(el.__id, ns, this.name, String(v)));
        },
      }));
      list.item = (i) => list[i] || null;
      list.getNamedItem = (name) => list.find((a) => a.name === attrName(el, name)) || null;
      list.getNamedItemNS = (ns, local) => list.find((a) => a.namespaceURI === (ns || null) && a.localName === local) || null;
      return list;
    }
    hasAttributes() {
      return h.attrNames(this.__id).length > 0;
    }
    setAttributeNS(ns, name, value) {
      name = String(name);
      if (!name || /[\s"'>\/=]/.test(name)) throw new DOMException("invalid attribute name", "InvalidCharacterError");
      stored(h.setAttrNS(this.__id, ns ? String(ns) : "", name, String(value)));
    }
    getAttributeNS(ns, local) {
      const v = h.attrNS(this.__id, ns ? String(ns) : "", String(local));
      return v === undefined || v === null ? null : v;
    }
    hasAttributeNS(ns, local) {
      return this.getAttributeNS(ns, local) !== null;
    }
    removeAttributeNS(ns, local) {
      h.removeAttrNS(this.__id, ns ? String(ns) : "", String(local));
    }
    getAttributeNode(name) {
      return this.attributes.getNamedItem(name);
    }
    get content() {
      return this.localName === "template" && h.ns(this.__id) === HTML_NS ? wrap(h.content(this.__id)) : undefined;
    }
    get sheet() {
      return sheetOf(this);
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
      const html = h.ns(this.__id) === HTML_NS;
      const tag = html ? h.tag(this.__id) : "";
      const content = tag === "template" ? this.content : this;
      return content.childNodes.map((c) => serialize(c, tag)).join("");
    }
    set innerHTML(v) {
      const r = h.setInner(this.__id, String(v));
      stored(r);
      if (r === 0) throw new DOMException("the markup is nested too deeply: part of it was left out", "HierarchyRequestError");
      for (const c of this.childNodes) connected(c);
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
    get value() {
      switch (this.localName) {
        case "textarea":
          return this.textContent;
        case "select": {
          const o = this.selectedOptions[0];
          return o ? o.value : "";
        }
        case "option":
          return this.hasAttribute("value") ? this.getAttribute("value") : this.textContent.trim().replace(/\s+/g, " ");
        default:
          return this.getAttribute("value") ?? "";
      }
    }
    set value(v) {
      v = v === null || v === undefined ? "" : String(v);
      switch (this.localName) {
        case "textarea":
          this.textContent = v;
          break;
        case "select": {
          let done = false;
          for (const o of this.options) {
            const on = !done && o.value === v;
            o.toggleAttribute("selected", on);
            done = done || on;
          }
          break;
        }
        default:
          this.setAttribute("value", v);
      }
    }
    get options() {
      return this.querySelectorAll("option");
    }
    get selectedOptions() {
      const all = this.options;
      const on = all.filter((o) => o.hasAttribute("selected"));
      if (this.hasAttribute("multiple")) return on;
      return on.length ? [on[on.length - 1]] : all.slice(0, 1);
    }
    get selectedIndex() {
      return this.options.indexOf(this.selectedOptions[0]);
    }
    set selectedIndex(i) {
      this.options.forEach((o, k) => o.toggleAttribute("selected", k === +i));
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
    attachShadow(init) {
      const mode = init && init.mode;
      if (mode !== "open" && mode !== "closed") throw new TypeError("attachShadow: mode must be \"open\" or \"closed\"");
      const r = h.attachShadow(this.__id, mode === "open");
      if (r === -1) throw new DOMException("this element cannot have a shadow root, or already has one", "NotSupportedError");
      return made(r);
    }
    get shadowRoot() {
      const r = h.shadowRoot(this.__id);
      return r >= 0 && h.shadowOpen(r) ? wrap(r) : null;
    }
    assignedNodes(options) {
      const out = [];
      const add = (slot) => {
        const nodes = h.assignedNodes(slot.__id).map(wrap);
        // Without assigned nodes, `flatten` gives the fallback content.
        const list = nodes.length || !(options && options.flatten) ? nodes : slot.childNodes;
        for (const n of list) {
          if (options && options.flatten && n.nodeType === 1 && n.localName === "slot") add(n);
          else out.push(n);
        }
      };
      if (this.localName === "slot") add(this);
      return out;
    }
    assignedElements(options) {
      return this.assignedNodes(options).filter((n) => n.nodeType === 1);
    }
  }

  // Attributes reflected as properties (HTML, section 2.6.1).
  const STRING_PROPS = {
    name: "name",
    type: "type",
    alt: "alt",
    placeholder: "placeholder",
    rel: "rel",
    target: "target",
    htmlFor: "for",
    dir: "dir",
    role: "role",
    accessKey: "accesskey",
    download: "download",
    action: "action",
    method: "method",
    scope: "scope",
    headers: "headers",
    abbr: "abbr",
    srcset: "srcset",
    sizes: "sizes",
    media: "media",
    charset: "charset",
    label: "label",
  };
  for (const [prop, attr] of Object.entries(STRING_PROPS)) {
    Object.defineProperty(Element.prototype, prop, {
      get() {
        return this.getAttribute(attr) ?? "";
      },
      set(v) {
        this.setAttribute(attr, v);
      },
      configurable: true,
    });
  }
  const BOOLEAN_PROPS = {
    checked: "checked",
    selected: "selected",
    disabled: "disabled",
    required: "required",
    readOnly: "readonly",
    multiple: "multiple",
    open: "open",
    async: "async",
    defer: "defer",
    autofocus: "autofocus",
    noModule: "nomodule",
    reversed: "reversed",
    inert: "inert",
    defaultChecked: "checked",
    defaultSelected: "selected",
  };
  for (const [prop, attr] of Object.entries(BOOLEAN_PROPS)) {
    Object.defineProperty(Element.prototype, prop, {
      get() {
        return this.hasAttribute(attr);
      },
      set(v) {
        this.toggleAttribute(attr, !!v);
      },
      configurable: true,
    });
  }
  for (const [prop, attr, dflt] of [["colSpan", "colspan", 1], ["rowSpan", "rowspan", 1], ["span", "span", 1], ["start", "start", 1], ["tabIndex", "tabindex", -1], ["maxLength", "maxlength", -1]]) {
    Object.defineProperty(Element.prototype, prop, {
      get() {
        const n = parseInt(this.getAttribute(attr), 10);
        return Number.isNaN(n) ? dflt : n;
      },
      set(v) {
        this.setAttribute(attr, String(Math.trunc(+v || 0)));
      },
      configurable: true,
    });
  }
  // `aria-*` attributes as `ariaLabel`, `ariaHidden`... (ARIA reflection).
  for (const name of ["label", "labelledBy", "describedBy", "hidden", "level", "live", "role", "current", "expanded", "valueNow", "valueMin", "valueMax", "valueText", "roleDescription", "placeholder", "colCount", "rowCount", "sort"]) {
    const attr = "aria-" + name.toLowerCase();
    Object.defineProperty(Element.prototype, "aria" + name[0].toUpperCase() + name.slice(1), {
      get() {
        return this.getAttribute(attr);
      },
      set(v) {
        if (v === null) this.removeAttribute(attr);
        else this.setAttribute(attr, v);
      },
      configurable: true,
    });
  }

  class DocumentFragment extends Node {
    get nodeType() {
      return 11;
    }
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

  class ShadowRoot extends DocumentFragment {
    get host() {
      return wrap(h.shadowHost(this.__id));
    }
    get mode() {
      return h.shadowOpen(this.__id) ? "open" : "closed";
    }
    get delegatesFocus() {
      return false;
    }
    get slotAssignment() {
      return "named";
    }
    get clonable() {
      return false;
    }
    get serializable() {
      return false;
    }
    get activeElement() {
      return null;
    }
    getHTML() {
      return this.innerHTML;
    }
  }

  Object.defineProperty(ShadowRoot.prototype, "innerHTML", Object.getOwnPropertyDescriptor(Element.prototype, "innerHTML"));

  // Custom elements (HTML, section 4.13): definitions, upgrades and the callbacks
  // that matter before rendering (constructor, connected, attribute changes).
  const definitions = new Map();
  const definedClasses = new Map();
  const whenDefined = new Map();
  const upgraded = new Set();
  let upgrading = null;

  class HTMLElement extends Element {
    constructor() {
      // Upgrading an element: the constructor runs on its existing wrapper.
      if (upgrading) {
        const w = upgrading;
        upgrading = null;
        Object.setPrototypeOf(w, new.target.prototype);
        return w;
      }
      const name = definedClasses.get(new.target);
      if (!name) throw new TypeError("Illegal constructor");
      const w = made(h.create(name, HTML_NS));
      Object.setPrototypeOf(w, new.target.prototype);
      upgraded.add(w.__id);
      return w;
    }
  }

  function reportError(e) {
    h.error(String(e && e.stack ? e + "\n" + e.stack : e));
  }

  function upgrade(el) {
    if (upgraded.has(el.__id) || el.namespaceURI !== HTML_NS) return;
    const def = definitions.get(el.localName);
    if (!def) return;
    upgraded.add(el.__id);
    upgrading = el;
    try {
      const made = new def.cls();
      if (made !== el) throw new TypeError("a custom element constructor must not return another object");
    } catch (e) {
      reportError(e);
      return;
    } finally {
      upgrading = null;
    }
    if (typeof el.attributeChangedCallback === "function") {
      for (const name of def.observed) {
        const v = el.getAttribute(name);
        if (v !== null) callback(el, "attributeChangedCallback", name, null, v);
      }
    }
    if (el.isConnected) callback(el, "connectedCallback");
  }

  function callback(el, name, ...args) {
    if (typeof el[name] !== "function") return;
    try {
      el[name](...args);
    } catch (e) {
      reportError(e);
    }
  }

  // After `node` was inserted: upgrades the custom elements in it (shadow trees
  // included) and calls `connectedCallback` of those already upgraded.
  function connected(node) {
    if (!definitions.size || !node.isConnected) return;
    const visit = (n) => {
      if (n.nodeType === 1) {
        if (upgraded.has(n.__id)) callback(n, "connectedCallback");
        else upgrade(n);
        const r = h.shadowRoot(n.__id);
        if (r >= 0) for (const c of wrap(r).childNodes) visit(c);
      }
      for (const c of n.childNodes) visit(c);
    };
    visit(node);
  }

  function attributeChanged(el, name, old, value) {
    if (!upgraded.has(el.__id) || old === value) return;
    const def = definitions.get(el.localName);
    if (def && def.observed.includes(name)) callback(el, "attributeChangedCallback", name, old, value);
  }

  const customElements = {
    define(name, cls, options) {
      name = String(name);
      if (!/^[a-z][a-z0-9._\u00b7\u00c0-\uffff]*-[-a-z0-9._\u00b7\u00c0-\uffff]*$/.test(name))
        throw new DOMException(`"${name}" is not a valid custom element name`, "SyntaxError");
      if (definitions.has(name)) throw new DOMException(`"${name}" is already defined`, "NotSupportedError");
      if (typeof cls !== "function") throw new TypeError("customElements.define needs a class");
      if (options && options.extends) throw new DOMException("customized built-in elements are not supported", "NotSupportedError");
      const observed = Array.from(cls.observedAttributes || [], String);
      definitions.set(name, { cls, observed });
      definedClasses.set(cls, name);
      // Elements already in the document are upgraded in tree order.
      const all = [];
      const visit = (n) => {
        if (n.nodeType === 1 && n.localName === name) all.push(n);
        if (n.nodeType === 1) {
          const r = h.shadowRoot(n.__id);
          if (r >= 0) for (const c of wrap(r).childNodes) visit(c);
        }
        for (const c of n.childNodes) visit(c);
      };
      visit(document);
      for (const el of all) upgrade(el);
      const waiting = whenDefined.get(name);
      if (waiting) waiting.resolve(cls);
    },
    get(name) {
      const def = definitions.get(String(name));
      return def ? def.cls : undefined;
    },
    getName(cls) {
      return definedClasses.get(cls) || null;
    },
    whenDefined(name) {
      name = String(name);
      const def = definitions.get(name);
      if (def) return Promise.resolve(def.cls);
      let w = whenDefined.get(name);
      if (!w) {
        let resolve;
        const promise = new Promise((r) => (resolve = r));
        w = { promise, resolve };
        whenDefined.set(name, w);
      }
      return w.promise;
    },
    upgrade(root) {
      const visit = (n) => {
        if (n.nodeType === 1) upgrade(n);
        for (const c of n.childNodes) visit(c);
      };
      visit(root);
    },
  };

  class Document extends Node {
    get nodeName() {
      return "#document";
    }
    get nodeType() {
      return 9;
    }
    get documentElement() {
      for (let c = h.first(this.__id); c >= 0; c = h.next(c)) if (h.kind(c) === 1) return wrap(c);
      return null;
    }
    get doctype() {
      return null;
    }
    get characterSet() {
      return "UTF-8";
    }
    get contentType() {
      return "text/html";
    }
    get URL() {
      return g.location.href;
    }
    get documentURI() {
      return g.location.href;
    }
    get currentScript() {
      return state.currentScript || null;
    }
    get implementation() {
      return implementation;
    }
    get visibilityState() {
      return "visible";
    }
    get hidden() {
      return false;
    }
    getSelection() {
      return selection;
    }
    get head() {
      const root = this.documentElement;
      return root ? root.children.find((c) => c.localName === "head") || null : null;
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
      const out = this.querySelectorAll('style, link[rel~="stylesheet" i]')
        .map(sheetOf)
        .filter(Boolean);
      out.item = (i) => out[i] || null;
      return out;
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
      name = String(name);
      if (!name || /[\s"'>\/=<]/.test(name)) throw new DOMException("invalid element name", "InvalidCharacterError");
      const el = made(h.create(name, HTML_NS));
      // A defined custom element is constructed at once.
      if (definitions.size) upgrade(el);
      return el;
    }
    createElementNS(ns, name) {
      name = String(name);
      if (!name || /[\s"'>\/=<]/.test(name)) throw new DOMException("invalid element name", "InvalidCharacterError");
      return made(h.create(name, ns ? String(ns) : ""));
    }
    importNode(node, deep) {
      return node.cloneNode(!!deep);
    }
    adoptNode(node) {
      node.remove();
      return node;
    }
    createAttribute(name) {
      return { name: String(name).toLowerCase(), value: "" };
    }
    createTreeWalker(root, whatToShow, filter) {
      return new TreeWalker(root, whatToShow, filter);
    }
    createNodeIterator(root, whatToShow, filter) {
      return new NodeIterator(root, whatToShow, filter);
    }
    createCDATASection(text) {
      return this.createTextNode(text);
    }
    createProcessingInstruction() {
      return this.createComment("");
    }
    createTextNode(text) {
      return made(h.createText(String(text)));
    }
    createComment(text) {
      return made(h.createComment(String(text)));
    }
    createDocumentFragment() {
      return made(h.createFragment());
    }
    createEvent() {
      return new Event("");
    }
    createRange() {
      return new Range();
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

  // Traversal (DOM, section 6).
  const NodeFilter = {
    FILTER_ACCEPT: 1,
    FILTER_REJECT: 2,
    FILTER_SKIP: 3,
    SHOW_ALL: 0xffffffff,
    SHOW_ELEMENT: 0x1,
    SHOW_ATTRIBUTE: 0x2,
    SHOW_TEXT: 0x4,
    SHOW_CDATA_SECTION: 0x8,
    SHOW_PROCESSING_INSTRUCTION: 0x40,
    SHOW_COMMENT: 0x80,
    SHOW_DOCUMENT: 0x100,
    SHOW_DOCUMENT_TYPE: 0x200,
    SHOW_DOCUMENT_FRAGMENT: 0x400,
  };
  function acceptNode(walker, node) {
    if (!((walker.whatToShow >>> 0) & (1 << (node.nodeType - 1)))) return 3;
    const f = walker.filter;
    if (!f) return 1;
    return typeof f === "function" ? f(node) : f.acceptNode(node);
  }
  // The node after `node` in tree order, inside `root`.
  function following(node, root, skipChildren) {
    if (!skipChildren && node.firstChild) return node.firstChild;
    for (let n = node; n && n !== root; n = n.parentNode) if (n.nextSibling) return n.nextSibling;
    return null;
  }
  function preceding(node, root) {
    if (node === root) return null;
    let n = node.previousSibling;
    if (!n) return node.parentNode;
    while (n.lastChild) n = n.lastChild;
    return n;
  }
  class TreeWalker {
    constructor(root, whatToShow, filter) {
      this.root = root;
      this.whatToShow = whatToShow === undefined ? NodeFilter.SHOW_ALL : whatToShow;
      this.filter = filter || null;
      this.currentNode = root;
    }
    parentNode() {
      for (let n = this.currentNode; n && n !== this.root; ) {
        n = n.parentNode;
        if (n && acceptNode(this, n) === 1) return (this.currentNode = n);
      }
      return null;
    }
    _children(first) {
      let n = first ? this.currentNode.firstChild : this.currentNode.lastChild;
      while (n) {
        const r = acceptNode(this, n);
        if (r === 1) return (this.currentNode = n);
        const c = r === 3 && (first ? n.firstChild : n.lastChild);
        if (c) {
          n = c;
          continue;
        }
        while (n) {
          const sib = first ? n.nextSibling : n.previousSibling;
          if (sib) {
            n = sib;
            break;
          }
          const p = n.parentNode;
          if (!p || p === this.root || p === this.currentNode) return null;
          n = p;
        }
      }
      return null;
    }
    firstChild() {
      return this._children(true);
    }
    lastChild() {
      return this._children(false);
    }
    _siblings(next) {
      let node = this.currentNode;
      if (node === this.root) return null;
      for (;;) {
        let sib = next ? node.nextSibling : node.previousSibling;
        while (sib) {
          node = sib;
          const r = acceptNode(this, node);
          if (r === 1) return (this.currentNode = node);
          sib = next ? node.firstChild : node.lastChild;
          if (r === 2 || !sib) sib = next ? node.nextSibling : node.previousSibling;
        }
        node = node.parentNode;
        if (!node || node === this.root) return null;
        if (acceptNode(this, node) === 1) return null;
      }
    }
    nextSibling() {
      return this._siblings(true);
    }
    previousSibling() {
      return this._siblings(false);
    }
    nextNode() {
      let node = this.currentNode;
      let r = 1;
      for (;;) {
        while (r !== 2 && node.firstChild) {
          node = node.firstChild;
          r = acceptNode(this, node);
          if (r === 1) return (this.currentNode = node);
        }
        const n = following(node, this.root, true);
        if (!n) return null;
        node = n;
        r = acceptNode(this, node);
        if (r === 1) return (this.currentNode = node);
      }
    }
    previousNode() {
      let node = this.currentNode;
      while (node !== this.root) {
        let sib = node.previousSibling;
        while (sib) {
          node = sib;
          let r = acceptNode(this, node);
          while (r !== 2 && node.lastChild) {
            node = node.lastChild;
            r = acceptNode(this, node);
          }
          if (r === 1) return (this.currentNode = node);
          sib = node.previousSibling;
        }
        if (node === this.root || !node.parentNode) return null;
        node = node.parentNode;
        if (acceptNode(this, node) === 1) return (this.currentNode = node);
      }
      return null;
    }
  }
  class NodeIterator {
    constructor(root, whatToShow, filter) {
      this.root = root;
      this.whatToShow = whatToShow === undefined ? NodeFilter.SHOW_ALL : whatToShow;
      this.filter = filter || null;
      this.referenceNode = root;
      this.pointerBeforeReferenceNode = true;
    }
    nextNode() {
      let node = this.referenceNode, before = this.pointerBeforeReferenceNode;
      for (;;) {
        if (before) before = false;
        else if (!(node = following(node, this.root))) return null;
        if (acceptNode(this, node) === 1) break;
      }
      this.referenceNode = node;
      this.pointerBeforeReferenceNode = false;
      return node;
    }
    previousNode() {
      let node = this.referenceNode, before = this.pointerBeforeReferenceNode;
      for (;;) {
        if (!before) before = true;
        else if (!(node = preceding(node, this.root))) return null;
        if (acceptNode(this, node) === 1) break;
      }
      this.referenceNode = node;
      this.pointerBeforeReferenceNode = true;
      return node;
    }
    detach() {}
  }

  // Ranges (DOM, section 5), without live updates when the tree changes.
  // The position of boundary point (a, x) relative to (b, y): -1, 0 or 1.
  function comparePoints(a, x, b, y) {
    if (a === b) return Math.sign(x - y);
    const p = a.compareDocumentPosition(b);
    if (p & 2) return -comparePoints(b, y, a, x);
    if (p & 16) {
      let c = b;
      while (c.parentNode !== a) c = c.parentNode;
      if (indexOf(c) < x) return 1;
    }
    return -1;
  }
  class Range {
    constructor() {
      this.startContainer = this.endContainer = document;
      this.startOffset = this.endOffset = 0;
    }
    get collapsed() {
      return this.startContainer === this.endContainer && this.startOffset === this.endOffset;
    }
    get commonAncestorContainer() {
      let a = this.startContainer;
      while (!a.contains(this.endContainer)) a = a.parentNode;
      return a;
    }
    setStart(node, offset) {
      this.startContainer = node;
      this.startOffset = offset;
      if (node.getRootNode() !== this.endContainer.getRootNode() || comparePoints(node, offset, this.endContainer, this.endOffset) > 0) this.setEnd(node, offset);
    }
    setEnd(node, offset) {
      this.endContainer = node;
      this.endOffset = offset;
      if (node.getRootNode() !== this.startContainer.getRootNode() || comparePoints(node, offset, this.startContainer, this.startOffset) < 0) {
        this.startContainer = node;
        this.startOffset = offset;
      }
    }
    setStartBefore(n) {
      this.setStart(n.parentNode, indexOf(n));
    }
    setStartAfter(n) {
      this.setStart(n.parentNode, indexOf(n) + 1);
    }
    setEndBefore(n) {
      this.setEnd(n.parentNode, indexOf(n));
    }
    setEndAfter(n) {
      this.setEnd(n.parentNode, indexOf(n) + 1);
    }
    collapse(toStart) {
      if (toStart) this.setEnd(this.startContainer, this.startOffset);
      else this.setStart(this.endContainer, this.endOffset);
    }
    selectNode(n) {
      const p = n.parentNode, i = indexOf(n);
      this.startContainer = this.endContainer = p;
      this.startOffset = i;
      this.endOffset = i + 1;
    }
    selectNodeContents(n) {
      this.startContainer = this.endContainer = n;
      this.startOffset = 0;
      this.endOffset = nodeLength(n);
    }
    cloneRange() {
      const r = new Range();
      Object.assign(r, { startContainer: this.startContainer, startOffset: this.startOffset, endContainer: this.endContainer, endOffset: this.endOffset });
      return r;
    }
    detach() {}
    compareBoundaryPoints(how, other) {
      const [a, x] = how === 0 || how === 3 ? [this.startContainer, this.startOffset] : [this.endContainer, this.endOffset];
      const [b, y] = how === 0 || how === 1 ? [other.startContainer, other.startOffset] : [other.endContainer, other.endOffset];
      return comparePoints(a, x, b, y);
    }
    comparePoint(node, offset) {
      if (comparePoints(node, offset, this.startContainer, this.startOffset) < 0) return -1;
      if (comparePoints(node, offset, this.endContainer, this.endOffset) > 0) return 1;
      return 0;
    }
    isPointInRange(node, offset) {
      return node.getRootNode() === this.startContainer.getRootNode() && this.comparePoint(node, offset) === 0;
    }
    intersectsNode(node) {
      const p = node.parentNode;
      if (!p) return true;
      const i = indexOf(node);
      return comparePoints(p, i, this.endContainer, this.endOffset) < 0 && comparePoints(p, i + 1, this.startContainer, this.startOffset) > 0;
    }
    _contained(node) {
      return comparePoints(node, 0, this.startContainer, this.startOffset) > 0 && comparePoints(node, nodeLength(node), this.endContainer, this.endOffset) < 0;
    }
    // Extract (`move`) or clone the contents (DOM, "extract" and "clone the contents").
    _contents(move) {
      const fragment = document.createDocumentFragment();
      if (this.collapsed) return fragment;
      const sc = this.startContainer, so = this.startOffset, ec = this.endContainer, eo = this.endOffset;
      if (sc === ec && sc instanceof CharacterData) {
        const c = sc.cloneNode(false);
        c.data = sc.data.slice(so, eo);
        fragment.appendChild(c);
        if (move) {
          sc.replaceData(so, eo - so, "");
          this.setEnd(sc, so);
        }
        return fragment;
      }
      const common = this.commonAncestorContainer;
      const children = common.childNodes;
      const firstPartial = sc.contains(ec) ? null : children.find((c) => c.contains(sc));
      const lastPartial = ec.contains(sc) ? null : children.find((c) => c.contains(ec));
      const contained = children.filter((c) => this._contained(c));
      let newNode, newOffset;
      if (sc.contains(ec)) {
        newNode = sc;
        newOffset = so;
      } else {
        let ref = sc;
        while (!ref.parentNode.contains(ec)) ref = ref.parentNode;
        newNode = ref.parentNode;
        newOffset = indexOf(ref) + 1;
      }
      const partial = (node, from, fromOffset, to, toOffset) => {
        const clone = node.cloneNode(false);
        fragment.appendChild(clone);
        const sub = new Range();
        sub.startContainer = from;
        sub.startOffset = fromOffset;
        sub.endContainer = to;
        sub.endOffset = toOffset;
        clone.appendChild(sub._contents(move));
      };
      if (firstPartial instanceof CharacterData) {
        const c = sc.cloneNode(false);
        c.data = sc.data.slice(so);
        fragment.appendChild(c);
        if (move) sc.data = sc.data.slice(0, so);
      } else if (firstPartial) partial(firstPartial, sc, so, firstPartial, nodeLength(firstPartial));
      for (const c of contained) fragment.appendChild(move ? c : c.cloneNode(true));
      if (lastPartial instanceof CharacterData) {
        const c = ec.cloneNode(false);
        c.data = ec.data.slice(0, eo);
        fragment.appendChild(c);
        if (move) ec.data = ec.data.slice(eo);
      } else if (lastPartial) partial(lastPartial, lastPartial, 0, ec, eo);
      if (move) {
        this.startContainer = this.endContainer = newNode;
        this.startOffset = this.endOffset = newOffset;
      }
      return fragment;
    }
    extractContents() {
      return this._contents(true);
    }
    cloneContents() {
      return this._contents(false);
    }
    deleteContents() {
      this._contents(true);
    }
    insertNode(node) {
      const sc = this.startContainer;
      let parent, ref;
      if (sc instanceof Text) {
        ref = sc.splitText(this.startOffset);
        parent = ref.parentNode;
      } else if (sc instanceof CharacterData) {
        throw new DOMException("cannot insert into a comment", "HierarchyRequestError");
      } else {
        parent = sc;
        ref = sc.childNodes[this.startOffset] || null;
      }
      if (ref === node) ref = node.nextSibling;
      if (node.parentNode) node.remove();
      let offset = ref ? indexOf(ref) : nodeLength(parent);
      offset += node instanceof DocumentFragment ? node.childNodes.length : 1;
      const collapsed = this.collapsed;
      parent.insertBefore(node, ref);
      if (collapsed) this.setEnd(parent, offset);
    }
    surroundContents(parent) {
      const fragment = this.extractContents();
      parent.replaceChildren();
      this.insertNode(parent);
      parent.appendChild(fragment);
      this.selectNode(parent);
    }
    createContextualFragment(html) {
      let ctx = this.startContainer;
      if (!(ctx instanceof Element)) ctx = ctx.parentElement || document.body;
      if (!ctx || (ctx.localName === "html" && ctx.namespaceURI === HTML_NS)) ctx = document.createElement("body");
      const box = document.createElementNS(ctx.namespaceURI, ctx.localName === "template" ? "div" : ctx.localName);
      box.innerHTML = String(html);
      const fragment = document.createDocumentFragment();
      fragment.append(...box.childNodes);
      return fragment;
    }
    toString() {
      const sc = this.startContainer, ec = this.endContainer;
      if (sc === ec && sc instanceof Text) return sc.data.slice(this.startOffset, this.endOffset);
      let out = sc instanceof Text ? sc.data.slice(this.startOffset) : "";
      const root = this.commonAncestorContainer;
      for (let n = following(root, root); n; n = following(n, root)) if (n instanceof Text && this._contained(n)) out += n.data;
      if (ec instanceof Text) out += ec.data.slice(0, this.endOffset);
      return out;
    }
    getBoundingClientRect() {
      return ZERO_RECT();
    }
    getClientRects() {
      return [];
    }
  }
  Object.assign(Range, { START_TO_START: 0, START_TO_END: 1, END_TO_END: 2, END_TO_START: 3 });
  const selection = {
    rangeCount: 0,
    isCollapsed: true,
    type: "None",
    anchorNode: null,
    focusNode: null,
    addRange() {},
    removeAllRanges() {},
    removeRange() {},
    getRangeAt() {
      throw new DOMException("no range", "IndexSizeError");
    },
    collapse() {},
    selectAllChildren() {},
    empty() {},
    toString: () => "",
  };

  // Other documents: DOMParser, document.implementation.
  function documentOf(id) {
    const d = new Document(id);
    cache.set(id, d);
    return d;
  }
  class DOMParser {
    parseFromString(text, type) {
      type = String(type);
      if (type === "text/html") return documentOf(made(h.parseDocument(String(text))).__id);
      if (type === "image/svg+xml" || type === "application/xml" || type === "text/xml" || type === "application/xhtml+xml") {
        // No XML parser: SVG (and XHTML without namespaced tricks) parse as HTML.
        const parsed = made(h.parseDocument(String(text)));
        const body = parsed.querySelector("body");
        const root = body && body.firstElementChild;
        const doc = documentOf(made(h.createFragment()).__id);
        if (root) doc.appendChild(root);
        return doc;
      }
      throw new TypeError("unsupported type: " + type);
    }
  }
  class XMLSerializer {
    serializeToString(node) {
      let out = serialize(node, "");
      if (node instanceof Element && node.namespaceURI === SVG_NS && !node.hasAttribute("xmlns")) {
        out = out.replace(/^<([^\s>]+)/, '<$1 xmlns="' + SVG_NS + '"');
      }
      return out;
    }
  }
  const implementation = {
    createHTMLDocument(title) {
      const d = documentOf(made(h.parseDocument("<!DOCTYPE html>")).__id);
      if (title !== undefined) d.title = String(title);
      return d;
    },
    createDocument(ns, name) {
      const d = documentOf(made(h.createFragment()).__id);
      if (name) d.appendChild(document.createElementNS(ns, name));
      return d;
    },
    createDocumentType: () => null,
    hasFeature: () => true,
  };

  // Observers. There is no layout and no viewport: everything observed is visible,
  // and nothing is resized. Changes to the tree are not observed.
  class MutationObserver {
    constructor(callback) {
      this.callback = callback;
    }
    observe() {}
    disconnect() {}
    takeRecords() {
      return [];
    }
  }
  class ResizeObserver {
    observe() {}
    unobserve() {}
    disconnect() {}
  }
  class IntersectionObserver {
    constructor(callback, options) {
      this.callback = callback;
      this.root = (options && options.root) || null;
      this.rootMargin = (options && options.rootMargin) || "0px";
      this.thresholds = [].concat((options && options.threshold) || 0);
      this.pending = [];
      this.observed = new Set();
    }
    observe(target) {
      if (this.observed.has(target)) return;
      this.observed.add(target);
      if (!this.pending.length) addTimer(() => this._deliver(), 0, [], false);
      const rect = ZERO_RECT();
      this.pending.push({ target, isIntersecting: true, intersectionRatio: 1, time: now, boundingClientRect: rect, intersectionRect: rect, rootBounds: null });
    }
    _deliver() {
      const entries = this.pending.filter((e) => this.observed.has(e.target));
      this.pending = [];
      if (entries.length) this.callback(entries, this);
    }
    unobserve(target) {
      this.observed.delete(target);
    }
    disconnect() {
      this.observed.clear();
    }
    takeRecords() {
      const out = this.pending;
      this.pending = [];
      return out;
    }
  }

  // CSSOM (CSS Object Model, section 6). A sheet of a `<style>` element is parsed
  // from its text; changes made through it are written back to that text, which is
  // what the renderer reads. Sheets of `<link>` elements are read through the
  // document's loader and cannot be changed.
  //
  // Splits CSS into top-level items: [prelude, block] for rules with a `{}` block
  // (block is the text inside it) and [text, null] for statements up to `;`.
  function splitCss(text) {
    const out = [];
    let depth = 0, start = 0, open = -1, quote = null;
    const s = String(text);
    for (let i = 0; i < s.length; i++) {
      const c = s[i];
      if (quote) {
        if (c === "\\") i++;
        else if (c === quote) quote = null;
      } else if (c === "\\") i++;
      else if (c === '"' || c === "'") quote = c;
      else if (c === "/" && s[i + 1] === "*") {
        const end = s.indexOf("*/", i + 2);
        i = end < 0 ? s.length : end + 1;
      } else if (c === "(" || c === "[") depth++;
      else if ((c === ")" || c === "]") && depth > 0) depth--;
      else if (c === "{") {
        if (depth === 0 && open < 0) open = i;
        if (open >= 0) depth++;
      } else if (c === "}") {
        if (depth > 0) depth--;
        if (depth === 0 && open >= 0) {
          out.push([s.slice(start, open).trim(), s.slice(open + 1, i)]);
          start = i + 1;
          open = -1;
        }
      } else if (c === ";" && depth === 0 && open < 0) {
        out.push([s.slice(start, i).trim(), null]);
        start = i + 1;
      }
    }
    if (open >= 0) out.push([s.slice(start, open).trim(), s.slice(open + 1)]);
    else if (s.slice(start).trim()) out.push([s.slice(start).trim(), null]);
    return out.map(([p, b]) => [p.replace(/\/\*[\s\S]*?\*\//g, "").trim(), b]).filter(([p, b]) => p || b !== null);
  }
  const GROUPING = new Set(["media", "supports", "layer", "container", "document", "-moz-document", "scope", "starting-style"]);
  const DECLARATION_AT = new Set(["font-face", "counter-style", "property", "font-palette-values", "viewport", "view-transition"]);
  const MARGINS = /^(top|bottom|left|right)-(left-corner|left|center|right|right-corner|top|middle|bottom)$|^(top-left|top-right|bottom-left|bottom-right)-corner$/;
  class CSSRule {
    constructor(sheet, parent) {
      this.parentStyleSheet = sheet;
      this.parentRule = parent || null;
    }
    _changed() {
      if (this.parentStyleSheet) this.parentStyleSheet._commit();
    }
  }
  Object.assign(CSSRule, { STYLE_RULE: 1, CHARSET_RULE: 2, IMPORT_RULE: 3, MEDIA_RULE: 4, FONT_FACE_RULE: 5, PAGE_RULE: 6, KEYFRAMES_RULE: 7, KEYFRAME_RULE: 8, MARGIN_RULE: 9, NAMESPACE_RULE: 10, COUNTER_STYLE_RULE: 11, SUPPORTS_RULE: 12 });
  // A rule with declarations and, for nesting, child rules.
  class CSSDeclarationsRule extends CSSRule {
    constructor(sheet, parent, block) {
      super(sheet, parent);
      this._decls = "";
      this._rules = [];
      for (const [prelude, body] of splitCss(block || "")) {
        if (body === null) this._decls += (this._decls ? "; " : "") + prelude;
        else this._rules.push(this._child(prelude, body));
      }
      this.style = declarations(
        () => this._decls,
        (text) => {
          this._decls = text;
          this._changed();
        },
        this,
      );
    }
    _child(prelude, body) {
      return makeRule(this.parentStyleSheet, this, prelude, body);
    }
    get cssRules() {
      return ruleList(this._rules);
    }
    insertRule(text, index) {
      return insertInto(this, this._rules, text, index);
    }
    deleteRule(index) {
      deleteFrom(this, this._rules, index);
    }
    _body() {
      const decls = this._decls.trim();
      const rules = this._rules.map((r) => r.cssText).join(" ");
      return "{ " + (decls ? decls + "; " : "") + (rules ? rules + " " : "") + "}";
    }
  }
  class CSSStyleRule extends CSSDeclarationsRule {
    constructor(sheet, parent, prelude, block) {
      super(sheet, parent, block);
      this._selector = prelude;
      this.type = 1;
    }
    get selectorText() {
      return this._selector;
    }
    set selectorText(v) {
      this._selector = String(v);
      this._changed();
    }
    get cssText() {
      return this._selector + " " + this._body();
    }
  }
  class CSSPageRule extends CSSDeclarationsRule {
    constructor(sheet, parent, prelude, block) {
      super(sheet, parent, block);
      this._selector = prelude.replace(/^@page\b/i, "").trim();
      this.type = 6;
    }
    _child(prelude, body) {
      const name = prelude.replace(/^@/, "").trim().toLowerCase();
      return MARGINS.test(name) ? new CSSMarginRule(this.parentStyleSheet, this, name, body) : new CSSOtherRule(this.parentStyleSheet, this, prelude, body);
    }
    get selectorText() {
      return this._selector;
    }
    set selectorText(v) {
      this._selector = String(v);
      this._changed();
    }
    get cssText() {
      return "@page" + (this._selector ? " " + this._selector : "") + " " + this._body();
    }
  }
  class CSSMarginRule extends CSSDeclarationsRule {
    constructor(sheet, parent, name, block) {
      super(sheet, parent, block);
      this.name = name;
      this.type = 9;
    }
    get cssText() {
      return "@" + this.name + " " + this._body();
    }
  }
  class CSSAtDeclarationsRule extends CSSDeclarationsRule {
    constructor(sheet, parent, prelude, block) {
      super(sheet, parent, block);
      this._prelude = prelude;
      this.name = prelude.replace(/^@[\w-]+\s*/, "");
      this.type = /^@font-face/i.test(prelude) ? 5 : /^@counter-style/i.test(prelude) ? 11 : 0;
    }
    get cssText() {
      return this._prelude + " " + this._body();
    }
  }
  class CSSGroupingRule extends CSSRule {
    constructor(sheet, parent, prelude, block) {
      super(sheet, parent);
      const m = /^@([\w-]+)\s*([\s\S]*)$/.exec(prelude);
      this._name = m[1].toLowerCase();
      this._condition = m[2].trim();
      this._rules = splitCss(block).map(([p, b]) => makeRule(sheet, this, p, b));
      this.type = { media: 4, supports: 12 }[this._name] || 0;
      if (this._name === "media") {
        const rule = this;
        this.media = mediaList(() => rule._condition, (v) => ((rule._condition = v), rule._changed()));
      }
    }
    get conditionText() {
      return this._condition;
    }
    get name() {
      return this._name === "layer" ? this._condition : undefined;
    }
    get cssRules() {
      return ruleList(this._rules);
    }
    insertRule(text, index) {
      return insertInto(this, this._rules, text, index);
    }
    deleteRule(index) {
      deleteFrom(this, this._rules, index);
    }
    get cssText() {
      return "@" + this._name + (this._condition ? " " + this._condition : "") + " { " + this._rules.map((r) => r.cssText).join(" ") + " }";
    }
  }
  class CSSKeyframesRule extends CSSRule {
    constructor(sheet, parent, prelude, block) {
      super(sheet, parent);
      this._prelude = prelude;
      this.name = prelude.replace(/^@[\w-]+\s*/, "");
      this._rules = splitCss(block).map(([p, b]) => {
        const r = new CSSDeclarationsRule(sheet, this, b || "");
        r.keyText = p;
        r.type = 8;
        Object.defineProperty(r, "cssText", { get: () => r.keyText + " " + r._body() });
        return r;
      });
      this.type = 7;
    }
    get cssRules() {
      return ruleList(this._rules);
    }
    get cssText() {
      return this._prelude + " { " + this._rules.map((r) => r.cssText).join(" ") + " }";
    }
  }
  // Any other rule, kept as written.
  class CSSOtherRule extends CSSRule {
    constructor(sheet, parent, prelude, block) {
      super(sheet, parent);
      this._text = block === null ? prelude + ";" : prelude + " {" + block + "}";
      const m = /^@import\s+(?:url\(\s*)?["']?([^"')\s]+)["']?\s*\)?\s*([\s\S]*)$/i.exec(prelude);
      this.type = m ? 3 : /^@charset/i.test(prelude) ? 2 : /^@namespace/i.test(prelude) ? 10 : 0;
      if (m) {
        this.href = m[1];
        this.media = mediaList(() => m[2], () => {});
        this.styleSheet = null;
      }
    }
    get cssText() {
      return this._text;
    }
  }
  function makeRule(sheet, parent, prelude, block) {
    if (block === null) return new CSSOtherRule(sheet, parent, prelude, null);
    if (prelude[0] !== "@") return new CSSStyleRule(sheet, parent, prelude, block);
    const name = /^@([\w-]+)/.exec(prelude)[1].toLowerCase();
    if (name === "page") return new CSSPageRule(sheet, parent, prelude, block);
    if (GROUPING.has(name)) return new CSSGroupingRule(sheet, parent, prelude, block);
    if (DECLARATION_AT.has(name)) return new CSSAtDeclarationsRule(sheet, parent, prelude, block);
    if (/keyframes$/.test(name)) return new CSSKeyframesRule(sheet, parent, prelude, block);
    return new CSSOtherRule(sheet, parent, prelude, block);
  }
  function ruleList(rules) {
    const out = rules.slice();
    out.item = (i) => out[i] || null;
    return out;
  }
  function insertInto(owner, rules, text, index) {
    index = index === undefined ? 0 : index >>> 0;
    if (index > rules.length) throw new DOMException("index out of range", "IndexSizeError");
    const items = splitCss(text);
    if (items.length !== 1) throw new DOMException("not one rule: " + text, "SyntaxError");
    const [prelude, block] = items[0];
    const parent = owner instanceof CSSStyleSheet ? null : owner;
    const sheet = owner instanceof CSSStyleSheet ? owner : owner.parentStyleSheet;
    const rule = parent && parent._child ? parent._child(prelude, block) : makeRule(sheet, parent, prelude, block);
    rules.splice(index, 0, rule);
    if (sheet) sheet._commit();
    return index;
  }
  function deleteFrom(owner, rules, index) {
    if (index >>> 0 >= rules.length) throw new DOMException("index out of range", "IndexSizeError");
    rules.splice(index >>> 0, 1);
    const sheet = owner instanceof CSSStyleSheet ? owner : owner.parentStyleSheet;
    if (sheet) sheet._commit();
  }
  function mediaList(get, set) {
    const list = () => get().split(",").map((m) => m.trim()).filter(Boolean);
    return {
      get mediaText() {
        return get();
      },
      set mediaText(v) {
        set(String(v));
      },
      get length() {
        return list().length;
      },
      item: (i) => list()[i] ?? null,
      appendMedium: (m) => set(list().concat(String(m)).join(", ")),
      deleteMedium: (m) => set(list().filter((x) => x !== String(m)).join(", ")),
      toString: () => get(),
    };
  }
  class CSSStyleSheet {
    constructor(options) {
      this.ownerNode = null;
      this.ownerRule = null;
      this.parentStyleSheet = null;
      this.href = null;
      this.title = null;
      this.type = "text/css";
      this.disabled = false;
      this._readOnly = false;
      this._media = (options && options.media) || "";
      this.media = mediaList(() => (this.ownerNode ? this.ownerNode.getAttribute("media") || "" : this._media), (v) => (this.ownerNode ? this.ownerNode.setAttribute("media", v) : (this._media = v)));
      this._parse("");
    }
    _parse(text) {
      this._text = text;
      this._rules = splitCss(text).map(([p, b]) => makeRule(this, null, p, b));
    }
    get cssRules() {
      return ruleList(this._rules);
    }
    get rules() {
      return this.cssRules;
    }
    insertRule(text, index) {
      this._check();
      return insertInto(this, this._rules, text, index);
    }
    deleteRule(index) {
      this._check();
      deleteFrom(this, this._rules, index);
    }
    addRule(selector, style, index) {
      this.insertRule(selector + " { " + (style || "") + " }", index === undefined ? this._rules.length : index);
      return -1;
    }
    removeRule(index) {
      this.deleteRule(index || 0);
    }
    replaceSync(text) {
      this._check();
      this._parse(String(text));
      this._commit();
    }
    replace(text) {
      try {
        this.replaceSync(text);
        return Promise.resolve(this);
      } catch (e) {
        return Promise.reject(e);
      }
    }
    _check() {
      if (this._readOnly) throw new DOMException("the rules of a linked style sheet cannot be changed", "NotAllowedError");
    }
    // Writes the rules back to the owner `<style>` element.
    _commit() {
      if (this._readOnly) {
        h.error("changes to the linked style sheet " + this.href + " are not applied");
        return;
      }
      const text = this._rules.map((r) => r.cssText).join("\n");
      this._text = text;
      if (this.ownerNode) {
        this.ownerNode.textContent = text;
        sheets.set(this.ownerNode.__id, { sheet: this, text });
      }
    }
  }
  const sheets = new Map();
  function sheetOf(el) {
    if (!(el instanceof Element) || el.namespaceURI !== HTML_NS) return null;
    const tag = el.localName;
    const link = tag === "link" && /(^|\s)stylesheet(\s|$)/i.test(el.getAttribute("rel") || "");
    if (tag !== "style" && !link) return null;
    if (!el.isConnected) return null;
    const text = link ? null : el.textContent;
    const known = sheets.get(el.__id);
    if (known && (link || known.text === text)) return known.sheet;
    const sheet = new CSSStyleSheet();
    sheet.ownerNode = el;
    sheet.title = el.getAttribute("title");
    if (link) {
      sheet.href = el.getAttribute("href");
      sheet._parse((sheet.href && h.load(sheet.href)) || "");
      sheet._readOnly = true;
    } else sheet._parse(text);
    sheets.set(el.__id, { sheet, text });
    return sheet;
  }

  const state = { ready: "loading", currentScript: null };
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
    HTMLElement,
    ShadowRoot,
    customElements,
    HTMLSlotElement: HTMLElement,
    SVGElement: Element,
    Text,
    Comment,
    CharacterData,
    Document,
    HTMLDocument: Document,
    DocumentFragment,
    DOMTokenList,
    DOMException,
    HTMLTemplateElement: Element,
    MathMLElement: Element,
    Attr: Object,
    NodeFilter,
    TreeWalker,
    NodeIterator,
    Range,
    StaticRange: Range,
    DOMParser,
    XMLSerializer,
    MutationObserver,
    WebKitMutationObserver: MutationObserver,
    ResizeObserver,
    IntersectionObserver,
    CSSStyleSheet,
    StyleSheet: CSSStyleSheet,
    CSSRule,
    CSSStyleRule,
    CSSPageRule,
    CSSMarginRule,
    CSSGroupingRule,
    CSSMediaRule: CSSGroupingRule,
    CSSSupportsRule: CSSGroupingRule,
    CSSKeyframesRule,
    getSelection: () => selection,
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
    // Called without a receiver (`addEventListener(...)`), they act on the window.
    addEventListener: (...a) => EventTarget.prototype.addEventListener.apply(g, a),
    removeEventListener: (...a) => EventTarget.prototype.removeEventListener.apply(g, a),
    dispatchEvent: (...a) => EventTarget.prototype.dispatchEvent.apply(g, a),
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
  // QuickJS has no Intl: the toLocale*String methods ignore their locale and options
  // and format as en-US. Asking for anything else is reported once per method.
  const reported = new Set();
  for (const [proto, name] of [[Date.prototype, "toLocaleString"], [Date.prototype, "toLocaleDateString"], [Date.prototype, "toLocaleTimeString"], [Number.prototype, "toLocaleString"]]) {
    const original = proto[name];
    const method = (proto === Date.prototype ? "Date." : "Number.") + name;
    Object.defineProperty(proto, name, {
      value(locales, options) {
        const tags = [].concat(locales === undefined ? [] : locales).map(String);
        if ((tags.some((t) => !/^en(-US)?$/i.test(t)) || options !== undefined) && !reported.has(method)) {
          reported.add(method);
          h.error(method + "(" + tags.join(", ") + "): locales and options are not supported (no Intl); formatted as en-US");
        }
        return original.call(this);
      },
      writable: true,
      configurable: true,
    });
  }

  Object.defineProperty(g, "__currentScript", {
    value(id) {
      state.currentScript = wrap(id);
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
