[한국어](authoring.ko.md) · [English](authoring.md)

# Authoring documents

How to produce new HWP/HWPX files: from a DocumentSpec or TemplateSpec, as a Korean official document (공문서), or regenerated from the JSON IR. For people and agents writing documents rather than editing one.

## Compose a document from a spec

`compose` compiles a v1 JSON/YAML specification into paragraphs, runs, styles, lists, tables,
equations, fields, headers/footers, page numbers and sections. v2 wraps that document and adds images
with accessibility descriptions, a closed SVG→PNG fallback, HWPX native rectangular text boxes, and
native shapes and shape groups.
The v2 fallback policy is stated per target; omitting it fails as native-only.

```sh
# Validate schema, references, table spans, assets and native support without writing
ahwp compose examples/document-spec-v1/basic.json -o /tmp/basic.hwpx --dry-run --report

# Publish the validated file atomically
ahwp compose examples/document-spec-v1/comprehensive.yaml -o /tmp/report.hwpx --report
```

With `--report` or `--dry-run` the warnings are in the JSON on stdout. Without them `compose` prints
each warning on stderr.

`template` allows only a typed `value`/`if`/`each` AST, with no string interpolation and no expression
evaluation. `reference_hwpx` surgically fills only the named text and fields of an existing package;
regenerating structure requires an explicit strict gate.

Normative schemas are in [`schemas/`](../../schemas/) and the contracts in
[13-document-spec-v1](../design/13-document-spec-v1.md),
[14-template-spec-v1](../design/14-template-spec-v1.md) and
[15-document-spec-v2](../design/15-document-spec-v2.md). Examples are in [`examples/`](../../examples/).

### Text columns

Set `sections[].columns` to `{"count": 2, "gap_mm": 8}` to start a section in two
equal columns. For a full-width heading, start with one column and insert this
block before the first paragraph of the two-column body.

```json
{
  "type": "columns",
  "count": 2,
  "gap_mm": 8,
  "divider": {"style": "solid", "width_mm": 0.12, "color": "#247362"}
}
```

Choose `count` from 1 to 4. The gap defaults to 0 mm and accepts up to 115 mm
as long as the gaps leave space for text. The file stores lengths in steps of 1/7200 inch, so a gap that
leaves a column narrower than 4 steps is refused too, and the message names the largest gap that fits. Omit `divider` for no line. A divider
requires `solid`, a standard HWP line width in millimeters and a `#RRGGBB` color.
Where the column count changes, the preview ends the divider at the last column that holds text.
In a section with one column setting from start to end it draws the divider to the bottom of the body.
Compose rejects per-column widths (`widths_mm`). For one column, omit the divider
and leave the gap at zero. Follow each `columns` block with body content.

Use `{"type":"break","kind":"column"}` to start the next column. To return to
full width below the longer column, insert `{"type":"columns","count":1}`.
Compose checks tables, images and charts against the current column width, and an image or chart in
a table cell against the width of its cell less the cell margins.
Where the text runs in two or more columns, the widths of a table's columns are also added up as the file
stores them, each rounded on its own. A table that fills the column exactly in millimeters can then be a few
steps too wide and is refused: 15 columns of 5.4 mm do not fit in 81 mm. Make one column of the table
slightly narrower. The left and right `outer_margin_mm` of the table count in this sum.
In the [newsletter](../../examples/document-spec-v1/newsletter.json), a 170 mm
body with an 8 mm gap leaves 81 mm per column. The 78 mm collection table fits
on the right. The 168 mm calendar fits after the switch back to one column.

Text, hyperlinks, fields and standalone inline tables can flow through columns.
Give an inline picture or HWPX chart its own paragraph and size it to fit the
column. Leave off captions and outer margins. For a v2 visual, target an empty
paragraph. HWP chart pictures still require the v2 fallback policy.
Use a separate single-column `sections[]` entry for floating objects and equations. A floating table is
rejected in a table cell too; set its `placement` to `inline`.
Compose rejects unsupported objects anywhere they would disable column layout.
This and the rules below hold for the whole `sections[]` entry that uses more than
one column at any point. A `{"type":"break","kind":"section"}` block does not end them: start a new
`sections[]` entry for content that needs one column.
In such an entry, the left and right margins and the indent of a paragraph must leave text width in its
column or table cell. The message names the settings, also when they come from a style.
It also rejects `keep_with_next` and `keep_lines` in a section that uses more than one column
at any point, including a rule that comes from a style or from a block in a table cell. Set the rule
to `false` on the block, or keep the section in one column.
Such a section also needs a `line_height_percent` of 100 or more and takes no `caption` on a table
or an image (#1004). Put the caption text in a paragraph above or below the block, or keep the
section in one column. A caption in one column is a single line of text: compose refuses line breaks, tabs,
other characters below U+0020, U+FFFE and U+FFFF in `text` and `caption_en`.
It also takes no tab character in its text, because a leader that runs past the line would cross the
next column (#1006). Use a table for aligned entries, or keep the section in one column.
All of these rules cover blocks in table cells.
In a table cell of such a section, compose also refuses a table, a chart, an equation, a floating image,
and an image that shares its paragraph with text or another object, because the row height leaves them out and the next region
would start inside the table (#1000). Move the object out of the cell, give each image inline placement and a
paragraph of its own, or keep the section in one column.
Compose also refuses a line break at the end of a cell there when the table has a row where every cell is merged
(`row_span` above 1), because the saved line of such a table can be lower than its rows (#1013). Remove the line break or
give each row a cell with `row_span` 1.
A cell there also takes no text larger than the first character of its paragraph, such as 24 pt after 10 pt, because the
saved line of the table counts the first size only (#987). Put the larger text first or in a paragraph of its own.
A `columns` block is allowed only among the body blocks of a section. Table cells, headers, footers and
the `insert_blocks` operation of `edit` refuse it.
In a `.hwp`, the first line of a list paragraph leaves out the width of the marker (#1008), and the lines
after two adjacent fields start too early (#1009). In both cases a line can run past the edge of its
column. The same happens at the right margin in one column.
An inline picture or chart that fits an empty page moves to the next column or page when the space left
is too small. One taller than the page body is placed like a line of text: it moves only when the space
left cannot hold a text line, and it runs past the page bottom. The render report lists it as
`paragraph_line_content_overflow`.
After a return to one column near the page bottom, a paragraph with space before it can fall on
different pages in the `.hwp` and the `.hwpx` preview (#998).
Text, tables and pictures near the end of a column or page in a section that uses more than one column
can be placed wrong, or differently in the `.hwp` and the `.hwpx` preview: text can run past the page
bottom. The paragraph after a tall inline picture with space before it, or after a paragraph that ends
in line breaks, can start at the wrong height (#1000). Check those pages in Hangul.
In the `.hwp`, `ahwp` saves every text line of a body paragraph at the size of the paragraph's first
character, also a line that holds only larger text. In the saved lines and the `.hwp` preview, what
follows larger text, such as the next region and its divider, therefore starts too high, in one column
too (#1014). Start the paragraph with its largest text or keep one size.
The `.hwpx` preview follows the line spacing with three exceptions. Between text below 160 percent and
a paragraph with shading, a border or an object in the text flow it keeps the distance of 160 percent,
so that neither covers the text. Shading or a border of letters counts too. Smaller text below such a
paragraph starts a little lower, so that the lines are as far apart as in the `.hwp` preview,
but never lower than at 160 percent. With a line spacing below 100 percent the next paragraph can start higher than in the `.hwp` preview, which
starts no line above the bottom of the one before. The two differ when the line spacing and the space
between the paragraphs add up to less than the height of the line.
An empty paragraph right after a `columns` block takes the height that its own style gives, in both
previews. To add space there, set the text size of that paragraph's `style`.
In a `.hwp`, text that wraps in a table cell less than about 5 mm wide inside its padding can make the
next paragraph start inside the table, in one column too (#1013). Make such a cell wider.
The preview draws an inline picture that opens a list paragraph over the number or bullet, in one
column too (#1015). Put the picture in a paragraph without a list.
When only some line records survive or the layout includes unsupported floating objects,
the renderer keeps its existing fallback and may show the body in one column.
If you change the column count again without an explicit column break, Hangul may
balance the preceding columns. The renderer follows saved line positions. Without them,
it fills one column at a time, so the page count can differ.

```sh
ahwp compose examples/document-spec-v1/newsletter.json -o /tmp/newsletter.hwpx --report
ahwp compose examples/document-spec-v1/newsletter.json -o /tmp/newsletter.hwp --report
```

### Native hyperlinks

Use a `hyperlink` run in a body or table cell paragraph. Both HWP and HWPX store an
editable hyperlink field with blue underlined display text. Each run has its own
destination, even when two labels match. A URL in a normal text run stays literal.

```json
{"type":"hyperlink","text":"Open guide","url":"https://example.org/guide"}
```

Both `text` and `url` take 1 to 4096 Unicode characters. The label must contain
visible text on one line. The URL must be absolute HTTPS with a host and no user
information or whitespace. Neither value accepts control characters. Compose
checks the address without visiting it. See the [body and table example](../../examples/document-spec-v1/hyperlinks.json).

### Typography and tab stops

[`typography.json`](../../examples/document-spec-v1/typography.json) shows the four fields below on
one page: a mixed-script title whose middle run widens and loosens, a wrapped paragraph with a
hanging first line, two budget rows whose amounts end on a right tab with a dot leader and whose
period labels end on the 150 mm right stop, and a two-column table whose decimal points line up on
one stop.

- `char_width_percent` (50 to 200) and `letter_spacing_percent` (-50 to 50) set the character
  shape's width ratio and spacing; every other field of the style stays as written. The renderer
  applies both while it measures text, so narrower text fits more characters per line and the line
  breaks, page breaks and page count follow from the stored values. A style that names neither
  keeps the shape it had, and a spec that names neither keeps its bytes.
- A positive `indent_first_line_mm` indents only the first line. A negative value keeps the first
  line at the paragraph's left margin and indents subsequent lines by the absolute value.
  In the example, `Reference` starts at the text area's left edge and `-8` moves the following
  lines 8 mm to the right.
- `tab_stops` holds up to 65535 stops (the native tab definition counts its items in a 16-bit
  field), each with `position_mm` (0.01 to 1000, from the paragraph's left edge or the cell's inner
  left edge), `align` (`left`, `center`, `right` or `decimal`) and
  `leader` (`none`, `dot`, `dash` or `solid`). Stops are stored in position order whatever order the
  spec lists them, and a decimal stop aligns the first point of the number that follows it.
  A style that omits `tab_stops` shares its parent's definition or keeps the document default.
  Set `tab_stops` to `[]` to clear inherited stops.
- Write the tab character as `\t` inside a text run: `"인건비\t"` in JSON, a literal tab in YAML.
  It compiles to the native tab character, which advances to the next stop and draws the leader
  across the gap.
- A run may set `char_width_percent` and `letter_spacing_percent` itself. The run's shape replaces
  the style's for that run only; writing the style's own values on a run puts it back.
- A value outside a range exits 1 and names the JSON path, for example
  `$.styles.Ledger.char_width_percent`. An unknown alignment or leader name is refused while the
  spec is parsed.

Both formats store the same stops: HWPX writes the semantic tab definitions and HWP re-serializes
the native TAB_DEF record, so `ahwp cat --format json` reports the same `header.tab_stops` items
from either file.

```sh
ahwp compose examples/document-spec-v1/typography.json -o typography.hwp
ahwp compose examples/document-spec-v1/typography.json -o typography.hwpx
ahwp cat typography.hwp --format json
```

### Keep paragraphs and tables together

In the [official reply](../../examples/document-spec-v1/official-reply.json), the body can
flow onto another page. The attachment list, end marker and issuer move together if the
remaining space is too small.

- Set `keep_with_next: true` on a heading to keep it with the start of the following
  paragraph or table. Set `keep_lines: true` to keep one paragraph's lines together.
  Both flags work on paragraph styles and individual paragraphs. Set either to `false`
  to clear an inherited value. Explicit page, column and section breaks end a group.
- A short reply table can stay with its signature. Set `keep_with_next: true` on the
  table itself. This applies to its host paragraph and requires `placement: inline`.
- In the [minutes](../../examples/document-spec-v1/minutes.json), the heading stays with
  the start of a `floating` table. The table can continue across pages. The table's own
  `placement` wins over the v2 default `tables.placement`. If neither is set, the table is
  `inline`.
- If a group cannot fit on a fresh page, `compose` reports `keep_group_too_tall` with
  its section and paragraph. Shorten the group or clear one of the flags. For a font
  substitution warning, supply the document fonts through `HWP_FONT_DIR` and check again.

```sh
ahwp compose examples/document-spec-v1/official-reply.json -o reply.hwp
ahwp compose examples/document-spec-v1/minutes.json -o minutes.hwpx
ahwp render minutes.hwpx -o minutes.pdf --layout-json minutes-layout.json
ahwp render minutes.hwpx -o minutes.pdf --layout-json minutes-layout.json \
  --report minutes-report.json --receipt minutes-receipt.json
```

Add `--receipt` when the PDF, its layout and its report travel together. It needs a PDF output,
`--layout-json` and `--report`. The receipt records the length and SHA-256 of the input and of all
three files, the selected pages, the DPI and the renderer version. `font_coverage` repeats the
report's verdict on the document's fonts; `font_outcomes` counts the font records of the report by
outcome, including fallbacks for single characters that `font_coverage` can leave out. It counts
records, not characters, and covers only part of them when `font_resolution_complete` is false.

To check a set, hash each file and compare it with the receipt. A layout from another render fails
when its bytes differ, even if the page count is the same. The same pages rendered at another DPI
have the same layout bytes, so that layout still matches.

The receipt path must be free. An earlier receipt, any other file, an empty file, a directory or a
link there is refused before the document is read, and the run changes no file. To render again,
give the receipt a new name or delete the old one yourself. The PDF, layout and report are replaced
as in any other render. An earlier receipt stops matching them only when their bytes change: a run
that writes the same bytes again still matches it, and the two runs cannot be told apart.

The receipt is written last, and appears at its path only when it is complete. A run that fails
leaves none there. Give each run its own output paths, and check the files when you use them: the receipt cannot stop another process from replacing
a file later. It says which files belong together, not how closely the PDF matches Hangul. The
format is
[`render-receipt-v1.schema.json`](../../schemas/render-receipt-v1.schema.json).

### Native table formatting

[The purchase form](../../examples/document-spec-v1/table-formatting.yaml) uses three editable tables.
Its empty approval cells remain writable. The caller supplies each price, amount and total as text.
Use a paragraph style with `align: right` for amounts.

- Set `cell_defaults` on a table or row. A cell overrides the row, which overrides the table.
  Set `fill` to `"#RRGGBB"` or `none` to clear inherited shading. Use `vertical_align` with
  `top`, `middle` or `bottom`.
- Set `padding_mm` inside the cell and `outer_margin_mm` on the table. Both take one value or
  four in left, right, top, bottom order. Padding reduces the available width across spanned
  columns. Table `align` accepts `left`, `center` and `right`. The native files store this
  alignment. The preview draws inline tables at the left margin (#890).
  A row or cell can override nonzero table padding with `padding_mm: 0`. Padding is written into
  the file as stated: leaving `padding_mm` out stores Hancom's default padding (1.80 mm left and
  right, 0.50 mm top and bottom), and four zeros stay zero in the preview and in the JSON view
  (#893). If padding leaves no usable width, widen the column or reduce the padding.
- A `borders` object sets `left`, `right`, `top` and `bottom` independently. Each side takes a
  `style` of `solid`, `dashed`, `dotted`, `double` or `none` (clear). The defaults for a visible
  line are black and 0.12 mm. Choose `width_mm` from the native widths in the
  [schema](../../schemas/document-spec-v1.schema.json). For a shared edge, the most specific
  declaration wins. Equal priorities use the first cell in row order. A merged edge shares that
  decision with all shorter edges along it.
- Set a row's minimum `height_mm` and mark consecutive leading rows with `header: true`. A row where
  every cell is merged has no minimum of its own: its `height_mm` counts toward the merged cells, so
  text that makes a neighbouring row taller can use it up. Give the row a cell with `row_span` 1 to
  keep its minimum.
  Keep spans inside the header group and start at least one cell on each row. For a long table,
  set `placement: floating` on the table. It can break between rows and repeat the designated
  header rows on each page. Inline tables stay together.

Compose both formats directly. For a reusable HWPX blank, discover the literal placeholders
and fill them with the [sample data](../../examples/document-spec-v1/table-values.json).

```sh
ahwp compose examples/document-spec-v1/table-formatting.yaml -o purchase.hwp
ahwp compose examples/document-spec-v1/table-formatting.yaml -o purchase.hwpx
ahwp compose examples/document-spec-v1/table-spans.json -o spans.hwpx
ahwp compose examples/document-spec-v1/table-blank.yaml -o blank.hwpx
ahwp slots blank.hwpx --json
ahwp fill blank.hwpx --data examples/document-spec-v1/table-values.json -o filled.hwpx
ahwp validate filled.hwpx
ahwp lint --strict filled.hwpx
ahwp cat filled.hwpx --format json
ahwp render filled.hwpx -o filled.png
```

### Images in table cells

To put a described picture in a table cell, use a [2.1 visual](../../examples/document-spec-v2/cell-images.json)
with a `cell` location. Give the table an `id` and leave an empty paragraph where the picture goes:

```json
{
  "id": "photo-before", "alt": "The entrance before the work",
  "location": {"section": 0, "cell": {"table": "photos", "row": 0, "column": 0, "paragraph": 0}},
  "width_mm": 40, "height_mm": 30,
  "content": {"type": "image", "path": "before.png"}
}
```

Rows, columns and paragraphs count from zero. For a merged cell, use its top left corner. Put the caption
in the next paragraph of the same cell so that it stays editable text. The picture must be no wider than
the cell's columns less its left and right padding; compose refuses a wider one instead of shrinking it.
The picture file is embedded unchanged, and its description is saved in both `.hwpx` and `.hwp`.

### Cover pictures and other floating pictures

A [2.1 visual](../../examples/document-spec-v2/cover.json) can float at a stated place instead of sitting
in the line. A full-page picture behind the cover title:

```json
{
  "id": "background", "alt": "Cover photo",
  "location": {"section": 0, "paragraph": 1},
  "width_mm": 210, "height_mm": 297,
  "placement": {
    "mode": "floating", "anchor": "paper", "wrap": "behind_text",
    "horizontal": {"offset_mm": 0}, "vertical": {"offset_mm": 0}
  },
  "content": {"type": "image", "path": "cover.png"}
}
```

Use `paper` or `page` with `behind_text` or `in_front_of_text`, and `paragraph` with `square` or
`top_and_bottom`. Give each direction an `offset_mm` or an `align`. Compose refuses a box that leaves
the paper or the column, and boxes at one body paragraph that overlap without `allow_overlap` on both. When
two with the same `wrap` do overlap, the higher `z_order` is on top; `in_front_of_text` is always above
`behind_text`. A body picture at the paper or page needs a paragraph without a table or an inline object.
Choose a short one near the top of its page: `ahwp render` draws the picture in the text when its
paragraph crosses a page or moves to the next one.
Floating shapes are stored as pictures with a white background only, so set
their policy to `prefer_native` or `force_visual_fallback`. A text box does not float; use a rectangle
shape with text. See the
[DocumentSpec v2 rules](../design/15-document-spec-v2.md#floating-visuals-in-21).

To repeat a picture on every page of a chapter, such as a colored tab at the edge, put it in the chapter's
header. Make each chapter its own section, give the section a header, and point the visual at it:

```json
"location": {"section": 1, "header": {"paragraph": 0}}
```

Use the `paper` or `page` anchor with `behind_text`. The place is still measured from the paper or the
body. The cover keeps its own section without a header, so no tab, running header or page number shows on
it. [chapter-tabs.json](../../examples/document-spec-v2/chapter-tabs.json) has a cover and two chapters.

## Write an official document (공문서)

Korean official documents follow a fixed notation and layout. That layer is built into the binary
rather than left to a prompt.

**Profiles** (`--preset`) set the margins, numbering and paragraph shapes of a document type:
`official` (기안문·공문서), `report` (보고서), `plan` (사업계획서), `notice` (공고문),
`minutes` (회의록) and `press` (보도자료). Korean aliases (`기안문`, `보고서`, `공고`, …) normalize
onto the same six. Nested lists render the statutory eight-level item marks.

**Templates** (`--template`) go further: each brings its own profile *and* native 두문/결문 tables,
pre-filled with `{{slots}}`.

| Slug | Korean alias | Notes |
|---|---|---|
| `gian-internal` | 기안문-내부결재 | Internal approval |
| `gian-external` | 기안문-대외시행 | External dispatch |
| `gongmun-basic` | 공문서-기본 | Multi-recipient form (`{{수신자}}`) |
| `report` | 보고서 | |
| `plan` | 사업계획서 | |
| `minutes` | 회의록 | |
| `notice` | 공고문 | |
| `press` | 보도자료 | |

**Frames** fill those header and footer blocks directly: `--doc-head 기관명=…`,
`--doc-foot 발신명의=…`, `--notice-head`, `--notice-foot` and `--press-head`. Since v0.10.0 both
`--preset` and the frame flags **override** a template's own defaults instead of being refused.

**Filling** A generated document is itself a template. `ahwp slots` lists what is still unfilled and
`ahwp fill` replaces `{{name}}`, preserving the rest of the hwpx package byte for byte. Both commands
read a slot the same way: the name is any text without braces or control characters
(`{{성 명}}`, `{{사업명(국문)}}`), padding inside the braces (`{{ name }}`) is trimmed, and so are
requested names. Values are inserted literally in one pass, so a value that spells a slot is not
filled again. An unmatched slot is an error and nothing is written unless `--allow-partial` is
given; with it, even a fill that matched nothing publishes the input unchanged and reports zero
counts.

**Form fields** Korean public forms rarely carry slots. `ahwp slots --forms` also lists label cells
(성명, 연락처, ...), inline `라벨: 값` text and slots, each with a key, label, source, confidence
and occurrence count. `ahwp fill --forms` fills them from the same `--data` or `--set` values in one
pass: the cell next to or below a label cell, the text after an inline label, `학년(  )반` blanks,
`□동의` checkboxes and `(비고:   )` blanks. A non-empty value cell, and the inline text after
`라벨:` (up to a comma, semicolon, the next `라벨:` or the line end; a bracket the label sits in,
as in `(한문:   )`, and a bracketed note such as `(서명/인)` stay), is overwritten, as kordoc does;
the report warns for each overwrite. A cell holding a field (누름틀), picture or table is never
written, and values are inserted literally. Keys match with spaces, colons and parentheses
ignored, and `--json` adds the `unmatched` keys. The rules are ported from [kordoc](https://github.com/chrisryugj/kordoc) (MIT).
This path goes through the IR and writes `.hwpx` only: the sections it changed are rewritten the
way `ahwp edit` writes them, and every other section and package entry is copied byte for byte.

**Linting** `ahwp lint` applies ten rules to `.md`, `.hwp` and `.hwpx` files (or to stdin markdown
with `-`): seven notation rules (date `2026. 8. 20.`, time, money, the `붙임:` colon and its
numbering, the closing `끝.`, punctuation), one against decorative item marks (`■ ▶ ▲ ◆ ● ※`, which
belong as `□ ○` or as nested lists), and two structural rules for statutory item marks and
Roman-numeral headings. Only the two structural rules are error severity; every notation finding is
a warning. The command is advisory and exits 0 unless `--strict` is given.

**Paper venue checks** Add `--venue <profile.json>` to apply the `venue-profile-v1` rules: Korean
abstract length, English abstract word count, required-language keyword count, required blocks,
caption language, blind review and reference format, plus page limit and caption placement on built
documents. The input is either Markdown with YAML front matter or a `.hwp`/`.hwpx` built by
`ahwp paper build`; a built document also needs `--map <paper-map.json>`, the map it was built
with. Built lint stops with an error if a mapped role's style id or name does not match the
document, and names the roles and recovery step. This map mismatch is reported separately from
blind-review identity findings. `--variant review|final`
selects variant-specific required blocks; only `review` can require and run blind-review checks (the
default is `review`). Identity blocks (`authors`, `acknowledgement`, `orcid` and `bio`) may be required
only for `final`, because paper build strips them from the review variant. Blind-review checks scan
Markdown-imported text, so inline formatting and soft and hard breaks are included while comments and
unused link definitions are ignored.
Abstract character limits ignore leading and trailing whitespace in both Markdown and built
documents; whitespace inside the abstract still counts.
Keyword count checks `keywords` or `keywords_en`
when the selected variant requires that list; if both are required, both must satisfy the profile
range. Keyword values are joined and then split on commas, semicolons, middle dots, pipes and line
breaks, so the same text is counted in Markdown and built documents. A required `references` block
is present when the body has emitted paragraph or list text
under a Markdown `References` or `참고문헌` heading, including headings with a trailing
`{#sec:...}` label; native table caption directives do not count as entries.
`paper/reference-format` reads one entry per paragraph under that heading, counting each paragraph
of a list item as its own entry because `paper build` emits it that way (setext headings and
soft-wrapped entries parse as one heading and one entry). With `doi_required` every
entry needs a DOI (a bare `10.x/y` counts, `DOI: unavailable` does not); with
`korean_requires_english` an entry with Hangul also needs two consecutive Latin-script words, at
least one longer than a single letter. Initials beside a longer word count (`A Study`, `Hong, G. D.`),
but single-letter-only text (`A, B`) does not; `style` `numeric` requires a `[1]`, `1.` or
ordered-list label on every entry,
`author_year` requires none and a year on each, and `any` rejects a list that mixes the two (an
omitted `style` skips the style check);
`max_count` caps the entry count. English caption profiles use `caption_en="..."` when it is
present on a labeled caption; an empty caption fails the language check. Captions inside footnote
definitions are ignored.

Markdown and built documents use the same paragraph walk for references. Each non-empty paragraph
emitted under a `References`/`참고문헌` heading is one entry, including nested list paragraphs and
fenced code blocks. Soft and hard breaks within a paragraph join as whitespace. On a built document,
roles come from the map the way `paper build` assigns them: a paragraph has a role when its style is
the role's style. The lint checks both Body/BodyFirst paragraphs under an authored References heading
and Reference-role paragraphs in the contiguous mapped range after the ReferenceHeading role. Any
paragraph without the Reference style closes that range, even when blank; a blank paragraph that
still has the Reference style remains inside the range but does not count as an entry. Reference-style
paragraphs outside the range are not entries. Markdown H5/H6 text headings under References are emitted by
`paper build` as body text and count as entries in both the source and the built file; lint on the
source also prints the warning `paper build` gives for each such heading. Builds made after #826 remove a safely mapped
template sample list when `--bib` is omitted; an unsafe mapped range is retained with a warning. Older built
documents can still contain sample entries, and lint checks them alongside any authored references.
Captions are the native table and picture
captions: `paper/caption-placement` compares the side `paper build` wrote from the map's
`caption_placement` with the profile, and `paper/caption-language` judges the English caption alone
for both `next_line` and `same_line_brackets` layouts, matching the Markdown rule.
For `same_line_brackets`, `paper build` writes `<document>.captions.json` beside the document.
Lint matches the kind and first caption paragraph, including its number. A recorded null keeps
authored brackets in the main text. If the record is unreadable or matching entries are absent
or disagree, lint infers English from a final balanced `[...]` and warns once on stderr with the
count when the profile sets `caption_language`. For a copy, use `--captions paper.hwp.captions.json`
with `--map` to select the original record.
`paper/page-limit` counts pages with the layout pass and reports an estimate, as a warning that
never fails `--strict`; confirm the count in Hangul. `paper/blind-review` runs the `paper anonymize`
scan (summary, history, identifying-role paragraphs) without consulting the stored preview image, so
an unchanged Hangul preview alone is not a finding and `paper anonymize -o` output passes; summary
fields inherited from the template, such as its last saver, are findings. A built document carries
no author-name list, so author names typed into the body are not checked there: the warning
`paper/blind-review-names-unchecked` says so, and `paper anonymize --map <map> --from <manuscript.md>`
checks them. Markdown lint does check those names. The other paper-rule
violations are errors, and `--strict` exits 1 when an error is present. The three bundled profiles include public
source URLs and read dates; they are examples, not claims about current venue policy.

```sh
ahwp lint paper.md --venue examples/venue-profiles/profile-a.json --strict
ahwp lint paper.md --venue examples/venue-profiles/profile-c.json --variant review --strict
ahwp lint review.hwp --venue examples/venue-profiles/profile-a.json --map paper-map.json --strict
```

**Table styling** `ahwp edit --style-tables <preset>` applies the profile's table look. Single-column
tables are skipped, and applying it twice produces byte-identical output.

**Table placement and page breaks.** A table made from Markdown, HTML or `edit --add-table` with no
`--table-placement` is written differently per format. In `.hwp` it is floating and splits at a
page break, between rows or inside a tall row's cells, so a long table continues on the next page. In `.hwpx` it is inline (treated
as a character) and cannot split. Use `--table-placement floating` for a `.hwpx` table that splits.
The repeat-header attribute is set, but the first row is not marked as a header cell, so it does
not repeat on later pages in either format.

## Report blocks: table of contents and section strips

Both are opt-in and leave the output unchanged when absent. They apply to markdown input to
`ahwp new` and to DocumentSpec v2 (`report_blocks`).

```bash
ahwp new --from report.md -o report.hwpx --preset report --toc --section-strips --font-dir ./fonts
```

- `--section-strips` turns each `### N. Title` heading into a 1x3 strip table (shaded number,
  spacer, bottom-bordered title). `cat --format markdown` reads it back as the same heading.
- `--toc` inserts a front table of contents over the `##` and `###` headings (styles `개요 2` and
  `개요 3`; the `#` title is not listed). The body page number restarts at 1 after it. Page
  numbers come from a layout pass on the written file, repeated until they stop changing.
  Pagination depends on fonts: give the document's fonts with `--font-dir` or `HWP_FONT_DIR`,
  otherwise a warning reports the substitutions and Hangul may break pages differently.
- In DocumentSpec v2: `"report_blocks": {"toc": true, "section_strips": true}`. Headings are
  paragraphs whose style is named `개요 2` or `개요 3`. The contents do not work with a
  multi-column section yet: compose refuses the pair, so turn `toc` off or keep every section in one
  column. A strip is 150 mm wide, or as wide as the text of a narrower page, and in a multi-column
  section as wide as its column. A page or column too narrow for a strip is refused, and in a
  multi-column section so is a title with no-break spaces when its text through the letter after the
  last of them does not fit on one line. Every letter counts as wide as it is high there, so a title
  that would just fit can be refused too. A title with a line that is wider than its cell in the
  fonts of the computer is refused as well. With `toc` a strip is 150 mm wide on every page.
- Contents after a cover (DocumentSpec 2.1): instead of `toc`, give the ids of the first and last body
  section, for example
  `"report_blocks": {"body_toc": {"first_section": "chapter-1", "last_section": "chapter-2"}}`.
  The contents start on a new page at the end of the section before `first_section` and list only the
  headings of the body sections, in document order. A column break that ends that section becomes a
  page break, so no blank page comes before the contents. The first body page is page 1, also when it is
  blank because the section starts with a page break, and the numbers run
  on through `last_section`. `body_toc` cannot be combined with `toc`, with a multi-column section, with
  `page_number` in a section before the body, or with a `page_number.start` other than 1 in the body.
  Use valid ids in document order and include at least one heading in the body. If a heading
  contains only an object, such as an equation, add a text label to the same paragraph. Even
  `--dry-run` reports the path of a heading that needs a label.
  When writing the file, compose also checks that the title and table fit on one page and that
  labels stay on their side of the page-number divider. If a label crosses it, shorten the title,
  replace nonbreaking spaces with ordinary spaces or widen the text area before the body.
- Limits: the TOC table must fit in one page's body area, above the bottom and footer margins
  (an inline table never splits); a longer one is refused with a next step. With `body_toc` its title
  must fit on that page too, and the page must be wide enough for both columns. `toc` takes its page from the first section and lists only that section's headings;
  `body_toc` takes it from the section before the body. A DocumentSpec `page_number.start` other
  than 1 conflicts with the TOC's restart at 1, so leave it unset with `toc`.
  With `new --toc`, the same font directories feed line-cache synthesis. HWPX output saves
  the synthesized breaks for wrapped plain body paragraphs. `cat --format markdown` reads
  any 1x3 table of that shape under a `개요 3` paragraph back as `### N. Title`, whether or not it
  came from `--section-strips`.
- TOC page numbers come from ahwp's layout. In the 16-entry report sample, the current HWP
  and HWPX both used 20 pages including the TOC in Hancom, and all 16 entries matched their
  actual heading pages. Hancom can paginate differently on other documents, so check the TOC
  in Hancom before distributing the document. [T4 comparison](../design/07-hangul-compat-rules.md)

## Wrap Hangul text

Markdown output uses the HWPX `KEEP_WORD` token (HWP5 paragraph-shape bit 7
set), which allows wrapping within a Hangul word. For a style with
`BREAK_WORD` (bit 7 clear), ahwp moves a space-delimited Hangul word to the
next line when it does not fit. This applies to newly laid-out body text
whose words contain only Hangul syllables. Tokens with punctuation, digits
or other scripts use glyph wrapping, as do cells, captions and text boxes.
A word longer than an empty line still wraps within the word. Existing
usable line caches retain their stored breaks.

## Build a paper from Markdown

`ahwp paper build` reads a manuscript with YAML front matter and a reviewed `paper-map-v1` file.
The Markdown subset assigns build-time numbers to figures, tables, equations and labeled headings,
then replaces `@fig:`, `@tbl:`, `@eq:` and `@sec:` references with the displayed label text.
Section references use the paper template's heading-number pattern; when a heading is unnumbered,
the reference uses its title. Heading levels 1 to 4 (`#` to `####`) map to the Heading1 to Heading4
roles. A level 5 or 6 heading is written as body text, with a warning naming its text and level.

```sh
ahwp paper build --template journal.hwp --map paper-map.json --from manuscript.md -o paper.hwp
```

The `-o` extension picks the written format, in any letter case: `.hwp` writes HWP 5.0 and
`.hwpx` writes HWPX through the same writer as `ahwp convert --to hwpx`, from an HWP or HWPX
template. Any other extension, or none, is refused before anything is written. Validation and the
page count apply to both formats. Font substitution warnings appear for `.hwp` only: they come from
the line layout the HWP writer computes, and the HWPX writer does not lay out lines. The build does
not publish an HWPX template's preview images (`Preview/PrvImage.*` and their manifest items), which
show the template rather than the manuscript. `.hwp` refuses any preservation loss. `.hwpx`
follows the `ahwp edit` rule for HWP 5.0 to HWPX saves: a loss the HWPX writer itself reports
refuses, and the rest is printed as a warning and the file is written. A refusal names the next
step: remove the object from the template in Hangul, run `ahwp paper inspect` again and rebuild,
or, from an HWP template only, build with `-o <name>.hwp`. One such warning appears
for nearly every template saved by Hangul, `metadata_value_removed`, because HWPX stores
timestamps in whole seconds.

When the column width is known, body images are sized to the template column. A table wider than
the column (Markdown tables are made at the 42520 HWPUNIT default body width, or wider when their text
needs it) is narrowed to exactly the column width, in proportion to its column widths: every row
adds up to the column width, merged cells keep the sum of the columns they span, nested tables fit
the inside of their cell (the cell width less its left and right margins), and pictures in cells
take the new cell width. A narrowed table has no left or right outer margin, so it starts at the
column's left edge and ends at its right edge; in `.hwpx` the paragraph that holds only the table
also drops its left and right margins and indent. A nested table that cannot fit inside its cell
keeps its width, and the build warns. A table whose own width fits the column, the tables nested in
it, and the template's own tables keep their widths. Row heights stay minimums, so narrower cells wrap
more text and Hangul makes the rows taller. When the template's columns have unequal widths, the
build sizes tables and pictures to the narrowest of them, because it does not know which column the
content lands in.

Pass `--bib references.bib` (or a CSL-JSON `.json` file) to resolve Pandoc citations such as
`[@key]`, `[@a; @b]` and narrative `@key`. The build numbers citations in first-use order and
replaces the mapped reference exemplars below the `reference_heading` style with the generated
list. The map must include distinct `reference_heading` and `reference` roles. Uncited entries are
omitted with a warning, and an undefined key stops the build with its source line.

`--root <dir>` binds local image references to an existing directory; repeat it to allow multiple
directories. Markdown images and embedded HTML `<img>` and `<x:img>` references are checked. A
reference outside every root, including an in-root symlink to an outside file, fails the build
before output is written. The error names the reference and source line when available, and tells
you to move the image under a root or add its directory with `--root`. The flag binds image paths
only; template, map and manuscript paths remain caller-selected. Without `--root`, image loading
keeps its existing behavior. With `--report`, a supplied root appears as a canonical path in the
optional `image_roots` field. Footnote images are checked and embedded too, and their relative
paths resolve from the manuscript directory like body images.

```markdown
# Method {#sec:method}

See @sec:method, @fig:architecture and @eq:energy.

![Architecture](architecture.png){#fig:architecture caption_en="Architecture"}

$$E = mc^2$$ {#eq:energy}

| Item | Value |
| --- | --- |
| A | 1 |

Table: Results {#tbl:results caption_en="Results"}
```

By default, caption numbers are text in the output. Set `native_caption_numbers: true` in the
paper map to emit native figure and table caption numbers. Hancom updates these caption numbers
when objects move, but body references remain typed text and do not update. Native numbers fall
back to typed text when `number_by_section` is enabled, a figure or table label does not contain
exactly one `{n}`, or retained template content or document/section settings already consume or
reset the figure/table counter. Captions are native IR captions (tables above and figures below by
default); `caption_label`, `caption_placement`, and `caption_en_layout` in the paper map can change
the labels and layout.
`number_by_section` restarts object counters under each top-level heading. Equation numbers are
appended to the equation paragraph after its closing delimiter with a right-aligned tab, using the
mapped equation style. An undefined reference stops the build and reports the label and its source
line. `%xrf` fields are not emitted.

Both paper build and `ahwp new --from` keep dollar-delimited text literal unless `--math` is
specified. Use `--math latex` to convert the supported LaTeX subset, or `--math hwp` when the
delimited content is already Hancom equation script.
The supported subset includes fractions, roots, scripts, Greek letters, common operators,
accents, matrices, cases and aligned equations. Unsupported commands fail with the command and
source line. When `--math latex` is selected, `paper build --report` records each converted
expression and emitted HWP script. Display equations use anchored placement; equations in a heading
or list item stay in that paragraph. Math source in figure alt text remains literal caption text in
both math modes; it is not emitted as a native equation.

## Regenerate a document from the JSON IR

A document can be recreated from scratch rather than edited in place.

```sh
ahwp convert report.hwpx -o report.json   # hwp/hwpx → JSON IR (--embed-bin also embeds images)
ahwp new --from report.json -o regen.hwpx # JSON IR → new document
```

Regeneration is verified (`crates/hwp-cli/tests/regen.rs`) by validation passing, identical `ahwp cat`
output, an identical table map (count, rows/columns, merges, cell widths) and byte-identical secPr and
tabProperties slices. What still differs is by design: the line layout cache (recomputed by Hancom
Office on open), the preview image and settings.xml.

## Native HWPX charts

A DocumentSpec body can include a `chart` block with dimensions in millimeters and DrawingML data.
Supported kinds include `column`, `bar`, `line`, `pie`, `doughnut`, `area`, and `scatter`.
Pie and doughnut use one series with nonnegative values and a positive total. Scatter uses
numeric `x_values`; omitted X coordinates are filled with consecutive positions starting at 1.
A v1 chart block always uses native HWPX data, even inside a v2 document. For `.hwp`, both
dry run and write reject the block with `chart_control_unrepresentable`.

### Chart options

The [v1 examples](../../examples/document-spec-v1/chart-options.json) compare two sets of bars on
one scale, show a percentage strip, color pie slices and grouped columns, and label a line.

- Set `data.stacking` to `none` (default), `stacked` or `percent` for columns, bars or areas.
  Stacked series need equal lengths. For `percent`, all values must be nonnegative and every
  category must have a positive total. Use `gap_width_percent` from 0 to 500 for columns and bars.
- Set `data_labels` on the chart data or override it on a series. Supply `show` and optionally
  `position` (`outside_end`, `inside_end` or `center`) and `number_format` (`0`, `0.0`, `0.00` or
  any of these with a trailing `%`). Formatting leaves the underlying values intact.
  Lines and scatter plots put outside labels above the marker and inside labels below it.
  Stacked bars and columns map outside labels to the center. Area and doughnut charts use
  automatic placement with a centered preview. Point overrides inherit this placement.
  Compose reports adjusted positions with `chart_label_position`. For percent stacks,
  the preview and HWP picture use percentage ticks unless you specify `axes.y.number_format`.
  The render report includes `chart_label_fit` when a requested label cannot fit.
- Use `"point_labels": {"0": false}` on a series to hide a tiny first segment's label while
  keeping its value. Indexes start at zero and must identify existing points. A nonempty
  `point_colors` array needs one `#RRGGBB` color per value in that series. Area charts use a single fill per series and reject point colors.
- Set `visible` and `gridlines` independently on `axes.x` and `axes.y`. The value axis `axes.y`
  also accepts `min`, `max` and the same `number_format` choices. Pie and doughnut have no axes.

### A picture for HWP

Use a [2.1 visual](../../examples/document-spec-v2/chart-options.json) with `content.type` set
to `chart` and the same data under `content.data`. Give it an ID, paragraph location, alt text,
width and height. Set `policy.hwp` to `prefer_native` or `force_visual_fallback` for a picture.
The default `required_native` refuses HWP. Leave `policy.hwpx` at its default for editable data.
Check the visual's report for `chart_picture` in the reason and font substitution warnings.
If `chart_label_fit` appears, enlarge the chart or hide selected labels and inspect the render.

### Minimal chart block

```json
{
  "type": "chart",
  "width_mm": 120,
  "height_mm": 65,
  "data": {
    "kind": "column",
    "title": "Enrollment",
    "categories": ["2025", "2026"],
    "series": [{"name": "Students", "values": [120, 145], "color": "#173F73"}]
  }
}
```
