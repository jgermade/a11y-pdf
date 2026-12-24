# Test fixtures

- `mono-subset.woff`, `mono-subset.woff2`: Noto Sans Mono Regular (`crates/a11y-pdf-fonts/fonts/noto`,
  SIL Open Font License 1.1, see `OFL.txt` there) subset to `i`, `W`, `a`, `b` and space, as WOFF and
  WOFF2 (with the `glyf`/`loca` transform), made with fontTools:
  `fonttools subset NotoSansMono-Regular.ttf --text="iW ab" --flavor=woff2 --layout-features='' --no-hinting`.
- `mono-variable.woff2`: the variable Noto Sans Mono of Google Fonts (same license), limited to `wght` 400 to
  700 (`fonttools varLib.instancer NotoSansMono.woff2 wght=400:700`) and subset as above.
