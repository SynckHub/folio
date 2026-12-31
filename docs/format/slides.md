# Slides

A **presentation** (`.fslides`) is a list of slides, as UTF-8 text. It is a part of a
[folio](spec.md), beside documents and [sheets](sheets.md), or a file by itself.

This is meant to be enough to write a program that reads and writes them. The code is
`crates/slide-format`, and `corpus/slides` has cases with the tree that a reader must
give.

## 1. A presentation

```slides
::: look {font=Arial accent=#1f4e79 footer="Project Alder" stamp="Preliminary draft"}
:::

::: slide {cover}
# Project Alder
Board meeting, 14 January 2027
:::

::: slide
# Six buyers could pay more than £4.2m
## Three of them have bought a company of this size before
[row]
  [column] {width=40%}
    - All consents are in
    - Escrow is agreed at 10%

    [number]
      £4.2m
      paid to the sellers in five stages
  [window Payments by month]
    [note] {on=Jan at=2,0.5}
      Completion
[source]
  Management accounts, December 2026
:::
```

- `::: slide {…}` starts a slide, and a line with only `:::` ends it. The order in the
  text is the order of the slides.
- `::: look {…}` says how all of them look. There is one, before the first slide, and
  nothing is in it.
- If the next section starts before the end of one, that one has no end and **cannot be
  read**. It stays in the file as it is, and the program says on which line it starts. The
  other slides work.
- Text outside the sections is not shown. It stays, and `check` reports it.

**Bytes.** A program must not change what an edit does not change. Each line that still
says the same keeps its bytes, except the spaces before it when the thing it is of goes to
another depth. New lines have the standard spelling that this document shows, with the line
ending of the file.

## 2. Things

A slide holds **things**: a text, a big number, a table, a picture, a window. Most start
with a **head**, a line with a kind in brackets and, if it needs them, its attributes:

```slides
::: slide
[text] {at=1,5.5 box=6x1.5}
  Written where somebody put it.
:::
```

What belongs to a thing stands below its head with more spaces before it, two in the
standard spelling. A tab goes to the next multiple of four, as in Folio Text. So the
spaces are the outline of the slide.

| Head | Is | Holds |
|---|---|---|
| `[title]` `[subtitle]` | what the slide says, and a second line | text |
| `[text]` | a text | text |
| `[number]` | a big number: its first line is big, the others are small | text |
| `[table]` | a table written by hand | rows, then what lies on it |
| `[window Name]` | a part of a sheet (section 3) | what lies on it |
| `![alt](assets/photo.jpg)` | a picture, spelled as in Folio Text | what lies on it |
| `[row]` | things side by side | things |
| `[column]` | things one below the other | things |
| `[line]` | a thin line: across in a column, upright in a row | |
| `[source]` | where the numbers come from, at the foot of the slide | text |
| `[speaker]` | what the one who presents says (section 5) | text |
| `[note]` `[circle]` `[frame]` | a mark (section 4) | text, only a note |

**Text** is [Folio Text](spec.md#4-folio-text): bullets, bold, fields, footnotes. A line is a
line. Footnotes stand at the foot of the slide, and their numbers start again on each. A
symbol such as ✓ or ◕ is a character. In what a head holds, the spaces of its first line
are not part of the text. A text has no tables, pictures, page breaks or contents in it: a table
and a picture are things of their own, beside the text or below it. One inside a text is not
shown, and `check` reports it.

**Without a head.** Four things need none when they have no attributes:

- `# Title`, only as the first line of the slide that is not blank;
- `## Subtitle`, only on the line after it;
- a text: lines that follow one another and are nothing else here. A blank line ends it, so
  a text with a blank line in it needs `[text]`;
- a table: lines that start with `|`, one after another.

The cells of a table say how they look as in a [document](spec.md#436-tables): `fill`, `color`,
`border`, `top`, `right`, `bottom` and `left` for a cell or a row, `width` and `align` for its
column. `accent` and its tones are those of the presentation.

A blank line has nothing, or only spaces and tabs. Outside a text it means nothing.

**What is not known.** A line that is meant as a head and is none is text, as it stands, and
`check` says why: `[row]{fill=red}` has no space before its attributes, `[Row]` has a large
letter, and the `{…}` of `[row] {fill=}` cannot be read. The same is said of a kind that is not in
this table, when attributes follow it that only a thing has or lines with more spaces stand below
it.

A blank to fill in, such as `[date]` or `[name of the buyer]`, is text, and nothing is reported.
One that is the name of a kind takes a backslash: `\[number]`.

A word in `{…}` that is not known, or a value that one cannot have, stays, does nothing, and is
reported. This holds inside a text and a cell too, and so does a `{…}` that says how something
looks and stands before the words that it is about: it is text.

### 2.1 Attributes

They are the same words as in a [document](spec.md#439-attributes) and in a sheet: `cover`, or `width=40%`, or `title="By month"`, with spaces
between them. A value with spaces, `{`, `}`, `"` or `\` goes in double quotes, where `\"`
and `\\` stand for a quote and a backslash. If one is there twice, the last one counts.

| Attribute | Value | Of |
|---|---|---|
| `at` | `x,y`, where it was put (2.2) | all |
| `box` | `6x3`, how wide and how high it is there | all, but not a line with `to` |
| `to` | `x,y`, where a line ends that starts at `at`, or `name.left` (2.3) | lines |
| `name` | one word, by which lines hold on to it (2.3) | all but lines, rows and columns |
| `arrow` | alone for a head at the end, `start` for one where it starts, or `both` | lines with `to` |
| `layer` | a whole number: what is on top of what (2.3) | what has `at` |
| `group` | a name: what has the same one is moved together (2.3) | what has `at` |
| `turn` | degrees to the right, from `-360` to `360` | texts, numbers and pictures with `at` |
| `flip` | `horizontal`, `vertical` or `both`: its form is mirrored, and its words are not (2.3) | texts with a `shape`, and pictures |
| `shape` | the form (2.3) | texts and pictures |
| `corner` | how round its corners are, in points | `shape=rounded` |
| `crop` | `10,0,5.5,0`: what is cut away above, on the right, below and on the left, in percent | pictures |
| `fit` | `cover`: it fills its room, and what is too much is not shown | pictures |
| `width` | `40%`, its part of a row | what is in a row |
| `height` | `30%`, its part of a column | what is in a column |
| `title` | a strip with this text above it | all but titles, lines, sources and marks |
| `fill` | a colour behind it | all but lines |
| `fade` | the colour that its fill goes into, and which way if not down: `"white right"`, `down-right`, `down-left`, or `out` from the middle | what has `fill` |
| `transparency` | `40%`, how much is seen through its fill, or through the picture | all but lines |
| `color` | the colour of the text | all but lines, circles and frames |
| `border` | a line: how thick, its pattern and its colour, or `none` | all |
| `margin` | the space around the text, in points: one number, or `4,6,4,30`, above, on the right, below and on the left (2.3) | texts |
| `line-spacing` | from one line to the next, `0.5` to `3`, where 1 is the usual distance | texts |
| `paragraph-spacing` | what is free after a line that somebody ended, in points | texts |
| `align` | `left`, `center`, `right`, `justify` | all but lines |
| `vertical` | `top`, `middle`, `bottom` | all but lines |
| `size` | the size of the text, in points | all but lines, circles and frames |
| `font` | the font of the text, where it is not that of the presentation | all but lines, circles, frames and pictures |
| `shadow` | alone: a soft shadow below it | what has a form or a colour behind it, pictures, tables and windows |
| `columns` | which columns are shown, and in which order: `"Buyer, Price"`. A name with a comma goes in brackets: `"Buyer, [Price, net]"` | windows |
| `show` | `chart`, `table` or `both` | windows |
| `on` | what it points at (section 4) | marks |
| `enter` `emphasis` `move` `exit` | what it does while somebody presents (section 6) | all |

**Colours and lines** are those of a [document](spec.md#439-attributes): `accent-20`, `red` or
`#1f4e79`, and `thin`, `dashed` or `"2 dotted accent"`. `accent` is the colour of the
presentation, and its tones change with it. `none` stands for no colour or no line. `border` is
the line around a thing, and for a `[line]`, a `[circle]` and a `[frame]` it is that line itself.
Its pattern cannot be `double`, which is for the cells of a table. A `[line]` that says nothing is
grey, a mark red, and a `[note]` has the colour of the presentation.

**What a row passes on.** The `size`, `font`, `color` and `align` of a row or a column, and of any
other thing that holds things, are also those of all that is in it and says nothing else. A
thing with a `fill` of its own does not take the colour of the text, which was for another
ground. On a dark `fill`, a text that has no colour is white, and so is the text of what stands
on it without a fill.

A slide can have `cover` or `section`, alone, for the first slide and for those that divide
a presentation, `hidden` (section 5), `fill`, and `transition` and `next` (section 6). The look
can have:

| Attribute | Value | Without it |
|---|---|---|
| `paper` | `16:9`, `4:3`, `A4` or `Letter`, both sideways | `16:9` |
| `font` | a font of a page of Folio | `Arial` |
| `size` | the size of the text, in points | 14 |
| `line-spacing` | from one line to the next, `0.5` to `3` | 1, and 0.92 in titles |
| `paragraph-spacing` | what is free after a line of a text, in points | 0.35 times the size of the text |
| `color` | the colour of the text on a light ground | `#202225` |
| `accent` | the colour of titles, first bars and big numbers | `#1f4e79` |
| `footer` | a text at the foot of each slide | nothing |
| `stamp` | a text such as "Preliminary draft", in red | nothing |
| `logo` | a picture: `assets/logo.png` | nothing |
| `numbers` | `no` leaves out the number of the slide | they are there, but not on a picture that fills the slide |
| `titles` | `regular` for titles that are not bold | they are bold |
| `guides` | lines over all slides to line things up with, in squares from the left (`x`) and from the top (`y`): `x2,x14,y4.5`, or `none`. They are only there while one works, and never printed or presented | one through the middle each way |
| `transition` | how each slide follows the one before it (section 6) | it is there at once |

### 2.2 Where things go

A thing is **in the layout**, or somebody **put it** somewhere.

- What stands directly in a slide is one below the other, as in a `[column]`.
- `at` puts a thing at a place, and `box` says how big it is there. Both are in **squares**:
  the slide is 16 wide, whatever its paper, so one of 16:9 is 9 high. They have two decimals
  at most.
- `at=2,1` is measured from the corner at the top left of the slide, also inside a row. On
  a thing that lies on another, it is measured from the corner of that one. So it moves along.
- A thing that was put somewhere keeps its place in the text. Without `at` and `box` it is
  back in the layout, exactly where it was. In a `[row]` or a `[column]` its room stays empty,
  so that the others do not move. What stands directly in the slide uses that room.
- The room that is left goes to windows and pictures, and a picture is never higher than its
  own form. What they leave spreads the rows of the tables, up to 1.6 times their height.
- A place can be outside the slide: `at=-4,2`. What lies wholly outside is not shown to others
  and not printed. It is for those who work on the slide, and nothing is reported about it.
- The text never gets smaller by itself. The program says what does not fit, what covers
  something else and what goes over the edge. What lies on a picture is there on purpose.

### 2.3 Shapes, lines and what is in front

```slides
::: slide
# Three steps to completion
[row]
  [text] {shape=pentagon fill=accent align=center vertical=middle}
    Sign the letter
  [text] {shape=chevron fill=accent align=center vertical=middle}
    Pay the price
[text] {shape=rounded fill=#fdf3d7 at=0.5,3 box=6x2 layer=-1 name=letter}
[line] {at=7,6 to=10,4.5 border="medium accent" arrow}
[text] {shape=rounded corner=6 fill=accent-20 border="dashed accent" at=11,3 box=4x2 turn=-15 name=seal}
  Signed and sealed
[line] {at=letter.right to=seal.left border="medium accent" arrow}
:::
```

- A **shape** is a text with a form: `rectangle`, `rounded`, `oval`, `triangle`, `diamond`,
  `hexagon`, `pentagon`, `chevron`, `arrow`, `arrow-left`, `arrow-up`, `arrow-down`,
  `arrow-both`, `right-triangle`, `parallelogram`, `trapezoid`, `octagon`, `plus`, `star`,
  `callout`, `brace-left`, `brace-right`, `bracket-left` or `bracket-right`. Its words stand
  inside it, and it can have none. Without `fill` and `border` it has a thin grey line. It can
  stand in the layout as any other text, and it has no `title`.
- `margin` with one number is on each side of the room that the form gives the words. Four
  numbers go from the edges of the box to the words, whatever the form is: a card with an icon
  on its left has `margin=6,6,6,40`.
- A `[line]` with `at` and `to` goes from one place to another. `arrow` puts a head at the end,
  `arrow=start` one at the start, and `arrow=both` one at each end.
- An end of a line can hold on to a thing, and goes where that goes: `seal.left` is the middle
  of the left side of the thing with `name=seal`, and there are `top`, `right`, `bottom` and
  `left`. On a shape it is where the shape ends in that direction, and it turns with it. A name
  is one word of letters, digits, `-` and `_`, and holds in one slide. If two things have the
  same one, it is the first. A line that holds on to nothing that is there is not shown.
- `turn` turns a thing around its middle. `at` and `box` are those that it has when it is not
  turned.
- `flip` mirrors a thing before it is turned.
- Things with the same `group` are chosen, moved and resized together. The name means nothing
  else, and it holds in one slide.
- A picture can have a `shape` too: it fills it, and what is outside is not shown.
- What was put somewhere is drawn over the layout, in the order of the text, and what lies on a
  thing right after that thing. `layer` changes the order: a higher one is further in front,
  nothing is 0, and below 0 it is behind the layout. On a thing it counts only among what lies
  there.

## 3. Windows

A **window** shows a part of a sheet of the same folio as it is now. The numbers live in the
sheet, and nowhere in the text of the slides.

```slides
::: slide
# Potential buyers
[window Buyers] {columns="Buyer, Value, Rating, Why"}
[row]
  [window Terms!A1:C8] {title="Terms"}
  [window Payments by month] {title="Payments" show=column}
:::
```

- What it shows is named as in the [tables of a document](spec.md#436-tables): a section,
  cells of one, `Payments[Total]`, or a name of a grid. It needs no quotes, because it ends
  at the last `]` before the attributes. A name with a space still has `'…'` before a `!`.
- When the part or a column gets another name, the program writes the new one here too.
- `columns` names the columns that it shows, in their order: `Buyer, [Price, net]`, with
  brackets around a name that has a comma. In a grid these are the words of the first row that
  it shows. Without it all are there, but not those that the sheet hides, and no hidden rows.
- `show` is `table`, or one of the [kinds of charts](sheets.md#charts). The
  first column is what stands along the chart, and each other one that has numbers is a series.
  In a grid that is wider than high the first row stands along it. Without `show` it is a table.
- The name of a [section of charts](sheets.md#charts) shows its chart as it stands there, if there
  is one. To show one of several, name the cells that it draws.
- A table has the text of each cell as the sheet shows it, its colours, lines and bold words,
  and the joined cells. A chart has the colours and the font of the presentation, with the
  accent first.
- No slide has room for more than 100 rows. The others are not shown, and `check` says so.
- A window to something that is not there stays, and `check` reports it.

### 3.1 How a chart looks

A window with a chart can say more, on a slide and on the cells of a grid:

| Attribute | Value |
|---|---|
| `labels` | the cells of what stands along the chart, `A4:A15`, or `none` |
| `names` | the cells of the names of its series, `B3:E3`, or `none` |
| `series` | `rows` or `columns`: what each series is |
| `x`, `y`, `right` | what stands beside the axis below, at the left and at the right |
| `x-range`, `y-range`, `right-range` | from where to where an axis goes: `0,100`, `0,` or `,100` |
| `x-format`, `y-format`, `right-format` | the format of its numbers, `0.0%` |
| `legend` | `top`, `right`, `bottom`, `left` or `none`. A pie has its parts listed beside it, or `none`. A timeline and a big number have none |
| `numbers` | alone: each value has its number; `no`: none has, a pie no shares and a timeline no dates |
| `points` | alone: each value of a line has a point; `no`: none has |
| `joined` | the points of a scatter chart have a line between them |
| `smooth` | lines are round |

One series gets a line of its own below the window, two spaces in:

```slides
::: slide
# The year is better than the last one
[window Sales!A1:C5] {show=column}
  [series Sales!C1:C5] {show=line axis=right color=orange}
  [series Sales!E2:E5] {name="Last year" color=grey}
:::
```

- A place that the window shows already only gets these looks, whether the cell with its name is
  among it or not. Any other one is a series more.
- Its words are `name`, `labels`, `show` (`column`, `line` or `area`), `axis=right`, `color`,
  `colors` (one for each value, with commas between them), `border` (its line), `points`,
  `numbers`, `joined`, `smooth` and `trend` (a straight line through its points).
- `name="=C1"` and `title="=A1"` say what that cell says.
- A chart whose numbers are not beside each other names no cells itself: `[window]
  {show=scatter labels=Sales!A2:A9}`, with one `[series …]` for each.

## 4. Marks

A mark lies on a window, a table or a picture and stands below its head. It belongs to it,
and moves with it.

- `[note]` is a box with a text, and an arrow to what it points at.
- `[circle]` goes around something, and `[frame]` is a dashed frame around it.

`on` says what a mark points at:

| `on` | In | Is |
|---|---|---|
| `C4`, `C4:E4` | a grid, a table written by hand | those cells, with the addresses of the grid |
| `Alder`, `'10:30'` | a table, a report, a chart | the record that shows this in its first column |
| `Alder[Price]`, `'Smith [UK]'[Price, net]` | the same | its cell in that column |
| `[Price]` | the same | the whole column, or its line in a chart |
| `Jan:Mar`, `[2027]:[2029]` | the same | from one to the other |

```slides
::: slide
[window Valuation]
  [circle] {on=C4}
  [frame] {on=E1:G9}
[window Buyers]
  [note] {on="Alder[Price]" at=9,1 box=3x1}
    Has raised its offer twice
:::
```

- The first column is the one that comes first in the sheet, whatever columns the window shows
  and in whatever order.
- The name of a record with `:`, `[`, `]` or `'` in it goes in `'…'`, as the name of a sheet does
  in a formula, and `''` stands for one `'`. The name of a column stands in brackets as it is.
- A mark follows what it points at. In a grid the program changes the address when the
  cells move. In a table and a report the words are looked for again, so a mark stays right
  when the records get another order.
- When there is no such thing any more, or two, the mark is not shown on another by guess. It
  stays in the text, and `check` reports it.
- A note without `at` has a free place near what it points at. A mark without `on` needs `at`.
- Anything else can lie on these three too, and needs `at`.

## 5. What others do not see

```slides
::: slide
# Six buyers could pay more
[window Buyers]
[speaker]
  Start with **Alder**, which has raised its offer twice.
  - Do not name the price yet
:::

::: slide {hidden}
# If they ask about Beech
Its bank has not agreed.
:::
```

- `[speaker]` is what the one who presents says to the slide. It stands directly in the slide,
  and the program writes it at the end. It has no attributes and no place on the slide, and
  it is not printed. While somebody presents, only they see it.
- A slide with `hidden`, alone, is not presented and not printed. It has no number, and
  those after it are counted without it.

## 6. What moves

Things can come, move and go while somebody presents, and one slide can turn into the next. On
paper and while somebody works on it, a slide has everything where it stands.

```slides
::: look {transition=fade}
:::

::: slide {transition="push left 0.5s"}
# Three steps to completion
[text] {enter="1 fade one-by-one"}
  - All consents are in
  - Escrow is agreed at 10%
[text] {shape=rounded fill=accent at=1,5 box=3x2 align=center vertical=middle enter="2 fly left" emphasis="2.1 pulse x3"}
  Sign
[text] {shape=oval fill=orange at=9,5 box=3x2 align=center vertical=middle move="3 0,-2 3,-2 1.5s" exit="4 zoom +0.5s"}
  Pay
:::

::: slide {transition=none next=10s}
# Completion on 14 January
:::
```

| Attribute | Says | Of |
|---|---|---|
| `enter` | how it comes. Until then it is not there | all but `[speaker]` |
| `emphasis` | what it does where it is | the same |
| `move` | where it goes | the same |
| `exit` | how it goes away | the same |
| `transition` | how the slide follows the one before it | a slide, and the look for all of them |
| `next` | `10s`: after that long the next slide comes by itself | a slide |

The first four are written alike, and one can have several things to do, with `;` between them:
`emphasis="1 pulse; 3 spin 90"`. The words of each stand in this order:

1. **Its turn.** `1` is the first click, `2` the next one. `0` is with the slide itself. `2.1` comes
   by itself when what has the turn `2` is over, and `2.2` after that. What has the same turn
   happens together. If a number is left out, nothing waits for it. A list such as `1,2,2.1` gives
   each paragraph a turn of its own, and those that are left have the last one.
2. **The effect**, or for `move` the places where it goes, one after another, in squares from where
   it stands: `0,-2` is two up.
3. **What it needs**, in any order: the way that it takes, a number, a colour, how long it takes
   (`0.5s`), how long it waits first (`+0.2s`), how often it does it (`x3`, or `loop` until the next
   slide), and `one-by-one`.

With `one-by-one` each paragraph has a click of its own, and one with more spaces before it comes
with the one above it. What has a later turn waits for the last of them. So a new line in the list
changes no other number.

| Of | Effects | Ways |
|---|---|---|
| `enter`, `exit` | `appear` `fade` `grow-turn` `bounce` `swivel` `spiral` `flip` `wedge` `dissolve` | |
| | `wheel`, with how many spokes: `4` | |
| | `fly` | a side or a corner |
| | `wipe` `stretch` `peek` | a side |
| | `float` | `bottom` or `top` |
| | `split` | `vertical` `vertical-out` `horizontal` `horizontal-out` |
| | `zoom` `circle` `box` `diamond` `plus` | `in` or `out` |
| | `bars` `blinds` `checkerboard` | `horizontal` or `vertical` |
| | `strips` | a corner |
| `emphasis` | `pulse` `teeter` `flash` `wave` `darken` `lighten` `desaturate` | |
| | `grow` and `transparent`, with how much: `150%` | |
| | `spin`, with the degrees to the right: `360` | |
| | `fill` and `color`, with a colour | |
| `transition` | `morph` `clock` `dissolve` | |
| | `fade` `cut` | `black`: over a black screen |
| | `push` `wipe` `cube` | a side |
| | `cover` `uncover` | a side or a corner |
| | `doors` | `vertical` or `horizontal` |
| | `split` `zoom` `circle` `box` `diamond` `plus` `bars` `blinds` `checkerboard` | as above |

- A side is `left`, `right`, `top` or `bottom`, and a corner `top-left`, `top-right`, `bottom-left`
  or `bottom-right`. It is where something comes from, or where it goes to when it leaves.
- `morph` moves what both slides have from where it was to where it is: things with the same `name`,
  then those of the same kind with the same words or the same picture, and then the titles.
- `transition=none` is for a slide without one where the look has one for all.
- What `fill`, `color`, `transparent` and `grow` do stays until the next slide.
- What stands in a row or a column, or lies on a thing, moves with it if it has nothing of its own.
