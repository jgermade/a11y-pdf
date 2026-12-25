# wpt-runner

Runs the reftests of the [Web Platform Tests](https://github.com/web-platform-tests/wpt)
through the renderer, compares them with their references and records the results.

```sh
tools/wpt-runner/fetch-wpt.sh            # sparse checkout of the suites into .tmp/wpt
cargo run --release -p wpt-runner        # run, compare with expectations.json
```

- A reftest is a test with `<link rel="match">` (or `mismatch`). The test and its
  reference are rendered to PDF, rasterized with hayro at one pixel per CSS pixel
  (without anti-aliasing, so results do not depend on the machine) and compared pixel
  by pixel, within the test's `<meta name="fuzzy">` allowance. The page count must match.
- Print reftests (`-print` in the name) get the WPT print page: 5in × 3in with 0.5in
  margins. Other reftests get a page the size of the WPT viewport (800px × 600px, no
  margins). The test's own `@page` rules win over both.
- Resources load from the checkout only (`/` is its root); network URLs do not load.
  The Ahem test font (`fonts/Ahem.ttf`) is installed, as WPT expects of a system font.
- The tests' scripts run (the renderer's `scripts` option: QuickJS with a minimal DOM,
  before styling and layout; geometry reads as 0). `--no-scripts` turns them off.
  `common/` is fetched for the shared helpers (`reftest-wait.js` and others).
- Suites: `css/css-page`, `css/css-break`, `css/css-content`, `css/css-multicol`, `css/css-shadow` and `shadow-dom`
  (`--suite` to choose). `css/css-gcpm` has no reftests. Many multicol and fragmentation
  tests are written for screen media: rendered as print (paged media), some results
  differ by design (for example, extra columns from forced breaks go to the next page).

## Expectations

`expectations.json` holds the expected status (`PASS`, `FAIL`, `ERROR`, `TIMEOUT`) of
every test at the WPT commit pinned in `fetch-wpt.sh`. A test that passed and no longer
does is a regression: the run exits with an error (CI runs it). When a change makes
tests pass, record it:

```sh
cargo run --release -p wpt-runner -- --update
```

## Options

- `--filter <text>`: only tests whose path contains it.
- `--summary <file>`: a Markdown table by suite.
- `--results <file>`: every result as JSON, with the reason of each failure.
- `--artifacts <dir>`: the pages of failing tests and of their references as PNG files.
- `--jobs <n>`, `--timeout <seconds>`.
- `--no-scripts`: do not run the tests' scripts (the expectations assume they run).
- `WPT_LOST_TEXT=1` (environment): print the text that the renderer lost, by test, on
  standard error. There should be none.
- `WPT_SCRIPT_ERRORS=1` (environment): print the uncaught exceptions of the tests'
  scripts, by test, on standard error.
