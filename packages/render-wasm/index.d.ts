/** Bytes, or where to get them: a URL (a path in Node), a `Response` or a buffer. */
export type Source = string | URL | Response | ArrayBuffer | ArrayBufferView;

/** A CSS generic family a font can serve. */
export type GenericFamily = "serif" | "sans-serif" | "monospace";

/** A font, and the generic family it serves (as the default Noto fonts do). */
export interface FontSource {
  source: Source;
  generic?: GenericFamily;
}

/** The default fonts: Noto Serif, Noto Sans and Noto Sans Mono, next to the module. */
export const NOTO_FONTS: readonly FontSource[];

export interface RendererOptions {
  /** The WebAssembly module (default: `a11y_pdf.wasm` next to `index.js`). */
  module?: Source | WebAssembly.Module;
  /**
   * The fonts loaded on the first render: `NOTO_FONTS` by default. With `[]`, add
   * fonts with `addFont` (text without a font is reported in `missingGlyphs`).
   */
  fonts?: readonly (FontSource | Source)[];
}

/** The PDF/A levels that can be PDF/UA-1 too. */
export type PdfALevel = "2a" | "2b" | "2u" | "3a" | "3b" | "3u";

/** A file to attach to the PDF. */
export interface Attachment {
  /** The file name readers show. */
  name: string;
  data: Source;
  /** Its media type, as `"text/xml"` (default: from the extension of the name). */
  mimeType?: string;
  /** What it is, for people. Without one, the name is used, with a warning. */
  description?: string;
  /** How it relates to the document (written in PDF/A-3 only; default `"unspecified"`). */
  relationship?: "source" | "data" | "alternative" | "supplement" | "unspecified";
}

export interface RenderOptions {
  /** What relative URLs in the document resolve against. */
  baseUrl?: string | URL;
  /** Run the document's scripts (QuickJS, before layout). Off by default. */
  scripts?: boolean;
  /** Extra author style sheets, after the document's own. */
  stylesheets?: string[];
  /** The scripts' time limit (default 5000 ms). */
  timeLimitMs?: number;
  /** Measure the time limit by work done instead of time, for the same result everywhere. */
  countWork?: boolean;
  /**
   * Write this PDF/A level (archiving) as well as PDF/UA-1. The PDF is written either
   * way: `pdfA` in the report says whether it is PDF/A.
   */
  pdfA?: PdfALevel;
  /**
   * The creation date: a `Date`, `"2026-12-22"` or `"2026-12-22T10:30:00Z"`. By default
   * documents have none, and PDF/A ones, which need it, have the current one.
   */
  date?: Date | string;
  /**
   * Files to attach, besides those of the document (`<link rel="attachment" href="..."
   * title="...">`). Of the PDF/A levels, only 3a, 3b and 3u allow them.
   */
  attachments?: Attachment[];
  /**
   * Make text fields, menus, lists, check boxes and radio buttons fillable (off by
   * default). Otherwise they are drawn with their values.
   */
  fillableForms?: boolean;
  /** Resources by URL (resolved against `baseUrl`), used before fetching; `null`: not available. */
  resources?: Record<string, Source | null>;
  /**
   * Loads a resource the document asks for; `null` when there is none. The default
   * fetches `http(s):` URLs (and reads `file:` URLs in Node); `false` loads nothing.
   * The renderer loads synchronously: the document is rendered, the URLs it asked for
   * are fetched, and it is rendered again with them (scripts run again too).
   */
  fetch?: ((url: string) => Promise<Source | null>) | false;
  /** The most renders done to load resources (default 4). */
  maxRounds?: number;
}

export interface AccessibilityIssue {
  /** The PDF/UA rule it would fail (see `a11y-pdf rules`). */
  rule: string;
  severity: "error" | "warning";
  message: string;
}

export interface RenderReport {
  pages: number;
  /** Whether the PDF conforms to PDF/UA-1 (no accessibility errors). */
  pdfUa: boolean;
  /** The PDF/A level the PDF conforms to, when one was asked for. */
  pdfA: PdfALevel | null;
  /** Why the PDF is not PDF/A, when that was asked for. */
  archivalIssues: string[];
  accessibility: AccessibilityIssue[];
  /** Uncaught exceptions and other problems of the scripts. */
  scriptErrors: string[];
  /** Characters no font has a glyph for. */
  missingGlyphs: string;
  /**
   * Text of the document that is not in the PDF, by a fault of the renderer: the PDF is
   * then not PDF/UA.
   */
  lostText: string[];
  unloadedImages: string[];
  unloadedStylesheets: string[];
  /** The number of fillable fields, when they were asked for. */
  fields: number;
  /** The controls that could not be fillable, and why. */
  unfillable: string[];
  unloadedAttachments: string[];
  unloadedFonts: { url: string; reason: string }[];
  /** URLs asked for in the last render that were not available. */
  missing: string[];
  /** Renders done (more than one when resources were fetched). */
  rounds: number;
}

export interface RenderResult {
  /** The PDF file. */
  pdf: Uint8Array;
  report: RenderReport;
}

export interface Renderer {
  /** Renders HTML to PDF. Renders of one renderer run one after another. */
  render(html: string, options?: RenderOptions): Promise<RenderResult>;
  /**
   * Adds a font (TrueType, OpenType, WOFF or WOFF2) for the renders that follow; with
   * `generic`, it serves that generic family and the fallback list. Returns how many
   * families it added.
   */
  addFont(source: Source, options?: { generic?: GenericFamily }): Promise<number>;
}

/** Makes a renderer on this thread. */
export function createRenderer(options?: RendererOptions): Promise<Renderer>;

export interface WorkerRenderer {
  /** As `Renderer.render`, in the worker (`fetch` functions cannot be passed). */
  render(html: string, options?: Omit<RenderOptions, "fetch"> & { fetch?: false }): Promise<RenderResult>;
  terminate(): void;
}

/** Makes a renderer in a module worker (browsers), so rendering does not block the page. */
export function createWorkerRenderer(options?: {
  module?: string | URL;
  fonts?: readonly ({ source: string | URL; generic?: GenericFamily } | string | URL)[];
}): WorkerRenderer;
