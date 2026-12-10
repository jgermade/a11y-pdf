// Changes the document at random, from a seed: builds and moves nodes, sets
// attributes, styles and style sheets, parses markup, uses ranges and timers. Every
// operation may throw (the DOM refuses it); that is expected and ignored.
// `SEED` and `OPS` are defined before this script.
(function () {
  "use strict";
  let state = SEED >>> 0 || 1;
  const random = () => {
    // mulberry32
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const int = (n) => Math.floor(random() * n);
  const pick = (list) => list[int(list.length)];
  const chance = (p) => random() < p;

  const TAGS = ["div", "span", "p", "a", "b", "i", "em", "strong", "q", "blockquote", "ul", "ol", "li", "dl", "dt", "dd",
    "table", "caption", "colgroup", "col", "thead", "tbody", "tfoot", "tr", "td", "th", "h1", "h2", "h3", "h6", "section",
    "article", "aside", "nav", "header", "footer", "figure", "figcaption", "img", "br", "hr", "pre", "code", "sup", "sub",
    "ruby", "rt", "details", "summary", "input", "button", "select", "option", "textarea", "label", "fieldset", "legend",
    "template", "abbr", "small", "mark", "del", "ins", "bdi", "bdo", "wbr", "math", "svg", "iframe", "video", "canvas",
    "main", "address", "time", "meter", "progress", "output", "object", "noscript", "style", "x-custom", "font"];
  const SVG_TAGS = ["svg", "g", "rect", "circle", "path", "text", "tspan", "title", "desc", "defs", "use", "linearGradient",
    "stop", "clipPath", "mask", "pattern", "image", "foreignObject", "polygon", "line", "ellipse"];
  const MATH_TAGS = ["math", "mi", "mo", "mn", "mrow", "mfrac", "msup", "msqrt", "mtext"];
  const TEXTS = ["", " ", "a", "Hello world", "שלום", "مرحبا", "你好世界",
    "é̂̃", "😀👍🏽", "­​‍⁠", "x".repeat(300),
    "word ".repeat(80), "\t\n  \n", "  ", "<>&\"'", "﻿�", "\u0000\u0001", "1. 2", "‮ reversed"];
  const LENGTHS = ["0", "1px", "-5px", "50%", "100%", "-100%", "3em", "1e6px", "-1e6px", "auto", "calc(100% - 10px)",
    "min-content", "max-content", "fit-content", "10vw", "0.0001px", "999999999px", "1fr", "var(--x)", "inherit", "NaNpx"];
  const PROPS = {
    display: ["block", "inline", "inline-block", "none", "flex", "inline-flex", "grid", "inline-grid", "table", "table-row",
      "table-cell", "table-caption", "table-row-group", "table-column", "list-item", "contents", "flow-root", "run-in", "ruby"],
    position: ["static", "relative", "absolute", "fixed", "sticky", "running(header)"],
    float: ["left", "right", "none", "footnote", "inline-start"],
    clear: ["both", "left", "none"],
    width: LENGTHS, height: LENGTHS, "min-width": LENGTHS, "max-height": LENGTHS, margin: LENGTHS, padding: LENGTHS,
    top: LENGTHS, left: LENGTHS, "text-indent": LENGTHS, "line-height": ["0", "1", "normal", "100px", "-1", "0.01"],
    "font-size": ["0", "1px", "12px", "200px", "1e5px", "larger", "-3px", "xx-large"],
    columns: ["2", "3 100px", "100px", "1000", "auto"], "column-span": ["all", "none"], "column-fill": ["auto", "balance"],
    "column-gap": LENGTHS, "column-rule": ["1px solid red", "none"],
    "break-before": ["page", "column", "avoid", "left", "recto"], "break-after": ["page", "column", "avoid"],
    "break-inside": ["avoid", "avoid-page", "auto"], orphans: ["1", "5", "100"], widows: ["1", "100"],
    page: ["a", "auto", "wide"], "writing-mode": ["horizontal-tb", "vertical-rl", "vertical-lr", "sideways-rl"],
    direction: ["rtl", "ltr"], "unicode-bidi": ["bidi-override", "isolate", "plaintext"],
    transform: ["rotate(45deg)", "scale(0)", "scale(-1, 2)", "matrix(1,2,3,4,5,6)", "translate(1e9px)", "skew(89.99deg)"],
    opacity: ["0", "0.5", "1"], overflow: ["hidden", "visible", "clip", "auto"], visibility: ["hidden", "collapse"],
    content: ["'x'", "counter(page)", "counters(x, '.')", "attr(id)", "open-quote", "url(x.png)", "none", "target-counter(attr(href), page)", "leader('.')"],
    "counter-reset": ["x", "x 5 y -3", "list-item"], "counter-increment": ["x", "x 1000000000"],
    "list-style": ["disc", "decimal inside", "none", "upper-roman", "symbols(cyclic '*')", "'\\2022'"],
    "white-space": ["pre", "nowrap", "pre-wrap", "break-spaces", "pre-line"], "word-break": ["break-all", "keep-all"],
    hyphens: ["auto", "manual"], "text-align": ["justify", "center", "end", "match-parent"], "vertical-align": ["top", "middle", "10px", "super", "-50%"],
    "border-collapse": ["collapse", "separate"], "border-spacing": ["0", "5px 1e5px"], "table-layout": ["fixed", "auto"],
    border: ["1px solid", "100px double red", "none", "3px dashed", "thin groove"], "border-radius": ["50%", "1e6px"],
    "box-sizing": ["border-box", "content-box"], "aspect-ratio": ["1", "16 / 9", "0"],
    "flex-direction": ["row", "column", "row-reverse"], "flex-wrap": ["wrap", "nowrap"], flex: ["1", "0 0 auto", "1e9"],
    "grid-template-columns": ["1fr 1fr", "repeat(3, 100px)", "repeat(auto-fill, minmax(10px, 1fr))", "subgrid", "masonry"],
    "grid-template-areas": ["'a b' 'c c'", "'a'"], "grid-area": ["a", "1 / 1 / 3 / 3", "span 1000"], "grid-row": ["1 / -1", "span 3"],
    "align-items": ["center", "stretch", "baseline"], "justify-content": ["space-between", "center"], gap: LENGTHS,
    "background": ["red", "linear-gradient(red, blue)", "repeating-linear-gradient(45deg, red 0 1px, blue 1px 2px)", "url(x.png)", "none"],
    "background-size": ["cover", "0 0", "1e6px"], "box-shadow": ["0 0 10px red", "inset 1e5px 0 0"],
    "string-set": ["title content()", "x attr(id)"], "float-reference": ["page"], "footnote-display": ["block", "inline"],
    "text-decoration": ["underline", "line-through wavy"], "letter-spacing": ["-1em", "1e4px"], "word-spacing": ["-100px"],
    "font-family": ["serif", "monospace", "Nonexistent, sans-serif", "Ahem"], "font-weight": ["100", "bold", "1000"],
    "font-style": ["italic", "oblique 90deg"], "font-variant": ["small-caps"], "text-transform": ["uppercase", "full-width"],
    "clip-path": ["inset(50%)", "circle(0)"], filter: ["blur(2px)"], "mix-blend-mode": ["multiply"], "z-index": ["-1", "1e9"],
    "object-fit": ["cover", "contain"], "--x": ["10px", "var(--x)", "calc(var(--x) * 2)"], quotes: ["'a' 'b'", "none"],
  };
  const PROP_NAMES = Object.keys(PROPS);
  const ATTRS = {
    id: () => pick(["a", "b", "x", "", " ", "1", "main"]), class: () => pick(["a", "b c", "", "x y z"]),
    colspan: () => pick(["0", "1", "2", "1000", "-1", "x", "65535", "1e9"]), rowspan: () => pick(["0", "2", "65534", "-3"]),
    span: () => pick(["0", "3", "1001"]), dir: () => pick(["rtl", "ltr", "auto"]), lang: () => pick(["en", "ar", "he", "zh", "x-bogus", ""]),
    hidden: () => "", href: () => pick(["#a", "#", "https://example.com", "javascript:void(0)", ""]),
    src: () => pick(["x.png", "", "data:image/png;base64,AAAA", "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg'/>"]),
    alt: () => pick(["", "image", "x".repeat(100)]), role: () => pick(["img", "presentation", "heading", "list", "none", "table"]),
    "aria-level": () => pick(["1", "0", "-1", "99"]), "aria-label": () => pick(["label", ""]), "aria-hidden": () => "true",
    start: () => pick(["-5", "0", "1e9"]), value: () => pick(["3", "-1", "x"]), type: () => pick(["a", "I", "1", "checkbox", "radio", "text"]),
    width: () => pick(["0", "10", "-1", "1e9", "50%"]), height: () => pick(["0", "10", "1e9"]), viewBox: () => pick(["0 0 10 10", "0 0 0 0", "x"]),
    d: () => pick(["M0 0L10 10", "M", "M0 0C1 1 2 2 3 3Z", "x"]), transform: () => pick(["rotate(10)", "scale(0)", "matrix(0 0 0 0 0 0)"]),
    style: () => decls(), open: () => "", checked: () => "", selected: () => "", reversed: () => "", scope: () => pick(["col", "row"]),
    headers: () => pick(["a b", "zz"]), cellpadding: () => pick(["5", "-1"]), align: () => pick(["right", "center", "char"]),
    xmlns: () => pick(["http://www.w3.org/2000/svg", "bogus"]),
  };
  const ATTR_NAMES = Object.keys(ATTRS);
  const decls = () => {
    const n = 1 + int(4);
    const out = [];
    for (let i = 0; i < n; i++) {
      const p = pick(PROP_NAMES);
      out.push(p + ": " + pick(PROPS[p]) + (chance(0.1) ? " !important" : ""));
    }
    return out.join("; ");
  };
  const SELECTORS = ["div", "*", "p:first-child", "li:nth-child(2n+1)", ".a", "#a", "a[href]", "table td", "q::before", "p::first-letter",
    "p::first-line", "li::marker", "::footnote-call", ":root", "body > *", ":not(p)", ":is(h1, h2)", ":has(> img)", "svg rect", "x-custom"];
  const rule = () => {
    switch (int(6)) {
      case 0:
        return "@page " + pick(["", ":first", ":left", "a", ":blank", "wide:right"]) + " { " + pick(["size: A5", "size: 1px 1px", "size: 1e5px", "margin: 0", "margin: 50%"]) +
          (chance(0.5) ? "; @" + pick(["top-center", "bottom-right", "left-middle", "top-left-corner"]) + " { content: " + pick(PROPS.content) + " }" : "") + " }";
      case 1:
        return "@media " + pick(["print", "screen", "(min-width: 100px)", "not all", "(orientation: landscape)"]) + " { " + pick(SELECTORS) + " { " + decls() + " } }";
      case 2:
        return "@font-face { font-family: X; src: " + pick(["url(x.woff2)", "local(Arial)", "url(data:font/woff2;base64,AAAA)"]) + " }";
      case 3:
        return "@counter-style x { system: " + pick(["cyclic", "fixed", "alphabetic"]) + "; symbols: a b; }";
      default:
        return pick(SELECTORS) + " { " + decls() + " }";
    }
  };
  const markup = (depth) => {
    if (depth > 4 || chance(0.3)) return pick(TEXTS).replace(/[<&]/g, "");
    const tag = pick(TAGS);
    let out = "<" + tag;
    if (chance(0.5)) {
      const a = pick(ATTR_NAMES);
      out += " " + a + '="' + String(ATTRS[a]()).replace(/"/g, "") + '"';
    }
    out += ">";
    for (let i = int(3); i > 0; i--) out += markup(depth + 1);
    return out + (chance(0.9) ? "</" + tag + ">" : "");
  };

  const created = [];
  const nodes = () => {
    const all = Array.from(document.querySelectorAll("*")).concat(created);
    return all.length ? all : [document.body];
  };
  const someNode = () => {
    const list = nodes();
    const n = pick(list);
    if (chance(0.2) && n.firstChild) return n.firstChild;
    return n;
  };
  const someElement = () => {
    const n = someNode();
    return n.nodeType === 1 ? n : n.parentElement || document.body;
  };
  const newNode = () => {
    let n;
    switch (int(7)) {
      case 0:
        n = document.createElementNS("http://www.w3.org/2000/svg", pick(SVG_TAGS));
        break;
      case 1:
        n = document.createElementNS("http://www.w3.org/1998/Math/MathML", pick(MATH_TAGS));
        break;
      case 2:
        n = document.createTextNode(pick(TEXTS));
        break;
      case 3:
        n = document.createComment("c");
        break;
      default:
        n = document.createElement(pick(TAGS));
    }
    created.push(n);
    return n;
  };
  const STYLE = document.createElement("style");
  document.head && document.head.appendChild(STYLE);

  const OPERATIONS = [
    () => someElement().appendChild(chance(0.7) ? newNode() : someNode()),
    () => {
      const p = someElement();
      p.insertBefore(chance(0.5) ? newNode() : someNode(), p.firstChild);
    },
    () => someNode().remove(),
    () => someNode().replaceWith(newNode()),
    () => someNode().after(newNode(), pick(TEXTS)),
    () => {
      const e = someElement(), a = pick(ATTR_NAMES);
      e.setAttribute(a, ATTRS[a]());
    },
    () => someElement().removeAttribute(pick(ATTR_NAMES)),
    () => {
      const p = pick(PROP_NAMES);
      someElement().style.setProperty(p, pick(PROPS[p]));
    },
    () => (someElement().style.cssText = decls()),
    () => (someElement().innerHTML = markup(0) + markup(1)),
    () => someElement().insertAdjacentHTML(pick(["beforebegin", "afterbegin", "beforeend", "afterend"]), markup(0)),
    () => (someNode().textContent = pick(TEXTS)),
    () => {
      const n = someNode();
      someElement().appendChild(n.cloneNode(true));
    },
    () => STYLE.sheet.insertRule(rule(), int(STYLE.sheet.cssRules.length + 1)),
    () => STYLE.sheet.deleteRule(int(STYLE.sheet.cssRules.length)),
    () => (STYLE.textContent += "\n" + rule()),
    () => {
      const r = document.createRange();
      const a = someNode(), b = someNode();
      r.setStart(a, int(3));
      r.setEnd(b, int(3));
      switch (int(4)) {
        case 0:
          someElement().appendChild(r.extractContents());
          break;
        case 1:
          r.deleteContents();
          break;
        case 2:
          r.surroundContents(document.createElement(pick(TAGS)));
          break;
        default:
          r.insertNode(newNode());
      }
    },
    () => someElement().normalize(),
    () => {
      const t = someNode();
      if (t.nodeType === 3) t.splitText(int(t.data.length + 1));
    },
    () => {
      const d = new DOMParser().parseFromString(markup(0), "text/html");
      someElement().append(...d.body.childNodes);
    },
    () => {
      const t = document.createElement("template");
      t.innerHTML = markup(0);
      someElement().appendChild(t.content.cloneNode(true));
    },
    () => (someElement().outerHTML = markup(0)),
    () => someElement().classList.toggle(pick(["a", "b", "c"])),
    () => setTimeout(() => step(1 + int(5)), int(100)),
    () => Promise.resolve().then(() => step(1 + int(3))),
    () => someElement().dispatchEvent(new Event(pick(["click", "x", "load"]), { bubbles: chance(0.5) })),
    () => {
      // A deep chain, to the depth limit.
      let e = someElement();
      for (let i = int(600); i > 0; i--) e = e.appendChild(document.createElement(pick(["div", "span", "li", "td"])));
    },
    () => {
      const e = someElement();
      for (let i = int(50); i > 0; i--) e.appendChild(newNode());
    },
    // A node with a made-up id: the native functions must refuse ids of no node.
    () => {
      const f = Object.create(pick([Node.prototype, Element.prototype, Text.prototype, DocumentFragment.prototype]));
      const ids = [-2, -1, 0, 1, 2, int(5000), 1e9, 2 ** 31 - 1, -(2 ** 31), 2 ** 40, NaN, 0.5, "3", undefined, null];
      Object.defineProperty(f, "__id", { value: pick(ids) });
      const other = chance(0.5) ? someNode() : f;
      const calls = [
        () => f.appendChild(other),
        () => someElement().appendChild(f),
        () => f.insertBefore(other, f.firstChild),
        () => (f.textContent = pick(TEXTS)),
        () => f.setAttribute("id", "x"),
        () => (f.innerHTML = markup(0)),
        () => f.cloneNode(true),
        () => f.remove(),
        () => f.firstChild && f.firstChild.nodeName,
        () => f.getAttribute("id"),
        () => (f.style.color = "red"),
        () => f.querySelector("div"),
        () => f.childNodes.length,
        () => someNode().contains(f),
        () => f.compareDocumentPosition(someNode()),
        () => f.normalize(),
      ];
      for (let i = 1 + int(4); i > 0; i--) {
        try {
          pick(calls)();
        } catch (e) {
          // Refused: expected.
        }
      }
    },
  ];
  let budget = OPS;
  function step(n) {
    for (let i = 0; i < n && budget > 0; i++, budget--) {
      try {
        pick(OPERATIONS)();
      } catch (e) {
        // Refused by the DOM: expected.
      }
    }
  }
  step(OPS);
})();
