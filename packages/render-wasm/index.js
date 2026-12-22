// a11y-pdf for the web: HTML and CSS to accessible PDF (PDF/UA-1), with the renderer
// compiled to WebAssembly. Runs in browsers (main thread or a worker) and in Node.
//
//   import { createRenderer } from "@a11y-pdf/render-wasm";
//   const renderer = await createRenderer();
//   const { pdf, report } = await renderer.render(html, { baseUrl: location.href });

const GENERIC = { serif: 0, "sans-serif": 1, monospace: 2 };

const noto = (file, generic) => ({ source: new URL(`./fonts/${file}`, import.meta.url), generic });

/** The default fonts: Noto Serif, Sans and Sans Mono (SIL Open Font License 1.1). */
export const NOTO_FONTS = Object.freeze([
  noto("NotoSerif-Regular.ttf", "serif"),
  noto("NotoSerif-Bold.ttf", "serif"),
  noto("NotoSerif-Italic.ttf", "serif"),
  noto("NotoSerif-BoldItalic.ttf", "serif"),
  noto("NotoSans-Regular.ttf", "sans-serif"),
  noto("NotoSans-Bold.ttf", "sans-serif"),
  noto("NotoSans-Italic.ttf", "sans-serif"),
  noto("NotoSans-BoldItalic.ttf", "sans-serif"),
  noto("NotoSansMono-Regular.ttf", "monospace"),
  noto("NotoSansMono-Bold.ttf", "monospace"),
]);

const isNode = typeof process !== "undefined" && !!process.versions?.node;

/** The bytes of a URL, a path (Node), a `Response` or a buffer. */
async function bytesOf(source) {
  if (source instanceof Uint8Array) return source;
  if (source instanceof ArrayBuffer) return new Uint8Array(source);
  if (ArrayBuffer.isView(source)) return new Uint8Array(source.buffer, source.byteOffset, source.byteLength);
  if (typeof Response !== "undefined" && source instanceof Response) {
    if (!source.ok) throw new Error(`${source.url}: HTTP ${source.status}`);
    return new Uint8Array(await source.arrayBuffer());
  }
  const url = source instanceof URL ? source : new URL(String(source), isNode ? `file://${process.cwd()}/` : undefined);
  if (url.protocol === "file:" && isNode) {
    const { readFile } = await import("node:fs/promises");
    return new Uint8Array(await readFile(url));
  }
  const response = await fetch(url);
  if (!response.ok) throw new Error(`${url}: HTTP ${response.status}`);
  return new Uint8Array(await response.arrayBuffer());
}

/**
 * Loads one resource for the default fetcher: `file:` URLs from disk in Node, others
 * with `fetch`. `null` when it cannot be loaded.
 */
async function defaultFetch(url) {
  try {
    const u = new URL(url);
    if (!["http:", "https:", "file:"].includes(u.protocol)) return null;
    if (u.protocol === "file:" && !isNode) return null;
    return await bytesOf(u);
  } catch {
    return null;
  }
}

async function compile(module) {
  if (module instanceof WebAssembly.Module) return module;
  const source = module ?? new URL("./a11y_pdf.wasm", import.meta.url);
  const isHttp = (source instanceof URL || typeof source === "string") &&
    /^https?:/.test(String(source instanceof URL ? source.href : new URL(String(source), globalThis.location?.href).href));
  if (isHttp && typeof WebAssembly.compileStreaming === "function") {
    try {
      return await WebAssembly.compileStreaming(fetch(source));
    } catch {
      // A server that does not send `application/wasm`: compile from the bytes.
    }
  }
  return WebAssembly.compile(await bytesOf(source));
}

/**
 * Makes a renderer. The module compiles now; fonts load on the first render (or the
 * first `addFont`), once.
 */
export async function createRenderer(options = {}) {
  const module = await compile(options.module);
  const fontList = options.fonts === undefined ? NOTO_FONTS : options.fonts;
  const encoder = new TextEncoder();
  const decoder = new TextDecoder();

  // What the module's loader import reads during a render.
  let context = null;
  let pending = null;
  let x = null;
  let memory = null;
  const bytes = (ptr, len) => new Uint8Array(memory.buffer, ptr, len);

  const env = {
    __rquickjs_host_now_us: () => (performance.timeOrigin + performance.now()) * 1000,
    a11y_load(ptr, len) {
      const data = context?.lookup(decoder.decode(bytes(ptr, len)));
      if (!data) return -1;
      pending = data;
      return data.length;
    },
    a11y_load_into(dst) {
      bytes(dst, pending.length).set(pending);
      pending = null;
    },
  };

  // Fonts added so far, to add again to a new instance.
  const fonts = [];
  let fontsLoaded = null;

  function call(fn, ...buffers) {
    const ptrs = buffers.map((b) => {
      const ptr = x.a11y_alloc(b.length);
      bytes(ptr, b.length).set(b);
      return ptr;
    });
    try {
      return fn(...ptrs.flatMap((p, i) => [p, buffers[i].length]));
    } finally {
      // (After a trap, the instance is dropped: nothing to free.)
      if (x) ptrs.forEach((p, i) => x?.a11y_free(p, buffers[i].length));
    }
  }

  function addToInstance(data, generic) {
    const code = generic === undefined || generic === null ? -1 : GENERIC[generic];
    if (code === undefined) throw new TypeError(`unknown generic family: ${generic}`);
    return call((p, n) => x.a11y_add_font(p, n, code), data);
  }

  async function instantiate() {
    x = (await WebAssembly.instantiate(module, { env })).exports;
    memory = x.memory;
    for (const f of fonts) addToInstance(f.data, f.generic);
  }
  await instantiate();

  async function addFont(source, { generic } = {}) {
    const data = await bytesOf(source);
    const families = addToInstance(data, generic);
    if (families === 0) throw new Error("not a supported font (TrueType, OpenType, WOFF or WOFF2)");
    fonts.push({ data, generic });
    return families;
  }

  function loadDefaultFonts() {
    fontsLoaded ??= (async () => {
      const loaded = await Promise.all(fontList.map(async (f) => {
        const font = typeof f === "object" && !(f instanceof URL) && "source" in f ? f : { source: f };
        return { data: await bytesOf(font.source), generic: font.generic };
      }));
      for (const f of loaded) {
        if (addToInstance(f.data, f.generic) === 0) throw new Error("a default font is not a supported font");
        fonts.push(f);
      }
    })();
    return fontsLoaded;
  }

  function renderOnce(html, json) {
    let status;
    try {
      status = call((h, hn, o, on) => x.a11y_render(h, hn, o, on), html, json);
    } catch (trap) {
      let why = "";
      try {
        why = JSON.parse(decoder.decode(bytes(x.a11y_report_ptr(), x.a11y_report_len()))).error ?? "";
      } catch {
        // No report: the trap came before one was written.
      }
      x = null;
      throw Object.assign(new Error(`the renderer stopped: ${trap.message}${why ? ` (${why})` : ""}`), { cause: trap });
    }
    const report = JSON.parse(decoder.decode(bytes(x.a11y_report_ptr(), x.a11y_report_len())));
    if (status === 2) throw new TypeError(report.error);
    if (status !== 0) throw new Error(report.error);
    const pdf = bytes(x.a11y_output_ptr(), x.a11y_output_len()).slice();
    return { pdf, report };
  }

  // Renders run one at a time: the module has one memory and one loader context.
  let queue = Promise.resolve();

  async function render(html, opts = {}) {
    const run = queue.then(() => renderNow(html, opts));
    queue = run.catch(() => {});
    return run;
  }

  async function renderNow(html, opts) {
    const {
      baseUrl,
      scripts = false,
      stylesheets = [],
      timeLimitMs,
      countWork = false,
      resources = {},
      fetch: fetcher = defaultFetch,
      maxRounds = 4,
      pdfA,
      // PDF/A needs a date; other documents only have the one they are given.
      date = pdfA === undefined ? undefined : new Date(),
      attachments = [],
      fillableForms = false,
    } = opts;
    await loadDefaultFonts();
    if (!x) await instantiate();
    const resolve = (url) => {
      try {
        return new URL(url, baseUrl).href;
      } catch {
        return url;
      }
    };
    // Resolved URL -> bytes, or null for a URL that could not be loaded.
    const cache = new Map();
    for (const [url, data] of Object.entries(resources)) {
      cache.set(resolve(url), data === null ? null : await bytesOf(data));
    }
    // Attached files go to the module as resources with URLs of their own.
    const attached = await Promise.all(attachments.map(async (a, i) => {
      const url = `a11y-attachment:${i}`;
      cache.set(url, await bytesOf(a.data));
      const { name, mimeType, description, relationship } = a;
      return { name, url, mimeType, description, relationship };
    }));
    const htmlBytes = encoder.encode(html);
    const json = encoder.encode(JSON.stringify({
      scripts, stylesheets, timeLimitMs, countWork, pdfA, date, attachments: attached, fillableForms,
    }));
    let result;
    let round = 1;
    for (; ; round++) {
      context = { lookup: (url) => cache.get(resolve(url)) ?? null };
      try {
        result = renderOnce(htmlBytes, json);
      } finally {
        context = null;
      }
      // URLs the document asked for that were never tried: fetch them and render again
      // (scripts run again too).
      const wanted = [...new Set(result.report.missing.map(resolve))].filter((u) => !cache.has(u));
      if (!fetcher || wanted.length === 0 || round >= maxRounds) break;
      const fetched = await Promise.all(wanted.map(async (u) => {
        try {
          const data = await fetcher(u);
          return data == null ? null : await bytesOf(data);
        } catch {
          return null;
        }
      }));
      wanted.forEach((u, i) => cache.set(u, fetched[i]));
    }
    result.report.rounds = round;
    return result;
  }

  return { render, addFont };
}

/**
 * A renderer in a module worker (`worker.js`), so that rendering does not block the
 * page. Options must be cloneable: no `fetch` function (the worker fetches with its
 * own `fetch`) and URLs as strings.
 */
export function createWorkerRenderer(options = {}) {
  const worker = new Worker(new URL("./worker.js", import.meta.url), { type: "module" });
  let next = 0;
  const waiting = new Map();
  worker.addEventListener("message", (e) => {
    const { id, pdf, report, error } = e.data;
    const w = waiting.get(id);
    waiting.delete(id);
    if (error !== undefined) w?.reject(new Error(error));
    else w?.resolve({ pdf, report });
  });
  worker.addEventListener("error", (e) => {
    for (const w of waiting.values()) w.reject(new Error(e.message || "worker error"));
    waiting.clear();
  });
  const init = {
    module: options.module === undefined ? undefined : String(options.module),
    fonts: options.fonts === undefined
      ? undefined
      : options.fonts.map((f) => (typeof f === "object" && !(f instanceof URL) && "source" in f
        ? { source: String(f.source), generic: f.generic }
        : String(f))),
  };
  worker.postMessage({ init });
  return {
    render(html, opts = {}) {
      const id = next++;
      const { fetch: _ignored, ...cloneable } = opts;
      return new Promise((resolve, reject) => {
        waiting.set(id, { resolve, reject });
        worker.postMessage({ id, html, options: cloneable });
      });
    },
    terminate() {
      worker.terminate();
      for (const w of waiting.values()) w.reject(new Error("worker terminated"));
      waiting.clear();
    },
  };
}
