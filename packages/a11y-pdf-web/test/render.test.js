// Run `./build.sh` first. `node --test test/`
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import { createRenderer, NOTO_FONTS } from "../index.js";

const renderer = await createRenderer();
const text = (pdf) => new TextDecoder("latin1").decode(pdf);
const doc = (body, head = "") =>
  `<!doctype html><html lang="en"><head><title>Test</title>${head}</head><body>${body}</body></html>`;

test("renders a PDF/UA document with the default fonts", async () => {
  const { pdf, report } = await renderer.render(doc("<h1>Hello</h1><p>World, <em>with</em> <code>fonts</code>.</p>"));
  assert.equal(text(pdf.subarray(0, 5)), "%PDF-");
  assert.equal(report.pages, 1);
  assert.equal(report.pdfUa, true);
  assert.equal(report.missingGlyphs, "");
  assert.deepEqual(report.accessibility, []);
  assert.equal(report.rounds, 1);
});

test("runs scripts, with shadow DOM and custom elements", async () => {
  const html = doc(`<x-greeting></x-greeting><p id="out"></p><script>
    customElements.define("x-greeting", class extends HTMLElement {
      connectedCallback() { this.attachShadow({ mode: "open" }).innerHTML = "<p>From a shadow root</p>"; }
    });
    out.textContent = "scripted " + document.querySelectorAll("x-greeting").length;
  </script>`);
  const { pdf, report } = await renderer.render(html, { scripts: true });
  assert.deepEqual(report.scriptErrors, []);
  assert.equal(report.pdfUa, true);
  // Scripts are off by default: the text is not there.
  const off = await renderer.render(html);
  assert.ok(pdf.length > off.pdf.length);
});

test("fetches what the document links to and renders again", async () => {
  const asked = [];
  const files = {
    "https://example.test/site.css": "@import 'more.css'; h1 { color: rgb(0, 80, 0) }",
    "https://example.test/more.css": "p { font-style: italic }",
  };
  const { report } = await renderer.render(
    doc("<h1>Linked</h1><p>Styles</p><img src='nope.png' alt='Missing'>", "<link rel=stylesheet href='site.css'>"),
    {
      baseUrl: "https://example.test/page.html",
      fetch: async (url) => {
        asked.push(url);
        return files[url] === undefined ? null : new TextEncoder().encode(files[url]);
      },
    },
  );
  assert.deepEqual(asked.sort(), [
    "https://example.test/more.css",
    "https://example.test/nope.png",
    "https://example.test/site.css",
  ]);
  // site.css and nope.png, then more.css (imported by site.css), then nothing new.
  assert.equal(report.rounds, 3);
  assert.deepEqual(report.unloadedStylesheets, []);
  assert.deepEqual(report.unloadedImages, ["nope.png"]);
});

test("uses given resources and fetches nothing with fetch: false", async () => {
  const { report } = await renderer.render(doc("<p>x</p>", "<link rel=stylesheet href='a.css'><link rel=stylesheet href='b.css'>"), {
    resources: { "a.css": new TextEncoder().encode("p { color: green }") },
    fetch: false,
  });
  assert.deepEqual(report.unloadedStylesheets, ["b.css"]);
  assert.deepEqual(report.missing, ["b.css"]);
  assert.equal(report.rounds, 1);
});

test("stops scripts that do not end", async () => {
  const { report } = await renderer.render(doc("<p>Still renders</p><script>for (;;) {}</script>"), {
    scripts: true,
    timeLimitMs: 200,
  });
  assert.ok(report.scriptErrors.some((e) => e.includes("time limit")), report.scriptErrors.join("\n"));
  assert.equal(report.pages, 1);
});

test("rejects unknown options", async () => {
  await assert.rejects(renderer.render(doc("x"), { timeLimitMs: "soon" }), TypeError);
});

test("renders without fonts and with fonts added", async () => {
  const bare = await createRenderer({ fonts: [] });
  const without = await bare.render(doc("<p>Text</p>"));
  assert.equal(without.report.missingGlyphs, "Text");
  assert.equal(without.report.pdfUa, false);
  const families = await bare.addFont(await readFile(NOTO_FONTS[4].source), { generic: "sans-serif" });
  assert.equal(families, 1);
  const withFont = await bare.render(doc("<p>Text</p>"));
  assert.equal(withFont.report.missingGlyphs, "");
  await assert.rejects(bare.addFont(new Uint8Array([1, 2, 3])), /not a supported font/);
});

test("renders one at a time when called concurrently", async () => {
  const results = await Promise.all(
    ["One", "Two", "Three"].map((t) => renderer.render(doc(`<h1>${t}</h1>`))),
  );
  for (const { report } of results) assert.equal(report.pdfUa, true);
});

test("writes PDF/A", async () => {
  const text = (pdf) => new TextDecoder("latin1").decode(pdf);
  const html = doc("<h1>Archived</h1>");
  const dated = { pdfA: "2a", date: "2026-12-22T10:30:00Z" };
  const { pdf, report } = await renderer.render(html, dated);
  assert.equal(report.pdfA, "2a", report.archivalIssues.join("\n"));
  assert.deepEqual(report.archivalIssues, []);
  assert.equal(report.pdfUa, true);
  assert.ok(text(pdf).includes("<pdfaid:part>2<"));
  assert.deepEqual((await renderer.render(html, dated)).pdf, pdf, "same input, same file");
  const asDate = { pdfA: "2a", date: new Date("2026-12-22T10:30:00Z") };
  assert.deepEqual((await renderer.render(html, asDate)).pdf, pdf);
  // The current date by default, only for PDF/A.
  assert.equal((await renderer.render(html, { pdfA: "3u" })).report.pdfA, "3u");
  const plain = await renderer.render(html);
  assert.equal(plain.report.pdfA, null);
  assert.ok(!text(plain.pdf).includes("CreationDate"));
  await assert.rejects(renderer.render(html, { pdfA: "1a" }), TypeError);
  await assert.rejects(renderer.render(html, { date: "yesterday" }), TypeError);
});

test("attaches files", async () => {
  const text = (pdf) => new TextDecoder("latin1").decode(pdf);
  const html = doc("<h1>Invoice</h1>").replace(
    "<title>",
    '<link rel="attachment" href="a.csv" title="From the document"><link rel="attachment" href="gone.csv" title="Gone"><title>',
  );
  const attachments = [{
    name: "invoice.xml",
    data: new TextEncoder().encode("<invoice/>"),
    description: "The invoice as XML",
    relationship: "data",
  }];
  const options = {
    attachments,
    baseUrl: "https://example.com/",
    resources: { "a.csv": new TextEncoder().encode("a,b") },
    fetch: false,
    pdfA: "3a",
    date: "2026-12-22",
  };
  const { pdf, report } = await renderer.render(html, options);
  assert.equal(report.pdfUa, true, JSON.stringify(report.accessibility));
  assert.equal(report.pdfA, "3a", report.archivalIssues.join("\n"));
  assert.deepEqual(report.unloadedAttachments, ["gone.csv"]);
  for (const s of ["invoice.xml", "The invoice as XML", "/AFRelationship/Data", "a.csv", "From the document"]) {
    assert.ok(text(pdf).replaceAll("/AFRelationship /", "/AFRelationship/").includes(s), s);
  }
  // PDF/A-2 does not allow them.
  assert.equal((await renderer.render(html, { ...options, pdfA: "2a" })).report.pdfA, null);
  await assert.rejects(
    renderer.render(html, { attachments: [{ ...attachments[0], relationship: "friend" }] }),
    TypeError,
  );
});

test("makes forms fillable", async () => {
  const text = (pdf) => new TextDecoder("latin1").decode(pdf);
  const html = doc('<p><label>Name <input name="who" value="Ana"></label> <label>City <input name="city" value="Łódź"></label></p>');
  const { pdf, report } = await renderer.render(html, { fillableForms: true });
  assert.equal(report.pdfUa, true, JSON.stringify(report.accessibility));
  assert.equal(report.fields, 1);
  assert.equal(report.unfillable.length, 1);
  assert.ok(text(pdf).includes("/T(who)/TU(Name)"));
  assert.ok(!text((await renderer.render(html)).pdf).includes("/AcroForm"));
});
