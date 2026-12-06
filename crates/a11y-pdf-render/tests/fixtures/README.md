# Test fixtures

- `mono-subset.woff`, `mono-subset.woff2`: Noto Sans Mono Regular (`crates/a11y-pdf-fonts/fonts/noto`,
  SIL Open Font License 1.1, see `OFL.txt` there) subset to `i`, `W`, `a`, `b` and space, as WOFF and
  WOFF2 (with the `glyf`/`loca` transform), made with fontTools:
  `fonttools subset NotoSansMono-Regular.ttf --text="iW ab" --flavor=woff2 --layout-features='' --no-hinting`.
