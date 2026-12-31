# Sheets

A **sheet** (`.fsheet`) is a page of texts, grids, tables and reports, as UTF-8 text. It
is a part of a [folio](spec.md), beside documents and other sheets, or a file by itself.
All the sheets of a folio are one calculation.

This is meant to be enough to write a program that reads and writes them. The code is
`crates/sheet-format`; `folio guide` prints the same in one page, for agents.

## 1. A sheet

A sheet is its **sections**, one under another. Everything that it says is in one of them.

```sheet
::: text Introduction
# Completion statement

What each seller receives, after the escrow.
:::

::: grid Sellers {rows=4 columns=4 freeze=A2}
A {width=180}
C:D {format="£#,##0.00" width=140}
1:1 {bold fill=#f0f4fa}

name Escrow = D3
C2:C3 = B2*1200000
check C4 = SUM(C2:C3)

| Seller | Share | Price | Escrow
| Anna Ruiz | 0.4 | | =C2*10%
| Ben Cole | 0.6 | | 70000
| Total | =SUM(B2:B3) | =SUM(C2:C3) | =SUM(D2:D3)
:::
```

- A section starts at a line that begins with `:::` and has more on it:
  `::: kind Name {options}`. The kinds are `text`, `grid`, `table`, `report`,
  `chart` and `buttons`.
- It ends at a line with only `:::`. If the next section starts first, the one
  before it has no end and cannot be read.
- Between the sections there are only empty lines, which mean nothing. Any other line there
  cannot be read, as a section that is wrong.
- Empty lines inside a grid, a table or a report mean nothing. Spaces at the start and the end
  of a line mean nothing either. In a text all of it counts.
- Only grids have options: `rows`, `columns`, `freeze` and `lines`.

**A section that cannot be read** stays in the file as it is, byte for byte, and
the program says on which line it stopped and why. The rest of the sheet works.

**A word in `{…}` that is not known**, or a value that one cannot have, does not
stop anything. It stays in the file as it is written, does nothing, and `check`
reports it: "`glow=3` is not known here and does nothing". So a program can open
what a newer one wrote.

**Bytes.** A program must not change what an edit does not change. A section
that nobody edited keeps its bytes. In one that was edited, each line that
still says the same keeps its spelling. New lines use the standard spelling
that this document shows, with the line ending of the file, which in a folio is LF.

### 1.1 Names

The name of a section is used once in the folio, over all sheets, whatever its
capitals. So is the name of a column in its table. Both have 1 to 31
characters, do not start or end with a space or `'`, and do not contain control
characters or any of `\ / * ? : [ ] { } | = ! " @ #`.

### 1.2 Rows

A line that starts with `|` is a row. Each `|` starts a cell, except one at the
end, which closes the last cell: `| a | b` and `| a | b |` are the same two cells.
It is needed only after a last cell that is empty: `| a | |` has two cells, and
`| a |` has one. Spaces around the text of a cell mean nothing.

In a grid, empty cells at the end are left out, and a row of empty cells is `|`.

| Written | Is |
|---|---|
| `\|` | a pipe |
| `\n` | a new line |
| `\t` | a tab |
| `\\` | a backslash |
| `\` and a space | a space that is not left out |

Before anything else, `\` is itself.

### 1.3 Values

A cell holds the first of these that its text is:

1. nothing;
2. after `'`, the rest as text: `'00123`;
3. after `=`, a formula (section 5);
4. `TRUE` or `FALSE`;
5. an error of Excel, such as `#N/A`;
6. a number, a date or a time;
7. text.

A **number** has digits, at most one `.` and an exponent if needed: `4000`,
`-0.5`, `1e-9`. With a zero in front (`007`) or more than 15 digits it is a code,
so it is text. These spellings also bring a format, which counts only where
nothing else gives the cell one:

| Written | Is | Format |
|---|---|---|
| `7.5%` | 0.075 | `0.0%` |
| `1,250` | 1250 | `#,##0` |
| `£1,250.50` | 1250.5 | `£#,##0.00` |
| `1,250 €` | 1250 | `#,##0 €` |
| `2026-12-23` | that day | `yyyy-mm-dd` |
| `2026-12-23 14:30` | that moment | `yyyy-mm-dd hh:mm` |
| `14:30` or `14:30:05` | that part of a day | `hh:mm` |

**Marks around the words of a cell are its look**, and never a part of what it holds:

| Written | Is |
|---|---|
| `**1,240**` | the number 1240, bold |
| `**=SUM(B2:B3)**` | a formula, whose result is bold |
| `Pay **now**` | the text `Pay now`, with one bold word |
| `==Due==` and `===A1*2==` | a text and a formula, highlighted |
| `H~2~O` and `m^2^` | texts with a lowered and a raised `2` |
| `` `=A1*2` `` | the text `=A1*2`, in the letters of code |

They are those of [Folio Text](spec.md#441-styling-and-code), all eight, read in the same way and
written in the same order: `**` bold, `*` italic, `__` underline, `~~` strike, `==` highlight, `^`
superscript, `~` subscript and `` ` `` code. Those around the whole cell are taken away first, and
then the list above says what is left; what is in code is a text. Within a formula there are none:
`*` multiplies. A cell that starts with `=` is a formula, unless it starts with a highlight that
closes. Within the text of a cell a `\` before one of these signs makes it the sign itself, so
`2\*3\*4` is the text `2*3*4`; before anything else it is a `\`. Links and pieces of text are no
part of a cell. In a table a cell that a person types has marks too, and the name of a column
has none.

Days are counted from 30 December 1899, as in Excel. Dates before 1 March 1900
are text, because Excel counts a 29 February 1900 that never was. `1.250,50` is
text: it could be read in two ways.

**Results are never in the text.** They are calculated when it is opened. A
folio keeps those it was saved with beside it, to compare (section 7).

### 1.4 Text

What stands between `::: text Name` and `:::` is [Folio Text](spec.md), with its headings, lists
and tables. A sheet has as many texts as somebody wants, one after another or between the others.

- The program calls a new one `Text`, then `Text 2`. The name is on the page of the sheet, and
  is not printed.
- A section ends at the first line that begins with `:::`, also inside a block of code. So a line
  of the text that begins with `:::`, or with `\` signs and `:::`, has one more `\` in front in
  the file: `\:::`.
- It has no cells. A formula or a `select` that names it is an error.

## 2. Grid

Free cells. The first row is 1 and the first column A. Before the rows come lines
that speak of cells, in any order except that a later look wins.

A **range** is a cell `B2`, cells `B2:D9`, columns `A` or `C:D`, or rows `1:1`.

| Line | Meaning |
|---|---|
| `B2:C5 {bold}` | How cells, columns or rows look (section 6). |
| `C2:C9 {color=red} when C2<0` | How they look while something is true (section 6.1). |
| `C2:C9 = B2*2` | One formula for many cells, written for the first. It moves along as if it were copied. What a row holds in one of these cells wins. |
| `name Rate = B2` | A name for a cell, a range, a number or a formula. It starts with a letter or `_`, has letters, digits, `_` and `.`, and is not the name of a cell. |
| `check B9 = B20` | Must be true. Two numbers that differ by less than 0.000001 are equal here. Of a formula with several results, each must be true. |
| `loop D2:D31` | Here formulas may depend on themselves. |
| `loop D2 {start=1}` | The same, and the repetition starts from 1 and not from 0. |
| `print A1:F40 {fit=width}` | How the grid goes on paper (below). |
| `vary C3:E9 {across=B1 down=Terms!B2}` | A sensitivity table (below). |
| `array B2:B9 = A2:A9*2` | One formula whose results fill the cells. |

**Options.** `rows` and `columns` are the size on screen. A grid is never
smaller than what is written in it, and has at most 1,048,576 rows and 16,384
columns. Where more rows or columns are written than they say, somebody added
them in the text, and the lines above the rows may speak of the wrong cells. All
is read, and `check` reports it until it is settled. Other edits do not settle it:
the program keeps the difference, so if it adds a row to a grid with four that
says `rows=3`, it writes `rows=4`. If then the last rows are empty, it writes them
as `|`, and empty places at the end of the first row for columns, so that the size
is not lost. Empty places at the end count only in a grid that says `columns`.
Whoever adds rows in the text looks at those lines, and then corrects `rows`. In
the program one says "The Size Is Right". Deleting the last rows, those above the
number, settles it too.
`freeze=B2` keeps what is above and left of B2 in view. `lines=no` hides
the lines between the cells.

**Loops.** A formula that depends on itself is an error, `#CIRC!`, unless one of
the cells of the loop is in a `loop` line. Then the cells of the loop are
calculated again and again, from their start, until no result changes by more
than one part in 10¹², at most 1,000 times. A loop that does not settle is an
error that `check` reports.

**Sensitivity tables.** In `vary C3:E9 {across=B1 down=Terms!B2}` the formula is in
the corner, B2. Each cell shows what that formula gives if B1 holds the value
above the cell, in row 2, and `Terms!B2` the value at its left, in column B. An
input is a cell of any grid, or its name. One of the two can be left out.

```sheet
::: grid Loan {rows=6 columns=4}
B2 {format="0.0%"}

name Amount = B1
C6:D6 = B6+1
vary B5:B6 {down=B2}

| Amount | 100000
| Rate | 0.05
| Interest | =Amount*B2
| | =B3
| 4%
| 6%
:::
```

**Paper.** One line `print` says what a grid does on paper, and each part of it can be left out:

| Written | Meaning |
|---|---|
| `print A1:F40` | Only these cells are printed, or whole columns `A:F` or rows `1:40`. Then nothing else of the sheet is, except what other grids say so of. |
| `fit=width` or `fit=page` | All the columns, or all the cells, get as small as one page needs. |
| `paper=landscape` or `paper=portrait` | How the pages lie. They are the same for the whole sheet, and the first grid that says it decides. |
| `break="13 25 F"` | Rows 13 and 25 and column F start a new page. |
| `letters` | The letters of the columns and the numbers of the rows are on every page. |

Without it the program chooses: it makes the cells smaller while they can be read, then turns the
page, and then puts columns on more pages. With `fit=width` columns do not start a page, and with
`fit=page` nothing does. The rows and columns that `freeze` keeps in view are on every page. When
rows and columns come or go, the program writes the new places.

### 2.1 What lies on the cells

A chart, a picture, a text, a shape or a line can lie on the cells of a grid. It is written as
on a [slide](slides.md#2-things), between the lines above the rows, and its words go two spaces
in. What comes later in the text lies on top.

```sheet
::: grid Sales {rows=18 columns=8}
[window A1:C5] {at=E1:H9 show=column title="=A1"}
[text] {at=A8:C10 fill=accent-20 border=thin}
  The **second** half was better.
[line] {at=C9 to=E5 border="medium accent" arrow}
![The office](assets/office.jpg) {at=E11 width=240 height=160}

| Month | Units | Price
| Jan | 12 | 14
| Feb | 15 | 14
| Mar | 21 | 15
| Apr | 25 | 16
:::
```

| Attribute | Value |
|---|---|
| `at` | The cells that it covers, `F2:L18`. It moves and stretches with them. With `width` and `height`, in pixels, `at=F2` is only where it starts, and it keeps its size. A line starts in the middle of this cell. |
| `to` | The cell in whose middle a line ends. |
| `inset` | `left,top,right,bottom`, in pixels: how far its sides are inside of those cells. For a line, how far it starts from the left upper corner of `at` and ends from that of `to`. |

- Every one needs its `at`. The other attributes are those of a slide, but `box`, `layer`,
  `group`, `name` and the animations do nothing here, and `check` says so.
- Cells of the same grid need no name before them. When rows, columns or sections move or get
  another name, the program writes the new place. A place whose cells are deleted has `#REF!`
  after it.
- Words are in the font of the sheet and of 11 points, unless they say something else.
- Charts that are meant to be read by themselves stand in [a section of charts](#charts), on the
  page like a text.

## 3. Table

Records that have the same columns. First the columns and the checks, one on each
line, then the records.

```sheet
::: table Payments
Date {date}
Client
Status {choice="Open, Paid"}
Amount {money=GBP total=sum}
Tax = Amount * 0.2
Total {format="£#,##0.00"} = Amount + Tax
check Amount > 0

| 2026-11-03 | Alder | Paid | 1250
| 2026-11-04 | Birch | Open | 480
:::
```

- `::: table Payments {head=#1f4e79 bands=#e9edf2}` has a colour behind the names of its columns,
  and behind every second record of those that are seen. The names are white on a dark one. A fill
  of the column wins over the bands, and so does one with a condition.
- A column is `Name`, `Name {look}`, or either with `= formula` or with
  `? question` (3.2). A formula is calculated for every record. It names other columns; a name that is not
  letters, digits and `_` goes in brackets, `[Unit price]`.
- Cells of another section are the same for every record, with `$` or without:
  `Hours * XLOOKUP(Lawyer, Rates!A2:A4, Rates!B2:B4)`.
- The name at the start of its line can be in brackets too. Only a name whose
  first word is `check` needs them, `[check digit]`, because the line would be a
  check.
- One word of [its look](#60-what-cells-hold) says what a column holds: `{number}`, `{money=GBP}`,
  `{percent}`, `{date}`, `{time}` or `{yesno}`. Without one it holds text, and there `2026` and
  `00123` stay as they are written.
- `{file}` says that a column holds the path of a document, from the folder of the
  folio and with `/` between folders: `contracts/alder.pdf`. `assets/…` is first
  looked for inside the folio. A path that begins with `/` or has `..`, a web
  address, a hidden file or folder, or a link that leads out of the folder is never
  read.
- A `{file}` column can also name a **document of the same folio**, by its file,
  `Agreement.fdoc`, or by its name, `Agreement`, if no other document has it, whatever
  the capitals. It comes before a file with that path. It is read as it prints: without
  markup, with the values of its fields, and with the whole number of each clause,
  `8.4(a)`. The numbers go on from the documents before it.
- **A value that does not fit is kept**, and reported.
- A record has a place for each column **without** a formula, in their order, also
  where it is empty: `| 2026-11-05 | Alder | | |`. One with fewer is read as if the
  empty ones were at its end, and `check` reports it: a column that somebody added
  in the text moves the values of every record. It stays as it is, and is reported,
  until somebody edits that record, or the program adds, deletes or moves a column.
  Only the places of questions at the end can be left out. One with more values cannot
  be read.
- `total=` is `sum`, `average`, `count`, `min` or `max`, and is shown below the last
  record.
- A `check` holds for every record.
- `Amount {color=red} when Amount<0` and `{fill=#fff2cc} when Status="Open"` are looks
  that depend on the value of a column (section 6.1).

In the grid of letters and numbers that people see, the names are row 1 and the
first record is row 2.

### 3.1 Tables that are related

One column of a table can name each of its records, and a column of another table can hold those
names.

```sheet
::: table Clients
Name {key}
Email

| Alder | ana@example.org
| Birch | ben@example.org
:::

::: table Invoices
Date {date}
Client {in=Clients}
Amount {money=EUR}

| 2026-11-03 | Alder | 1250
:::
```

- `{key}` is the column that names each record: something that people read, such as a name or the
  number of a contract. A table has at most one. `check` reports a record without a name, and a name
  that two records have.
- `{in=Clients}` says that each value is a name in the `{key}` column of the table `Clients`,
  which can stand in any sheet of the folio, or be the table itself. Between quotes if it has spaces:
  `{in="Open clients"}`. An empty value names no record.
- Capitals make no difference, and a number is the same however it is written.
- `check` reports a value that names no record. As everywhere, it is **kept**, so that two people who
  work apart can always merge what they did.
- Both go together with what the column holds: `Number {number key}`.
- Another name for the table changes `in`. Another name for a record is changed in the others only when
  somebody says so.
- The program offers the names to choose from. It writes nothing of the other record: a report joins
  the tables, `from Invoices left join Clients on Clients.Name = Invoices.Client`, and a formula reads
  them with `XLOOKUP(Client, Clients[Name], Clients[Email])`.

### 3.2 Columns with a question

After the name of a column, `=` calculates and `?` asks. An AI answers the question
for each record, and the answer is typed in the record as any other value.

```sheet
::: table Contracts
Paper {file}
Price {number} ? What is the total price in [Paper]?
Law ? Which law governs [Paper]?
Risk {choice="Low, High"} ? How risky is a contract of [Price] under the law of [Law]?
Tax = Price * 0.2

| contracts/alder.pdf | 4000 | England | Low
| contracts/birch.pdf | | | |
:::
```

- The question is everything after the `?`, to the end of the line. A `{file}` column
  has none.
- A name in brackets is a column that the question reads. It can be a calculated one,
  or another question, which is then answered first. Without brackets it reads all
  columns before it that are typed and have no question.
- `check` reports a question that names a column that is not there, that needs its own
  answer, or that reads nothing.
- Renaming a column renames it in the questions of its table.
- An answer cannot come from a document of the folio that shows it, or that shows what
  is calculated from it ([its values](spec.md#values-from-a-sheet) and its tables), also
  by way of other documents. Such a question is not asked for that record, and `check`
  reports it. A value that a person typed comes from no document.
- **Nothing is asked by itself**: not when a folio is opened, calculated or saved.
  Somebody asks, and an AI answers with the tools of `folio guide`.

An answer is in one of five states:

| State | When |
|---|---|
| to ask | the cell is empty |
| answered | the value is the one that was answered |
| out of date | the question, or what it read, is not the same any more |
| not found | it was asked, and what it read does not say it |
| by a person | the value is another than the one that was answered, has no answer beside it, or a person confirmed it |

Only the first and the third are asked again. What a person typed or confirmed is
never replaced without saying so. Where the answers come from is beside the text
(section 7).

### 3.3 Tables with a question

A line that begins with `?`, before the columns, asks for the records themselves: each
thing that an AI finds in the documents is a record.

```sheet
::: table Obligations
? Every obligation: the clause, who has to do what, and by when, in [Agreement], [Schedule 1 · Fees]
Clause
Who
What
By when
Risk {choice="Low, Medium, High"} ? How serious is it if [Who] does not do [What]?

| 3.2 | Client | Pay undisputed amounts | 30 days after the invoice arrives | High
:::
```

- A table has one such line at most.
- A name in brackets is what it reads: a document of the folio, a file, or another table
  with a `{file}` column, whose documents are all read. Without a name in brackets there
  is nothing to read, and `check` says so.
- What is found fills the columns that have no question and no formula. A `{file}` column
  gets the document. A column whose values are records of the table that was read,
  `{in=Contracts}`, gets the record that the document belongs to.
- What is found are ordinary records. Nothing else in the file says that they were found.
- **Nothing is looked for by itself**, as with the questions of columns.
- **Finding again changes no record.** What is new, changed or not there any more waits
  as a suggestion until a person decides. What a person deleted or left out is not
  suggested again. The suggestions are beside the text (section 7).

## 4. Report

The answer to a question over tables, grids and other reports, or the result of a
formula. Nobody types in it, and only the question is in
the file. It can also be a [text that an AI writes](#a-text-that-an-ai-writes).

```sheet
::: report Open by client
Due {format="£#,##0.00"}

select Client, sum(Total) as Due
from Payments
where Status = 'Open'
group by Client
order by Due desc
:::
```

- First its lines, in any order: the looks of its columns, by name, each on a
  line, also those that depend on a value (section 6.1); `across Column`; and `totals`. The
  question starts at the line that
  begins with `select`, `with`, `=` or `?`, unless that is all the name of a column and
  its look: `Select {bold}`. The look of a column called `across`, `totals` or `chart` has
  its name in brackets: `[across] {bold}`.
- A column without a `format` has that of the column it shows, adds up (`sum`, `total`)
  or is the lowest or highest of (`min`, `max`). An average and a calculation have none.
- The question is one `select` of SQLite. It reads tables, reports and grids by their
  name; a name with spaces, or that is a word of SQL such as `Order`, goes in
  double quotes. It cannot change anything.
- A grid is read by the names in its first row, as it shows them: a column without a name
  there is not read, and `[`, `]` and a second `Total` are as in the results of a formula,
  below. The other rows are its records, without those that are empty, and without the last one if
  it adds up a column: `=SUM(B2:B9)` in `B10`.
- Text is text, a number is a number, a date is text such as `2026-11-03`, yes and
  no are 1 and 0, and an empty cell is `null`.

### Columns from values

```sheet
::: report Payments by client
Paid {format="£#,##0.00"}
across Client

select strftime('%Y-%m', Date) as Month, Client, sum(Total) as Paid
from Payments
group by Month, Client
:::
```

- `across Client` makes a column of each value of that column, in the order in
  which they come first in the answer. The last column of the answer has the
  values. The others stay at the left and make the rows. What is not there is
  empty.
- The columns are called what the values show; an empty one is `Empty`. The look of
  the column of values, here `Paid`, is that of all the new ones, and a line with
  the name of one of them, `Alder {bold}`, adds to it. So is a look that depends on
  a value: in `Paid {color=red} when Paid<0`, `Paid` is the value of each new column,
  and `scale` goes from the lowest of them all to the highest. A condition can name
  the new columns too: `Alder {bold} when Alder>Birch`.
- Two values for one place are an error, and so are more than 200 columns.

### Totals

```sheet
::: report Payments by year
across Status
totals below right groups

select strftime('%Y', Date) as Year, Client, Status, sum(Total) as Paid
from Payments
group by Year, Client, Status
:::
```

- `totals below` adds a last row for all the records, `right` a last column for all that goes across, and
  `groups` a row after each group of the first columns, here one for each year. One line has those that are
  wanted.
- They are not sums of what is seen. The question is asked again with fewer columns in `group by`, so the total
  of an average is the average of all the records.
- So the question has to read one section, group it by the first columns and add up the last ones, as this one
  does. Any other with `totals` is an error.
- The word `Total` stands in the first column that the row adds up. Totals are bold.
- `folded | 2026 | Alder`, on a line of its own, folds a group: its rows are hidden, and its total is seen. It has the
  value of the group in each of the first columns, as a row does. Each folded group has its line, and one that the
  report does not have now does nothing. So does any of them without `totals groups`.
- What is folded is only hidden: totals, formulas and charts are the same.
- A chart leaves out totals. `Report[Paid]` leaves out the last row, as in a table, but has the rows of the
  groups. A question that reads the report gets no totals.

### A formula instead of a question

```sheet
::: report Shares
= Sellers!A1:B3
:::
```

- A formula as in a grid (section 5), on one line, that gives several cells, such as
  `= Plan!A1:G3`, or `= TRANSPOSE(Plan!A1:G3)` where the years go from left to
  right. Formats and dates of the cells that it shows stay.
- Its first row has the names of the columns, as they are shown, so a year is the
  name `2026`. A column without a name is `Column 1`, by its place. The second
  `Total` is `Total 2`. `[` and `]` become `(` and `)`.

### A text that an AI writes

```sheet
::: report Note for the client
? Say in three sentences who still owes money, from [Open by client].
---
Alder still owes £1,500, due since 3 November.
:::
```

- What follows `?`, to the line `---`, is the question. It can have several lines.
  After that line is the text, to the closing `:::`. While nobody has written it there
  is no `---`.
- A name in brackets is a section of any sheet, which the question reads whole: a grid,
  a table, a report or another text. `[Two words]` needs no quotes. It names at least
  one, and `check` says so if not. To read some cells of a grid, make a report
  `= Plan!A1:G3` and name that one. Renaming a section renames it in the questions.
- The text is Folio Text, written as in [any other text](#14-text).
- It has no cells. A formula or a `select` that names it is an error, and `across`
  and looks do nothing in it; `check` reports them.
- A text that reads itself, also through other texts, is an error.
- It is asked, written and out of date as the answers of section 3.2, but it is never
  "not found": the text says so. It is out of date when the question is another or a
  reader would see something else in what it reads: another value, format, total or
  name of a column. The name of a section can change, and so can what is after the
  ninth digit of a number without a format. The texts come after the questions of the
  tables that they read.
- `check` names each number in the text of an AI that is not in what it read, nor
  rounded from one that is, nor the total of a column, nor in the question. Dates, years,
  places in an order and counts up to 12 are not looked at.

### Charts

```sheet
::: chart Payments in pictures
[window Payments by client] {show=stacked title="Payments by month"}
[window Sellers!A1:B3] {show=pie width=300}
:::
```

- A section of charts has one or more, each written as [a window](slides.md#3-windows) that says
  what it draws: a table, a report, or the cells of a grid with the name of the grid. What a chart
  can say of its look is [the same everywhere](slides.md#31-how-a-chart-looks).
- The charts stand side by side from left to right, in this order, and below each other where
  there is no room. All of them together are 976 pixels wide.
- `width` and `height` are in pixels: 480 and 288 for a chart that does not say them, and 232 and
  120 for a big number. A chart has no `at`, `to`, `inset` or `turn`.
- `show` is the kind: `column`, `stacked`, `shares` (each column is 100%), `bar`, `stacked-bar`,
  `shares-bar`, `line`, `area`, `stacked-area`, `pie`, `doughnut`, `scatter`, `waterfall`,
  `timeline` or `number`. Without it the chart has columns.
- The first column has the labels. Each other column of numbers is a series, in its format. A pie
  and a waterfall draw the first one. In a waterfall, a value that is the sum of those before it is
  a total and stands on zero.
- A timeline has a row for each record, in their order, with its name at the left: the first column
  of words, wherever it stands. The first column of dates is where it begins, and the second one,
  if there is one, where it ends, which is a part of it. A record with one date is a point. A line
  marks today where today is among the days that it shows.
- `number` is one big number: the first one, in its own format. The second one, if there is one,
  stands small below it with its name, and with how much more or less the first is, in percent;
  dates and percentages have no such difference. The two are the first records of a column, or the
  first columns of one record. Without a `title`, the name of the first number is above it.
- No formula and no question can read a section of charts.

### Filter buttons

```sheet
::: buttons Which payments
Payments[Status] = "Open", "Late"
Payments[Date] by month and year = "2026-11"
Payments[Client]
:::
```

- Buttons choose which records the reports of their sheet read. Each line is a column of a table, a
  report or a grid, and after `=` stand the values that are on. Without `=` all records are read.
- A record is read if its value is on in every line about its section.
- Every report **on the same sheet** that reads this section reads only these records, also when its
  question does not name the column. So does a report that reads it through another report, and a
  chart of a report. Nothing else changes: the section itself, formulas, and reports on other sheets
  have all records.
- A text is written in double quotes, and a `"` in it twice. A number is written without them, a day
  as `"2026-11-05"`, and `""` is an empty value.
- `by year`, `by quarter`, `by month` and `by month and year` choose by a part of a day: `2026`, `4`,
  `11` and `"2026-11"`.
- A line about a section or a column that is not there chooses nothing, and the check says so.

## 5. Formulas

Those of Excel, always with English names, `,` between arguments and `.` for
decimals. Differences:

- `Sellers!B2` is a cell of the section Sellers, in any sheet.
- `Payments[Total]` is a column of a table or a report, without its name and its
  total.
- A name of a grid can be used anywhere. Where two grids have the same, the own one
  is meant; `Terms!Rate` says which.

A document of the same folio names what it shows of a sheet in the same words, in
[its fields](spec.md#35-settings-and-fields) and in [its tables](spec.md#436-tables).

A formula names a field of the folio by its whole name, as a document does:
`=price.total * 10%`. Its value is what the field has: money and numbers are
numbers, a percentage of 7.5% is 0.075, a date is a date, and yes or no is
`TRUE` or `FALSE`.

- A field that comes from a cell is that cell, and a calculated one is
  calculated from what its fields have now. So fields and sheets are one
  calculation. If they need each other, that is an error that names every
  step: `Offer!B4 → price.total → Offer!B4`.
- Money is rounded to the digits of its currency when it goes into a field, and
  the formula has that value.
- A field without a value is as an empty cell. A name that no field has is
  `#NAME?`.
- A [calculation with inputs](spec.md#calculations-with-inputs) is a function: `=price.penalty(30, B2)`.
  A field without a value in its formula leaves its result empty. A function of
  the sheet with the same name wins over it.
- A column of the same table and a name of the same grid win over a field.
- A field that gets another name gets it in the formulas too.

## 6. Looks

`{…}` holds words with a space between them: `bold`, or `size=14`, or
`format="0.0%"`. A value with spaces, `{`, `}`, `"` or `\` goes in double quotes,
where `\"` and `\\` stand for a quote and a backslash. `bold=no` takes away what an
earlier line gave.

| Attribute | Value |
|---|---|
| `bold` `italic` `underline` `strike` `wrap` | alone |
| `font` | a name |
| `size` | points, a whole number; 11 when nothing is said |
| `color` `fill` | a colour, or `none` |
| `scale` | two or three colours, a bar or icons, by how high a number is among the others (section 6.1) |
| `align` | `left`, `center`, `right`, `justify`, `fill`, or `across` (centred over the empty cells that follow) |
| `vertical` | `top`, `middle`, `bottom` |
| `turn` | whole degrees from -90 to 90, clockwise as on slides: `-90` reads upwards, `90` downwards, `-45` slants up |
| `indent` | a whole number |
| `border` | a line: `thin`, `medium`, `thick`, `double`, `dotted` or `dashed`, and a colour: `"thin #888888"` |
| `top` `right` `bottom` `left` | the same, for one side |
| `text` `number` `money` `percent` `date` `time` `yesno` | what the cells hold (section 6.0): only one of them. `money` has its currency, `money=EUR`, and `yesno=box` is a box to tick |
| `key` | alone, of one column of a table: it names each record (section 3.1) |
| `in` | of a column of a table: the table whose records it names, `in=Clients` (section 3.1) |
| `format` | a number format of Excel |
| `lock` | alone, or `no`: what is in the cells cannot be changed until they are unlocked. It is no protection of the file, whose text anyone can change |
| `choice` | what can be chosen: `"Open, Paid"`, or `"=Lists!A1:A9"` |
| `link` | a web address, or `#` and the name of a section (section 6.2) |
| `language` | the language of the text of the cells, as in a [document](spec.md#439-attributes): `es`, `es-ES`, `none` for names and codes whose spelling nobody checks, or `folio` for that of the folio, which is also what a cell has when nothing is said. Numbers and dates keep that one |
| `merge` | alone: the cells of the range are one |
| `width` | of columns, in pixels |
| `height` | of rows, in pixels |
| `level` `folded` | of rows and columns: in how many groups they are, and whether the group is closed |
| `hidden` | of rows and columns, alone; with a condition it is a filter (section 6.1) |

The words mean what they mean in a [document](spec.md#439-attributes): the same colours by the
same names, such as `red`, `accent-20` or `#1f4e79`, and the same lines. A sheet has no other
lines than those six, which are the ones of Excel, and its accent is that of a document.

What the cells hold comes first, and then `key`, `in` and `total`. These three and `file` are only for
tables.

**Bold cells.** Some words, or one cell, have marks around them (section 1.3). A whole row, a
column or a block of cells has one line, as `1:1 {bold}`, and so do cells that are empty. Both can be
read anywhere, and a program writes the shorter one. Italic, underlined and struck cells are the
same. The other marks have no such line, and each cell has its own. A cell with marks and a line has what both say.

**The standard spelling** writes them in the order of this table, with `border`
for four equal sides, `format`, `choice` and `link` always between quotes, and
colours as `#` and six small letters and digits.

### 6.0 What cells hold

A column of a table, and the cells, rows and columns of a grid, can say what they hold. The list is
the one that [fields](spec.md#field-values) have:

| Word | Written | Shown |
|---|---|---|
| `number` | `1250.5` | `1250.5` |
| `money=EUR` | `1250.5` | `€1,250.50`, or `1.250,50 €` in a folio in Spanish |
| `percent` | `7.5%`, which is 0.075 | `7.50%`, and in a grid with the decimals that it is written with |
| `date` | `2026-12-31` | `31/12/2026` in the order of the `language` of the folio, and as it is written where that says none |
| `time` | `14:30` | `14:30` |
| `yesno` | `yes` and `no`, or `TRUE` and `FALSE` | Yes and No, in the [language of the folio](spec.md#55-fields-and-formulas) |
| `yesno=box` | the same | a box to tick |

- The value never changes with how it is shown: a yes is the `TRUE` of a formula, and a date is a day.
- A `format` says how these cells show it instead: `{percent format="0%"}`.
- `{text}` takes away what the row or the column of a cell of a grid says. A cell of a grid of which nothing
  says what it holds can have anything, with the format that its spelling brings (section 1.3).
- **A value that does not fit is kept as it is written**, and `check` reports it: a word among amounts, an amount in dollars
  among those in euros, or an hour among days. In a grid, words above the first value of a column are its
  headings.

### 6.1 Looks that depend on a value

A look, `when`, and a formula:

```
C2:C9 {color=red} when C2<0
```

- In a grid the formula is written for the first cell, and moves along as if it were
  copied. `$` keeps a row or a column fixed: `A2:F9 {bold} when $F2="Total"`.
- In a table and a report the line starts with the name of a column, or with the look
  for the whole record. The formula names columns, as that of a calculated column.
  A line for a column that is not there now stays, and `check` reports it.
- The look counts where the formula gives `TRUE` or a number that is not 0. One that
  cannot be read, or that gives an error, a text or several values, does nothing there,
  and `check` reports it.
- It can have `bold`, `italic`, `underline`, `strike`, `color`, `fill`, `format`, the
  borders and `hidden`. Others do nothing, and `check` reports them.
- Of several that are true, each adds what it says, and a later line wins.

`hidden` is a filter: it leaves out the rows in which the formula is true, in the app, on paper
and in what is copied.

```
{hidden} when Status<>"Open"
A4:F90 {hidden} when $D4<>"Open"
```

- The first is of a table or a report, and the second of a grid with its headings in row 3. The
  formula counts once for each row, for its first cell. Of several, a row that any of them hides
  is left out.
- The values stay, so everything that reads them has all of them, except `SUBTOTAL` and
  `AGGREGATE`, which leave out these rows as in Excel.

`scale` fills the cells with colours between two or three, for the lowest number, the
median and the highest of the range or the column:

```
B2:B9 {scale="#f8696b #ffeb84 #63be7b"}
B2:B9 {scale="#f8696b 0 #ffeb84 50% #63be7b 100"}
```

A colour can have its value after it. A percentage is of the way from the lowest to the
highest. Cells without a number get no colour.

`scale` also draws a bar behind each number, or an icon before it:

```
B2:B9 {scale="bar #5b9bd5"}
B2:B9 {scale="bar #5b9bd5 0 100"}
C2:C9 {scale=arrows}
C2:C9 {scale="lights 0 50% reversed"}
```

- `bar` has a colour. It starts at zero, and the highest number fills the cell. Numbers
  under zero go to the other side, in red. Two values after the colour say where a bar is
  empty and where it is full, and `auto` leaves one of them as it is.
- The icons are `arrows`, `lights`, `marks`, `triangles` and `flags`, from red to green.
  There are three, and they change at 33% and at 67%. Values say where each one after the
  first starts: two values for three icons, three for four (`arrows` and `lights`) and four
  for five (`arrows`). `reversed` is for when a low number is good.

A plain look comes first, then a scale, then looks with `when`. None of this changes a
value.

### 6.2 Links

`B2 {link="https://example.org"}` opens an address, and `link="#Sellers"` goes to a section.
It is for cells and for columns of a table, not for whole rows or columns of a grid. A text
that is only a web address is a link without saying so.

Only `https`, `http`, `mailto` and `#` count. `check` reports others, and a section that is
not there. A program opens a link only when somebody asks for it.

## 7. In a folio

A sheet is listed in `info.json` as every part is ([section 3.4](spec.md#34-parts) of the
format of a folio). Beside its text it can have three entries, each with the `id` of the
sheet in its name, so another name of the sheet changes none of them:

```text
Terms.fsheet
comments/5b0e6a1f7c2d4e8f9a3b6c5d4e7f8a90.json
results/5b0e6a1f7c2d4e8f9a3b6c5d4e7f8a90.json
answers/5b0e6a1f7c2d4e8f9a3b6c5d4e7f8a90.json
```

The names of the sheets of a folio are used once, whatever their capitals. A sheet that is
a file by itself has none of these entries.

**Comments** of a sheet are in `comments/<id>.json`. Each is about cells of a section,
or about words of a text:

```json
{
  "threads": [
    {
      "id": "7f0c",
      "section": "Sellers",
      "cells": "B2",
      "comments": [
        {
          "id": "91aa",
          "author": "Ana",
          "created": "2026-12-23T10:00:00Z",
          "text": "Is this after the split?"
        }
      ]
    }
  ]
}
```

The program moves them with their cells and their records.

**Results.** `results/<id>.json` says what the folio showed when it was saved:

```json
{
  "calculated": "2026-12-23T14:30:00+01:00",
  "text": "the SHA-256 of the text of the sheet, in hexadecimal",
  "sections": {
    "Sellers": { "C2": 480000, "D2": 48000, "D3": { "error": "#DIV/0!" } }
  }
}
```

- It has the cells with a formula, those that a formula or a sensitivity table
  fills, the calculated columns and the reports. Nothing that was typed, and no
  empty results. Dates are numbers.
- Every sheet has one if anything in the folio is calculated. If nothing is, there
  are none.
- They are only to compare, and never shown. When the file is opened everything is
  calculated. If the text of every sheet is the one that its `text` is of, each
  result that differs by more than one part in 10⁹ is reported: "saved as £50,000.00,
  now £50,001.00". If not, somebody changed a text without the program, and there is
  nothing to compare.
- `TODAY()` and `NOW()` are compared as they were at the time `calculated`, by the
  clock on the wall where it was saved. Sections that depend on chance (`RAND`, or
  `random()` and `'now'` in a question), and those that read them, are left out.
- Saving writes them again only if a text has changed. So a file that nobody edited
  keeps its bytes.
- Whoever writes a folio without the program can leave them out or leave them as
  they are.

**Answers.** `answers/<id>.json` says where the answers to questions come from:

```json
{
  "answers": [
    {
      "section": "Contracts",
      "cell": "B2",
      "value": "4000",
      "by": "Haiku",
      "at": "2026-12-23T14:30:00+01:00",
      "basis": "a SHA-256, in hexadecimal",
      "quote": "a total price of £4,000",
      "page": 12,
      "file": "contracts/alder.pdf"
    },
    { "section": "Contracts", "cell": "C2", "not_found": true, "by": "Haiku" },
    { "section": "Note for the client", "value": "a SHA-256, in hexadecimal", "by": "Haiku" }
  ]
}
```

- `value` is the answer as it is typed in the record. If the record has another value
  now, a person typed it.
- `quote` has words of the document `file`, on its `page` if it is a PDF. The program
  takes an answer only if they are really there. `note` is what else there is to say,
  and `"confirmed": true` says that a person looked at the answer and it is right.
- `basis` is the SHA-256 of a JSON list without spaces: the question, with the place of
  each column among what is read in brackets and not its name; what the column holds
  (`text`, `number`, `money EUR`, `percent`, `date`, `time` or `yesno`); the list of what can be chosen, or `null`; and the list of what was read.
  A value is there as it is written without a format, and a document as
  `{"file":"…"}` with the SHA-256 of its bytes, or for a document of the same folio
  with that of the text that it prints (3.2). So another name of a column or of a file
  does not make an answer out of date, and another text in it does, or another value of
  a field that the document shows.
- One without a `cell` is of the text of a report. Its `value` is the SHA-256 of the
  text. Its `basis` is that of the question, with the place of each section among what
  is read in brackets and not its name, and of what each section shows.
- `found` is a second list beside `answers`, with an entry for each table that asks for its
  records:

  ```json
  {
    "found": [
      {
        "section": "Obligations",
        "by": "Sonnet",
        "at": "2026-12-31T12:05:00+01:00",
        "basis": "a SHA-256, in hexadecimal",
        "read": ["Agreement"],
        "unread": [{ "file": "contracts/alder.pdf", "pages": [13, 18] }],
        "rows": [
          {
            "row": 2,
            "values": { "Clause": "3.2", "Who": "Client" },
            "quote": "The Client must pay undisputed amounts within 30 calendar days",
            "file": "Agreement",
            "confirmed": true
          }
        ]
      }
    ]
  }
  ```

  `basis` is that of the last search, and `unread` what it did not read, with the `pages`
  of a PDF or `from`, the words where it begins. `row` is the place
  of the record, and `values` what was found, by the name of the column. One without `row` is
  a suggestion of a new record, or with `"left_out": true` one that nobody wants. `now` has
  the `values`, `quote`, `page` and `file` that were found instead the last time, and
  `"gone": true` says that they were not found any more: both wait for a person.
- The program moves them with their records.
- One that says something of a cell that is not there, or that cannot be read, does
  not stop anything and is kept.
- Whoever writes a folio without the program types the answers in the records. They
  then count as those of a person, and `check` says that they have no source.

A `.fsheet` file by itself cannot hold comments, results, pictures or where answers
come from.
