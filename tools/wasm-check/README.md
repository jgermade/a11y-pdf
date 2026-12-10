# wasm-check

A minimal WebAssembly module around the renderer, scripts included, and a Node runner:
it checks that the `wasm32-unknown-unknown` build works and measures its size and
speed. It is not a package: no `wasm-bindgen`, plain exports and three imports, so any
host can drive it.

```bash
tools/wasm-check/run.sh               # build, render on Node and natively, compare
PROFILE=release tools/wasm-check/run.sh
node tools/wasm-check/run.mjs [--no-scripts] [--host-clock] <module.wasm> <out-dir> <page.html>...
cargo run --release -p wasm-check --example native -- <out-dir> <page.html>...
```

`run.sh` renders `pages/` (shadow DOM and custom elements, a script that never ends,
deep recursion and nesting) and the script corpus when it was fetched
(`tools/script-corpus/fetch.sh`), on Node and natively with the same dependency
features, and fails when the PDFs differ (except `deep.html`, which goes past the
wasm32 depth limit). Building needs clang: QuickJS is C.

## The module

Imports, from `env`:

| Import | |
| --- | --- |
| `__rquickjs_host_now_us() -> f64` | Microseconds since the Unix epoch. QuickJS's build for this target needs it (`Date`); with `--host-clock` it also measures the scripts' time limit. |
| `a11y_load(url_ptr, url_len) -> i32` | The size of the resource at that URL (style sheet, script, image, font), or a negative number when there is none. |
| `a11y_load_into(dst_ptr)` | Copies the resource last sized to `dst_ptr`. |

Exports: `a11y_alloc(len)`, `a11y_free(ptr, len)`, `a11y_render(ptr, len, flags) -> i32`
(flags: 1 runs scripts, 2 uses the host clock; returns 0 when it wrote a PDF), and
`a11y_output_ptr`/`a11y_output_len` (the PDF) and `a11y_report_ptr`/`a11y_report_len`
(the report: `pages:`, `pdf_ua:`, `script:`, `accessibility:` and `error:` lines).

A panic traps the module (there is no unwinding on this target); its message is in
the report, and the host makes a new instance (`run.mjs` does).

The module links a 16 MiB stack (`build.rs`). Release builds use the workspace's
`wasm-release` profile (size-optimized, LTO, no symbol names).
