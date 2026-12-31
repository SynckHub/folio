# SynckHub Folio

The free, open-source office suite for macOS and Windows.

One app for documents, sheets and presentations. One `.folio` file, a folio, holds any number of
them, and they share their numbers and names: a table of a sheet stands in a document or on a
slide, and changes with it. What is written is [plain text](docs/format/spec.md) inside, so that
any tool, person or AI agent can read it and compare two versions. Folio opens and saves Word,
Excel and PowerPoint files, and works without an account or a network.

[Download Folio](https://github.com/synckhub/folio/releases/latest).

## The code

[How to build it](docs/building.md).

| Path | What it is |
|---|---|
| `apps/folio` | The app |
| `crates/folio-*` | Folio's format, editor and exchange crates |
| `crates/sheet-*` | The format of sheets, their calculation, their view, what agents can do with them, and Excel exchange |
| `crates/slide-*` | The format of presentations, and PowerPoint exchange |
| `crates/folio-cli` | The `folio` command, for agents and scripts |
| `docs/format` | The format |

The windows, panels, settings and AI assistant that it has in common with our other apps are in
[synckhub/shared](https://github.com/synckhub/shared).

## Questions, faults and changes

Tell us in the [issues](https://github.com/synckhub/folio/issues) what does not work or what you
miss. Best is a file that shows it, if nothing in it is private. A
security problem goes to [a private report](https://github.com/synckhub/folio/security/advisories/new)
instead.

All work on Folio is done here, and pull requests are welcome. [AGENTS.md](AGENTS.md) says how we
work, for people and for agents. For something large, open an issue first. What you send is under the
licence below.

## Authors and licence

Created by Jaime Rivas, it belongs to Synergy Inc. It is under the
[Apache License 2.0](LICENSE): anyone may use, change and share it, also in a closed
product, if the licence and the [copyright notice](NOTICE) stay with it. Code from other projects in `vendor/`
and the fonts in `assets/fonts/` keep their own licences, and the templates in
`templates/` and `crates/sheet-view/templates/` are [CC0](templates/LICENSE).
