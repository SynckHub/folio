
# What a sheet can start from
template-three-statements = Three Statements
about-three-statements = Income, balance sheet and cash flow of a company for five years, with interest on average balances
template-buyout = Buyout (LBO)
about-buyout = A company bought with senior debt, mezzanine debt and equity: cash sweep, IRR and multiple of money
template-dcf = Valuation (DCF)
about-dcf = Free cash flow, WACC and terminal value, with the value per share by growth and beta
template-merger = Merger
about-merger = One company buys another: funding, goodwill, and accretion or dilution of earnings per share
template-solar-farm = Project Finance
about-solar-farm = A solar farm: two years to build, twenty to run, and a loan sized by its debt service cover
template-loan = Loan
about-loan = What is paid each month and what is still owed, for up to thirty years
template-budget = Budget
about-budget = Payments in a table, their totals by month and by kind, and what is left of the plan
template-contract-review = Contract Review
about-contract-review = What each contract of a folder says of its parties, end, limits and law, with the words that say it
template-completion-statement = Completion Statement
about-completion-statement = The price of a company, and what each seller receives on completion and in escrow

# Sheets
sheet-name = Sheet { $number }

# Files that come from and go to Excel
exported = Saved { $file }
exported-as-values = Saved { $file }. Excel has no reports or checks, so some parts are plain values there.
exported-without-things = Saved { $file }, without what lies on { $cells }.
import-notice = { $different ->
    [0] Not imported: { $lost }.
    [one] { $count ->
        [0] 1 formula gives another result than in Excel.
       *[other] 1 formula gives another result than in Excel. Not imported: { $lost }.
    }
   *[other] { $count ->
        [0] { $different } formulas give another result than in Excel.
       *[other] { $different } formulas give another result than in Excel. Not imported: { $lost }.
    }
}
lost-macros = macros
lost-charts = charts whose numbers are not in the file
other-charts = some kinds of charts, now drawn as another kind
lost-things = pictures and drawings of other programs
lost-controls = buttons and boxes to click on
lost-pivot-tables = pivot tables, now plain values
lost-bars = bars in cells
lost-icons = icons in cells
lost-conditions = some conditional formatting
lost-limits = some limits on what can be typed
lost-several-looks = several looks inside one cell
lost-links = links to files
lost-formulas = formulas that read other files, now plain values
lost-lists = some lists to choose from
results-differ = { $count ->
    [one] 1 result is not the one that { $file } was saved with.
   *[other] { $count } results are not those that { $file } was saved with.
}
show-differences = Show the List

# Menus and the ribbon
insert = Insert
format = Format
sort = Sort
delete = Delete
formulas = Formulas
data = Data
review = Review
view = View

undo = Undo
redo = Redo
cut = Cut
copy = Copy
paste = Paste
paste-values = Paste Values
paste-formulas = Paste Formulas
paste-looks = Paste Formatting
paint-look = Format Painter
copy-look = Copy Format
paste-look = Paste Format
paste-turned = Paste Transposed
paste-and-widths = Paste with Column Widths
paste-but-borders = Paste without Borders
paste-formulas-and-formats = Paste Formulas and Number Formats
paste-values-and-formats = Paste Values and Number Formats
paste-values-and-looks = Paste Values and Formatting
paste-links = Paste Links
paste-special = Paste Special…
paste-ways = Ways to Paste
paste-options = Paste options
paste-what-all = Everything
paste-what-widths-too = Everything and column widths
paste-what-but-borders = Everything except borders
paste-what-and-rules = Everything, and keep conditional formatting
paste-what-formulas = Formulas
paste-what-formulas-formats = Formulas and number formats
paste-what-values = Values
paste-what-values-formats = Values and number formats
paste-what-values-looks = Values and formatting
paste-what-looks = Formatting
paste-what-widths = Column widths
paste-what-comments = Comments
paste-what-choices = Lists to choose from
paste-math = Calculate with what is there
paste-math-none = No
paste-math-add = Add
paste-math-subtract = Subtract
paste-math-multiply = Multiply
paste-math-divide = Divide
paste-skip = Skip empty cells
paste-turn = Transpose rows and columns
paste-reading = Reading the cells from Excel…
paste-missing = { $count ->
    [one] 1 formula came as its value, because it reads { $sheets }, which is not here.
   *[other] { $count } formulas came as their values, because they read { $sheets }, which { $sheets-count ->
        [one] is
       *[other] are
    } not here.
}
paste-sheets = { $first } and { $last }
paste-more-sheets = others
paste-bring = { $count ->
    [one] Add { $sheets } Too
    [2] Add { $sheets } Too
   *[other] Add the { $count } Sheets They Need
}
clear = Clear
clear-all = Clear All
clear-cells = Clear Contents
clear-formatting = Clear Formatting
select-all = Select All
fill-down = Fill Down
fill-right = Fill Right
fill-ways = Fill
fill-series = Series…
fill-from-example = From an Example
fill-options = Fill Another Way
fill-copy = Copy
fill-go-on = Go On
fill-looks = Only the Look
fill-contents = Without the Look
fill-workdays = Workdays
fill-months = Months
fill-years = Years
series-about = The first cell says where it begins.
series-goes = Goes
series-down = Down
series-across = To the Right
series-by = Each next one
series-add = Adds the Step
series-multiply = Multiplies by the Step
series-workdays = Workdays Later
series-months = Months Later
series-years = Years Later
series-step = Step
series-step-example = 1
series-until = Up to
series-until-example = Empty: the selected cells
series-needs-numbers = The step and the end have to be numbers or dates.
example-filled = { $count ->
    [one] Filled { $count } cell.
   *[other] Filled { $count } cells.
}
seek = Find and Select
select-empty = Select Empty Cells
select-formulas = Select Formulas
select-typed = Select What Was Typed
select-errors = Select Errors
select-visible = Select Only What Is Visible
select-none = There are no such cells.
copy-together = Cells can be copied together if they are in the same rows or in the same columns.
cut-together = Only cells beside each other can be cut.
find = Find
go-to = Go To…
edit-cell = Edit Cell

bold = Bold
italic = Italic
underline = Underline
strike = Strikethrough
alignment = Alignment
vertical-alignment = Vertical Alignment
align-left = Align Left
align-center = Center
align-right = Align Right
justify = Justify
align-top = Align Top
align-middle = Align Middle
align-bottom = Align Bottom
wrap = Wrap Text
turn-text = Turn Text
turn-up = Turn Text Up
turn-down = Turn Text Down
slant-up = Slant Text Up
slant-down = Slant Text Down
turn-other = Another Angle…
turn-none = Upright Text
turn-degrees = Degrees
turn-about = From 1 to 90 the text goes up, and from -1 to -90 it goes down.
turn-wrong = Write a whole number from -90 to 90.
indent = Increase Indent
outdent = Decrease Indent
merge = Merge Cells
larger-text = Larger Text
smaller-text = Smaller Text
font = Font
size = Text Size
text-color = Text Color
fill-color = Fill Color
automatic-color = Automatic
no-fill = No Fill
other-color = Other Color…
color = Color
color-about = Six letters or digits, as in 1F4E79.
color-example = 1F4E79
color-black = Black
color-blue = Blue
color-green = Green
color-red = Red
color-orange = Orange
color-purple = Purple
color-grey = Grey
color-white = White
color-yellow = Yellow
color-dark-blue = Dark Blue

number-format = Number Format
as-general = General
as-number = Number
as-money = Money
as-percent = Percent
as-whole = Whole Number
as-accounting = Accounting
as-multiple = Multiple
as-long-date = Long Date
as-date = Date
as-time = Time
as-text = Text
as-yes-no = Yes or No
as-tick-box = Tick Box
as-fraction = Fraction
as-scientific = Scientific
more-formats = More Formats…
format-cells = Format Cells
format-none = Click a cell or a picture to format it.
format-sample = Sample
date-style = Date Style
time-style = Time Style
fraction-style = Fraction Style
currency = Currency
decimals = Decimals
decimals-count = { $count ->
    [one] { $count } decimal
   *[other] { $count } decimals
}
number-groups = Separate Thousands
negative-numbers = Negative Numbers
negative-red = { $sample } in red
currency-aed = UAE Dirham
currency-ars = Argentine Peso
currency-aud = Australian Dollar
currency-brl = Brazilian Real
currency-cad = Canadian Dollar
currency-chf = Swiss Franc
currency-clp = Chilean Peso
currency-cny = Chinese Yuan
currency-cop = Colombian Peso
currency-czk = Czech Koruna
currency-dkk = Danish Krone
currency-eur = Euro
currency-gbp = British Pound
currency-hkd = Hong Kong Dollar
currency-huf = Hungarian Forint
currency-idr = Indonesian Rupiah
currency-ils = Israeli Shekel
currency-inr = Indian Rupee
currency-jpy = Japanese Yen
currency-krw = South Korean Won
currency-mxn = Mexican Peso
currency-nok = Norwegian Krone
currency-nzd = New Zealand Dollar
currency-pen = Peruvian Sol
currency-pln = Polish Złoty
currency-ron = Romanian Leu
currency-sar = Saudi Riyal
currency-sek = Swedish Krona
currency-sgd = Singapore Dollar
currency-try = Turkish Lira
currency-uah = Ukrainian Hryvnia
currency-usd = US Dollar
currency-uyu = Uruguayan Peso
currency-zar = South African Rand
more-decimals = More Decimals
fewer-decimals = Fewer Decimals
format-custom = Custom
format-code = Code
format-about = The same codes as in Excel. Click an example to start from it.
example-multiple = A multiple
example-words = With words after it
example-zeros = Always five digits
example-plus = A plus for growth
example-thousands = In thousands
example-dash = A dash for zero

borders = Borders
border-all = All Borders
border-outside = Outside Border
border-top = Top Border
border-bottom = Bottom Border
border-left = Left Border
border-right = Right Border
border-total = Total: Line Above, Two Below
border-thick = Thick Outside Border
border-none = No Borders
line-double = Double
color-tone = { $tone ->
    [accent-dark] { $color }, Darker
    [accent-60] { $color }, Lighter
    [accent-40] { $color }, Light
    [accent-20] { $color }, Lighter Still
    [accent-10] { $color }, Lightest
   *[accent] { $color }
}

ready-looks = Ready Looks
look-heading = Heading
look-input = Input
look-calculation = Calculation
look-total = Total
look-note = Note
table-look = Table Colors
table-look-none = No Colors
table-head-color = Heading Color
table-bands-color = Color of Every Second Record

insert-text = Insert Text
insert-grid = Insert Grid
insert-table = Insert Table
insert-report = Insert Report
insert-chart = Insert Chart
insert-timeline = Insert Timeline
insert-number = Insert Big Number
insert-buttons = Insert Filter Buttons
insert-picture = Insert Picture…
insert-text-box = Text Box
insert-line = Line
insert-arrow = Arrow
text-box = Text Box
shapes = Shapes
things-need-grid = Select a cell of a grid first: that is where it goes.
thing-title-about = Leave it empty for a chart without a title. With =B1 it is what that cell says.
duplicate = Duplicate
bring-to-front = Bring to Front
send-to-back = Send to Back
line-up = Align
line-up-left = Align Left Edges
line-up-center = Align Centers
line-up-right = Align Right Edges
line-up-top = Align Top Edges
line-up-middle = Align Middles
line-up-bottom = Align Bottom Edges
space-across = Distribute Horizontally
space-down = Distribute Vertically
change-shape = Change Shape
line-weight = Line
line-none = No Border
line-hairline = Very Thin
line-thin = Thin
line-medium = Medium
line-thick = Thick
line-very-thick = Very Thick
line-pattern = Line Style
thing-border = Border
thing-border-style = Border Style
thing-border-color = Border Color
line-solid = Solid
line-dashed = Dashed
line-dotted = Dotted
line-color = Line Color
line-heads = Arrows
line-heads-none = No Arrows
line-heads-end = At the End
line-heads-start = At the Start
line-heads-both = At Both Ends
show-on-slide = Show on a Slide
ribbon-show-on-slide = On a Slide
show-on-slide-needs-cells = Choose the cells or the section that a slide should show.
insert-here = Insert
text = Text
grid = Grid
table = Table
shape = Shape
report = Report
chart = Chart
filter-buttons = Filter Buttons
column = Column
a-grid = Grid
a-table = Table
a-column = Column
a-name = Name
a-field = Field
rename-field = Rename Field
insert-row-above = Insert Row Above
insert-row-below = Insert Row Below
insert-column-left = Insert Column Left
insert-column-right = Insert Column Right
delete-rows = Delete Rows
delete-columns = Delete Columns
insert-cells-down = Insert Cells, Others Go Down
insert-cells-right = Insert Cells, Others Go Right
delete-cells-up = Delete Cells, Others Go Up
delete-cells-left = Delete Cells, Others Go Left
new-comment = Comment
previous-comment = Previous Comment
next-comment = Next Comment
insert-link = Insert Link
edit-link = Edit Link
open-link = Open Link
open-record = Go to Record
ribbon-link = Link
link-destination = Link address
link-example = https://example.com
link-about = A web address, an email address, or the name of a section of this folio. Leave it empty to remove the link.
blocked-link = Only web and email addresses open here.
link-hint = Ctrl+click to open
link-hint-macos = ⌘ click to open
link-to-nothing = The section that this link goes to is not here.
insert-date = Today’s Date
insert-time = Time Now

auto-sum = Sum
auto-average = Average
auto-count = Count Numbers
auto-most = Largest
auto-least = Smallest
name-cells = Name Cells…
all-names = All Names
names-none = No cells have a name yet.
name-change = Change Name
name-change-about = Formulas that use the name follow.
name-delete = Delete Name
name-stands-for = Stands for
name-stands-for-example = B2:B10
name-needs-cells = Say which cells or which formula the name stands for.
trace = Mark Linked Cells of the Selection
trace-menu = Links Between Cells
trace-precedents = Trace Precedents
trace-dependents = Trace Dependents
trace-end = There are no more cells to trace.
trace-too-many = There are more arrows than can be shown.
remove-arrows = Remove Arrows
go-to-precedents = Go to Precedents
go-to-dependents = Go to Dependents
no-precedents = No formula here reads other cells.
no-dependents = No formula reads this cell.
show-formulas = Show Formulas
evaluate-formula = Evaluate Formula
no-formula-here = This cell has no formula.
checks = Checks
lock = Lock
lock-cells = Lock Cells
lock-formulas = Lock All Formulas
lock-no-formulas = There are no formulas in the cells of a grid here. The formulas of a table are already locked.
mark-loop = Allow Circular Reference
vary = Sensitivity Table…
goal-seek = Goal Seek…
goal-about = Finds the number in another cell for which the formula in { $cell } gives the result you want.
goal-result = Result you want
goal-result-example = 1000
goal-input = By changing
goal-input-example = B2
goal-no-number = The result you want is a number.
sort-up = Sort A to Z
sort-down = Sort Z to A
sort-by = Sort by Several Columns…
ribbon-sort-by = Sort by…
remove-duplicates = Remove Duplicates…
ribbon-remove-duplicates = Duplicates…
split-text = Split Text into Columns…
ribbon-split-text = Split Text…
limit = Limit What Is Typed…
ribbon-limit = Limits…
ribbon-choices = List…
filter = Filter
clear-filters = Clear Filters
choices = List to Choose From…
conditional-formatting = Conditional Formatting…
ribbon-conditions = Conditional…
conditions = Conditional Formatting
rule-cells = Cells
rule-record = Whole Record
rule-when = When
rule-less = Less Than
rule-greater = Greater Than
rule-between = Between
rule-at-least = At Least
rule-at-most = At Most
rule-not-between = Not Between
rule-equal = Equal To
rule-not-equal = Not Equal To
rule-contains = Contains
rule-not-contains = Does Not Contain
rule-begins = Begins With
rule-ends = Ends With
rule-during = When It Is
rule-highest = Highest
rule-lowest = Lowest
rule-highest-part = Highest %
rule-lowest-part = Lowest %
rule-above = Above Average
rule-below = Below Average
rule-repeated = Repeated
rule-once = Not Repeated
rule-empty = Empty
rule-filled = Not Empty
rule-error = Error
rule-formula = Formula
rule-scale = Color Scale
rule-bar = Bars
rule-icons = Icons
rule-value = Value
rule-value-example = Value, or =A1
rule-from = From
rule-and = and
rule-to = To
rule-look = Look
fill = Fill
rule-sample = Sample
rule-sample-short = Aa
rule-colors = From lowest to highest
rule-add = Add
rule-save = Save
rule-remove = Delete
rule-needs-look = Choose a color.
rule-needs-value = Write a value.
rule-needs-cells = Write cells as in B2:B9.
rule-is-less = less than { $value }
rule-is-greater = greater than { $value }
rule-is-between = between { $value } and { $other }
rule-is-at-least = at least { $value }
rule-is-at-most = at most { $value }
rule-is-not-between = not between { $value } and { $other }
rule-is-equal = equal to { $value }
rule-is-not-equal = not equal to { $value }
rule-has-text = contains “{ $value }”
rule-has-not-text = does not contain “{ $value }”
rule-begins-with = begins with “{ $value }”
rule-ends-with = ends with “{ $value }”
rule-is-highest = among the { $value } highest
rule-is-lowest = among the { $value } lowest
rule-is-highest-part = among the highest { $value }%
rule-is-lowest-part = among the lowest { $value }%
rule-is-above = above average
rule-is-below = below average
rule-is-repeated = repeated
rule-is-once = not repeated
rule-is-empty = empty
rule-is-filled = not empty
rule-is-error = an error
period-today = Today
period-yesterday = Yesterday
period-tomorrow = Tomorrow
period-this-week = This Week
period-last-week = Last Week
period-next-week = Next Week
period-this-month = This Month
period-last-month = Last Month
period-next-month = Next Month
period-this-year = This Year
period-last-year = Last Year
period-next-year = Next Year
period-last-7-days = Last 7 Days
period-next-7-days = Next 7 Days
scale-about = Two or three colors from the lowest to the highest, as in #ffffff #63be7b.
bar-about = Two values after the color say where a bar is empty and where it is full, as in bar #5b9bd5 0 100.
icons-about = Values say where the second and the third icon start, as in arrows 0 50%. Add reversed if a low number is good.
look-red-text = Red Text
look-red = Red
look-yellow = Yellow
look-green = Green
table-from-cells = Make a Table
table-to-cells = Change to Cells
edit-question = Edit Report
freeze-menu = Freeze
freeze-row = Freeze First Row
freeze-column = Freeze First Column
freeze = Freeze Up to the Cell
unfreeze = Unfreeze
split-view = Split View
paper-menu = Printing
fit-width = All Columns on One Page
fit-page = Everything on One Page
portrait = Portrait
landscape = Landscape
print-cells = Print Only These Cells
print-all = Print Everything
start-page = Start a New Page Here
clear-pages = Remove Page Breaks
print-letters = Print Letters and Row Numbers
print-lines = Show Print Lines
toggle-lines = Lines Between Cells
hide = Hide
unhide = Unhide
group = Group
ungroup = Ungroup
lines-size = Width and Height
lines-menu = Rows and Columns
column-width = Column Width…
row-height = Row Height…
fit-columns = Fit Column Width
fit-rows = Fit Row Height
size-of-lines = Size
column-width-about = The usual width is 90, and a letter takes about 7. With 0 the column is hidden.
row-height-about = The usual height is 25. With 0 the row is hidden.
size-wrong = Write a number from 0 to { $most }.
tip-width = Width { $size }
tip-height = Height { $size }
tip-hidden = Hidden

functions-logic = Logic
functions-find = Look Up
functions-dates = Dates
functions-text = Text
functions-numbers = Numbers
functions-money = Finance
functions-statistics = Statistics
functions-angles = Angles
functions-about = About a Cell
functions-database = Lists With Conditions
functions-engineering = Engineering
functions-old = Old Names
functions = Functions
insert-function = Insert Function…
find-function = Find a function by its name or by what it does
no-functions = No function does that
function-written = How it is written
function-optional = What is in [ ] can be left out.
function-example = Example
function-how = How This Function Works

next-sheet = Next Sheet
previous-sheet = Previous Sheet

normal = Normal
heading-1 = Heading 1
heading-2 = Heading 2
heading-3 = Heading 3
bullet-list = Bulleted List
numbered-list = Numbered List

# The row under the page
sums-cells = { $rows ->
    [one] 1 row
   *[other] { $rows } rows
} × { $columns ->
    [one] 1 column
   *[other] { $columns } columns
}
sums-sum = Sum { $value }
sums-least = Smallest { $value }
sums-most = Largest { $value }
sums-average = Average { $value }
sums-count = Count { $value }
wrong-count = { $count ->
    [one] 1 problem
   *[other] { $count } problems
}

# The page
cell-text = Cell
cell-is-gone = Someone deleted the cell that you were writing in. You had:
report-read-only = A report is worked out from a table. Change the table, or edit the report.
vary-read-only = A sensitivity table works these numbers out. Change the values above them or at their left, or the formula in its corner.
vary-one = { $formula } with { $cell } = { $value }
vary-two = { $formula } with { $cell } = { $value } and { $other } = { $second }
column-has-values = This column holds values. Clear it first to give it a formula.
write-here = Write here
# A report that is a text which an assistant writes
note-write-here = No text yet
note-press-enter = Click in the text to change it, or press Enter.
note-to-write = To write
note-written = Written
note-written-by = Written by { $name }
note-old = Out of date
note-old-by = Out of date, by { $name }
note-by-person = Written by a person
note-confirmed = Confirmed by a person
note-at-work = Being written
note-write = Write
note-replace = Replace This Text
note-is-theirs = A person wrote this text. To have another one written instead, choose Replace This Text.
note-asks-before = { $count ->
    [one] Gets 1 answer first that the text reads
   *[other] Gets { $count } answers first that the text reads
}
page-break-label = Page break
header-label = Header
footer-label = Footer
text-box-label = Text box
line-label = Line
contents-label = Table of contents
contents-repeated-label = Repeated table of contents · not printed
start-tag = Start
unchecked-tag = Not checked
figure-width-unit = %
table-drag = Drag to move table
table-row-drag = Drag to move row within table
section-menu = Section options
rename-section = Rename
section-checks = Checks…
duplicate-section = Duplicate
delete-text = Delete Text
move-up = Move Up
move-down = Move Down
delete-section = Delete Section
rename-column = Rename Column
column-holds = Holds
kind-text = Text
names-each-record = Names Each Record
is-record-of = Is a Record Of
record-of-none = Nothing
column-is-key = Names each record of this table.
column-names-record = Each value is a record of { $name }.
rename-record = Change “{ $name }” in the other tables too?
rename-record-where = { $count ->
    [one] 1 cell
   *[other] { $count } cells
} in { $places } still { $count ->
    [one] says
   *[other] say
} “{ $name }”.
rename-record-too = Change Them Too
rename-record-leave = Leave Them
records-still-named = { $count ->
    [one] 1 cell
   *[other] { $count } cells
} in { $places } still { $count ->
    [one] names
   *[other] name
} what is no longer here.
column-total = Total
total-none = None
total-sum = Sum
total-average = Average
total-count = Count
total-min = Smallest
total-max = Largest
about-grid = { $rows } × { $columns }
about-charts = { $count ->
    [one] 1 chart
   *[other] { $count } charts
}
about-records = { $records ->
    [one] 1 record
   *[other] { $records } records
}
about-filtered = { $shown } of { $records } records
about-filtered-grid = { $rows } × { $columns }, { $hidden ->
    [one] 1 row left out
   *[other] { $hidden } rows left out
}

filter-values = Values
filter-condition = Condition
find-value = Find a value
only-these = Only These
show-all = Show All
empty-value = (empty)
no-values = No values
note-first-question = Say in three sentences what matters most in [{ $name }].
report-needs-table = A report reads a table, or a grid with names in its first row. Insert one first.
chart-needs-cells = Select the numbers to draw first.
buttons-need-table = Filter buttons need a table or a report with something to choose from. Insert one first.
buttons-add = Add Column
buttons-none = Add a column to choose from.
buttons-more = { $count } more
done = Done

# Boxes
name = Name
name-example = Tax_rate
name-about = Formulas can use this name for { $cells }.
name-about-old = Formulas use this name for { $cells }. Leave it empty to remove it.
choices-example = Open, Paid, Late
choices-about = Separate the values with commas, or give the cells that hold them, as in =Lists!A1:A5.
sort-by-about = Click the columns in the order in which they count. Another click on one sorts it from Z to A, and a third leaves it out.
column-letter = Column { $column }
duplicates-about = Rows that say the same in these columns stay only once.
duplicates-need-column = Choose at least one column.
duplicates-removed = { $count ->
    [0] No row was there twice
    [one] 1 row removed
   *[other] { $count } rows removed
}
split-at = Split at each
split-at-other = Or at something else
split-at-example = Such as / or and
split-about = Each part goes in a column of its own. What is there already moves to the right.
split-nothing = No text there has it.
separator-comma = Comma
separator-semicolon = Semicolon
separator-space = Space
separator-tab = Tab
separator-dash = Dash
limit-kind = What fits
limit-none = Anything
limit-number = Number
limit-whole = Whole Number
limit-date = Date
limit-length = Letters in a Text
limit-from = At least
limit-to = At most
limit-from-example = 0, 2026-01-31 or B1
limit-to-example = 100, 2026-12-31 or B2
limit-about = What does not fit stays, gets a red corner, and is listed under Checks. One of the two values can be empty.
vary-across = Values in the top row go into
vary-down = Values in the first column go into
vary-example = Terms!B2
vary-about = The top left cell holds the result to work out. The cells inside show it for each pair of values.
question = Question in SQL, or a formula
question-about = A question reads tables, reports and grids whose first row has the names of the columns. To show some cells of a grid, write a formula: = Grid!A3:C9
note-question = What the text says
note-about = Write between brackets the names of the tables, grids and reports that it is about. An assistant writes the text, and you can change it.
checks-example = E40 = E52
checks-about = One on each line. Each has to be true.

# Names of the steps that can be undone
step-typing = Typing
step-text = Writing Text
step-insert = Insert
step-look = Formatting
step-merge = Merge
step-delete = Delete
step-loop = Circular Reference
step-lines = Lines Between Cells
step-hide = Hide
step-group = Group
step-size = Size
step-fold = Fold
step-fill = Fill
step-move = Move
step-resize = Resize
step-duplicate = Duplicate
step-crop = Crop
step-reset-size = Reset Size
step-alt = Alt Text
step-turn = Turn
step-order = Order
step-accept-size = The Size Is Right
step-paste = Paste
step-clear = Clear
step-insert-rows = Insert Rows
step-insert-columns = Insert Columns
step-move-rows = Move Rows
step-move-columns = Move Columns
step-freeze = Freeze
step-paper = Printing
step-sort = Sort
step-duplicates = Remove Duplicates
step-split = Split Text
step-limit = Limit What Is Typed
step-table = Make a Table
step-to-cells = Change to Cells
step-name = Name
step-choices = List to Choose From
step-conditions = Conditional Formatting
step-link = Link
step-vary = Sensitivity Table
step-lock = Lock Formulas
step-goal = Goal Seek
step-chart-in-cells = Charts in Cells
step-question = Edit Report
step-chart = Chart
step-checks = Checks
step-rename = Rename
step-kind = Column
step-rename-record = Rename Record
step-new-sheet = New Sheet
step-add-sheets = Sheets from a File
step-duplicate-sheet = Duplicate Sheet
step-delete-sheet = Delete Sheet
step-rename-sheet = Rename Sheet
step-move-sheet = Move Sheet
checks-fine = Nothing is wrong.
checks-wrong = To repair
checks-notes = Good to know
spelling-runs = Checking the spelling…
spelling-words = { $count ->
    [one] Spelling: 1 word
   *[other] Spelling: { $count } words
}
spelling-places = { $count ->
    [one] 1 cell
   *[other] { $count } cells
}
spelling-label = { $word }, { $place }
spelling-ignore = Ignore
spelling-learn = Learn
size-is-right = The Size Is Right
comment-on-text = Comment on the text
comment-on-place = Comment on { $place }
comment-needs-place = Select cells or words to comment on.
step-comment = Comment
step-file = The new file
step-assistant = Assistant
agent-added = Added the sheet “{ $name }”
agent-changed = Changed the sheets
agent-changed-cells = { $count ->
    [one] Changed 1 cell
   *[other] Changed { $count } cells
}
agent-missed = { $count ->
    [one] One edit no longer fitted, because you changed the same place.
   *[other] { $count } edits no longer fitted, because you changed the same place.
}
step-replace = Replace
step-filter = Filter
replaced-all = { $count ->
    [0] Nothing was replaced.
    [one] Replaced 1.
   *[other] Replaced { $count }.
}
replaced-some = Replaced { $count }. Left { $left } as they were, because the new text does not fit there.
kind-grid = Grid
kind-table = Table
kind-report = Report
go-to-cells = Cells

# What one sees of a sheet
page-view = Sheet
plain-text = Plain Text
show-in-sheet = Show in Sheet
summarise-selection = Summarise Selection
rewrite-selection = Rewrite Selection…
problem-in-line = Line { $line }: { $problem }
outline = Outline
fold = Fold
unfold = Unfold
fold-all = Fold All
unfold-all = Unfold All
about-text = { $count ->
    [one] 1 word
   *[other] { $count } words
}

expand-formula-bar = Expand or Collapse the Formula Bar

# Charts
chart-line = Line chart
chart-column = Column chart
chart-bar = Bar chart
chart-stacked = Stacked column chart
chart-shares = Column chart of shares
chart-stacked-bar = Stacked bar chart
chart-shares-bar = Bar chart of shares
chart-area = Area chart
chart-stacked-area = Stacked area chart
chart-doughnut = Doughnut chart
chart-scatter = Scatter chart
chart-pie = Pie chart
chart-waterfall = Waterfall chart
chart-timeline = Timeline
chart-number = Big number
add-chart = Add Chart
chart-title = Title…
chart-cells = Cells of the Chart…
chart-cells-field = Cells
chart-cells-example = A1:D13
chart-cells-about = The cells with the numbers and their names, or the name of a table or a report.
chart-kind = Kind of Chart
chart-on-cells = Chart on the Cells
line-in-cell = Line in a Cell
columns-in-cell = Columns in a Cell
wins-in-cell = Ups and Downs in a Cell
chart-in-cells-needs-numbers = Select numbers in a grid first. Each row gets its small chart beside it.
chart-to-cells = Move onto the Cells
chart-to-section = Move to Its Own Section
chart-legend = Series Names
chart-legend-usual = Where They Fit
chart-legend-top = Above
chart-legend-right = At the Right
chart-legend-bottom = Below
chart-legend-left = At the Left
chart-legend-none = Without Names
chart-numbers = Numbers on the Chart
turn-chart = Switch Rows and Columns
chart-axes = Axes
axis-values = Axis with the Numbers
axis-labels = Axis with the Names
axis-right = Axis at the Right
axis-title-example = Thousands
axis-range = From and To…
axis-from = From
axis-to = To
axis-automatic = Automatic
axis-needs-numbers = Write a number, or nothing for one that fits.
chart-series = Series
series-columns = As Columns
series-line = As a Line
series-area = As an Area
series-right = On the Axis at the Right
series-trend = Trend Line
series-numbers = Numbers
series-color = Color
chart-title-field = Title
chart-title-example = Sales by month
chart-up = Increase
chart-down = Decrease
chart-total = Total
chart-so-far = So far
chart-others = { $count ->
    [one] 1 other
   *[other] { $count } others
}
chart-not-drawn = { $count ->
    [one] 1 smaller one is not drawn
   *[other] { $count } smaller ones are not drawn
}
chart-only = Only { $name } is drawn
chart-share = Share
chart-in-thousands = In thousands
chart-in-millions = In millions
chart-in-billions = In billions
chart-in-trillions = In trillions
chart-empty = There are no numbers to draw yet.
chart-pie-below-zero = A pie cannot show numbers below zero. Columns and bars can.
chart-pie-zero = Every number is zero, so the pie has no parts.
chart-too-many = There are too many rows to draw side by side. A line can show them.
chart-too-many-records = There are too many rows for its height. A higher one can show them.
chart-no-dates = There are no dates to draw yet.
chart-today = Today
chart-quarter = Q{ $count }

## Records that an AI finds in documents

find-rows = Find Rows…
find-again = Find Again
find-rows-title = Find rows in documents
find-rows-now = Find
find-what = What to find
find-what-example = Every obligation: the clause, who has to do what, and by when
find-in = In
find-columns = Columns
find-columns-example = Chosen from what you write
find-in-documents = { $question }, in { $documents }
find-is-empty = Write what to find.
find-needs-documents = Choose the documents to read.
find-no-text = the documents have no text
find-table = Rows
step-find = Find Rows
step-add-found = Add
step-leave-out = Leave Out
step-change-found = Change
step-keep-found = Keep
found-searching = Being found
found-choosing = Choosing the columns…
found-reading = Read { $done } of { $total ->
    [one] 1 part
   *[other] { $total } parts
}
found-to-ask = not found yet
found-old = out of date
found-none = nothing found
found-count = { $count ->
    [one] 1 row found
   *[other] { $count } rows found
}
found-added = { $count ->
    [one] 1 row added
   *[other] { $count } rows added
}
found-read-whole = Read whole: { $files }
found-not-read = Not read: { $files }
found-read-rest = Read the Rest
found-row = Row { $row }
found-new = New
found-changed = Changed
found-gone = Not there any more
found-add = Add
found-leave-out = Leave Out
found-change = Change
found-keep = Keep
found-delete-row = Delete Row
found-bring-back = Bring Back
found-left-out = { $count } left out
found-more = And { $count } more

## Questions to AI in a table

answers = Answers
ask-question = Ask a Question…
change-question = Change Question…
get-answers-of = Get Answers…
get-answers = { $count ->
    [one] Get 1 Answer
   *[other] Get { $count } Answers
}
ask-again = Ask Again
confirm = Confirm
close = Close
confirm-answer = Confirm Answer and Go On
next-answer = Next Answer to Check
previous-answer = Previous Answer to Check
add-documents = Add Documents…
choose-file = Choose File…
open-document = Open Document
step-answers = Answers
step-confirm = Confirm
answers-count = { $count ->
    [one] 1 answer
   *[other] { $count } answers
}
answers-from-documents = { answers-count } from { $documents ->
    [one] 1 document
   *[other] { $documents } documents
}
answers-preparing = Looking at the documents…
answers-progress = { $done } of { $total }
answers-stop = Stop
answers-stopped = Stopped
answers-broke = It could not go on
answers-go-on = Go On
answers-answered = { $count } answered
answers-missing = { $count } not found
answers-show-missing = { $count ->
    [one] Show what was not found
   *[other] Show the { $count } that were not found
}
answers-failed = { $count } failed
answers-to-check = To check
answers-open = Still to ask: { $answers }
answers-get-all = Get All
answers-all-checked = There is nothing to check.
answers-none-here = Select an answer to confirm it.
answers-none-to-ask = Nothing is asked in these cells.
answer-get = Get Answer
answer-to-ask = Not asked yet
answer-waiting = Waiting
answer-at-work = Being answered
answer-out-of-date = Out of date
answer-not-found = Not found
answer-no-source = No source
answer-confirmed = Confirmed
answer-typed = Typed by a person
answer-other-numbers = Numbers from elsewhere
answer-unconfirmed = Not confirmed
answer-page = { $file }, page { $page }
ask-no-answer = the assistant gave no answer
ask-text-waits = it reads answers that are not there yet
no-document-here = There is no document here.
not-a-document = { $file } is not a document that can be opened from here.
next-to-check = Next to Check
kind-documents = Documents
document = Document
question-needs-table = A question is about each record of a table. Select a table, or make one from these cells.
ask-question-title = Ask a question
change-question-title = Change the question
question-name = Name of the column
question-name-example = Law
question-text = Question for each record
question-text-example = Does it end by itself?
question-example-of = Which law governs [{ $column }]?
question-reads = Reads
question-kind = Answer
question-choices = One of these
question-is-empty = Write the question.
question-needs-choices = Write what can be chosen, such as Low, High.
question-remove = Remove Question
answer-kind-choice = Choice
step-column-question = Question
step-documents = Documents
ask-title = Get answers
ask-cells = Selected cells
ask-column = Column { $name }
ask-table = Table { $name }
ask-text = Text { $name }
ask-book = All sheets
ask-also-answered = Also answer again what is not confirmed
ask-blocked = { $count ->
    [one] 1 cannot be asked.
   *[other] { $count } cannot be asked.
}
ask-set-up = Set Up an Assistant…
answers-need-folio = This file keeps answers, but not where they come from. Save it as a folio (.folio) first.
documents-need-column = Select a table with a column for documents.
documents-need-place = Save the folio first. Its documents are kept beside it.
documents-failed = One could not be added: { $why }.
documents-copied = { $count ->
    [one] 1 file was
   *[other] { $count } files were
} copied into the folder “{ $folder }” beside the folio.
documents-there = { $count ->
    [one] 1 was
   *[other] { $count } were
} there already.
documents-others = { $count ->
    [one] 1 is not a document
   *[other] { $count } are not documents
} that can be read.
documents-count = { $count ->
    [one] 1 document
   *[other] { $count } documents
}

no-review = Choose Compare to see what changed in the sheets.
review-comparing = Comparing…
review-count = { $count ->
    [0] no changes
    [one] 1 change
   *[other] { $count } changes
}
review-baseline-status = Compared with { $name } · { $changes }
review-proposal-status = Reviewing { $name } · { $changes }
review-stop = Stop Comparing
review-followed = Results that followed
review-more = And { $count } more
review-sheet-new = New sheet
review-sheet-gone = Sheet removed
review-sheet-named = Sheet renamed
review-new = New
review-gone = Removed
review-named = Renamed
review-moved = Moved to another sheet
review-rows-new = { $count ->
    [one] Row added
   *[other] { $count } rows added
}
review-rows-gone = { $count ->
    [one] Row removed
   *[other] { $count } rows removed
}
review-columns-new = { $count ->
    [one] Column added
   *[other] { $count } columns added
}
review-columns-gone = { $count ->
    [one] Column removed
   *[other] { $count } columns removed
}
review-column-named = Column renamed
review-formula = Formula
review-question = Question
review-name = Name
review-check = Check
review-text = Text
review-look = How it looks
review-records = Number of records

# Shapes, on the cells and on slides
shape-none = No Shape
shape-rectangle = Rectangle
shape-rounded = Rounded Rectangle
shape-oval = Oval
shape-triangle = Triangle
shape-diamond = Diamond
shape-hexagon = Hexagon
shape-pentagon = Pentagon Arrow
shape-chevron = Chevron
shape-arrow = Block Arrow Right
shape-arrow-left = Block Arrow Left
shape-arrow-up = Block Arrow Up
shape-arrow-down = Block Arrow Down
shape-arrow-both = Block Arrow Both Ways
shape-right-triangle = Right Triangle
shape-parallelogram = Parallelogram
shape-trapezoid = Trapezoid
shape-octagon = Octagon
shape-plus = Plus
shape-star = Star
shape-callout = Callout
shape-brace-left = Left Brace
shape-brace-right = Right Brace
shape-bracket-left = Left Bracket
shape-bracket-right = Right Bracket

# What a report is made of, in the panel
report-none = Select a report to see what it is made of.
report-table = Table
report-text = Text
report-sql = SQL
report-source = Made from
report-rows = Rows
report-columns = Columns
report-values = Values
report-leave-out = Leave out
report-totals = Totals
show-behind = Show the Records Behind
behind-needs-number = Select a number of a report first.
report-add = Add
report-count-rows = Number of rows
report-by = By
report-order = Order
report-order-up = A to Z
report-order-down = Z to A
report-largest-first = Largest { $name } First
report-smallest-first = Smallest { $name } First
report-show = Show
report-show-all = All
report-first = First { $count }
report-last = Last { $count }
report-show-other = Another Number…
report-how-many = 10
report-as = Shown As
report-up = Move Up
report-down = Move Down
report-to-rows = Move to Rows
report-to-columns = Move to Columns
report-rename = Rename…
report-remove = Remove
report-without = without { $values }
report-only = only { $values }
report-behind = Behind { $name }
step-behind = Show Rows
part-day = Day
part-month-of-year = Month and Year
part-month = Month
part-quarter = Quarter
part-year = Year
show-number = Number
show-share = Share of All
show-running = Running Total
totals-below = Total Row
totals-groups = Subtotals
totals-right = Total Column
value-count = Count
value-count-of = Count of { $name }
value-average = Average of { $name }
value-largest = Largest { $name }
value-smallest = Smallest { $name }
value-share = Share of { $name }
value-share-count = Share
value-running = Running { $name }
value-running-count = Running Count
keys-far = Go to the End of the Data
keys-extend = Select More or Fewer Cells
keys-row-start = Go to the Start of the Row
keys-first-cell = Go to the First Cell
keys-last-cell = Go to the Last Cell
keys-columns = Select Whole Columns
keys-rows = Select Whole Rows
keys-new-line = New Line in the Cell
keys-everywhere = Write in All Selected Cells
keys-fix = Fix a Reference with $
keys-check = Check or Uncheck a Box
