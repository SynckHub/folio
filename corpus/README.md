# Real files

Files from Word, Excel and PowerPoint that other people made, to test that Folio opens them
as they are and writes them back. `script/corpus` runs all of them.

**This only grows.** Never delete a file or make it easier. A file that failed once stays, so
that it cannot fail again unseen. When a new kind of file gives trouble, add it.

| Folder | Files | From | Licence |
|---|---|---|---|
| `word/contracts` | 209 | [Open Agreements](https://github.com/open-agreements/open-agreements), Common Paper, Bonterms and Y Combinator; the name of each file starts with its source and licence | CC BY 4.0, CC0 1.0, CC BY-ND 4.0 |
| `word/apache-poi` | 131 | the test files of [Apache POI](https://github.com/apache/poi) | Apache-2.0 |
| `word/betteroffice`, `excel/betteroffice`, `powerpoint/betteroffice` | 12 | the test files of [BetterOffice](https://github.com/openooxml/betteroffice) | Apache-2.0 |
| `word/ours` | 7 | made for Folio: a contract, a letter with a letterhead, a CV, a form, a report, a manual, one from Google Docs | Apache-2.0 |
| `excel/models` | 9 | financial models on GitHub, listed in `sources.tsv` | MIT, Apache-2.0 |
| `local/*/govdocs1` | 415, on one computer | the Word, Excel and PowerPoint files of [Govdocs1](https://digitalcorpora.org/corpora/file-corpora/files/), collected from websites of the American government; each file can have an owner of its own | not in git |
| `local` | on one computer | what we may not publish, such as the templates of Word and models without a licence | not in git |

`refused.txt` lists the files that are broken on purpose or have a password. Folio says why it
does not open them.

To add files: put them in a folder with their source and licence here. A file without a licence
that lets us publish it goes to `local`, which git ignores. Nothing private of a user goes
anywhere in here.
