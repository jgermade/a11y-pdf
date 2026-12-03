# Notices

## veraPDF PDF/UA-1 validation profile and test corpus

The checker's rule catalogue (`crates/a11y-pdf-check/src/rules/`) follows the clause and
test numbering of the veraPDF PDF/UA-1 validation profile, and the checker is measured
against the PDF/UA-1 section of the veraPDF test corpus:

- veraPDF validation profiles — https://github.com/veraPDF/veraPDF-validation-profiles
- veraPDF corpus — https://github.com/veraPDF/veraPDF-corpus

Both are © the veraPDF Consortium and licensed under the
[Creative Commons Attribution 4.0 International license (CC BY 4.0)](https://creativecommons.org/licenses/by/4.0/).
The rule identifiers are derived from them; the rule logic and descriptions in this
repository are our own. The corpus files are not redistributed here.

## Matterhorn Protocol 1.1

`crates/a11y-pdf-check/data/matterhorn-1.1.tsv` contains the PDF/UA-1 failure conditions
of the Matterhorn Protocol 1.1 (2021-04), © 2021 PDF Association
(https://pdfa.org/resource/the-matterhorn-protocol/), licensed under the
[Creative Commons Attribution 4.0 International license (CC BY 4.0)](https://creativecommons.org/licenses/by/4.0/).
Changes: the tables were converted to tab-separated values, and the notes that accompany
some failure conditions were left out. The relation between the checker's rules and the
failure conditions (`crates/a11y-pdf-check/src/matterhorn.rs`) is our own.

## Adobe Glyph List

`crates/a11y-pdf-model/src/agl.rs` contains the glyph names of the Adobe Glyph List
(`glyphlist.txt` from https://github.com/adobe-type-tools/agl-aglfn), Copyright 2002-2019
Adobe, used under the BSD 3-Clause license. The full license notice is kept at the top of
that file.
