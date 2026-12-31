# SynckHub Folio

**Your whole office in one app.** Documents, sheets and presentations live in one file and share their numbers: change
a figure in the sheet, and the report and the slide change too.

![A document in Folio, with its printed pages beside it](docs/pictures/document.png)

[Download it for macOS or Windows](https://github.com/synckhub/folio/releases/latest). It is free, and needs no account.

- **Write a number once.** Names, dates and prices are fields, and a table of a sheet can stand in a document or on a
  slide. Change it in one place, and it changes everywhere.
- **Clauses that count themselves.** Move a paragraph, and the numbers and every reference to them follow.
- **Word, Excel and PowerPoint.** Open their files, and save yours as Word, Excel, PowerPoint or PDF.
- **See what changed.** Track changes, comment, and compare two versions.
- **Your own Claude or ChatGPT.** Ask it to change something. It suggests, and you decide.
- **Plain text inside.** A `.folio` file is [text that any program can read](docs/format/spec.md), so what you write
  never depends on Folio. People, scripts and AI agents can work on it with the `folio` command.

See more of it at [synckhub.com/folio](https://synckhub.com/folio/).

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
