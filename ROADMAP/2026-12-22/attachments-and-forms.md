# Attachments and forms

Two additions to the renderer, asked for by the owner on 2026-12-22, in this order.

```mermaid
gantt
    title Attachments and forms
    dateFormat YYYY-MM-DD
    section Attachments
    Attach files, with PDF/A-3        :a1, 2026-12-22, 1d
    section Forms
    Draw form controls                :b1, after a1, 2d
    Fillable fields (opt-in)          :b2, after b1, 4d
```

## Attachments

`krilla` embeds files. The renderer takes them from `<link rel="attachment">`, the CLI and
the library, and writes what PDF/A-3 needs. Not in scope: attachments placed on the page
(`<a rel="attachment">`), which `krilla` does not write, and the metadata of electronic
invoices (Factur-X), which needs an XMP extension that `krilla` cannot write.

## Forms

1. **Draw the controls.** Today text fields have no border, and a check box is an empty
   300 x 150 pixel box: the document loses whether it is checked, with no warning. Draw
   them as a browser prints them, and give their state to assistive technology.
2. **Fillable fields.** `krilla` 0.8.2 has no form fields. They would be written over its
   output: the interactive form, a widget for each control with its appearance, its name
   (`TU`) from the label, and a `Form` structure element. Opt-in, since most documents are
   only read or printed.

Risks:

- The fields are written by us, so `krilla`'s validators do not see them: our checker,
  veraPDF and PAC have to.
- PDF/A allows form fields, but not actions, and it needs their appearance streams.
