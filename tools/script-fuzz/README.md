# script-fuzz

Renders documents changed at random by a seeded script (`src/generator.js`) with the
renderer's `scripts` option, to find panics, stack overflows and slow cases in the
scripting and in the parts of the renderer that the changed documents reach.

The generator builds and moves nodes (also deep chains and bulk appends), sets
attributes, styles and style sheet rules, parses markup (`innerHTML`, `DOMParser`,
templates), uses ranges, timers, promises and events, and calls the DOM on wrappers
made up with node ids of no node (to reach the native functions with bad ids). Every
operation may be refused by the DOM; that is expected.

```sh
cargo run --release -p script-fuzz -- --seeds 500 --ops 300 --stack-kib 1024
```

- `--seeds`, `--start`: the seeds to run (a seed always gives the same document).
- `--ops`: operations per document.
- `--stack-kib`: the stack of each case's thread (2 MiB by default; servers' threads
  are often that small).
- `--slow`: cases slower than this many seconds count as failures (default 10).
- `--jobs`: parallel cases. `--out`: where pages of failing cases are written.
- `--write`: only write the seeds' pages, without rendering.

A panic or a slow case is reported with its page saved. A stack overflow aborts the
process: the last seeds printed on stderr (`seed N`) include it. Run them one by one
with `--jobs 1` to find it, write its page with `--write`, and look at the recursion
under a debugger:

```sh
cargo run --release -p script-fuzz -- --seeds 1 --start 304 --ops 300 --write
gdb -batch -ex run -ex 'bt 200' --args target/release/a11y-pdf render --scripts \
  --allow-inaccessible .tmp/script-fuzz/seed-304.html -o /tmp/out.pdf
```

`cargo test -p script-fuzz` runs a few seeds on a small stack.
