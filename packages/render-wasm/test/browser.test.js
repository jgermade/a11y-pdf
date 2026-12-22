// The package in Chromium (Playwright), on the main thread and in a module worker,
// served over HTTP. Skipped when Playwright is not installed.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";

let chromium = null;
try {
  ({ chromium } = createRequire(import.meta.url)("playwright"));
} catch {
  // Not installed.
}

const root = fileURLToPath(new URL("..", import.meta.url));
const types = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm", ".ttf": "font/ttf" };

test("renders in a browser, on the main thread and in a worker", { skip: !chromium && "playwright is not installed" }, async () => {
  const server = createServer(async (req, res) => {
    const path = normalize(join(root, decodeURIComponent(new URL(req.url, "http://x").pathname)));
    if (!path.startsWith(root)) return res.writeHead(403).end();
    try {
      const body = await readFile(path);
      res.writeHead(200, { "content-type": types[extname(path)] ?? "application/octet-stream" }).end(body);
    } catch {
      res.writeHead(404).end();
    }
  });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  const browser = await chromium.launch();
  try {
    const page = await browser.newPage();
    const errors = [];
    page.on("pageerror", (e) => errors.push(String(e)));
    await page.goto(`http://127.0.0.1:${server.address().port}/test/browser/page.html`);
    await page.waitForFunction(() => window.result, null, { timeout: 120_000 });
    const result = await page.evaluate(() => window.result);
    assert.deepEqual(errors, []);
    assert.equal(result.error, undefined, result.error);
    for (const r of [result.onMain, result.inWorker]) {
      assert.equal(r.head, "%PDF-");
      assert.equal(r.pdfUa, true);
      assert.equal(r.rounds, 2);
      assert.deepEqual(r.unloadedStylesheets, []);
      assert.deepEqual(r.scriptErrors, []);
    }
    // The same document renders the same in both.
    assert.equal(result.onMain.size, result.inWorker.size);
  } finally {
    await browser.close();
    server.close();
  }
});
