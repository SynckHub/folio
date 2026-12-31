# Folio file formats

Folio stores documents, sheets and slides in these formats:

- **Folio Text** (`.fdoc`): one document as UTF-8 text. Every line of the
  file is a line of the document. It looks a little like Markdown, but it
  is not Markdown.
- **A sheet** (`.fsheet`): texts, grids, tables and reports, one under another.
- **A presentation** (`.fslides`): slides, whose text shows windows into the sheets.
- **The folio package** (`.folio`): a ZIP file with one or more documents and
  sheets, its settings, the fields they share in files of their own, and pictures under
  `assets/`.

[`spec.md`](spec.md) defines the first and the last, and
[`sheets.md`](sheets.md) the sheet and [`slides.md`](slides.md) the presentation. They are written so that anyone can build
a compatible reader or writer without reading Folio's code.

[`corpus/`](corpus) is the conformance suite. Each `.fdoc` file has a
`.tree` file with the tree a reader must produce. Folio's own parser runs
the whole corpus in `crates/folio-format/tests/conformance.rs`, which also
checks that every example in the spec is a corpus case and that the spec
names every case.
