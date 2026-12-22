/** A PDF: its bytes, a `Blob` or `File`, a `Response`, or a `URL` (`file:` ones in Node). */
export type PdfSource = ArrayBuffer | ArrayBufferView | Blob | Response | URL;

export type Severity = "info" | "warning" | "error";

export interface CheckOptions {
  /**
   * What to check against: PDF/UA-1, PDF/UA-2, or (by default) the one the file says it
   * conforms to, which is PDF/UA-1 when it does not say.
   */
  standard?: "auto" | "ua1" | "ua2";
}

/** One problem, with what is needed to find it. */
export interface Finding {
  message: string;
  /** The PDF object, as `12 0 R`. */
  object?: string;
  /** The page, from 0. */
  page?: number;
  /** The path of structure types from the root, as `Document/Sect/Figure`. */
  struct_path?: string;
}

export interface RuleResult {
  /** The rule, as `ua1-7.1-3`. */
  rule: string;
  /** The clause of the standard. */
  clause: string;
  /** What the rule requires. */
  summary: string;
  /** The Matterhorn Protocol 1.1 failure conditions it tests (PDF/UA-1). */
  matterhorn?: string[];
  /** The severity of a failure. */
  severity: Severity;
  /** `needs-review`: a person must decide. */
  outcome: "pass" | "fail" | "needs-review" | "not-applicable";
  /** How many things were checked (elements, fonts, pages...). */
  checked: number;
  findings?: Finding[];
}

/** A problem found while reading the file. */
export interface Diagnostic {
  /** A stable code, as `syntax.xref-offset`. */
  code: string;
  severity: Severity;
  message: string;
  /** The byte offset in the file. */
  offset?: number;
  object?: string;
}

/** What `a11y-pdf check --format json` writes, with `passed`. */
export interface Report {
  /** Whether no rule failed. People must still judge what software cannot. */
  passed: boolean;
  /** The standard checked against. */
  standard: "PDF/UA-1" | "PDF/UA-2";
  /** One result for each rule. */
  results: RuleResult[];
  diagnostics: Diagnostic[];
}

/** A file that cannot be read as a PDF, so there is nothing to check. */
export class UnreadablePdfError extends Error {
  code: "password-protected" | "encryption" | "invalid";
  diagnostics: Diagnostic[];
}

export interface Checker {
  /** Checks a PDF. Rejects with `UnreadablePdfError` when it cannot be read. */
  check(pdf: PdfSource, options?: CheckOptions): Promise<Report>;
}

/**
 * Makes a checker with a module of your own: where a bundler put the `.wasm` file, its
 * bytes, or the compiled module. It compiles once.
 */
export function createChecker(options?: { module?: PdfSource | WebAssembly.Module }): Promise<Checker>;

/** Checks a PDF with a checker that is made on the first call and kept. */
export function check(pdf: PdfSource, options?: CheckOptions): Promise<Report>;
