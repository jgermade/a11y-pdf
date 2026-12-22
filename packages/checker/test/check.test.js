// Run `./build.sh` first. `node --test test/`
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";

import { check, createChecker, UnreadablePdfError } from "../index.js";

const file = (name) => new URL(`./files/${name}`, import.meta.url);
const accessible = await readFile(file("accessible.pdf"));
const failed = (report) => report.results.filter((r) => r.outcome === "fail").map((r) => r.rule);

test("passes an accessible PDF", async () => {
  const report = await check(accessible);
  assert.equal(report.passed, true, JSON.stringify(failed(report)));
  assert.equal(report.standard, "PDF/UA-1");
  assert.ok(report.results.length > 100);
  assert.deepEqual(report.diagnostics, []);
});

test("says what fails, and where", async () => {
  const report = await check(file("inaccessible.pdf"));
  assert.equal(report.passed, false);
  const rules = failed(report);
  for (const rule of ["ua1-5-1", "ua1-7.2-34"]) assert.ok(rules.includes(rule), rule);
  const language = report.results.find((r) => r.rule === "ua1-7.2-34");
  assert.equal(language.severity, "error");
  assert.equal(language.findings[0].page, 0);
});

test("chooses the standard", async () => {
  // The same file, saying that it is PDF/UA-2 (which it is not).
  const text = accessible.toString("latin1").replace("pdfuaid:part>1<", "pdfuaid:part>2<");
  const ua2 = Buffer.from(text, "latin1");
  assert.notDeepEqual(ua2, accessible);
  assert.equal((await check(ua2)).standard, "PDF/UA-2");
  assert.equal((await check(ua2)).passed, false);
  assert.equal((await check(ua2, { standard: "ua1" })).standard, "PDF/UA-1");
  assert.equal((await check(accessible, { standard: "ua2" })).standard, "PDF/UA-2");
  await assert.rejects(check(accessible, { standard: "ua3" }), TypeError);
  await assert.rejects(check(accessible, { standard: "toString" }), TypeError);
});

test("takes a PDF in several forms", async () => {
  const exact = new Uint8Array(accessible);
  const padded = new Uint8Array(accessible.length + 20);
  padded.set(accessible, 10);
  const expected = await check(accessible);
  for (const source of [
    exact,
    exact.buffer,
    padded.subarray(10, 10 + accessible.length),
    new Blob([exact]),
    new Response(exact),
    file("accessible.pdf"),
  ]) {
    assert.deepEqual(await check(source), expected);
  }
  // The caller's bytes are not changed.
  assert.deepEqual(exact, new Uint8Array(accessible));
  await assert.rejects(check("file.pdf"), TypeError);
  await assert.rejects(check(new Response("", { status: 404 })), /HTTP 404/);
});

test("rejects what is not a PDF, and goes on", async () => {
  for (const bytes of [new Uint8Array(0), new TextEncoder().encode("not a PDF")]) {
    await assert.rejects(check(bytes), (e) => {
      assert.ok(e instanceof UnreadablePdfError);
      assert.equal(e.code, "invalid");
      assert.ok(Array.isArray(e.diagnostics));
      return true;
    });
  }
  assert.equal((await check(accessible)).passed, true);
});

test("checks several files at once", async () => {
  const reports = await Promise.all(
    ["accessible.pdf", "inaccessible.pdf", "accessible.pdf"].map((name) => check(file(name))),
  );
  assert.deepEqual(reports.map((r) => r.passed), [true, false, true]);
});

test("takes the module as bytes or compiled", async () => {
  const bytes = await readFile(new URL("../a11y_pdf_checker.wasm", import.meta.url));
  for (const module of [bytes, await WebAssembly.compile(bytes)]) {
    const checker = await createChecker({ module });
    assert.equal((await checker.check(accessible)).passed, true);
  }
});

test("says the same as the native checker", { skip: !process.env.CI && "needs cargo: runs with CI=1" }, async () => {
  const root = fileURLToPath(new URL("../../..", import.meta.url));
  for (const name of ["accessible.pdf", "inaccessible.pdf"]) {
    const native = execFileSync(
      "cargo",
      ["run", "--quiet", "--locked", "-p", "a11y-pdf-check-wasm", "--example", "native", "--", fileURLToPath(file(name))],
      { cwd: root, encoding: "utf8", maxBuffer: 1 << 26 },
    );
    assert.deepEqual(await check(file(name)), JSON.parse(native));
  }
});
