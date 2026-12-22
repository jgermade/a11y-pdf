// a11y-pdf's accessibility checker for PDF files (PDF/UA-1 and PDF/UA-2), compiled to
// WebAssembly. Runs in browsers (main thread or a worker) and in Node.
//
//   import { check } from "@a11y-pdf/checker";
//   const report = await check(pdf);
//   if (!report.passed) console.log(report.results.filter((r) => r.outcome === "fail"));

const STANDARDS = { auto: 0, ua1: 1, ua2: 2 };

const isNode = typeof process !== "undefined" && !!process.versions?.node;

/** A file that cannot be read as a PDF, so there is nothing to check. */
export class UnreadablePdfError extends Error {
  constructor({ code, error, diagnostics }) {
    super(error);
    this.name = "UnreadablePdfError";
    this.code = code;
    this.diagnostics = diagnostics;
  }
}

/** The bytes of a buffer, a `Blob` or `File`, a `Response`, or a `URL`. */
async function bytesOf(source) {
  if (source instanceof ArrayBuffer) return new Uint8Array(source);
  if (ArrayBuffer.isView(source)) return new Uint8Array(source.buffer, source.byteOffset, source.byteLength);
  if (typeof Blob !== "undefined" && source instanceof Blob) return new Uint8Array(await source.arrayBuffer());
  if (typeof Response !== "undefined" && source instanceof Response) {
    if (!source.ok) throw new Error(`${source.url}: HTTP ${source.status}`);
    return new Uint8Array(await source.arrayBuffer());
  }
  if (source instanceof URL) {
    if (source.protocol === "file:" && isNode) {
      const { readFile } = await import("node:fs/promises");
      return new Uint8Array(await readFile(source));
    }
    return bytesOf(await fetch(source));
  }
  throw new TypeError("expected the bytes of a PDF, a Blob, a Response or a URL");
}

async function compile(source) {
  if (source instanceof WebAssembly.Module) return source;
  if (source instanceof URL && /^https?:$/.test(source.protocol)) {
    const response = await fetch(source);
    if (response.ok && response.headers.get("content-type")?.startsWith("application/wasm")) {
      return WebAssembly.compileStreaming(response);
    }
    return WebAssembly.compile(await bytesOf(response));
  }
  return WebAssembly.compile(await bytesOf(source));
}

/**
 * Makes a checker with a module of your own: where a bundler put the `.wasm` file, its
 * bytes, or the compiled module. It compiles once.
 */
export async function createChecker({ module = new URL("./a11y_pdf_checker.wasm", import.meta.url) } = {}) {
  const compiled = await compile(module);

  async function check(pdf, { standard = "auto" } = {}) {
    if (!Object.hasOwn(STANDARDS, standard)) throw new TypeError(`unknown standard: ${standard}`);
    const data = await bytesOf(pdf);
    // An instance for each file: its memory goes away with it, and a file that stops it
    // does not affect the next one.
    const x = (await WebAssembly.instantiate(compiled, {})).exports;
    const output = () =>
      new TextDecoder().decode(new Uint8Array(x.memory.buffer, x.a11y_output_ptr(), x.a11y_output_len()));
    let status;
    try {
      const ptr = x.a11y_alloc(data.length);
      new Uint8Array(x.memory.buffer, ptr, data.length).set(data);
      status = x.a11y_check(ptr, data.length, STANDARDS[standard]);
    } catch (trap) {
      let why = "";
      try {
        why = output();
      } catch {
        // It stopped before it could say why.
      }
      throw new Error(`the checker stopped: ${trap.message}${why ? ` (${why})` : ""}`, { cause: trap });
    }
    const answer = JSON.parse(output());
    if (status !== 0) throw new UnreadablePdfError(answer);
    return answer;
  }

  return { check };
}

let shared = null;

/** Checks a PDF with a checker that is made on the first call and kept. */
export async function check(pdf, options) {
  shared ??= createChecker();
  let checker;
  try {
    checker = await shared;
  } catch (error) {
    // (The module could not be loaded: the next call tries again.)
    shared = null;
    throw error;
  }
  return checker.check(pdf, options);
}
