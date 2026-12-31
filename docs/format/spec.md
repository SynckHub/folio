# Folio file formats

This document defines Folio's two file formats:

- **Folio Text** (`.fdoc`), the text format of one document;
- the **folio package** (`.folio`), a ZIP file that holds one or more
  documents with their fields and pictures.

It is the complete definition. A reader of this document who has never seen
Folio's code can write a program that reads and writes Folio's files byte for
byte and shows them as Folio does. Where this document and Folio's behaviour
differ, that is a bug in one of them.

Folio Text is not Markdown. It keeps a few familiar Markdown spellings, but
its line model and many of its rules differ. Do not fill gaps in this
document from Markdown or CommonMark. [Appendix C](#appendix-c-what-folio-does-not-take-from-markdown)
lists the differences.

## Contents

1. [Scope and conformance](#1-scope-and-conformance)
2. [Files](#2-files)
3. [The package](#3-the-package)
4. [Folio Text](#4-folio-text)
5. [The tree and display contract](#5-the-tree-and-display-contract)
6. Appendices:
   [A. Grammar](#appendix-a-grammar),
   [B. Worked example](#appendix-b-worked-example),
   [C. What Folio does not take from Markdown](#appendix-c-what-folio-does-not-take-from-markdown),
   [D. Design decisions](#appendix-d-design-decisions),
   [E. Conformance corpus](#appendix-e-conformance-corpus),
   [F. Change log](#appendix-f-change-log)

## 1. Scope and conformance

### 1.1 Normative words

The key words MUST, MUST NOT, REQUIRED, SHALL, SHALL NOT, SHOULD, SHOULD NOT,
RECOMMENDED, NOT RECOMMENDED, MAY and OPTIONAL are to be interpreted as
described in BCP 14 (RFC 2119 and RFC 8174) when, and only when, they appear
in all capitals. Examples, notes and the appendices other than
[Appendix A](#appendix-a-grammar) are informative.

### 1.2 Conformance

This document defines three roles.

- A **reader** parses Folio Text into the tree of
  [section 5.1](#51-the-tree) and reads packages as section 3 describes. A
  conforming reader MUST produce, for every case in the
  [conformance corpus](#appendix-e-conformance-corpus), the tree that its
  `.tree` file records. It MUST refuse a package that breaks a rule this
  document calls a **package error**.
- A **writer** creates or changes files. A conforming writer MUST NOT change
  any byte that an edit does not intend to change. In particular, saving an
  unchanged document or package MUST reproduce its exact bytes. Section 3.10
  gives the rules for packages.
- A **displayer** shows, prints or exports documents. A conforming displayer
  MUST follow [sections 5.2 to 5.7](#52-hidden-and-visible-text). Typography
  (fonts, sizes, colours) is informative unless a rule says otherwise.

Every byte sequence that is valid UTF-8 is a valid Folio Text document.
Folio Text has no syntax errors: text that does not match a rule is
ordinary text.

### 1.3 Versions

The package carries a **format version**, the integer `version` in
`info.json` ([section 3.3](#33-infojson)). This document defines version
`1`. A reader MUST refuse a package whose format version it does not
support. The version changes only when a change would make a conforming
reader misread a file. Additions that older readers can safely ignore,
such as a new member in `info.json`, do not change it.

Folio Text has no version marker of its own. A `.fdoc` file inside a
package follows the Folio Text rules of the package's format version. A
standalone `.fdoc` file follows the rules of the newest version.

A folio that an earlier version of Folio saved opens in every later one. The
[change log](#appendix-f-change-log) has what each version added.

## 2. Files

### 2.1 Folio Text (`.fdoc`)

A `.fdoc` file holds one document in Folio Text
([section 4](#4-folio-text)). It is UTF-8 text with no other encoding
information. Inside a package it is a document entry. On its own it is a
**standalone document**: it has no fields file, so its fields stay unfilled
and it uses the default page setup ([section 5.6](#56-page-setup)).

### 2.2 Folio package (`.folio`)

A `.folio` file is a ZIP archive ([section 3](#3-the-package)). It holds one
or more documents, sheets and presentations, its settings, and optionally files of fields,
pictures and a tracked version.

### 2.3 Other files

Folio opens `.md` and `.txt` files as plain text. It does not read any Folio
Text syntax in them. Turning one into a folio is an explicit import.

### 2.4 Media types and platform registration

Folio has not registered or chosen a media type for either format; it
will choose them before its first release. A program that needs one today
SHOULD use `application/zip` for `.folio` and `text/plain; charset=utf-8`
for `.fdoc`.

On macOS, Folio's application bundle (`com.synckhub.folio`) declares these
types:

| Extension | Uniform Type Identifier | Conforms to | Folio's role |
|---|---|---|---|
| `.folio` | `com.synckhub.folio.archive` (exported) | `public.zip-archive`, `public.content` | Editor, owner |
| `.fdoc` | `com.synckhub.folio.text` (exported) | `public.utf8-plain-text` | none |
| `.fsheet` | `com.synckhub.folio.sheet` (exported) | `public.utf8-plain-text` | Editor, owner |
| `.fslides` | `com.synckhub.folio.slides` (exported) | `public.utf8-plain-text` | Editor, owner |
| `.txt` | `public.plain-text` | | Editor, alternate |
| `.md` | `net.daringfireball.markdown` | | Editor, alternate |

Folio opens a `.fdoc` file only as a document inside a folio, so it does
not claim a role for the type. Windows file registration will come with
the Windows build.

## 3. The package

### 3.1 ZIP container

A package is a ZIP file as defined by the PKWARE APPNOTE. These rules apply.

- Entries MUST be stored (method 0) or deflated (method 8). A reader MUST
  refuse any other method. Writers store every entry. So a small change
  changes few bytes for programs that compare files or keep versions of them.
- Entries MUST NOT be encrypted. Symbolic links are package errors.
- Two entries whose local data overlap are a package error.
- ZIP64 is allowed. Writers use it only when an entry's size requires it.
- Writers set every entry's modification time to the ZIP epoch,
  1980-01-01 00:00:00.
- Directory records are optional. Writers do not write them. A directory is
  implied by the entries below it.

A reader MUST refuse a package that exceeds any of these limits:

| Limit | Value |
|---|---|
| Entries, including implied directories | 8,192 |
| Archive file size | 512 MiB |
| Central directory size | 16 MiB |
| Total uncompressed size | 256 MiB |
| One entry, uncompressed | 128 MiB |
| `info.json`, `tracked/info.json` or `tracked/version.json` | 1 MiB |

### 3.2 Entry names

Entry names are UTF-8 paths relative to the package root, with `/` between
segments. Each of these is a package error:

- a name longer than 1,024 bytes, or with 32 or more segments;
- an empty segment, as from a leading `/` or `//`;
- a segment longer than 255 bytes, or ending in `.` or a space;
- an ASCII control character, or one of `<` `>` `:` `"` `|` `?` `*` `\`;
- a segment whose part before the first `.` is a reserved Windows device
  name, compared without case: `CON`, `PRN`, `AUX`, `NUL`, `CONIN$`,
  `CONOUT$`, `COM1` to `COM9`, `LPT1` to `LPT9`, and `COM`/`LPT` followed by
  `¹`, `²` or `³`;
- two names that are equal when compared without case (by Unicode lowercase
  then uppercase mapping);
- a name used both as a file and as a directory.

These rules keep every package extractable on macOS and Windows.

### 3.3 `info.json`

`info.json` is REQUIRED. It is a UTF-8 JSON object. Its `com.synckhub.folio` member
is an object with:

- `version`, REQUIRED: the format version, `1`;
- `parts`, REQUIRED: the nonempty, ordered list of what the folio holds
  ([section 3.4](#34-parts));
- `places`, OPTIONAL: where what is no part stands beside them
  ([section 3.4.1](#341-support));
- `description`, OPTIONAL: a string that describes the folio.

```json
{
  "com.synckhub.folio": {
    "version": 1,
    "parts": [
      {
        "id": "ea27cd098bf720871b4b085265e3a9bc",
        "file": "text.fdoc",
        "name": "Agreement"
      },
      {
        "id": "5b0e6a1f7c2d4e8f9a3b6c5d4e7f8a90",
        "file": "Completion.fsheet"
      }
    ]
  }
}
```

Other members of `info.json` and of `com.synckhub.folio` are allowed. Readers ignore
them and writers MUST keep them, in their original order. A missing or
unsupported version, a missing or empty list of parts, or an invalid entry
in it is a package error.

### 3.4 Parts

A **part** is a document, a sheet or a presentation, as the extension of its file says:

- `.fdoc`: a **document**, in Folio Text ([section 4](#4-folio-text));
- `.fsheet`: a **sheet**, as [`sheets.md`](sheets.md) defines it;
- `.fslides`: a **presentation**, as [`slides.md`](slides.md) defines it;
- any other: a part that this version does not know. A program lists it, does not
  show it, and keeps it.

Each entry in `parts` is an object with:

- `id`, REQUIRED: 32 lowercase hexadecimal digits. Writers make it from
  128 random bits.
- `file`, REQUIRED: the name of a top-level entry, with no `/`. It MUST be a
  valid entry name, and neither `info.json` nor `settings.json`.
- `name`, OPTIONAL: the displayed name. Without it, the file name without its
  extension is displayed.
- `landscape`, OPTIONAL, only for documents: `true` when the document prints on sideways pages.
  Writers leave it out when it is false.
- `paper` and `margins`, OPTIONAL, only for documents: those of its pages, written as in the
  settings of the [page setup](#56-page-setup), where they are not those of the folio. A value that
  is none of them counts as missing.
- `columns`, OPTIONAL, only for documents: `2` or `3` when its text stands in that many columns of
  the same width, 36 points apart. The text fills one from its top to its foot, then the next one
  beside it. Each has its own footnotes under it. A `[page break]` ends them all. A header, a footer
  and a cover have no columns. Writers leave it out for one column.
- `notes`, OPTIONAL, only for documents: `end` when its [footnotes](#445-footnotes) are printed
  after its text, as endnotes, and not on the page with their sentence. They keep their
  numbers. Writers leave it out otherwise.
- `cover`, OPTIONAL, only for documents: `top`, `middle` or `bottom` when the document is a
  cover, with its text at that height of the page
  ([section 5.6](#56-page-setup)). Writers leave it out otherwise.
- `contents`, OPTIONAL: `false` when the [table of contents](#57-table-of-contents) does not list
  the part. Writers leave it out when it is true.
- `print`, OPTIONAL: `false` when the part is not printed with the others. Writers leave it out
  when it is true.
- `support`, OPTIONAL: `true` when the part is in [Support](#341-support). Writers leave it out
  otherwise.

Readers ignore other members of an entry and writers keep them.

The list order is the order of the parts. Print, PDF and Word export take the
documents in it and start each one on a new page. With the setting `print`
([section 5.6](#56-page-setup)), print and PDF take the sheets and the presentations too, each in
its place, and the page numbers go on through them. What `output` says holds for all of them. A
presentation has a page for each slide that is not hidden.

Clause numbers and footnote numbers
continue from one document to the next ([section 5.3](#53-numbering)), also through one that is not
printed. In a Word file each document
is a section, and sections with other pages than those before them become documents. A document
that is not printed is not in the Word file either, and still counts for the numbers of the others.

Renaming or moving a part keeps its `id` and `file`. Duplicating one
creates a new `id` and a new file. A new folio contains one document,
`text.fdoc`, named `Document 1`.

A listed file that is missing is an error, and so is a document, a sheet or a
presentation that is not valid UTF-8. A top-level `.fdoc`, `.fsheet` or `.fslides`
entry that is not listed is a warning ([section 3.11](#311-errors-and-warnings)).

#### 3.4.1 Support

A folio has one place, **Support**, for what helps to make it and is not sent. Programs show it after
everything else, and closed until somebody opens it. It changes only where something is shown: files,
names, references, fields and formulas stay as they are, and every copy of the file has all of it.

The parts with `support` come after the others. A reader puts them there whatever the list says, and
a writer lists them so. A program that puts a part in Support sets its `print` and its `contents` to
`false`, and to `true` when it takes it out. Somebody can then print one in Support with the others. A
document that is in Support and not printed with the others can be printed on its own, with the numbers that it has
in the folio.

The files of fields, the assets and the settings have their places in the member `places` of
`com.synckhub.folio`. It is an object. The name of a member is that of a file of fields, `assets/` for
all the assets, or `settings.json`, and its value is `"main"` or `"support"`:

```json
"places": {
  "fields/price.json": "main",
  "settings.json": "main",
  "fields/parties.json": "support",
  "assets/": "support"
}
```

In each of the two they are shown after the parts, in the order of the members. A file of
fields that is not there is in `main` after those that are, by its name. `assets/` and `settings.json`
are in `support`, at its end. A value that is neither counts as missing. Writers take out a file that is gone, and
one that gets another name keeps its place.

### 3.5 Settings and fields

`settings.json` is REQUIRED. It is a UTF-8 JSON object whose members are the
**settings** of the folio: its paper, its fonts, its language and the others of
[section 3.6](#36-settings). That of a new folio is `{}` followed by a line feed.

The **fields** are the values that the documents, sheets and presentations of the
folio share. They are in **files of fields**, `fields/<name>.json`, and a folio has
any number of them, one for each subject: `fields/price.json`, `fields/parties.json`.
Each is a UTF-8 JSON object whose members are its fields. The name of such a file is a
lowercase ASCII letter followed by lowercase ASCII letters, digits or `_`. It is all
that says which file it is: it has no identifier and is not in the list of parts.
Programs show the files in the order of their [places](#341-support). Other entries under `fields/` are
not files of fields; a writer keeps them.

#### Field names

A name is one or more segments separated by `.`. Each segment starts
with a lowercase ASCII letter and continues with lowercase ASCII letters,
digits or `_`.

**The name of a field starts with its file.** The member `total` of
`fields/price.json` is the field `price.total`, everywhere: in `{{price.total}}`,
in a formula and in a message. There is no shorter form. A name with one
segment is always a setting.

A dotted prefix groups fields for display: `parties.buyer.name` is the member `buyer.name`
of `fields/parties.json`, in the group `buyer`. A group has no entry of its own.

A key that is not a valid name is an error reported by the checker; it is not a package
error. Readers ignore a member of `settings.json` that they do not know, and writers keep it.

#### Field values

The value of each member, of the settings and of the fields, has one of these forms.
Settings are texts.

| JSON value | Type | Filled when |
|---|---|---|
| a string | text | the string is not empty |
| `{"type": "number", "value": "…"}` | number | `value` is present |
| `{"type": "money", "currency": "…", "value": "…"}` | money | `value` is present |
| `{"type": "percent", "value": "…"}` | percent | `value` is present |
| `{"type": "date", "value": "…"}` | date | `value` is present |
| `{"type": "time", "value": "…"}` | time | `value` is present |
| `{"type": "yesno", "value": true}` | yes/no | `value` is present |
| `{"type": "choice", "choices": ["…"], "value": "…"}` | choice | `value` is present |

`fields/sale.json`:

```json
{
  "company.name": "Alder Basin Instruments Ltd",
  "company.number": "00000000",
  "shares": { "type": "number", "value": "600" },
  "price": { "type": "money", "currency": "GBP", "value": "450000.00" },
  "date": { "type": "date", "value": "2027-04-15" },
  "consent_required": { "type": "yesno", "value": true },
  "long_stop_date": { "type": "date" }
}
```

A field that is absent, an empty string, or a typed field without `value`
is **unfilled**. The stored values follow these rules.

- A **number** is a JSON string: an optional `-`, one or more ASCII digits,
  and optionally `.` followed by one or more digits. The integer part has no
  leading zero unless it is `0`. Negative zero is written `0`. Trailing
  fraction zeroes are kept as written: `1.50` and `1.5` are different stored
  values.
- A **money** amount uses the number syntax with exactly as many fraction
  digits as the currency's minor unit, and no `.` when that is zero.
  `currency` is a current ISO 4217 code with a defined minor unit, as
  published in SIX List One of 17 September 2026.
- A **date** is a JSON string `YYYY-MM-DD` naming a valid Gregorian date from
  year 0001 to 9999.
- A **percent** uses the number syntax for the number that it is: `"0.075"` is 7.5%.
- A **time** is a JSON string `HH:MM` or `HH:MM:SS` of a day of 24 hours. The seconds are left out
  when they are zero.
- A **yes/no** value is a JSON boolean.
- A **choice** is one of the strings in `choices`, which has at least one. None is empty, has a space
  at an end or is there twice.

`null` is never a valid value. Each of these is a package error: invalid
JSON, a duplicate key, a value that is not a string or object, an unknown
`type`, an unknown member in a typed object, a stored value that breaks the
rules above, a missing or unknown currency, a currency on another type
than money, and `choices` on another type than choice.

#### Values from a sheet

A field of any type MAY have a `from` member beside `value`: a string that
names the place in a [sheet](sheets.md) of the folio that the value comes from,
its **source**. A text field with a source is an object of the type `text`:

```json
{
  "price": {
    "type": "money",
    "currency": "GBP",
    "from": "Calculation!Price",
    "value": "450000.00"
  },
  "buyer.name": { "type": "text", "from": "Terms!Buyer", "value": "Acme Ltd" },
  "completion_date": { "type": "date", "from": "Terms!B7" }
}
```

`value` holds what the place gave the last time, by the rules of its type, and
is what the field displays: a reader needs no sheet to show, print or export
it. Without `value`, or with a `value` of type `text` that is empty, the field
is unfilled.

A source is a cell of a grid, a table or a report, `Calculation!B7`, a name of
a grid that stands for one cell, `Calculation!Price`, or a column of a table
that has one record, `Deal[Price]`. All are written as in a
[formula of a sheet](sheets.md#5-formulas): `'Two words'!B7`. A source that is
not there is no error of the package. The field keeps its value.

A program that changes the sheets SHOULD keep each source, also those of
[tables](#436-tables), pointing at the same cells when they move or when a
section, a name or a column gets another name. When it deletes the cells of a
source it SHOULD write `#REF!` after it, `Calculation!B7#REF!`, which is never
there, so that the source does not come to mean other cells.

It also SHOULD give each field and table what its source has now, in the same
write as the sheets, so that the documents never print old values. The `folio`
command does so with each edit.

An empty `from`, a `from` beside `formula`, and an object of the type `text`
without `from` are package errors.

The value that a cell gives depends on the type of the field, never on the
number format of the cell:

| Type | Cell | Value |
|---|---|---|
| number | a number | the number, with the 15 significant decimal digits that a sheet keeps |
| money | a number | that number, rounded once to the minor unit of the currency, half away from zero |
| date | a number that is a day from 1 March 1900 on | that day, without its time |
| percent | a number | the number |
| time | a number of zero or more | its part of a day |
| yes/no | `TRUE` or `FALSE` | the same |
| choice | what shows one of its choices | that choice |
| text | anything | the text that the cell shows |

A cell that is gone, is empty, has an error or holds something else gives
nothing. Then the field keeps the value that it has, and a program that can
read sheets SHOULD report it.

#### Calculated fields

A number, money, percent or date field MAY have a `formula` member, a string holding
an [expression](#45-formulas), in place of `value`:

```json
{
  "payment": {
    "type": "money",
    "currency": "GBP",
    "formula": "price.per_share * sale.shares"
  }
}
```

A formula names every field in full, also those of its own file.

An object with both `value` and `formula`, or a `formula` on a field
of another type, is a package error. A formula can use a field with a
[source](#values-from-a-sheet) as any other. The result is calculated when needed and
is never stored. It MUST have the field's type and, for money, its currency;
otherwise evaluating it is a formula error. A document refers to a
calculated field with the same `{{name}}` syntax as any other field.

#### Calculations with inputs

A calculated field MAY have an `inputs` member, an object that names what the calculation is
given each time that it is used, with the type of each:

```json
{
  "penalty": {
    "type": "money",
    "currency": "GBP",
    "inputs": { "days": "number", "amount": "money" },
    "formula": "days * amount * 0.001"
  }
}
```

In `fields/price.json` it is used as `price.penalty(30, price.total)`, in a [formula](#45-formulas) of a
document, in that of another field and in one of a [sheet](sheets.md#5-formulas). What stands in the
brackets goes to the inputs in their order.

- The name of an input is that of a field without a dot. In the formula it stands for what was given, also
  where a setting has that name.
- The types of inputs are `number`, `money`, `percent` and `date`. `money` takes an amount in any currency,
  and a percent is a number.
- The formula can use fields and other calculations. The result has the type of the field.
- It has no value of its own: `{{price.penalty}}` is a formula error.

`inputs` without `formula`, an object without members, a name that is there twice or cannot be one, and
another type are package errors.

#### Writing settings and fields

A writer MUST keep the bytes of each file whose values did not change, and MUST keep
the order of its members. Changing an existing value replaces only the
bytes of that value. Changing an existing formula, without changing the
field's type, replaces only the bytes of the formula string. In a field with a
source, changing only `value`, where there is one, replaces only the bytes of
its JSON value, and changing only `from` replaces only the bytes of that
string. Any other change MAY rewrite the file. A rewritten file uses two-space indentation,
`": "` after keys, one member per line, and a final line feed, as in the
examples above.

### 3.6 Settings

These members of `settings.json` set up the folio and its printed pages. They are its house
style, so a template carries its look in them:

- `title`: the title of exported PDF and Word files;
- `output`: what the folio comes out as. Other forms than paper and a screen can come later, and a
  reader takes one that it does not know as paper;
- `paper`: the name of a paper, or its width and height. Folio's New command
  records the paper of the user's region, so that the folio prints the same on
  every machine;
- `margins`: the room at the edges of the page;
- `sides`: whether the sheets are printed on one side or on both;
- `font`, `font_size`, `font_color`, `line_spacing` and `paragraph_spacing`: how the
  text looks;
- `heading_font` and `heading_color`: how the headings differ from it, and `heading_1` to
  `heading_6`: how those of one level do;
- `list_spacing`: the room between the items of a list;
- `numbering`: the pattern of automatic clause numbers;
- `header`, `footer` and `watermark`: what every page shows besides the text.

[Section 5.6](#56-page-setup) gives their effect, and
[section 5.3](#53-numbering) that of `numbering`. A Word import writes these
settings into the new folio.

### 3.7 `assets/`

Pictures and other files that documents refer to live under `assets/`. A
figure ([section 4.3.7](#437-figures)) refers to one by its entry name, such
as `assets/schedule.png`. Folio displays PNG, JPEG, GIF and WebP pictures.
The format does not restrict the type of an asset.

### 3.8 `tracked/`

A folio MAY keep one earlier version of itself, the **baseline**, used to
show changes. It lives under `tracked/`:

- `tracked/version.json`: an object with `label` (string), `created` (an RFC
  3339 timestamp), `source` and `shared_assets` (a list of asset
  entry names). `source` is `"tracking"` for the folio as it was when tracking
  was turned on, and `"word"` for a Word file before its tracked changes;
- `tracked/info.json`, `tracked/settings.json` and `tracked/fields/<name>.json`: the
  baseline's list of parts, settings and files of fields;
- `tracked/<file>`: each baseline document, under its file name;
- `tracked/assets/…`: baseline assets whose bytes differ from the live ones;
- `tracked/authors.json`: OPTIONAL, who made each change, and when.

An asset named in `shared_assets` is read from the live `assets/` entry,
because its bytes are the same in both versions. When the live asset
changes, a writer first copies the baseline bytes to `tracked/assets/` and
removes the name from `shared_assets`.

The changes themselves are never stored: they are what differs between the
baseline and the live text. `tracked/authors.json` only says who made them. It
is an object with `documents`, by the identifier of the document. Each has
`added`, about the live text, and `removed`, about the baseline text; one
without spans is left out. Both have the `length` of the whole text in bytes
and `spans`, in order and without overlaps. A span is a place that somebody
added or took out: the half-open range `start` to `end` in UTF-8 byte offsets,
the `author`, the `time` as an RFC 3339 timestamp, and a `check`. For "The
seller pays the fee." that became "The buyer pays the fee.", each with an LF:

```json
{
  "documents": {
    "0198c4e2-6f3b-7a51-9d28-4e7b1c0a5f36": {
      "added": {
        "length": 24,
        "spans": [
          {
            "start": 4,
            "end": 9,
            "author": "Ana",
            "time": "2026-12-25T10:00:00Z",
            "check": "a888cee4"
          }
        ]
      },
      "removed": {
        "length": 25,
        "spans": [
          {
            "start": 4,
            "end": 10,
            "author": "Ana",
            "time": "2026-12-25T10:00:00Z",
            "check": "f8e1e3a2"
          }
        ]
      }
    }
  }
}
```

The `check` is the CRC-32 of the bytes of the span with up to 32 bytes before
and 32 after it, in eight lowercase hexadecimal digits. A reader uses a span
only where the check is right: at its offsets, or as far from the end of the
text as `length` says that it was. It leaves out any other span, and then
nobody is known for that change. A program that does not know who changed
something gives it no name. An entry that is malformed, or that is about other
texts, never stops a folio from opening.

A writer that knows who edits a text moves the spans with each edit:

- What a person writes is a span of `added`, and what a person takes out of the
  baseline text is a span of `removed`.
- What somebody added and is taken out again leaves no span, and neither does
  a word that is taken out and written again.
- When a change is accepted, the baseline text has it too, and its spans go.
  When it is rejected, they go with it.
- Neighbouring spans by one author at most a minute apart become one, with the
  later time.

A folio without a baseline has no `tracked/authors.json`.

### 3.9 `comments/`

A folio MAY store one UTF-8 JSON entry `comments/<id>.json` for each part,
keyed by its stable identifier from section 3.4. That of a sheet, and its
entries under `results/` and `answers/`, are defined in
[`sheets.md`](sheets.md); the rest of this section is about documents. The entry is a
versionless object with a REQUIRED `threads` array. Readers ignore unknown
members. A missing entry means no threads.

Each thread has an `id`, an `anchor`, the booleans `shared` and `resolved`,
and a nonempty `comments` array. The first comment starts the thread. Later
comments are replies in order. Each comment has an `id`, an `author` string,
an RFC 3339 `created` timestamp and a plain `text` string. Thread and comment
identifiers are unique within the entry and use the same encoding and
generation as document identifiers.

The anchor records a half-open range as UTF-8 byte offsets from the start
of the source, which has LF only ([section 4.1](#41-encoding-and-lines)). Its `quote`
is the source within that range. Its `prefix` and `suffix` store up to 32
Unicode scalar values immediately before and after the range. If the quote
no longer matches at the stored offsets, find exact occurrences and prefer
the one with the most matching adjacent context, then the one nearest the
old start, then the earlier occurrence. For a point anchor both contexts
must match. Keep unmatched anchors as detached threads.
If somebody replaced the words of a comment, `replaced` is the anchor that it had before,
so that the comment goes back to them when they come back, as after an undo.

```json comments.json
{
  "threads": [
    {
      "id": "fd597a1c0c4845ae9f1f0302fd978070",
      "anchor": {"start": 4, "end": 7, "quote": "fee", "prefix": "The ", "suffix": " is due."},
      "shared": false,
      "resolved": false,
      "comments": [
        {
          "id": "35a0b38c6e4c4ebe9f838c9cb7f24c1c",
          "author": "Alex",
          "created": "2026-12-02T09:30:00Z",
          "text": "Confirm the amount."
        }
      ]
    }
  ]
}
```

Saving replaces the sidecar atomically with the document. An unchanged
sidecar keeps its original bytes. Deleting a document removes its sidecar.
Duplicating a document copies its sidecar with fresh thread and comment
identifiers. Word export includes placed Shared, unresolved threads. Print
and PDF exclude comments.

### 3.10 Writing a package

A writer writes entries in this order:

1. `info.json`;
2. the files of the parts, in list order;
3. `settings.json`;
4. the files of fields and any other entries outside `assets/` and `tracked/`, in byte order of
   their names;
5. `assets/` entries, in byte order of their names;
6. `tracked/` entries, in byte order of their names.

A writer keeps every entry it does not understand. An edit changes only the
entries it intends to change and keeps the bytes of all others. A writer
rewrites `info.json` only when the list of parts changes; it then uses
two-space indentation and a final line feed, as in
[section 3.3](#33-infojson). A save replaces the whole file atomically, so
that a failed save leaves the previous file intact.

### 3.11 Errors and warnings

A **package error** makes the package unreadable. A reader MUST refuse to
open such a package and SHOULD say which rule it breaks. The package errors
are the violations of sections 3.1 to 3.5 that this document names as such.

A **checker** reports problems in a readable package without refusing it.
Errors block nothing but SHOULD be shown before printing or sending:

| Problem | Kind |
|---|---|
| A listed part is missing, or a document or sheet is not UTF-8 | error |
| Two parts share an `id`, or a `file` (compared without case) | error |
| A figure refers to an asset that is missing or unreadable | error |
| A field key is not a valid field name | error |
| A document refers to an unfilled field | error |
| A formula or calculated field is unfilled | error |
| A formula or calculated field has a formula error | error |
| A cross-reference names a label that no document defines | error |
| Two blocks in the folio define the same label | error |
| A field or a table does not show what its source in a sheet has now | error |
| The source of a field or a table cannot be read | error |
| A top-level `.fdoc`, `.fsheet` or `.fslides` entry is not in the list of parts | **warning** |
| An entry under `comments/` has an invalid name or malformed content | error |
| A well-formed comments entry refers to an unlisted part | **warning** |
| `tracked/authors.json` is malformed | error |
| A name in `tracked/authors.json` has no place in the texts | **warning** |
| A part, or one of the baseline, has CRLF or a byte order mark | **warning** |

Positions in the checker's reports are one-based physical lines and
one-based columns counted in Unicode scalar values, not counting an initial
byte order mark. A checker that does not read sheets leaves out the two
problems of sources.

### 3.12 Repairing a damaged package

A program MAY make a new package of what a damaged one still has. It MUST NOT
change the damaged file, and MUST say what is not as it was. Folio does it so:

- It looks for the entries by their own headers, also without the ZIP's list of
  them, and takes the bytes that are there. An entry with one wrong bit gets it
  back from its checksum. Of two entries with one name, the first is kept.
- Bytes of a document, a sheet or a presentation that are not UTF-8 become
  U+FFFD.
- It takes from a broken `info.json` the parts that it still names, and lists
  every other document, sheet and presentation of the package after them. A listed part
  without its file leaves the list.
- It takes from a broken `settings.json` or file of fields every member that is whole.
- It keeps every other entry as it is, except damaged entries under
  `results/`, which are worked out again.

A package of a newer format version is not damaged, and is refused.

## 4. Folio Text

### 4.1 Encoding and lines

Folio Text is UTF-8. The tree describes the source with half-open byte
ranges. For example, `# Café` followed by LF is a `Heading(1)` at `0..8`,
with a marker at `0..2`, text at `2..7` and a terminator at `7..8`.
Combining marks, right-to-left text and emoji keep their original code
points. Examples in this section write a physical line break inside a
quoted string as `\n` or `\r\n`.

A line whose first letter with a direction is of a script read from right to
left, such as Arabic or Hebrew, is read from right to left. So is the text of a
cell. It starts on the right, and its indents count from there, unless it says
another alignment.

A line ends at LF, at CRLF, or at the end of the file. A CR immediately
before LF belongs to that line ending. A bare CR is content. A single
initial U+FEFF byte order mark is a `Bom` node, and the first line starts
after it. A later U+FEFF is content. An empty file has an empty root. A
final line ending belongs to the final line. Mixed LF and CRLF are kept
exactly as written.

**In a folio, lines end with LF only.** The parts of a package, and those of
its baseline, have no CR immediately before an LF and no byte order mark at
their start. CRLF and byte order marks are for files outside a folio. A
reader that finds them in a package takes them out when it opens it: every CR
immediately before an LF, and U+FEFF at the start. It moves the anchors of
comments ([section 3.9](#39-comments)) by what it took out before them, so they
stay on their words. The file keeps its bytes until something else in it
changes, and then all its parts are written in this way. For example,
`"a\r\nfee"` with a comment on `fee` at 3 to 6 is written as `"a\nfee"` with
the comment at 2 to 5.

A line made of zero or more ASCII spaces and tabs is **blank**. Adjacent
blank lines form one `Blank` node. **Indentation** counts a space as one
column and a tab as the distance to the next multiple of four. Leading
indentation is structural. Block rules read from the first byte after the
indentation, except the exact-line rules of
[section 4.3.8](#438-page-breaks-lines-and-contents).

For example, a BOM followed by `"a\r\n"` yields `Bom(0..3)` and
`Paragraph(3..6)`. `"a\r\nb\n\n"` yields `Paragraph(0..3)`,
`Paragraph(3..5)` and `Blank(5..6)`.

### 4.2 A line is a line

Every physical line ending ends a line of the document. Text on one line
never joins the text of the next. Each nonblank line is its own block, and
each blank line is an empty line that the reader sees and that prints.
There are no soft breaks, no lazy continuation lines and no hard-break
syntax. The only lines that are not blocks of their own are the inside of a
code fence ([section 4.3.5](#435-code-fences)).

Containers (clauses, bullets and quotes) decide which
following lines belong to them. Each line they own is still its own child
block.

### 4.3 Blocks

#### 4.3.1 Headings

A heading starts with one to six `#` characters and one ASCII space. The
rest of the line is its text, including any closing `#` characters. A
marker followed by a space and nothing else is an empty heading.
`####### Payment` and `#Payment` are prose. A line of `=` or `-` under text
is ordinary prose.

For example, `## Payment {#pay}` is a `Heading(2)` with text `Payment` and
a `Label` `pay`. A numbered heading affects how numbers are counted
([section 5.3](#53-numbering)), and not how blocks nest.

#### 4.3.2 Paragraphs

A paragraph is one nonblank line that starts no other block in its
container. Trailing spaces and a trailing backslash are text. Long lines
wrap when displayed.

#### 4.3.3 Bullets and clauses

`- ` (a hyphen and one ASCII space) starts a `Bullet`. No other character
starts a bullet: `* ` and `+ ` are prose.

The first text position of a line, a heading or a bullet MAY hold a
**clause number** followed by one ASCII space:

- a **decimal** number: ASCII digit groups separated by `.`, with at least
  one `.`, and optionally a final `.` (`1.`, `4.2`, `04.2.`);
- a **parenthesized** number: one to four ASCII letters or digits in
  parentheses (`(a)`, `(iv)`, `(2b)`);
- an **automatic** number: `#.`.

A line whose prose starts with a clause number is a `Clause`. A heading or
bullet that starts with one keeps its kind and has a `LiteralNumber` or
`AutomaticNumber` child. A backslash before a clause number (`\1. text`) is
a `ClauseEscape`: the line is a paragraph, and the backslash is hidden when
displayed.

```folio
4.2 Payment
    (a) Deadline
## 04.2. Heading
- #. Automatic item
\1. Ordinary prose
```

The first `Clause` has the literal number `4.2` and a child `Clause` with
the literal number `(a)`. The heading has the number `04.2.`, the bullet has
an automatic number, and the last line is a paragraph that displays as
`1. Ordinary prose`.

**Items.** Bullets and clauses are **items**. An item has one lead line and
MAY own child blocks. Its **content column** is the column right after its
marker and the space that follows it; for a numbered bullet, after both
markers and their spaces. A following line belongs to the item when its
indentation reaches the content column. Each owned line is its own child
block, and an ordinary owned line is a child `Paragraph`. A line that does
not reach the content column ends every item whose column it fails to
reach. A blank line ends all open items, except inside a code fence that
has already started.

```folio
- Parent
  First child paragraph
  - Child bullet
    Nested paragraph
 Next paragraph
```

This yields one root `Bullet` with a child `Paragraph` and a child
`Bullet`. The child bullet owns its own paragraph. The last line is a root
`Paragraph`. A tab before `- Child bullet` would put it at column four,
which also reaches the parent's column two.

#### 4.3.4 Quotes

Consecutive lines that start with `> ` form a `Quote`, with one `Paragraph`
child per line. Each child includes its two-byte marker as markup. A line
without the marker, or one that falls short of the enclosing item's
content column, ends the quote. A second `> ` on the same line is quote
text.

#### 4.3.5 Code fences

A line that starts with three or more backticks opens a `CodeFence`. The
rest of that line, without surrounding spaces and tabs, is the `CodeInfo`.
A closing line has at least as many backticks as the opener, followed only
by spaces or tabs. The lines in between are `CodeText`, kept as written. A
fence at the root without a closer ends at the end of the file. Inside an
item, it also ends before the first nonblank line that falls short of the
item's content column.

`````folio
````txt
```
**literal**
````
`````

The first and the last line are the edges of the code on the page, as those of a
[box](#4312-boxes) are: each has its number, and the light grey behind the code starts and ends in
the middle of it.

This yields one fence with information `txt`, the literal content
`"```\n**literal**\n"` and a four-backtick closer.

#### 4.3.6 Tables

A line whose first character after indentation is an unescaped `|`, and
which has at least one cell, is a table row. Prose that has a pipe
elsewhere stays prose. `\|` at the start of a line is a literal pipe.
Consecutive rows in the same container form one `Table`. A blank line, a
line outside the container, another block, or a line that is not a row
ends it.

Each `|` starts a cell. The trailing `|` is optional. A lone `|` has no
cell. Two adjacent pipes enclose an empty cell. Spaces and tabs around a
cell's content are markup. Rows keep all the cells they have, and rows MAY
have different numbers of cells.

A cell whose opening `|` is immediately followed by `=` is a **header
cell**. The `=` and the spaces after it are markup. `\=` at the start of a
cell is a literal equals sign. Any row can hold header cells. A row whose
cells are all header cells is a `HeaderRow`; any other row is a `Row`.

Any cell MAY end in an [attribute group](#4310-attributes) that holds
`width=N%`, `align=center` or `align=right`, or both. These speak for the
whole column: the first cell in the column with an alignment sets it, and the
first with a width sets that. Writers put both in the column's first header
cell or, without one, in its first cell. A column that nothing aligns is
aligned left.

Any other cell of the column, and a cell across several columns, MAY say another `align`, which
is its own. The group of a row MAY say one for all its cells that say none themselves, also
for the one that speaks for its column.

A width is a percentage of the room for the table: the width of the text, less
the table's indentation. A column without one is fitted to its content, in the
room the others leave. A printed table that is too wide is made narrower, each
column in proportion.

```folio
|= Clause {width=15%} |= Party |= Due {align=center} |= Cost {width=20% align=right} |
| 4.2 | A\|B | **Friday** | 100 |
```

This is a `Table` with a `HeaderRow` of four `HeaderCell` nodes and a `Row`
of four `Cell` nodes. An escaped pipe stays in its cell, also inside a code
span. A `|` inside an inline formula separates the expression from its
format and stays in the cell. Each cell's content is a separate inline
region.

**The look of a cell and of a row.** The group can also hold a look, which is of that
cell alone. A group after the last `|` of a row, with nothing after it, is the look of all
the cells of the row. What a cell says goes before what its row says, for each token and
each side:

| Token | Meaning |
|---|---|
| `fill=C` | the colour behind the cell |
| `color=C` | the colour of its text |
| `bold=no` | the text of a header cell is not bold. Words of any other cell are bold by their marks, as in a line |
| `border=L` | the line at its four sides |
| `top=L`, `right=L`, `bottom=L`, `left=L` | the line at one side, which goes before `border` |

`C` and `L` are a colour and a line as in [section 4.3.9](#4310-attributes). `none` for any of
them takes away what the row says. The accent is that of the presentation, and `#1f4e79` in a
document. Writers put in the row what all its cells have.

Where nothing is said, a cell looks as its table does. Text on a dark `fill` is white unless
`color` says something else. What stands between two cells is what the cell on the right or
below says of it, or else what the other one says. A joined cell has one look, around all of
it.

```folio
|= Item |= 2026 {align=right} | {fill=accent-dark}
| Net debt | 640 {color=red} |
| Total | 1,240 | {top=thin bottom=double fill=accent-10}
```

**The look of the whole table.** The group of the first cell of a table, the first one of its
first row, MAY also hold:

| Token | Meaning |
|---|---|
| `lines=all`, `lines=rows`, `lines=none` | the lines that a table has where nothing is said of one: around every cell, only between the rows, or none. Without it they are all there. A line MAY follow, after one space, which is how they look: `lines="all thin grey"` |
| `size=N`, `font=F` | the size and the font of the text of the table |
| `padding=N`, `padding=N,M` | the room between the edge of a cell and its text, in points from 0 to 72: above and below, and at the sides. With one number both are that |

A header cell has a light grey behind it, and none with `fill=none` or in a table with `lines=none`
or `lines=rows`.
A row can also say `height=N`, how high it is at least, in centimetres from 0.1 to 50. A cell or a
row can say `vertical=top`, `vertical=middle` or `vertical=bottom`, where the text stands in a cell
that is higher. A table whose columns all have a width that together is less than 100% is as wide
as they are. It stands at the left, in the middle with `place=center` in the first cell, or at the
right with `place=right`.

```folio
|= Fee {lines=rows padding=6,4 width=30%} |= Amount {width=30% align=right} |
| Entry | £500 | {height=1.2 vertical=middle}
```

**A table from a sheet.** The group of the first cell of a table, the first one
of its first row, MAY also hold `from=S`, the **source** of the table: the
place in a [sheet](sheets.md) of the folio that its cells come from. In any
other cell the token means nothing. It says nothing about the column.

```folio
|= Date {from=Payments} |= Amount {align=right width=20%} |
| 1 March 2027 | £150,000 |
```

The source is a whole section, `from=Payments`, or cells of one,
`from=Terms!A1:C8`, `from=Payments[Total]` or a name that stands for them. A
name with a space stands in quotes, `from="Open by client"`, and with cells it
is written as in a [formula of a sheet](sheets.md#5-formulas):
`from="'Open by client'!A1:B9"`.

The cells are Folio Text as in any table: they are what the source showed the
last time, and a reader needs no sheet to show, print or export them. The group
is hidden where the table prints, and Rich Text shows the name of the source as a
tag. A source that is not there is no error. The table stays as it is.

A program that writes the cells anew puts in each the text that the cell of the
source shows, with its number format, and escapes what would be syntax. A new
line in it is a line of the cell. It keeps the source, and the attributes of each
column by its place, and changes only the rows that show something else. Rows and
columns that the sheet hides are left out, and so are empty ones at the end
of a whole grid. A source that has an error in a cell, or nothing in any, gives
nothing, as one that is not there.

**Joined cells.** A cell that holds only `<`, right after its `|`, is
joined to the cell on its left: a `JoinedLeft`. A cell that holds only `^`,
right after its `|`, is joined to the cell above: a `JoinedAbove`. Spaces
after the mark are markup. The place in the grid stays, so a row reads like
its table, and every row keeps its columns:

```folio
|= Cover terms {align=center} |< |< |
|= Party |= Role |= Notice to |
| Acme Inc. | Buyer | legal@acme.example |
|^ | Guarantor |^ |
```

The title covers three columns. `Acme Inc.` and the address cover two rows.

A joined area is always a rectangle. A `<` in the first cell of a row is
text. A `^` is text unless the row above has a cell that starts in the same
column and covers as many columns. To join a cell that is wide, the row
below writes `^` and then the same number of `<`. `| < |`, `| ^ |`, `|\< |`
and `|\^ |` are text. A joined place does not count when a row is tested for
being a `HeaderRow`, but a row of joined places alone is a `Row`. A cell that
covers several columns sets its own alignment only, not that of a column, and a
width there has no effect.

**Lines in a cell.** A `\` that stands alone, with a space or tab on each
side, is a `LineBreak`: what follows starts a new line in the same cell. The
`|` before the cell counts as a space. The node holds the spaces around the
`\`. Two breaks in a row make an empty line. Styling can run across a break.
Inside a code span and a formula, and outside tables, such a `\` is text.
`\\` is a literal backslash.

```folio
|= Buyer |= Seller |
| Acme Inc. \ By: ________ \ Name: Ann Lee | Beta LLC \ By: ________ \ \ *Director* |
```

#### 4.3.7 Figures

A paragraph that consists entirely of `![alt](path "caption")` is a
`Figure`. An [attribute group](#4310-attributes) MAY follow the closing
parenthesis after one ASCII space. The caption is optional and uses the
link title syntax ([section 4.4.2](#442-links-and-cross-references)). `Alt`
and `Caption` hold literal text, with punctuation escapes. `Target` keeps
the path as written. The same form among other words is a
[picture in a line](#448-pictures-in-a-line).

```folio
![Payment schedule](assets/schedule.png "Schedule A") {width=60% align=center #schedule}
```

This yields a `Figure` with the alt text `Payment schedule`, the target
`assets/schedule.png` and the caption `Schedule A`. The picture is centred,
60% of the text width wide, and carries the label `schedule`. A picture
keeps its aspect ratio. Without `width`, it uses its natural size, capped at
the text width. The default alignment is left.

#### 4.3.8 Page breaks, lines and contents

`[page break]` is a `PageBreak`. `[line]` is a `HorizontalLine`, a rule
across the text width, or [another line](#439-headers-footers-and-what-stands-apart) when a group
follows it. At the root, each MUST be the whole line before its
line ending. Inside an item, each follows the indentation. Trailing
whitespace or any other spelling makes the line prose. `---` is prose.

```folio
Before
[page break]
[line]
After
```

This yields `Paragraph`, `PageBreak`, `HorizontalLine`, `Paragraph`.

The pages after it are as those before it. Pages with another paper, other margins or another
[header or footer](#439-headers-footers-and-what-stands-apart) are another document of the folio
([section 3.4](#34-parts)).

`[contents]` is a `Contents`, the place of the table of contents. It is only
recognized at the root, alone or with an [attribute group](#4310-attributes).
[Section 5.7](#57-table-of-contents) says what it lists. Its group can have:

- `levels=1`, `levels=2` or `levels=3`: how many levels it lists. Without it, three;
- `only=documents`: it lists no sheets and no presentations.

```folio
# Agreement
[contents]
#. Sale
   #. The Seller sells the Shares.
#. This clause is a sentence, not a title.

# Schedule
## Part A
```

```folio
[contents] {levels=2 only=documents}
# Agreement
```

#### 4.3.9 Headers, footers and what stands apart

Three lines hold others, which stand below them with two or more spaces before them, as in an
item whose content column is 2. Blank lines are part of what one at the root holds when
the next line that is not blank also is.

`[header]` is a `Header` and `[footer]` a `Footer`: what stands at the top, or at the foot, of the
pages. Each is recognized only at the root, alone or with an [attribute group](#4310-attributes).
What it holds is Folio Text, with all that a page can have: pictures, tables, lines and looks.
`{{page}}` and `{{pages}}` in it are the number of the page and how many there are.

```folio
[header] {pages=first}
  ![Alder Basin](assets/logo.png) {width=20%}
  Alder Basin Instruments Ltd {color=grey size=9 bottom="thin accent"}
[header]
  Agreement	Page {{page}} of {{pages}} {tabs="16 right"}
[footer]
Dear Ms Smith,
```

- A header is for all the pages of its document, and SHOULD stand before its text. The documents
  after it have it too, until one has its own.
- `pages=first` is only for the first page of its document, and `pages=even` only for the pages
  with an even number. Where none of these stands, the one without `pages` does.
- A document that says a header for its pages, or for the even ones, has none of those before it.
  Of two for the same pages the first one counts.
- One that holds nothing leaves its place empty.
- Where none of these is for a page, the setting `header` of the [page setup](#56-page-setup) is
  there: one line for the whole folio.
- The same holds for footers.
- [Section 5.6](#56-page-setup) says where on the page they stand.

`[text]` with an attribute group that has an `at` is a `TextBox`: lines that stand at a place of the
page, in a box or a shape. Without one it is ordinary text, a blank to fill in. Lines of the text in
a box are [another thing](#4312-boxes). `[line]`
([section 4.3.8](#438-page-breaks-lines-and-contents)) and a [figure](#437-figures) MAY have the
same group. Those stand in the text, one below the other, or, with `at`, somewhere on the page:

| Token | Meaning | Allowed on |
|---|---|---|
| `at=X,Y` | where its corner at the top left is, in centimetres | all three |
| `box=WxH` | how wide and how high it is, in centimetres | texts and figures |
| `to=X,Y` | where a line ends that starts at `at` | lines |
| `place=page` | `at` is measured from the corner of the paper. Without it, from the left margin, and from the top of the line that follows it | what has `at` |
| `wrap=around` | the text of the document goes around it. Without it, they stand on top of each other | texts and figures with `at`, or with `align=left` or `right` and a width |
| `layer=N` | below 0 it is behind the text; what has more is in front of what has less | what has `at` |
| `shape`, `corner`, `turn`, `border`, `transparency`, `arrow` | as on [slides](slides.md#23-shapes-lines-and-what-is-in-front) | as there |
| `fill`, `fade`, `color`, `size`, `font`, `align`, `vertical`, `margin` | as on [slides](slides.md#21-attributes) | texts |

A number of centimetres has at most two decimals, and MAY be below 0. What has `at` and no
`place` stays with the line that follows it: they are on the same page. What it holds is Folio Text.
In a `TextBox`, headers, page breaks and contents mean nothing, and neither does another one.

```folio
[text] {at=11,0 box=5x2 fill=#eef3f8 border="thin accent" margin=6 wrap=around}
  **Reply by 30 June**
  to legal@alder.example
[line] {at=0,4 to=16,4 border="medium accent"}
Dear Ms Smith,
```

#### 4.3.10 Attributes

The lead text of a heading, paragraph, figure or item, and the text of a table
cell, MAY end in an `Attributes` group: `{`, one or more words separated by spaces or tabs,
and `}`. The group follows one ASCII space and ends at the last byte of the
line before its line ending. A row of a table MAY have one after its last `|`.

A **word** is `#label`, or `name=value`. A name has two or more lowercase ASCII letters or
`-`. A value is one or more characters other than spaces, `"`, `{`, `}` and `\`, or any
between `"`, where `\"` and `\\` stand for a quote and a backslash. If anything between the
braces is not a word, the braces are text: `{this}` and `{x=1}` are. The words are the same
as those of [sheets](sheets.md) and [slides](slides.md), and these mean something in a document:

| Token | Meaning | Allowed on |
|---|---|---|
| `#label` | the block's label: lowercase ASCII letters, digits and `-` | headings, paragraphs, items and figures |
| `align=left`, `align=center`, `align=right` | the block's alignment | all |
| `align=justify` | justify wrapped text, leaving the last line start-aligned | lines |
| `start=N` | the clause counter's value, `N` a decimal integer from 1 to 2⁶⁴−1 | headings, paragraphs and items |
| `width=N%` | the width of the figure or the cell's column, `N` a decimal integer from 1 to 100 | figures and cells |
| `crop=T,R,B,L` | what is cut away from the picture above, on the right, below and on the left | figures, pictures in a line |
| `color=C` | the colour of the text | lines, cells and rows |
| `font=F` | the font of the text | lines, the first cell of a table |
| `size=N` | the size of the text, in points from 6 to 72 | lines, the first cell of a table |
| `bold=no` | the text is not bold, where it would be by itself: in a heading or a header cell. There is no word for bold text, which has [its marks](#441-styling-and-code) | headings, cells and rows |
| `caps=small` | small letters are drawn as small capitals | lines |
| `language=L` | the language of the text, where it is not that of the folio, or `none` for text whose spelling is not checked, such as a name | lines |
| `fill=C`, `border=L`, `top=L`, `right=L`, `bottom=L`, `left=L` | the colour behind it and the lines around it | lines, cells and rows ([section 4.3.6](#436-tables)) |
| `above=N`, `below=N` | the room above and below it, in points from 0 to 200. Between two lines is the larger of the room below the first and the room above the second | lines |
| `line-spacing=N` | from one printed line to the next, from `0.5` to `5`, where 1 is the usual distance | lines |
| `indent=A`, `indent=A,B` | how far it starts from the left, and ends from the right, in centimetres | lines |
| `first-line=A` | how much further its first printed line starts; below 0, the others start further | lines |
| `tabs=T` | where its tabs go | lines |
| `from=S`, `lines=G`, `padding=P` | what a whole table says ([section 4.3.6](#436-tables)) | the first cell of a table |
| `height=N`, `vertical=V` | the height of a row and where the text of a cell stands ([section 4.3.6](#436-tables)) | rows, cells |

**Lines** here are headings, paragraphs and items. The lines of a quote have no group.

**Languages.** `L` is a language of two or three letters, and MAY have a script and a region after
it: `es`, `es-ES`, `es-419`, `zh-Hant-TW`. It says how the text is spelled, where its words are
divided and how it is read aloud. Dates and numbers are written in the `language` of the folio
([section 5.5](#55-fields-and-formulas)) everywhere, so that one amount is not written in two ways.

**Numbers.** One in points (`size`, `above`, `below`, `padding`) has at most one decimal, and one in
centimetres or a `line-spacing` at most two: `below=9.5`, `indent=1.27`, `line-spacing=1.15`. A token
with more of them is unknown and has no effect, like any value that cannot be. The numbers of the
[page setup](#56-page-setup) are the same. A reader MUST NOT round what is written.

The four sides of `crop` are parts of the picture's height (`T` and `B`) or width (`R`
and `L`) in percent, each a number of one or two digits, and optionally `.` and one more.
Something MUST be left in both directions. The width of the figure is that of what is left.
The picture in the package stays whole; a PDF only holds what is left.

`C`, a **colour**, is `black`, `white`, `grey` or `gray`, `red`, `orange`, `yellow`, `green`,
`blue` or `purple`, or a tone of the accent, `accent`, `accent-dark`, `accent-60`, `accent-40`,
`accent-20` or `accent-10`, or `#` and three or six hexadecimal digits. The names are

| Name | Is | Name | Is |
|---|---|---|---|
| `black` | `#000000` | `yellow` | `#ffdd57` |
| `white` | `#ffffff` | `green` | `#2e7d32` |
| `grey` | `#6b7280` | `blue` | `#1d5fbf` |
| `red` | `#c62828` | `purple` | `#6f42c1` |
| `orange` | `#b45309` | `accent` | `#1f4e79`, or that of the presentation |

`L`, a **line**, is how thick it is, its pattern and its colour, each only if it is needed,
with a space between them, or `none` for no line. It is `thin` (0.75 points), `medium` (1.5),
`thick` (2.25), or a number of points from 0.25 to 50. The pattern is `dashed`, `dotted` or
`double`. A line without one is solid, one without a colour is black, and one without a
thickness is `thin`, or `thick` if it is `double`. So `thin`, `"thin #888888"`, `dashed` and
`"2 dotted accent"` are lines. Writers put the three in this order.

`F` is the name of a font. Every program has `Arial`, `"Times New Roman"`, `Calibri`,
`Cambria`, `"Courier New"`, `Garamond`, `Georgia`, `"Source Serif 4"` and `Inter`, or one with the
same widths. Any other name, of 1 to 64 characters without a control character, is a font of the
computer. Where it is not there, the most similar one of these is shown, and `check` says so.
`N` of `size` goes from 6 to 72 with at most one digit after the point, `10.5`. `S` is one or more characters, without
a space at its start or end, a control character, or any of `"`, `{`, `}`, `|`
and `\`.

**A word that means nothing** where it stands, because its name is not known, it is not
for that place, or it cannot have that value, is an `Unknown`. It stays, does nothing, and
`check` reports it. If a word is there twice, the last one counts and the others are
`Unknown`. Leading zeroes are allowed in numbers. `start` only affects a block that has a clause
number.

```folio
#. Due date {start=007 align=right #due-date}
Next {#ordinary please}
```

The clause has the start value 7, right alignment and the label
`due-date`. The second line keeps its group as text. The space before a
group is markup. When that space already belongs to a heading or clause
marker, the `Attributes` node starts at the `{`.

```folio
# Warning {color=red font=Georgia size=20}
A line in another font. {font="Times New Roman"}
Not a colour of Folio, so it is as the others {color=crimson}
```

**The box of a line.** `fill` and the lines around it are as wide as the text of the document, less
the indentation. Lines that follow one another with the same `fill`, sides and `indent` are in
one box: the line above is over the first one, that below is under the last, and the colour is
also between them.

**Indentation.** A level of a list stands 24 points further than the one above, and a line of its own
in an item as far as the words of the item. `indent` says another place, from the margin.
Where `first-line` is below 0, the number or the bullet of an item starts there, and its words
at `indent`.

**Tabs.** A tab in the text goes to the next place in `T`: places from the left edge of the line in
centimetres, separated by commas, each with `center`, `right` or `decimal` for what stands there, and
`dots`, `dashes` or `underline` for what fills the way to it, only if they are needed:
`tabs="8 center, 16 right dots"`. After the last one, and without `tabs`, there is a place every
1.27 centimetres. At a `decimal` place stands the decimal point of the first number after the
tab: its last `.` or `,`, unless that is a `,` with exactly three digits after it, or the same sign
stands in the number twice. A number without one ends there.

```folio
Ann Lee {size=20 caps=small bottom="thin grey" below=6}
**Alder Basin Instruments**	2021 to 2026 {tabs="16 right"}
Signed on the date at the top of this letter. {fill=#eef3f8 border="thin accent" indent=1}
```

#### 4.3.11 Text that repeats

Lines that are there once for each record of a table stand between two lines of their own:

```folio
# Sellers

::: for each seller in Sellers
#. **[[seller.Name]]** sells [[seller.Share count]] shares.
:::
```

`::: for each name in source` is a `Repeat`. The name is one segment of a
[field name](#field-names), and is what one record is called between the two lines. The source is the
rest of the line, and says where the records are as the `from` of a [table](#436-tables) does, but
without quotes: `Sellers`, `Prices!A1:C5`. It is a table, a report, or cells whose first row has the
names of the columns. `:::` alone is a `BlockEnd`. Both can follow an indentation, and can have
spaces after them. A line that starts with `:::` and is neither is a paragraph, and programs SHOULD
report it.

A `BlockEnd` ends the last `Repeat` or [`Box`](#4312-boxes) before it that has the same parent and no end
yet. One repeat cannot stand inside another.
One without an end, and an end without a start, repeat nothing. They stand as they are written, and
programs SHOULD report them.

`[[seller.Name]]` is a `RecordValue`: the name of the record, a point, and the name of a column, with
or without its capitals. The column has no `[`, `]`, `{`, `}`, `|` or `\`, and no space at either end.
A value cannot stand inside a field or a formula. What is calculated from it is a column of the table.

**What it means** is the document without those two lines, with a copy of the lines between them for
each record, in the order of the table:

- A `RecordValue` becomes what the cell shows, as text: a `*` or a `#` in it styles nothing.
- Marks around a value that is empty go away with it.
- Without records, nothing of it is left.
- A label in the second copy and those after it gets `--2`, `--3` and so on. A cross-reference within a copy goes to the
  label of that copy, and one from outside to the first.
- Rows of a table that repeat are one table with the rows right before and after the two lines.

Numbering, the table of contents, print, PDF and Word export start from that text. The records are not
saved in the document. Where a program does not have them, or a value names a column that is not there,
the lines stay as they are written, and programs SHOULD show that plainly and report it.

While it is edited, a displayer shows the lines once, with the names of the columns, and below them what
they make, which nobody can write in and which can be hidden. It shows that all of it is one block, and
how many records there are. The clauses after it have the numbers they print.

#### 4.3.12 Boxes

Lines of the text that are in a box stand between two lines of their own:

```folio
::: box {fill=#fff4e3 corner=10 padding=14}
**Before you sign**
- Read the *schedule*.
- Check the {{closing_date}}.
:::
Dear Ms Smith,
```

`::: box`, alone or with an [attribute group](#4310-attributes) after a space, is a `Box`, and `:::` is its
`BlockEnd`. Both can follow an indentation, as in an item, and can have spaces after them. The lines
between them are lines of the text like any others: they are not indented, they have numbers, and
headings, lists, tables, figures and [text that repeats](#4311-text-that-repeats) can stand there.
One box cannot stand inside another. A box without an end is no box: its line
stands as it is written, and programs SHOULD report it.

**The first and the last line are the edges of the box.** Each is a line of the page, with its number,
and the edge runs through the middle of it: half of the line is outside the box and half inside. So
no empty line is needed above a box or below it.

| Token | Meaning |
|---|---|
| `fill=C` | the colour behind the lines |
| `border=L` | the line around them, which cannot be `double`. Without it, and without a `fill`, it is `"thin grey"` |
| `corner=N` | how round the corners are, in points. Without it they are square |
| `padding=N`, `padding=N,M` | the room above and below the lines, and at their sides, in points from 0 to 72. Without it, 8. Above and below it is at least half a line, and more of it makes the first and the last line higher |

A box is as wide as the text, less its indentation. Where it goes on on another page, it is closed at
the foot of one and starts again at the top of the next.

### 4.4 Inlines

Headings, paragraphs, items' lead lines, quote lines, table cells and
footnotes hold inline content. Each line is a separate inline region. A
delimiter that is open at the end of a region, a link's text or a cell is
not closed.

#### 4.4.1 Styling and code

| Source | Result |
|---|---|
| `**bold**` | `Bold` with the text `bold` |
| `*italic*` | `Italic` with the text `italic` |
| `__underlined__` | `Underline` with the text `underlined`; three or more `_` in a row are text |
| `~~struck~~` | `Strike` with the text `struck` |
| `x^2^` | text `x`, then `Superscript` with `2` |
| `H~2~O` | `Subscript` with `2` between texts `H` and `O` |
| `==marked==` | `Highlight` with the text `marked` |
| `` `**literal**` `` | `Code` with the literal text `**literal**` |
| `_ordinary_` | text |

An opening delimiter MUST be followed by a character that is not Unicode
whitespace, and a closing one MUST follow such a character. A delimiter
pairs with the nearest eligible closer of the same kind after nonempty
content. Different kinds nest. Inside an open pair, a delimiter of the same
kind either closes it or is text. When a closer closes an outer pair, inner
delimiters that are still open are text. Unmatched delimiters are text.

Styling is read from left to right, and double delimiters take precedence
over single ones. A run of three or more `*` can close an open italic
before closing the bold around it, as in `***both***`. When a run of three
opens both, the one that goes on is outside: `***one** two*` is italic with
the bold `one` in it, and `***one* two**` is bold with the italic `one` in it.
In `*one *two* three*` the italic text is `one *two`, and ` three*` is text. A
run of three or more `~` can close an open subscript before the remaining
`~~` is read, as in `~sub~~~struck~~`.

Superscript and subscript also close at the nearest eligible delimiter, but
cannot contain unescaped Unicode whitespace. Inside a matched script span,
a backslash before whitespace is hidden and the whitespace is kept, as in
`^a\ b^`. Elsewhere a backslash before whitespace is text. So `2^10 and 3^`
and `~5 days` stay text, `~~struck~~ ~sub~` is a strike and a subscript,
and `**x^2^**` is a superscript inside bold.

A backtick opens code and pairs with the nearest following backtick. Inside
code, styling and punctuation escapes are text. In a table cell, `\|` is
still a literal pipe inside code.

**The standard order.** A reader takes the marks in any order. A program that
writes them puts them, from the outside in, in this one, which is the same in
documents, presentations and the cells of sheets:

1. `**` bold
2. `*` italic
3. `__` underline
4. `~~` strike
5. `==` highlight
6. `^` superscript or `~` subscript
7. `` ` `` code

- Around the same words, all of them are `` ***__~~==x==~~__*** ``. Of two marks
  that start or end apart, the longer one is outside: `*This is **very** new*`.
- Marks do not cross. Of two that would, the first in the order stays whole and
  the other is written twice: `**one *two*** *three*`. If a space between words
  would lose its line or its highlight, underline, strike and highlight stay
  whole instead.
- None starts or ends at a space, and two of a kind do not stand side by side:
  `**one two**`, not `**one ** **two**`.
- What only a piece or a link has is inside its brackets: `[**act**](#act)`. Code and scripts always are.

This holds for what a program writes or changes. Text that nobody changes keeps
its bytes ([section 1](#1-scope-and-conformance)).

#### 4.4.2 Pieces of text

`[`, text and `]`, at once followed by an attributes group, are a `Styled` piece: a
part of a line with a look of its own. Only `color`, `font`, `size`, `fill`, the colour behind
it, `caps` and `language` mean something in the group ([section 4.3.9](#4310-attributes)). The
text MAY be empty, and MAY hold any other inline content and brackets that
pair up, but no other piece. Without a valid group, the brackets are text. Quotes take their
look from pieces.

```folio
Pay by [30 June]{color=red}, or [**write** to us]{color=#0055AA size=14}.
A [date [day and month]]{font=Georgia} to fill in.
[This]{colour=red} says nothing, and [this] {color=red} is not a piece.
This is a case of [fuerza mayor]{language=es}.
```

#### 4.4.3 Links and cross-references

`[text](target)` is a `Link` with an inline `LinkText` and a `Target`.
`[text](target "title")` adds a `Title`, separated from the target by ASCII
spaces or tabs. The whole link is on one line and contains no bare CR. An
unescaped `[` or `]` inside the text makes the link invalid. The target is
not empty and contains no unescaped space, tab, `(` or `"`. Without a
title, the first unescaped `)` ends the target. A title runs from its `"`
to the next unescaped `"`, which MUST be followed directly by `)`. Link
text MAY hold styling and fields. A link MUST have text.

A target that starts with `#` makes a `CrossReference` to a label.
`[4.2](#payment)` refers to `payment` with the written text `4.2`.
`[](#payment)` has no text: it displays the target's clause number
([section 5.4](#54-cross-references-and-footnotes)).

#### 4.4.4 Web and e-mail addresses

Web and e-mail addresses in prose are links, with no syntax around them.
Each is an `Autolink` whose `Target` is the address as written, which is
also its visible text.

- A **web address** starts with `https://` or `http://` and continues to
  the first whitespace, `<`, `>` or `\`. At least one character follows the
  scheme. A trailing `.`, `,`, `;`, `:`, `!`, `?`, `"`, `'`, `*`, `_`, `~`,
  `=` or `^` is not part of it, so sentence punctuation and styling
  delimiters stay outside. A trailing `)` is not part of it when the
  address has fewer `(` than `)`. These rules repeat until none applies.
- An **e-mail address** is a local part of ASCII letters, digits and
  `._%+-`, then `@`, then two or more labels of ASCII letters, digits and
  `-`, separated by `.`. The last label is two or more ASCII letters. A
  trailing `.` or `-` is not part of it. The link opens `mailto:` followed
  by the address.
- An address starts a word: the character before it is not an ASCII letter
  or digit, and for an e-mail address not one of `._%+-` either.
- Addresses are not found inside code, link text, link targets, fields or
  formulas, because those are read first.

```folio
See https://example.test/terms. Write to legal@example.test.
```

This yields two `Autolink` nodes, `https://example.test/terms` and
`legal@example.test`. The final full stops are text.

#### 4.4.5 Footnotes

`[footnote: text]` is a `Footnote`. It stands where its number goes, so a
sentence and its note move together. The text is inline content; spaces and
tabs around it are markup. A footnote without text is text: a `Footnote` holds
at least one character that is neither Unicode whitespace nor a `LineBreak`.

- The footnote ends at the first `]` that no `[` inside it opened. Escaped
  brackets, and those of code, links and formulas, do not count, so
  `[footnote: See [1999] 2 AC 1]` needs no escapes.
- A `\` that stands alone, with a space or tab on each side, is a
  `LineBreak`, as in a [table cell](#436-tables): what follows is a new
  paragraph of the note. Each paragraph is a separate inline region.
- A footnote holds no other footnote, and the text of a link holds none.
- Styling can run across a footnote. It does not change the note's text.

```folio
The price is fixed.[footnote: VAT is included. \ Except for *exports*.] It is paid in June.
```

This yields one `Paragraph` with a `Footnote` that prints two paragraphs.

#### 4.4.6 Fields

`{{name}}` is a `Field` with a `FieldName`, where `name` is a valid
[field name](#field-names) with no spaces. For example, `{{buyer.name}}`
refers to the field `buyer.name`. `{{Buyer}}`, `{{ buyer }}` and `{{}}` are
text.

#### 4.4.7 Escapes and angle brackets

Outside code, a backslash before an ASCII punctuation character is an
`Escape`: the backslash is hidden and the character is ordinary text. For
example, `\*value\*` displays `*value*`. A backslash before any other
character is text, so `\a` displays `\a`. Clause escapes
([section 4.3.3](#433-bullets-and-clauses)) and cell escapes
([section 4.3.6](#436-tables)) follow the same rule.

Angle brackets are text. `<b>value</b>` displays the tags, and
`<https://example.test>` is a web address between a `<` and a `>`.

#### 4.4.8 Pictures in a line

`![alt](path)`, with the parts of a [figure](#437-figures), is a `Picture` where the line, the
cell or the footnote has other words too. It stands on the line of the text as a letter does. An
attributes group MAY follow it at once, without a space, and only `crop` and `box=WxH`, how wide
and how high it is in centimetres, mean something there. A side of `box` that is 0 is in
proportion to the other one. Without `box` a picture has its natural size. One that is higher than
the letters makes its printed line higher.

```folio
[header]
  ![Alder Basin](assets/logo.png){box=3x0} Instruments Ltd	Page {{page}} {tabs="16 right"}
Signed by ![the signature of Ann Lee](assets/ann.png){box=4x1.2 crop=5,0,5,0}
```

### 4.5 Formulas

`{{= expression}}` or `{{= expression | format}}` is a `Formula`. Its
`FormulaBody` is everything between `{{=` and `}}`. The body MUST NOT hold
`{`, `}`, CR or LF, and the first `}` after `{{=` MUST start the `}}`.
Formulas appear wherever fields do. A formula whose expression is invalid
is still a `Formula` node; evaluating it gives a formula error.

The body's first `|` separates the expression from the format, and the
format is trimmed of whitespace. Calculated fields
([section 3.5](#calculated-fields)) use the same expression grammar,
without a format. [Appendix A.3](#a3-formulas) gives the grammar.

- **Operands.** A decimal literal is digits, optionally followed by `.` and
  digits (`5`, `0.25`; not `.5` or `5.`). A field operand is a field name.
  A parenthesized expression is an operand. Spaces and tabs between tokens
  are ignored.
- **Operators.** Unary minus binds tightest, then `*` and `/`, then `+`
  and `-`. Binary operators of the same precedence associate from left to
  right. `-` is always minus, never part of a name.
- **Types.** Two numbers give a number. Money times a number, a number
  times money, and money divided by a number give money. Two amounts of the
  same currency can be added or subtracted, giving money, or divided,
  giving a number. Unary minus applies to numbers and money. Any other
  combination is a type error. A percent field is a number. Text, time, yes/no and choice
  fields cannot be operands.
- **Functions.**
  - `round(x, places)`: `x` is a number or money and `places` an integer.
    Ties round away from zero. Negative places round to tens, hundreds and
    so on.
  - `min(a, b, …)` and `max(a, b, …)`: two or more numbers, dates, or
    amounts of one currency.
  - `add_days(date, n)`, `add_months(date, n)` and `add_years(date, n)`:
    a date and a signed integer. Month and year shifts clamp the day to the
    last day of the resulting month. The result's year MUST be from 1 to
    9999.
  - `days_between(a, b)`: the signed number of days from date `a` to date
    `b`.
  - A [calculation with inputs](#calculations-with-inputs), by its whole name:
    `price.penalty(30, price.total)`. It gets as many values as it has inputs, each of
    its type. Its result is not rounded before it is displayed.
- **Arithmetic.** Arithmetic is exact decimal arithmetic. Division rounds
  to 28 significant digits, ties away from zero. Money keeps all its digits
  until it is displayed. No value may have more than 4,096 digits, or more
  than 4,096 fraction digits; a larger value is a range error.
- **Unfilled.** A valid formula with an unfilled field operand is unfilled.
- **Errors.** An unknown name or function, a syntax error, a wrong number
  or kind of arguments, a type error, a format that does not fit the
  result, division by zero, a range error, and a cycle among calculated
  fields are formula errors. A calculation that needs itself is such a cycle. Nesting deeper
  than 64 levels, counting parentheses, unary minus, function arguments,
  calculated-field references and calculations with inputs, is a range error, and
  so is a formula that uses calculations with inputs more than 1,000 times,
  also through others.

[Section 5.5](#55-fields-and-formulas) defines how results display.

## 5. The tree and display contract

### 5.1 The tree

Parsing a document gives a tree of nodes. Each node has a kind and a
half-open byte range of the source.

- The root covers the whole source. Its children, the top-level blocks,
  partition it, including `Bom` and `Blank` nodes.
- The children of a node partition its range, in source order.
- A leaf holds its exact source, including markup. Some leaves are empty.
- Concatenating the leaves gives back the source.

The kinds are:

| Group | Kinds |
|---|---|
| Trivia | `Bom`, `Blank`, `Markup` |
| Blocks | `Heading(level)`, `Paragraph`, `Bullet`, `Clause`, `Quote`, `CodeFence`, `Table`, `Figure`, `PageBreak`, `HorizontalLine`, `Contents`, `Repeat`, `Box`, `BlockEnd` |
| Block parts | `LiteralNumber`, `AutomaticNumber`, `ClauseEscape`, `CodeInfo`, `CodeText`, `HeaderRow`, `Row`, `HeaderCell`, `Cell`, `JoinedLeft`, `JoinedAbove`, `Alt`, `Target`, `Caption` |
| Attributes | `Attributes`, `Label`, `Alignment(a)`, `Start(n)`, `Width(n)`, `Crop(c)`, `Color(c)`, `Fill(c)`, `Border(side, line)`, `Font(f)`, `Size(n)`, `Source`, `Unknown` |
| Inlines | `Bold`, `Italic`, `Underline`, `Strike`, `Superscript`, `Subscript`, `Highlight`, `Styled`, `Code`, `Link`, `CrossReference`, `Autolink`, `Picture`, `LinkText`, `Title`, `Footnote`, `Field`, `FieldName`, `RecordValue`, `RecordName`, `ColumnName`, `Formula`, `FormulaBody`, `Escape`, `LineBreak`, `Text` |

`Markup` holds syntax the reader does not see: delimiters, indentation,
line endings and separators.

**The `.tree` format.** Each corpus case `name.fdoc` has a `name.tree` file
that records its tree. The first line is `Document 0..N`, where `N` is the
source length. Each node follows on its own line in source order: two
spaces per level of depth (top-level blocks have two), the kind, a space,
and the range as `start..end`. A leaf adds a space and its text as a quoted
string, escaped as Rust's `Debug` form for strings does: `\n`, `\r`, `\t`,
`\\` and `\"`, and `\u{hex}` for other characters that Rust escapes, such as
U+FEFF, U+00A0 and combining marks. A test harness SHOULD compare the
unescaped text. Every line ends with LF.

```text
Document 0..8
  Heading(1) 0..8
    Markup 0..2 "# "
    Text 2..7 "Café"
    Markup 7..8 "\n"
```

### 5.2 Hidden and visible text

A displayer shows each block from its tree. All `Markup` is hidden, as are
`Bom`, link targets, attribute groups and the backslash of an `Escape` or
`ClauseEscape`. Everything else is visible, with the styles of the nodes
around it: bold, italic, underline, strike, superscript, subscript,
highlight, code, and the colour, font and size of a line or a piece. What a
piece says goes before what its line says. For `**é**`, bytes `0..2` and `4..6` are hidden and
`2..4` is visible and bold.

Some nodes display text that is not in the source:

| Node | Displays |
|---|---|
| `AutomaticNumber` | its clause number ([section 5.3](#53-numbering)) |
| `CrossReference` without text | the target's clause number ([section 5.4](#54-cross-references-and-footnotes)) |
| `Footnote` | the note's number, and its text at the foot of the page, or after the document where `notes` says so |
| `Field` | the field's value ([section 5.5](#55-fields-and-formulas)) |
| `Formula` | the formula's result ([section 5.5](#55-fields-and-formulas)) |
| `RecordValue` | the value of that column in each record ([section 4.3.11](#4311-text-that-repeats)) |
| `Blank` | one empty line per physical line it holds |

Structure such as heading levels, cells, alignment, widths and page breaks
comes from the tree.

### 5.3 Numbering

Clause numbers are counted over the whole folio, in document order, then
source order. Headings, bullets and clauses with a clause number take part.
A number is at level one, plus one for each numbered heading it is under and
one for each enclosing item.

A numbered heading holds everything after it in its document, up to the next
heading with as many `#` characters or fewer. A heading without a number adds
no level, and neither does a heading inside an item.

- Each numbered block advances the counter of its level and clears deeper
  counters.
- `start=N` sets the counter of that level to `N` for that block.
- A literal number takes a position in the counting and displays exactly as
  written. Its digits do not set the counter.

The setting `numbering` chooses the style. With `decimal`, every level below the
first joins all current counters by dots: `5.`, `5.1`, `5.1.1`. Without the
field, or with any other value, the style is `legal`:

| Level | Pattern | Example |
|---|---|---|
| 1 | decimal and a dot | `5.` |
| 2 | all current counters joined by dots | `5.1` |
| 3 | lowercase letters in parentheses | `(a)` |
| 4 and deeper | lowercase Roman numerals in parentheses | `(i)` |

A numbered heading under another one always joins all current counters by
dots. A clause or bullet under more than two numbered headings starts at the
pattern of level three: `(a)` under `1.1` and also under `1.1.1`.

In the dotted pattern, a level with no active counter shows `1`. Letters go
from `(z)` to `(aa)`. Above 3,999, Roman levels show the decimal number in
parentheses.

```folio
#. First {start=5}
   #. Child
      #. Letter
         #. Roman
   09. Literal
   #. After literal
#. Next
```

The displayed numbers are `5.`, `5.1`, `(a)`, `(i)`, `09.`, `5.3` and `6.`.
The source stays as written.

```folio
# Report
## #. Scope
### #. Method
#. Step
### #. Limits
## #. Results
#. Clause
```

The displayed numbers are `1.`, `1.1`, `(a)`, `1.2`, `2.` and `2.1`.

### 5.4 Cross-references and footnotes

Labels are unique across the folio. If two blocks define the same label,
the first in document order wins. A cross-reference with text displays its
text. One without text displays the target block's clause number without a
final dot, so `5.` shows as `5`. A displayer SHOULD link a cross-reference
to its target. On paper it reads as the words around it, while a link that
leaves the document looks like one. A reference whose label is not defined displays `[label]`.

Footnotes are numbered from 1 over the whole folio, in document order, wherever `notes` in
[section 3.4](#34-parts) puts them.

### 5.5 Fields and formulas

A filled field displays its value:

| Type | Stored | Displays |
|---|---|---|
| text | `"Alder Basin"` | `Alder Basin` |
| number | `"1000.50"` | `1,000.50` |
| money | GBP `"450000.00"` | `£450,000.00` |
| money | BHD `"450000.000"` | `BHD 450,000.000` |
| money | GBP `"-12.00"` | `-£12.00` |
| date | `"2027-04-15"` | `15 April 2027` |
| percent | `"0.075"` | `7.5%` |
| time | `"14:30"` | `14:30` |
| yes/no | `true`, `false` | `Yes`, `No` |
| choice | `"Completed"` | `Completed` |

Numbers and money group thousands and keep their stored fraction digits. The
table has them in English. The [setting](#56-page-setup) `number_format` says
how the whole folio writes them, also in its sheets, charts and presentations:

| `number_format` | Money | Without it, the languages that have it |
|---|---|---|
| `1,234.56` | `€1,234.56` | English and all that are not named here, and Spanish of Mexico, the United States, Central America, the Dominican Republic, Cuba and Peru |
| `1.234,56` | `1.234,56 €` | Spanish, Catalan, Galician, Basque, Portuguese, Italian, German, Dutch, Danish, Icelandic, Greek, Turkish, Romanian, Croatian, Serbian, Bosnian, Slovenian, Macedonian, Indonesian and Vietnamese |
| `1 234,56` | `1 234,56 €` | French, Polish, Czech, Slovak, Russian, Ukrainian, Belarusian, Bulgarian, Swedish, Norwegian, Finnish, Hungarian, Estonian, Latvian and Lithuanian |
| `1’234.56` | `€1’234.56` | German and Italian of Switzerland and Liechtenstein |

The spaces are no-break spaces. Where money has its sign after the amount, it
still stands before it in Dutch, in the Portuguese of Brazil and in the Spanish
of America. The number format of a cell places its own sign, and only the
separators follow the setting. What is stored never changes, and neither do
formulas.

Money uses a symbol for these currencies, and the ISO code and a
space for all others: AUD `A$`, BRL `R$`, CAD `C$`, CNY `CN¥`, EUR `€`, GBP
`£`, HKD `HK$`, INR `₹`, JPY `¥`, KRW `₩`, NZD `NZ$`, USD `$`. A minus sign
comes before the symbol or code.

Dates show the day without a leading zero, the name of the month and the year, in the words
and the order of the `language` of the folio. Yes and no are in that language too:

| Language | Date | Yes/no |
|---|---|---|
| English, and all that are not named here | `15 April 2027` | `Yes`, `No` |
| Spanish, Portuguese, Galician, Catalan | `15 de abril de 2027` | `Sí`, `No` |
| French, Italian, Romanian, Dutch, Swedish, Polish, Greek, Turkish, Indonesian | `15 avril 2027` | `Oui`, `Non` |
| German, Danish, Norwegian, Icelandic, Finnish, Estonian, Czech, Slovak, Slovenian | `15. April 2027` | `Ja`, `Nein` |
| Croatian, Bosnian, Serbian | `15. travnja 2027.` | `Da`, `Ne` |
| Russian, Ukrainian, Belarusian, Bulgarian, Macedonian | `15 апреля 2027 г.` | `Да`, `Нет` |
| Hungarian | `2027. április 15.` | `Igen`, `Nem` |
| Latvian | `2027. gada 15. aprīlis` | `Jā`, `Nē` |
| Lithuanian | `2027 m. balandžio 15 d.` | `Taip`, `Ne` |
| Basque | `2027(e)ko apirilaren 15(a)` | `Bai`, `Ez` |
| Vietnamese | `15 tháng 4, 2027` | `Có`, `Không` |
| Japanese, Chinese | `2027年4月15日` | `はい`, `いいえ` |
| Korean | `2027년 4월 15일` | `예`, `아니요` |

In a sheet the names of days and months that a number format asks for are in that language as
well. A cell that holds a yes or no shows the same words as a field, and one of a grid of which nothing says what it
holds shows `TRUE` and `FALSE`.

An unfilled field displays `[name]`, marked as unfilled.

A formula's result displays in the format given after `|`, or by default in
the format that matches its type:

| Format | Result type | Example |
|---|---|---|
| `number` | number | `1,000.25` |
| `money` | money | `£450,000.00`, `BHD 450,000.000` |
| `percent` | number | `25%` for `0.25` |
| `date` | date | `15 April 2027` |
| `words` | number or money | `six hundred` |
| `words_and_figures` | number or money | `four hundred and fifty thousand pounds (£450,000.00)` |

- `number` and `percent` drop insignificant trailing zeroes.
- `money` rounds to the currency's minor unit, ties away from zero.
- `words` spells whole numbers up to 999,999,999,999 in British English:
  `one thousand two hundred and thirty-four`. Fraction digits follow
  `point` one by one: `two point five`. A negative number starts with
  `minus`. For money in GBP, USD, EUR and JPY, the units are named:
  `one pound and 50 pence`, `two US dollars and 1 cent`, `one euro`,
  `one hundred yen`; the minor amount is written in figures. Other
  currencies spell the amount as a number and add the code:
  `twelve point five BHD`.
- `words_and_figures` is the words followed by the default display in
  parentheses.

A calculated field displays its result in its type's default format. An
unfilled formula displays `Unfilled formula` and a formula error displays
`Formula error`; both are marked. A displayer SHOULD show the error's
reason on request.

### 5.6 Page setup

| Field | Value | Effect |
|---|---|---|
| `output` | `paper` | the folio comes out on paper: documents, sheets and slides all on the one that `paper` says. A sheet whose columns need it lies on the long side of the paper, and so does a wide slide, which is as large as fits, in the middle |
| | `screen` | for a screen: each slide fills a page of its own size, and `sides` does nothing |
| `paper` | `a4` | 210 × 297 mm |
| | `letter` | 8.5 × 11 in |
| | `legal` | 8.5 × 14 in |
| | `a3` | 297 × 420 mm |
| | `a5` | 148 × 210 mm |
| | two lengths, such as `17 cm x 24 cm` | that width and height |
| `margins` | `normal` | 1 in on every side |
| | `compact` | 0.5 in |
| | `wide` | 1.5 in |
| | a length from 0.5 cm to 7 cm, such as `2.5 cm`, `25 mm` or `1 in` | that length on every side |
| | one of these, then `top`, `bottom`, `left` or `right` with a length, such as `normal, left 4 cm` | that length on the sides named |
| | the same with `header` or `footer`, such as `normal, header 1 cm` | how far from the edge of the paper a [header or footer](#439-headers-footers-and-what-stands-apart) stands; 1.27 cm without it |
| `sides` | `one`, `two` | whether the sheets are printed on both sides |
| `print` | `everything` | the sheets and the presentations print with the documents ([section 3.4](#34-parts)). Without it, only the documents do |
| `title` | any text | the PDF and Word document title |
| `font` | a font, as in [section 4.3.10](#4310-attributes) | that font, or one with the same widths; for Garamond, one like it |
| `font_size` | a number from 6 to 72 | the body text size in points; other sizes keep their proportion to it, but headers and footers are never over 18 |
| `font_color` | a colour, as in [section 4.3.10](#4310-attributes) | the colour of all text that says no other, headings included. Links and quotes keep theirs, and text on a dark `fill` is white |
| `line_spacing` | a number from 0.5 to 5 | a multiple of single line spacing, for the body text |
| `paragraph_spacing` | a number from 0 to 72 | the room below each line of the text, also an empty one, in points |
| `heading_font` | a font, as in `font` | the font of the headings |
| `heading_color` | a colour, as in `font_color` | the colour of the headings |
| `heading_1` to `heading_6` | words of a group that a line can have, such as `size=20 bold=no above=12 below=4` | how the headings with that many `#` look, before what one says itself |
| `item_1` to `item_6` | the same words | how the items of that level of a list look, the first one at the margin |
| `paragraph` | the same words | how the other lines look |
| `number_format` | `1,234.56`, `1.234,56`, `1 234,56`, `1’234.56` | how numbers look ([section 5.5](#55-fields-and-formulas)). Without it, as `language` has them |
| `hyphenation` | `none` | words are never broken at the end of a printed line. Without it, justified text breaks them |
| `list_spacing` | a number from 0 to 72 | the room below an item that another item or a line of its own follows, in points |
| `header` | running text | the text at the top of the pages |
| `footer` | running text, or `none` | the text at the foot of the pages |
| `watermark` | any text | large pale text across every page, behind the document |
| `line_numbers` | `written` | the number of each line of the text, beside its first printed line |
| | `page` | a number beside every printed line, from 1 on each page |
| | `document` | a number beside every printed line, through the whole document |
| `line_number_size` | a number from 5 to 12 | the size of the line numbers in points |
| `line_number_ink` | `grey`, `black` | their colour |
| `line_number_step` | a whole number from 1 to 100 | only lines whose number is a multiple of it show one |

Without a field, or with a value the table does not allow, the folio comes out on paper, which is A4,
printed on one side, the margins are `normal`, the font is Arial, the size is
12, the line spacing is 1 and there is no room between paragraphs. Headings have
the font and colour of the text. Lines have no numbers; when they do, the numbers are 8 points, grey and
beside every line. Word export reports a paper or margins value it replaced.

**Line numbers** stand in the left margin and do not move the document's text.
An empty line counts and shows its number. A `[header]` or `[footer]` and what it
holds belong to the pages and not to the text: its lines have no number and do not count, here and
wherever a program shows the number of a line. [Text that repeats](#4311-text-that-repeats) is one
block with one number, that of the line that starts it. The lines in it and the one that ends it have
no number and do not count. The first and the last line of a [box](#4312-boxes) and of
[code](#435-code-fences) are its edges and count as any other. A `[text]` stands apart from the lines, so it has no numbers on paper. With
`written` the numbers are those
of the lines of the document's text, so they stay the same on any paper and in
any font, and a line that prints on several lines has one number; a table's
heading row that repeats on a new page has none. The lines that a repeat makes are counted in its
number, in the order in which they print: those of block 3 are `3-1`, `3-2`, `3-3`, and the line after it is 4,
however many there are. With `page` and `document`
every printed line counts, those of a table too, but not those of a footnote.
Word counts only printed lines: a document with `written` exports as `document`,
and the export says so.

**Running text** is one line. Without a vertical bar it is centred. One bar
separates the text at the left from the text at the right, and two bars
separate left, centre and right. `{{name}}` shows a field's value, or
`[name]` when the field is unfilled. `{{page}}` is the page number and
`{{pages}}` the number of pages, whether or not fields have those names.

An empty or missing `header` shows nothing. An empty or missing `footer`
shows the page number in the centre; `none` shows nothing. These two stand in the middle of
the margins and do not move the document's text. For
example, the footer `{{matter.ref}} | Page {{page}} of {{pages}}` shows the
reference at the left and the page numbers at the right.

**A `[header]` and a `[footer]`** of the text start and end as far from the edge of the paper as
`margins` says. One that is higher than the room up to the margin moves the text of the document,
so that they never stand on each other. The space above a line is not there at the top of a page
that the text ran on to. A cover has only its own, and they do not go on after it.

**With two sides**, `left` and `right` name the inner and the outer margin of a
page on the front of a sheet. A page with an even number is on the back: its
left and right margins change places, and so do the left and right parts of its
header and footer. A page number at the right so stands at the outer edge of
every page.

**A cover** ([section 3.4](#34-parts)) prints without the header and footer of the others, line
numbers or page number, and its pages do not count: the page after it is page 1,
and `{{pages}}` leaves them out. Its text starts at the top margin, stands in the
middle between the margins or ends at the bottom margin. With two sides, the page
after a cover is on the front of a sheet, so an empty page follows a cover of one
page.

### 5.7 Table of contents

A `Contents` line shows the titles that come after the folio's first
`Contents` line, over all documents in order. Titles before it, such as the
name of the agreement, are not listed. The titles are:

- headings of levels one to three;
- root clauses that own at least one other block and whose text does not end
  in `.`, `:`, `;` or `,`. These are clause titles, such as `#. Definitions`.

A sheet is listed by its name. A presentation is listed by its name and, one level deeper, by the
titles of its slides, without the hidden ones. Both stand in the order of the parts. With
`only=documents` neither is listed.

A part whose `contents` is `false` ([section 3.4](#34-parts)) is not listed, and nothing in it is.
With `levels`, deeper entries are left out. On paper, the list has only the parts that are printed.

Each entry shows the clause number, if any, and the text without styling, with
field values filled in. A heading is indented by its level and a clause title
stands at level one. The shallowest entry stands at the margin. In print, the
page number follows at the right. The list is never written to the source.

A folio has one table of contents, at its first `Contents` line. Any later
`Contents` line keeps its bytes but lists and prints nothing.

In the example of [section 4.3.8](#438-page-breaks-lines-and-contents), the
entries are `1. Sale`, `Schedule` and, one level deeper, `Part A`.

### 5.8 Defined terms

A **definition** is a bold phrase in double quotes, as legal text writes it.
The quotes are the first and last characters of the bold text, or stand just
outside it. An opening quote is one of `"`, `“`, `„` and `«`, and a closing one
is `"`, `”`, `“` or `»`. The phrase between them is the **term**. It MUST hold
a letter, MUST NOT start or end with a space, and holds only text: no field,
formula, code, footnote or quote.

```folio
#. Definitions
   #. **"Completion"** means the transfer of the Sale Shares.
   #. “**Sale Shares**” means all shares, and **Price** is only bold.
```

This example defines `Completion` and `Sale Shares`. A definition is ordinary
bold text in the tree, in print and in Word. Nothing else is stored.

A definition holds for every document of the folio. A **use** is the term's
text as whole words, in the same case, outside its definitions. When two terms
start at the same place, the longer one is used. Uses in the singular or plural
and other help with terms are up to the application.

### 5.9 Rendering

The three views of a document are projections of the same source: **Rich
Text** on screen, **print** (the output and PDF) and **Word** export.
Folio also has a Source view, which shows the text as written. This table
is normative for structure. Fonts and sizes are informative.

| Node | Rich Text and print | Word |
|---|---|---|
| `Heading(n)` | bold, larger; print sizes 18, 16, 14, 13, 12, 12 pt | style `Heading n` |
| `Paragraph` | one line, wrapped | one paragraph |
| `Blank` | one empty line per physical line | one empty paragraph per physical line |
| `Bullet` | bullet, indented one step per level | list paragraph, level = depth (up to 9) |
| `Clause` | number, then text, hanging indent | number and a tab, hanging indent |
| `Quote` | indented | style `Quote` |
| `CodeFence` | monospaced, as written, on light grey | style `Code`, one paragraph per line; the info is dropped |
| `Table` | grid; header cells tinted and bold; column widths and alignment | table; header rows repeat |
| `JoinedLeft`, `JoinedAbove` | part of the cell it joins | merged cells |
| `LineBreak` | a new line in the cell, a new paragraph in the footnote | the same |
| `Figure` | picture with width and alignment; caption below | inline picture; caption paragraph |
| `PageBreak` | next block starts a new page | page break |
| `HorizontalLine` | a rule across the text width | an empty paragraph with a bottom border |
| `Contents` | the list of titles with page numbers, at the first line | Word's table of contents field |
| `Box` | its lines with the colour, the border and the round corners around them | a table with one cell, whose corners are square |
| `Footnote` | its number, and its text at the foot of the page or the end of the document | Word footnote or endnote |
| `Link`, `Autolink` | link | hyperlink |
| `CrossReference` | internal link | internal hyperlink to a bookmark |
| `Field`, `Formula` | value in the field style | text |
| alignment | `align=center`, `align=right` or `align=justify` | paragraph justification |

The sizes above are for the default 12 pt text. Single line spacing is 1.25
times the size, notes are 10 pt and each level is indented 24 pt.

Plain Text (for `.md` and `.txt`) shows the source without any of these
rules.

## Appendix A. Grammar

This appendix is normative. It uses W3C EBNF notation. `'x'` is a literal,
`[…]` a character class, `A?` optional, `A*` zero or more, `A+` one or more,
and `A - B` an `A` that is not a `B`. Rules that depend on indentation and
on earlier lines are stated in prose in section 4; the grammar below gives
the shape of each line.

### A.1 Lines and blocks

```ebnf
document    ::= bom? line*
bom         ::= #xFEFF
line        ::= content eol | content            /* the last line has no eol */
eol         ::= #x0A | #x0D #x0A
content     ::= [^#x0A]*                         /* a CR not before LF is content */
blank       ::= [ #x09]*
indent      ::= [ #x09]*

heading     ::= indent '#' '#'? '#'? '#'? '#'? '#'? ' ' number-sp? inline* attributes?
bullet      ::= indent '- ' number-sp? inline* attributes?
clause      ::= indent number-sp inline* attributes?
number-sp   ::= number ' '
number      ::= decimal | paren | '#.'
decimal     ::= digits ('.' digits)* '.'          /* at least one dot */
              | digits ('.' digits)+
paren       ::= '(' [a-zA-Z0-9] [a-zA-Z0-9]? [a-zA-Z0-9]? [a-zA-Z0-9]? ')'
clause-esc  ::= indent '\' number ' ' inline*
quote-line  ::= indent '> ' inline*
fence-open  ::= indent '```' '`'* [ #x09]* info?
fence-close ::= indent '```' '`'* [ #x09]*       /* at least as many backticks */
row         ::= indent cell+ ('|' attributes?)?
cell        ::= '|' '='? cell-text               /* '=' makes a header cell */
              | '|' [<^] [ #x09]*                /* joined to its neighbour */
figure      ::= indent '![' alt '](' target (sp-tab+ '"' title '"')? ')' (' ' attributes)?
page-break  ::= '[page break]'                   /* the whole line at the root */
h-line      ::= '[line]' (' ' attributes)?       /* the whole line at the root */
contents    ::= '[contents]' ( ' ' attributes )?  /* the whole line, only at the root */
header      ::= ('[header]' | '[footer]') (' ' attributes)?   /* only at the root */
text-box    ::= indent '[text]' ' ' attributes
repeat      ::= indent ':::' sp-tab+ 'for' sp-tab+ 'each' sp-tab+ segment sp-tab+ 'in' sp-tab+ source sp-tab*
box         ::= indent ':::' sp-tab+ 'box' sp-tab* (' ' attributes)?
block-end   ::= indent ':::' sp-tab*             /* of a repeat or a box */
source      ::= [^#x0A]+                         /* a place in the sheets, as `from` has it */
paragraph   ::= indent inline+ attributes?       /* any other nonblank line */

attributes  ::= ' ' '{' [ #x09]* word ([ #x09]+ word)* [ #x09]* '}'
word        ::= '#' label | name '=' value       /* section 4.3.9 says which mean something */
name        ::= [a-z-] [a-z-]+
value       ::= [^ #x09"{}\]+ | '"' ([^"\] | '\' char)* '"'
color       ::= color-name | '#' hex hex hex (hex hex hex)?
hex         ::= [0-9a-fA-F]
line        ::= 'none' | weight? pattern? color? /* at least one, in any order, spaces between */
weight      ::= 'thin' | 'medium' | 'thick' | digits ('.' digits)?
pattern     ::= 'dashed' | 'dotted' | 'double'
label       ::= [a-z0-9-]+
digits      ::= [0-9]+
sp-tab      ::= [ #x09]
```

A nonblank line is read after its indentation, and the first rule that
matches decides its block: heading, bullet, quote line, code fence opener,
clause, horizontal line, page break or contents, table row,
a line of a repeat, and paragraph. So `- 1. text` is a bullet with a number, and `#. text` is a
clause, not a heading. A paragraph that is exactly a figure becomes a
`Figure`, and one that starts with a clause escape keeps the escape as its
first child.

### A.2 Inlines

```ebnf
inline      ::= escape | code | formula | field | record-value | link | xref | footnote
              | autolink | styled | piece | text
escape      ::= '\' [!-/:-@[-`{-~]               /* ASCII punctuation */
code        ::= '`' [^`]+ '`'
field       ::= '{{' field-name '}}'
formula     ::= '{{=' [^{}#x0D#x0A]* '}}'
record-value ::= '[[' segment '.' column ']]'
column      ::= [^][{}|\#x0D#x0A]+              /* no space at either end */
link        ::= '[' link-text ']' '(' target (sp-tab+ '"' title '"')? ')'
xref        ::= '[' link-text? ']' '(#' label ')'
footnote    ::= '[footnote:' [ #x09]* inline+ ']' /* brackets inside pair up */
styled      ::= '**' inline+ '**' | '*' inline+ '*' | '__' inline+ '__'
              | '~~' inline+ '~~' | '^' inline+ '^' | '~' inline+ '~'
              | '==' inline+ '=='
piece       ::= '[' inline* ']' '{' word ([ #x09]+ word)* '}'
autolink    ::= web | email
web         ::= ('https://' | 'http://') [^ #x09#x0A#x0D<>\]+
email       ::= [a-zA-Z0-9._%+-]+ '@' dns-label ('.' dns-label)+
dns-label   ::= [a-zA-Z0-9-]+

field-name  ::= segment ('.' segment)*
segment     ::= [a-z] [a-z0-9_]*
```

The pairing, flanking and trimming rules of
[section 4.4](#44-inlines) apply on top of this grammar.

### A.3 Formulas

```ebnf
formula-body ::= expression ('|' format)?
format       ::= sp* ('number' | 'money' | 'percent' | 'date'
                 | 'words' | 'words_and_figures') sp*
expression   ::= sp* sum sp*
sum          ::= product (sp* ('+' | '-') sp* product)*
product      ::= unary (sp* ('*' | '/') sp* unary)*
unary        ::= '-' sp* unary | operand
operand      ::= decimal-literal | field-name | call | '(' expression ')'
call         ::= function sp* '(' (expression (',' expression)*)? ')'
function     ::= 'round' | 'min' | 'max' | 'add_days' | 'add_months'
               | 'add_years' | 'days_between' | field-name
decimal-literal ::= [0-9]+ ('.' [0-9]+)?
sp           ::= [ #x09]
```

A name followed by `(` is a function call. Names are read greedily from
the characters `[a-zA-Z0-9_.]`; a name that is not a valid field name is a
syntax error.

## Appendix B. Worked example

This folio holds one document, its settings, two files of fields and one picture. A writer writes
its entries in this order:

| Order | Entry | Bytes |
|---|---|---|
| 1 | `info.json` | below |
| 2 | `text.fdoc` | below |
| 3 | `settings.json` | below |
| 4 | `fields/parties.json` | below |
| 5 | `fields/sale.json` | below |
| 6 | `assets/signature.png` | a PNG picture |

`info.json`:

```json
{
  "com.synckhub.folio": {
    "version": 1,
    "parts": [
      {
        "id": "5d0c7a3e9b1f48c2a6e4d8b07f3c1a92",
        "file": "text.fdoc",
        "name": "Share purchase"
      }
    ]
  }
}
```

`text.fdoc`:

```folio
# Share Purchase Agreement {align=center}

This agreement is made on {{sale.date}} between {{parties.seller}} and {{parties.buyer}}.

#. Sale {#sale}
   #. The Seller sells {{sale.shares}} shares to the Buyer.
   #. The price is {{= sale.price | words_and_figures}}.[footnote: The price excludes VAT.]
#. Completion
   Completion takes place under clause [](#sale).

|= Party |= Shares {align=right} |
| {{parties.seller}} | {{sale.shares}} |

![Signature block](assets/signature.png "Signed by the parties") {width=40%}
```

`settings.json`:

```json
{
  "title": "Share Purchase Agreement",
  "paper": "a4"
}
```

`fields/parties.json`:

```json
{
  "seller": "Elin Voss",
  "buyer": "Alder Basin Instruments Ltd"
}
```

`fields/sale.json`:

```json
{
  "date": { "type": "date", "value": "2027-04-15" },
  "shares": { "type": "number", "value": "600" },
  "price": { "type": "money", "currency": "GBP", "value": "450000.00" }
}
```

The document displays as:

> **Share Purchase Agreement** (centred)
>
> This agreement is made on 15 April 2027 between Elin Voss and Alder Basin
> Instruments Ltd.
>
> 1\. Sale
>
>   1.1 The Seller sells 600 shares to the Buyer.
>
>   1.2 The price is four hundred and fifty thousand pounds
>   (£450,000.00).¹
>
> 2\. Completion
>
>   Completion takes place under clause 1.
>
> | **Party** | **Shares** |
> |---|---:|
> | Elin Voss | 600 |
>
> (the picture at 40% of the text width, captioned "Signed by the parties")
>
> ¹ The price excludes VAT.

Its tree is the corpus case `spec-worked-example`.

## Appendix C. What Folio does not take from Markdown

Folio Text keeps a few spellings that people and AI tools already write:
`**bold**`, `*italic*`, `# Heading`, `[link](…)`, `> quote` and code
fences. Everything else that Markdown has, Folio either does differently or
leaves out on purpose.

| Markdown | Folio | Why |
|---|---|---|
| Consecutive lines join into one paragraph; a blank line separates paragraphs | Every line is a line; a blank line is an empty line the reader sees | What you type is what you see and print, line for line |
| Lazy continuation lines and soft breaks | None | Same |
| A trailing backslash or two spaces make a hard break | Both are text | Lines already break |
| `*`, `+` and `-` start bullets; `1.` starts an ordered list | Only `- ` starts a bullet; numbers are clause numbers with their own rules | One spelling for each thing; `*` only means emphasis |
| `---`, `***` and `___` are thematic breaks | `[line]`; `---` is text | Readable, and matches `[page break]` |
| `Heading` underlined with `===` or `---` | Text | One heading spelling |
| Front matter (`---` … `---`) at the top | None; fields live in [files of their own](#35-settings-and-fields) | One home for field values |
| `<https://…>` autolinks | Bare addresses are links | As Word does |
| Tables need a delimiter row (`\| --- \| ---: \|`) | No delimiter row; `\|=` marks header cells; `{align=right}` aligns | Every source line is a visible row |
| No joined cells; `<br>` starts a line in a cell | `\|<` and `\|^` join cells; a lone `\` starts a line | Readable, and one mark for each place |
| A pipe anywhere can make a table row | A row starts with a pipe | Prose with a pipe stays prose |
| Inline HTML | Text | The text is the document |
| Indented code blocks | Indentation means ownership by an item | Clauses nest by indentation |
| Reference links, `[text][ref]` | Not supported | One link syntax |
| `[^1]` in the sentence and `[^1]: text` on a line elsewhere | `[footnote: text]` in the sentence | A note moves and goes with its sentence |
| `___` or more underscores in a row | Text | A line to sign or fill in |
| `_emphasis_` | Text; `__underline__` is underline | Underline is common in legal text |

Folio never reads these Markdown forms from its own files. Markdown pasted
from another app is converted to Folio Text: headings, emphasis, links,
quotes, lists, code blocks, tables, footnotes and rules keep their meaning.

## Appendix D. Design decisions

These choices were made while specifying the format.

- Blank lines use ASCII space and tab. A bare CR is content. One initial
  BOM is separate trivia. All supported line endings are kept byte for byte,
  except inside a folio, where they are all LF.
- Indentation decides which item owns a line. A numbered bullet's content
  column is after both markers. A blank line ends item nesting, except
  inside a fence that has started. Indented block syntax is recognized
  where it starts. Exact-line directives allow no indentation at the root.
  Quote lines hold inline text.
- Decimal clause numbers need a dot. Parenthesized numbers can mix ASCII
  letters and digits. Literal numbers take a position in the counting.
  Nesting decides the level, and a bullet without a number still adds one.
  The last pattern of a numbering style repeats for deeper levels.
- One rule decides runs of three or more `*`.
- Each table row is one line and starts with a pipe. The first header cell
  sets its column's alignment. Each row keeps its own cell count. The pipe
  escape works inside cells, also in code. A joined cell keeps its place in
  the grid, so columns can be counted in every row, and a new line in a cell
  is a mark, so a row is still one line.
- A table or a field that comes from a sheet holds its last cells or value, and
  names its source beside them. So a document prints without its sheets.
- A fence closes with as many backticks as it opened with, or more. An
  unclosed fence inside an item ends at a shallower nonblank line.
- Figures use link-shaped syntax and fill a whole line.
- An attribute group holds words, as in a sheet and on a slide. One that means nothing
  stays and is reported, so that a slip never prints. A numbered
  item's attributes end its lead line, before its children.
- Links, targets and titles are on one line. Targets keep their source
  spelling. Empty link text is only for cross-references.

## Appendix E. Conformance corpus

The corpus in [`corpus/`](corpus) is the conformance suite. Each case is a
`.fdoc` file and the `.tree` file of its expected tree
([section 5.1](#51-the-tree)). The cases, by section:

- **4.1 Encoding and lines:** `empty`, `lf-no-final-newline`, `crlf`,
  `mixed-endings`, `bare-cr`, `bom-crlf`, `bom-only`, `bom-mid-document`,
  `blank-lines`, `unicode-accents`, `unicode-cjk`, `unicode-emoji`,
  `unicode-rtl`.
- **4.2 A line is a line:** `paragraph-contiguous`, `agreement-lines`,
  `dedented-continuation`, `paragraph-block-interruption`.
- **4.3.1 Headings:** `heading-levels`, `heading-empty`, `heading-indented`,
  `headings-invalid`, `heading-followed-by-paragraph`, `heading-attributes`,
  `heading-attributes-only`.
- **4.3.2 Paragraphs:** `paragraph-trailing-space`,
  `paragraph-trailing-backslash`, `paragraph-final-backslash`,
  `paragraph-even-slashes`.
- **4.3.3 Bullets and clauses:** `bullets`, `bullets-nested`, `bullets-tabs`,
  `asterisk-is-prose`, `underscores-to-sign`, `blank-ends-nesting`, `spec-items`, `clause-child-paragraph`,
  `nested-clauses`, `nested-numbered-bullet`, `nested-non-item-blocks`,
  `literal-decimal`, `literal-parenthesized`, `literal-spelling`,
  `literal-non-numbers`, `number-escaped`, `number-in-heading-and-bullet`,
  `automatic-numbers`, `automatic-number-in-heading-and-bullet`,
  `automatic-number-invalid`, `spec-clauses`.
- **4.3.4 Quotes:** `quote-flow`, `quote-markers`, `quote-two-lines`,
  `nested-quote-dedent`.
- **4.3.5 Code fences:** `fence-info-and-literal-content`,
  `fence-match-width`, `fence-double-inline`, `fence-nested-dedent`,
  `fence-unclosed`, `spec-fence`.
- **4.3.6 Tables:** `table-leading-pipe`, `table-no-header`,
  `table-header-row`, `table-two-header-rows`, `table-header-column`,
  `table-one-column`, `table-alignment`, `table-width`, `table-invalid-attributes`,
  `table-escaped-pipe`, `table-escaped-equals`, `table-ragged-empty-cells`,
  `table-adjacent`, `table-next-block`, `spec-table`,
  `table-joined`, `table-joined-text`, `table-line-breaks`, `spec-table-joined`,
  `spec-table-lines`, `table-source`, `table-source-invalid`,
  `spec-table-source`, `table-cell-look`, `spec-table-cell-look`,
  `table-row-look`, `table-row-look-crlf`, `spec-table-whole-look`.
- **4.3.7 Figures:** `figure`, `figure-without-caption`,
  `figure-empty-alt-caption`, `figure-escapes`, `figure-invalid`,
  `figure-adjacent-prose`, `figure-crop`, `spec-figure`.
- **4.3.8 Page breaks, lines and contents:** `contents`, `contents-look`, `contents-look-invalid`, `spec-contents`, `spec-contents-look`,
  `page-break`, `page-break-exact`,
  `horizontal-line`, `horizontal-line-exact`, `spec-page-break-and-line`.
- **4.3.9 Headers, footers and what stands apart:** `headers-and-blank-lines`, `headers-invalid`,
  `text-box`, `text-box-invalid`, `spec-headers`, `spec-text-box`.
- **4.3.10 Attributes:** `attributes-ordered`, `attributes-whitespace`,
  `attributes-invalid`, `attributes-duplicate`, `attributes-large-start`,
  `attributes-on-bullets`,
  `paragraph-attributes-on-first-line`,
  `paragraph-attributes-on-second-line`, `attributes-look`,
  `spec-attributes`, `spec-attributes-look`, `line-look`, `line-look-invalid`, `spec-line-look`,
  `language`.
- **4.3.11 Text that repeats:** `repeat`, `spec-repeat`.
- **4.3.12 Boxes:** `box`, `box-invalid`, `spec-box`.
- **4.4.1 Styling and code:** `inline-styles`, `inline-styles-nested`,
  `inline-styles-open-together`,
  `inline-styles-nearest`, `inline-styles-crossing`,
  `inline-styles-unmatched`, `inline-styles-unicode-space`,
  `inline-scripts`, `inline-code`, `inline-code-unmatched`,
  `inline-code-line-boundary`.
- **4.4.2 Pieces of text:** `piece`, `piece-invalid`, `piece-in-table`,
  `spec-piece`.
- **4.4.3 Links and cross-references:** `link`, `link-escaped`,
  `link-malformed`, `link-cross-references`.
- **4.4.4 Web and e-mail addresses:** `link-bare-addresses`,
  `spec-addresses`.
- **4.4.5 Footnotes:** `footnote`, `footnote-paragraphs`, `footnote-brackets`,
  `footnote-is-text`, `footnote-without-text`, `footnote-in-cell`, `spec-footnote`.
- **4.4.6 Fields and 4.5 Formulas:** `fields`, `fields-invalid`,
  `formulas`.
- **4.4.7 Escapes:** `escapes`, `no-html`.
- **4.4.8 Pictures in a line:** `picture-in-line`, `picture-in-line-invalid`,
  `spec-picture-in-line`.
- **5.3 Numbering:** `spec-numbering`, `spec-heading-numbers`.
- **5.8 Defined terms:** `spec-defined-terms`.
- **Whole documents:** `prose-decision-memo`, `prose-field-report`,
  `prose-named-reference`, `prose-queue-observations`,
  `prose-weekend-lending-notes`, `spec-worked-example`.

Every `folio` example in this document is also a corpus case, and a test
checks that they stay identical.

## Appendix F. Change log

- **1.0.0** (December 2026): version 1 of the package, and the first definition of
  Folio Text, of sheets and of presentations.
