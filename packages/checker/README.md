# @a11y-pdf/checker

Checks the accessibility of PDF files, in the browser and in Node: the
[a11y-pdf](https://github.com/jgermade/a11y-pdf/blob/main/README.md) checker for PDF/UA-1 and PDF/UA-2, compiled to WebAssembly. It
takes any PDF, whatever made it. The file is checked where the code runs, and is not sent
anywhere.

```js
import { check } from "@a11y-pdf/checker";

const report = await check(pdf);
if (!report.passed) {
  for (const { rule, summary, findings = [] } of report.results.filter((r) => r.outcome === "fail")) {
    console.log(rule, summary);
    for (const { message, page } of findings) console.log("  ", page === undefined ? "" : `page ${page + 1}:`, message);
  }
}
```

`pdf` is the bytes (`ArrayBuffer`, `Uint8Array`, a Node `Buffer`), a `Blob` or a `File` from
an `<input type="file">`, a `Response`, or a `URL` (in Node, also a `file:` one).

```bash
npm install @a11y-pdf/checker
```

To build it from the repository: `packages/checker/build.sh` (needs Rust with the `wasm32-unknown-unknown` target), then
`npm test`.

## The standard

By default a file is checked against the standard it says it conforms to: PDF/UA-2, or
PDF/UA-1 for any other. `check(pdf, { standard: "ua1" })` or `"ua2"` chooses one.

## The report

The same as `a11y-pdf check --format json`, with `passed`:

- `passed`: no rule failed. Software cannot decide everything: a person must still judge,
  for example, whether an alternative text is right.
- `standard`: `PDF/UA-1` or `PDF/UA-2`.
- `results`: one for each rule, with its `outcome` (`pass`, `fail`, `needs-review` or
  `not-applicable`) and its `findings`: a message and, when known, the page (from 0), the
  object and the path in the structure tree.
- `diagnostics`: problems found while reading the file.

A file that cannot be read rejects with an `UnreadablePdfError`, whose `code` is
`password-protected`, `encryption` or `invalid`.

## In a page

Most files take milliseconds, but long ones can take seconds. `check` works on the thread
that calls it: in a page, call it in a module worker so the page stays responsive.

```js
// checker-worker.js
import { check } from "@a11y-pdf/checker";
self.onmessage = async ({ data: file }) => self.postMessage(await check(file));
```

The module (`a11y_pdf_checker.wasm`) loads from next to `index.js` on the first check, and
is kept. When a bundler puts it somewhere else, say where:

```js
import { createChecker } from "@a11y-pdf/checker";
const checker = await createChecker({ module: new URL("/assets/a11y_pdf_checker.wasm", location.href) });
const report = await checker.check(pdf);
```

## Size

The module is 4.1 MiB, 1.7 MiB with gzip: serve it compressed.

## License

MIT. The rule numbering comes from the veraPDF validation profiles, and the failure
conditions from the Matterhorn Protocol 1.1, both under CC BY 4.0: see
[`NOTICE.md`](https://github.com/jgermade/a11y-pdf/blob/main/NOTICE.md).
