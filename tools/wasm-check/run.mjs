// Renders pages with the wasm module, on Node, and writes their PDFs and reports.
//
//   node run.mjs [--no-scripts] [--host-clock] <module.wasm> <out-dir> <page.html>...
//
// Resources load from the page's directory (no network; nothing outside it).
// Prints one line per page: name, milliseconds, pages, PDF/UA, script errors.
import { readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { basename, dirname, resolve, relative, isAbsolute } from "node:path";
import { fileURLToPath } from "node:url";

const args = process.argv.slice(2);
const flag = (name) => {
  const i = args.indexOf(name);
  if (i >= 0) args.splice(i, 1);
  return i >= 0;
};
const noScripts = flag("--no-scripts");
const hostClock = flag("--host-clock");
const [wasmPath, outDir, ...pages] = args;
if (!wasmPath || !outDir || pages.length === 0) {
  console.error("usage: node run.mjs [--no-scripts] [--host-clock] <module.wasm> <out-dir> <page.html>...");
  process.exit(2);
}
mkdirSync(outDir, { recursive: true });

let memory;
let root = ".";
let pending = null;
const bytes = (ptr, len) => new Uint8Array(memory.buffer, ptr, len);
const decoder = new TextDecoder();
const env = {
  __rquickjs_host_now_us: () => (performance.timeOrigin + performance.now()) * 1000,
  a11y_load(ptr, len) {
    let url = decoder.decode(bytes(ptr, len)).trim();
    try {
      if (url.startsWith("file:")) url = fileURLToPath(url);
      else if (/^[a-z][a-z0-9+.-]*:/i.test(url)) return -1;
      const path = resolve(root, url.split(/[?#]/)[0]);
      const rel = relative(root, path);
      if (rel.startsWith("..") || isAbsolute(rel)) return -1;
      pending = readFileSync(path);
      return pending.length;
    } catch {
      return -1;
    }
  },
  a11y_load_into(dst) {
    bytes(dst, pending.length).set(pending);
    pending = null;
  },
};
// A trap (a panic, or the engine's own stack running out) leaves the instance unusable:
// a host makes a new one, as here.
const module = await WebAssembly.compile(readFileSync(wasmPath));
let x;
async function instantiate() {
  const t0 = performance.now();
  x = (await WebAssembly.instantiate(module, { env })).exports;
  memory = x.memory;
  return performance.now() - t0;
}
console.log(`instantiate ${(await instantiate()).toFixed(0)} ms`);

let failed = 0;
for (const page of pages) {
  root = dirname(resolve(page));
  const html = readFileSync(page);
  const ptr = x.a11y_alloc(html.length);
  bytes(ptr, html.length).set(html);
  const start = performance.now();
  let status;
  try {
    status = x.a11y_render(ptr, html.length, (noScripts ? 0 : 1) | (hostClock ? 2 : 0));
  } catch (trap) {
    failed++;
    const why = decoder.decode(bytes(x.a11y_report_ptr(), x.a11y_report_len())).trim();
    console.log(`${basename(page, ".html").padEnd(16)} TRAP: ${trap.message} ${why}`);
    await instantiate();
    continue;
  }
  const ms = performance.now() - start;
  x.a11y_free(ptr, html.length);
  const report = decoder.decode(bytes(x.a11y_report_ptr(), x.a11y_report_len()));
  const name = basename(page, ".html");
  writeFileSync(`${outDir}/${name}.txt`, report);
  if (status === 0) {
    writeFileSync(`${outDir}/${name}.pdf`, bytes(x.a11y_output_ptr(), x.a11y_output_len()));
  } else {
    failed++;
  }
  const field = (k) => (report.match(new RegExp(`^${k}: (.*)$`, "m")) || [])[1];
  const scripts = report.split("\n").filter((l) => l.startsWith("script: ")).length;
  console.log(
    `${name.padEnd(16)} ${ms.toFixed(0).padStart(6)} ms  pages ${field("pages") ?? "-"}  ` +
      `pdf/ua ${field("pdf_ua") ?? "-"}  script errors ${scripts}` +
      (status === 0 ? "" : `  FAILED: ${field("error")}`),
  );
}
process.exit(failed ? 1 : 0);
