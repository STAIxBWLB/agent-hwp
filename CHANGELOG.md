# Changelog

Release notes are written in English only. This file is the source of truth, and
`scripts/release_notes.sh <version>` extracts the section for a version verbatim as the GitHub
Release body.

The workspace `Cargo.toml` `[workspace.package] version` is the single source for version numbers.

---

## [Unreleased]

**Added**

- Float a DocumentSpec 2.1 visual at a stated place in HWP and HWPX (#880), for example a full-page
  picture behind a cover title. Supported are the paper and the page with `behind_text` or
  `in_front_of_text`, and a paragraph with `square` or `top_and_bottom`. Offsets, alignment, stacking
  order and overlap are stated in the spec. A box that leaves the paper or its column, boxes at the
  same paragraph that overlap without consent and any other combination are refused. Shapes, groups and charts float as pictures
  only, and a text box does not float. A visual at the paper or page needs a paragraph without a
  table, an inline object or a visual anchored to the paragraph. No visual floats at or after a column
  break, at a heading that `section_strips` replaces, or, whenever `toc` is on, at the empty first
  paragraph it reserves. Table
  cells and the body of a section with several columns take inline visuals only.
- `ahwp render` lays body text out around a `square` or `top_and_bottom` picture anchored to a
  paragraph (#989). It used to draw the text over the picture, or the picture below its place when the
  file held saved lines, and it ignored the stated offsets. Saved lines beside or below the picture
  stay where they are, and a later paragraph starts below the picture only when the picture would
  cover its saved lines or when it holds a column definition or an object that takes space. The
  picture goes above saved lines only when they show that it pushed them down. Two saved parts of one
  line, left and right of an object, are drawn side by side instead of one below the other. The
  picture must be the only object laid out in its paragraph and come before its text, in a body of one
  column. In a file without saved lines a `square` picture must also touch the left or right edge of
  the column. Text on both sides of a picture in such a file, a caption, a rotation, a negative
  vertical offset and a paragraph that crosses the page or moves to the next one whole (#1027) keep
  the old drawing. The lines that `ahwp` saves in a file do not change, so text can still be drawn
  over the picture in a `.hwp` that `ahwp compose` or `ahwp convert` wrote: it holds lines that ignore
  the picture. Render the `.hwpx` from `ahwp compose` instead, which holds none.
- Put a DocumentSpec 2.1 picture in a section's header or footer with `location.header` or
  `location.footer` (#880), for example a chapter tab that repeats on every page of its chapter.
  Supported are the paper and the page with `behind_text`. `ahwp render` now draws such pictures at
  their stated place, above the body's behind-text pictures and below the text, instead of stacking
  them at the left margin. `examples/document-spec-v2/chapter-tabs.json` has a cover and two chapters.
  The page-hiding control does not hide them yet, and the order of pictures with different wraps in
  one header is not verified against Hangul (#1032).
- Put the table of contents of a DocumentSpec 2.1 document after its cover with
  `report_blocks.body_toc` (#885). It names the first and the last body section, lists only the
  headings between them and starts the page numbers at 1 on the first body page. `report_blocks.toc`
  keeps its output, except that a tab or line break in a listed heading becomes a space. Wrong
  section ids, a body without headings and conflicting page numbers are refused. When a heading
  holds only an object, even a dry run identifies the paragraph and asks for a text label.
  The page before the body must be wide enough for both columns. Before publishing a file,
  compose checks that the title and table fit on one page and that labels do not cross the
  divider into the page numbers. A section strip keeps a tab or line break inside its title.
  On a page with less than 150 mm of text the strip is as wide as that text. A page with
  no room for a strip is refused. With `toc` a strip stays 150 mm wide. A column break that
  ends the section before the contents becomes a page break, so no blank page precedes them.
  The compose report counts the tables and paragraphs of the strips and of
  the contents, also with `toc`, and the paragraphs inside native shapes of any DocumentSpec 2.x
  document. A dry run counts them too and warns when `toc` finds no heading to list.
- Use `report_blocks.section_strips` in a DocumentSpec section with several columns (#984). A strip is
  as wide as a line of the column it stands in, and a column with no room for a strip or for the longest
  unbreakable part of its title is refused.
  `toc` and `body_toc` still cannot be combined with such a section.
- `ahwp render --receipt <path>` binds one PDF to its `--layout-json` and `--report` files (#971).
  The receipt records the length and SHA-256 of the input and the three files, with the page
  selection, DPI, renderer version, font coverage and font outcomes. A layout from another render is
  detected when its bytes differ, even if the page count is equal. The receipt path must be free.
  An existing entry is refused before reading the document. The run never deletes or replaces a
  file there. It writes and syncs the receipt last, then publishes it in one step. If the directory
  cannot be synced afterwards, the run still succeeds even if the warning cannot be displayed.
  The receipt uses `render-receipt-v1.schema.json`. The layout and report formats are unchanged.

**Changed**

- The `ahwp render` report takes `input.format` from the file's content instead of its extension
  (#971).
- The JSON document model keeps `placement.picture_settings` for pictures in those six
  combinations, not only for paragraph-anchored `square` ones (#880). `ahwp cat --format json` shows the
  group on more pictures, and a conversion between HWP and HWPX keeps their text-flow and overlap
  flags. A form plan made by an earlier version for a document with such a picture no longer matches;
  run `ahwp slots --forms --json --occurrences` again and make a new plan.
- `ahwp render` keeps the height of an empty paragraph that holds only pictures in front of or behind
  the text (#880). It used the height of a text line, so the text after such a paragraph could move in
  a file without saved line positions. In a header or footer this also holds with saved line positions. Numbered paragraphs are laid out as before, and so are those
  that follow a column break or several columns in the middle of a section. The same holds in the
  first of two columns that start in the middle of a section, unless the pictures are placed
  relative to the paragraph.
- `ahwp paper build` sizes tables and pictures in a template with columns of unequal width to the
  narrowest column. Before, it left them at their own size in that layout
  ([#935](https://github.com/STAIxBWLB/agent-hwp/issues/935)).
- `ahwp compose` applies its rules for several columns to the whole `sections[]` entry that uses them
  (#1003). Equations and floating pictures on the other side of a section break from the columns
  composed before and are refused now. Captions, keep rules, tabs and line spacing under 100 percent
  were already refused there. Start a new `sections[]` entry for content that needs one column.
- `ahwp compose` refuses a table beside another text column when its columns are wider than that column
  in the units the file stores (#1003). Some tables that fill the column exactly in millimeters, such as
  15 columns of 5.4 mm in 81 mm, composed before and are refused now. The left and right outer margins
  of the table count too. Tables across the full body are
  checked as before.
- A DocumentSpec 2.x inline picture that just fits can be stored one HWP unit (1/7200 inch) narrower in a
  one-column part that follows a section break in an entry with several columns (#1003). A 128.24 mm
  picture there is stored as 36351 instead of 36352.
- In an entry with several columns, `ahwp compose` also refuses text in a column or table cell whose
  usable width is under 4 HWP units (0.014 mm), without any margin or indent (#1039). It composed
  before.

**Fixed**

- **The preview counts an inline table shorter than a text line with its own height** (#987): without
  saved lines, a paragraph whose only content is such a table kept the height of an empty text line,
  so the next paragraph started lower in the preview than in the converted `.hwp`, and a table that
  fits at the page end moved to the next page. So did the columns after a page area that ends with
  such a table. This holds for a table whose rows all have a stated height that adds up to that of its
  object, with at least 1440 HWPUNIT (about 5 mm) for the text of each cell and no line spacing below the
  letter height in it. Beside a list number or a visible control character, after a column break, in a section with
  notes and in a document with a keep rule, the line keeps the height of its text.
- A command that fails because a path is too long, as with an output name that leaves no room for the
  temporary directory beside it, now advises a shorter name or temporary directory (#1072).
  `ahwp render` names the option that took the name, except for the files of page images, which the
  message names by their path. `ahwp template` reports the code `output_name_too_long`. An export with
  `--media-dir` that fails while it copies the existing directory leaves no temporary directory behind.
- **An inline table that ends exactly at the page or column end stays there in the preview** (#987): a
  rounding difference could move the table to the next page or column although the line cache keeps it,
  or leave out a floating object in one of its cells. The fit is now decided in whole HWPUNIT, as in the
  cache, with or without a saved line, also for a table with hundreds of rows. A table whose own
  line is saved at the top of a page starts that page also when the paragraph before it is saved at the
  top of a page. It was drawn below that paragraph, for two full-page tables in a row outside the page.
- `ahwp render` counts the stored height of a vertically merged cell that is taller than the rows it
  covers, in an inline table whose cells hold no saved lines (#987). The rows kept their own heights,
  so the next paragraph started higher in the preview than in the `.hwp` that `ahwp` writes. The
  cell spacing of a table that outgrew its stored height was missing in the same way in a file with a
  keep rule, also where the table is fitted to the page, and a heading kept with a table that ends
  exactly at the page end moved to the next page.
- The layout report (`ahwp render --layout-json`) lists up to 100,000 parts of paragraphs, tables
  and cells. A part that draws nothing and is not listed no longer takes one of those places
  (#1070). In a two-column body a paragraph that holds only a picture took two or three, so the
  report of a large document ended earlier than it had to. Over the limit, the parts that open first in the document are kept and nothing
  after the first part that is left out; the order of the rows is as before.
- `ahwp render --layout-json` no longer reports one box over both columns of a page for a paragraph
  whose text is in one column and whose picture, chart or floating table is in the other. Each
  column has its own row, and an object belongs to the column it is drawn in. A paragraph whose text
  runs over the whole body keeps one row on a page. The letters of a chart in a body paragraph no
  longer count as source characters of the paragraph. The drawn page does not change (#1071).
- `ahwp render` paints the shading of a paragraph above every picture behind the text, as Hangul does
  (#992). A page with such a picture in its body used to move the shading of all its paragraphs below
  the behind-text pictures, those of the header and footer included, so the picture hid the shading.
  A page on which a behind-text table continued from the page before draws something keeps that
  order. So do a picture that draws a caption and the behind-text pictures after it, while the ones
  before it are below the shading. Hangul's order for these is not measured.
- **Empty paragraphs, 2.x error paths and cell pictures (#1016)**: The marker of a paragraph without
  text has the size of that paragraph, with and without saved lines, instead of 10 pt. Issues that
  `ahwp compose` reports for the body of a DocumentSpec 2.x file have paths that start with
  `$.document`, where the body is; 1.0 paths stay. A refusal of the layout check of a 2.x file, such
  as `keep_group_too_tall`, names the block of the spec and gives the composed paragraph in its
  message. A picture as wide as its cell is accepted alike as an image block and as a 2.x visual, with
  one HWP unit (1/7200 inch) for rounding. An image block of a table without any formatting, in a body
  of one column, keeps its older limit, the body width.
- `ahwp compose` writes a `.hwp` file that has a header or footer together with a picture, chart or
  shape (#880). It failed its own check of the finished file ("합성 문서 의미 검증 실패"): the
  writer gives the header or footer a box size when the document has a picture, and the check
  counted that size as a change of content.
- `ahwp compose` starts the document at the page number of its first section (#880). A `page_number` in
  a later section replaced the document's start number, so an earlier section could show the header or
  footer of the wrong odd or even pages.
- **Line caches written for table cells use the margins and width Hangul applies** (#1022): a cell
  whose own-margin flag is clear is measured with the inner margins of its table, whatever it stores,
  and a cell that stores less width than its columns at their width. Its text could wrap differently
  and its row come out too tall or too short in an `.hwp` converted from an `.hwpx` without saved
  lines. The preview now also gives an inline table with such a cell the height of its rows.
- `ahwp compose` refuses a column gap that leaves no width in the stored columns, and, in an entry with
  several columns, paragraph margins and indents that leave no text width in the column or the table
  cell (#1002). Both composed before, with lines one unit wide or past the edge of the column. The
  messages name the setting and the space available.
- **Clearer width and location refusals in `ahwp compose` (#1039)**: A table refused for its `width_mm`,
  or for a total that is too wide only before it is rounded for the file, gets a message with the two
  numbers that differ. Beside a text column, where the total before and after that rounding
  are both too wide, both are given. A refused table `width_mm` is shown with enough digits to give the
  same refusal when it is entered again, and when the gap leaves no column, no message
  gives a negative width for it. A `width_mm` more than 0.01 mm away from the sum of the columns is
  refused with that sum unrounded, so a sum that fits the column and is at most 2000 mm can be entered as it is shown. When the
  sum is just above the 2000 mm a width may be, the message also names that limit and the 0.01 mm; when
  no allowed width matches the sum, it asks for narrower columns. The refusal of columns that are too
  wide gives the same unrounded sum. A 2.x picture placed on the paper or page beside several columns is pointed to a
  separate one-column `sections[]` entry. A list name keeps the words the author wrote. The hint about
  cell indices appears only for `visuals[].location.cell`, not for a `header`, a `footer` or a list
  named `cell`.
- `ahwp compose` names the caption when it holds a line break, a tab, another control character,
  U+FFFE or U+FFFF (#1003). The dry run accepted such a caption and the real run failed without saying where.
- **Hard line breaks at spacing below 100% keep the saved pitch in one-column sections** (#994):
  `ahwp render` moved each line after a break down by a full line, so a composed page broke
  earlier in the preview than in the saved `.hwp`.
- **A caption of several lines below an inline table counts toward its line** (#994): the line
  height took in a caption only when it was one line, so the next paragraph started inside the
  caption. It now covers the gap and every line and paragraph of a caption below the table. A
  caption above still counts only when it is one line, as does one with vertical text.
- **An inline picture or chart that fits an empty page moves there** (#994): in one-column sections
  it stayed where it was and ran past the page bottom. One that is taller than the page body
  with the space before its paragraph is placed like a line of text in both formats, also in
  multi-column sections: it moves only when the space left cannot hold a text line, and the render
  report lists it as `paragraph_line_content_overflow`.
- The preview of a document without saved lines keeps the outer top and bottom margins and the
  anchor's line spacing of an inline table that grows past its stored height (#969). The next
  paragraph used to start too high, so the preview could break pages in other places than the
  `.hwp` ahwp writes. This covers tables whose cells hold only text, in documents without notes or
  keep rules. #997 lists the tables that still have the old line, such as captioned ones and those
  whose columns the preview paints at another width than their text is measured with.
- A table column without a single-column cell is drawn where the merged cells around it place its
  border (#978). The renderer used to split such cells evenly, so a border that only two rows of
  merged cells determine together was drawn in the wrong place, and an image as wide as its merged
  cell could cross it. Tables whose stored cell widths contradict each other, or leave a border
  open, are drawn as before.
- `ahwp render --layout-json` reports one row per column for a paragraph that continues in the next
  column, each with the characters drawn there (#1010). Without a gap between the columns, or when a
  file has no saved lines and the text moves to the next column inside a paragraph, it could report
  one box over both columns. A picture or table anchored in the paragraph belongs to the row of the
  column it is drawn in (#1071), and the letters of its caption, of a chart or of an equation are not
  counted as characters of a paragraph in columns. `source_chars` of a list item in the body no
  longer counts the characters of its number or bullet. A paragraph that holds only a chart now has
  a `para` segment in the segments output, so its layout row has an id to join to. The drawn page
  does not change.
- The segment schema says that a paragraph holding only a chart has a point segment, and that its layout
  row has no box when the chart is not drawn and the paragraph draws nothing else (#1039).
- Columns of unequal width keep their widths, the gaps between them and the divider when a document
  is converted between `.hwpx` and `.hwp` or a `.hwpx` file is saved again. Before, the output had
  equal columns. `ahwp render` draws saved lines, paragraph backgrounds and the divider at those
  widths in a simple section: one left-to-right newspaper column definition at its start, saved
  lines that fit the widest column and are narrower than the body, no keep rules, headers and
  footers only in the first paragraph, and no objects, notes, fields or page controls. Other
  sections with unequal columns render as before
  ([#935](https://github.com/STAIxBWLB/agent-hwp/issues/935),
  [#1028](https://github.com/STAIxBWLB/agent-hwp/issues/1028)).
- Writing `.hwp` now warns about a column kind or direction the format cannot hold instead of
  changing it silently ([#935](https://github.com/STAIxBWLB/agent-hwp/issues/935)).
- The Hancom checklist script (`scripts/hancom-regression.sh`) switches `current` to the new
  generation on every run; a second run used to leave it on the old one. It removes a generation only
  when `current` demonstrably serves another, refuses a destination another run is using, exits 4
  when it cannot confirm what `current` serves, and parses under the bash 3.2 of macOS
  ([#1040](https://github.com/STAIxBWLB/agent-hwp/issues/1040)). A prune removes only directories
  named `gen-YYYYMMDDTHHMMSSZ`, never a link or another `gen-*` folder beside them, and removes
  nothing when it cannot tell what `current` serves; a destination that takes no new directory is
  refused with exit 2, and so is a `current` that cannot be looked up
  ([#1042](https://github.com/STAIxBWLB/agent-hwp/issues/1042)).
- `scripts/hancom-regression.sh` refuses a destination inside the repository in any spelling, such as
  another case on a volume that ignores case. It also refuses a name with a tab or a line break
  and a path it cannot check, takes the directories it made away again when it refuses, and gives the same
  answer with `CDPATH` set
  ([#1066](https://github.com/STAIxBWLB/agent-hwp/issues/1066)).
- Reading `.hwpx` skips elements inside a table's `hp:inMargin`, and keeps an empty paragraph that a
  table cell writes as a self-closing `hp:p`
  ([#991](https://github.com/STAIxBWLB/agent-hwp/issues/991)).
- Converting to `.hwp` reports `text_wrap_unrepresentable` once for a table that has a text wrap but
  whose stored object data is too short to hold it, also when `.hwp` has no code for that wrap
  ([#981](https://github.com/STAIxBWLB/agent-hwp/issues/981)).
- `ahwp compose` stores one copy of a picture that several DocumentSpec v2 visuals use (#983). It stored
  one for each visual.
- `ahwp compose` refuses a `.` segment anywhere in an asset path, as documented (#983). `photo.png/.`
  embedded `photo.png`. The same check covers the paths that `certify` and `corpus` manifests name.
- `ahwp compose` names an unknown `section`, `paragraph`, `row` or `column` field and the fields allowed
  in its place (#983). It asked for an integer, even when the value was one.
- An `.hwp` converted from an `.hwpx` marks every body paragraph that defines columns, as Hangul and
  `ahwp compose` do. Before, only the first paragraph of a section had the mark
  ([#1007](https://github.com/STAIxBWLB/agent-hwp/issues/1007)).
- The `insert_blocks` edit and `ahwp paper build` size tables and pictures to the text width the
  preview uses when the page has a gutter with facing pages or top binding. Before, they took the
  gutter off the width as well. A page area with one column always takes the whole text width.
  `paper build` refuses a template whose columns have no usable width, or less than one unit for each
  column of a table; before, it left the tables there unfitted without a message. A generated table
  that fills the body no longer reaches past its right edge, and every column keeps a width. One with a
  row of cells that all span rows keeps a height in `.hwp`, and a nested table that is too wide for its
  cell states its whole width.
  `insert_blocks` refuses a table beside another column or in a table cell when the widths the file
  stores add up to more than the room there, and a picture beside another column when it is wider than the stored width of its cell. In a
  merged cell it checks that width in one column too, which can be a few units less than before
  ([#996](https://github.com/STAIxBWLB/agent-hwp/issues/996)).
- `ahwp render` of a file without saved lines moves the whole paragraph when its only content is
  an inline table that does not fit the page (#1001). The list marker and the page number controls
  (a restart, a hidden number) of the paragraph stayed on the page before, and the paragraph's
  border had no top edge on the page with the table. A bookmark, an index mark, a hidden comment,
  a memo, an odd or even page control or another field beside the table does not keep the line
  back, the next paragraph starts below the whole moved line, and the layout report lists the
  table on its new page also when it paints nothing. A table that moves to the next column starts
  at its top, without the space before its paragraph. A text paragraph whose first line opens the next page restarts the number on
  that page too.
- An edit of an `.hwp` gives a changed paragraph with a column definition its column bit when the
  original lacked it, as Hangul and `ahwp compose` do. A paragraph that is only laid out
  again keeps its header. `ahwp edit --verify`, `fill` and `redact --verify` notice when a changed
  paragraph is written without the bit, except for the one that holds the section definition.
  After paragraphs were added or removed, only the last one of the body is marked as the last
  ([#1037](https://github.com/STAIxBWLB/agent-hwp/issues/1037)).
- `ahwp edit` keeps the column width and position of the lines it breaks again in a `.hwp` with equal
  columns. It stored them as wide as the page body. The text below a changed paragraph space or a
  grown table moves with it there
  ([#985](https://github.com/STAIxBWLB/agent-hwp/issues/985)).
- A table cell that starts outside the grid of its table, which the preview does not draw, no longer
  changes the width of the drawn cells or the line of the table in a document without saved lines. The
  text of a narrow cell stood on fewer lines, and an inline table between two words was set apart
  ([#1013](https://github.com/STAIxBWLB/agent-hwp/issues/1013)).

## [2.9.0]

**Compatibility**

- Tables without a stated inner margin, and tables that state all four as zero, now lay out
  differently. A stated all-zero margin is zero, and an unstated one is Hangul's default
  (510/510/141/141); 2.8.0 could mix the two, so previews and generated line caches can move
  ([#893](https://github.com/STAIxBWLB/agent-hwp/issues/893)). JSON IR that wrote
  `inner_margins: [0, 0, 0, 0]` to mean "not stated" now gets zero margins; write Hangul's default
  values instead.
- A table's `textWrap` is kept where the output format can store it, instead of being written as
  TOP_AND_BOTTOM, so a converted table can wrap text differently from 2.8.0. `ahwp` writes a TIGHT
  or THROUGH table to `.hwp` as SQUARE, as Hangul did in the measured saves, and reports it as
  `text_wrap_unrepresentable`, so `convert --strict` refuses it. JSON IR always writes `text_wrap`
  for a table placement, and `new --from` refuses an edited wrap inside an object whose source is
  copied as is, except that `.hwpx` output of a table set to TOP_AND_BOTTOM there succeeds with a
  warning and keeps the source wrap ([#802](https://github.com/STAIxBWLB/agent-hwp/issues/802)).
- `edit` (every mode, and MCP `hwp_edit`), `fill`, `redact`, `split`, `merge`, `template` and
  `paper anonymize` refuse to write `.hwpx` from an input holding a table that `convert` repairs,
  where 2.8.0 wrote a file Hancom cannot open
  ([#904](https://github.com/STAIxBWLB/agent-hwp/issues/904)).
- `edit` and MCP `hwp_edit` refuse JSON IR input for HWP or HWPX output; create the document with
  `ahwp new --from` or `hwp_new` first
  ([#955](https://github.com/STAIxBWLB/agent-hwp/issues/955)).
- A report path that names the input or the output document makes `edit`, `redact`, `render`,
  `convert`, `split` and MCP `hwp_edit` fail instead of replacing that document. Most such runs stop
  before anything is written. When only the volume makes two names one file (NFC and NFD on macOS),
  or the report names a picture that a Markdown export extracts, some files can already be written.
  Check what those files hold before running again with another report path, not only that they
  exist: after `split --loss-report` the shared file can hold only the JSON report, and after an
  `edit --report` that had already published its output it holds the edited document. An
  `edit --report --dry-run` and a refused edit write no document, and the colliding report is
  removed, so neither file is there
  ([#900](https://github.com/STAIxBWLB/agent-hwp/issues/900)).
- A table row that only merged cells cover is now sized from those cells, as Hangul does. This
  applies when the table's cells hold only text and inline pictures, each picture alone in its
  paragraph without a caption or outer margins and with its affect-line-spacing setting off; #1013
  lists what still keeps the old height. Such a
  table can get shorter or taller in the preview, and the line height written for an inline one
  without a saved line can change, so page counts can change. When a merged cell covers such a row
  and none of its rows states `height_mm`, `compose` now stores at least the height of all its rows
  on the cell, where 2.8.0 stored one row's height per paragraph, so that stored height can grow
  ([#1011](https://github.com/STAIxBWLB/agent-hwp/issues/1011)).
- DocumentSpec accepts `columns` on a section and as a block. A section that uses more than one column
  refuses what `ahwp` cannot place there yet, such as captions, tabs, nested tables in a cell and
  `report_blocks.toc`; the error names the content and the way out
  ([#881](https://github.com/STAIxBWLB/agent-hwp/issues/881)).
- `compose` now stores a landscape page as Hangul does. 2.8.0 stored the width and height already
  swapped, which Hangul shows as a portrait page: compose such a document again. The page size of a
  landscape document converted to DOCX changes too
  ([#881](https://github.com/STAIxBWLB/agent-hwp/issues/881)).
- DocumentSpec refuses an explicit `null` in a version 1.0 field whose schema does not allow one,
  such as a style's `spacing_before_pt`, and names the field. This includes the fields under
  `document` in a version 2 spec. 2.8.0 read it as not stated: leave the field out instead
  ([#922](https://github.com/STAIxBWLB/agent-hwp/issues/922)).
- A multi-column `.hwpx` written as `.hwp` keeps its columns instead of becoming one column, and a
  dashed or dotted column divider is no longer swapped between the two formats, so converted files
  and page counts can change ([#876](https://github.com/STAIxBWLB/agent-hwp/issues/876)).
- `validate` reports a table cell whose row span reaches past the last row, as an error in `.hwp` and
  a warning in `.hwpx`, and a cell of an `.hwp` that starts past the last row. Built-document lint
  refuses a map whose roles share a style it cannot tell apart. A file or map that passed in 2.8.0
  can fail now
  ([#913](https://github.com/STAIxBWLB/agent-hwp/issues/913), [#840](https://github.com/STAIxBWLB/agent-hwp/issues/840)).
- `compose` prints its warnings on stderr when neither `--report` nor `--dry-run` is given
  ([#879](https://github.com/STAIxBWLB/agent-hwp/issues/879)). Horizontal bar
  charts draw their categories from the bottom up, as Hangul does, unless the category axis is
  reversed (`maxMin`); those run from the top down
  ([#938](https://github.com/STAIxBWLB/agent-hwp/issues/938)).

**Added**

- Compose one to four equal text columns in HWP and HWPX (#881). Set the gap and
  optional divider, switch layouts within a page and return to full width for a table.
  Compose checks table, image and chart widths against the active column, and images and charts in
  table cells against their cell, and says what to reduce when one does not fit.
  Hyperlinks and fields keep the column layout. A standalone inline picture or
  HWPX chart in a column raises its line to the object height. Compose rejects unsupported controls that
  would disable column flow. In a multi-column section it also rejects `keep_with_next`, `keep_lines`,
  line spacing below 100 percent, a caption on a table or an image and a tab character, in table cells
  too, and a floating table at any depth. Captions there are planned
  in #1004. A table cell there takes no nested table, chart, equation or floating image, and no image
  that shares its paragraph with text or another object, because the row height leaves them out (#1000).
  In a table with a row where every cell is merged, it takes no line break at the end of a cell (#1013).
  No cell there takes text larger than the first character of its paragraph (#987).
  The renderer and HWP line cache start the next region below the lowest
  line of text or inline table in the preceding columns, including after conversion.
  Grown rows and one-line captions above or below a table count toward its height.
  A full-width region can continue on the next page even when both lines start at zero.
  In a switched region, dividers stop after the last occupied column on each page.
  HWPX conversion keeps the page binding (`gutterType`), so only a left gutter narrows the body.
  A table of contents or section strips cannot be combined with columns yet; compose
  says which one to turn off.
- Compose inline images with a description at table cell paragraphs (#887). A DocumentSpec 2.1 image
  visual can name a table id, row, column and paragraph with `location.cell`, in both HWPX and HWP.
  The source picture bytes are kept. An unknown or repeated table id, an index out of range, a place
  covered by a merge and an image wider than the padded cell are refused with the spec path.
  Section, paragraph, row and column numbers accept whole numbers in any JSON notation (`1.0`, `1e0`),
  as the schema does, and a negative or fractional one is refused at its field.
- With `same_line_brackets`, `paper build` saves a separate caption record so venue lint can
  distinguish authored brackets from English translations. Use `--captions` for an anonymized
  copy. Lint warns when it has to infer an English caption from brackets (#825).

- Compose charts with stacked or percentage series, data labels, per-point colors, axis controls
  and adjustable bar gaps (#883). DocumentSpec 2.1 chart visuals can keep native HWPX data and
  explicitly request a rendered picture for HWP. Dry runs now report the HWP refusal for chart
  blocks before writing. A refused HWP chart visual names both policies that permit a picture.
  Chart labels use positions supported by each chart group. Render reports flag labels
  that do not fit, and sparse point colors retain the series defaults at other indexes.
  Series labels follow their own visibility setting. Point overrides preserve the intended
  visibility, placement and number format in Hangul. Zero slices keep requested labels.
  Percent-stacked axes default to percentages in previews and HWP pictures. Compose reports
  label position changes in table cells, headers and footers as well as body charts.
  The v2 example keeps each chart above its caption.
  HWPX axis titles and settings follow the chart even when axis definitions are reversed.
  Undersized pictures suggest increasing the dimensions or removing the title or legend.
  Font errors identify the missing family or unreadable file and explain how to supply it.
  HWPX import keeps readable chart data and supported styles when other options are
  unsupported. It ignores axes on pie and doughnut charts and omits overlong titles
  and invalid series colors. Series with an unsupported grouping appear unstacked.

- Compose editable HTTPS hyperlinks in body paragraphs and table cells in HWP
  and HWPX. Identical labels can point to different destinations, including
  addresses with multiple query parameters (#886).
- DocumentSpec 2.1 visuals can be native HWPX shapes and shape groups: rectangles, ellipses, lines
  with arrowheads, polygons, arcs and six presets, with fills, two-color gradients, borders and
  text. HWP output gets one picture for each shape or group, or a refusal under
  `required_native`. The picture keeps the shape at its stated size and adds what borders and
  arrowheads draw outside it. Compose reports a label that does not fit its shape, by the line
  heights and paragraph spacing Hangul saves for a text box. Labels with under 8 pt of text width
  after padding and indent, a line height under 100 percent, a line break at the end of a paragraph or over 1000 line breaks
  in one visual are refused (#879).

**Fixed**

- Compose starts a field or hyperlink with the character size of its own text (#881). The start took
  the size of the text before it or of the paragraph style, so a field or link that opened a
  paragraph could save its line with the wrong height.
- Draw the list marker of a body paragraph that holds only a picture at the size of the paragraph
  when the line is saved, and at no less than 8 pt (#881). The preview took the height of the saved
  line, so the number beside a 30 mm picture came out 30 mm tall. Without saved lines the marker stays
  at 10 pt (#1016).
- Draw a table row that no single-row cell sizes at the height its merged cells leave it, as Hangul
  does (#1011). The preview gave such a row the average height of the other rows, so the table came
  out too tall or too short and could overlap the text after it. The line that `ahwp` writes for an
  inline table without a saved line now uses the same row height; for a table that stores no height
  it used one line of text before. When
  the rows state no `height_mm`, `ahwp compose` now stores at least the height of all its rows on a
  merged cell that covers such a row; it stored one row's height per paragraph before. All of this
  applies to tables whose cells hold only text and inline pictures, each picture alone in its
  paragraph without a caption or outer margins and with its affect-line-spacing setting off. A table
  with a nested table, an equation, a shape, a
  chart, any other picture, or text that ends in a line break keeps the row heights it had (#1013).
  With line spacing below 100 percent or mixed font sizes in a line, the line written to `.hwp` can
  still be shorter than the drawn table (#987). A cell that starts outside the table's columns,
  which the preview does not draw, no longer sizes a row.
- DocumentSpec v2 errors about an asset path, crop, text box text or text box color name the field where
  it is in the spec, such as `$.visuals[0].content.path`. The path left out `content` before (#887).
- A table that states all four inner margins as zero reads back as zero (#893). An all-zero
  `inner_margins` array was how the IR said "no margins stated", so `cat --format json`, the
  preview and the line layout replaced a stated zero with 510/510/141/141. Now only a `0xffff`
  side inherits, and every producer that means Hancom's default padding writes it into the table:
  a DocumentSpec table without `padding_mm`, a Markdown or HTML table, and an HWP 3.0 table keep
  the defaults they had. The fix holds for a body table, a table nested in a cell, a caption and a
  text box, in both formats, and an HWP 5.0 -> HWP 5.0 rewrite stays byte-identical.
- A saved line that ends in a hard break counts once above a mid-page change to two columns (#881).
  The preview moved the lines after such a break, and the columns below them, too far down.
- A landscape section and a section with a left gutter keep the page body Hangul gives them (#881).
  The preview draws the text after the gutter. Generated line caches and the header and footer boxes
  of an `.hwp` written from a `.hwpx` with embedded binary data (#995 covers the rest) use the rotated
  width without the gutter, and DOCX states the page as drawn. Some of these used the portrait width
  or ignored the gutter before. Header and footer lines in such sections take the new width and otherwise keep the
  rule they had.
- `convert --out-dir` with a password converts each protected input once. It converted and reported
  them twice before (#913).
- `.hwp` output caches the lines of more table cells inside the table's margins, where Hangul draws
  them (#914): cells converted from HWP 3.0, and HWPX cells without `hp:cellMargin` whose
  own-margin setting (`hasMargin`) is off. Those lines were as wide as the whole cell before. A side
  missing from `hp:inMargin` keeps Hangul's default instead of reading as zero, and an `hp:inMargin`
  written as a start and an end tag is no longer skipped.
- A table cell whose row span reaches past the last row no longer makes a `.hwp` that Hangul refuses
  (#913). Hangul opens such an `.hwpx`, but not the `.hwp` written from it. Writing `.hwp` now ends
  the span at the last row and warns. `validate` reports the span as an error in `.hwp` and as a
  warning in `.hwpx`. In `.hwp` it also reports a cell that starts past the last row, which Hangul
  drops; it took one such cell for a damaged caption before.
- Rendered shapes match Hangul more closely: HWPX shape text follows the stated vertical alignment,
  text boxes apply their top and bottom margins, rounded corners have the full radius, linear
  gradients run in Hangul's direction, and PNG output no longer paints a gradient as one color. A
  grouped shape that covers an earlier one also covers its text when every text in the group has a
  known shape. Line caches of grouped shapes use
  the width of each child. Text after a manual line break in a shape, text box, caption, header,
  footer or note keeps its saved position instead of moving down one more line (#879).
- `ahwp compose` prints its warnings on stderr when neither `--report` nor `--dry-run` is given.
  They were in the JSON report only, so a label cut off by its shape went unnoticed (#879).
- Built-document lint resets the reference-list walk at each section boundary, so body paragraphs
  in a later section no longer count as reference entries after a bibliography in an earlier one.
  The blind-review guide now describes what the built-copy scan checks (metadata, history and
  identifying-role paragraphs) and recommends `paper anonymize -o` when it reports findings, and
  the refusal for an identifying role sharing a style with a non-identifying role names the
  blind-review rule and the ordered next steps: fix the map, rebuild, lint the new output, and
  only then anonymize the rebuilt file with the corrected map (#841).
- A table's `textWrap` now survives conversion instead of being dropped. The HWPX reader carries
  `hp:tbl@textWrap` into the placement, the HWPX writer emits it back, and the `.hwp` writer encodes
  it in object-common attribute bits 21-23 (SQUARE 0, TOP_AND_BOTTOM 1, BEHIND_TEXT 2,
  IN_FRONT_OF_TEXT 3, as measured on Hancom 12.30.0). Hangul saved TIGHT and THROUGH with SQUARE's
  code there, and the writer does the same, so a `.hwp` round trip turns those two into SQUARE
  (#802). The default wrap is TOP_AND_BOTTOM, as in every fixture: a table without a placement, and
  a `hp:tbl` without `textWrap`, keep the 0x082A high half (0x282A with a caption, which sets bit
  29) in a header that the writer builds. A table that still has its stored object-common data
  keeps the high half stored there, so without a placement a stored SQUARE stays SQUARE. When a `.hwp` table's placement wrap is
  edited after the read, only bits 21-23 of its stored object-common attributes are patched; an
  unedited table stays byte-identical. A TIGHT or THROUGH table written to `.hwp`, and an HWP5-code
  table written to HWPX, is reported as `text_wrap_unrepresentable` instead of changing silently. A
  table placement now always writes `text_wrap` in JSON IR, SQUARE included, so a SQUARE table
  survives a JSON round trip. JSON IR exported by 2.8.0 omits the field for some tables: a missing
  `text_wrap` is read from the table's stored object-common attributes when it has them (a table
  from `.hwp`), and as TOP_AND_BOTTOM otherwise. An explicit wrap, Square included, is honored as
  written. `new --from` JSON IR refuses an edited table wrap inside an object whose source is copied
  as is (a header, footer, note or text box read from `.hwp`, an `hp:container` from `.hwpx`), where
  the edit was dropped without a word. One case publishes with a warning and keeps the source wrap:
  `.hwpx` output of a table that says TOP_AND_BOTTOM there, because 2.8.0 JSON reads back that way
  unedited. The advice for an `{"Hwp5Code": n}` wrap now says that only 4-7 fit `.hwp` and that any
  other code must change.

- Commands that write `.hwpx` from an existing document (`edit` in every mode, including form
  bindings and MCP `hwp_edit`, plus `fill`, `redact`, `split`, `merge`, `template` and `paper
  anonymize`) now refuse an input holding a table that `ahwp convert` repairs, instead of writing it
  (#904): a table with a row in which no cell starts, which Hancom cannot open, whose cells all
  start below its row count, outside XML the writer copies as is (`hp:container`). A grid that a
  stray cell puts outside that repair is written unchanged, as before, and `validate` still flags
  it. The refusal locates a table by its body paragraph and its number among the
  objects there, as `validate` now does too. It lists every such table of the input. `merge` stops at
  the first input that has one, and `template` gives the first table and the number of others. It
  describes the repair in words: copy the document to
  a new regular file with its real extension, whatever its name and whether it is a symbolic link,
  then `convert` that copy to a new file (over MCP the matching tools). When a formula field makes
  convert refuse, or the `edit` batch splits a cell, the new file is an `.hwp` that is fixed in Hangul
  and then converted. JSON IR that `new --from` refuses goes to a new `.hwp` first. The text says how
  to give a password and
  what to check again afterwards. `validate`, `convert` and `new --from` use the same text. It comes
  before any address is resolved or any report is written, except the edit-report-v1 refusal record
  that `edit --report` and MCP `hwp_edit`'s `report` ask for. `.hwp` output is unchanged. An
  in-place edit of a protected document still gets its protection refusal first, and form bindings
  keep their 64 MiB input limit first. MCP `hwp_put_file` still stores such an upload, so
  `hwp_validate` and `hwp_convert` can reach it.
- `edit` and MCP `hwp_edit` now refuse JSON IR input for HWP or HWPX output
  before applying edits (#955). Create the document with `ahwp new --from` or
  `hwp_new` first, then edit it. JSON and Markdown output remain available.
- Horizontal bar charts now draw in the order Hangul uses: categories run from the bottom up, and
  the series of a clustered chart, with its legend, are reversed to match. A chart whose category
  axis is reversed (`maxMin`) runs from the top down with its value labels above the plot. This
  applies to renders and to the chart picture in an `.hwp`; the native chart data is unchanged. The
  JSON document model records a reversed axis as `reversed_categories` (#938).

- A table row with more than 65,535 cells no longer panics the HWPX reader or wraps its
  `row_cell_counts` entry. The reader refuses such a table with a typed error naming the row and
  count, and the writer refuses the same table from IR before any output is written, so a
  document `ahwp` wrote always reads back. The writer's check covers tables held in the model; a
  table that exists only inside a verbatim `hwpx_raw_xml` capture in hand-written JSON IR is not
  counted by it (#901).

- Composed HWPX tabs use the alignment and leader of the stop the text reaches,
  even when a long run skips an earlier stop (#908). Compose reports missing or
  substituted fonts and layout limits encountered while measuring these tabs.

- `edit --verify` now accepts HWP output when a table with one unset dimension
  reads back at the cell grid's width and height. The writer is unchanged (#916).

- Full and surgical HWPX writes reserve the IDs of raw objects before assigning new
  IDs in the same section, including IDs with single quotes or another paragraph
  namespace prefix (#858).

- Built-document lint checks every paper role that shares a style among the body, body-first
  and reference roles instead of keeping only the last role per style id, and refuses a lint
  map whose front-matter field or heading role shares a style with any other role (naming both
  roles and the map) instead of reporting clean on the dropped role. Under the blind-review
  rule it also refuses a map where `author_en`, `affiliation` or `affiliation_en` shares its
  style with a role that does not identify the authors, while sharing among `author_en`,
  `affiliation` and `affiliation_en` only stays accepted (#840).

- Citation scanning follows Markdown emphasis and strikethrough boundaries, so
  unsupported groups report the key and line before any partial expansion.
  Paper build counts LF, CRLF and standalone CR in YAML front matter (#820).

- Citation prefixes and suffixes keep their spaces across Markdown hard breaks and
  blockquote markers. Author-year citations now show `n.d.` before any disambiguating
  suffix or locator, even when the author is suppressed. Strikethrough inside a citation
  group spanning its key reports the key and source line. Strikethrough around the
  complete group still works (#853).

- A DocumentSpec YAML integer field accepts a whole-number float such as `50.0` under a local tag
  (`!pct 50.0`) or inside a tagged mapping or sequence, as it already did without the tag. A block
  or a run with a local tag (`!b {type: paragraph, ...}`) is no longer refused (#942).

- `lint --venue` resolves figure and table references before collecting bibliography
  entries. It checks figure caption references and reports the original line including
  YAML front matter. Relative HTML images retain surrounding entries. Source lint excludes captions
  and math-only paragraphs for math-enabled builds and retries literal text if math
  import fails. References to level 5 and 6 headings use the heading text as in `paper build` (#873).


- A multi-column `.hwpx` written as `.hwp` (`convert`, `paper build` with an `.hwpx` template and
  any other HWP5 write of an HWPX-read or authored document) keeps its column count, gap, kind,
  direction and divider instead of becoming one column (#876). The HWP5 writer builds the column
  definition from the document model when it has no native payload; a native payload and
  one-column documents are written as before. Unequal column widths are written as equal columns
  with a warning. `edit --verify` accepts the built definition and still fails when a column
  setting is lost.
- A dashed or dotted column divider keeps its style between `.hwpx` and `.hwp` (#876). Hangul pairs
  the `hp:colLine` name `DOT` with HWP5 code 2 (dashes) and `DASH` with code 3 (dots), as on table
  borders; ahwp had the two swapped, in `.hwpx` renders too.
- `.hwp` output of an `.hwpx` without a tab table no longer gives automatic tabs to a paragraph that
  references tab definition 1 or 2 (#906). Such a reference is undefined, and Hangul reads it as an
  empty definition; `.hwpx` output and `merge` already did.
- The line caches `.hwp` output writes for header, footer and table-cell paragraphs follow the
  paragraph's margins and space before, as Hancom saves them (#912). They kept the full container
  width and started at the top, so a reader that trusts the cache drew the text too wide and too
  high. The container width is rounded down to a multiple of 4 HWPUNIT before the margins come off,
  text wraps at the reduced width, and a line narrower than 1440 falls back to 1440 from the left
  edge. Captions, text boxes, notes, and headers in landscape, multi-column or gutter sections keep
  their previous caches. A header or footer with only some saved lines keeps those before its first
  paragraph without one and lays out the rest below them. An `.hwp` cell edit that leaves the
  table's height unchanged now more often keeps the saved line records of the paragraphs after the
  table. Text after a table also starts below a vertically merged cell that is taller than the rows
  it covers; it used to overlap the cell, in 2.8.0 also for a merged cell with long text. When two
  merged cells overlap in rows, the renderer no longer makes the table taller than they need.
- Generated HWP line caches now include the space after a table-cell paragraph
  before placing the next one, including after an inline picture. The renderer
  uses the same spacing and picture height for uncached cells (#933).
- Converting a partly cached header or footer with the most negative hanging
  indent no longer overflows when recomputing a saved line (#933).
- Rendering cells, headers and footers without saved lines now uses the same
  paragraph margins and spacing as generated HWP lines. Generated header and
  footer lines also include the space after the preceding paragraph (#950).
- Text after an inline table no longer starts inside the table when `.hwp` output lays out a document
  without saved lines and the table has rows stored taller than their text (#954). The table's line
  now has the height Hangul gives it: each row takes its stored height or its text's, whichever is
  more, plus cell spacing, the table's own outer margins and a single-line caption above or below.
  A cell containing another object makes the stored table height a minimum. A table taller than
  the page body also keeps its stored object height.
- A report path that names the input or the output no longer replaces that document (#900).
  `edit --report` and the MCP `hwp_edit` `report` argument wrote the JSON report over it, in refused
  runs too. The run is now refused before anything is written, and the message names both arguments;
  `edit` also refuses a report on its `--ops` file. `redact --report`, `render --report` and
  `--layout-json`, `--loss-report` and `split --range-report` share the check, so `redact` and
  `render` now also catch a different spelling of an output that does not exist yet. When only the
  volume makes two new names one file (NFC and NFD on macOS), the run fails without writing the
  report over the document.
- Dry runs and refused edits remove a JSON report that the filesystem also exposes as
  the requested document. Strict legacy conversion does the same for its loss report.
  Markdown conversion protects extracted pictures in default and custom media directories
  from being overwritten by the loss report (#945). MCP edit errors name the arguments
  `report` and `output` when both paths reach the same file.
- `.hwp` output no longer caches a table-cell paragraph that holds only an inline picture as a
  text line (#888). The line is now as tall as the picture, with an 85% baseline gap and the
  paragraph's own line spacing, as Hancom saves it, so layout no longer reads the picture as
  overflowing its row and the text after it starts below the picture. The rule covers a lone
  treat-as-char picture with zero outer margins in a table cell; captions, text boxes, body
  paragraphs and other shapes keep their previous line caches.
- `ahwp validate` no longer recommends the HWPX round trip without a warning for a captioned
  equation or drawing object that lacks a flag Hancom requires (#842). That route can lose the
  object, the caption or both, or move the caption into the body. The error now advises a rebuild
  and says so. The advice for tables and pictures is unchanged.
- DocumentSpec v1 now accepts integral floats such as `160.0` for integer fields in JSON and YAML.
  Forbidden nulls and fractional values for integer fields report the field path, including in a v2 document body
  (#922). The schema and its bounds are unchanged.

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/agent-hwp/actions/runs/52688444400
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [2.8.0]

**Compatibility**

- `compose` writes a style's `margin_left_mm`, `margin_right_mm`, `spacing_before_pt` and
  `spacing_after_pt` at the requested value; 2.7.0 wrote half of it. The same spec can now run onto
  more pages, and a spec tuned against 2.7.0 output has to halve these four values to keep its look
  ([#909](https://github.com/STAIxBWLB/agent-hwp/issues/909)).
- HWPX `DOT` and `DASH` on the four sides of a border fill (`hh:borderFill`, shared by table,
  cell, paragraph and page borders) are read and written the way Hangul draws them. An existing
  `.hwpx` keeps the names stored in it, so an HWPX file that 2.7.0 or earlier converted from an
  `.hwp` with dashed or dotted edges now previews and converts with the other style; convert the
  original `.hwp` again to restore it
  ([#892](https://github.com/STAIxBWLB/agent-hwp/issues/892)).
- `paper build -o <name>.hwpx` writes an HWPX package instead of HWP 5.0 bytes, and an `-o` name
  whose extension is neither `.hwp` nor `.hwpx` in any letter case, or that has none, is refused
  ([#815](https://github.com/STAIxBWLB/agent-hwp/issues/815)). Top-level body tables generated from
  the manuscript that are wider than a template column of known width are narrowed to it when the
  column leaves at least one unit per grid column; the fitter skips retained template tables
  ([#867](https://github.com/STAIxBWLB/agent-hwp/issues/867)).
- `new --from`, `paper build` and `convert` to `.hwpx` drop a table row that no cell starts in, and
  refuse such a table when one of its cells holds a formula. This applies to tables the
  writer rebuilds that have at least one cell and whose cells all start below the row count; only
  row addresses are checked, so a cell with an out-of-range column address does not stop it. A table kept as captured HWPX XML is written as it was, and one with no cells or
  a cell starting at or beyond its row count keeps its own row numbering (tables nested in its cells are still checked); `validate` points either back
  to its source when a declared row has no starting cell. `validate` reports a covered row as an error (JSON
  `valid: false`, exit 1) when it detects HWPX content; HWP 5.0 content is not checked for it,
  whatever the file's extension, so a script that gates on it can stop on a file that passed in 2.7.0
  ([#877](https://github.com/STAIxBWLB/agent-hwp/issues/877)).
- A `.hwp` file whose line layout ahwp writes now stores tab widths, leaders and indent flags with
  it, so its bytes can differ from 2.7.0 output for paragraphs with tabs or indents
  ([#902](https://github.com/STAIxBWLB/agent-hwp/issues/902),
  [#910](https://github.com/STAIxBWLB/agent-hwp/issues/910)). Previews measure HWP tab stops at
  their stored distance and align standalone inline tables to their paragraph the way the measured
  Hangul files do, so rendered pages can differ from 2.7.0
  ([#896](https://github.com/STAIxBWLB/agent-hwp/issues/896),
  [#890](https://github.com/STAIxBWLB/agent-hwp/issues/890)). On the first line of some indented
  body and table-cell paragraphs a left tab stop is now measured from the column or cell edge, and
  a paragraph without a line cache frames its first line at that line's start; in the cases the
  Fixed entry lists, the tab's position, its synthesized `.hwp` advance and the preview image can
  move from 2.7.0 output ([#898](https://github.com/STAIxBWLB/agent-hwp/issues/898)). An `.hwpx` that 2.7.0 or earlier
  converted from an `.hwp` keeps the tab stops it stored, at twice their position; its no-leader and
  solid leaders are right, dashed and dotted are swapped and the other eight styles are stored as
  `DASH`. Convert the original `.hwp` again to restore them, unless 2.7.0 `paper build` wrote it:
  that builder stored the equation-number right tab without the unit conversion, so 2.8.0 reads
  it at half the intended position, while an `.hwpx` 2.7.0 converted from it already has the
  intended stop. Rebuild such a manuscript with 2.8.0; keeping that `.hwpx` keeps only the
  equation-number stop right, not stops inherited from an `.hwp` template. An `.hwp` that 2.7.0
  or earlier converted from an `.hwpx` lost the custom tab stops; convert the original `.hwpx`
  again to restore them.
- `paper build --bib` refuses a narrative citation whose locator bracket carries a note, such as
  `@en [p. 4, note]`; 2.7.0 resolved the key and left the bracket as prose. Move the note outside
  the bracket. A valid locator bracket such as `@en [p. 4]`, which 2.7.0 also left as prose, now
  becomes part of the rendered citation ([#818](https://github.com/STAIxBWLB/agent-hwp/issues/818)).

**Added**

- DocumentSpec paragraphs and styles can keep lines together or stay with the next
  paragraph using `keep_lines` and `keep_with_next` (#884). Set either to `false` to
  override a style. An inline table can stay with its signature, while a floating table
  can continue across pages with its header rows. Each table can override the v2 placement
  default. To decide where a group starts, the renderer wraps its text with list
  and note markers, the current page number, inline equations and embedded tables.
  It also reserves space for pictures, captions and other objects that move the
  following paragraph down. Table captions wrap at the available width and rows
  grow to fit equations. After a mid-page switch to two columns, a group that fits
  on a fresh page moves there intact if both columns are too short. Fixed
  multi-column sections keep their saved column breaks. If the group cannot fit
  on an empty page, `compose` and `compose --dry-run` report `keep_group_too_tall`
  with the section and paragraph before writing the file.

- DocumentSpec v1 tables support cell and row defaults, solid fills, per-side borders,
  padding, vertical alignment, minimum row heights, repeating headers, table alignment and
  outer margins (#878). The authoring manual includes editable approval and purchase tables
  and a reusable HWPX blank. Rows entirely covered by spans are refused with their path.
  HWPX and HWP preserve cell margin overrides during conversion. JSON inspection and the
  preview use the table margins when a cell inherits them.

- DocumentSpec v1 styles carry `char_width_percent` (50-200), `letter_spacing_percent` (-50 to 50),
  `indent_first_line_mm` (negative for a hanging indent) and `tab_stops` with `left`, `center`,
  `right` and `decimal` alignment and `none`, `dot`, `dash` and `solid` leaders (#882). A run may
  set the width and spacing itself. The tab character is written as `\t` inside a text run. Both
  formats store the stops, HWPX as semantic definitions and HWP as the native TAB_DEF record, and
  `cat --format json` reports the same items from either file. The renderer measures text with the
  width and spacing applied, so the line breaks and the page count follow. An out-of-range value
  exits 1 and names the JSON path. A spec that sets none of the fields keeps its bytes. The
  authoring manual documents the fields and includes a typography example. Inheriting styles
  share the base style's tab stops. Inserting a style preserves existing tab references even
  when the source omits its tab definitions.
- The DocumentSpec v1 schema now rejects empty table rows as the compiler does. For an invalid
  border width, the error lists the accepted widths. Negative padding produces a single error
  at the field that sets it (#882).

- `paper build -o <name>.hwpx` writes an HWPX package through the `convert` writer, from an HWP
  or HWPX template (#815). Before, it wrote HWP 5.0 bytes under the `.hwpx` name. The `-o`
  extension picks the format in any letter case; `.hwp` output is unchanged, and any other
  extension, or none, is refused before anything is written. `.hwpx` output refuses a loss the
  HWPX writer itself reports and prints the other losses as warnings, as `ahwp edit` does (#583).
  Such a refusal names the next step (remove the object in Hangul and inspect again, or `-o
  <name>.hwp` from an HWP template).
  It does not publish an HWPX template's preview images, and font substitution warnings stay
  `.hwp` only because the HWPX writer computes no line layout.
- `paper build` can emit native figure and table caption numbers with the opt-in
  `native_caption_numbers` paper-map setting. Hancom updates those numbers when objects move;
  body references remain typed text and do not update. Built venue lint reads the stored number
  when matching the mapped label. Unsafe cases, including retained native numbers and figure/table
  counter starts or resets, keep typed numbers and report a warning.
- Cross-reference fields (HWP 5.0 `%xrf`, HWPX `CROSSREF`), equation numbers (auto number kind
  5, `EQUATION`) and equation captions survive HWP 5.0 <-> HWPX conversion (#831). Tables,
  pictures and equations keep the object id a reference names, so HWPX -> HWPX now keeps those ids
  too. Duplicate source ids are made distinct. During conversion, missing or shared references
  stay as written and missing targets are reported. During merge, a missing or shared reference
  gets a fresh unused id when its original id would bind to an object already in the result;
  supported table, picture and equation references follow remapped objects. Merge, table cloning,
  and both writers reserve source reference targets when they allocate a fresh object id, so a new
  object cannot give an unresolved reference an unintended target.
- `hwp-convert` citation parsing supports Pandoc group prefixes and suffixes, `p.`, `pp.` and
  `chap.` locators passed to CSL, and suppressed-author `-@key` citations in numeric and author-year
  styles. Page locators accept a number, range or comma-separated list in digits or well-formed Roman numerals,
  optionally ending in `passim`; a chapter locator takes one number. Narrative locator brackets hold
  only a locator. Text after a locator value in a bracketed group remains suffix text, and authored
  `p.`/`pp.` labels are preserved. Malformed values, affixes containing square brackets, another
  `@` reference, inline Markdown formatting, backslash escapes, character references, or semicolon
  segments without a citation key are refused with the key and source line (#818).

**Fixed**

- On the first line of a justified or left-aligned paragraph with no right margin, a LEFT tab
  stop is measured from the column's left edge, and in a table cell from the cell content's left
  edge, so a line start moved by that paragraph's left margin or first-line indent reaches the
  stop where Hancom puts it (#898). The renderer compared a pen taken from the edge with a stop
  measured from the edge, which made a stop inside that inset look already passed, so the default
  interval won. In the same scope, a tab definition with `autoTabLeft` set also stops where a
  hanging indent's body starts, `margin_left - indent` from the edge. Every other case keeps the
  line-start origin: a tab on the second or later line of a wrapped paragraph,
  a centred or right-aligned paragraph, a stop in a paragraph with a right margin, a stop in a
  paragraph that carries a list marker (outline, number or bullet), a right, centre
  or decimal stop, and the default interval, which is where a tab under `autoTabRight` already lands when
  no explicit stop remains, because the automatic right stop is not synthesized. Measured on Hancom 12.30.0 with the probe in the
  issue, the five first-line tabs that moved now read 121.32, 81.32, 41.32, 121.32 and 61.28 pt
  against Hancom's 124.80, 84.80, 44.80, 124.80 and 64.00, a constant 3.48 pt short in the body
  and 2.72 pt in a cell - the shaped label's width - where before four of them overshot Hangul by
  36.52, 76.52, 36.52 and 17.28 pt, their own inset less that width, and the `autoTabLeft`
  paragraph fell 43.48 pt short of it, the 40 pt from its grid stop to the automatic one plus
  the same 3.48 pt. The automatic stop is not declared by the tab definition, so it exists only
  on that measured line and every other line falls back to the default interval it had before:
  it carries no declaration, and being the measured line is a flag rather than a distance, so a
  first line that starts exactly on the edge keeps it. A caption, a
  text box, a header, a footer and a note keep the line-start origin too - the probe measured the
  body and a table cell, and those containers share the cell's layout path without being one - as
  does a paragraph with a right margin. A list marker is left out whole rather than counted in
  that inset: the renderer paints it left of the first line and shifts that line by its advance,
  so the advance lands inside the measured inset while the synthesized advance is stored from the
  line start, and Hancom's tab position beside a marker is unmeasured. Both renderers frame every
  line at that line's own start, so neither a first-line indent nor a marker's advance moves a stop
  relative to the line it sits on: the cached renderer already began there, and a paragraph without
  a line cache now agrees with it. Base placed a cacheless line at the rest line's start instead,
  so a first line carrying a first-line or hanging indent moved off it in this change, for every
  stop kind: a right, centre or decimal stop and the default interval now read that start on a
  measured first line too, where the cached renderer and the synthesized cache already read them,
  and only a left stop keeps the column edge's position, whether or not the tab definition is
  measured. Over the 75 local
  documents, 150 same-format and cross-format conversions, that exclusion and that frame change no
  document's written bytes or rendered line placement (`render --layout-json` on all 75). The
  synthesized cache takes that split from the list it
  fills, not from the paragraph shape: a table cell's list measures and a caption, text box, other
  generic list, note, header or footer does not, so a conversion stores the advance the renderer
  draws instead of one measured from an edge the renderer never uses there.
  Only a synthesized HWP5 tab advance moves, and only in the measured cases, with the preview
  image regenerated from the corrected layout: a retained line cache, an inline tab control and
  HWPX output stay byte-identical, and of the probe's two conversions to `.hwp` the plain one
  changes Section0's five `PARA_TEXT` payloads and its preview image (6510 to 6562 bytes) while
  DocInfo, PrvText and the script streams stay identical, and the save-as changes only PrvImage
  (6497 to 6566 bytes). A tab whose segment width the layout reserves instead of drawing, a
  plain page-number field after a right stop among them, caches its gap from the same origin as
  the drawn line: the pen and the stop position are both measured from the line start, so a
  paragraph with and without a left margin caches one gap. The one path that lays cached cell
  lines out again - a cell paragraph whose stored line overflows and carries an inline equation,
  re-wrapped before it is drawn - frames its first line at the cell content's edge for a measured
  paragraph too, the frame the draw of those lines uses, so the break it picks is the one that
  draw takes. Other fonts and base sizes, and Windows, are
  unmeasured.
- An inline (treat-as-char) table's grid now follows its anchor paragraph's alignment over the
  band the paragraph leaves (#890). Hancom places the grid at the band's start for left, justified
  and distributed anchors, at the centre of what is left over for a centred one, and at its end
  for a right-aligned one, where the band is the container's width less the paragraph's left and
  right margins and the table's own outer margins. Both the body and a table cell follow it - a
  cell wherever its table sits, since the shift is worked out inside the cell's own box and moves
  nothing around it - and so does a table read back from an `.hwp`: HWP5 keeps a paragraph's own
  break in its text, and that one character beside the table is accepted. Measured on Hancom 12.30.0 with probes composed
  by this CLI: an 80 mm grid in the 170 mm body reads 19.9/65.0/110.0 mm without outer margin and
  30.0/65.0/100.0 mm with 10 mm on each side, and a 10 mm paragraph left margin narrows the band
  to 30..190 mm (30.0/70.0/110.0). Shapes no probe reached keep their previous position: a text
  box or any other carrier than the body and a
  cell, a paragraph right margin, a left margin together with outer margins, a negative paragraph
  left margin, which the paragraph's own text geometry clamps to zero, a paragraph left margin in
  a table cell, whose probe carried none, an outer margin on an inline table inside a cell, whose
  probe carried none either (the grid still starts one left outer margin past the cell's content
  edge, as before), a first-line indent,
  a grid as wide as the band, "divide" alignment, floating tables, a paragraph mixing text and
  an inline table, where whitespace on either side of the table counts as text, a paragraph
  carrying a picture, an equation, a drawing or a second table beside
  its table, a table carrying a caption, which is drawn beside the object rectangle rather than
  inside the grid, and a column of a multi-column body, switched or plain, where the band to fill
  would be the column rather than the body.
- `edit --verify` no longer refuses a table-shape edit (`--split-cell`, `--merge-cells`, row and
  column insertion and deletion, and MCP `hwp_edit`) of an `.hwpx` table whose stored height is
  zero (#895). The writer stores such a table at the sum of its row heights, as it already did
  without `--verify`, and the read-back comparison now expects that value instead of the zero. The
  rule lives in one function, `hwpx::write::section::written_table_height`, shared by the writer,
  the comparison and the #877 row projection. When every cell spans every row, no row has a
  measured height, the fallback total is itself zero, and the zero is still written (#904). `.hwp`
  output of such a table still refuses under `--verify`, as before: the `.hwp` writer replaces a
  width/height pair with the grid totals when either is unset, and the comparison refuses the lost
  positive width by design.
- The renderer counts a hard break at a cached cell line boundary once, so the
  next line stays inside its row (#884). In HWPX body paragraphs without a line
  cache, an inline table that grows to fit its cells keeps its line spacing and
  space after the table. This applies to a table alone on its line with no caption,
  zero vertical outer margins and font-based line spacing.
- HTML tables imported from a Markdown source (`new --from`, `paper build`) or straight through the
  HTML fragment importer keep the row or cell written self-closing (`<tr/>`, `<td/>`, `<th/>`),
  which used to disappear silently (#894). `<tr/>` is a row with no cells, exactly like
  `<tr></tr>`, and `<td/>`/`<th/>` an empty cell that keeps its `colspan` and `rowspan`; both
  spellings read their spans and place their cells on one path, so the `.hwpx` and `.hwp` output
  carries the same grid as the open form. A self-closing element the table or the row does not
  accept is now refused with the message its open form gets instead of being passed over.
- `new --from`, `paper build` and `convert` to `.hwpx` no longer write a table with a row in which
  no cell starts (a row covered completely by row-spanning cells, for example an empty `<tr>` under
  `rowspan` cells), which Hancom refuses to open (#877). They bring such a table to the form Hancom
  itself saves, once, before anything is written, reported or verified: the row is dropped, the
  spans that crossed it are shortened and the rows below are renumbered, which `convert` states in
  a warning. When such a table holds a formula field in one of its cells, they refuse before
  writing anything (batch `convert` checks every input first) and name the table, because
  renumbering the rows would point the formula at other cells. Since Hancom cannot open the `.hwpx`
  form, the refusal and `validate` give the route that works: convert to `.hwp` (which keeps the
  row), fix the merge and the formula in Hangul, then convert back; for `new --from` and
  `paper build`, fix the source grid. In such a document `validate` gives that route for every
  covered-row table it would renumber, not only the one with the formula. `ahwp validate` and MCP `hwp_validate` report such a table in an existing `.hwpx` by
  its body paragraph (and the cell or object path for a nested table) and name `ahwp convert` as
  the repair when it applies. `.hwp` output keeps the row, a table in which every row owns a cell
  keeps its row numbering (a covered-row table nested in one of its cells is still renumbered), and every other command writes such a table as before (#904 tracks them). A
  table kept as captured HWPX XML, or one with no cells or a cell starting at or beyond its row
  count, is neither renumbered nor refused; `validate` points it back to its source when a
  declared row has no starting cell.
- `compose` no longer halves a style's `margin_left_mm`, `margin_right_mm`,
  `spacing_before_pt` and `spacing_after_pt` (#909). A paragraph shape stores these four at
  twice the HWPUNIT that the specification states, and the style was written into the shape at
  the stated value, so a 20 mm margin moved the text 10 mm from the page margin and 30 pt of
  space before a paragraph came out as 15 pt. The requested value now reaches the paragraph in
  the section body, a table cell, a `based_on` child and a header and footer of every variant,
  in `.hwp` and `.hwpx` alike. Because every such paragraph now takes the room its style asks
  for, a document composed with these four fields can run onto more pages than the same spec did
  before, and a spec whose values were tuned against the earlier output has to halve them to keep
  the look it had. Page margins, picture and column widths and table margins
  already used the stated unit and do not change.
- `paper build` fits generated tables to the template column (#867). A Markdown or HTML table whose
  own width is wider than the column (made at the 42520 HWPUNIT default body width, or wider when
  its text needs it) is narrowed to exactly the column width in proportion to its columns, so in a
  two-column template its stored width no longer runs over the gutter. Rows add up to the column width, merged
  cells keep the sum of the columns they span, nested tables fit the inside of their cell (less its
  left and right margins) and pictures in cells take the new cell width. Every column keeps a
  positive width. A narrowed table gets an explicit placement: its object width is the column width
  even when every column is merged in some row, its height is positive even when every cell spans
  rows, and it has no left or right outer margin, so its stored width stays inside the column; Hangul can
  still draw very narrow cells wider than the stored grid. With columns of unequal width the
  table is fitted to the narrowest one. In `.hwpx` the
  paragraph holding only a narrowed table drops its left and right margins and indent, which would
  shift the inline table. A nested table that cannot fit inside its cell keeps its width with a
  warning. The column width follows a landscape page, using the page-width rule `insert_blocks`
  uses. A column narrower than one unit per grid column leaves the table at its own width. A
  table whose own width fits the column and the tables nested in it keep their widths in `.hwp`
  and `.hwpx`, and the fitter skips the template's own tables. On landscape pages the corrected column width
  can change picture dimensions even inside a table that already fits.
- When ahwp writes a new line layout to `.hwp`, Hangul now shows first-line
  and hanging indents on the intended lines (#910). The paragraph's left
  margin and line width stay the same.
- HWP files now store tab widths and leaders with the line layout so Hangul
  can display them on first open (#902). Reflow updates the tab with its line.
  In the body, header and footer, a plain automatic page number after an
  aligned tab takes one em in the saved file, even on three-digit pages.
  The preview uses the displayed digits and can place the number differently.
  Tabs before inline tables in the body include both outer margins.
  When a wide equation forces the paragraph to wrap again, each tab
  keeps the gap drawn for it. Hangul can resize equations on open.
  If an inline equation extends past a tab stop, later tabs on the line
  now use the stops reached during layout.
  Wrapped text and mixed fields use the gap drawn on the current line.
  A page number after a decimal value no longer shifts the decimal point.
  HWPX imports retain the saved tab values when the layout is kept.
  If the document's fonts are missing when you create a `.hwp` file, text after
  a tab may appear a few millimetres off the stop until Hangul lays out the
  paragraph again.
- Tab stops keep their positions, alignment and all twelve leader styles when converting
  between HWP and HWPX (#896). HWP previews used to place stops twice as far from the
  margin, and HWPX to HWP conversion dropped custom stops. HWPX `DOT` draws dashes
  and `DASH` draws dots. Merged paragraphs keep their tab definitions, and `paper build`
  writes the right tab for equation numbers in the native HWP position unit.
  `edit --verify` accepts HWPX inputs that omit the tab table when saving as HWP.
- Dashed and dotted table borders now keep their appearance when composing, converting
  or rendering HWPX files (#892). For the four edges of `hh:borderFill`, Hangul draws
  `DOT` as dashes and `DASH` as dots. Earlier versions wrote the two names in reverse.
  Existing files keep their stored names, so previews and conversions now follow what
  Hangul displays. To restore an `.hwpx` that an earlier version converted from an `.hwp`, convert
  the original `.hwp` again.
- The authoring manuals no longer say a generated `.hwp` table repeats its header row: the
  repeat-header attribute is set, but the first row is not marked as a header cell (#868).
- LaTeX `\text{...}` equation runs now encode spaces with Hancom's `~` marker. The equation
  renderer and DOCX reading output decode quoted markers as spaces, while Markdown preserves
  the HWP script markers for `--math hwp` round trips. A literal `~` in `\text{...}` has the same
  script representation as the marker and is read as a space by reading-only consumers.
- `ahwp compose` writes `.hwpx` for a captioned table or image (#836). The HWPX writer stores a
  generated caption width as the object width, and caption paragraphs lose the HWP paragraph-end
  character, so the read-back check refused every captioned spec. The check now uses the
  writer's own width rule and gives caption paragraphs the projection body paragraphs already
  get. A changed explicit caption width is still refused. A table with no placement (or a
  placement width of 0 or less) takes the width the writer stores, its column grid, in that
  comparison too.
- `ahwp compose spec.yaml` run in the spec's folder now resolves relative assets, as
  `ahwp compose ./spec.yaml` does (#837). A bare file name has an empty parent path, which could
  not be resolved, so every relative image was refused as `asset_snapshot_base_unavailable`.
  `template`, `corpus`, certification and the MCP compose and template tools take the same
  folder rule; asset containment is unchanged.
- `ahwp edit --add-table --verify` now accepts its own `.hwp` output from both HWP and HWPX input.
  HWP5 table data and placement are projected only for semantic verification; the written bytes
  and real differences in size, offset, margin, anchor or native table data remain unchanged.
- A table made from Markdown, HTML or `edit` with no explicit placement now continues on the next
  page in `.hwp` output (#868). The HWP 5.0 writer synthesizes a floating placement for such a
  table and now also writes its table attribute as page break CELL with repeat header (`0b110`),
  the combination Hangul saves for floating tables. Tables with native object data or an explicit
  placement, `.hwpx` output and the model attribute are unchanged.
- `paper build` warns for each level 5 or 6 Markdown heading, naming its text and level: it is
  written as body text, and heading levels 1 to 4 are supported (#832). Venue lint on the
  Markdown source prints the same warning. Output for manuscripts using levels 1 to 4 is unchanged.
- The HWPX writer no longer repeats a fresh drawing-object `id` (table, picture, equation,
  shape, chart) across sections (#850). Fresh object ids also avoid the ids of raw-copied
  objects and, when a surgical rewrite writes sections into an existing package, every object id
  of the sections it leaves alone. Field and memo ids still count per section. A single-section
  document is written byte-identically to before. A cross-reference whose target id several
  objects share now warns that the target could not be narrowed to one object, apart from the
  warning for a target no object holds.

- `ahwp convert` to docx, odt, md and html, and `ahwp cat --format markdown`, now write figure,
  table and equation captions instead of dropping them silently (#829). Each caption paragraph
  becomes its own paragraph (an English second line included) on the side the document stores,
  above or below the object, with the caption number as displayed. A table whose cell holds a
  captioned picture or equation exports to Markdown as an HTML table, so the caption stays in
  its cell. Captions inside footnotes and endnotes stay in the note. Captions are written as
  plain text, without their character formatting. An equation caption shows its number (auto
  number kind 5) too; equation captions read from HWP 5.0 and HWPX files appear once in the
  exported document (#831).
- The HWP 5.0 writer preserves nonzero character-shape border-fill references, including id 1.
  An empty reference keeps the existing default id 2 (#846).

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/agent-hwp/actions/runs/50562568300
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [2.7.0]

**Compatibility**

- `ahwp validate` now reports an error for HWP 5.0 files whose captions 2.6.0 or earlier generated,
  because Hancom treats those files as damaged. Build the file again with 2.7.0. Figures and tables
  can also be repaired by converting to `.hwpx` and back to `.hwp`; do not use that route for a
  captioned equation or drawing shape, whose caption is lost or moved to the body
  ([#830](https://github.com/STAIxBWLB/agent-hwp/issues/830),
  [#842](https://github.com/STAIxBWLB/agent-hwp/issues/842)).
- `cat`, preview text and rendering include the stored number of a figure or table caption, so text
  compared with 2.6.0 output differs for captioned documents
  ([#600](https://github.com/STAIxBWLB/agent-hwp/issues/600)).
- `paper build` without `--bib` removes the template's sample reference list when the map locates it
  safely. An unsafe range keeps the list with a warning, and a map without reference roles leaves it
  as before
  ([#826](https://github.com/STAIxBWLB/agent-hwp/issues/826)).
- Venue rule ids contain a slash (`paper/page-limit`). The `lint-report-v1` schema of 2.6.0 rejects
  them, so update a stored copy of the schema before validating `ahwp lint --venue` reports
  ([#604](https://github.com/STAIxBWLB/agent-hwp/issues/604)).

**Added**

- `ahwp lint --venue` reads documents built by `paper build` with `--map <paper-map.json>`, judging
  roles, captions and references the way `paper build` writes them. New rules:
  `paper/page-limit` (layout-pass estimate, warning), `paper/caption-placement` (the side written
  from the map's `caption_placement`) and `paper/reference-format` (DOI, English fields for Korean
  entries, numeric or author-year style when the profile sets one, entry count), which also runs
  on Markdown through the same imported-document paragraph walk used for built files. Nested list
  paragraphs and fenced code blocks count as emitted entries; soft and hard breaks within a paragraph
  join as whitespace. Both paths apply the same keyword split and require a non-empty parsed list;
  delimiter-only values are missing. Any paragraph without the Reference style, including a blank,
  closes the mapped Reference-role range; a blank Reference-style paragraph remains in the range
  but is not an entry. H5/H6 headings under References are emitted as body text by `paper build` and
  count as entries. Korean English-field checks accept initials beside longer Latin words, but
  single-letter-only text is not enough. Abstract character limits trim leading and trailing
  whitespace in both Markdown and built documents; inner whitespace still counts.
  Built lint checks authored reference paragraphs and the mapped Reference-role range, so generated
  bibliography entries are not hidden by an authored References section. Builds without
  `--bib` remove a safely mapped template sample list and warn when the range is unsafe;
  older files may still contain sample entries ([#826](https://github.com/STAIxBWLB/agent-hwp/issues/826)).
  Built lint rejects a map/document mismatch when a role's style id or name is absent from the
  document, naming the roles and recovery step separately from blind-review findings.
  Built-document blind review uses the `paper anonymize` scan without the preview image, so
  `paper anonymize -o` output passes; a review build still fails on summary fields inherited from
  the template. A built document has no author-name list, so the warning
  `paper/blind-review-names-unchecked` points to `paper anonymize --from` for names in the body. The academic-papers guide and skill describe the built-document lint ([#819](https://github.com/STAIxBWLB/agent-hwp/issues/819)).
- Adds a bilingual academic-papers skill sub-guide and manual for the shipped template-based
  workflow, including Markdown conventions and review checks ([#605](https://github.com/STAIxBWLB/agent-hwp/issues/605)).
- Markdown import can opt into native equation controls for `$...$` and `$$...$$`. `new --from`
  keeps dollar-delimited text literal without `--math`; `--math hwp` enables Hancom equation script
  input, while `--math latex` converts the supported LaTeX subset. Paper build also keeps math
  literal without `--math` and records LaTeX conversions only when `--math latex` is selected. The
  public paper block-report API also keeps math disabled by default. Display equations stay anchored
  in paragraph flow and do not split headings or list items. Direct
  Markdown export from the in-memory import result retains `$$...$$`; after HWP/HWPX write/read,
  the inline/block distinction is lost and export uses `$...$`
  ([#601](https://github.com/STAIxBWLB/agent-hwp/issues/601)).
- `hwp-convert` exposes BibTeX and CSL-JSON parsing, Pandoc citation resolution, and numeric or
  author-year reference formatting, including Korean bilingual rules. Each manuscript's citations
  and references are rendered by one Hayagriva driver, so CSL year-suffix disambiguation stays
  consistent between citations and the reference list
  ([#602](https://github.com/STAIxBWLB/agent-hwp/issues/602)).
- `ahwp paper build --bib <file>` resolves Pandoc citations and replaces the mapped reference
  exemplars in the journal template with the generated reference list. Undefined keys report their
  source line, uncited entries are omitted with a warning, and same-style paragraphs outside the
  mapped reference range are preserved ([#602](https://github.com/STAIxBWLB/agent-hwp/issues/602)).
- v2.7.0 adds repeatable `ahwp paper build --root <dir>` to bind manuscript image references to
  canonical directories. Outside-root references, including symlink escapes, fail before output
  is written. Reports expose supplied roots through the optional `image_roots` field. Footnote
  images inherit the manuscript directory and image roots and are retained as uniquely named
  streams, closing the existing footnote-image containment bypass for MCP imports using `--root`
  ([#816](https://github.com/STAIxBWLB/agent-hwp/issues/816)).
- `ahwp lint --venue` applies six venue rules to Markdown manuscripts: abstract length, English
  abstract word count, required-language keyword count, required blocks, caption language and blind
  review. Profile data retains deferred rule fields; the command does not report them. English
  diagnostics include the required block, configured count range and measured value. Identity blocks
  may be required only for final output, and blind review runs only on the review variant.
  Required-reference detection follows emitted Markdown paragraph and list text under labeled
  headings, excluding native table caption directives; caption checks reject empty captions and skip
  footnote images and tables while retaining labeled images with empty alt text. Blind-review checks
  scan text emitted from Markdown, including identities split by inline formatting or soft and hard
  breaks. Adds the venue-profile-v1 schema
  and three source-dated examples ([#604](https://github.com/STAIxBWLB/agent-hwp/issues/604)).

**Fixed**

- Synthesized HWP5 captioned objects set common-attribute bit 29 and mark only the final caption
  paragraph with bit 31. `ahwp validate` reports captioned objects missing either required flag
  ([#830](https://github.com/STAIxBWLB/agent-hwp/issues/830)).
- Rendering and text output (`cat`, preview text) show the stored number of a figure or table
  caption, which was left out before. The number is printed as stored, not renumbered (part of
  [#600](https://github.com/STAIxBWLB/agent-hwp/issues/600)).
- HWPX keeps figure and table caption numbers: `hp:autoNum` with `numType="PICTURE"` or
  `"TABLE"` now reads to the atno kind 3 or 4 with its number and format, and the writer emits
  them back instead of a page number, so they survive HWPX -> HWPX, HWPX -> HWP and HWP -> HWPX.
  Equation and other numbers still use the page-number payload (part of
  [#600](https://github.com/STAIxBWLB/agent-hwp/issues/600)).
- `paper build` without `--bib` removes the template's sample reference list (the mapped reference
  heading and entries) instead of shipping it with the manuscript. An unsafe mapped range (one
  reference role only, no entry after the heading, a reference-style paragraph outside the range, a
  section left empty, among others) is kept whole with a warning, a map without reference roles
  changes nothing, and `--bib` output is unchanged
  ([#826](https://github.com/STAIxBWLB/agent-hwp/issues/826)).
- Built-document venue lint expands `{section}` and `{n}` caption labels, keeps tabs as whitespace
  when checking abstract word counts and numeric reference labels, and matches same-line captions
  using the final balanced bracket group, including nested brackets. Unbalanced captions remain
  whole ([#819](https://github.com/STAIxBWLB/agent-hwp/issues/819)).
- Undefined-key source lines count standalone CR as a line break without counting CRLF twice.
  CSL-JSON publisher numbers are kept as text, while publisher values without a string representation
  and invalid URLs return entry-specific errors ([#820](https://github.com/STAIxBWLB/agent-hwp/issues/820)).
- HWP5 picture synthesis skips `BINxxxx.ext` names held by another BinData stream. When a later
  unreferenced stream repeats a `/BinData/` output name, it is left out and reported by the existing
  not-carried warning ([#835](https://github.com/STAIxBWLB/agent-hwp/issues/835)).
- Bibliography rendering now rejects used keys missing from parsed entries. Citation scanning
  follows Pandoc escapes: `\@key` stays literal, while `\[@key]` and `\[literal @key]` resolve as
  narrative citations. Numeric narrative markers escape their brackets so link-reference
  definitions cannot turn them into links. Duplicate used keys are deduplicated before numbering,
  preserving first-citation order. CSL-JSON raw dates, including both endpoints of a range, reject
  zero or out-of-range month and day values before citationberg parsing, preventing panics
  ([#602](https://github.com/STAIxBWLB/agent-hwp/issues/602)).
- Paper equation labels now attach to their own display blocks, non-math Markdown imports preserve
  dollar-delimited text, paper pre-passes follow the selected math mode, and figure captions retain
  math source from image alt text with or without `--math`. References inside dollar-delimited text
  resolve when math is disabled. Image-alt math remains caption text instead of becoming a native
  equation. Recognized Hancom equation words stay literal in LaTeX expressions even next to
  punctuation or digits. Composite scripted expressions also keep their intended base
  ([#601](https://github.com/STAIxBWLB/agent-hwp/issues/601)).
- Bibliography parsing accepts Unicode, slash-containing, and tilde-containing keys; it gives a
  key-specific rename error for `$`, `<`, and `>` because Markdown reads them as math or inline
  HTML. Citation parsing follows the importer's Markdown extensions while preserving tilde keys,
  joins soft and hard paragraph breaks and blockquote prefixes when scanning grouped citations, and
  leaves explicit link and image labels unchanged. Author-year reference ties preserve first-citation
  order to match CSL year-suffix assignment. CSL-JSON dates retain their parsed month and day.
  English-only rendering preserves parsed `author_en` name records, including sidecar-only authors
  and literal organization names. All generated citation and reference Markdown escapes ASCII
  punctuation before import. The romanized-author rule requires one `author_roman` name per Korean
  author. Undefined keys in multi-line citation groups report each key's source line, and
  translated-at-end numeric narrative citations use English sidecar authors, including entries
  without a Korean author list. Editor-only numeric citations use editor names, unbraced narrative
  citations leave trailing punctuation in the text, and references retain publisher, edition and
  URL metadata for books, reports, theses and webpages. Citation groups accept backslash hard
  breaks, and malformed raw dates are validated in every CSL-JSON field. Translated editor-only
  entries require and use `author_en`, and citation keys cannot end with ASCII punctuation. Missing
  required English fields report the source line of their first citation. Malformed BibTeX date
  components are rejected before conversion; author-year suffixes disambiguate across narrative
  and bracketed citations, and editor-only references sort by their editors. Unsupported bracketed
  forms with prefixes, suffixes, locators, or suppressed authors fail with a key-and-line error
  instead of being partly rewritten. Nested or markup-split bracket spans containing citation keys
  are rejected instead of allowing a narrative rewrite. Numeric narrative citations use the same
  short author names as author-year citations, list all names through et_al_after, and add et al.
  only past the cutoff. CSL non-dropping particles remain part of short citation names, while
  dropping particles remain in their separate prefix. Narrative citations inside paired underscore
  and strikethrough delimiters resolve even when prose follows the cited key; unsupported
  bracketed forms containing citations, including triple-underscore emphasis, still report the key
  and line.
  BibTeX year, month, day, and date text is validated against the parser's
  component slices before conversion, rejecting malformed values with the entry and field in the
  error. Numeric narrative citations apply the RomanizedAuthor adaptation; CSL-JSON checks decoded
  values for reserved title-layout markers. Ordinary bracket text before a supported citation
  group no longer triggers an unsupported-form error, and an escaped opening bracket after ordinary
  bracket text keeps its narrative citation. BibTeX date signs must directly precede year
  digits, decoded BibTeX field values are checked for the reserved title-layout marker, and English
  container sidecars are retained even when the source has no container title
  ([#602](https://github.com/STAIxBWLB/agent-hwp/issues/602)).

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/agent-hwp/actions/runs/49044540215
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [2.6.0]

**Compatibility**

- ahwp 2.5.0 refuses every paper map that 2.6.0 `paper inspect` writes, because it rejects
  unknown paper-map fields and values: the map always carries `caption_en_layout` and
  `number_by_section`. A map a person edits may also add `caption_label`, `caption_placement`
  or `evidence: reviewed`, which 2.5.0 refuses as well. Run the inspect, build and anonymize steps of one manuscript on the
  same version. Maps written by 2.5.0 load unchanged in 2.6.0
  ([#600](https://github.com/STAIxBWLB/agent-hwp/issues/600),
  [#801](https://github.com/STAIxBWLB/agent-hwp/issues/801)).
- Documents with a mid-page one-to-two column switch whose switched body holds tables, equations,
  pictures, floating objects or footnotes can render with different object positions and page
  counts than in 2.5.0 ([#789](https://github.com/STAIxBWLB/agent-hwp/issues/789)).

**Added**

- paper-map-v1 role evidence accepts `reviewed` for person-set or confirmed roles. Inspect does not
  emit it, and the map stores no reviewer identity or date
  ([#801](https://github.com/STAIxBWLB/agent-hwp/issues/801)).
- Paper builds write native figure and table captions, resolve `@fig:`, `@tbl:`, `@eq:` and `@sec:`
  references with actionable source-line errors for unknown and duplicate labels, and put
  right-aligned equation numbers in equation paragraphs. document-spec-v1 adds optional `caption`,
  `caption.caption_en`, and `id` properties to table and image blocks; paper-map-v1 adds
  `caption_label`, `caption_placement`, `caption_en_layout`, and `number_by_section`. These changes
  are additive so older v1 specs still
  validate and build. Both schema hash checks moved because they detect schema edits, not freeze
  the v1 contract ([#600](https://github.com/STAIxBWLB/agent-hwp/issues/600)).

**Fixed**

- Rendering lays out a mid-page one-to-two column switch whose switched body holds
  treat-as-char tables, equations and pictures, in-front or behind floating objects, and
  footnotes anchored in a left column, as measured in Hancom. Footnotes and floating objects
  are taken only in paragraphs with saved lines that cross no page or column boundary.
  `fixtures/samples/journal-template.hwp` now renders on 2 pages like Hancom, with its divider
  drawn to the body bottom on the page that holds the footnote. Top-and-bottom floats,
  right-column footnotes, the remaining footnote and floating-object cases, and page-break
  switches with these objects keep the previous layout
  ([#789](https://github.com/STAIxBWLB/agent-hwp/issues/789)).

**Security**

- serde_json moves to 1.0.157 for RUSTSEC-2026-0649 (deserializing `RawValue` from a map skips
  JSON validation), RUSTSEC-2026-0650 (parsing a `Value` from untrusted input can overflow the
  stack) and RUSTSEC-2026-0659 (a `bool` map key can produce a non-UTF-8 error message). ahwp
  parses JSON it does not author: `--ops` batches, specs, paper maps and MCP requests. serde,
  serde_core and serde_derive move from the yanked 1.0.229 to 1.0.230.

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/agent-hwp/actions/runs/48443240482
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [2.5.0]

**Compatibility**

- Human failure diagnostics on stderr read `ahwp: <what>: <why>` instead of `Error: ...`. On a
  terminal a failure marker precedes the prefix. Exit code meanings do not change: general
  failures exit 1, usage errors exit 2, and `compare` keeps its diff(1) codes
  ([#567](https://github.com/STAIxBWLB/agent-hwp/issues/567)).
- Human file confirmations move from stderr to stdout: `new`, `compose`, `template`, `fill`,
  `merge`, `split`, `redact`, `render`, file-output `convert` and `edit`. A command that confirms
  a published file on stdout exits 1 when stdout is closed, after the file is published. An empty
  `slots` result also moves to stdout, and the Amazon Quick capability note from `skill export`
  moves to stderr. Human `diff` prints its image confirmation on stdout; with `--json` it stays
  on stderr. Scripts that parse human `cat`, `compare`, `diff` or `styles` output should use
  `--json`; `diff --json` writes the difference image only when `-o` names it
  ([#626](https://github.com/STAIxBWLB/agent-hwp/issues/626)).

**Added**

- `ahwp paper build` fills a journal template from a Markdown manuscript and a reviewed
  paper map. It publishes a final HWP or a review copy that omits identifying front matter.
  `--report` lists mapped roles, variant omissions, and the layout page count.
  The build rejects shared styles that make template role matching ambiguous, retains inline
  underlining and script attributes, and omits an empty biography section.
  Markdown hyperlinks retain their text color alongside the mapped font and size
  ([#599](https://github.com/STAIxBWLB/agent-hwp/issues/599), [#791](https://github.com/STAIxBWLB/agent-hwp/issues/791)).
- `ahwp paper anonymize` checks a manuscript for blind review: document summary, document
  history, author/affiliation/acknowledgement/bio paragraphs from a paper map, supplied names,
  emails and ORCIDs (`--names`, or `--from` front matter) with paragraph addresses, captions and
  raw-backed lists it cannot edit, the preview text and an unverifiable stored preview image,
  any other stored bytes, and the file name.
  `-o` stages in the shared owner-only output workspace, scrubs through the document model (HWPX text only, never raw XML), regenerates the
  preview, always clears the description, then validates and rescans the staged copy, publishing
  it only when nothing remains, never touching the input or a good destination. It exits 1 while
  findings or unresolved map roles remain, and names identifiers by index; the JSON is
  `anonymize-report-v1`
  ([#603](https://github.com/STAIxBWLB/agent-hwp/issues/603)).
- `ahwp paper inspect` proposes a reviewable role-to-style map for a journal template and
  records its page setup, sample body range, header/footer slots and summary fields.
  The `paper-map-v1` JSON binds the proposal to the exact template bytes
  ([#598](https://github.com/STAIxBWLB/agent-hwp/issues/598)).

**Changed**

- `info` aligns its keys and uses English or Korean report labels. `fields`, `bookmarks`, `styles`,
  and `slots` use localized tables.
  `compare` adds aligned structure facts and ends its human report with a localized summary.
  Human `diff` prints aligned metrics, with the image confirmation on stdout.
  Failed `certify` and `corpus` runs identify the published report directory.
  File confirmations for `new`, `compose`, `template`, `fill`, `merge`, `split`,
  `redact`, `render`, and file-output `convert` use localized stdout lines. The Amazon Quick
  capability note from `skill export` goes to stderr. `paper inspect` shows localized proposal
  rows and confirms a saved map on stdout. `edit` reports operation progress on stderr and a
  published file confirmation on stdout.
  `lint` and `validate` mark findings by severity, confirm clean inputs, and print localized summaries.
  Empty `slots` results now appear on stdout, with the same empty-result label as other listings
  ([#626](https://github.com/STAIxBWLB/agent-hwp/issues/626)).

- ahwp help uses shorter command summaries and includes runnable examples. Korean help translates
  the section headings and built-in labels. Usage errors point to the selected command's help, and
  diagnostic continuation lines remain readable on stderr
  ([#626](https://github.com/STAIxBWLB/agent-hwp/issues/626)).

- ahwp supports `--color` and `--ascii` for terminal output, and `--json` selects the existing JSON
  format for `cat`, `compare`, `diff`, and `styles`. Human `info` reports cap long rows when a
  display width is known. JSON retains full data.
- ahwp writes human failure diagnostics with an `ahwp:` prefix on stderr. `compare` follows
  diff(1) by design: 0 for identical inputs, 1 for differences, and 2 for a failed comparison.
  General failures exit 1 and usage errors exit 2 ([#567](https://github.com/STAIxBWLB/agent-hwp/issues/567)).

**Fixed**

- `ahwp paper inspect` refuses an HWPML (`.hml`) or HWP 3.x template before building a map,
  naming the supported HWP 5.0 / HWPX formats and the `ahwp convert` step, so no map is bound
  to an input `paper build` cannot fill ([#768](https://github.com/STAIxBWLB/agent-hwp/issues/768)).
- The HWP 5.0 reader reads the column divider of an equal-width column definition, so
  `paper inspect`, rendering and `.hwp` to `.hwpx` conversion keep it. A page-start one-to-two
  column switch with a divider keeps its measured layout (#780 draws the divider there).
  A divider width index outside the 16-step table (0-15) leaves it unset
  ([#777](https://github.com/STAIxBWLB/agent-hwp/issues/777)).
- Floating native HWPX charts anchored in the top-level body now use their PAGE or PARA origin
  for the Hancom-measured non-flowing, in-front, top-left placement
  ([#633](https://github.com/STAIxBWLB/agent-hwp/issues/633)).
- A floating table anchored in the left column after a one-to-two column switch that crosses the
  body bottom now continues the way Hancom lays it out: it splits at the body bottom, or moves whole
  when only a few points remain, and the rest goes to the next page's right column at the body
  top. Hancom adds a page holding only that piece when no text reaches it. Other crossing cases
  keep the previous single-column fallback
  ([#738](https://github.com/STAIxBWLB/agent-hwp/issues/738)).
- `ahwp paper inspect` on a password-protected template now says the template is protected and
  asks you to save it without a password in Hangul, instead of asking for an HWP or HWPX file and
  pointing to a `--password-stdin` flag the command does not have
  ([#598](https://github.com/STAIxBWLB/agent-hwp/issues/598)).
- Converting HWPX to HWP keeps the section's footnote and endnote number format (number shape,
  prefix, suffix and superscript), so Hancom draws `(i)`, `(ii)` instead of `1)`, `2)`. Settings
  without Hancom-measured bytes keep the default and are reported
  ([#690](https://github.com/STAIxBWLB/agent-hwp/issues/690)).
- A floating picture that ahwp writes to `.hwp` without a placement (an `edit --seal` stamp, for
  example) now uses wrap code 3, Hancom's IN_FRONT_OF_TEXT (0x046a4310), instead of code 5, so a
  Hancom save to `.hwpx` keeps the stamp in front of the text instead of pushing the text down.
  Files written with the old 0x04aa4310 still convert without a loss and stay byte-identical
  ([#696](https://github.com/STAIxBWLB/agent-hwp/issues/696)).
- Place floating objects anchored in the left column after a measured one-to-two column switch
  by their COLUMN or PARA relation, and place floating tables after the switch in either column:
  Hancom showed they take no room in the two-column flow and resolve against their own column.
  In that switched body an IN_FRONT/BEHIND table in the B14/B16 configuration is placed like
  the other floating objects. A PAPER- or PAGE-relative object in a left-column paragraph keeps
  its previous placement. A section with a switched-body table crossing the body bottom outside
  the measured #738 cases keeps the previous layout. The fallback also applies when a switched-body
  table would lose its placement at a page or column boundary or next to an unmeasured object. The extra layout pass this check
  needs stays within the caller's page and display-item budget
  ([#730](https://github.com/STAIxBWLB/agent-hwp/issues/730); crossing tables:
  [#738](https://github.com/STAIxBWLB/agent-hwp/issues/738)).
- Honor a paragraph's explicit page break when the preceding paragraph opened the current page
  through its saved line cache ([#698](https://github.com/STAIxBWLB/agent-hwp/issues/698)).
- Merging `.hwp` inputs that each hold a picture to `.hwp` keeps every picture on its own image:
  the saved picture record now names the shifted BinData item instead of the first input's,
  including every picture of a grouped shape and pictures inside table cells, table captions and
  raw-kept text boxes and shape captions. A picture record too short to retarget refuses the merge
  ([#701](https://github.com/STAIxBWLB/agent-hwp/issues/701)).

- Split an over-height floating CELL table with one cacheless, top-aligned cell of single-line
  paragraphs without list markers across pages, retaining its note anchors
  ([#689](https://github.com/STAIxBWLB/agent-hwp/issues/689)).
- The renderer paints the column divider of a one-to-two column switch at an explicit page
  break: on every switched page, at the gap midpoint, from the body top to the lowest line in
  either column, as Hancom draws it. A switched body holding objects stays
  unpainted ([#780](https://github.com/STAIxBWLB/agent-hwp/issues/780)).
- The renderer lays out a text-only one-to-two column switch in mid-page, as Hancom does: the
  two columns open below the one-column text on the same page and fill in order before the next
  page, with the divider from the switch point. Previously the body fell back to one column and
  opened a page at every column top. A mid-page switch with objects in either part, or right
  after a paragraph without saved lines, keeps the prior layout, so a `paper build` preview whose
  paragraph before the switch has no saved lines stays one column for now
  ([#787](https://github.com/STAIxBWLB/agent-hwp/issues/787)).

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/agent-hwp/actions/runs/47642400454
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [2.4.0]

**Compatibility**

- MCP document reads (`ahwp serve` and the stdio MCP server) refuse an HWP5 document that expands
  past 64 MiB in one stream or 128 MiB in total, or holds more than 200,000 records or records
  nested deeper than 128 levels. The refusal names the MCP read limit and points to the local
  `ahwp` CLI, whose reads stay unbounded
  ([#682](https://github.com/STAIxBWLB/agent-hwp/issues/682)).
- CLI `edit` and MCP `hwp_edit` refuse a protected in-place rewrite with the
  `HWP_DOCUMENT_NOT_WRITABLE` code and the protection verdict, and `edit-report-v1` moves to 1.6
  ([#737](https://github.com/STAIxBWLB/agent-hwp/issues/737)).

**Fixed**

- WMF decoding validates polygon and point record lengths before allocating their arrays
  ([#682](https://github.com/STAIxBWLB/agent-hwp/issues/682)).
- When `new --from` JSON or MCP `hwp_new` adds an HWP5 picture that shares an image with a native
  picture, both pictures keep the image ([#702](https://github.com/STAIxBWLB/agent-hwp/issues/702)).
- HWP5 output keeps an existing native picture's image when a newly synthesized picture shares
  it in a mixed-source document ([#749](https://github.com/STAIxBWLB/agent-hwp/issues/749)).
- CLI `edit` and MCP `hwp_edit` now report `HWP_DOCUMENT_NOT_WRITABLE` with the protection verdict
  when a protected input would be overwritten. The `edit-report-v1` schema moves to 1.6
  ([#737](https://github.com/STAIxBWLB/agent-hwp/issues/737)).
- `redact` and MCP `hwp_redact` keep document-controlled part and stream names out of failures while
  giving a recovery step ([#700](https://github.com/STAIxBWLB/agent-hwp/issues/700)).
- `new --from` JSON and MCP `hwp_new` refuse HWP5 output when an edited native picture has
  incomplete records and tell the caller to restore its original `extras`
  ([#703](https://github.com/STAIxBWLB/agent-hwp/issues/703)).
- An incomplete native HWP5 picture header now gives repair guidance for `common_data`
  ([#749](https://github.com/STAIxBWLB/agent-hwp/issues/749)).
- MCP document reads now limit HWP5 decompression and record streams to 64 MiB per stream and
  128 MiB per document, and cap record count and nesting for standard and distribution files.
  Limit refusals identify the MCP budget and suggest the local CLI
  ([#682](https://github.com/STAIxBWLB/agent-hwp/issues/682)).
- `redact` reports reader warning counts, verification results, and filesystem recovery advice
  without exposing document-controlled diagnostics. It identifies output that was published before
  a report write failed ([#749](https://github.com/STAIxBWLB/agent-hwp/issues/749)).

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/agent-hwp/actions/runs/47304367423
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [2.3.0]

**Compatibility**

- `redact` refuses a protected document in every mode, `--dry-run` and `--metadata-only`
  included, with `HWP_DOCUMENT_NOT_WRITABLE`. A command that rewrites its input in place (output
  path = input path) refuses one too; its report does not yet carry that code
  ([#737](https://github.com/STAIxBWLB/agent-hwp/issues/737)). Protected means an HWP5 file that is
  encrypted, certificate-encrypted, certificate-DRM, DRM, signed or a distribution document, or
  has the signature spare bit set, and an HWPX package with a signature-like `META-INF` entry, a
  manifest encryption or signature signal, or a manifest that cannot be read or parsed. A file 2.2.0
  redacted or rewrote in place can now be refused; keep the original and get an unprotected copy.
  Writing a protected input to a different path is unchanged outside `redact`
  ([#732](https://github.com/STAIxBWLB/agent-hwp/issues/732)).
- `info --json`, the MCP `hwp_info` and `hwp_redact` results and the `hwp-redact-report-v1`
  report gain a `protection` object (`writable`, `reasons`, `unclassified`). The report contract
  name is unchanged; a consumer that rejects unknown fields must accept it
  ([#732](https://github.com/STAIxBWLB/agent-hwp/issues/732)).
- Rendered output and layout and segment artifacts change for the same input where rule B23 now
  places floating text boxes, shapes, equations and HWP5 floating tables in the body, and
  floating pictures, text boxes, shapes and tables inside a body table cell or a text box. Such a
  table no longer pushes the text after it. After a measured one-to-two column switch, pictures,
  text boxes, shapes and equations anchored in the right column take the same placement, while a
  section with a floating table anywhere after the switch keeps the previous layout. Positions
  and page breaks can differ from 2.2.0; rule B23 in `docs/design/07-hangul-compat-rules.md`
  lists its fallbacks
  ([#633](https://github.com/STAIxBWLB/agent-hwp/issues/633),
  [#726](https://github.com/STAIxBWLB/agent-hwp/issues/726)).
- JSON IR gains an optional `placement` field on HWPX shapes read with a position. It is omitted
  when absent, and no writer reads it yet. An HWPX form-binding plan discovered before this
  release fails to apply to such a document until discovery is run again (the structural
  fingerprint covers the IR)
  ([#633](https://github.com/STAIxBWLB/agent-hwp/issues/633)).

**Fixed**

- Refuse redaction and in-place rewriting of protected HWP and HWPX documents. The CLI and MCP
  info and redact results expose a stable `protection` verdict, including unclassified signature
  signals and HWP5 distribution restrictions ([#732](https://github.com/STAIxBWLB/agent-hwp/issues/732)).
- Place floating text boxes, shapes and equations after a measured one-to-two column switch by
  their position relation, as pictures already are: in the right column, COLUMN is that column.
  Hancom showed they take no room in the two-column flow. A section with a floating table after
  the switch, or a text box or shape whose text holds an unsized inline equation, keeps the
  previous layout
  ([#726](https://github.com/STAIxBWLB/agent-hwp/issues/726); tables:
  [#730](https://github.com/STAIxBWLB/agent-hwp/issues/730)).
- Keep paragraph background fills out of the table's segment bounds on the final page of a
  split attached table ([#729](https://github.com/STAIxBWLB/agent-hwp/issues/729)).
- Draw a cacheless paragraph's background on the page its text ends on when its attached table
  then splits onto the next page. That page used to show no background, and only the table's
  final page had one. The slice reaches down to the table rows drawn on that page, following
  the extent rule of the paragraph's single-page and final-page slices; no Hancom measurement
  of a mid-split page exists ([#723](https://github.com/STAIxBWLB/agent-hwp/issues/723)).
- Keep segment recording linear in the section length when many pages carry a behind-text
  object: each page flush now updates only the segment spans that reach that page, instead of
  every span of the section ([#716](https://github.com/STAIxBWLB/agent-hwp/issues/716)).
- Place floating pictures, text boxes, shapes and floating tables inside a body table cell or a
  text box by the outer body paragraph's anchor, and place floating pictures in the right column
  after a measured one-to-two column switch by that column. A floating table is now placed only
  when its measured grid, not its stored one, ends inside the body, and an HWPX equation reads
  its position in any XML attribute form
  ([#633](https://github.com/STAIxBWLB/agent-hwp/issues/633)).
- Draw paragraph backgrounds and borders on each cacheless page or column fragment. The first
  fragment keeps its top border and the last keeps its bottom border
  ([#714](https://github.com/STAIxBWLB/agent-hwp/issues/714)).
- Place floating text boxes, shapes, equations and HWP5 floating tables by their position
  relation and alignment, as floating pictures already are (rule B23). Such a table no longer
  pushes the text after it. Linked text boxes, nested equations, multi-column sections and HWPX
  floating tables keep the previous placement
  ([#633](https://github.com/STAIxBWLB/agent-hwp/issues/633)).

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/agent-hwp/actions/runs/47001851819
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [2.2.0]

**Compatibility**

- Source builds need Rust 1.100 or newer (`rust-version` 1.100, toolchain 1.100.1)
  ([#686](https://github.com/STAIxBWLB/agent-hwp/issues/686)).
- Preservation, edit and certification reports can carry eleven new loss codes:
  `chart_control_unrepresentable`, `legacy_content_omitted`, `text_wrap_unrepresentable` and
  the eight `picture_*_unrepresentable` codes for a floating picture's flags and outer margins.
  `schema_version` is unchanged. A consumer that accepts only the 2.1.1 code list must accept
  them ([#618](https://github.com/STAIxBWLB/agent-hwp/issues/618),
  [#622](https://github.com/STAIxBWLB/agent-hwp/issues/622),
  [#633](https://github.com/STAIxBWLB/agent-hwp/issues/633),
  [#705](https://github.com/STAIxBWLB/agent-hwp/issues/705)).
- Floating pictures keep their named position relations, alignment and wrap across HWP and
  HWPX, and paragraph-relative SQUARE pictures also keep their position flags and outer margins.
  An HWP relation or alignment code with no HWPX name keeps the previous output, and that
  fallback itself emits no loss code; an unsupported wrap (even on such a picture) and flag or
  margin differences are reported with the new loss codes (see the #633 and #705 entries below).
  A `--strict` `convert` or `edit` to `.hwpx` can now refuse a picture 2.1.1 accepted without a
  report, and `new --from` refuses JSON IR with a relation or alignment outside the named values.
  A saved form-binding plan for any document with a floating picture whose placement or settings
  are now read needs fresh discovery, even when the file is unchanged ([#633](https://github.com/STAIxBWLB/agent-hwp/issues/633),
  [#705](https://github.com/STAIxBWLB/agent-hwp/issues/705)).
- `validate` fails an `.hwp` paragraph that has text but no paragraph-end character, and the HWP
  writer appends the missing character, so such input is written with different bytes. Hancom
  rejects these files as damaged ([#660](https://github.com/STAIxBWLB/agent-hwp/issues/660)).
- Extracted text (`cat` and the other text outputs) no longer includes memo bodies; use
  `cat --with-memos` to get them ([#110](https://github.com/STAIxBWLB/agent-hwp/issues/110)).
- HWPML (`.hml`) and HWP 3.00 inputs that 2.1.1 refused are now read (read-only); `edit` refuses
  them and points at `convert` ([#622](https://github.com/STAIxBWLB/agent-hwp/issues/622)).
- Rendered output and synthesized `.hwp` line caches change for the same input in the cases
  rules B11 to B22 cover (line filling, alignment, inline and floating tables, floating pictures
  in front of or behind text, notes, text boxes, equations, and the one-to-two-column switch at
  a page break), so positions, page breaks and line-cache bytes can differ from 2.1.1. Each entry
  below names its measured scope and its fallbacks; some fallbacks change output too, for example
  table footnotes outside the measured CELL case now reserve note space on the first fragment
  (rule B21), which can move or re-split a table. Notes now show their own number in their own
  shape.

**Added**

- Convert text-body memos between HWP5 and HWPX while preserving the anchor span, author,
  UTC creation time and body paragraphs ([#619](https://github.com/STAIxBWLB/agent-hwp/issues/619)).

- Opt-in report blocks: `new --toc` (and DocumentSpec v2 `report_blocks.toc`) inserts a front
  table of contents over the `##`/`###` (개요 2/개요 3) headings of the first section, whose page
  numbers are backfilled from a layout pass of the file as its own writer publishes it, with
  body pages restarting at 1. `new --section-strips` (`report_blocks.section_strips`) renders
  numbered level-3 headings as 1x3 strip tables that read back as the same heading. Output without
  them is unchanged ([#620](https://github.com/STAIxBWLB/agent-hwp/issues/620)). The TOC page
  numbers follow ahwp's own layout. In the current T4 Hancom comparison, both HWP
  and HWPX match all 16 entries across 20 pages. Check the TOC in Hancom before distributing
  other documents ([#643](https://github.com/STAIxBWLB/agent-hwp/issues/643)).

- Memo edit ops for same-format HWP5 and HWPX documents: `memo_add`, `memo_set_text` and
  `memo_remove` in `ahwp edit --ops` and `schemas/edit-ops-v1.schema.json`. An added memo is
  written as the measured `MEMO_LIST` body on the section's last paragraph in HWP5, or a
  `fieldBegin type="MEMO"` with its inline `subList` in HWPX, while an existing memo keeps its
  anchor, author and creation time
  ([#619](https://github.com/STAIxBWLB/agent-hwp/issues/619)).

- Compose seven native HWPX DrawingML chart kinds using a DocumentSpec `chart` block. Read and
  render those charts, including Hancom switch-wrapped charts, and preserve the source wrappers
  and fallback parts during HWPX edits. Emit package-path references for Hancom. Give line and
  scatter series their stroke and point colors through their own DrawingML shape properties
  instead of the series fill. Report
  `chart_control_unrepresentable` on HWP5 conversion
  ([#618](https://github.com/STAIxBWLB/agent-hwp/issues/618)).

- Native HWP5 edits can update saved text boxes, headers, footers, footnotes and endnotes,
  including their table cells. The writer preserves enclosing records and refuses unsupported
  nested controls before publishing
  ([#624](https://github.com/STAIxBWLB/agent-hwp/issues/624)).

- `fill` writes table cells in supported saved HWP5 lists and reports `raw_backed_edit`
  with recovery steps when a changed list cannot be written.

- `ahwp redact` and the MCP tool `hwp_redact` (#617, GM-10): format-preserving masking of seven
  PII categories (`rrn`, `phone`, `email`, `card`, `account`, `passport`, `driver`, selectable with
  `--only`/`--exclude`) in `.hwp` and `.hwpx`. Character counts, separators, character-shape runs
  and control anchors stay in place. HWP5 raw-backed headers, footers, notes and text boxes are
  masked in their source records too (a table inside one uses the same header context as the
  model), field commands such as a hyperlink's `mailto:` URL and object descriptions are masked,
  and both preview streams are regenerated. Phone numbers with a parenthesized area code
  (`(02)2100-1234`) are detected. The staged output is re-read and rescanned, and a final sweep
  searches the whole file, every HWP5 stream (stored and inflated) and every HWPX entry for every
  masked value in UTF-8 and UTF-16LE before publication. HWP5 output is a compacted container,
  so no freed sector keeps an old section or preview. A run that finds nothing still publishes a
  verified copy to `-o`. A refused run names `--report`, `--exclude` and `--strict-accounts` as
  next steps. The `hwp-redact-report-v1` report (`schemas/redact-report-v1.schema.json`) and
  stderr never carry a matched value, and `--report` may not alias the input or the output.
  Hancom has not yet opened a redacted file: GM-10 stays open until it does.

- `ahwp redact --metadata` and `--metadata-only`, and the same `hwp_redact` options `metadata` and
  `metadata_only` ([#694](https://github.com/STAIxBWLB/agent-hwp/issues/694)). Both clear the
  author and last saver, and mask the title, subject, keywords and description. Only those
  values change in the stored metadata part. Every other stored property keeps its bytes,
  including dates and the application name, and a name written there or in those four properties
  stays. `--metadata` also masks the content. `--metadata-only` leaves the content and previews
  alone, so personal information there stays. Both refuse a file with memos, change-tracking
  authors or document history, because those can hold names this version cannot clear. They also
  refuse a file whose records or XML can't be fully read to look for these, and metadata stored
  in a form this version doesn't recognize (`unrecognized_metadata`), because a name there could
  be missed. The output's stored metadata is checked in that same
  form. The report gains a `metadata` object and a `content_not_scanned` note.

- Read-only HWPML (`.hml`) input (GJ-2). `cat`, `convert`, `render`, `info` and the other read
  commands detect it by content and lower body text, tables with merged cells, embedded pictures
  and summary metadata into the IR. Character and paragraph shapes are not carried over, and other
  objects are skipped with a warning naming the element. Shape tables, layout properties such as
  a picture's size, and bytes replaced while decoding are reported the same way. Each `SECTION` becomes its own section,
  and blank, tab-only and NBSP-only paragraphs are kept. Field markers keep their text and are
  reported. Input size, table nesting, lowered
  size, picture count, section count and projected table grid slots are bounded before allocation, and
  compressed embedded binaries are skipped with a warning. With a `BINITEM` table, a missing
  or refused binary is never replaced by another `BINDATA`. Editing in place is refused.
  HWPML on stdin, an `.hml` renamed to `.json` and `cat --preview` all route through content
  detection. The shared HTML table builder places cells in linear time and refuses grids past
  the IR's 65,535 rows or columns.
  Field and marker controls (auto and page numbers, bookmarks, index marks) keep their text
  and are reported in both empty and paired forms, and an entity with no known replacement is
  reported, in body text and in `DOCSUMMARY`, with control characters escaped. `convert -`
  detects the format from the head of stdin and streams the rest to its staging file under that
  format's input bound, refusing input past it.
  The complete HWP 3.00 signature routes to the read-only HWP 3.x (Johab) reader, so `cat`,
  `info`, `grep`, `convert` (stdin included, staged under the reader's 64 MiB bound) and
  `render` read HWP 3.x documents. A
  password-protected one is refused before its body is decoded, and `edit` refuses every legacy
  input whatever the output format, pointing at `convert` first. A legacy reader's omissions
  (substituted characters in body, summary, font, style or picture names, dangling style
  references, unread additions) are recorded as a typed `legacy_content_omitted` loss, so `convert --loss-report` lists them
  for every target and `convert --strict` refuses before publishing. Other 3.x revisions, HWP
  1.x/2.x and truncated signatures get typed refusals that suggest re-saving in Hancom
  ([#622](https://github.com/STAIxBWLB/agent-hwp/issues/622)).
- Read Hangul memos. `cat --with-memos` appends each memo's number, UTC creation time, anchored
  text and body for HWP 5.0 and HWPX, including memos anchored in cells and captions. Authors
  are account names and print only with
  `--memo-authors`. Memo bodies no longer leak into extracted text, HWPX memos survive an HWPX
  rewrite, and a memo crossing formats is reported as a typed `control_removed` loss that
  keeps the surrounding character styles in place
  ([#110](https://github.com/STAIxBWLB/agent-hwp/issues/110)).

- Typeset equation matrices, centered operator limits, and stretchy delimiters in PNG, SVG,
  and PDF. Preserve equation font size, color, baseline, version, and font name in supported
  HWP5 and HWPX conversions. HWPX-to-HWP5 conversion writes native inline equation records for
  supported placement ([#621](https://github.com/STAIxBWLB/agent-hwp/issues/621)).

**Changed**

- Build and test with Rust 1.100.1 (`rust-toolchain.toml`, CI, release readiness and the
  Cloudflare container image); `rust-version` is now 1.100, so source builds need Rust 1.100 or
  newer. The release notes for 1.94 to 1.100.1 list no change to the minimum glibc, macOS or
  Windows version for the release targets. `scripts/check.sh` reads the pin from
  `rust-toolchain.toml` and puts that toolchain first on `PATH`, so the gate and the scripts it
  calls use it even when a non-rustup `cargo` comes earlier on `PATH`
  ([#686](https://github.com/STAIxBWLB/agent-hwp/issues/686)).

**Fixed**

- Lay out a single-row inline table between text runs as one unit in the body, a cell, or a
  text box. The grid and trailing text clear both outer margins, and the table wraps to the next
  line when it exceeds the remainder. A saved line with only text height retains block placement
  ([#674](https://github.com/STAIxBWLB/agent-hwp/issues/674)).
- Floating pictures that are in front of or behind the text now render where Hancom draws
  them: at the paper, page, column or paragraph their position is measured from, with their
  alignment and offsets (a bottom caption counts toward bottom alignment). They no longer push
  the following text down, and they paint over the page's text (in front) or under it (behind).
  Measured on the Hancom PDFs of the local issue-633 probes: 20 of 21 cases within 1 pt from the
  HWPX source and 21 of 21 from Hancom's HWP resave, against 0 of 21 before. Square and
  top-and-bottom pictures, top and side captions, charts, pictures in table cells, text boxes,
  headers, footers and notes, multi-column sections, and paragraphs that cross a page keep the
  previous placement until measured ([#633](https://github.com/STAIxBWLB/agent-hwp/issues/633)).

- Count earlier page footnotes before planning a cached CELL row split, so a row can start on
  its current page when the combined note area requires a split
  ([#677](https://github.com/STAIxBWLB/agent-hwp/issues/677)).

- Keep body paragraphs in the right column on the same page after a page-break transition
  from one column to an equal-width two-column layout, with or without saved lines
  ([#710](https://github.com/STAIxBWLB/agent-hwp/issues/710)).

- Composing sized and unsized equations to HWP now passes read-back verification. The
  verifier compares the native placement read from the file with the writer's default
  when the authored equation omits placement ([#681](https://github.com/STAIxBWLB/agent-hwp/issues/681)).

- Measure unsized inline equations when rendering supported single-column body and table-cell
  contexts. Their advances reserve space beside text, and their height can move following lines,
  rows and automatic page breaks. Tables whose original CELL plan splits any cell keep their
  previous equation layout throughout. Equation segment ranges cover the source control.
  Authored HWP/HWPX size placeholders remain unchanged
  ([#680](https://github.com/STAIxBWLB/agent-hwp/issues/680)).

- Render footnotes and endnotes anchored in table cells, nested tables and text boxes in
  anchor order. Footnotes for the measured floating CELL-splittable single row appear on its
  final fragment's page ([#677](https://github.com/STAIxBWLB/agent-hwp/issues/677)).

- `new --toc` saves synthesized line breaks for wrapped plain body paragraphs in HWPX, using
  the same font directories as the TOC layout. Hancom preserved those breaks in the T4
  comparison ([#643](https://github.com/STAIxBWLB/agent-hwp/issues/643)).

- A floating picture's position relations, alignment and text wrap now survive reading and writing
  HWPX and HWP and converting between them. They used to fall back to paragraph-relative, top-left
  and in front of text. A missing or unknown HWPX name, or an HWP relation or alignment code with no
  name, keeps that previous output instead of an invented value; an HWP wrap code with no HWPX name
  is still reported then, for a picture that keeps its native HWP records (without them or a
  placement, both writers ignore the raw header, as on main). An edited offset on a floating picture
  with a placement now also survives saving to HWP (a missing JSON offset is 0 there); any other
  picture read from HWP keeps its stored header, as before. The text wrap crosses formats in the codes Hancom writes (SQUARE, top and
  bottom, behind text, in front of text). TIGHT and THROUGH written to HWP, and an unknown HWP wrap
  code written to HWPX, become a measured mode and are reported as `text_wrap_unrepresentable`,
  which `--strict` refuses with advice on keeping the wrap or accepting the change (for `new --from`
  JSON IR, advice that names the format keeping each kind and warns that `.hwp` output can currently
  lose a shared image, [#702](https://github.com/STAIxBWLB/agent-hwp/issues/702); the `merge` advice
  warns that merging `.hwp` inputs to `.hwp` can currently give a picture another image,
  [#701](https://github.com/STAIxBWLB/agent-hwp/issues/701)). The HWP writer's own placement-less
  default (its exact generated picture header, with any `placement` unedited) is still written to
  HWPX as in front of text without a report; an edited relation or alignment on it is reported.
  When `merge` or table cloning gives a picture a new ID, a picture that wasn't recognized
  as that default never becomes recognized as it, so its wrap loss stays reported. When they move
  the default itself out of the generated ID range, it is no longer recognized: strict `convert` and
  `edit` to `.hwpx` now refuse a picture main accepted without a report. This is deliberate.
  Workaround: convert without `--strict`, then edit the `.hwpx`. A saved form-binding plan for a
  document whose floating picture now keeps its placement no longer matches the document's
  structural fingerprint: run discovery and make the plan again. An edited wrap, relation or
  alignment on a picture read from `.hwp` now reaches `.hwp` output (it used to be ignored there),
  and `new --from` refuses, before writing either format, JSON IR whose floating picture holds a
  relation or alignment outside the named values (commands that only read JSON IR still load it), or an `{"Hwp5Code": n}` that is not the picture's own stored code 4-7, instead of
  writing it as another wrap. Before writing `.hwp`, `new` also refuses a floating picture whose
  `placement` the written header cannot hold: an edit inside a header, footer, note, shape, text
  box or other object read from `.hwp`, or an added, removed or reordered picture there that moves
  a placed picture off its position (written from its original records; undo the list edit and
  restore the `placement`), a picture read from `.hwp` whose
  header is inline, empty or too short (restore it), and an edit that would make
  a picture's header identical to ahwp's default one (restore it, or use a named wrap). `.hwpx` output
  refuses the same kind of edit inside an object it copies from its original HWPX XML, such as
  `hp:container` (undo and restore). Rendering
  is unchanged (rule B20,
  [#633](https://github.com/STAIxBWLB/agent-hwp/issues/633)).

- Preserve the four position flags and outer margins on paragraph-relative SQUARE floating
  pictures when converting between HWP and HWPX. Saved form plans for documents with the
  new picture settings group require fresh discovery. Older JSON without the group keeps
  the previous writer behavior ([#705](https://github.com/STAIxBWLB/agent-hwp/issues/705)).

- Text-box text now lays out inside the box minus its left and right text margins in SVG, PNG
  and PDF output, for HWPX and HWP5 alike, as Hancom draws and wraps it. It used to run the full
  box width, one left margin left of Hancom's. Footnote and endnote text now starts at the column
  left with the full column width, and the number shown is the note's own number in its own shape
  (for example `(i)`), drawn inline. Notes used to show a fixed `1)` with the text 16 pt in, and a
  note without its own number now shows none, as in Hancom, so notes authored from markdown or
  HTML now carry their own `1)` number. A superscript note number is drawn at Hancom's 75% size,
  not the generic 65%, so the text after it starts where Hancom's does. The note shows the same
  number as its body marker. Converting HWP5 to HWPX now keeps a text box's text margins (rule B19,
  [#672](https://github.com/STAIxBWLB/agent-hwp/issues/672)).

- Reading HWPX keeps a footnote or endnote `hp:autoNum`'s number kind, number and format, and
  writing HWPX writes them back, where both used to turn it into a page number. Circled-digit and
  Hangul number formats now come back unchanged too. HWPX to HWP5
  now stores the note number bytes Hancom writes. Other number kinds keep the old output until
  Hancom bytes for them are measured
  ([#675](https://github.com/STAIxBWLB/agent-hwp/issues/675)).

- An inline (treat-as-char) table now starts its grid one left outer margin in from the text
  position in SVG, PNG and PDF output, in body paragraphs, table cells and text boxes alike, as
  Hancom draws it. It used to start at the text position, 2.83 pt left of Hancom's for the
  common 283 HU margin. The horizontal offset still does not apply to an inline table. A wide
  inline table keeps its left margin past the paper edge and its stored width past the column,
  as Hancom draws it, where it used to lose the shift or shrink to the column. Text
  around an inline table on the same line is still drawn over it
  ([#674](https://github.com/STAIxBWLB/agent-hwp/issues/674))
  ([#670](https://github.com/STAIxBWLB/agent-hwp/issues/670)).

- A right- or center-aligned body paragraph without saved line caches that soft-wraps onto
  several lines now aligns each visual line in SVG, PNG and PDF output. Every line used to start
  at the left margin, up to 195 pt left of Hancom's. Each line now aligns within its own indented
  line by its visible width, as Hancom draws it (rule B17,
  [#668](https://github.com/STAIxBWLB/agent-hwp/issues/668)). Paragraphs with saved line caches
  are unchanged, and table cells measured the same per-line result already. Line breaks change in
  one case: a paragraph that fit on one line only without its first-line or hanging indent now
  wraps at the indented width, as left-aligned paragraphs and synthesized caches already do, so
  it can gain a line. A first glyph or Hangul word wider than the indented first line but
  narrower than the line no longer leaves a blank first line, in any alignment: the indent alone
  is not content, as synthesized caches already treat it. An ordinary space before a soft wrap
  collapses to zero advance on the aligned line, so its underline, strike, border or background no
  longer paints past the right margin (rule B12).
- Right- and center-aligned body and cell paragraphs with forced line breaks align each
  new line by its own visible width. Ordinary spaces before the break no longer move
  the text or make a word split across lines ([#662](https://github.com/STAIxBWLB/agent-hwp/issues/662)).
- `compose` to `.hwp` no longer fails its semantic self-check ("합성 문서 의미 검증 실패") when a
  section has a header or footer ([#641](https://github.com/STAIxBWLB/agent-hwp/issues/641)).
  The re-read header/footer keeps its list as raw records; the check now compares the modeled
  list instead, as it already did for footnotes and endnotes, and only when those raw records are
  exactly what the writer emits, so changed header text, formatting or an unknown record still
  fails it.
- `validate` now fails an `.hwp` whose paragraph has text but no paragraph-end character (13),
  and names the paragraph and the fix. Hancom rejects such a file as damaged while ahwp's reader
  accepted it ([#660](https://github.com/STAIxBWLB/agent-hwp/issues/660)). The HWP writer now
  appends the missing paragraph end to every paragraph it writes, including footnote, header and
  text-box paragraphs and source paragraphs an edit leaves untouched, and reports how many it
  fixed; adding that one character was the change that made Hancom open the probe file.
  Hancom-saved paragraphs always end with it, so round trips are unchanged.
- `new --toc --font-dir <dir>` writing an `.hwp` now synthesizes its line caches and preview with
  the same font directories as the TOC layout pass. Before, the writer loaded only
  `HWP_FONT_DIR` (else `fonts/`), so with `--font-dir` alone the body was shaped with substitute
  fonts: the T4 report got 11 lines per body paragraph instead of 10 and a `font_substituted`
  warning ([#657](https://github.com/STAIxBWLB/agent-hwp/issues/657)). Without `--font-dir`,
  `HWP_FONT_DIR` keeps its role.
- Right- and center-aligned cached lines ending in a forced line break use their visible
  width, including in table cells. Ordinary trailing spaces before the break collapse
  as on other non-final lines ([#656](https://github.com/STAIxBWLB/agent-hwp/issues/656)).
- A top-level floating table anchored to the paragraph and column, aligned top and left, with zero
  offsets now draws its grid one left and one top outer margin in from its anchor, as Hancom does;
  a Hancom-authored table was drawn 2.83 pt high and left (rule B14,
  [#655](https://github.com/STAIxBWLB/agent-hwp/issues/655)).
  Other relations and alignments, non-zero offsets, nested tables and the right and bottom margins
  are unchanged until measured. Text after the table starts below the moved grid, so nothing
  overlaps it (a lower bound: Hancom places that text lower still), and a grid that would cross
  the column edge keeps its old position.
- A top-level floating table with non-negative offsets, or anchored horizontally to the
  paragraph, now draws its grid where Hancom does: the offsets add to the outer margins, and a
  paragraph-relative table also starts at the anchor paragraph's left margin (not its first-line
  indent). Such tables were drawn up to 28 pt left and 14 pt above Hancom's grid (rule B16,
  [#659](https://github.com/STAIxBWLB/agent-hwp/issues/659)). Such a table may now extend past
  the column edge as in Hancom, whatever its text-flow and overlap settings; only one that would
  cross the paper edge keeps its old position. Text after the table and page breaks move down by
  the vertical offset plus the top margin, so nothing overlaps the grid; this is a lower bound,
  since Hancom's exact placement of that text is not established. Negative offsets, other
  alignments and nested tables are unchanged until measured.
- Rendering and synthesized line caches no longer push an overflowing ordinary space to the start
  of the next line. Hangul keeps it at the line end with no width, so lines now fill to the right
  margin as in Hancom's output (rule B12, [#643](https://github.com/STAIxBWLB/agent-hwp/issues/643)).
  A fixed-width space (FW_SPACE) retains its wrap behavior and advance. `BREAK_WORD` moves
  a plain Hangul word that would overflow to the next line when laying out body text (rule B15).
- Use the measured Hancom body width and paragraph margins for synthesized single-column HWP5
  line widths and wrapping ([#652](https://github.com/STAIxBWLB/agent-hwp/issues/652)).
- Use font-based line spacing after authored TOC, section-strip and DocumentSpec
  inline tables ([#649](https://github.com/STAIxBWLB/agent-hwp/issues/649)).
- `.hwp` line caches for a paragraph holding only an inline table now follow Hangul: the anchor
  line is as tall as the table object and keeps its line spacing, and the cacheless layout cursor
  advances the same way. `--toc` rows are now at least as tall as their content line plus the
  cell margins, keeping the former 1700 as the minimum
  ([#644](https://github.com/STAIxBWLB/agent-hwp/issues/644)). With the authored flag cleared
  in #649, the Hancom re-save matches all body line-cache fields except segment width
  (T4 67 of 67 paragraphs, DocumentSpec 4 of 4). Before #649, the bit-set T4 output matched
  66 of 67 in the vertical-cache comparison.
- HWPX memo bodies stay in the memo appendix and no longer produce orphan rows in render layout.

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/agent-hwp/actions/runs/46772529177
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [2.1.1]

**Compatibility**

- `validate` now reports an HWP5 file whose table CTRL_DATA is not the first child of its
  CTRL_HEADER as an error, and `edit --verify` (CLI and MCP `hwp_edit`) refuses such output.
  2.1.0 reported these files valid although Hangul rejects them as corrupted. A body section the
  check cannot inspect is a `validate` warning and an `edit --verify` refusal
  ([#610](https://github.com/STAIxBWLB/agent-hwp/issues/610)).

**Fixed**

- Native HWP5 height-changing edits keep an unchanged zero-width floating-table host in body
  flow instead of resetting it to page top. Unchanged successors retain their source offsets
  translated by the host's movement until a source page/column boundary, non-increasing source
  position or body-height overflow resumes ordinary synthesis. Source identity also recognises the host
  after insertions/deletions change its index; shifted successors still reflow, keeping the
  same-index verbatim-keep rule. Changed/new successors use the source offset when available.
  Known limit: changed table pagination can differ from Hangul's
  re-save (source gap 612 kept versus measured 294); this preserves source representation, not
  a new pagination rule. Height-neutral caches and untouched identity are unchanged (#590).
- HWP5 tables regenerated by an edit (`--insert-para` before the table) or by `split` keep a
  table CTRL_DATA record directly after its CTRL_HEADER, where Hangul saved it, instead of
  moving it after the last cell paragraph, which Hangul reported as a corrupted file.
  `validate` and `edit --verify` now reject a CTRL_DATA that is not the first child of its
  CTRL_HEADER (#610). A body section the check cannot inspect (over its 64 MiB scan cap or
  undecodable) is never passed silently: `validate` reports it as a "not verified" warning,
  and `edit --verify` (CLI and MCP `hwp_edit`) refuses the output.

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/agent-hwp/actions/runs/44023738367
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [2.1.0]

**Compatibility**

- `edit-report-v1` reports now carry `schema_version` `1.5` (2.0.0 wrote `1.1`). 1.2 adds the
  `document_protected` refusal code, 1.3 the `verify_mismatch` code, 1.4 the optional
  `preservation` list and `values.missing_element`, and 1.5 the `raw_backed_edit` code. Every
  earlier field and code is unchanged; a consumer that accepts only `"1.1"` must also accept
  `"1.2"` to `"1.5"`, and one that branches on `unclassified` now sees `document_protected` or
  `verify_mismatch` for those runs
  ([#571](https://github.com/STAIxBWLB/agent-hwp/issues/571),
  [#578](https://github.com/STAIxBWLB/agent-hwp/issues/578),
  [#583](https://github.com/STAIxBWLB/agent-hwp/issues/583),
  [#577](https://github.com/STAIxBWLB/agent-hwp/issues/577)).
- An `edit` of an HWP5 input written as `.hwp` whose change lies inside a text box or other shape,
  a footnote, an endnote, a header or a footer now exits non-zero with `raw_backed_edit` and
  publishes nothing. 2.0.0 exited 0 and kept the old text there. Write `.hwpx` to keep such an
  edit ([#577](https://github.com/STAIxBWLB/agent-hwp/issues/577)).
- An `edit` from an HWP5 input to `.hwpx` now reports the losses `convert` reports for that pair
  (stderr, MCP `preservation`, the report's `preservation` list), where 2.0.0 published them
  silently. Whether it publishes is unchanged: the HWPX writer's own events still refuse it, and
  `--verify` in that direction now accepts faithful output instead of refusing every run
  ([#583](https://github.com/STAIxBWLB/agent-hwp/issues/583)).
- `keep_together` edit ops that 2.0.0 refused as unsupported now apply the supplied flags
  ([#568](https://github.com/STAIxBWLB/agent-hwp/issues/568)).
- Synthesized line caches change bytes for the same input: authored documents and native HWP5
  edits read paragraph spacing at half the serialized value, and native edits keep unchanged
  suffix paragraph records after height-neutral changes. Text and structure are unchanged
  ([#570](https://github.com/STAIxBWLB/agent-hwp/issues/570),
  [#584](https://github.com/STAIxBWLB/agent-hwp/issues/584), #540 G3).

**Added**

- `edit-report-v1` 1.5: an edit that would be dropped by the HWP5 writer now refuses as
  `raw_backed_edit`, with `values.controls` listing `{kind, count}` for the controls whose text it
  changed. A text box or other shape, a footnote, an endnote, a header and a footer read from a
  saved HWP5 file are written from their saved records, so an `--replace`, `--set-cell` or typed
  op inside one used to exit 0 and leave the old text, with or without `--verify`. Existing codes
  and fields are unchanged, so a consumer that accepts `"1.4"` must also accept `"1.5"`
  ([#577](https://github.com/STAIxBWLB/agent-hwp/issues/577)).
- `keep_together` now applies supplied `keep_with_next`, `keep_lines` and
  `break_before_shape` paragraph-shape flags through CLI edit-ops and MCP `hwp_edit`,
  preserving other bits and independent header breaks. Encoding follows Hangul 12.30.0
  saved evidence (#540 G4); body and nested paragraph addresses are supported. The
  unsupported refusal code is removed; missing fields still refuse. No renderer pagination
  behavior or edited-output Hancom-open guarantee is added (#568).
- `edit-report-v1` 1.2: a refusal because the input document is protected now has its own code,
  `document_protected`, with `values.protection` set to `password`, `certificate_encryption`,
  `certificate_drm`, `drm` or `signature`. Before, these runs reported `unclassified`. `password`
  covers an absent and a wrong password, for HWP5 and HWPX. The code is read from the typed open
  error, not the message. Existing codes and fields are unchanged, so a consumer that accepts
  `"1.1"` must also accept `"1.2"` ([#571](https://github.com/STAIxBWLB/agent-hwp/issues/571)).
- `edit-report-v1` 1.3: a `--verify` run whose re-read output differs from the edited document
  now reports `verify_mismatch` instead of `unclassified`. `values.counts` lists the differing
  count invariants (`text_chars`, `paragraphs`, and so on) as `{name, expected, actual}`; an empty
  list means only the canonical digest differs. It names counts only, never document content.
  Existing codes and fields are unchanged, so a consumer that accepts `"1.2"` must also accept
  `"1.3"` ([#578](https://github.com/STAIxBWLB/agent-hwp/issues/578)).
- `edit-report-v1` 1.4: an optional `preservation` list of `{code, resource, disposition, count}`
  events, the `hwp-preservation-report-v1` shape. An `edit` from an HWP5 input to `.hwpx` now runs
  the loss accounting `convert` runs for that pair, so its losses are reported in stderr, MCP
  `preservation` and this list instead of being published silently. Like `convert` without
  `--strict` it publishes with the events that accounting adds. Every event the HWPX writer itself
  reports still refuses the edit, as before, and so do `paragraph_range_tag_unrepresentable` and
  `font_type_info_unrepresentable` from the accounting. Edits to `.hwp` keep refusing on any event.
  A `verify_mismatch` caused only by a lost section element names it in `values.missing_element`.
  A consumer that accepts `"1.3"` must also accept `"1.4"`
  ([#583](https://github.com/STAIxBWLB/agent-hwp/issues/583)).

**Fixed**

- `edit --verify` from an HWP5 input to `.hwpx` no longer refuses every edit, even `--set-meta`.
  The comparison now projects the fields HWP5 and HWPX encode differently, each named in
  `project_hwp5_to_hwpx_representation`, requires the section's note and page-border elements to
  survive, and accepts re-typed drawing objects only when `control_removed` was reported. Text,
  structure and every field not on that list are still compared, and any other difference refuses
  as `verify_mismatch`. The cost is that for the byte-encoded fields on that list the digest cannot
  see a real loss inside those bytes. The HWP-output `--verify` path is unchanged
  ([#583](https://github.com/STAIxBWLB/agent-hwp/issues/583)).
- `edit --verify` no longer refuses a correct `insert_blocks` (or any body edit that re-emits
  paragraphs) on HWP5 documents with raw-backed controls such as text boxes and headers. The
  writer gives each paragraph it re-emits a non-zero PARA_HEADER instance id, including those
  inside such controls whose source bytes carry 0, and the verifier compared those raw bytes. The
  instance id is now treated as identity, not content, there too. Every other raw byte is still
  compared ([#578](https://github.com/STAIxBWLB/agent-hwp/issues/578)).
- Authored-document body line-cache synthesis reads paragraph spacing at half the serialized
  value and retains space-before at plain-body section starts and explicit breaks, matching six
  Hangul 12.30.0 saved G1 positions (#540, #570). Floating-section anchor synthesis retains the same
  section-start space-before. Section-first paragraphs anchoring floating tables omit
  space-before, confirmed by Hangul 12.30.0 saves (#570). Pictures, GSO and unknown placements
  remain conservative exclusions; table-relative host-line placement is out of scope. Nested lists
  and per-line wrapping rules are unchanged.

- Native-cache cell margins resolve only `0xffff` per side to the table's inner margins in
  cell widths and table heights, preventing a one-unit width or a 65535-unit margin term.
  Explicit zeros and ordinary margins remain unchanged; raw IR margins and the separate render
  margin policy are preserved. Horizontal inheritance is evidenced; vertical inheritance is
  inferred, with only absence of a 65535 term observed (#576, part of #540 G2).

- Native HWP5 edit body synthesis and saved-predecessor seeds now use half the serialized
  paragraph spacing, matching Hangul's G3 position 6312 and post-break top 1200. Plain section
  starts keep top/2; floating-host section starts still omit it. Retained source caches are not
  rewritten, and nested list geometry is unchanged. The height-neutral suffix guard stays active
  for explicit spacing changes that would overlap a source neighbour (#584, part of #540 G1).

**Changed**

- Native HWP5 body edits preserve unchanged suffix paragraph records after height-neutral runs
  (same cached extent, line count, page/column flags and hosted-object/nested-cache geometry).
  The first height-changing, new, moved or forward-unsafe paragraph makes the remaining section
  reflow, even after later neutral edits; the next section starts fresh. A retained source suffix
  must not overlap the synthesized block on the same page/column. Nested cell, caption and text-box
  lists retain their existing reflow rules. Changed body runs continue from the saved predecessor
  actually retained. This is source representation preservation, not a new Hancom-acceptance
  claim; height-changing native output remains a separate Hancom evidence item (#540 G3).

**Documentation**

- The original-form capability record gains `hancom_open_export_receipts` with one agent-performed
  (not person-run) Hancom Office Hangul 12.30.0 open/export receipt for a released ahwp 2.0.0 rerun,
  bound to that rerun's artifact and PDF hashes. The recorded reference run stays `not_run`; the
  editing recipes say so in both languages. Part of #540.

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/agent-hwp/actions/runs/43611887000
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [2.0.0]

**Breaking**

- The `hwp` command name is gone; the command is `ahwp`. The 1.x compatibility pieces are
  removed: the `hwp` binary target and its terminal deprecation line, the `hwp` hard link (`hwp.exe`
  copy) inside every release archive, the legacy `hwp-<tag>-<target>` release assets with their
  checksums, the `hwp-` asset and `hwp`-only archive fallback in `ahwp update` and
  `scripts/install.sh`, the `hwp` alias that `scripts/install.sh` and the claude.ai bundle's
  `bootstrap.sh` installed, and the `hwp` name the Homebrew formula installed. The formula and
  `scripts/update_formula.sh` now read the `ahwp-` assets, and the container images run
  `ahwp serve`. The release's macOS archive verification checks the signed `ahwp` alone, and
  the release workflow refuses a tag below 2.0.0, since a 1.x release must ship the `hwp` bridge.
  `ahwp update --tag` and `install.sh --tag` accept only v1.6.0 or later, the first releases
  that publish `ahwp-` assets.
  Migration: replace `hwp` with `ahwp` in scripts and MCP client configurations
  (`command: ahwp`, `args: ["mcp", ...]`); on Homebrew run `brew update && brew upgrade ahwp`, or
  `brew install ahwp`. A 1.5 or older install cannot `hwp update` to 2.0 (it fetches only the
  `hwp-` assets 2.0 no longer publishes): rerun `scripts/install.sh` or `brew install ahwp`.
  MCP tool names (`hwp_*`), the skill name `hwp`, the `HWP_*` environment variables and the
  schema ids are unchanged. `formula_renames.json` stays, so a machine still
  on formula `hwp` migrates on its next `brew update`. `form-discovery-v1` `next_step` keeps
  its stable token `"hwp fields"`, which now means `ahwp fields`; a consumer that shows it to a
  person should print `ahwp fields`
  ([#510](https://github.com/STAIxBWLB/agent-hwp/issues/510)).

**Compatibility**

- Native HWP5 preservation gates used by `edit`, `fill`, `new`/`compose`, `split`, `corpus`
  and `apply_form_bindings` now refuse unmapped HWPX font `typeInfo` when it reaches native
  output, even without `--verify`. CLI `convert` and `merge` warn unless `--strict` is given;
  MCP conversion remains strict by default. To accept the loss explicitly, run
  `ahwp convert in.hwpx -o in.hwp` without `--strict` (or MCP `hwp_convert` with `strict: false`)
  before editing/filling the native file. New/compose and corpus can produce HWPX first, then
  convert that result outside the loss-sensitive publishing gate. Recreate discovery and
  binding plans after conversion because the source hash changes. `split` retains its input
  format and form bindings require matching native formats; this does not add cross-format
  output to either command.
- `cat --segments v2` envelopes now carry `schema_version` `1.2`. Every 1.1 field keeps its
  definition and `controls` is optional; a consumer that accepts only `"1.1"` must also accept
  `"1.2"`. The 1.1 schema closes `run` objects (`additionalProperties: false`), so a consumer
  that validates envelopes must switch to the 1.2 `schemas/segment-envelope-v2.schema.json`.
  Run `char_range` values can change in two cases: a run that projects a tab, hyphen,
  non-breaking or fixed-width space now grows to cover that control where emphasis relocates
  it across a run boundary (its neighbours shift to stay disjoint), and ranges that used to be
  wrong are corrected (sibling pieces that overlapped after a leading-whitespace trim, and
  visible text published under a preceding trimmed space's run). Markdown text is unchanged,
  and so are the ranges of every other paragraph
  ([#543](https://github.com/STAIxBWLB/agent-hwp/issues/543),
  [#557](https://github.com/STAIxBWLB/agent-hwp/issues/557),
  [#558](https://github.com/STAIxBWLB/agent-hwp/issues/558)).

**Added**

- `cat --segments v2`: a `run` segment that projects a tab, hyphen, non-breaking space or
  fixed-width space control as text now lists it in a new `controls` array, each entry
  `{kind, at, source}`. `at` is the projected character's offset in the envelope's `markdown`
  (the `char_range` space) and `source` the control's offset in `source_chars` space, the
  coordinates `edit-ops-v1` `address.chars` takes. A consumer can now tell a typed space or `-`
  from the stored control before turning a selection into a text replace. The key is absent
  on a run with none, and the projected text is unchanged. The envelope is now
  `schema_version` `1.2` ([#543](https://github.com/STAIxBWLB/agent-hwp/issues/543)).

**Documentation**

- README and docs restructured for people and agents: a short README front door with a
  task-keyed "Where to go next" table, reference sections moved unchanged into one-topic
  `docs/manual/` pages, agent conventions split out of `ai-integrations`, and `docs/README.md`
  as a map of every page ([#560](https://github.com/STAIxBWLB/agent-hwp/issues/560)).

**Fixed**

- `edit --verify` projects known HWP5 writer materialization when editing HWPX into `.hwp`,
  including default package/section metadata and synthesized table records. Custom unmapped
  formatting and opaque-content losses still refuse publication ([#444](https://github.com/STAIxBWLB/agent-hwp/issues/444)).
- Native HWP5 output now reports `font_type_info_unrepresentable` with a content-free font count
  for unmapped HWPX classification metadata. Edit/fill preservation gates refuse it with a
  `.hwpx` remedy; CLI conversion and merge report the loss and refuse under `--strict`
  (MCP `hwp_convert` remains strict by default).
  The font mapping remains tracked under [#540](https://github.com/STAIxBWLB/agent-hwp/issues/540).
- `cat --segments v2`: sibling run pieces no longer overlap when a leading-whitespace trim
  collapses several shape runs into one position (188 of 9,331 short control-free paragraphs
  in an exhaustive enumeration). The Markdown text is unchanged
  ([#557](https://github.com/STAIxBWLB/agent-hwp/issues/557)).
- `cat --segments v2`: visible non-whitespace text retains its owning run when a
  whitespace-only emphasis span collapses. The published run ID, style and source range now
  identify the visible text instead of a preceding trimmed space; Markdown is unchanged
  ([#558](https://github.com/STAIxBWLB/agent-hwp/issues/558)).

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/agent-hwp/actions/runs/43547718321
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [1.6.3]

**Compatibility**

- `edit-report-v1` reports now carry `schema_version` `1.1`, refused runs included. Every 1.0
  field is unchanged and `refusal` is optional; a consumer that accepts only `"1.0"` must also
  accept `"1.1"` ([#531](https://github.com/STAIxBWLB/agent-hwp/issues/531)).
- HWP5 to `.hwpx` writes that would drop `PARA_RANGE_TAG` records now refuse where they used to
  publish silently: `edit`, `fill`, MCP `hwp_edit`, MCP `hwp_fill`, and MCP `hwp_convert` at its
  default `strict: true`. A zero-match `fill` that changes format converts strictly, so it
  refuses any preservation loss instead of publishing it. CLI `convert` and `merge` only warn
  unless `--strict` is given ([#529](https://github.com/STAIxBWLB/agent-hwp/issues/529)).
- macOS release archives are Developer ID signed and notarized from this release on. Install
  paths are unchanged ([#412](https://github.com/STAIxBWLB/agent-hwp/issues/412)).

**Added**

- `edit` and MCP `hwp_edit`: a refused run writes the `edit-report-v1` report that `--report`
  names (and `--dry-run` prints it). The report, now schema version 1.1, carries a `refusal`
  object with a stable `code`, the structured `values` (anchor, style name, widths in mm, the
  issue path as a list of segments, the measured width of an overflow) and a fixed, content-free
  `message` per code; the full Korean sentence stays on stderr. The refusing op carries the same
  object, and MCP returns it as `structuredContent.refusal`. Clients classify on the code instead
  of parsing Korean prose, so a user value such as a style named `a; layout_overflow at $.z: b`
  can no longer pose as another refusal. Existing fields are unchanged
  ([#531](https://github.com/STAIxBWLB/agent-hwp/issues/531)).

**Security**

- `edit-report-v1` 1.1 `refusal.message` never quotes request content (replace patterns, URLs,
  field or bookmark names, error chains), keeping the #348 content-free contract. Only the
  values #531 names travel in `refusal.values`: the `add_table` anchor and an `insert_blocks`
  style name (with its compile detail) as given, the DocumentSpec issue list, widths in mm and
  op indices. Treat a report that carries those values like the request itself
  ([#531](https://github.com/STAIxBWLB/agent-hwp/issues/531)).

**Fixed**

- HWPX writes report dropped HWP5 `PARA_RANGE_TAG` records and their count as
  `paragraph_range_tag_unrepresentable` loss events. `edit`, `fill`, MCP `hwp_edit` and MCP
  `hwp_fill` from HWP5 to `.hwpx` refuse publication. MCP `hwp_convert` refuses by default;
  `strict: false` explicitly accepts the reported loss. CLI `convert` and `merge` warn without
  `--strict` and refuse with it. Recovery names the appropriate CLI/MCP conversion or merge
  opt-in, `.hwp` output, or removing range marks in Hangul; `--loss-report` retains the evidence
  ([#529](https://github.com/STAIxBWLB/agent-hwp/issues/529)).
- macOS release assets now require Developer ID Application signing, hardened runtime, a secure
  timestamp and Apple notarization with `Accepted` status. Publication waits for signature and
  byte-equality verification of the downloaded, repacked `ahwp` and `hwp`; missing signing or
  notarization secrets stop the macOS leg. Readiness records a credential-free dry-run separately
  from the first live `v1.6.3` check ([#412](https://github.com/STAIxBWLB/agent-hwp/issues/412)).
  Verification pins the signer to the team in the `APPLE_TEAM_ID` repository variable and
  requires a Gatekeeper install assessment of `accepted` with `source=Notarized Developer ID` for
  both binaries ([#545](https://github.com/STAIxBWLB/agent-hwp/issues/545)).
- `fill --parts` and MCP `hwp_fill` with `parts`: concurrent part fills in one process no longer
  share a temp file. The name took a clock reading, so two calls in the same nanosecond wrote,
  read and deleted one file, failing with an HWPX package integrity error; it now takes a
  process-wide counter ([#533](https://github.com/STAIxBWLB/agent-hwp/issues/533)).
- `edit`: progress echoes on stderr quote user values. `--set-meta` printed its value as is, so a
  value with a newline could forge an `Error: ` line ahead of a later real refusal; it now quotes
  and escapes the value like every other echo, as do the `--set-para` and `--set-cell-para`
  property lists and the typed `image` and `seal` paths
  ([#530](https://github.com/STAIxBWLB/agent-hwp/issues/530)).

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/agent-hwp/actions/runs/43424093780
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [1.6.2]

**Compatibility**

- The repository is now `STAIxBWLB/agent-hwp`, renamed from `STAIxBWLB/hwp-cli`, and the old name
  redirects for web, git, API and release downloads. Release archives, the installer one-liner,
  the Homebrew tap URL, `ahwp update` and the release scripts read the new name; a script that
  hardcodes the old URL keeps working through the redirect but should be repointed
  ([#510](https://github.com/STAIxBWLB/agent-hwp/issues/510)).
- `edit --ops` `insert_blocks`: `edit-report-v1` `changed` can now hold more pairs than before
  for the same request, because an inserted empty or break-only paragraph is named by its
  paragraph id. `schema_version` stays `1.0` (the shape is unchanged); a consumer that matched
  `changed` one-to-one against published segments must allow these ids, which a fresh
  `cat --segments v2` does not list
  ([#521](https://github.com/STAIxBWLB/agent-hwp/issues/521)).
- `edit --ops`: a batch with an addressed `replace` whose `from` and `to` have the same UTF-16
  width, followed by a run-range op in the same paragraph, is no longer rejected during
  preflight: equal widths leave the later op's offsets valid, and the apply step still refuses
  the op if the paragraph's length changed
  ([#525](https://github.com/STAIxBWLB/agent-hwp/issues/525)).

**Added**

- `edit-ops-v1` `replace` accepts a run address, so a caller can rewrite one selected run or one
  span inside it instead of every match in the paragraph: `at.run` with no `chars` rewrites that
  run's whole text, and `chars` — the same absolute UTF-16 window `segment-envelope-v2` publishes
  as a run's `source_chars` — rewrites exactly that span, leaving the same phrase elsewhere in the
  paragraph, across a run boundary or inside a field value alone. `from` stays required and
  becomes a drift check: when the addressed text is not `from`, nothing is rewritten and the
  request is reported unapplied with the address and its window. In a batch the address resolves
  against the document as loaded, so the op follows its own paragraph across an earlier insert or
  delete, while a run reading that would follow an op changing that paragraph's length is refused
  with nothing written. Additive to `edit-ops-v1` — the
  paragraph-addressed form and the whole-document default are unchanged
  ([#525](https://github.com/STAIxBWLB/agent-hwp/issues/525)).

**Fixed**

- `edit --ops` `insert_blocks`: the `edit-report-v1` `changed` list now names every inserted
  top-level paragraph, an empty or break-only one included. Such a paragraph publishes no `para`
  segment, so it used to get no id and a client could not move or delete it afterwards; its paragraph id,
  which `move_para` and `delete_para` accept, now takes its place. The report shape and
  `schema_version` are unchanged; only the `changed` description moved, so the pinned schema hash
  changed ([#521](https://github.com/STAIxBWLB/agent-hwp/issues/521)).

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/agent-hwp/actions/runs/43259354085
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [1.6.1]

**Compatibility**

- `cat --with-segments --segments v2` now reports `schema_version` `1.1`: run segments gain an
  optional `source_chars`. Consumers that ignore unknown fields read it exactly as `1.0`; a
  consumer that validates against a pinned copy of the `1.0` schema must take the updated schema
  ([#517](https://github.com/STAIxBWLB/hwp-cli/issues/517)).
- HWP5 edits keep the saved line caches of the unchanged prefix and regenerate the body flow from
  the first changed paragraph, so an edited `.hwp` file's line-layout records after that point can
  differ from 1.6.0 output for the same edit; unedited files and HWP5 identity round-trips are
  unchanged ([#462](https://github.com/STAIxBWLB/hwp-cli/issues/462)).

**Added**

- `ahwp cat --with-segments --segments v2` publishes an optional `source_chars` on `run` segments
  in both envelope formats, as a minor `1.1` bump of `segment-envelope-v2`. The range is absolute
  UTF-16 code units into the source paragraph, the same unit and origin as `edit-ops-v1`
  `address.chars` and `render-layout-v1` `source_chars`, so a caller copies the two numbers into a
  run-range op with no conversion; `char_range` still counts Unicode scalars into the emitted
  markdown, emphasis markers included. A run a block control interrupts carries one range per
  contiguous piece, each paired with that piece's `char_range`, and a piece that emitted no source
  text is not published as a segment, so there is no empty range to hand to an op. The envelope
  and the address resolver read one rule for a run's bounds, so every published range is one
  `set_format` accepts
  ([#517](https://github.com/STAIxBWLB/hwp-cli/issues/517)).

**Fixed**

- An HWP5 edit now continues the re-synthesized body flow from the saved paragraphs it keeps
  instead of restarting the section at its top. The writer measures the kept prefix and seeds the
  first edited body paragraph with that prefix's bottom, and the source-aware restore stops at the
  same paragraph: from there the renderer's body cache is written out, while the prefix before the
  edit and the unchanged paragraphs of table cells and generic paragraph lists come back from the
  immutable snapshot (a caption is restored only where a whole unchanged paragraph brings it; one
  inside a control the edit changed is not rewritten). The restore runs before the synthesis as
  well, so the walk measures the nested caches the output will keep and a kept table whose saved
  cells are taller than their synthesis decides where the following body starts. The kept prefix's
  paragraphs are matched by `instance_id` and equality, so an inserted or deleted paragraph no
  longer costs the untouched prefix its saved records, and a seed taken from untrusted saved bytes
  outside the body box degrades to a page start instead of overflowing. The walk also carries the
  exact cursor the line synthesizer committed rather than re-deriving it from the committed line,
  where `line_spacing` is floored at zero: unseeded synthesis (HWPX or markdown to HWP) is
  unchanged, including FIXED spacing below the base line and FIXED 0. A nested list now states
  separately which paragraphs keep their own cache, what a descendant table cell does and whether a
  kept cache moves the list cursor, so a document that is not being edited keeps synthesizing
  captions, generic lists and the table cells inside them exactly as before. An edited list keeps
  only the part before its first moved paragraph, a shifted index included, because a cache left
  below an earlier insertion, deletion or growth holds a `v_pos` measured against a block the edit
  changed, and a paragraph added under a retained table anchor resumes no higher than the bottom of
  the line the anchor keeps. Nested-list restoration also checks local parent context: cell width,
  all four margins, `list_attr` and opaque `header_tail`; for Generic lists, the first shape's width
  and opaque list `header_data`. A changed context re-synthesizes that list's own lines even when
  text and paragraph styles match, covering `split_cell` and width-only `style_tables` edits, while
  valid unchanged descendant controls retain their saved caches. Cell row/column movement and
  border-only changes preserve cell-local caches. These checks add no native geometry rule or
  Hancom-open claim. An edited table therefore stays on its page and the content after it
  flows below the table again, instead of the edited paragraph sitting above its kept predecessor
  and opening a new page. Unedited documents never enter this path, so HWP5 identity stays
  byte-identical; the seed continues the synthesizer's own spacing rule, so the seam can still sit
  half a paragraph spacing from Hangul's saved gap until the unit calibration
  in [#415](https://github.com/STAIxBWLB/hwp-cli/issues/415) lands, and a
  floating-table section reads its prepass anchors instead
  ([#462](https://github.com/STAIxBWLB/hwp-cli/issues/462)).

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/hwp-cli/actions/runs/43004211782
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [1.6.0]

**Compatibility**

- The command is now `ahwp` and the Cargo package is `agent-hwp` (`cargo install --git ... agent-hwp`).
  `hwp` keeps working through 1.x as a compatibility name with identical behavior; it prints one
  deprecation line only when stderr is a terminal, so piped output is byte-identical. 2.0.0 removes
  it ([#510](https://github.com/STAIxBWLB/hwp-cli/issues/510)).
- MCP `initialize` now reports `serverInfo.name` `agent-hwp` instead of `hwp-cli`. Tool names
  (`hwp_*`), the skill name `hwp`, `HWP_*` environment variables, schema `$id`s and contract names are
  unchanged.
- Homebrew: the formula is now `ahwp`; `formula_renames.json` moves an installed `hwp` formula on
  `brew update && brew upgrade`. Release archives are published as `ahwp-<tag>-<target>` and, through
  1.x, also as `hwp-<tag>-<target>`, so an installed 1.5 `hwp update` keeps upgrading.
- Newly refused operations, each before anything is written: an anchored `insert_para` before, or a
  `move_para` to the front of, a section's setup paragraph (#451); a text edit that would shift an
  opaque HWP5 `PARA_RANGE_TAG` range (#470); `--strict` split of an HWP5 source carrying
  `/DocHistory`, which fragments now drop and report (#449); and a same-format HWPX conversion, or
  `--strict`, of a document whose border fill or shape uses an `imgBrush` image fill (#452).
- Report enums gain values: `render-report-v1` and `certification-report-v1` add
  `anchor_prepass_incomplete`, and the preservation report adds `image_fill_unrepresentable`.
  Consumers that reject unknown codes need updating; no field was removed.
- Rendering geometry changes for cache-less input: an empty paragraph takes its synthesized line
  instead of a fixed 12pt/16pt step (#422), and synthesized body lines paginate inside the header and
  footer bands (#423). Saved native line caches, HWP5 identity and default-style body text are
  unchanged.

**Changed**

- Upgrade quick-xml to 0.42 and migrate XML consumers to its UTF-8 string API while retaining
  existing text normalization and entity resolution ([#490](https://github.com/STAIxBWLB/hwp-cli/issues/490)).

- Rename the CLI package to `agent-hwp` and its canonical command to `ahwp`. The `hwp`
  compatibility command remains through 1.x and emits one deprecation line only on terminal
  stderr; piped output stays identical. Self-update prefers `ahwp-` release assets and supports
  older `hwp-` assets, while MCP initialization names the server `agent-hwp`. Help, both document
  languages and the bundled `hwp` skill use the canonical command. Existing tool names,
  environment variables and schema contracts remain unchanged
  ([#510](https://github.com/STAIxBWLB/hwp-cli/issues/510)).

- Release archives publish the `ahwp-<tag>-<target>` name and, while the tag stays in 1.x, the
  legacy `hwp-<tag>-<target>` name for the same bytes, so an installed 1.5 `hwp update` and
  `scripts/install.sh` keep resolving an asset. Every archive also carries the `hwp` (`hwp.exe`)
  compatibility name beside `ahwp` (`ahwp.exe`), and the Homebrew formula moves to
  `Formula/ahwp.rb` with `formula_renames.json` mapping `hwp` to `ahwp`, so
  `brew update && brew upgrade` replaces an installed `hwp` in place. The formula keeps the legacy
  asset URLs until 2.0.0 retires the legacy names, and the release-readiness archive/font gate now
  asserts the renamed binary, both asset names and the in-archive compatibility name. The claude.ai
  skill bundle keeps its `hwp-skill` archive and skill name but ships `bin/ahwp`, and its bootstrap
  installs that path plus the 1.x `hwp` alias, which the same gate keeps in step with the bundle
  ([#510](https://github.com/STAIxBWLB/hwp-cli/issues/510)).

**Fixed**

- Section, saved-page and typed-range splits exclude the source's whole HWP5 `/DocHistory`
  from every fragment and ledger the removed storage and its streams. `--strict` refuses this
  reported loss before fragment publication. Native XMLTemplate and HWPX extra parts remain
  unchanged to preserve opaque schema/package dependencies; ordinary convert, edit and identity
  round-trips retain their existing history behavior ([#449](https://github.com/STAIxBWLB/hwp-cli/issues/449)).

- Anchored `insert_para` and `move_para` now refuse to place a paragraph in front of a section's
  definition paragraph, with the same cause and remedy as the addressed `insert_blocks` guard:
  the native writers cannot move the setup, so HWPX would inject a second default `secPr` and
  HWP5 would leave the section without secd/cold. Insert with `before=false` and move behind the
  owner instead ([#451](https://github.com/STAIxBWLB/hwp-cli/issues/451)).

- Shared stage-sync and file-identity helper failures now name their phase and advise checking
  output-directory permissions and free space before rerunning. The helper error values use
  fixed Korean messages without staging/destination paths or underlying I/O error chains,
  including in binding commands ([#471](https://github.com/STAIxBWLB/hwp-cli/issues/471)).

- HWP5 picture synthesis resolves unlisted `ItemRef` values with the model's case-sensitive
  exact name, path-suffix and filename-stem rules. Partial names such as `image1` no longer
  select `image10.png`; unresolved references report `BinaryAssetRemoved` instead of embedding
  another picture. Manifest precedence and native `BinRef::Id` compatibility are preserved
  ([#453](https://github.com/STAIxBWLB/hwp-cli/issues/453)).

- HWP5 picture discovery, synthesis and cleanup reach table, picture and Generic captions,
  including nested captions. Caption images retain their binary data and picture records;
  unsupported HWPX shape wrappers still degrade safely, with their caption content moved to
  the body and wrapper/placement loss reported through `OpaqueControlUnrepresentable`.
  Raw-backed extraction mirrors remain untouched. Native caption-picture parity is unverified
  ([#455](https://github.com/STAIxBWLB/hwp-cli/issues/455)).

- A floating-table section's line-layout prepass now reports whether it collected every
  paragraph's anchor instead of returning default zero positions. An interrupted pass (a refused
  page transition, or a paragraph it never reached) no longer publishes its empty entries as
  measured anchors: that section falls back to the base cursor and reports the new
  `anchor_prepass_incomplete` code once per section, with the prepass's own budget refusal
  propagated as `layout_budget_exceeded`. Ordinary documents are unchanged, because the prepass
  itself sets no budget
  ([#426](https://github.com/STAIxBWLB/hwp-cli/issues/426)).

- A numbering template containing `<`, `>` or `&` now survives HWPX output. The HWPX reader
  resolves the XML entity references (`&lt;`, `&gt;`, `&amp;`) inside `paraHead` text instead of
  dropping them, so `hwp compose` writes an ordered-list marker such as `<{n}>` escaped and
  reads the template back identically instead of refusing at semantic verification
  ([#487](https://github.com/STAIxBWLB/hwp-cli/issues/487)).

- `compose` to HWP now shares `insert_blocks`' marker/start and used-Digit-level preservation
  checks, refusing unsupported ordered lists with the existing HWPX remedy. Compose-origin
  HWP verification compares used templates, starts and known drawn default formats before
  fallback projection. Other HWP writes remain allowed but disclose modeled NUMBERING fallback
  substitutions through the existing writer/CLI/MCP warning contract, without exposing private
  marker values or encoding new NUMBERING bytes. Unused extension levels beyond the seven-slot
  fallback do not warn; referenced extension levels and differences within its seven slots do
  ([#486](https://github.com/STAIxBWLB/hwp-cli/issues/486)).

- HWP5 picture synthesis reserves instance IDs in preserved raw picture records as well as
  object common headers. Merging a writer-made picture document and then inserting an image
  no longer reuses the preserved picture-record ID. Existing raw records remain unchanged;
  this is a serialized-ID uniqueness fix, with its effect on opening in Hancom unverified
  ([#465](https://github.com/STAIxBWLB/hwp-cli/issues/465)).

- An HWPX border fill or shape whose fill is an `hc:imgBrush` image brush is no longer dropped
  silently on read. The reader marks the site, the HWPX writer records the new
  `image_fill_unrepresentable` preservation code for it, and a same-format `hwpx` conversion
  refuses to publish the unfilled result instead of publishing it quietly. The fill is recorded
  rather than modeled because no genuine Hancom-saved HWPX sample establishes that element's
  attributes or payload encoding; no solid or gradient fill is invented in its place, and the
  shape's geometry and border lines are kept. HWP5 output keeps its previous behavior: an HWP5
  source's own image fill stays in its raw border-fill bytes, and an HWPX image fill is not yet
  emitted for an HWP target
  ([#452](https://github.com/STAIxBWLB/hwp-cli/issues/452)).

- Source-preserving HWP5 edits reuse an unchanged picture-caption `LIST_HEADER`, retaining
  opaque listflag bits 3-6 and tail bytes when caption paragraphs are restyled, including by
  `update_style`. Paragraph-count changes patch only the existing count field; intentional
  header changes and unmatched record lists retain the regeneration fallback. No new flag
  semantics or IR fields are introduced ([#448](https://github.com/STAIxBWLB/hwp-cli/issues/448)).

- Text edits refuse before mutation when they would shift opaque HWP5 `PARA_RANGE_TAG`
  positions, including field/slot/form filling and control insertion/removal. Whole-cell
  replacement also refuses when rebuilding would discard a tagged subtree. Equal-WCHAR-width
  text splices and exact tagged-cell no-ops preserve the opaque records. Field values and
  hyperlink displays normalize tabs to their eight-WCHAR serialized width before preflight
  and insertion; hyperlink style boundaries use that width too. The refusal explains
  how to use equal-width text or remove the marks in Hangul; reader and identity paths are
  unchanged ([#470](https://github.com/STAIxBWLB/hwp-cli/issues/470)).

- `merge` reserves the first input's unresolved picture and shape-caption `ItemRef` spellings
  before grafting later inputs, so a later input's stream can no longer answer one by exact
  name, path suffix or filename stem. The colliding stream is renamed (a native payload by
  reminting its storage id) instead of the reference being rewritten: the first input's
  reference stays unresolved and both writers report `BinaryAssetRemoved` for it
  ([#463](https://github.com/STAIxBWLB/hwp-cli/issues/463)).

- An empty cache-less body paragraph now consumes the position its own flow anchor records: its
  space-before plus the one line synthesis writes for it, instead of a fixed 16 pt that skipped
  that space-before and ignored non-default base sizes and line spacing. In a wholly cache-less cell
  or text-box list an empty paragraph keeps that one line but stays out of the ephemeral synthesis,
  so it draws no marker and consumes no invisible list number, and both the row the flow measures
  and the cache floor behind a stored row count its line: a trailing blank, or a cell holding only
  an empty paragraph, no longer collapses to its margins and stored minimum, and cell content after
  the blank no longer moves once the cache exists. Default documents keep their 16 pt step; the
  empty paragraph's space-after and the raw-vs-half spacing unit stay with #415, and no native
  geometry value is introduced ([#422](https://github.com/STAIxBWLB/hwp-cli/issues/422)).

- Synthesized body line layout now paginates in the body box the renderer draws: the cache
  subtracts the header and footer bands as well as the top and bottom margins, from the same
  `lineseg::body_box` sums `layout_document_pages` uses, so a synthesized line can no longer start
  inside a band (with both bands zero the body box is unchanged). PAGE_DEF (record `0x49`) carries
  `margin_header` and `margin_footer` beside the top and bottom margins
  (한글문서파일형식 5.0 §4.3.10.1.1), and every local genuine document agrees: 16 files, 16
  sections, all with nonzero bands and 956 body line segments, none reaching below the banded box.
  A page reset still reserves the line's own block (`line_height`, the block a genuine saved cache
  records for it); the fallback planner's 1.2 + 0.4 x size block remains a known gap, because no
  local genuine sample breaks a paragraph at the body bottom, so neither block is established from
  bytes and no rule was changed to match either one. No native geometry value is introduced and no
  Hancom behavior is claimed ([#423](https://github.com/STAIxBWLB/hwp-cli/issues/423)).

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/hwp-cli/actions/runs/42948723524
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [1.5.0]

**Compatibility**

- Reading an HWP 5.0 file now takes numbered-paragraph levels zero-based, as genuine
  Hangul-saved files store them. A numbered item at the second level or deeper in an HWP 5.0
  input therefore reports one level deeper than in 1.4.0 (JSON, Markdown markers, HWPX
  conversion) and draws that level's marker; the 1.4.0 value was off by one. Schema shapes are
  unchanged ([#472](https://github.com/STAIxBWLB/hwp-cli/issues/472)).
- One existing operation combination is narrowed: a run-addressed `set_format` that follows a
  text-length change to the same paragraph in one `--ops`/`hwp_edit` batch (`replace`, or the
  new `set_indent_level`) is refused with nothing written, instead of restyling shifted
  characters ([#420](https://github.com/STAIxBWLB/hwp-cli/issues/420)).
- Schemas: `form-discovery-v1`, `form-binding-plan-v1`, `form-binding-preview-v1`,
  `form-binding-receipt-v1`, `original-form-certification-plan-v1` and
  `original-form-address-map-v1` are new; `edit-ops-v1` adds `apply_form_bindings`,
  `set_break_before`, `set_indent_level` and `keep_together` (always refused);
  `certification-policy-v1` and `certification-report-v1` add the optional `original_form`
  sections; `edit-report-v1` clarifies a field description. Documents valid against the
  previous versions stay valid. `hwp slots` gains `--occurrences`; no CLI flag or MCP argument
  was removed.

**Added**

- The bundled skill and bilingual integration guide now link one original-form workflow:
  native extraction, reviewed binding/repetition, idempotent style/pagination and per-artifact
  certification. An exported versioned capability record carries complete source-bound P0
  example inputs, measured CLI/MCP results and explicit limits. The recorded native-backend
  result remains separate from person-run Hancom open/export evidence
  ([#421](https://github.com/STAIxBWLB/hwp-cli/issues/421)).

- `hwp slots --forms --json --occurrences` and MCP `hwp_slots` expose individual,
  source-bound form targets. The exclusive `apply_form_bindings` edit op and matching
  MCP object apply reviewed literal bindings, explicit profile copies and checked integer
  totals through existing clone/splice primitives. Plans bind exact source bytes and IR
  identity; stale, overlapping, unsupported or over-budget targets refuse before publication.
  Native output, a content-free receipt and an optional local preview publish atomically.
  Output paths cannot alias the native source or a file-backed `--ops` request.
  Applied piece counts include clones as well as text changes; native write/verify refusals
  retain content-free cause classes and matching repair steps. Staging I/O refusals name the
  failed phase and a repair step without exposing paths or values.
  Same-format HWP/HWPX workflows preserve untouched form structure and formatting; dry-run
  verifies a staged native candidate. Captions, raw/rich targets and native named fields
  are inventoried but not bindable. Render, font and Hancom proof remain separate
  ([#418](https://github.com/STAIxBWLB/hwp-cli/issues/418)).

- `hwp edit --ops` and `hwp_edit` accept three form-pagination ops
  ([#420](https://github.com/STAIxBWLB/hwp-cli/issues/420)). `set_break_before` (`on` or
  `off`) sets the page-break-before bit of one body paragraph (HWP5 paragraph-header break type,
  HWPX `pageBreak`) and refuses a table-cell paragraph or a section's first paragraph, the only
  placements no genuine Hangul-saved file shows. `set_indent_level` (`level` 0 to 7, `step`,
  optional `hanging`) removes only a paragraph's leading blanks (also those after invisible leading controls such as
  a section's first paragraph opens with, which stay) and sets its left margin and hanging
  indent on the paragraph shape; the first remaining character keeps its character shape.
  A paragraph carrying HWP range tags (highlight, proofreading marks) is refused when blanks
  would be removed, since their offsets are not rebased (#470). A second run changes nothing,
  appends no shape and keeps the native line layout.
  `keep_together` (keep with next, keep lines, shape break-before) is always refused before
  anything is written: none of about 13,000 paragraph shapes in 902 genuine files sets those
  bits, so their encoding is unverified (`docs/design/07-hangul-compat-rules.md`, J1 to J3).
  Repeated requests succeed with `pieces_touched` 0. Because line caches are page-relative, a
  page-break change also drops the stored line layout of the paragraph and of those after it
  up to the next break, and the native HWP5 cache synthesis now restarts its cursor at an
  explicit page break as genuine Hangul-saved caches do (`v_pos` 0 plus the paragraph's own
  space-before, no page-start flag). A `set_format` run address that follows a text-length
  change in the same batch (a stripping `set_indent_level`, a `replace`) is refused with nothing
  written, naming the ordering remedy. Bilingual manual and bundled-skill recipes are included.
- `hwp certify` and MCP `hwp_certify` accept an optional `document.original_form` policy
  section ([#419](https://github.com/STAIxBWLB/hwp-cli/issues/419)). It checks the delivered
  artifact against a local `original-form-certification-plan-v1` plan: expected cell values by
  table/row/column, required form-start anchors (present, unique, opening a page), the table
  grid, and explicit allowances for repeated profile tables and changed year labels. Clipped
  rows, incomplete cell fragmentation and form-start placement are read from the same isolated
  layout the certification render uses, never inferred from text length. Without a pinned font
  environment the check is limited and names `pinned_font_environment`, and the overall
  result is at most `partial`. `checks.original_form` carries plan IDs, cause codes and
  next-step codes only; an opt-in `original-form/address-map.json` locates findings by address,
  never by text, and `address_map_published` says whether it was written. A font substitution
  is a finding only when the policy forbids substitution; an unusable plan is refused with one
  content-free cause class (unreadable, not JSON, contract, bounds, IDs). Policy and report
  schemas gain the optional sections; reports without them
  keep their shape. Clipped expected-cell text fails even when its cell border is drawn, and a
  table-bearing body paragraph before a page-start anchor counts as preceding content. Results
  are local renderer evidence, not Hancom parity.

**Fixed**

- HWP5 numbered paragraph shapes whose raw level bits are 7 now retain their exact
  bytes on read/write when the stored encoding already decodes to the semantic level.
  This preserves a representable but unobserved case rather than inventing a new Hangul
  encoding. The existing official-numbering override still preserves its untouched tail,
  while edited and grafted levels normalize as before
  ([#478](https://github.com/STAIxBWLB/hwp-cli/issues/478)).

- An ordered list written to HWP 5.0 (by `insert_blocks` into an HWP document, `hwp convert`
  from HWPX, or `compose` to `.hwp`) now stores its level zero-based in the paragraph shape,
  as genuine Hangul-saved files do, so level 0 draws "1." instead of the Hangul-syllable
  "가." of the next level. `compose` of an ordered list to `.hwp` no longer refuses at
  semantic verification. Reading an HWP 5.0 file now takes numbered-paragraph levels
  zero-based for every document, so genuine Hangul files and hwp-cli's own output reread at
  the right level and draw that level's marker; `indent_para`/`outdent_para` on an HWP list
  item keep the stored encoding. HWPX output and bullets are unchanged; Hancom display still
  needs a person-run open check ([#472](https://github.com/STAIxBWLB/hwp-cli/issues/472)).

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/hwp-cli/actions/runs/42712938541
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [1.4.0]

**Compatibility**

- One change narrows an existing operation that the 1.0 SemVer scope covers: an addressed
  `insert_para` (CLI `--ops` and MCP `hwp_edit`) now refuses `before` on a section's first
  paragraph, the one that holds the section definition, instead of writing a document whose page
  setup moved to the second paragraph. Insert after it instead
  ([#428](https://github.com/STAIxBWLB/hwp-cli/issues/428)).
- Outputs that the filesystem resolves to one file under different spellings (`..`, letter
  case, Unicode normalization, hard links) are now refused before anything is published, instead
  of one output silently replacing another ([#417](https://github.com/STAIxBWLB/hwp-cli/issues/417)).
- Schemas: `styles-v1` and `range-extraction-v1` are new; `edit-ops-v1` adds the `create_style`,
  `update_style`, `apply_style` and `insert_blocks` operations; `edit-report-v1` adds the optional
  `missing_style` and `changed_total` fields and clarifies field descriptions. Documents valid
  against the previous versions stay valid. No CLI flag or MCP argument was removed.

**Added**

- `hwp_edit` exposes `create_style`, `update_style` and `apply_style` arrays using the
  same closed property/address vocabulary as `hwp edit --ops`. Named-style requests run
  in create/update/apply order; direct formatting stays unless `clear_direct` is explicit.
  Bilingual manual and bundled-skill recipes cover listing, restyling and supplied-policy
  native certification. Repeated apply/update outputs are byte-stable in both native formats;
  duplicate creation keeps its atomic refusal contract
  ([#427](https://github.com/STAIxBWLB/hwp-cli/issues/427)).

- `hwp edit --ops` accepts `insert_blocks` for DocumentSpec v1 paragraphs, text/line-break
  runs, named lists, page/column breaks, tables, images, fields and equations in body or
  table-cell lists. Existing target
  paragraph styles take precedence; missing styles use component definitions under the
  default `create` policy or refuse under `refuse`. Applied outcomes report the selected
  policy in `missing_style`, keeping the failure-only `reason` null.
  Missing styles/lists, stale addresses, section breaks and unreadable or out-of-root image
  assets refuse before publication. Both addressed paragraph insertion operations refuse insertion before a section
  setup paragraph; insert after it instead. HWP list insertion refuses markers/starts outside
  the existing writer's default record and used decimal levels that its format selectors cannot
  retain. HWP output also refuses ordered-definition additions when non-HWP5 inputs have the
  official eight-level contract but no raw numbering records, preserving their existing
  numbering. Text and bullet insertion keep that contract. HWPX preserves authored numbering.
  Inserted tables, images and fields get object identities that collide with nothing in the
  target: placement-table z-orders, field instance ids and, in the HWP writer, picture
  instance ids, which now start past the ids a re-read document already holds. Ids held in
  table, picture and shape captions count too. Geometry read from the document (page, margins,
  gutter, column gaps, cell width) is widened before it is combined, and an impossible layout
  is refused as an unknown width instead of panicking or wrapping. A target that already uses
  all 65,536 table object ids is refused with a named error instead of searching forever, and
  ids are
  looked up only when an inserted object needs one, so a text-only insert is accepted even by
  a target whose field ids or table z-orders are at their ceiling. The HWP writer's picture ids
  stay inside their range and skip ids the document holds; with the range used up it leaves
  the picture unwritten and reports it removed.
  Blocks are measured against the text column or table cell they land in: the rotated paper of
  a landscape page, one column of a multi-column section under the column definition in effect
  at the target paragraph (for `position: before`, the one preceding it, since the blocks land
  ahead of that paragraph's own column control), and, inside an existing table cell, the cell's width less its resolved side margins (a `0xffff`
  or all-zero cell margin takes the table's, then Hangul's default, through
  `hwp_model::Table::cell_margins`, which the renderer now calls too), and, inside an inserted
  table, the cell's column span less the default side margins. A table draws its borders from a bordered fill the target header supplies or gains.
  Image paths resolve beside the `--ops` file and are bound to the MCP sandbox roots; reading
  `--ops` from stdin has no directory, so image blocks are refused there. An image the target
  already stores byte for byte is shared instead of stored twice, and one whose name the
  target's resolver would send to other bytes (a manifest entry for another file, or a
  same-named file under a folder, compared the way the most permissive writer does, ignoring
  ASCII case) is renamed so it still resolves to its own. Equations insert
  into HWPX only because the HWP writer drops them. Compilation no longer clones the whole
  target per operation.
  The edit report lists what was inserted: one creation pair for every segment `hwp cat
  --segments v2` publishes inside the inserted paragraphs (paragraph, run, and for tables and
  images the table, cell and image ids), so a run id feeds `set_format` in the next call. A
  report is cut to the schema's 10,000-pair cap in document order, and an op that produced more
  carries `changed_total` with the real count (one 100 x 50 table publishes 15,002 segments);
  the omitted ids are still the ones `hwp cat` shows.
  `hwp_edit` takes the same operation as an `insert_blocks` array plus a `base_dir` directory,
  checked against the `--root` sandbox, that image paths resolve against; without it image
  blocks are refused
  ([#428](https://github.com/STAIxBWLB/hwp-cli/issues/428)).

- `hwp edit --ops` accepts `update_style` for named paragraph styles. Changed character and
  paragraph shapes receive fresh IDs, preserving unrelated users and direct formatting even
  when existing definitions have identical values. Inheriting users in modeled body, cell and
  caption/control lists follow independently. Affected users in raw-record-backed or
  non-regenerable captured-XML objects refuse atomically with an affected count and bounded
  model locations plus addressable ancestor IDs. Dangling-reference refusals identify the
  owning paragraph or header definition and explain the append-alias risk and repair step.
  Unchanged requests retain model caches; HWP no-ops preserve original bytes, while generated
  HWPX fixtures are byte-stable on repetition
  ([#427](https://github.com/STAIxBWLB/hwp-cli/issues/427)).
- `hwp edit --ops` accepts `create_style` (copy a named or numbered base and override
  character/paragraph properties) and paragraph-addressed `apply_style` (name or number).
  Both operations support paragraph-kind styles only; character-style editing is refused with
  an actionable message and remains a follow-up after HWPX style-type support (PR #442).
  Creation preserves existing shared shape definitions; application preserves direct paragraph
  and run formatting independently unless `clear_direct` is true. Empty character runs use
  the HWPX writer's effective shape 0, following the target only when 0 was inherited.
  Duplicate/unknown styles,
  unknown style kinds, stale addresses and HWP style numbers above 255 are refused before
  output publication
  ([#427](https://github.com/STAIxBWLB/hwp-cli/issues/427)).
- `hwp split --from <anchor> [--to <anchor>] [--end-exclusive] [--source-sha256 <hex>]
  [--range-report <file>]` and the matching `hwp_split` arguments extract one typed range instead
  of splitting by section or page. An anchor is `heading:<text>` (a top-level body paragraph whose
  own text equals it, trimmed, exactly as `hwp cat` prints it: a tab is a tab, a line break a
  line break and a non-breaking space a space, and the text of a table or other object inside
  the paragraph is not part of it), `bookmark:<name>` or `at:<section>.<paragraph>`. The range is a run of
  top-level body paragraphs of one section, so a table is taken whole and never cut. The fragment
  keeps the section setup and the whole header. Its binaries come from one closure pass over the
  built fragment: a binary is dropped only when nothing in the fragment (pictures, captions,
  carried header and footer, raw-preserved objects, the package parts copied back verbatim)
  provably uses it. A picture's item id resolves through the package manifest, so an id that
  differs from its file name still finds its stream. When the fragment holds a reference the
  tool cannot read, such as a border-fill image fill, a bullet that may be an image bullet, a
  raw HWP5 shape, OLE or video record, a Parameter Set that may name a binary, or a carried
  part that is not readable XML, every binary is kept and the report lists the sites. The set
  of places the HWP 5.0 specification lets name a binary is enumerated in the code and pinned
  by a test.
  `--range-report` publishes `hwp-range-extraction-v1` (source hash, fragment hash,
  source-to-output paragraph and table addresses, kept, kept-unverified, excluded and
  dropped-by-format binaries, unverified sites) in the same transaction as the fragment, and
  `hwp_split` returns it inline. The report is content-free: it names each anchor by kind and
  by the address it resolved to, never by its text, and `kept` / `kept-unverified` list only
  binaries the published file holds (HWP5 writes just the binaries its BIN_DATA table names, so
  the others are listed as dropped by the format). Equations are covered too: the XML an
  equation keeps for its size, position and caption (a caption may hold a picture) is read for
  binary references, as is every other raw field. Every IR field that holds raw bytes, raw XML
  or opaque records is classified in `VERBATIM_FIELDS` as scanned or as unable to name a
  binary, with a reason, and a test fails when the model gains a raw field that is not
  classified. Retained settings/version XML is scanned too; unreadable XML, truncated raw
  reference records (including header extras) and unknown record tags keep unproven streams
  as unverified rather than treating unreadable content as reference-free.
  `--range-report` and `--loss-report` may not
  name the same file, and neither may name a fragment, however the path is spelled (`..`
  segments through a directory that does not exist yet, and on a volume that ignores case, a
  different case; the volume is asked, not assumed). Spellings the volume folds that a name
  comparison cannot model, such as the two Unicode normalizations of a Korean name on APFS, are
  caught when the outputs are published: before each file replaces what its path reaches, the
  file's own identity (device and inode, or volume serial and file index on Windows) is
  compared with the files already published in the same set, and a match refuses the whole
  set and restores the earlier files. The source
  hash is taken before and after parsing; differing hashes refuse the run. Keep the source
  stable: path-based readers cannot detect an A-B-A replacement during parsing. The fragment
  carries the section's page, column, header, footer, page-number and new-number controls. When
  the range starts after the section's first paragraph, a hide or odd/even adjust control on
  that paragraph acts on its own source page and is not carried; a range that starts at the
  first paragraph takes it whole. A mismatching `--source-sha256`, a missing or ambiguous
  anchor, a range across sections, a reversed or empty range and a picture whose binary the
  source lacks are each refused before anything is written (the last names the missing stream
  and says to restore it in the source package or pick a range that does not use it), and so is
  a report whose name looks like a fragment of the run (it would be deleted as a stale
  fragment). Tested against every
  form of the generated P0 form set, from HWPX and from its HWP5 conversion
  ([#417](https://github.com/STAIxBWLB/hwp-cli/issues/417)).
- `hwp styles <file> [--format text|json]` and the MCP tool `hwp_styles` list a document's named
  styles with their resolved character and paragraph attributes and `used_by`, the `para`
  segment ids that `hwp cat --with-segments --segments v2` publishes. The JSON form is the new
  `hwp-styles-v1` contract (`schemas/styles-v1.schema.json`), whose `attrs` reuse the segment
  envelope's `style` level. `kind` is `null` when the document does not state it
  ([#427](https://github.com/STAIxBWLB/hwp-cli/issues/427)).

- A reproducible owner-authored original-form fixture set and layered test contract cover
  repeated labels, merged/signature cells, four profile tables and retained/outside images.
  Shared helpers compare expected cells, grid/width/style/resource projections, relative anchors
  and observed font identities; corruption self-checks exercise their failure boundaries.
  Semantic control atoms distinguish character/inline controls and preserve extended-control
  codes, IDs and anchor indices. Invalid tab references, including index 0, and incomplete font
  resolution collections are rejected rather than accepted as equal observations.
  Named-style references are validated and compared by resolved names; formatting runs after
  interior paragraph-break controls remain in the WCHAR-bounded style projection. Table styles
  include semantic page-break policy. Anchor collection requires document-derived table IDs to
  match observed table rows, with at least one row per expected table; relative geometry remains
  font-environment evidence. Retained-image checks resolve the authored table identity and cell,
  rejecting an identical image moved to the same coordinates in another table. These bounded
  checks do not prove complete table-fragment rendering or Hancom pagination.
  This adds regression evidence and a bilingual design contract, not production extraction,
  binding or native-open certification ([#416](https://github.com/STAIxBWLB/hwp-cli/issues/416)).

**Changed**

- CI publishes a stable `ci-ok` gate for every PR, including lightweight docs/formula changes.
  Bundled skill and corpus Markdown always run full gates. The aggregate rejects failed,
  cancelled or unexpectedly skipped jobs; releases require it,
  and formula PR auto-merge waits for its successful exact-head CI. GitHub's clean-status
  auto-merge refusal uses a checked head-matched merge only after a fresh clean/mergeable proof
  ([#412](https://github.com/STAIxBWLB/hwp-cli/issues/412)).
- CI no longer depends on package and font hosts for a pull request to go green. The Poppler and
  `fonts-nanum` installs go through `scripts/ci-apt-install.sh`, which installs from `.deb` files
  cached per runner image with downloads forbidden and falls back to the bounded mirror install;
  the structured-corpus and PDF-parity fonts are cached and re-verified against their manifest
  SHA-256 before use, and their downloads retry within a stated time budget (a retry window plus
  one last attempt per file) that the step limits are checked to cover. The pinned Poppler version
  is still asserted after installation, and fonts stay glyf TTFs (`fonts-nanum`). The long
  `slot_fill_agreement` test directory names that hit Windows `os error 206` are replaced by short
  unique ones ([#412](https://github.com/STAIxBWLB/hwp-cli/issues/412)).
- Release binaries are built with the toolchain CI tests on (new `rust-toolchain.toml`, 1.93.0)
  and `--locked`, with `cargo-zigbuild` 0.23.4 and zig 0.16.0 pinned. The release `verify-ci`
  gate now waits (up to 45 minutes) for a tag commit's still-running CI instead of failing, and
  every release archive and checksum file carries a build provenance attestation
  (`gh attestation verify <asset> -R STAIxBWLB/hwp-cli`)
  ([#412](https://github.com/STAIxBWLB/hwp-cli/issues/412)).
- Added a `cargo-deny` dependency policy (`deny.toml`: advisories, bans, licenses, sources) in
  `.github/workflows/deny.yml`. It runs weekly, when `Cargo.lock` or `deny.toml` changes on
  main, and as a required prerequisite of the release workflow; it is not a pull request check.
  Dependabot now opens weekly grouped cargo update PRs
  ([#412](https://github.com/STAIxBWLB/hwp-cli/issues/412)).

- Update the archive/Markdown/crypto dependency chain to fixed versions: zip 9.1.2,
  pulldown-cmark 0.13.6, ctutils 0.4.8 and the patched zstd stack. The YAML dependency now
  uses the maintained serde_norway fork under the existing serde_yaml crate alias.
  ZIP entry-name failures propagate through the existing archive error path. Two advisory-specific
  font-crate maintenance exceptions were accepted by the owner on 2026-11-08; the font
  shaping/parser implementation is unchanged ([#412](https://github.com/STAIxBWLB/hwp-cli/issues/412)).

**Fixed**

- Merge resolves each later input's modeled `BinRef::ItemRef` picture references in that
  input, including unlisted and multi-component suffix spellings, instead of letting a
  missing id bind to another input's image. Carrier names avoid existing stream names and
  the first manifest's ids/hrefs; the first reference namespace stays unchanged during grafting,
  and its declared missing targets stay missing. Canonical HWP5 carriers use the existing storage-id remint path, with shared extensions
  and source orphan names checked together. Missing images produce `BinaryAssetRemoved`
  in permissive native output; `--strict` refuses before publication
  ([#460](https://github.com/STAIxBWLB/hwp-cli/issues/460)).

- HWP5 range and `--pages` fragments recompute the section-list last-paragraph marker after
  selection, so exactly the new final paragraph carries nchars bit31 (compatibility rule B4).
  An end-exclusive range whose two anchors resolve to the same paragraph now reports an empty
  range and advises removing `--end-exclusive` or choosing a later end anchor; genuinely
  reversed ranges keep their own cause and remedies
  ([#417](https://github.com/STAIxBWLB/hwp-cli/issues/417)).

- `hwp merge` keeps the pictures of later HWPX inputs pointing at their own images. A picture
  names its image by manifest id, and the merged document carries only the first input's
  manifest, so a later input that reused an id such as `image1` for a different file used to
  resolve to the first input's image. Each later input's ids are now resolved through that
  input's own manifest while its streams are grafted, which also keeps an id working after its
  stream was renamed on a name collision. A shape's caption is remapped too: its pictures
  follow their own input's manifest, and its paragraphs get the same paragraph, character and
  style offsets as every other paragraph, where they used to keep the ids of the input they
  came from. Resolving a picture's id now consults the package
  manifest first, so an id that differs from its file name (`id="logo"`,
  `href="BinData/p1.png"`) finds its image, where `hwp convert` used to drop it as a removed
  binary asset, both to HWPX and to HWP5 (the HWP5 writer used its own resolver, which ignored
  the manifest and matched by substring; it now follows the manifest and an id the manifest
  lists never falls back to a same-named file of another item)
  ([#417](https://github.com/STAIxBWLB/hwp-cli/issues/417)).
- The HWPX reader now reads `hh:style@type` (`PARA`/`CHAR`) into the style kind that HWP5 stores in
  the low bits of `STYLE.attr`, and the HWPX writer writes `CHAR` back for a character style
  instead of always `PARA`. Character styles such as `쪽 번호` therefore survive an HWPX to HWPX
  round trip, and `hwp styles` reports a `kind` for HWPX documents too. A style whose `type` is
  absent or not `PARA`/`CHAR` is reported as `null` (unknown), not as a paragraph style, and is
  written back without a `type` (gap GE-13,
  [#427](https://github.com/STAIxBWLB/hwp-cli/issues/427)).

- HWPX edit verification compares stated character versus paragraph style kinds instead of
  erasing that distinction, so a CHAR-to-PARA substitution fails semantic verification
  ([#427](https://github.com/STAIxBWLB/hwp-cli/issues/427)).
- For HWPX/Markdown/JSON synthesis, floating-table body anchors now follow the renderer's
  fragment planner and resolved first-line page boundaries; explicit page breaks reset the body
  cursor while retaining prior space-before. Native HWP5 sources keep the base cursor path,
  without the new fragment-anchor override or planner page-start bit, so native edits do not mix
  approximate anchors with restored genuine caches. The anchor prepass follows B5 by omitting
  space-before for each section's first paragraph only. Cacheless body line advance follows
  declared spacing instead of a fixed 1.6x multiplier. Nonempty cacheless cells reuse the existing
  line metrics with render-only widths narrowed by left/right paragraph margins. Native nested
  caches keep base raw margin arithmetic, including sentinels, and no added body paragraph gaps.
  Stored cell minima and saved-cache row floors remain unchanged. Nested-cache preparation also
  covers table/picture captions and text-box lists. Remaining investigations are tracked in
  [#415](https://github.com/STAIxBWLB/hwp-cli/issues/415) and
  [#422](https://github.com/STAIxBWLB/hwp-cli/issues/422)-[#426](https://github.com/STAIxBWLB/hwp-cli/issues/426),
  including native width/height sentinel interpretation and multiline body bounds. Hancom Office
  verification remains pending ([#410](https://github.com/STAIxBWLB/hwp-cli/issues/410)).

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/hwp-cli/actions/runs/42548622674
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [1.3.1]

**Fixed**

- `hwp merge` to `.hwp` keeps genuine HWP5 paragraph shapes in either input order. Conversion
  defaults now apply to each non-HWP5 input before header references are shifted, preserving
  native zero border-fill values and old line spacing and resolving converted border fills
  against their own palette. Converted inputs with zero or one border fill receive the missing
  canonical no-border entries before grafting ([#390](https://github.com/STAIxBWLB/hwp-cli/issues/390)).
- `hwp merge` to `.hwp` assigns distinct nonzero paragraph instance IDs when inputs already share
  IDs. The first occurrence keeps its ID; later duplicates and zeros receive unused IDs across
  sections and nested record trees, including raw-backed text boxes. Unmerged HWP5 round trips
  keep their original IDs ([#393](https://github.com/STAIxBWLB/hwp-cli/issues/393)).
- Part fills with hyperlinks or notes into `.hwp` retain their control content and pass semantic
  verification. Generated note list headers are now materialized independently of picture
  synthesis ([#391](https://github.com/STAIxBWLB/hwp-cli/issues/391)).
- Cross-format part fills first convert the unedited template with strict preservation checks,
  then verify edits against that target-format baseline. Conversion or editing failure leaves
  the destination unchanged. The outer snapshot follows the source format's native container
  limit. Nested private transactions use extended-length paths on Windows
  ([#392](https://github.com/STAIxBWLB/hwp-cli/issues/392)).
- `hwp slots --forms` no longer lists an inline label whose value text is only placeholder(s)
  (`목표: {{최종목표}}`). The placeholder is already listed as its own field, and a fill defers
  such a label to it, so a caller that sent a value for every scanned field always got those
  labels back as `unmatched` (counts 0) with a warning. A label with text of its own next to a
  slot (`전략: 올해 {{추진전략}} 중심`) is still listed, and so is a same-key sighting
  (`담당자: {{담당자}}`), which merges into one field. Labels also stay available when
  all slot names normalize to empty form keys (`성명: {{()}}`)
  ([#385](https://github.com/STAIxBWLB/hwp-cli/issues/385)).

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/hwp-cli/actions/runs/36309366056
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [1.3.0]

**Compatibility**

- One change narrows a surface the 1.0 SemVer scope covers (CLI, MCP tool arguments, schemas):
  MCP `hwp_edit` refuses a text selector together with `address` (below). Everything else is a
  fix, and no schema in `schemas/` changed bytes. Written files change where they were wrong, for
  example: `hwp merge` to `.hwp` writes every numbering and bullet definition it references and
  the HWP5 paragraph invariants of an `.hwpx` input's paragraphs; a new paragraph id in `.hwp`
  output no longer repeats one in use; numbered lists imported from markdown or HTML draw
  Hancom's default ladder in `.hwpx`; and `.docx` numbers Hangul levels `가`/`ㄱ` instead of
  `일`/`이`/`삼`. Part fills that were refused now publish: an anchor in a section's first
  paragraph, and a part from a `.hwp` template into `.hwp` (except a numbered list starting past
  1).
- MCP `hwp_edit` now refuses a text selector (`pattern`, `anchor` or `matching`) together with
  `address` on `set_format`, `set_align`, `insert_para`, `delete_para` and `set_para`, as
  `hwp edit --ops` already does, with the ops channel's error; the published input schema states
  the rule as a `oneOf`. This narrows an MCP argument combination in a minor release, a
  deliberate one-time exception to the SemVer policy in the README (owner decision). Migrate by
  sending `address` alone ([#350](https://github.com/STAIxBWLB/hwp-cli/issues/350)).

**Fixed**

- Numbering and bullet definitions an edit adds to a document read from `.hwp` are now written
  to `.hwp` output. The HWP5 writer wrote only the definitions the source file already had, so
  `hwp fill` with a part from a `.hwp` template into `.hwp` always failed its output
  verification, and `hwp merge` into `.hwp` silently wrote a paragraph shape pointing at a
  numbering definition that did not exist. A definition past the source's own gets the default
  record a document made from markdown gets. A part whose numbered list starts at a number
  other than 1 is still refused for `.hwp` output, because that record counts from 1; `.hwpx`
  keeps the start. `hwp merge` no longer attaches an `.hwp` input's numbering or bullet records
  to another input's definitions; an `.hwp` input merged after an `.hwpx` one gets the default
  records for its own definitions instead ([#377](https://github.com/STAIxBWLB/hwp-cli/issues/377)).
- `hwp fill` with a part (`--set name=@part.md`, `--data` `"parts"`, MCP `hwp_fill` `parts`) now
  fills an anchor in a section's first paragraph. That paragraph holds the section definition,
  which the fill replaced along with the anchor, so the output verification refused to publish.
  The fill now carries the section's own controls (section and column definitions, page
  numbering, header and footer) onto the part's first paragraph, and the output keeps the
  template's page settings
  ([#376](https://github.com/STAIxBWLB/hwp-cli/issues/376)).
- `hwp merge` to `.hwp` with an `.hwp` first input and an `.hwpx` input wrote a file Hancom
  Office refuses as corrupt. The merge kept the first input's non-synthesis write, which skips
  the HWP5 paragraph invariants the `.hwpx` input's paragraphs lack (the paragraph terminator,
  the last-paragraph flag, the section-break bits and instance ids). A merge with any non-HWP5
  input now writes through the structural path, which leaves the `.hwp` input's own paragraph
  shapes as they are; an HWP5-only merge is unchanged. A paragraph id the HWP5 writer assigns
  now skips the ids a document already has; a merge with an hwp-cli-made `.hwp` input, and a
  part filled into an hwp-cli `.hwp` template, gave new paragraphs ids already in use
  ([#381](https://github.com/STAIxBWLB/hwp-cli/issues/381)).
- A numbered list imported from markdown or HTML (`hwp new --from`, a `hwp fill` part, MCP
  `hwp_new`) now shows its numbers in Hancom Office in `.hwpx` output. Its numbering definition
  had empty level templates, which Hancom draws as nothing; `.hwp` output was unaffected. Every
  level now takes Hancom's default ladder, the one `.hwp` output already draws: `1.`, `가.`,
  `1)`, `가)`, `(1)`, `(가)`, `①`, and a plain number at the eighth level. Nested lists in
  `hwp render`, PDF and `.docx` output follow the same ladder (they fell back to `1.1.` or `1.`
  before). `.docx` output now numbers a Hangul-syllable level `가, 나, 다` (OOXML `ganada`, also
  for a circled one, which OOXML lacks) and a jamo level `ㄱ, ㄴ, ㄷ` (`chosung`); it wrote the
  Sino-Korean numerals `일, 이, 삼` before, which the official profiles' lists also showed
  ([#382](https://github.com/STAIxBWLB/hwp-cli/issues/382)).

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/hwp-cli/actions/runs/36290021596
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [1.2.0]

**Compatibility**

- Most changes to the surfaces the 1.0 SemVer scope covers (CLI, MCP tool arguments, schemas)
  are additive or loosenings. Three narrow behavior on purpose, to stop silent corruption:
  - An `--ops` or MCP `hwp_edit` batch in which an op with no address, or a table change before
    a label edit, moves a later op's target is refused. Put the other op after the addressed and
    label ones, or split the edit ([#358](https://github.com/STAIxBWLB/hwp-cli/issues/358)).
  - `hwp fill` inserts values literally, so a value spelling `{{name}}` is no longer filled
    again. To chain one slot into another, run a second fill
    ([#362](https://github.com/STAIxBWLB/hwp-cli/issues/362)).
  - MCP `hwp_fill` with `parts` treats every `values` entry as literal text. Pass part files
    through `parts`.

  Six schemas changed bytes, so their pinned hashes moved: `template-spec-v1`, `edit-report-v1`,
  `certification-report-v1`, `render-report-v1`, `render-layout-v1` and `segment-envelope-v2`.
  Every document that validated before still validates, except a TemplateSpec binding name that
  holds a C1 control or only whitespace, and two placeholder bindings whose names trim to one
  slot (below).
- `template-spec-v1.schema.json` changed its bytes, so its pinned hash moved
  (`f9285b9e39d7983382357a5c9b255a8d6c43687e240a936c6ed7cae27122bc19`). A binding `name` now also
  excludes C1 control characters and must hold a non-space character, which the validator
  already enforced (C1) or which never matched a slot (whitespace only). The validator reports a
  whitespace-only name as `invalid_target`, and two placeholder bindings whose names trim to one
  slot as `duplicate_target` ([#362](https://github.com/STAIxBWLB/hwp-cli/issues/362)).
- `hwp slots` (and MCP `hwp_slots`) lists more slots: a name may now hold spaces and punctuation
  (`{{성 명}}`, `{{사업명(국문)}}`, `{{기간: 시작}}`), and a slot after a stray `{{`
  (`{{ {{이름}}`) is listed. These were not reported before, and `hwp fill` fills them now
  ([#362](https://github.com/STAIxBWLB/hwp-cli/issues/362)).
- A failed op's `reason` in `edit-report-v1` (`hwp edit --report` and `--dry-run`, and the MCP
  `hwp_edit` report and response `ops`) is now a fixed, content-free label, usually
  `<op>: <cause>` such as `replace: no match`, instead of a copy of the request. An op whose miss
  preflight already reported keeps its fixed notice. The schema's shape is unchanged; only the
  `reason` description changed, which moves the hash for consumers that pin it. The label's
  wording is not covered by SemVer beyond being a string, so match on `op` and `status`, not on
  it.
- In the same report, a `style_tables` or `set_table_placement` whose result is already in effect
  is now `applied` with `pieces_touched` 0 instead of `failed` (below). The `pieces_touched`
  description says so, which moves the hash again; the shape is unchanged.
- An `--ops` or MCP `hwp_edit` batch that puts an op with no address before an addressed op
  whose path it changes is now refused. So is a `set_cell_by_label` after an op that adds or
  removes a table (a `set_cell` that rewrites a cell holding one included), moves a paragraph
  holding one, or changes any table's rows, columns or merges, and a `--set-cell-by-label` after a
  cell write (`--set-cell` or an earlier label edit) that dropped a nested table (#358, below).
  The checks are conservative: a change after the addressed paragraph in the same list, or to a
  table other than the form, is refused too, although such a batch used to apply correctly. Put
  the other op after the addressed and label ones, give an op with no address an address (this
  only answers the first check), or split the edit in two. MCP `hwp_edit` applies op kinds in a
  fixed order, so there the remedy is two calls.
- The bytes of `certification-report-v1.schema.json` and `render-report-v1.schema.json` changed,
  for consumers that pin schema hashes. `render-report-v1` changed in descriptions only;
  `certification-report-v1` only loosens (new codes, higher or removed maxima), so every report
  that validated before still validates.

- `render-layout-v1` and `segment-envelope-v2` changed in descriptions only, so their pinned
  hashes moved and everything that validated before still validates. The content of both
  artifacts changed, which the 1.0 SemVer scope does not cover: the layout artifact gains rows
  for the text of drawing objects, and the v2 envelope gains point `para` segments (below). Two
  published values also change instead of being added, and both were wrong before. In the layout
  artifact, a paragraph holding a text box used to report the text box's own characters as its
  `source_chars`, offsets into a different paragraph's string (on `report-tables.hwpx`, the
  paragraph holding its text box claimed `0..213`); it now claims none of them, which revises
  1.1.0's "every row published before is published unchanged". In the v2 envelope, a text-box
  paragraph that a table or block equation interrupts, and whose text after the block is longer
  than the paragraph's own start offset, used to get a `para` range read off the wrong buffer:
  it started at the paragraph's offset in the buffer before the block, so it covered only the
  tail of the text after the block. It is now a point at the start of its contribution. Markdown,
  the v1 envelope and rendered PNG, SVG and PDF bytes are byte-identical.

**Security**

- A failed op's `reason` no longer carries the request's own strings. It used to repeat a
  replace's pattern and replacement, an anchor, a field or bookmark name, or a url, although the
  schema promises a content-free report, one that may be written to a file or returned over MCP.
  The stderr summary, the abort message and the MCP response's `warnings` still name the request
  for the operator ([#348](https://github.com/STAIxBWLB/hwp-cli/issues/348)).
- MCP `hwp_fill` with `parts` passes `values` to the fill as literal text and `parts` as
  root-checked paths, instead of re-encoding both as `name=value` strings (which also cut a
  name holding `=` at the `=`). Upgrade if you run `hwp mcp` or `hwp serve` with `--root`.

**Added**

- Korean form fields, ported from [kordoc](https://github.com/chrisryugj/kordoc) (MIT, see
  `NOTICE`) so Maru can drop its `kordoc_lite` module
  ([#364](https://github.com/STAIxBWLB/hwp-cli/issues/364)):
  - `hwp slots --forms` (and MCP `hwp_slots` with `forms`) adds a `fields` array beside
    `placeholders`: every slot, label cell and inline `라벨: 값`, each with `key`, `label`,
    `source` (`placeholder`, `formLabel`, `inlineLabel`), `confidence` (1.0, 0.72, 0.64),
    `occurrences` and `required` (true for a key that is also a slot). The `slots` output without
    the flag is unchanged.
  - `hwp fill --forms` (and MCP `hwp_fill` with `forms`) fills slots and form fields from one
    `--data`/`--set` set of values in one pass (hwpx in, hwpx out). It fills the cell next to or
    below a label cell, the text after an inline label, `학년(  )반` blanks, `□동의` checkboxes
    (for a truthy value; a falsy one leaves the box and still counts as matched) and
    `(비고:   )` blanks. Keys match with spaces, colons and parentheses ignored; a key that
    normalizes to nothing is dropped with a warning. The `--json` report adds `unmatched`. `--allow-partial`
    works as for slots: without it an unmatched key fails, and with it a fill that matched nothing
    publishes the input unchanged.
  - As in kordoc, a non-empty value cell and the inline text after `라벨:` are overwritten. The
    inline text ends at a comma, semicolon, line end, the next `라벨:` on the line or 100
    characters, and at brackets that are not its own: the matching closer of a bracket the label
    sits in stays (`(한문:   )`), and so does a bracketed note that ends the value (`(서명/인)`,
    `홍길동 (대리)`); a bracket with text after it is content (`(주)제주한라`)
    ([#367](https://github.com/STAIxBWLB/hwp-cli/issues/367)). Each overwritten cell and inline text is named in the warnings. A cell that holds
    a field, picture or table is never written (kordoc never removed markup), and neither is a
    value cell whose requested slot, blank or checkbox a text edit fills: a slot and a label on
    one place fill it once, and when two keys reach one place the first keeps it, with a warning.
    Every edit is found on the unfilled text, so a value is inserted literally and never filled
    again, and a blank inline value keeps one space before the text that follows it, unless that
    is a closing bracket.
  - Each edit splices only the text it replaces, so the value keeps the char shape of that text,
    not of the label or colon. Inserted text follows the IR rules: CRLF and LF become line
    breaks, a tab the tab control. The path goes through the IR and writes hwpx the way
    `hwp edit` does, but re-serializes only the sections it changed; every other section and
    package entry is copied byte for byte.
  - The label finder of `hwp edit --set-cell-by-label` now shares its table walk with the form
    fill. Its own matching and target rules are unchanged.
  - Release archives and the claude.ai skill bundle now include `LICENSE-MIT`, `LICENSE-APACHE`
    and `NOTICE`, since the binary carries kordoc's MIT-licensed rules.

**Changed**

- `hwp render --layout-json` now records the text of drawing objects - text boxes, HWPX shapes
  and containers - and the tables, cells and bookmarks inside it, under the paths the segment
  envelope gives them: `[..., para, control, n]`, with `n` counted across all of the object's
  paragraph lists, a linked text box the renderer splits into columns included. Text an object
  carries that the renderer does not lay out (a text box whose geometry header is too short to
  place it, an object kind no layout arm draws) keeps one row per paragraph with a null `box`.
  The join with the envelope is now total in both directions with no exclusion: on
  `fixtures/samples/report-tables.hwpx` the artifact publishes 219 paragraphs, 126 cells and 10
  tables against the envelope's 219, 126 and 10 (182, 112 and 9 before), and the schema's `kind`
  description no longer names an excluded place (part of
  [#350](https://github.com/STAIxBWLB/hwp-cli/issues/350)).
- After a failed test step, `scripts/check.sh` labels the fixture-skip tally on its `check:
  FAILED` line `(partial)`, and the CI and release-readiness test steps do the same: `cargo test`
  stops at the first failing test binary, so that count is not the full tally. The `check: OK`
  line is unchanged ([#350](https://github.com/STAIxBWLB/hwp-cli/issues/350)).

**Fixed**

- `hwp fill --set name=@@text` now fills the literal `@text`, as the help says. The `@@` escape
  was kept as `@@` on every path. A `--set` name ends at the first `=`, so a name holding `=`
  goes through `--data` (help and SKILL say so).
- A `hwp edit` text replacement (`--replace`, the `replace` op and MCP `hwp_edit`) stored a tab
  in the replacement as a raw text character, which HWP files cannot hold, and kept a CR from a
  CRLF. The replacement text is now normalized the way markdown import stores it: a tab becomes
  the tab control, CRLF and LF a line break, and other control characters are dropped. The same
  rule applies to `hwp fill --forms` values ([#364](https://github.com/STAIxBWLB/hwp-cli/issues/364)).
- `hwp fill` now fills every slot `hwp slots` lists. Both commands, the MCP `hwp_slots` and
  `hwp_fill` tools, the `--data` table and part fills, part anchors and `hwp template` read a
  slot with one grammar (`hwp_model::slot_tokens`): `{{`, a name, `}}`. The name is any text
  without braces or control characters, the rule TemplateSpec bindings already accept, trimmed of
  surrounding whitespace. A padded `{{ 제목 }}` used to be listed as `제목` and then refused by
  `fill --set 제목=...`; it is now filled, split across runs or not, and the whole token is
  replaced. Requested names are trimmed the same way (`" 제목 "` fills `{{제목}}`) and counts stay
  under the name as given; two requested names that trim to one slot are accepted when their
  values are equal (each reports the slot's count, `replaced` counts the tokens once) and refused
  when they differ. The default fill and `hwp template` also match a name the XML escapes the way
  `hwp slots` reads it, entity and character references decoded, so `{{R&D 과제명}}` and a name
  written with `&#44032;` fill too ([#362](https://github.com/STAIxBWLB/hwp-cli/issues/362)).
- Fill values are literal on every path. The default fill, the `--data` table and part fills
  and `hwp template` replace each requested token of the original text once, in one pass, so a
  value that itself spells a slot (`a={{b}}`) is neither filled again by a later name nor, on the
  default path, reported as a slot left behind: that check rescans the output as `hwp slots`
  would and allows a requested slot only as often as the inserted values spell it, so a body
  slot the fill missed still fails the fill even when a count was credited elsewhere. On the part fill, anchors are found before any
  field is filled, so a field value spelling `{{anchor}}` is not spliced, and a part with no
  anchor is no longer imported ([#362](https://github.com/STAIxBWLB/hwp-cli/issues/362)).
- `hwp fill --allow-partial` (and MCP `hwp_fill` with `allow_partial`) now publishes when nothing
  matched, on the default path and on the `--data` table and part fills: the output is the input
  unchanged, and the `--json` report gives every count as 0. The table and part fills publish a
  private, size-bound snapshot of the input checked against the document they read; when the
  output extension names the other format they convert through `hwp convert`, and any output
  other than `.hwp` or `.hwpx` is refused, as on the writer path. Without the flag such a fill
  still fails and publishes nothing ([#362](https://github.com/STAIxBWLB/hwp-cli/issues/362)).
- A certification report could fail its own published schema in six ways
  ([#347](https://github.com/STAIxBWLB/hwp-cli/issues/347)). Four were schema gaps, now loosened:
  - Certification lays pages out through the same renderer as `hwp render`, but
    `certification-report-v1` never listed the three WMF issue codes
    (`wmf_parse_invalid_placeholder`, `wmf_unsupported_record_omitted`, `wmf_budget_exceeded`),
    the gap #284 closed in `render-report-v1`. They are now in the enum with their severity and
    stage.
  - `render.issues` was capped at 24 entries and `render.info` at one, below the 33 non-info and
    two info codes the renderer emits. Both arrays lose the count cap; a test validates one entry
    per renderer code.
  - The preservation section echoes every loss code a `preservation-report-v1` artifact carries,
    but its `loss_codes` object admitted 14 of the 19 codes: `document_metadata_superseded`,
    `document_package_passthrough_dropped`, `gso_object_id_renumbered`,
    `page_range_paragraph_rounded` and `section_border_fill_ref_unresolvable` were rejected. All
    19 are now admitted, and the test that mirrors them enumerates the model's variants instead
    of a hand-written list, so a new code cannot go missing again.
  - Each event's count is capped at 1,000,000, but the per-code sums and `loss_code_count`, which
    add events up exactly, carried the same 1,000,000 maximum: two events of 1,000,000 for one
    code made the report invalid. Both maxima are now 1,000,000,000, the most 1,000 events at the
    cap can add up to, and a test pins them to that bound.

  Two were counts with no emitter bound at all, because an HWP5 paragraph's text can hold millions
  of characters within the parse budget. Both keep the schema's 1,000,000 maximum, stay exact
  below it and now fail closed above it with `inspection_incomplete`, the code a presence rule
  already uses for an inspection it could not finish:
  - The package check's `issue_count` is the reader's warning count (one unpaired surrogate, or one
    field character with no control, is one warning). Above the maximum the package check fails
    with `inspection_incomplete` and an `issue_count` of 1.
  - The `unresolved_fields` rule's `observed_count` counts field-start characters. Above the
    maximum the rule fails with `inspection_incomplete` and an `observed_count` of 0.
- The `issues`/`info` descriptions in `certification-report-v1` and `render-report-v1` now say that
  one entry per code is an emitter guarantee, not something the schema enforces (`uniqueItems`
  compares whole entries) ([#350](https://github.com/STAIxBWLB/hwp-cli/issues/350)).
- Two test runs at the same time, for example `scripts/check.sh` in two worktrees, no longer
  collide: every test temp path now has a per-process name (the process id, or the nanosecond
  timestamp some sites already used), where 41 sites used a fixed name. Those 41 sites also
  remove what they wrote when the test passes; a failed test leaves its files for debugging.
  The special-file destination test uses a FIFO instead of a Unix socket, so a long `TMPDIR` no
  longer fails it on the socket path length limit
  ([#349](https://github.com/STAIxBWLB/hwp-cli/issues/349)).
- `scripts/hancom-regression.sh` could misread a matching case as missing when the machine was
  busy: its membership tests piped `printf` into `grep -q` under `pipefail`, and a SIGPIPE made
  a match read as a miss (the self-test's "right reason" case turned exit 3 into 1). The tests
  now let grep read all of its input, and the corpus-document pick no longer aborts the run under
  `set -e` ([#368](https://github.com/STAIxBWLB/hwp-cli/issues/368)).

- `--segments v2`: a text-box paragraph that a table or block equation interrupts is one point
  `para` segment at the start of its contribution. It used to get no segment at all or, when its
  text after the block was longer than its own start offset, a range read off the wrong buffer.
  A paragraph holding only an HWPX shape or container with no text (a `rect`, a `cont`) now gets
  the point segment a `gso ` drawing got in #285, so its geometry row resolves. The envelope and
  the renderer now decide which paragraphs always have a segment with one rule, mirrored in both
  crates and pinned by `segment_id_parity`
  ([#350](https://github.com/STAIxBWLB/hwp-cli/issues/350)).
- The edit report marked a successful no-op `failed`: a `style_tables` on tables that are already
  styled, or a `set_table_placement` to the placement a table already has, applied (stderr says
  it is already in effect, and the output is byte-stable) but reported `status: failed` with the
  notice meant for a `set_cell_by_label` label preflight could not resolve. Both now report
  `applied` with `pieces_touched` 0, on the CLI and MCP paths; the notice again only means a
  preflight miss ([#359](https://github.com/STAIxBWLB/hwp-cli/issues/359)).
- `hwp edit --ops` and MCP `hwp_edit` could edit a different paragraph or cell than the one an
  op named, and report success ([#358](https://github.com/STAIxBWLB/hwp-cli/issues/358)).
  Addresses and form labels are resolved against the document before the batch, and a structural
  op earlier in the batch moves what comes after it:
  - An addressed `insert_para` or `delete_para` shifted every later address in the same list by
    one, including those before it. A same-list `move_para` shifted none of the paragraphs
    between its ends, and a cross-list one shifted every address in both lists by one. None of
    them shifted the cell or text-box paragraphs below a body paragraph. A later address is now
    shifted exactly: only at or after the splice, at any depth.
  - An op with no address (a pattern, anchor or index form such as `delete_para` with
    `matching`, `insert_para` with `anchor` or `add_table`) was not tracked at all. A batch in
    which such an op adds or removes a paragraph, control or cell along a later addressed op's
    path is now refused before anything is written, with an error naming both ops. The same ops
    in the other order, or in lists the address does not pass through, still apply. An op that
    rewrites a cell's paragraphs without changing their number (`set_cell`) is not caught: the
    later address then names the new paragraph at the same position.
  - A `set_cell_by_label` wrote the table index, row and column preflight found, so an earlier
    op that moved a form above another, cloned or added a table ahead of it, inserted a row above
    its label, or rewrote a cell holding a nested table wrote the value into another form or
    another cell. A label edit after any op that adds or removes a table, moves a paragraph
    holding one, or changes a table's rows, columns or merges is now refused (on the flag channel,
    where only `--replace`, `--set-cell` and earlier label edits run first, after a cell write that
    dropped a table).
  - `move_para` into a cell or text box below its source, in the same list, panicked, and so did
    the reverse, a cell paragraph moved out to before its own table. Both now find the
    destination and the source where the other half of the move left them, and a destination
    inside the moved paragraph is refused.

**Documentation**

- `deploy/aws/README.md` (and `README.ko.md`): a runbook for running `hwp serve` as an MCP server
  on AWS Bedrock AgentCore Runtime, from image build and IAM role to runtime creation, IAM and
  Cognito JWT invocation, release updates, teardown and cost. The Tier B framing gate is passed:
  AgentCore forwards `/mcp` bodies length-framed on platforms V1 and V2 and de-chunks an HTTP/1.1
  chunked client body, so `hwp serve` needs no chunked request decoding
  ([#318](https://github.com/STAIxBWLB/hwp-cli/issues/318)). `docs/design/22-remote-mcp-deployment`
  §6.3 records the result.

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/hwp-cli/actions/runs/36255397533
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [1.1.0]

**Compatibility**

- Every change to the surfaces the 1.0 SemVer scope covers (CLI, MCP tool arguments, schemas)
  is additive or a loosening. Consumers that pin schema hashes should know three schemas changed:
  `render-layout-v1` and `segment-envelope-v2` changed in descriptions only, and
  `render-report-v1` lost upper bounds and gained three issue codes, so every report that
  validated before still validates. Separately, the v2 envelope's content changed, which that
  scope does not cover: it now carries a point `para` segment (`char_range.start ==
  char_range.end`) for a drawn paragraph with no text, and no longer carries a segment for the
  blank line that closes a list. The markdown output is byte-identical.

**Added**

- MCP `hwp_edit` accepts an address-only selector on `set_format`, `set_align`, `set_para`,
  `insert_para` and `delete_para`: `pattern`, `anchor` or `matching` may be left out when
  `address` is given, and the call writes the same output as the same op on the CLI `--ops`
  channel. An item with neither selector is still rejected, now in the ops channel's wording.
  Giving both stays accepted as in 1.0, with the address choosing the target, although the ops
  channel requires exactly one: rejecting the combination on MCP would break existing callers.
  The published input schema states the rule as an `anyOf` of `required` sets on those five items
  ([#331](https://github.com/STAIxBWLB/hwp-cli/issues/331)).

**Changed**

- `scripts/check.sh` now says how much of the suite a green run skipped. Tests that need a
  local-only fixture (`fixtures/hwp5/`, `fixtures/hwpx/`, `fixtures/pdf-parity/private/`) return
  early without it and report `ok`, so the same OK line used to cover a different set of tests
  with and without the fixtures, and CI (which has none by the data policy) was a reduced-scope
  run nobody could see. Every such guard now reports through one shared helper, and the summary
  line always ends with `skipped-for-missing-fixtures=N (optional=M)`, `0` included; the skips
  are listed in `target/fixture-skips.log`. `HWP_REQUIRE_FIXTURES=1` turns each skip into a
  failure; the default is unchanged. Four ground-truth sets the owner does not currently hold
  (the multicol and equation documents in `fixtures/README.md`) are optional: they are counted
  in N, again in M, and never fail the strict run. CI and the release-readiness workflow print
  the count but do not set the flag (without fixtures it would always fail); a local strict run
  is a new release-readiness checklist line instead. `scripts/tests/fixture-skip-accounting.sh`
  proves the count moves and runs in `check.sh` and the CI `lint` job. The `.gitignore` entries
  for `fixtures/hwp5` and `fixtures/hwpx` now also ignore a symlinked fixture directory
  ([#275](https://github.com/STAIxBWLB/hwp-cli/issues/275)).

**Fixed**

- `hwp edit --report` and the MCP `edit` tool's `report` now list one outcome per op for a
  replace-only HWPX-to-HWPX batch. That batch shape takes the package-preserving fast path, which
  used to report an empty `ops` array and `applied_count: 0` however many replaces matched, and
  wrote no report at all when it aborted. Each replace now gets the same status and failure
  reason the in-memory edit path reports for the same batch, including on an abort. The output
  file bytes and the error messages are unchanged
  ([#332](https://github.com/STAIxBWLB/hwp-cli/issues/332)).
- A render report could fail its own published schema in three ways, all reachable by ordinary
  `hwp render --report` runs ([#284](https://github.com/STAIxBWLB/hwp-cli/issues/284)):
  - `total_pages` and `selected_pages` were capped at 4,096 while the render path applies no page
    budget. Both are now unbounded, as `render-layout-v1` already was, and the schema says why.
  - The renderer emits three WMF issue codes (`wmf_parse_invalid_placeholder`,
    `wmf_unsupported_record_omitted`, `wmf_budget_exceeded`) that the schema's code enum never
    listed, so a report for a document with an unsupported or damaged WMF picture was invalid. They
    are now in the enum with their severity and stage, the `issues` and `info` arrays no longer
    carry a count cap (they hold one entry per code), and a test validates every code the
    renderer can emit against the schema.
  - An issue merged into a channel that was already at its recording cap left a bucket with
    `count: 0`, below the schema's minimum of 1. It is now dropped, and the log is marked
    incomplete as before.

- `render-layout-v1` now records geometry for the whole body table tree, at any depth: the
  paragraphs inside a table cell, a table nested in one, and that table's cells and their
  paragraphs. Before, only body paragraphs and the outermost table with its own cells had rows, so
  on `fixtures/samples/report-tables.hwpx` the envelope carried 222 paragraphs against the
  artifact's 40, 126 cells against 100 and 10 tables against 3. The artifact now publishes 182,
  112 and 9 against the envelope's 218, 126 and 10 (the #285 entry below takes four paragraphs out
  of the envelope); the 36 paragraphs, 14 cells and one table left over are exactly a drawing
  object's text (a text box) and the table inside it, which stay out by contract and are named in
  the schema's `kind` description. A bookmark inside a cell is recorded under its cell-relative
  path. A split cell paragraph's rows partition its characters: its list marker, redrawn at the
  head of every fragment, is kept in the box but left out of `source_chars`. A paragraph the
  envelope has a segment for that drew nothing keeps exactly one row, with a null `box` and a
  null `source_chars`, so its id still joins: a cell paragraph every line of which was clipped at
  the cell's edge (reported as `table_cell_content_overflow`), or one whose object drew nothing;
  a partially clipped paragraph publishes the rows of the lines it drew. Every row published
  before is published unchanged, and rendered PNG, SVG and PDF bytes do not change
  ([#283](https://github.com/STAIxBWLB/hwp-cli/issues/283)).

- The layout artifact and the segment envelope now join by id in both directions. A paragraph that
  emits no markdown text but is still drawn - one holding only a `gso ` drawing object, or only
  whitespace - is published in `--segments v2` as a point `para` segment (`char_range.start ==
  char_range.end`) where its text would be, so its geometry row resolves: `outline.hwp` had
  published a row against an envelope of zero segments. An empty paragraph right after a list no
  longer claims the blank line closing the list block as its content, and the paragraph anchoring
  an object that drew nothing, such as a borderless table with empty cells, keeps its geometry row.
  The markdown itself is byte-identical. The join-key test now asserts equality in both directions
  on every `.hwp` and `.hwpx` a host has under `fixtures/hwp5` and `fixtures/hwpx`, not only on the
  committed sample, and over `HWP_CORPUS_DIR` as an opt-in soak that CI never runs. A point `para`
  is placed by its `path`, not by the ranges around it, and the envelope schema says so.
  `render-layout-v1.schema.json` and `segment-envelope-v2.schema.json` change in descriptions only,
  and their content-hash pins move with them
  ([#285](https://github.com/STAIxBWLB/hwp-cli/issues/285)).

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/hwp-cli/actions/runs/36197096329
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [1.0.0]

1.0.0 closes the project's first milestone, shipped across 0.8.7 to 0.20.2: fidelity fixes and
the input gate, native official-document authoring in place of the retired `hwpx` skill,
`merge`/`split`/`compare`, the hwp-editor engine surface, and the remote MCP service. From this
release hwp-cli follows Semantic Versioning; the README's Versioning section lists what it covers.

**Compatibility**

- `@hwp-editor/server` 1.0.0 refuses any hwp at or above 1.0.0: its engine range ended at the next
  major version by design. Use `@hwp-editor/*` 1.1.0 or later with hwp-cli 1.x
  ([STAIxBWLB/hwp-editor#30](https://github.com/STAIxBWLB/hwp-editor/pull/30)).

**Security**

- A small HWPX file could pin a CPU for close to a minute. quick-xml 0.40 checked each attribute
  of a start tag for duplicates by scanning every earlier name on that tag, so one tag with many
  attributes cost time quadratic in their count (RUSTSEC-2026-0194). On the v0.20.2 release
  binary, a 554 KB file with one 160,000-attribute paragraph tag kept `hwp cat` busy for 49 s; the
  same reach exists through `hwp serve`, which holds its dispatch lock for the whole call.
  quick-xml is now 0.41.0, where that file reads in 0.02 s with byte-identical output. The same
  release fixes unbounded namespace-declaration allocation in `NsReader` (RUSTSEC-2026-0195), which
  hwp-cli uses only in a test. anyhow (1.0.104) and memmap2 (0.9.11) move to their patch releases
  for the unsoundness advisories RUSTSEC-2026-0190 and RUSTSEC-2026-0186
  ([#334](https://github.com/STAIxBWLB/hwp-cli/pull/334)).

**Changed**

- Every published JSON Schema now carries its `$id` on a host the project controls:
  `https://hwp-cli.staix.net/schemas/<file name>`. Before, 22 schemas used `hwp-cli.dev`, a domain
  registered by an unrelated party since 2014, 6 used `hwp-cli.local` and 1 used `halla.ai`. Only
  the `$id` line changed in each file, but every schema's SHA-256 changed with it, so a consumer
  that pins schema hashes or matches `$id` strings must update. The `$id` values are identifiers,
  not fetch addresses; nothing in hwp-cli resolves them
  ([#302](https://github.com/STAIxBWLB/hwp-cli/issues/302),
  [#335](https://github.com/STAIxBWLB/hwp-cli/pull/335)).

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/hwp-cli/actions/runs/36148058939
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [0.20.2]

**Security**

- A small HWPX file could crash any command that read it. The section reader recurses once per
  nesting level, and a stack overflow aborts instead of unwinding: 12,800 nested tables (272 KB)
  aborted `hwp cat` in release, and one upload plus `hwp_read` aborted `hwp serve`. A section nested
  deeper than 256 XML elements (about 42 nested tables; the local corpus peaks at depth 17, 2 nested
  tables) is now refused with an error naming the bound, before the recursive parse runs. The bound
  also keeps default 2 MiB threads safe, which overflowed near 100 nested tables in debug
  ([#317](https://github.com/STAIxBWLB/hwp-cli/issues/317),
  [#323](https://github.com/STAIxBWLB/hwp-cli/pull/323)).

- A few-KB HWPX file could pin a CPU for hours. Table layout measured every cell in a scratch pass
  and then drew it, and a nested table repeated both passes one level down, so layout time doubled
  per nesting level: in `hwp render`, `hwp convert` to PDF or HWP5, and the MCP `hwp_render` and
  `hwp_convert` tools, where `hwp serve` held its dispatch lock until the edge deadline killed the
  container, or indefinitely with no edge in front. In release, conversion to HWP5 took 7.5 s for 18
  nested tables, and at 16 levels `hwp render` took 3.7 s against conversion's 1.9 s; in a debug
  build, 30 levels ran past a 90-second test limit. The measure pass is now memoized per cell for
  the duration of one document layout: 30 and 42 levels render in under a second even in a debug
  build, and 59 fixture and corpus documents render byte-identical (PDF and layout geometry)
  ([#321](https://github.com/STAIxBWLB/hwp-cli/issues/321),
  [#325](https://github.com/STAIxBWLB/hwp-cli/pull/325)).

**Fixed**

- `hwp serve` shutdown could cut a request off mid-write. After SIGTERM or SIGINT, a connection
  queued on the dispatch lock could take it once the server loop returned and start a tool call or
  an upload that process exit then interrupted, leaving a truncated file with no cleanup. The lock
  is now held until exit. A failed `100 Continue` write also removes the upload file it had just
  created ([#319](https://github.com/STAIxBWLB/hwp-cli/pull/319)).

**Documentation**

- Doc 22 section 6.3 lists a Tier B go-live check: `hwp serve` answers `411` to any
  `Transfer-Encoding` request body, and AWS does not document how `InvokeAgentRuntime` frames the
  body it forwards, so after the first AgentCore deploy and before the Quick connector is
  registered, a `tools/list` call through the runtime must return the tools rather than `411` or a
  `length required` body ([#318](https://github.com/STAIxBWLB/hwp-cli/issues/318),
  [#322](https://github.com/STAIxBWLB/hwp-cli/pull/322)).

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/hwp-cli/actions/runs/36109781722
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [0.20.1]

**Security**

- One request could kill `hwp serve`. tiny_http 0.12 drained an unread request body into a buffer
  sized from the client's `Content-Length`, so a 413 for a body declaring 2^50 bytes was followed
  by `memory allocation of 1125899906842624 bytes failed` and exit 134 - an abort no
  `catch_unwind` can stop. The adapter now reads at most the capped body and discards any
  unread remainder through a bounded lingering close (2 MiB, 2 s); 2^50, 2^63 and `u64::MAX`
  all get 413 and the server keeps answering. The same crate also buffered a header line without
  limit (64 MiB took the process to 70 MB RSS) and set no socket timeouts
  ([#312](https://github.com/STAIxBWLB/hwp-cli/issues/312),
  [#313](https://github.com/STAIxBWLB/hwp-cli/pull/313)).

- One stalled client could wedge `hwp serve`. A client that declared a request body and sent
  nothing kept the single-threaded loop draining it, so every later request, `/healthz` included,
  went unanswered ([#310](https://github.com/STAIxBWLB/hwp-cli/issues/310)). v0.20.0's loop is
  gone: each connection has its own thread with 30 s socket timeouts, and a reject path discards
  the unread body through the bounded lingering close
  ([#311](https://github.com/STAIxBWLB/hwp-cli/pull/311),
  [#313](https://github.com/STAIxBWLB/hwp-cli/pull/313)).

**Changed**

- `hwp serve` drops `tiny_http` (and `ascii`, `chunked_transfer`, `httpdate` with it) for a
  synchronous close-per-request server on `std::net` + `httparse`. Every response carries an exact
  `Content-Length` and `Connection: close`; there is no keep-alive or pipelining. Request bodies
  are framed by `Content-Length` only: any `Transfer-Encoding` gets 411, and a non-decimal or
  disagreeing `Content-Length` gets 400. The request head is capped at 16 KiB and 64 headers
  (431), sockets get 30 s read/write timeouts, and live connections are capped at 32. `/healthz`
  now answers outside the dispatch lock, so a long tool call no longer delays readiness
  ([#313](https://github.com/STAIxBWLB/hwp-cli/pull/313)).

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/hwp-cli/actions/runs/36083934688
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [0.20.0]

**Added**

- Typed edit-ops channel: `hwp edit <in> -o <out> --ops <file>` applies a flat JSON array of
  typed operations under `schemas/edit-ops-v1.schema.json` (33 kinds, Draft 2020-12,
  `additionalProperties: false`). The array is validated against the schema and preflighted
  against the document before any write, so a malformed op or an address that no longer matches
  aborts the whole run instead of half-applying
  ([#297](https://github.com/STAIxBWLB/hwp-cli/pull/297)).

- Addressed editing: ops that target existing content take an `address` selector - a segment id
  from `hwp cat --with-segments`, a `section:paragraph` coordinate, or a run range inside a
  paragraph - and a stale address is rejected up front rather than editing whatever happens to
  sit there now. This lands EDT-05 alongside the channel itself
  ([#297](https://github.com/STAIxBWLB/hwp-cli/pull/297)).

- `hwp edit --report <file>` and `--dry-run`: an `edit-report-v1` JSON record of every applied
  and rejected op, and a dry run that goes through the real writer and reports what would change
  without writing the output. `edit-ops-v1` and `edit-report-v1` are both hash-pinned in
  `crates/hwp-cli/tests/edit_ops.rs` (EDT-06)
  ([#297](https://github.com/STAIxBWLB/hwp-cli/pull/297)).

- MCP `hwp_edit` parity with the typed ops channel: the three new kinds (`move_para`,
  `indent_para`, `outdent_para`), the optional `address` selector on the six existing arms, and
  `report` / `dry_run` equivalents producing byte-equal edit-report-v1 artifacts. The MCP arms
  deserialize the same `Op` union the CLI ops channel builds, so the two surfaces cannot drift;
  the tool count stays at 22
  ([#305](https://github.com/STAIxBWLB/hwp-cli/pull/305)).

- Frozen SHA-256 hash pins for `schemas/segment-envelope-v2.schema.json` and
  `schemas/render-layout-v1.schema.json`, matching the pins `edit-ops-v1` and `edit-report-v1`
  already carried: all four editor-facing schemas now fail the test suite the moment their bytes
  move, the deliberate-change gate hwp-editor's engine adoption relies on
  ([#303](https://github.com/STAIxBWLB/hwp-cli/pull/303)).

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/hwp-cli/actions/runs/35934511452
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [0.19.2]

**Added**

- Table placement switch
  ([#296](https://github.com/STAIxBWLB/hwp-cli/issues/296),
  [#298](https://github.com/STAIxBWLB/hwp-cli/pull/298)). Markdown-authored tables were always
  emitted with "treat as
  character" (글자처럼 취급) on, and an inline table is placed as one character - it cannot
  split across a page boundary, so a long table or one landing at the bottom of a page
  overflowed instead of continuing on the next page. `hwp new --from <md> --table-placement
  floating` anchors every generated table to its paragraph (`treatAsChar="0"
  flowWithText="0" allowOverlap="1"`), `hwp edit <in> -o <out> --table-placement
  <inline|floating> [--table <n>]` rewrites an existing document (one zero-based recursive
  table index, or every table), and the same op is available in edit-ops JSON as
  `set_table_placement` and in DocumentSpec v2 as the document-level `tables.placement` key.
  MCP `hwp_new` accepts `table_placement` too. Pictures are untouched, and omitting the flag
  keeps output byte-identical to before. `hwp info --body-stats` reports the table
  inline/floating counts without unzipping.

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/hwp-cli/actions/runs/35823829350
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [0.19.1]

**Changed**

- The Homebrew formula speaks English. `brew install` and `brew upgrade` printed their caveats in
  Korean and `brew info` / `brew search` showed a Korean `desc`; a tap's output is read by people
  who never opened this repository, so both are English now. The `test do` fixture text stays
  Korean on purpose - round-tripping a Korean document is what the binary is for
  ([#291](https://github.com/STAIxBWLB/hwp-cli/pull/291)).

**Fixed**

- A release could finish green with `brew install hwp` still serving the previous version.
  `release.yml`'s `update-formula` job opened the formula pull request, tried auto-merge, fell back
  to an immediate merge, and on failure printed a warning and exited 0 - so an unmerged formula
  left no failure anywhere, and the documented org-policy degrade (pull request creation refused)
  had the same shape. This repository is the tap, so what Homebrew serves is `Formula/hwp.rb` on
  main: the job now reads it back and requires it to name the released version, polling for five
  minutes because auto-merge lands asynchronously, and fails with the link to the unmerged pull
  request instead of a warning nobody reads. The happy path is unchanged - v0.19.0's formula pull
  request was merged by the workflow 14 seconds after publish
  ([#292](https://github.com/STAIxBWLB/hwp-cli/pull/292)).

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/hwp-cli/actions/runs/35551671296
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [0.19.0]

**Added**

- `hwp cat --with-segments --segments v2` and `schemas/segment-envelope-v2.schema.json`: the v2
  segment envelope as a closed, versioned contract (Draft 2020-12, `additionalProperties: false`
  with an explicit `required` array at every nesting level). v2 emits seven kinds
  (`para | run | table | cell | image | field | bookmark`), a derived segment id, a Unicode-scalar
  `char_range` and a two-level style summary. The D-03 format allow-list accepts `v2` for
  `--format markdown` and `--format json` and rejects it for `plain`, `html` and `csv`, where a
  segment envelope has no consumer; for `--format json` the document IR sits beside the segments
  under the same two constants, so a consumer parses one value either way
  ([#279](https://github.com/STAIxBWLB/hwp-cli/pull/279)).

  The default did not move (D-04). `--with-segments` with no `--segments` value, and
  `--with-segments --segments v1`, both emit bytes identical to
  `crates/hwp-cli/tests/golden/segment-envelope-v1.json` - a golden generated at `ac4b019`, before
  a line of v2 code existed ([#274](https://github.com/STAIxBWLB/hwp-cli/pull/274)).

- The v2 segment model itself, in `hwp-convert`: `crates/hwp-convert/src/segment.rs` carries the
  segment type, its seven kinds and the finalizer that turns recorded byte spans into published
  Unicode scalar offsets. The nested span instrumentation sits on the **one** existing emission
  core rather than a second emitter - each buffer carries the spans recorded into it and rebases
  them where its text is copied into its parent - so the markdown string is byte-identical with
  and without segments as a structural property. Recording is off for the default path
  ([#276](https://github.com/STAIxBWLB/hwp-cli/pull/276)).

- `hwp render --layout-json <path>` and `schemas/render-layout-v1.schema.json`: per-page geometry
  rows keyed by segment id, one file per invocation. Boxes are in points with the page origin at
  top-left, read off the shared `DisplayList` before any backend transform, so `--format png`,
  `svg` and `pdf` produce a byte-identical file, as do two different `--dpi` values. The
  destination routes through the same vetting `--report` uses, so it cannot clobber the input, a
  render output or the report beside it ([#281](https://github.com/STAIxBWLB/hwp-cli/pull/281)).

  `hwp-render` derives the segment id itself through `crates/hwp-render/src/segment_id.rs`, a
  deliberate second implementation mirroring `crates/hwp-convert/src/segment_id.rs` signature for
  signature. The rule is duplicated rather than shared because invariant 1 keeps the two crates off
  each other's dependency graph; `crates/hwp-cli/tests/segment_id_parity.rs` is the only thing that
  makes the two copies agree, with one named case per envelope kind
  ([#277](https://github.com/STAIxBWLB/hwp-cli/pull/277)).

- `hwp render --format jpeg` and `--format webp`, inferred from the output extension too. Both
  encode the same `Pixmap` the PNG path produces, so they sit downstream of the existing raster
  budgets rather than opening a second raster path. JPEG composites onto opaque white from straight
  RGBA8 at a quality fixed in one constant - there is deliberately no `--quality` flag; WebP is
  lossless VP8L, the encoder's only mode. No new top-level dependency: `webp` is a feature of the
  already-pinned `image` 0.25. Before this, `-o out.jpg` silently wrote PNG bytes under that name.
  The MCP `render` tool still parses only `png|svg|pdf` and rejects the two new variants explicitly
  ([#273](https://github.com/STAIxBWLB/hwp-cli/pull/273)).

**Fixed**

- A paragraph taller than the remaining page never broke unless the document carried cached line
  geometry. The `line_segs.is_empty()` fallback band in `crates/hwp-render/src/layout.rs` contained
  no page push at all, so the paragraph was emitted in full onto the current page whatever its
  height and pagination could only happen when the *next* paragraph started. Files saved by Hangul
  were unaffected (they carry cached linesegs and take the other band); documents this tool
  generates - `hwp new`, every template, `hwp convert` into HWP - carry none and were affected: one
  104,000-character paragraph laid out to a single page with its content stacked 31 pages below it,
  and nothing reported the overflow. The fallback band now breaks between lines, through
  `push_page_checked` like every other page push, so a split paragraph records one geometry row per
  page exactly as the cached path does. A line taller than the body box itself cannot be rescued by
  any break: it is still drawn, and the deviation is reported as the new typed warning
  `paragraph_line_content_overflow`, the contract `table_cell_content_overflow` already carries for
  a table cell. The cached path is untouched - `fixtures/samples/report-tables.hwpx` publishes a
  byte-identical layout artifact ([#282](https://github.com/STAIxBWLB/hwp-cli/issues/282)).

  Three further defects in the same band, found reviewing that change. The break guard exempted the
  paragraph's *own* first line, and the band above it only breaks when the *previous* paragraph
  already passed the body bottom, so a fallback paragraph beginning within a descent of the bottom
  still drew its first line into the footer margin; a line now breaks whenever the page it would
  leave behind carries something, and the list marker travels with the line it belongs to. A
  mid-paragraph break printed every one of that paragraph's footnotes on the page it *started* on,
  because `page_notes` is filled before the band runs; `footnote::para_notes` now reports the WCHAR
  offset of each anchor and a page is handed only the notes whose marker stayed on it. A wrap cut
  off by the display-item budget ended in a run of lines carrying nothing and the plan opened a
  page for each, so layout emitted blank pages until the page budget ran out too; those trailing
  empty lines are dropped before planning
  ([#287](https://github.com/STAIxBWLB/hwp-cli/pull/287)).

**Documentation**

- `render-layout-v1`'s join-key claim is now honest about its completeness. The published rule says
  a layout row's id joins to the segment envelope; verification found that holds for
  `report-tables.hwpx`, the one document the test covered, and fails where a paragraph holds only a
  `gso ` drawing control and no text - `outline.hwp` emits zero envelope segments while the
  renderer publishes a row. The schema and manual now state that a row id is not guaranteed to
  resolve; the defect itself is tracked as
  [#285](https://github.com/STAIxBWLB/hwp-cli/issues/285)
  ([#286](https://github.com/STAIxBWLB/hwp-cli/pull/286)).

- `docs/design/12-feature-gaps.md`: GF-4 undercounted the recognized field kinds by 21.
  `is_field_ctrl_id` recognizes 33, not 12 - the 12 original kinds, the 19 `FIELD_REVISION_*`
  kinds, `%cpr` and `%toc` - and only `%%me` is withheld, because its body pairs with the memo list
  (GB-7) which is not emitted yet. The stale figure had been copied into a research document and
  two execution briefings before an executor checked the code instead of the catalogue. GO-1 is
  closed, and the row naming the `crate-edges` gate is added
  ([#280](https://github.com/STAIxBWLB/hwp-cli/pull/280)).

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/hwp-cli/actions/runs/35545933647
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [0.18.0]

**Fixed**

- The release tag gate could not be satisfied by any release. `.github/workflows/release.yml`
  called `scripts/check-verification-block.sh` with the tagged commit, and that script required the
  cited readiness run's `evaluated_sha` to equal it. A tag commit is never the evaluated commit: the
  release commit is written after the run, and the squash merge writes another commit after that,
  so the two could not match. The script now takes an explicit `--as-tag` mode, which requires the
  evaluated commit to be an ancestor of the tagged commit and the delta between them to touch only
  `Cargo.toml`, `Cargo.lock` and `CHANGELOG.md`, with only `version = "..."` lines changing inside
  the two manifests, so a dependency, feature, workspace-membership or re-lock change cannot ride
  along; the release workflow checks out full history and passes that mode. `scripts/release.sh` keeps the strict equality it always had, because the commit
  it checks really is the one the run evaluated. No check was removed, and there is still no
  override flag: a source file appearing in the delta fails the gate exactly as a mismatched commit
  did ([#268](https://github.com/STAIxBWLB/hwp-cli/issues/268)).

**Added**

- `scripts/hancom-regression.sh` regenerates every artifact
  `docs/hancom-verification-checklist.md` still verifies from the release binary in one command,
  into a private destination outside the repository. It gates each artifact on self-reread and
  structural validation, builds the whole bundle in one fresh generation directory and publishes it
  atomically as `<destination>/gen-<timestamp>` with a `current` symlink, so a failed rerun leaves
  the previous generation untouched and never mixes generations. The `hancom-regression-index-v1`
  index is written last and carries the file, checklist series item, command and SHA-256 of every
  artifact, the binary the set is evidence for (path, version, SHA-256), and a `clean` boolean. The
  run emits a per-artifact `hwp certify` policy plus a fresh empty `receipts/` directory, and
  creates no Hancom observation and no pass receipt.

  Coverage is proved rather than assumed: an expected-case manifest requires exactly one typed
  outcome per case (`published`, `known_failure`, or `skipped` with reason code
  `private_input_missing` or `series_not_regenerable`), and a case the delegated generator reported
  nothing for is a failure, not a skip. `HWP_REGRESSION_ALLOW_KNOWN_FAILURES=<case,...>` excuses a
  case whose failure is already tracked as an issue, but only at the stage and with the message
  fingerprint the script's table records; any other failure of that case fails the run closed, and
  an id the table does not track is refused up front. Exit
  status is 0 for a clean pass, 1 for a regression, 2 for a precondition error and 3 for a run that
  published but is not clean.

- `hwp certify` policies accept `document.hancom_open.require_artifact_sha256`. With it set, a
  Hancom-open receipt must carry `artifact_sha256` and it must equal the certified input, so one
  observation cannot be replayed across a set. It defaults to false, leaving existing policies
  unchanged; `scripts/hancom-regression.sh` sets it in every policy it emits.

**Changed**

- Both deployment images pin the v0.17.0 tarball instead of v0.16.1, so the live service gets the
  cell-paragraph series (issues #220 through #225). `deploy/cloudflare/container/Dockerfile.slim`
  is the one that ships; `deploy/aws/Dockerfile.agentcore` moves with it to keep the two from
  drifting.

**Fixed**

- `scripts/hancom-regression.sh` wrote certification policies with no font manifest, so
  `hwp certify` resolved every face `missing` and the fonts rule failed on every artifact.
  `HWP_CERT_FONT_DIR` now names the font files to pin: they are copied into the generation's
  `fonts/` and every policy and the index carry the sorted path and SHA-256 list. Without it the run
  warns on stderr and the index records `"font_manifest": "none"`.
- HWPX write: a character shape whose underline shape is given only through the IR's legacy
  `underline_shape` field (the JSON IR path, `hwp new --from <ir.json>`) no longer collapses to a
  SOLID underline. `CharShape::underline_shape_code` now falls back to that field for an active
  underline when the normalized bits 4..=7 are empty, so a dotted (#236) or double (#237) underline
  survives read -> write -> read, and the render and edit paths see the same shape.
- `tools/gen_effects_cases.py` case H2 asserted a `U+2022` bullet for a nested markdown list; the
  markdown importer has emitted the gaejo-style ladder (`□ → ○ → - → ·`, #125) since v0.17.0, so a
  depth-2 bullet is `○` (`U+25CB`). The assertion now encodes that rule (#238). With C5, C7 and H2
  passing, `scripts/hancom-regression.sh` tracks no known failure: its table is empty, every
  `HWP_REGRESSION_ALLOW_KNOWN_FAILURES` id is refused, and the self test exercises the hatch on a
  patched copy of the gate (`HWP_REGRESSION_REPO` points that copy at the checkout).
- Render: a table row's stored height is now a lower bound, not the final word, once the cell's own
  line-layout cache runs past it. After `hwp edit` grows a cell, the writer re-synthesizes that
  cell's cache but keeps the pre-edit row height, so the renderer clipped the new lines at the old
  row, reported them as `table_cell_content_overflow` and kept the pre-edit page count (#245).
  Hancom's HWPX export shows the same shape with its declared minimum heights: most multi-paragraph
  cell text in `fixtures/samples/report-tables.hwpx` was clipped or painted over itself. The row
  now grows to the cached text height, summed per run - a run ends where the cache restarts, which
  is Hancom continuing the cell on a later page (#233) - and a continuation run is drawn below the
  previous line instead of over the paragraph's first run or being clipped at the row bottom.
  Measured content beyond that floor (a nested object, our own wrapping) still does not grow the row
  and is still reported. A grown row that no longer fits its page splits at cached line boundaries
  as before, or moves whole to the next page when a row span forbids the split, so the page count
  follows the content and no cell text is lost.

**Added**

- `scripts/check-claims.sh` fails the gate when release-facing copy acquires one of the four
  claim families `docs/release-readiness.md` forbids, in English or Korean, in either word order
  and in the documented equivalents of each family. A sentence that negates the phrase before
  saying it is not a finding; a negation after it still is. Anything else is exempted through
  `scripts/claim-allowlist.txt` as an exact `<path><TAB><line>` pair, so appending a claim to an
  exempted line changes the line and the exemption lapses. `--self-test` runs adversarial
  fixtures, positive and negative, over the shape list, the negation rule and the allowlist.
- `scripts/check-doc-surface.sh` ties the documentation to the running server: every tool-count
  claim in `README*.md`, `docs/manual/*.md` and `skills/hwp/SKILL*.md` must equal the length of
  the live `hwp mcp` `tools/list` response, and both skill files must name every CLI subcommand
  and every MCP tool. Counts are matched in every shape the documents use - numeral, counter,
  parenthesised, labelled with a colon, spelled out in English, and Korean native numerals -
  across up to three wrapped lines, and `--self-test` drives a table of every shape against
  several stale values plus the live one, so neither the shapes nor the window can shrink
  unnoticed. Nine stale counts and the previously undocumented `hwp dump` command are corrected
  with it.
- `scripts/release_verification_block.sh` writes the `**Verification**` block into a version's
  CHANGELOG section between its `verification:begin` and `verification:end` HTML comments, naming
  the four excluded parity gates with the distances measured in `docs/design/21-pdf-parity.md`
  sections 4.5 and 4.6 and the release-readiness run URL. A rerun replaces exactly that region,
  so anything an editor added around it survives, and a missing, duplicated or unmarked block is
  refused rather than guessed at.
- `scripts/check-verification-block.sh` is the release boundary both ends share: it requires the
  version's section to carry one marked block citing one Actions run URL of this repository, and
  the GitHub API to report that run as a successful `release-readiness.yml` run. What binds the
  evidence to the code is that run's own `hwp-release-readiness-record-v1` artifact, which the
  script downloads and reads: its `evaluated_sha` must be the commit being released, its result a
  pass with a clean tree, and its `workflow_source_sha` the run's head_sha. A dispatch run's
  head_sha is the ref the run was started from, not the ref it evaluated, so head_sha is recorded
  as provenance and is no longer what the release is checked against. A record that is missing,
  expired, unparsable or not a pass is a stop. `scripts/release.sh` runs it before the version
  bump and `.github/workflows/release.yml` runs it against the tagged commit. There is no
  override flag.
- The CI `lint` job now runs the claim lint, the doc-surface gate and both fixture suites, and
  the workflow's path filters no longer exclude the documents those gates read.
- `.github/workflows/release-readiness.yml` runs every automatable gate of
  `docs/release-readiness.md` against a dispatched tag or branch, from a clean checkout on the
  runner whose Poppler the public parity manifest pins, and uploads one
  `hwp-release-readiness-record-v1` JSON artifact naming each gate, its status and its evidence.
  The record separates `evaluated_sha`, the commit the run checked out and measured, from
  `workflow_source_sha`, the commit the workflow file itself came from, and carries one `result`
  field, so a reader and the release gate can both tell which code the evidence belongs to.
  The run holds a read-only token and performs no commit, tag, package upload, release or
  registry push; the 3-OS evidence is the evaluated commit's own CI check runs, and an absent or
  incomplete one is recorded as pending rather than as a pass. A line the run cannot evaluate is
  recorded as not applicable with a reason, among them the independent certification oracle,
  which remains partial: no supported public oracle image is shipped, as
  `docs/design/16-certification-v1.md` and the `partial_not_buildable` status of
  `oracle/primary-artifacts.lock.json` both state.
  The run executes code from the ref it evaluates, so it first requires that commit to be a tag
  of this repository or an ancestor of `origin/main`; anything else records one `refused`
  outcome and stops the job before a single gate runs. A step that runs evaluated-ref code does
  nothing but run it: the gate entry is written by a step defined in the workflow itself, out of
  the exit status the runner recorded, and the entries travel as step outputs rather than
  through a file on disk, so a gate script cannot add, edit or delete the evidence it is
  measured by. The tag gate that compares the README install snippets accepts `v0.17.0` and
  `refs/tags/v0.17.0` alike, requires the tag to point at the evaluated commit, and requires
  `README.md` and `README.ko.md` each to carry the matching pin; a missing file or an
  unreadable pin is a failure, not a pass.
- `scripts/tests/release-readiness-selfcheck.sh` runs the readiness workflow's own steps against
  fixtures - the trust policy, the ledger a gate script must not be able to reach, the record
  fields and the release gate that reads them, and the README tag comparison - by extracting each
  step out of the workflow file, so the harness cannot drift from what ships. `scripts/check.sh`
  and the CI `lint` job run it.

**Fixed**

- `hwp edit --seal` and `hwp edit --merge-cells` now produce byte-identical output across
  repeated runs on the same input. The hwpx writer's appended-entry loop was missing the fixed
  zip entry timestamp its sibling rewritten-entry branch already pins (a new BinData entry, such
  as a seal image, picked up the wall clock); the hwp5 writer's in-place edit path now snapshots
  the source container's own entry paths before editing and pins the fixed CFB epoch onto only
  the entries the edit creates, leaving every entry that already existed in the source at its own
  original timestamp. Confirmed with a real double regeneration of the whole checklist set about
  13 seconds apart: identical sha256 on every one of 46 published artifacts
  ([#253](https://github.com/STAIxBWLB/hwp-cli/issues/253)).
- Native render no longer counts a bookmark (`bokm`) or hyperlink (`%hlk`) control as an
  unsupported omission. A bookmark is an invisible marker by design; a hyperlink's text is
  already drawn and styled by the existing hyperlink range pass. This is a classification fix
  only - neither control gains a new visual representation
  ([#254](https://github.com/STAIxBWLB/hwp-cli/issues/254)).
- `hwp edit --seal`'s test fixture now carries an alpha channel, fully transparent outside the
  circle, instead of an opaque white background, so the seal no longer hides whatever sits under
  its bounding box, including the `(인)` marker it stamps over. Seal placement now threads a
  measured shaped-glyph anchor (start, width, line height) from `hwp-render` into `hwp-convert`
  instead of a fixed per-character-advance constant: on the real test artifacts this replaces up
  to 1965 HWPUNIT of rightward drift with an exact centre-to-centre match, a geometric proxy, not
  a Hancom verdict. The product still inserts the seal image exactly as given - no white-to-alpha
  keying, no opacity warning, no new flag - and a seal overlapping the paragraphs above and below
  stays expected. Whether the seal visually sits on the `(인)` marker in genuine Hancom Office is
  the owner's own observation, collected once on this phase's final regenerated bytes, not yet at
  this commit ([#250](https://github.com/STAIxBWLB/hwp-cli/issues/250),
  [#251](https://github.com/STAIxBWLB/hwp-cli/issues/251)).
- A literal ampersand typed into an equation script now has a measured Hancom escape: wrapping it
  in ASCII double quotes, `"&"`, is what Hancom itself stores and displays as a bare `&`, measured
  against a genuine Hancom-authored ground-truth sample (12.30.0 build 6446). An unquoted, bare
  `&` remains Hancom's own reserved matrix column-alignment token and renders nothing outside a
  matrix - this project's own equation tokenizer already treated it the same way. The corrected
  escape is recorded as rule I1 in `docs/design/07-hangul-compat-rules.md` (mirrored in the
  Korean file); the tokenizer does not yet parse the quoted escape, so `hwp render`'s own raster
  of the corrected script still differs from Hancom's - an existing, already-catalogued renderer
  gap (GD-1), not a round-trip defect
  ([#252](https://github.com/STAIxBWLB/hwp-cli/issues/252)).
- Certification's `used_styles` rule no longer flags a false `style_reference_out_of_range` when
  two distinct, in-range style indices happen to share one style name, an ordinary outcome of
  `hwp merge`'s general-graft tier, which appends style tables without deduplicating by name. The
  rule now flags only a raw index with no style-table entry at all, the genuine out-of-range
  condition. Measured on the real artifact this false positive was found on: the `used_styles`
  check status moves from failed to passed, with its observed count unchanged.
- Native render's nested, non-anchored shape placement (a `Generic` control embedded inside
  another shape's own paragraph list) now adds the parent shape's own origin instead of treating
  its stored, parent-relative coordinates as page-absolute unconditionally. Measured on the real
  artifact this defect was found on: page 1's 10 `outside_page_bounds` detections drop to zero,
  every other page byte-for-byte unchanged.

**Known issues**

- Native certification's page-geometry checks (`outside_page_bounds`, `possible_collision`) are
  measured against a substituted OFL font on A4 (46 detections across 10 pages), O_notice_hwp
  (9 detections across 6 pages), O_press_hwp (4 detections across 4 pages), L1 (11 detections on
  1 page), P1_merge (4 detections on 1 page), P2_split_001 (4 detections on 1 page),
  P5_set_cell_blank_line (4 detections on 1 page), P6_set_cell_para (4 detections on 1 page), A3
  (119 detections across 2 pages), O_report_hwp (3 detections across 2 pages) and O_plan_hwp
  (3 detections across 2 pages), because these documents request faces this project does not
  ship. A detection measured against a substituted face is not certification evidence for that
  series - this is a statement about measurement validity, not a claim that no defect exists.
  Every count above is a `DetectionReport.count` sum over every affected page, re-measured at
  this commit from each series' own fresh `hwp certify` report, not copied from an earlier
  record. Pinning the genuine requested faces (함초롬바탕, 함초롬돋움) would remove the
  substitution; whether that is possible without committing or redistributing a Hancom-bundled
  font is recorded as a separate, still-open licence and acquisition finding below, and this
  declaration proceeds regardless of its outcome
  ([#256](https://github.com/STAIxBWLB/hwp-cli/issues/256)).
- Genuine-font licence and acquisition finding (investigation only, D-16 - nothing pinned or
  applied): Hancom's own published notice for 함초롬바탕/함초롬돋움 states the two faces are free
  for individual and commercial users to use in any publication or work, and free to distribute,
  but not to distribute or modify for a commercial purpose; Hancom hosts the files for free
  download from its own support site. A local-only verifier asset, downloaded once into a
  gitignored directory and never committed or shipped, reads as ordinary use under that notice and
  not as the distribution the notice restricts, the same shape this project already uses for its
  four pinned OFL substitutes. The notice does not name automated CI or release-verification
  tooling as a use case, so whether an open-source project with commercial downstream users falls
  under the "commercial purpose" restriction for this narrow, non-redistributing use is not
  settled by the text and is left open, not decided here. Applying this finding, if it is ever
  cleared, is a separate owner decision.

<!-- verification:begin -->
**Verification**

- Release-readiness run: https://github.com/STAIxBWLB/hwp-cli/actions/runs/35482254726
- The private PDF-parity profile excludes four gates. The public one-page gate declares none
  (docs/design/21-pdf-parity.md section 4.3), so these exclusions describe the private profile
  only.
- `fonts`: the document declares its dominant body face through a `substFont`, and the oracle
  host did not have that face either, so our substitutions resolve to the same faces the oracle
  embedded. The gate's `substitution_free` criterion is unreachable for this case by
  construction (section 4.5).
- `text`: 1/13 pages byte-equal; the differences are pagination, not characters. Page 4's only
  diff is one line that crosses a page boundary (section 4.6).
- `raster`: `bad_pixel_pct` 0.1418-0.2332, MAE 18.5-27.9, ink ratio 0.854-1.435, max abs dx/dy
  40px (section 4.6).
- `roi`: 3 of 4 pass; only the page-2 diagram region fails (precision 0.848, recall 0.892)
  (section 4.6).
- Provenance: these distances were measured by the private composite run of 2026-08-16, not by
  the public one-page gate.
<!-- verification:end -->

## [0.17.0]

**Added**

- `hwp edit --set-cell-para "표:행:열=>키:값[,키:값]"` applies a paragraph shape to every
  paragraph of the addressed cell with no text anchor, using the same 0-based addressing as
  `--set-cell` and running after it in one invocation, so it reaches the paragraphs that
  invocation just created. It accepts the `--set-para` keys plus `align`
  (`left`, `right`, `center`, `justify`, `distribute`), and the MCP `hwp_edit` tool gains a
  matching typed `set_cell_para` array. As a consequence `--set-para` now accepts `align` and
  comma-separated key lists too, because both flags share one parser. (#221)

**Changed**

- **Behaviour change:** `hwp edit --set-cell "표:행:열=값"` now splits the value on blank lines
  and writes one paragraph per block, where it previously wrote a single paragraph containing
  line breaks. CRLF is normalised first, a run of two or more line feeds is a paragraph
  boundary, empty blocks are dropped, and a single line feed inside a block is still an
  in-paragraph line break. An empty value still yields one empty paragraph, and a value with no
  blank line still yields exactly one paragraph. `hwp fill`, `--data tables`,
  `--set-cell-by-label` and the MCP typed `set_cell` operation share the same behaviour. The
  paragraph identifiers the extra paragraphs need are reserved with checked arithmetic before
  anything is written, so a document whose identifiers already reach the 32-bit limit fails the
  call and is left untouched instead of wrapping onto an identifier in use. (#220)
- Every paragraph entry of the `hwp compare --json` report gains a `text` string carrying the
  paragraph's full text and a `location` object naming where that paragraph lives; a replaced pair
  also carries `b_text` and `b_location`. A nested location additionally carries the `path` of
  owning paragraph / control / list steps down to it, which is what makes it unique. The structure
  block gains `cell_paragraphs` (`{a, b}`, how many paragraphs live in a table cell on each side)
  and `table_count` (`{a, b}`). The change is purely additive - the report contract string stays
  `hwp-compare-report-v1` and every key present before is still present with the same meaning, so
  existing consumers need no change (#223).
- Both deployment images pin the v0.16.1 tarball instead of v0.16.0, so the live service gets the
  `hwp_put_file` empty-content fix. `deploy/cloudflare/container/Dockerfile.slim` is the one that
  ships; `deploy/aws/Dockerfile.agentcore` moves with it to keep the two from drifting.

**Fixed**

- `hwp edit --insert-para`, `--insert-para-before` and `--delete-para` find their anchor inside
  table cells, nested tables and table, picture and shape captions, not only among a section's
  own paragraphs. Insertion searches every section's own paragraphs first, in section order, and
  only then the nested lists in document order, so every invocation that matched a top-level
  paragraph before matches the same one now; every section, cell and caption keeps at least one
  paragraph. Objects an HWP 5.0 source hands over
  as their original records (text boxes, headers and footers) are not entered, because the
  writer re-emits those records verbatim and an edit inside them would be silently discarded on
  save; an anchor found only there is reported as unapplied with that reason instead. (#220)
- A `--set-cell` value that becomes several paragraphs no longer rewrites the rest of its table.
  Changing a cell's paragraph count used to fall back to regenerating the whole table control,
  which clears a caption's wrapping and vertical-alignment listflags and re-appends unknown
  records after the last cell instead of where they were read from. The new paragraph records
  are spliced into the source record tree, updating only that cell's LIST_HEADER paragraph
  count and leaving every other source child byte-identical and in position. A structural
  change to the table (added rows or columns) still regenerates it as before. (#220)
- Line layout is now synthesized for every nested paragraph list, not only for the cells of a
  section's own paragraphs: table, picture and shape captions, and the tables and objects a cell
  paragraph itself holds, are reached recursively. A paragraph inserted there used to be written
  with no PARA_LINE_SEG record, which Hangul draws at zero height, and as the last paragraph of
  its list it also declared a complete layout cache it did not have. Lists that already carry
  line layout keep it; table cells are still recomputed as before. (#220)
- A table cell holding several paragraphs is no longer measured once per paragraph when
  synthesizing table height, which made such tables render several times too tall. The cell's
  cached vertical positions already accumulate across its paragraphs, so the height comes from
  the last paragraph's line block. (#220)
- A paragraph created for a table cell no longer inherits the template paragraph's control mask.
  The mask pointed at controls the new, emptied paragraph does not have, which Hangul reads as
  corruption; it is now cleared so the writer recomputes it from the characters. (#220)
- `hwp edit --set-para "찾기=>line-spacing:150%"` accepts the trailing percent sign the help has
  always documented, instead of failing the integer parse. A rejected value now names `--set-para`,
  quotes what it was given and lists the accepted forms (`150%`, `150`, `15pt`). Only an ASCII `%`
  is stripped, so a full-width percent sign is still refused rather than silently normalized.
  (#224)
- hwp5 output persists line spacing into the fields Hangul 2010 and later actually read: the
  spacing type folds into the paragraph-shape attribute bits and the value into the preserved
  record tail, not only the pre-5.0.2.5 field. A spacing edit that previously opened with the old
  value now shows what was set. Byte-identical re-serialization is unaffected, since the emitter
  writes the same values the reader took from those positions. (#225)
- `hwp edit --verify` no longer rejects an hwp5 line-spacing edit: the semantic canonicaliser now
  projects the same attribute bits and record-tail bytes the writer emits, so the edit publishes
  instead of failing verification. (#225)
- A table cell holding several paragraphs whose saved line positions restart per paragraph no longer
  draws those paragraphs on top of each other. The layout flow floor now advances once per
  paragraph, so it covers text boxes, headers and footers through the same shared function, and a
  paragraph the floor pushes down moves as a whole instead of having each of its lines clamped onto
  the floor. That move is bounded by the cell (or cell fragment) it belongs to: a line the move
  would push past the cell bottom is clipped there and reported as `table_cell_content_overflow`,
  instead of being painted over the row below or over the footer. Documents whose saved line
  positions already accumulate across a cell, which is what Hancom writes, render exactly as before
  (#222).
- `hwp compare` names and quotes paragraphs inside table cells instead of printing a blank line. The
  report used to look each paragraph's text up in a flat list of top-level paragraphs while the
  index came from the engine's deep walk, so past the first table the two index spaces diverged. A
  cell difference now prints as `표 0 셀 (1,1) 문단 1: text`, using the same 0-based table numbering
  `hwp edit --set-cell` takes - a table nested inside a caption is unreachable for that editor, so
  it consumes no table number and cannot shift the ones that follow. The structure summary states
  each side's own count of paragraphs inside table cells (`표 내부 문단 4→5 (+1)`), which is
  unmoved by a paragraph that merely migrates between cells, and states a table-count change
  instead of silently dropping the surplus tables (#223).

## [0.16.1]

**Fixed**

- `hwp_put_file` refuses empty `content` instead of reporting a successful upload of a zero-byte
  file. Found in live verification, where a shell step produced an empty string and the tool said it
  had worked; the failure then surfaced as a confusing error from whatever tool read the file next.

**Added**

- `deploy/aws/Dockerfile.agentcore` builds the arm64 image AWS Bedrock AgentCore requires, pinned to
  the v0.16.0 release tarball with its published sha256 verified at build time. It serves
  `0.0.0.0:8000` and omits `--files`, because AgentCore exposes no route but `/mcp`; documents move
  through `hwp_put_file` and `hwp_get_file` instead. Deploying to AgentCore is separate work.

## [0.16.0]

**Added**

- `hwp_put_file` and `hwp_get_file` move documents in and out of a session workspace as base64,
  capped at 512 KiB decoded. Remote deployments could author documents from text but could not
  ingest an existing one: no tool accepted document bytes, and the `/files` route needs an
  out-of-band HTTP request an MCP client cannot make. AgentCore, which exposes `/mcp` and nothing
  else, has no sideband at all. The tool count is now 22; the twenty existing schemas are unchanged.
- A `aarch64-unknown-linux-gnu` release archive, cross-built against the same glibc 2.17 floor as
  the x86_64 Linux one, so `install.sh` and `hwp update` now serve arm64 Linux instead of sending it
  to a source build. Homebrew is unchanged: it does not run on arm64 Linux.

## [0.15.1]

**Fixed**

- `hwp serve` now stops on `SIGTERM` and `SIGINT` instead of ignoring them. The command exists for
  container deployment, where it is usually PID 1, and the kernel does not deliver a signal with
  its default disposition to PID 1 - so a process that installs no handler discards the signal and
  a platform that stops idle containers that way can never stop it. An in-flight request still runs
  to completion; a second signal exits immediately so a long tool call cannot make the process
  unkillable. Windows has no equivalent signal and keeps its existing behavior.

## [0.15.0]

**Added**

- `hwp serve` runs the MCP protocol over HTTP, so the same twenty tools are reachable from a
  container instead of only from a local process. `POST /mcp` carries one JSON-RPC message capped
  at 1 MiB (a request answers `200 application/json`, a notification `202` with no body),
  `GET /mcp` answers `405` because the server never pushes, `GET /healthz` is the readiness probe,
  and `--files` adds `POST|GET /files/{name}` under a 64 MiB per-file and 256 MiB per-workspace
  cap. `--root` is mandatory here, unlike `hwp mcp` where omitting it only warns: a remote
  deployment must never run with unrestricted filesystem access. An inbound `Mcp-Session-Id` is
  accepted and ignored, because session affinity belongs to whatever sits in front.

  The adapter is a private hop by design — it expects a trusted edge to have terminated TLS,
  authenticated the caller and capped the body — which is what let it stay synchronous. The
  dependency decision is recorded in `docs/design/22-remote-mcp-deployment.md` §4: `tiny_http`,
  chosen over an async stack so the workspace keeps its no-tokio, no-SDK stance. The new subtree
  is `ascii`, `chunked_transfer`, `httpdate` and `log`.

**Changed**

- `commands/mcp.rs` became `commands/mcp/{mod,authority,stdio,http}.rs`. The protocol core is now
  transport-independent and expresses file authority through a `FileAuthority` trait, so the stdio
  and HTTP adapters share one implementation rather than forking tool semantics. stdio behavior is
  unchanged: `initialize` and `tools/list` output is byte-identical to v0.14.0 and the process test
  still asserts exactly twenty tools.

**Documentation**

- `docs/design/22-remote-mcp-deployment.md` (and its Korean pair) specifies how the remote service
  is built and hosted, resolving the dependency gate that `20-remote-mcp.md` §8 required. It
  records two amendments to doc 20: the protocol core stays binary-internal for now, and §10's
  writable-path criterion is narrowed for a single-session microVM workspace.
- The bundled `hwp` skill documents the HTTP surface in both languages.

## [0.14.0]

**Added**

- The document-level workflows are reachable over MCP: `hwp_merge`, `hwp_split` and `hwp_compare`
  join the stdio server, taking the tool count from seventeen to twenty. `hwp merge`, `hwp split`
  and `hwp compare` shipped in v0.13.0 as CLI-only commands, so an MCP-only client could not reach
  them at all. Each command grew a password-resolved `execute` alongside its `PasswordArgs`
  wrapper, mirroring `convert::execute_with_options`; `compare` needed it most, because
  `compare::run` reports through stdout and over stdio that stream carries JSON-RPC. `strict`
  follows the CLI default (false) rather than `hwp_convert`'s fail-closed MCP default, because a
  merge always drops the package passthrough of every input after the first — the preservation
  ledger comes back on every call instead. Differences from `hwp_compare` never set `isError`;
  callers read `identical`, since the CLI's diff(1) exit codes have no MCP equivalent.

**Changed**

- Documentation caught up with v0.12/v0.13. The bundled `hwp` skill gains `merge`, `split`,
  `compare` and `lint` in its command quick reference plus the exit-code and preservation-ledger
  conventions; `docs/manual/ai-integrations*.md` gains a cross-client conventions section
  (document-level workflows, the ledger, linting, exit codes, passwords, environment variables);
  the Amazon Quick Desktop runbook gains a table of everything added since its 0.8.3 validation
  baseline, which is kept as the historical Windows record. The stale "16 tools" claim in both
  manuals and the "17 tools" claim in the READMEs, the skill and `20-remote-mcp` are corrected
  together. The READMEs gain `merge`/`split`/`compare` rows and drop the shipped roadmap item, and
  the release checklist gains gates for tool-count, version-pin and bundled-skill drift.

## [0.13.0]

**Added**

- Markdown-to-HWP conversion now maps unordered list depth to the official symbol ladder
  `□ → ○ → - → ·` (saturating at `·` from depth 5), reusing the symbol paragraph shapes so
  list-sourced and paragraph-sourced rungs render identically (#125).

- Heading numbering is selectable per preset: `--preset official`/`--preset report` (including
  the legacy `gian` alias) use the official ladder — `#` stays an unnumbered document title and
  `##`–`#####` get `Ⅰ.` / `1.` / `가.` / `1)` with per-level counters; every other preset and
  bare conversion keep the existing section ladder (`1.` / `1-1.` / `1-1-1.`) (#125).

- The bundled `hwp` skill gains three editing recipes verified against real documents
  (analyze, edit-section, guard), and the hwpx-skill absorption matrix rows are flipped from
  inferred to verified with evidence (#147).

**Fixed**

- `hwp cat --format markdown` now exports numbered list items with their ordinal as a GFM digit
  marker regardless of the engine mark's format (`가.`, `1)`, `㉮`, …), so a markdown round trip
  no longer hardens engine-assigned marks into body text (`가. 가. 대상`); ordinals past
  CommonMark's 9-digit marker limit degrade to a plain bullet (#134).

- `hwp lint` no longer reports false `struct-item-mark` errors on documents generated with an
  official preset — the reconstruction no longer emits engine-assigned marks as literal item
  text, and a regression gate now lints preset-generated documents (#141).

- `hwp edit --verify` no longer fails on real Hancom-authored HWPX documents whose header
  carries explicit no-fill brushes (`winBrush faceColor="none"`) or empty numbering paraHead
  templates: the HWPX writer now round-trips both faithfully instead of dropping the former and
  synthesizing default templates for the latter (#135).

- `hwp fill --set name=@part.md` (part-filling) now id-shifts table/picture caption paragraphs
  too, so part captions referencing off-palette shapes resolve to the grafted header entries
  instead of the template's wrong ones (#169).

- `hwp split --loss-report` now rejects a report path that aliases the input file, matching the
  merge guard; the previous gap let the JSON report silently overwrite the input document
  (#167).

- `hwp split --pages` no longer drops content on multi-section documents: a page range whose
  boundaries live in different sections now produces a fragment spanning those sections
  (intermediate sections carried whole) instead of confining the slice to the start section
  (#162).

- `hwp merge` now id-shifts caption paragraphs (table and picture captions) on both graft paths
  and grafts merged-in `header.bin_data` tables, shifting `BinRef::Id` references so hwp5-sourced
  pictures keep resolving to their own payloads after a merge; exhausting the storage-id space
  records a loss event instead of only a warning (#163, #164).

- `hwp compare` now recurses into table cells and captions, so documents differing only inside
  nested content are no longer reported identical; char-level LCS applies the same
  `MAX_LCS_CELLS` ceiling as paragraph-level LCS, replacing a potential uncatchable OOM abort
  with a graceful refusal (#165, #166).

- `hwp merge` (tier 2) now shifts section-level border-fill references (hwp5
  `page_border_fills_raw` plus the parallel `extras` copies, and hwpx `borderFillIDRef`
  passthrough) by the border-fill offset, so merged-in page borders resolve against their own
  table (#171).

- `hwp merge` no longer consumes object ids for tables with truncated `common_data` payloads,
  so `GsoObjectIdRenumbered` counts and id sequences stay accurate (#172).

- `hwp merge` header id arithmetic is now checked: cumulative collections beyond the u16 space
  fail with a clear error instead of wrapping or panicking (#173).

- `hwp split --strict` no longer refuses publication over page-boundary rounding alone: rounding
  events stay in the `--loss-report` ledger but no longer trip the strict gate or the
  "보존 불가" summary (#174).

- `hwp compare`'s exit-2 error path now prints the same `Error: ...` anyhow termination as the
  other commands instead of a hardcoded Korean prefix (#175).

- `hwp merge` runs cross-format container inspection once per distinct mismatched source format
  instead of once per mismatched input, so reported loss counts no longer inflate with multiple
  mismatched inputs (#176).

- `hwp split` removes stale `stem-NNN.ext` fragments from previous larger runs after a
  successful publication, and fragment names now use the lowercased input extension (#177).

- The `preservation-report-v1` schema now enumerates every preservation code the CLI emits
  (the merge/split codes `document_metadata_superseded`, `document_package_passthrough_dropped`,
  `gso_object_id_renumbered`, and `page_range_paragraph_rounded` were missing), with a locking
  test that fails CI if the schema and the `PreservationCode` wire strings drift apart again
  (#179).

- `hwp merge` (tier 2) now records a typed `section_border_fill_ref_unresolvable` loss event
  when a section's hwpx `borderFillIDRef` passthrough carries a non-numeric value that cannot
  be shifted, instead of silently leaving it pointing at the wrong border-fill table (#180).

## [0.12.1]

**Fixed**

- Label-form fill now preserves explicit adjacent `{{label}}` value-cell precedence even when a
  following data row makes the first row look like a complete table header. Complete multi-column
  headers still resolve below the selected header, and the existing atomic ambiguity, duplicate,
  scope and redacted-diagnostic guarantees remain covered by regression tests.

- `hwp skill export` now rejects symlinked destination components and files for regular exports,
  including the fixed Codex and Claude install targets. It stages a complete regular-file tree and
  publishes it as one directory replacement, restoring the prior tree if publication fails so an
  interrupted export cannot leave a mixed-version skill tree.

## [0.12.0]

**Added**

- `hwp edit --set-cell-by-label "label=value"` fills a uniquely resolved adjacent or header-row
  form value cell. The operation is atomic by default, rejects ambiguous and duplicate targets,
  supports `--label-table` for recursive-table scope, and is available through the typed MCP edit
  surface.

- The bundled `hwp` skill now exports a bilingual native editing crosswalk for inspection,
  anchor-based paragraph editing, data-driven table fill, label-value forms, and the
  validate-plus-render guard workflow. It records explicit limits for section-index, raw-ZIP, and
  structural XML-drift operations rather than claiming unsupported parity.

**Changed**

- `v0.12.0` is the first Phase 2.5 replacement candidate. Its release gate records the tagged
  asset hash, bundled-skill export, released label-fill behavior, and six-template compatibility
  before the old `hwpx` skill retirement can proceed.

## [0.11.0]

**Added**

- Password-protected HWP5 and HWPX input now enters the normal read, convert and render paths when
  the user supplies a password. The CLI supports command-local `--password` and
  `--password-stdin` on `cat`, `convert` and `render`; MCP supports a per-call password on
  `hwp_read`, `hwp_convert` and `hwp_render` without caching it in the session.

- The supported profiles are evidence-bound: HWP5 EncryptVersion 4 CFB streams and the observed
  HWPX ODF AES-256/PBKDF2/checksum profile. Wrong and absent passwords share
  `HWP_PASSWORD_REQUIRED_OR_INVALID`, and certificate encryption, signatures and DRM keep their
  existing typed refusals. Credentials, decrypted bytes and parser details do not enter logs,
  reports or receipts.

- A private-corpus contract, profile-evidence schema and seven-case content-free receipt contract
  gate the feature. The final release candidate passed genuine ASCII HWP5/HWPX baselines, a
  distinct non-ASCII password success, wrong/absent cases for both formats, clean-worktree
  inventories and direct Hancom Office comparison.

**Changed**

- Documentation now matches v0.10.0. The READMEs predated v0.9.0 and v0.10.0 and had become wrong
  rather than merely incomplete: sixteen MCP tools instead of seventeen, `hwp grep` and `hwp lint`
  missing from the command reference, three `cat` formats listed where the MCP table one screen
  below listed five, distribution documents described as refused although they have been read since
  v0.8.7, and a roadmap three of whose six items had already shipped. The official-document
  authoring layer and the DOCX and ODT export paths were documented nowhere at all. All of that is
  corrected, and a new "Official-document authoring" section covers the six profiles, the eight
  templates, the 두문/결문 frame flags, the slots and fill workflow and the ten lint rules.

- `TODO.md` and `TODO.ko.md` are removed. They froze on 2026-07-19, targeted a gitignored directory
  that is absent from any checkout, and described a plan the project no longer follows. The half of
  their content that documents the specification rather than a local transcription became errata
  E-8 to E-10 in `docs/design/19-hwp5-spec-supplement.md`. The public roadmap is now the README
  plus `docs/design/12-feature-gaps.md`.

- Four gap-catalog statuses that committed code contradicted are corrected: GA-2 (reading
  distribution documents, 2026-08-20), GN-3 (`hwp lint`, 2026-08-23), GN-8 (slots spanning runs,
  2026-08-26), and the summary row that still listed GH-3 to GH-5 as pending on the HTML path. The
  design overview's document index, language note and status section were likewise brought back in
  line with the catalog.

**Fixed**

- Non-ASCII passwords saved by Hangul now authenticate with the observed CP949 byte derivation,
  while UTF-8 remains the first candidate and ASCII behavior is unchanged. The independent corpus
  probe confirms the genuine Korean-password HWPX under CP949 and rejects the tested alternative
  encodings; HWP5 uses the same closed candidate list but remains marked as inference until a
  genuine non-ASCII HWP5 is measured.

- Protected native conversion is snapshot-bound and publishes only after source identity,
  container preservation and semantic reread checks agree. This applies to single files, batches,
  Markdown media sidecars and HWP/HWPX output. Batch preloading shares crypto budgets across
  encoding candidates, avoids duplicate decryptions, and enforces format-specific memory bounds.

- HWPX manifest attributes now decode XML entities, and password-unlocked rewrites remove only
  encryption metadata while preserving ordinary manifest registrations for opaque parts. HWP5
  multi-section and distribution ViewText streams are authenticated and parsed rather than being
  limited to `BodyText/Section0`.

- Password handling now bounds HWP5 and HWPX preview reads, aggregate HWP5 CFB1 work, aggregate
  HWPX PBKDF2 work, ciphertext allocation and password stdin. MCP notifications scrub parsed
  passwords before returning, and wrong/absent corpus receipts require the exact stable refusal
  code.

- Owner corpus fixtures, receipt directories and receipt-producing source paths are canonicalized
  before repository-isolation checks, preventing external-looking symlinks from certifying files or
  writing evidence inside the checkout.

- Password-unlocked HWPX entries remain available for every read during one package invocation,
  including the second `version.xml` access. Rewriting a decrypted document also replaces the
  source encryption manifest with the ordinary plaintext manifest, so HWPX-to-HWPX conversion no
  longer publishes plaintext entries under stale encryption metadata or compares authenticated
  opaque plaintext against source ciphertext.

- Password-unlocked HWP5-to-HWP conversion uses the plaintext synthesis path instead of asking the
  source-preserving writer to reopen the encrypted container without a credential. HWPX profile
  validation also caps aggregate PBKDF2 work at eight million iterations before any entry is
  decrypted, preventing a many-entry package from multiplying the per-entry limit into a CPU DoS.
  Strict HWP5 conversion still reports and refuses opaque source streams that plaintext synthesis
  cannot preserve; non-strict conversion records the loss and publishes the authenticated content.

- HWP5 EncryptVersion 4 now caps aggregate CFB1 input at 2 MiB before its bit-level transform
  begins. The genuine baseline uses 1,296 protected bytes, while the new limit bounds a candidate
  document to 16,777,216 AES block operations instead of allowing the 64 MiB memory cap to imply
  hundreds of millions of operations.

- Compressed `BinData` in password-protected HWP5 now follows the ordinary reader's bounded
  try-DEFLATE path before entering the IR. Images therefore remain usable in cross-format output,
  and native HWP synthesis does not double-compress an already-compressed payload.

- An encrypted HWP5 with no supplied password now returns the same stable credential refusal even
  when its EncryptVersion is unsupported. The typed unsupported-profile detail is exposed only
  after a credential is explicitly supplied.

- Owner-corpus validation now checks the resolved credential bytes against the declared ASCII or
  non-ASCII charset before profile discovery. A mislabeled secret can no longer satisfy the
  distinct non-ASCII evidence role, and mismatch errors expose neither the value nor its reference.

- `hwp cat --preview` now authenticates protected HWP5/HWPX before exposing preview text, including
  encrypted HWPX preview entries. `--password-stdin` reads through a 64 KiB cap so an oversized or
  unterminated credential stream cannot grow process memory without bound.

- `hwp fill` can now fill a `{{slot}}` that inline formatting split across text runs, so it fills
  everything `hwp slots` reports. The two commands read a document differently — `slots` walks the
  IR, where a paragraph's characters are already joined, while `fill` rewrites the raw section XML
  — and a name like `{{이*름*}}`, which compiles to `{{이` / `름` / `}}` in three runs, was listed
  by one and refused by the other. Such a placeholder is now coalesced into its first run before
  replacement, so the value inherits that run's character shape.

  A slot still cannot cross a line break or a paragraph boundary: those genuinely end it, and
  joining across them would invent placeholders that are not there. Names nobody asked to fill are
  left byte-for-byte alone.

## [0.10.0]

**Added**

- `--doc-foot 수신자=…` (MCP `doc_foot`) adds the multi-recipient list to the 결문. It is the one
  결문 row emitted only when supplied, so a document that never names it keeps the exact bytes it
  had before the key existed.

**Fixed**

- `hwp new --template gongmun-basic` generated a document byte-identical to `gian-external`: when
  the 두문/결문 fields moved into the frame builder, the recipient line lost the marker that was
  the templates' only difference. `gongmun-basic` is now modelled as what it is — the
  multi-recipient 공문서, whose 두문 reads the fixed `수신자 참조` and whose 결문 carries the
  `{{수신자}}` list (§5 두문 2). Its `{{수신}}` slot is replaced by `{{수신자}}` accordingly. A new
  test fails if any two templates ever generate the same bytes again.

**Changed**

- `hwp new --template <slug>` now produces a fully framed document on its own. A template carries
  the canonical profile it is written for and its native 두문/결문 frames, whose values default to
  the template's own `{{slot}}` tokens — so the one-command form yields real 두문/결문 **tables**
  instead of loose paragraphs, and every field stays fillable (`hwp fill` substitutes inside table
  cells). `--preset` and the frame flags (`--doc-head`, `--doc-foot`, `--notice-head`,
  `--notice-foot`, `--press-head`) now **override** one template default each instead of being
  refused; `--template` and `--from` stay mutually exclusive. Same behavior over MCP `hwp_new`.

  Every slot name the templates previously documented still resolves. `gian-external` and
  `gongmun-basic` additionally gain `{{협조자}}`, and `gongmun-basic` gains `{{접수번호}}`
  `{{접수일자}}`. The `[관인 — 전자문서시스템이 삽입]` and `[결재란 영역 …]` notes are gone from
  the skeletons: the 결재/협조 placeholder rows the 결문 frame renders (D-04) say the same thing
  structurally.

**Fixed**

- The bundled skill guide said an unmatched `hwp fill --set` slot is ignored. It is an error:
  `hwp fill` fails closed and publishes nothing unless `--allow-partial` is given. The guide now
  matches the shipped behavior.

## [0.9.0]

**Added**

- `hwp lint <file>` checks Korean official-document notation and structure on markdown, HWP, HWPX
  or stdin ([#132](https://github.com/STAIxBWLB/hwp-cli/pull/132)). Ten rules across three
  families: `notation-date`, `notation-time`, `notation-money`, `notation-punctuation`,
  `notation-attach-colon`, `notation-attach-number`, `notation-end-dot`, `struct-item-mark`,
  `struct-roman-heading`, `ai-style-marks`. `--profile gongmun|report`, `--json` emitting the new
  `hwp-lint-report-v1` contract, and `--strict` to exit 1 on an error-severity finding. Advisory
  by default: it always exits 0 unless `--strict` is given. Exposed as the MCP tool `hwp_lint`,
  taking the tool count from sixteen to seventeen.
- `hwp new` builds official-document frames from repeatable `key=value` flags
  ([#133](https://github.com/STAIxBWLB/hwp-cli/pull/133)): `--doc-head` and `--doc-foot` for the
  기안문 두문/결문, `--notice-head`/`--notice-foot` for 공고문, and `--press-head` for 보도자료.
  Every frame block is emitted as a table. The 결재란 is not rendered — the approval system owns
  it — so 결재 and 협조 are emitted as placeholder rows, 협조 always on its own row.
- `hwp new --template <slug|한국어 별칭>` creates a document from one of the eight embedded
  skeletons (기안문 내부결재·대외시행, 공문서, 보고서, 사업계획서, 회의록, 공고문, 보도자료), and
  `--list-templates` lists them. Templates and frame flags are mutually exclusive: a template
  already carries its own 두문/결문.
- Tables generated under any official preset now carry a shaded, bold, centered header row and
  content-proportional column widths. `hwp edit --style-tables <preset>` applies the same to an
  existing document and is byte-stable when re-applied.
- `hwp_new` and `hwp_edit` MCP input schemas cover the new frame, template and table-styling
  arguments.

**Changed**

- The `gian` deprecation note now names `official`, the canonical preset key, instead of pointing
  at the second alias `gongmun`.

**Removed**

- The `gaejosik` official-document profile and its `개조식` alias
  ([#131](https://github.com/STAIxBWLB/hwp-cli/pull/131)). 개조식 is a writing style — the
  noun-form sentence ending used inside 보고서·계획서 and 내부결재 bodies — not a document class,
  and the profile's five typography fields could not express it. Its emitted document header was
  identical to `notice`; the two differed only by a header/footer margin with no cited source. The
  canonical set is now the six document types: `official`, `report`, `plan`, `notice`, `minutes`
  and `press`. `--preset gaejosik` and the MCP equivalent fail with a message naming the profile
  to use instead.

**Fixed**

- `hwp lint` no longer aborts the process on non-ASCII digits. The regex crate's `\d` is
  Unicode-aware, so a full-width `２０２６. ８. ２０.` matched the date candidate and then panicked
  in `parse::<u32>()`, taking down the CLI and the MCP server on a single line of user markdown.
  All six digit classes are pinned to ASCII, which is also what 편람 §6 requires.
- `hwp lint` no longer accepts a truncated Korean amount reading. `금113,560원(금` suppressed
  `notation-money` because the check was a prefix test; §6 requires the complete `(금…원)`
  parenthetical.
- `hwp edit --style-tables` on an already-styled document publishes an unmodified file instead of
  failing. Zero edits was indistinguishable from "no table matched", so the second of two
  identical runs errored.
- A horizontally merged cell is given the summed width of every column it spans, not just its
  starting column's.
- The HWPX patch writer no longer stamps the wall clock onto entries it rewrites. Two identical
  edits a second apart produced different bytes, which broke byte-stability guarantees and made
  the same input look non-deterministic across runs.

**Verification**

- CI green on ubuntu, macOS and Windows for every merged PR, plus the pinned-toolchain lint,
  PDF-parity runner and structured-corpus gates.
- Twenty artifacts covering frames, both writers, all six presets, the styled/unstyled pair and
  all eight templates were opened in genuine Hancom Office 12.30.0 build 6446 on macOS 26.6.2:
  twenty windows, no repair or damage dialog. Twenty content-free
  `hancom-verification-receipt-v1` receipts were recorded privately and schema-validated. This is
  a bounded structural and application-acceptance claim, not a pixel-parity claim.

**Known issues**

- `hwp cat --format markdown` writes a level-2 item as `- 가. 대상`, a bullet plus the
  engine-assigned mark as literal text, so a markdown round trip hardens the mark into the body
  ([#134](https://github.com/STAIxBWLB/hwp-cli/issues/134)).
- `hwp edit --verify` can fail an edit/re-read semantic-hash comparison on some Hancom-authored
  HWPX documents ([#135](https://github.com/STAIxBWLB/hwp-cli/issues/135)).

## [0.8.8]

**Added**

- A bundled bilingual Korean official-document skill tree with an authoring guide,
  regulation reference, and eight Markdown templates
  ([#126](https://github.com/STAIxBWLB/hwp-cli/pull/126)).
- Evidence-backed eight-level official numbering for HWPX and native HWP5:
  `1.`, `가.`, `1)`, `가)`, `(1)`, `(가)`, `①`, and `㉮`, including the
  verified post-`하` continuation. Seven canonical profiles are available:
  `official`, `report`, `plan`, `notice`, `minutes`, `gaejosik`, and
  `press`.
- Per-side `hwp new` margin overrides and matching `hwp_new` MCP fields. CLI and
  MCP share canonical preset aliases, range/content-area validation, and atomic
  no-publication behavior.

**Changed**

- Official authoring now fails closed before publication when native HWP5 input
  requests an unproven list topology, non-default start, continuation range, or
  depth. HWPX keeps its broader supported list-start semantics.
- Official profile defaults now use A4 top/bottom/left/right margins of
  20/10/20/20 mm, with profile-specific typography, header/footer bands, and
  bottom-center `- N -` page numbering where enabled.

**Fixed**

- Native HWP5 paragraphs now persist the observed zero-based list-level binding
  in `PARA_SHAPE`; without it Hancom displayed every nested level as decimal
  level one despite valid numbering definitions.
- Ordered-list start parsing no longer narrows values above `u32::MAX` or
  overflows while formatting later markers. Nested table and materializable
  control lists now share the same evidence-bound continuation checks.
- The private Hancom verification-set generator is fail-fast, publishes its index
  only after all fourteen documents validate, and rejects repository or
  symlink-resolved repository destinations.

**Verification**

- The seven-profile HWP/HWPX matrix, code review, security audit, and CI passed.
  Fourteen private artifacts were opened in genuine Hancom Office and passed
  hash-bound certification. This is a bounded structural and application-
  acceptance claim, not a pixel-parity claim.

## [0.8.7]

**Added**

- Hancom distribution documents (배포용문서) are now read: `hwp cat`, `hwp convert` and
  `hwp render` accept them, decrypting the ViewText streams and feeding the result through
  the normal read path, with the unwrap announced on stderr
  ([#116](https://github.com/STAIxBWLB/hwp-cli/pull/116)). Verified against 11 genuine
  corpus documents at HWP 5.1.0.1 and 5.1.1.0. The source-preserving edit path
  (`hwp edit`, `hwp fill`) still refuses these documents — their content lives in ViewText
  streams rather than BodyText, so there is no source structure to rewrite against; convert
  to an ordinary format first to edit.
- Protected documents are refused by name instead of failing downstream
  ([#116](https://github.com/STAIxBWLB/hwp-cli/pull/116)): password-encrypted,
  certificate-encrypted, certificate-DRM, DRM-protected and digitally signed HWP5 documents,
  and password-encrypted HWPX packages (which previously surfaced as an XML parse error),
  each with a message naming the condition and suggesting a remedy. The certificate, DRM and
  signature branches are **unverified against a genuine file** — no such document was
  obtainable, so what is established is that the header bits are parsed and branched on, not
  that Hancom sets them in the situations their labels name.

**Changed**

- Writing a formerly-distribution document out to a different format produces an
  unprotected output, because the writer synthesizes a fixed attribute value for every
  output; the tool now warns about this on stderr at read time
  ([#116](https://github.com/STAIxBWLB/hwp-cli/pull/116)). A same-format
  `hwp convert --to hwp` remains a byte-identical copy and keeps the protection bit.

**Fixed**

- Paragraph line-break settings (`breakSetting`) now survive hwp5 → hwpx conversion: the
  hwpx writer derives them from the paragraph shape instead of emitting a fixed literal
  ([#116](https://github.com/STAIxBWLB/hwp-cli/pull/116)).

## [0.8.6]

**Changed**

- **Text metrics now follow Hancom's own rules, so rendered geometry changes for every
  document.** Three shaping rules were wrong at once, all of them invisible on full-width
  Hangul because a 1.0 em advance makes the competing readings identical
  ([#108](https://github.com/STAIxBWLB/hwp-cli/pull/108), rule B9 in
  `docs/design/07-hangul-compat-rules.md`):
  자간 (letter spacing) scales each glyph's own advance — `advance * (100 + pct) / 100` —
  instead of adding a fixed fraction of the font size; a clear `글꼴에 어울리는 빈칸`
  (CHAR_SHAPE bit 25) means a space takes a fixed half em rather than the font's space glyph;
  and `useKerning` off now disables the `kern` feature, which the shaper enabled by default.
  Latin text is what separates the readings: an 11pt 자간 -10% word measures 32.07pt in the
  Hancom oracle, 31.99 under the new rules and 29.52 under the old. On the public one-page
  Hancom oracle the raster distance drops from `bad_pixel_pct` 0.01792 / MAE 2.87 to
  **0.00569 / 0.75**.
- Table rows keep the height the document stores when their cells carry a cached line layout;
  our own measurement no longer grows them, because growing one row moves every row below it
  and the page fragments after it ([#109](https://github.com/STAIxBWLB/hwp-cli/pull/109)).
  Cells without a cached layout — documents this tool authors — keep the measurement pass.
  A cell whose content exceeds its stored row is reported as the new typed warning
  `table_cell_content_overflow`; the content is still drawn.
- A table row split across pages is now closed with its own horizontal edge on each page, the
  way Hangul draws it, at real page crossings only ([#109](https://github.com/STAIxBWLB/hwp-cli/pull/109)).

**Fixed**

- The hanging indent (내어쓰기) is placed **inside** the text area
  ([#106](https://github.com/STAIxBWLB/hwp-cli/pull/106)). A genuine `line_seg` stores only the
  paragraph's left margin in `horzpos`, never the first-line indent, so every list paragraph was
  drawn one hanging width (14–18pt in the measured corpus) left of Hangul's position, with the
  marker a further marker width to the left. Alignment and wrap widths are now measured against
  the width left after the indent, and the lineseg synthesizer breaks lines against the same
  width.
- Page numbers render again where documents carry the control in a nested paragraph list — a
  text box or shape rather than the body flow — and the number is placed in the header/footer
  band instead of over the paper margin
  ([#107](https://github.com/STAIxBWLB/hwp-cli/pull/107)).

**Added**

- Over-height CELL table rows paginate at cached line boundaries
  ([#102](https://github.com/STAIxBWLB/hwp-cli/pull/102)).
- A privacy-safe font identity gate: the render report publishes hash-only requested/resolved
  font identities, weight state, face index and resolution completeness
  ([#103](https://github.com/STAIxBWLB/hwp-cli/pull/103)).
- Certification gained preservation and Hancom-open evidence checks, including the closed
  `hancom-verification-receipt-v1` schema
  ([#104](https://github.com/STAIxBWLB/hwp-cli/pull/104)).
- A PDF-parity manifest may declare `gate_exclusions`: every gate is still measured and echoed,
  and only eligibility is relaxed ([#105](https://github.com/STAIxBWLB/hwp-cli/pull/105)).

**Parity status**

Epic [#90](https://github.com/STAIxBWLB/hwp-cli/issues/90) closed with this release. The private
composite profile passes `page_count`, `media_box`, `render_issues` and `determinism`. Four gates
are declared exclusions in that private manifest and are **not** claimed by this release:
`fonts` (the oracle itself substitutes, following the document's own `substFont`, so
"substitution-free" is unreachable for that case), and `text`, `raster`, `roi` — measured at
1/13 pages byte-equal (the differences are pagination, not characters), `bad_pixel_pct`
0.1418–0.2332, and 3 of 4 ROIs passing. The distance and its known causes are recorded in
`docs/design/21-pdf-parity.md` §4.6 and tracked in
[#110](https://github.com/STAIxBWLB/hwp-cli/issues/110). This release makes no Hancom pixel
parity claim.

## [0.8.5]

**Added**

- Bounded WMF vector image rendering
  ([#90](https://github.com/STAIxBWLB/hwp-cli/issues/90)). WMF picture binaries
  (the Windows Metafile exports Hancom produces for complex figures) previously
  failed raster decode in every backend and rendered as magenta placeholders.
  A new pure-Rust WMF interpreter (`hwp-render/src/wmf.rs`) now expands the
  observed record subset — window/viewport state, DC stacks, pen/brush/font
  objects, polygons and polylines with even-odd or winding fills, DIB blits
  (including 1-bpp mask + color transparency pairs, with dithered pattern
  brushes approximated as density-blended solids), and CP949 `ExtTextOut`
  text resolved through the normal font pipeline — into display-list items at
  layout time, so PDF, PNG, and SVG all render them. Records outside the
  bounded subset are bounded-skips with the typed
  `wmf_unsupported_record_omitted` issue; malformed streams fall back to the
  placeholder with `wmf_parse_invalid_placeholder`. Neither counts as parity
  success. Adds the `encoding_rs` dependency (pure Rust, CP949 decode).

- HWPX container (`hp:container`) rendering
  ([#90](https://github.com/STAIxBWLB/hwp-cli/issues/90)). The hwpx reader now
  parses container children into `gso_shapes` plus a new
  `GenericControl.container_box` (container origin, size, and treat-as-char),
  recursing into nested containers with accumulated offsets, and the renderer
  draws the child shapes at the container origin and lays container text out in
  the container box — so grouped drawing objects render in PDF, PNG, and SVG
  instead of being counted as `unsupported_control_omitted`. The verbatim raw
  XML remains the reserialization source of truth, so same-format rewrites stay
  byte-identical; hwpx→hwp5 conversion keeps the typed
  `OpaqueControlUnrepresentable` failure.

- Deep table cloning
  ([#78](https://github.com/STAIxBWLB/hwp-cli/issues/78)). `--clone-table
  "SOURCE_TABLE=>ANCHOR[=>blank|keep]"` (MCP `clone_table` with
  `source_table`/`anchor`/`text_mode`) deep-copies a table — geometry, merge
  topology, widths, borders, fills, and styles — and inserts the clone after the
  anchor paragraph. `blank` (default) keeps one empty styled paragraph per cell
  and drops all source text and content controls; `keep` also clones nested
  tables and pictures, remapping every paragraph/control/object instance ID
  above the document maxima and reusing binary assets in place. Keep mode aborts
  atomically on opaque controls (fields, equations, text boxes) whose raw
  identity bytes cannot be safely remapped; every failure mode publishes
  nothing.

- Positioned, counted table row/column insertion
  ([#77](https://github.com/STAIxBWLB/hwp-cli/issues/77)). `--add-row` now accepts
  `TABLE[:AT[:COUNT[:TEMPLATE_ROW]]]` and `--add-col` accepts `TABLE[:AT[:COUNT]]`
  (`AT` omitted or `end` appends; a numeric `AT` inserts before that row/column).
  MCP `add_row`/`add_col` gained the matching optional `at`, `count`, and
  `template_row` fields. Insertion validates the logical grid first, extends merges
  crossing the boundary, never creates a cell under a covering span, and projects
  styles for new blank cells from the visible cell at `TEMPLATE_ROW` — so merged
  tables (including rows covered by vertical merges) now work, with text never
  cloned. Every failure mode (bad bounds, `COUNT` 0, u16 overflow, invariant
  violation) publishes nothing.

- Cross-format loss detection and an explicit typed loss report for `hwp convert`
  ([#90](https://github.com/STAIxBWLB/hwp-cli/issues/90)). Cross-format native conversion
  now inventories package/container-level assets the IR cannot carry: HWPX extra package
  entries (DocOptions, original META-INF overrides, scripts) lost on the way to HWP, and
  the hwp5 XMLTemplate/DocHistory pass-through slots lost on the way to HWPX. These are
  emitted as content-free typed events, so `--strict` cross-format conversion now fails
  closed on them, and the new `--loss-report <PATH>` flag publishes the
  `hwp-preservation-report-v1` ledger as JSON (schema-validated, empty-but-valid on a
  lossless run) even when strict mode rejects the output.

- Lossless HWPX package round-trip and package-surgical same-format editing
  ([#90](https://github.com/STAIxBWLB/hwp-cli/issues/90)). The hwpx reader retains
  verbatim XML for run-level controls the IR does not model
  (`GenericControl.hwpx_raw_xml`, e.g. `hp:container`) and the writer re-emits it, so an
  opaque control survives a full rewrite. Package entries the writer does not regenerate
  (original META-INF overrides, DocOptions, `Contents/memoExtended.xml`, extra previews)
  ride the new `Document.hwpx_extra_entries` slot, and unreferenced BinData entries pass
  through instead of being dropped, listed in the regenerated content.hpf manifest. Every
  same-format HWPX→HWPX `hwp edit` operation now goes through
  `hwpx::patch::rewrite_document_staged`: only the dirty content entries (header.xml,
  content.hpf, section*.xml, decided by before/after IR comparison) are reserialized from
  the IR, every other ZIP entry is raw-copied byte-for-byte, and inserted images append as
  new BinData entries with the original OPF manifest ids preserved. Two latent writer
  fidelity bugs fixed en route: the inline `hp:pic` zOrder and the no-border lineShape
  color now round-trip instead of being hardcoded.

- Captions, endnotes and odd/even furniture, the ninth and final step of the PDF parity
  roadmap ([#79](https://github.com/STAIxBWLB/hwp-cli/issues/79)). Table, picture and shape
  captions are parsed end to end (GB-13): a new `Caption` IR (side, direction, gap, width,
  paragraphs) on `Table`/`Picture`/`GenericControl`, hwp5 caption LIST_HEADER
  discrimination per pyhwp's `TableCaption`/`GShapeObjectCaption` model with re-synthesis,
  hwpx `<hp:caption>` round-trip, shape-caption preservation, reading-order text extraction,
  and caption block placement by side and gap in the renderer. Endnotes leave the anchor
  page: footnotes keep their per-page bottom placement while endnotes accumulate
  section-wide and paginate through a closing block without colliding with last-page
  footnotes (GG-14). Odd/even headers and footers are selected by printed page parity from
  each control's preserved apply value (BOTH/EVEN/ODD); absent apply data defaults to BOTH,
  while parity-only entries do not leak onto the opposite page (GG-16).

- Image and fill fidelity, the eighth step of the PDF parity roadmap
  ([#79](https://github.com/STAIxBWLB/hwp-cli/issues/79)). `Item::Image` gained its contract
  change — crop, flip, rotation, brightness, contrast — parsed from the hwp5 picture record
  and the hwpx `hp:pic` attributes and honored by the png (Transform + pre-crop), pdf (matrix
  + clip) and svg (transform + clipPath) backends; the pdf JPEG fast path and the svg
  zero-copy embed are kept when no pixel effect applies (GG-15). Picture effects (spec tables
  108 to 116) are parsed and surfaced as the typed `picture_effects_unsupported` render
  warning rather than rendered. Cell, paragraph and character backgrounds now honor hatch and
  gradient fills via the new `Fill::Hatch` (png segments, svg `<pattern>`, pdf flattened
  lines) and the existing gradient support (GG-7). Ellipses converted to arcs render as
  arcs/pies/chords through the axis-vector `ellipse_arc_path` (GG-23).

- Advance-affecting fidelity batch plus the single re-baseline, the seventh step of the PDF
  parity roadmap ([#79](https://github.com/STAIxBWLB/hwp-cli/issues/79)). Inline control
  characters now carry width: HYPHEN shapes a real `-`, NB_SPACE takes the space advance
  without adding a wrap opportunity, and FW_SPACE gets a fixed 1em advance (GG-20).
  Justification distinguishes justify/distribute/divide: distribute includes the trailing gap,
  divide excludes it, and both stretch the last line (GG-3; last-line semantics await Hancom
  confirmation). Letter spacing is computed in the HWPUNIT integer domain with half-up
  rounding (GG-4). Synthesized line spacing honors all four modes via the version-aware
  `line_spacing_type`: ratio, fixed (exact, no clamp), margin-only and minimum (GG-18). The
  golden gate `MAX_BAD_PIXEL_PCT` tightens 0.60 to 0.30 as the re-baseline promise; the first
  committed scoreboard validates or adjusts it.

- Character decoration fidelity, the sixth step of the PDF parity roadmap
  ([#79](https://github.com/STAIxBWLB/hwp-cli/issues/79)). Emphasis dots (CharShape attr bits
  21 to 24) render per glyph in all 13 documented kinds and round-trip through hwpx
  `symMark` (GG-8). Underline shapes — dash family, double/weighted offsets, and cubic wave
  paths — plus the above-character underline kind apply via the new `decor_strokes` table in
  `hwp-render/src/border.rs` (GG-9). Strikethrough shapes (bits 26 to 29) share the same table
  and round-trip in hwpx (GG-10). Character shadows now use the real `CharShape.shadow_gap`
  percentage offset in the png, svg and pdf backends (GG-11). Character-level borders and
  backgrounds (`CharShape.border_fill_id`) render per run, background emitted before the
  glyphs (GG-22). Decoration metrics are initial placeholders pending the Hancom verification
  round.

- Border line-type fidelity, the fifth step of the PDF parity roadmap
  ([#79](https://github.com/STAIxBWLB/hwp-cli/issues/79)). Cell, paragraph, page and diagonal
  borders now honor `BorderLine.line_type` via the new `hwp-render/src/border.rs` helper: the
  dash family (DASH/DOT/DASH_DOT/DASH_DOT_DOT/LONG_DASH, CIRCLE approximated as DOT) renders
  through `Stroke.dash`, and the double family (DOUBLE_SLIM/SLIM_THICK/THICK_SLIM/
  SLIM_THICK_SLIM) renders as offset parallel strokes — the weight split is an approximation
  pending Hancom verification. Every border emit site migrated from `Item::Line` to
  `Item::Path`, and `Item::Line` was deleted from the display list and all three backends.
  HWPX column divider lines (`hp:colLine`) now round-trip and render between column bands
  (GG-17; the hwp5 coldef divider parse is deferred — byte offsets unconfirmed). hwp5 raw-path
  shapes apply dash patterns and arrowheads, previously wired only to the hwpx path (GG-21).
  Resolves GG-5, GG-6 and the line-type part of GG-24.

- Hancom baseline parity scoreboard, the fourth step of the PDF parity roadmap
  ([#79](https://github.com/STAIxBWLB/hwp-cli/issues/79)). `scripts/pdf-parity.sh run` scores
  every manifest case against a local Hancom-exported oracle PDF with the five-metric set of
  docs/design/21-pdf-parity.md §3: `pdffonts` embedded/subset/unicode flags, `pdfinfo` page
  count, per-page normalized `pdftotext -layout` equality, and `dx`/`dy`/`ink_ratio` +
  `bad_pixel_pct`/`MAE` from rasterizing both PDFs with the same `pdftoppm -png -r 150`, and
  writes schema-validated numeric scoreboards (names, SHA-256 and numbers only, no local
  paths) under `fixtures/pdf-parity/public/scoreboard/`. Manifest, Poppler, font-file, and
  source/oracle pins are verified before rendering. Cases with a page-count delta, missing
  coverage, any font substitution, or a PDF font contract violation are recorded but marked
  unscored (F1 gate). `scripts/pdf-parity.sh selftest` verifies the harness without an oracle,
  and `hwp diff` gained `--format json`
  (contract `hwp-diff-report-v1`) plus `--ours-png` for raster-vs-raster comparison. The
  Hancom baseline exports and the first committed numbers are owner actions;
  `fixtures/golden/README.md` documents the per-case procedure.

- PDF parity groundwork for Hancom Office 2024 equivalence
  ([#79](https://github.com/STAIxBWLB/hwp-cli/issues/79)). The renderer now reads
  `LineSeg.flags` bit0/bit1 (page-first / column-first line) as the first-class page/column
  break signal for Hancom-saved documents, keeping the `v_pos` reset heuristic only as the
  fallback for synthesized linesegs. The structured corpus run additionally renders every case
  to PDF under the pinned font and asserts page-count parity with the PNG backend, a full
  GID round-trip through the emitted ToUnicode CMap, and two-run byte determinism; PDF
  artifacts are pinnable in the corpus schemas. `hwp render` now prints a font-coverage line
  (matched/substituted/missing/subset-fallback) and warns that no parity figure may be
  published from a substituted-font render. The durable contract — oracle, five-metric set,
  thresholds, font gate, data policy and non-goals — is
  [docs/design/21-pdf-parity.md](docs/design/21-pdf-parity.md).
- Outline numbering and PDF document metadata, the third step of the PDF parity roadmap
  ([#79](https://github.com/STAIxBWLB/hwp-cli/issues/79)). Outline paragraphs (head_type 1) now
  render the default fixed per-level markers (`1.` / `가.` / `1)` / `가)` / `(1)` / `(가)` / `①`),
  including inside text boxes and without consuming counters for empty paragraphs. Custom outline
  definitions and sequences beyond the known 14 Hangul markers remain GG-12 oracle work. Emitted
  PDFs now carry the contracted document-level surface: PDF 1.4 header,
  `/Lang (ko-KR)`, `/PageLayout /SinglePage`, `/MarkInfo <</Marked false>>`, XMP `/Metadata`,
  `/OutputIntents` with the official ICC Registry sRGB2014 profile, and an `/Info` dictionary
  limited to Author, Creator, Producer, CreationDate, ModDate and PDFVersion, sourced from
  document metadata only (including pre-1970 FILETIME; two-run byte determinism preserved).
  ToUnicode mappings now preserve complete shaping-cluster source sequences, wrapped-run text,
  combining text and distinct Unicode aliases that share one source-font GID.
- Table page splitting with header-row repeat, the second step of the PDF parity roadmap
  ([#79](https://github.com/STAIxBWLB/hwp-cli/issues/79)). A table taller than the remaining
  body space no longer clips silently at the media box: `pageBreak=NONE` pushes it wholesale to
  the next page, `TABLE`/`CELL` split it at row boundaries (cell-internal splitting is
  approximated as row-boundary splitting), and `repeatHeader` redraws the leading all-header-cell
  rows at the top of every continuation page. Row-spanning cells are kept intact by excluding
  boundaries that cross them. Tables treated as characters never split ("one character"). Splits
  and oversized indivisible row bands are reported as typed render issues
  (`table_split_across_pages` info, `table_row_too_tall_clipped`). Hancom Office oracle comparison
  remains pending, so this does not yet certify output parity.

**Changed**

- The Linux release asset is now cross-built with `cargo-zigbuild` against a glibc 2.17 baseline
  instead of natively on the ubuntu-24.04 runner. The native build required `GLIBC_2.39`, so it
  could not run on serverless runtimes (Vercel's Node runtime and AWS Lambda are Amazon Linux 2023,
  glibc 2.34) and downstream projects had to hand-build and vendor their own binary. The asset name,
  archive layout and `.sha256` scheme are unchanged, so `scripts/install.sh`, `hwp update` and the
  Homebrew formula keep working as before; the release workflow now asserts the floor stays at
  `GLIBC_2.17`. No other platform's build changed.

**Fixed**

- Synthesized line spacing misread the margin-only mode (2) as a ratio and clamped the fixed
  mode (1) to the base height; fixed is now exact `value/2` (overlap by design) and
  margin-only is `base + value/2`.

- Above-character underlines (CharShape underline kind 3) were dropped entirely because
  `has_underline()` only recognized kind 1; the renderer now switches on the kind.

- Tab advance disagreement between line breaking and placement: `items_width` and
  `compute_linesegs` used a floor-only 40 pt rule while `place_wrapped` honored explicit tab
  stops, so width estimates diverged from actual placement whenever a paragraph defined tab
  stops. All three now share `tab::next_tab` (explicit stops first, 40 pt default as the
  fallback).

- Objects (tables, pictures) anchored to a page-spanning paragraph were placed on the final page
  at the stale first-page y coordinate; the anchor is now re-bound to the new page's flow
  position at every cached-lineseg page break.

## [0.8.4]

**Fixed**

- Amazon Quick Desktop Windows guidance now uses a dedicated
  `%USERPROFILE%\AppData\LocalLow\hwp-quick-workspace` MCP root. Quick starts local MCP children at
  Low mandatory integrity, so discovery can succeed under a normal Medium-integrity `C:\TEMP`
  root while the first atomic document write still fails with `Access is denied (os error 5)`.

## [0.8.3]

**Fixed**

- CI no longer re-runs platform-independent gates on every OS, nor the whole test matrix on
  every tag: `ci.yml` runs fmt, clippy, and the structured-corpus gate once in an ubuntu `lint`
  job and only `cargo test --workspace` in the 3-OS `test` matrix, and `release.yml` verifies the
  tagged commit's already-green CI via the check-runs API instead of re-running it. The ubuntu
  test step also drops from ~15 minutes to ~2: render tests now resolve glyf-outline Nanum TTFs
  instead of CFF Noto CJK fonts, and the dev profile builds ttf-parser/rustybuzz/tiny-skia with
  opt-level 2 (release binaries unaffected).

## [0.8.2]

**Added**

- A bilingual, copy-paste Amazon Quick Desktop runbook now covers Windows binary verification,
  connector import, skill and agent setup, an end-to-end create/validate smoke test, daily file
  staging, and symptom-driven recovery for quoting, stale tool IDs, auto-disable, rendering, and
  sandbox path failures.

**Fixed**

- Amazon Quick Desktop on Windows: keep canonical MCP paths in verbatim form for sandbox
  authorization, then use ordinary drive/UNC spelling for filesystem I/O only when every component
  has equivalent Win32 semantics. Paths with trailing dots/spaces, reserved device names, or other
  verbatim-only semantics remain verbatim or fail closed. This removes the verbatim-path failure
  without weakening root containment. Also document separate JSON arguments and recovery from the
  `Access is denied` handshake loop that causes Quick to auto-disable the connector.

## [0.8.1]

**Added**

- Amazon Quick Desktop integration: `hwp skill export --install amazon-quick` installs the
  publish-safe bundled skill into the active Quick profile, with explicit profile ID or absolute
  path override, registry validation, and symlink-safe profile-relative writes.
- Amazon Quick documentation now covers Desktop stdio setup and all 16 tools, agent/skill
  publishing, troubleshooting, and the Quick Web limitation. The future authenticated Streamable
  HTTP, tenant isolation, and artifact model remain design-only in `docs/design/20-remote-mcp.md`
  and issue #52.

**Fixed**

- Release workflow: `update-formula` no longer pushes the Homebrew formula commit directly to
  main — branch protection rejects the Actions token (first seen on the v0.8.0 tag). The job
  now opens a `brew/formula-vX.Y.Z` PR and enables squash auto-merge; when the repository has
  no auto-merge or required checks never run for a token-created PR, the PR stays open for a
  human merge. `scripts/update_formula.sh X.Y.Z` remains the local recovery path.

---

## [0.8.0]

**Added**

- MCP server: `--root <dir>` (repeatable) sandboxes every path-typed tool argument — reads,
  writes, nested `insert_image`/`seal`/`parts` paths, compose/template `base_dir`, per-call
  `font_dir`, and the certify report directory. Roots are canonicalized at startup (a missing or
  unreadable root fails fast); write guards reject `..` components and close the
  symlink-overwrite escape. With no `--root` the server is unrestricted as before and prints a
  one-line stderr warning at startup. (#50)
- MCP protocol negotiation: `initialize` echoes the client's `protocolVersion` when it is one of
  `2025-06-18` / `2025-03-26` / `2024-11-05`, and otherwise replies with the latest supported
  version. (#50)
- Compose/template asset hardening: the MCP `--root` sandbox now also binds spec-internal asset
  references. DocumentSpec v1/v2 image and visual assets fail with
  `asset_snapshot_outside_roots`, and TemplateSpec `reference_hwpx` packages fail with
  `reference_outside_roots`, unless the resolved file sits under at least one root — so a spec
  cannot reach files outside the sandbox even when `base_dir` itself is attacker-influenced.
  The binding is verified against the opened file handle rather than the request pathname,
  closing the rename-swap race between the path check and the open. CLI and corpus callers
  pass no roots and behave exactly as before. (#53)
- MCP `hwp_edit` typed-operation parity: the seven edits that existed only as CLI string flags
  are now structured JSON arguments — `add_table` (`[{anchor, rows: [[...]]}]`), `set_para`
  (`[{pattern, line_spacing_pct | line_spacing_pt, indent_mm, left_mm, right_mm, top_mm,
  bottom_mm}]`), `set_page` (a single object: `width_mm`/`height_mm`/`margin_*_mm`/
  `orientation`), `delete_image` (`[{anchor}]`), `delete_table` (`[{index | anchor}]`, exactly
  one of the two), and `delete_field`/`delete_bookmark` (`[{name}]`). They run through the same
  strict, atomic, re-read-verified edit path as the CLI with identical applied/unapplied
  semantics. (#50)
- Edit `--verify` (and therefore MCP `hwp_edit`) now accepts `add_table` and image deletion:
  the semantic canonicalizer gained the exact HWPX writer projections for freshly synthesized
  tables (page-break/repeat-header attr and the inline default placement) and for bin streams
  no control references anymore (the HWPX writer only embeds referenced streams), instead of
  failing the re-read comparison. (#50)
- MCP read/convert/render parity + new `hwp_grep` (16 tools total) (#50): `hwp_read` gains
  `html`/`csv` formats, `with_header_footer`/`with_hidden`, and `with_segments` (markdown-only;
  segments are filtered to the paginated window but keep absolute offsets). `hwp_convert` gains
  explicit `to`, `font_dir`, `media_dir` and header/footer/hidden options — and PDF conversion
  now actually receives the configured font directories instead of an empty list. `hwp_render`
  gains `format` (png/svg/pdf), a `pages` range spec (mutually exclusive with the legacy `page`),
  and `output_path` to write PNG/SVG/PDF files and return metadata instead of base64 (the escape
  hatch from the 16 MiB response cap; single-page base64 PNG stays the default). The new
  `hwp_grep` tool searches paragraph text and returns `{matches, count, truncated}` — zero
  matches is a normal result.
- First-class agent skill (#51): the canonical `skills/hwp/SKILL.md` (command quick reference,
  MCP server usage, safety rules) is committed and embedded in the binary;
  `hwp skill export [-o DIR]` materializes it, and `--install claude-code|codex` writes it to
  `~/.claude/skills/hwp/` or `~/.codex/skills/hwp/`. The file is English-only by design — it
  is consumed by agents, and one canonical language avoids bilingual double-maintenance.
- Release packaging + AI integration docs (#51): every tag now also publishes
  `hwp-skill-claude-web.zip` (+ `.sha256`) — SKILL.md, a bootstrap script and the bundled
  Linux x86_64 binary, because the claude.ai sandbox network is registry-restricted and cannot
  download the binary at runtime — and `docs/manual/ai-integrations.md` (English canonical,
  Korean pair) documents per-client setup: Claude Code/Desktop, Codex CLI/cloud, Kiro/Kimi,
  claude.ai skill upload, and Amazon Quick Suite (convert to docx/pdf and upload; remote HTTP
  MCP tracked in #52).

**Fixed**

- Markdown/HTML image references are now bound to the MCP `--root` sandbox (#56, the gap left
  over from #53): `hwp_new` markdown input and `hwp_fill` part files fail closed when a
  referenced image resolves outside every root — whether by absolute path or a `../` escape —
  instead of following the reference and embedding the file. The check shares the
  canonicalized startup roots with the tool-argument guards, runs before any read, and its
  error does not leak the resolved path. CLI callers and root-less servers pass no roots and
  keep the previous degrade-to-alt-text behavior exactly.
- Markdown export: footnotes referenced inside an HTML-fallback table emitted their definition
  as a `<div class="hwp-footnote">` block, which the importer contract rejects — the footnote
  body was dropped in the `cat --format markdown` → `new --from` round-trip. Definitions are now
  always emitted as GFM footnote syntax (`[^N]: body`), and the importer reattaches `fnref`
  markers inside HTML fragments to those definition bodies as real footnote/endnote anchors, so
  the round-trip preserves the note (and no longer leaks a dangling `#fn-N` hyperlink). (#47)

---

## [0.7.1]

**Fixed**

- DOCX export: Word opened the result in Compatibility Mode and reported accessibility as
  unavailable. The package carried no `word/settings.xml`, so Word fell back to the 2007 content
  model; the part is now emitted with `compatibilityMode` 15 (Word 2013+). Found by the first
  real-hardware check of the writer on Word 16.111.2 for macOS — the structural gates could not
  see it. That same session confirmed the v0.7.0 output otherwise opens correctly: no repair
  dialog, correct heading sizes, correct colspan/vMerge tables.

---

## [0.7.0]

**Added**

- DOCX export (GJ-1): `convert --to docx` writes OOXML from the IR (`hwp-convert::docx`) —
  paragraphs with Heading styles, run properties (font, size, color, shade, letter-spacing,
  super/subscript), para alignment/spacing/indents, tables with gridSpan/vMerge and nesting,
  embedded images, hyperlinks, numbering lists, footnotes/endnotes, and page setup from
  SectionDef. Equations fall back to script text. DOCX input stays open (L-tier).

**Fixed**

- DOCX export: Word rejected or misrendered documents produced by the first GJ-1 writer.
  `w:pPr` and `w:rPr` children are now emitted in `CT_PPr`/`CT_RPr` schema order, and line
  spacing is merged with before/after into the single `w:spacing` the schema allows (it was
  emitted twice). Hyphens, non-breaking spaces, line breaks and tabs no longer escape their
  run. Every `abstractNum` defines all nine levels so a `numPr` cannot reference an undefined
  `w:ilvl` (HWP's 10th level is dropped — `w:ilvl` above 8 is invalid). A cell that is both
  colspan and rowspan no longer emits one `vMerge` cell per covered column, which made covered
  rows overflow the table grid; `w:tcW` accounts for the span, and a cell ending in a nested
  table gets the trailing `w:p` the schema requires. C0 control characters are dropped instead
  of producing an unparseable part.

**Verification**

- The DOCX unit tests now validate the emitted package structurally — property order and
  cardinality, run containment, per-row grid coverage against the `w:gridCol` count, and
  `numId`/`ilvl` resolution against `numbering.xml` — rather than asserting on substrings.

---

## [0.6.0]

**Added**

- HTML fragment round-trip (contract: docs/design/18). A new `from_html` importer parses a
  well-formed XHTML subset (table colspan/rowspan, cell blocks, data-URI/relative-path images,
  inline marks, lists) into the IR. Contract violations are hard errors.
- HTML export alignment: `convert --to html` now emits merged cells as colspan/rowspan (GH-4),
  preserves nested tables/images inside cells (GH-5), and renders footnotes/endnotes as `<sup>`
  anchors with a trailing definitions section (GH-3). The output is XHTML that `from_html`
  reads back.
- Mixed md+HTML part files: HTML table blocks can be embedded in markdown body text and are
  parsed by `new`/`convert`. Inline `<u>`, `<sup>` and `<sub>` round-trip through the IR.
- Template + part fill: `hwp fill --set name=@part.md` (or a `parts` map in `--data`) replaces
  the `{{name}}` anchor paragraph with the part file's blocks, composing large documents
  part-by-part (limited to hwp-cli-generated documents in the default palette family).
- SVG images in parts: `<img src="*.svg">` is embedded via closed-subset validation and
  deterministic PNG rasterization. The validation/rasterization implementation was extracted
  into `hwp-convert::svg` and is now shared with DocumentSpec v2.
- A `parts` argument on the MCP `hwp_fill` tool, exposing part grafting over MCP.
- ODT export GH-3/4/5: footnotes/endnotes as `<text:note>`, merged cells as
  number-columns/rows-spanned with covered-table-cell, and nested tables/images preserved
  inside cells. All export paths (md/html/odt) are now covered.
- HTML style round-trip (contract v2, docs/design/18 section 8): the html export carries
  char and para shapes as `.cs{n}`/`.ps{n}` CSS rules (fragments stay self-contained with a
  leading `<style>`) and `from_html` restores them. Tags stay authoritative for marks,
  default-palette shapes are reused (dedup), and unknown fonts are appended on restore.
- Edit primitives: `edit --add-table "anchor=>rows-json"` (table insertion), `--set-para`
  (line spacing, indent, margins, paragraph spacing), `--set-page` (paper size, margins,
  orientation), and `--delete-image/--delete-table/--delete-field/--delete-bookmark`
  (object deletion with anchor-char and FIELD_END surgery).
- CLI workflow: convert accepts multiple inputs with `--out-dir` (batch) and `-` for
  stdin input / stdout output of text formats. New `hwp grep <pattern> <file>` (recursive
  paragraph search, exit code 1 on no match).
- Extraction formats: `cat --format csv` / `convert --to csv` (tables to CSV, RFC 4180)
  and `convert --to txt` with `.txt` inference.

---

## [0.5.0]

**Added**

- A structured authoring path: `compose` and `template` deterministically generate HWP/HWPX from
  DocumentSpec v1/v2 and TemplateSpec/Data v1. Only a typed AST is allowed, with no string
  interpolation and no expression evaluation.
- Native-only certification (`certify`): pins font identity, forbids font substitution, macros and
  external references, renders every page, fails on bounds, collision and unresolved fields, and
  publishes the report atomically.
- A structured corpus gate (`corpus`): generates seven self-authored Korean documents as HWPX and HWP
  twice each and passes only when document bytes, semantic statistics, page PNG hashes, render-issue
  hashes and font identities all agree.
- Published JSON Schemas (`schemas/`), examples (`examples/`) and design documents 13 to 17.
- Three new MCP tools (`hwp_compose`, `hwp_template`, `hwp_certify`), for 15 in total.
- Localized CLI help: English by default, Korean under a Korean locale, and overridable with
  `--lang <en|ko>` or `HWP_LANG`. The CLI reference is generated in both languages.

**Fixed**

- Restored the Windows build. File identity and link counts no longer use the nightly-only
  `windows_by_handle` API; they are read from a handle via `GetFileInformationByHandle`. An identity
  that cannot be read never compares equal, so the TOCTOU recheck fails closed.
- Pass an explicit impersonation token when computing inherited DACLs on Windows. With a NULL token
  the call returned `ERROR_NO_TOKEN` and every publish failed.
- Open the staged file for write before fsync, because `FlushFileBuffers` requires write access on
  Windows. With a read-only handle every surgical hwpx publish failed with `ERROR_ACCESS_DENIED`.
- Pin `eol=lf` for the hash-pinned inputs under `examples/` so golden reports still match on a Windows
  checkout.

**Changed**

- Corpus fonts are fetched rather than committed. `scripts/fetch-corpus-fonts.sh` downloads them from
  the manifest's pinned URL and verifies each against its SHA-256, accepting only `https` from the
  pinned host and only relative in-corpus destinations.
- User-facing documentation is now a Korean original plus an English pair (`NAME.md` / `NAME.en.md`).
- Release notes are now bilingual and driven by `CHANGELOG.md`; a release fails without a section for
  that version.

---

## [0.4.1]

- Page numbers are rendered in both HWP and HWPX output (#30).
- Added Korean official-document presets (gian, report) to the markdown import path (#28).
- Fixed □/○ paragraph spacing and list marker (-, ·) visibility in gaejosik documents (#27).
- Renamed the Hancom verification output directory to `hwp-verification` (#29).

---

## [0.4.0]

- Added `hwp update` self-updating and a one-line installation script that does not need Homebrew (#25).

---

## [0.3.0]

- Homebrew installation is supported: the repository is its own tap and the formula is updated
  automatically on release (#24).
- Added hwpx equation emission and `hp:script` entity resolution (#23).
- Added `--font-dir` to `convert` so PDF conversion can select external fonts from the CLI (#22).
- The CLI reference is generated from the clap definitions, with a drift gate (#20).
