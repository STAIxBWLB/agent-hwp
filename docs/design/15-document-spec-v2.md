[한국어](15-document-spec-v2.ko.md) · [English](15-document-spec-v2.md)

# DocumentSpec v2

## Status and source of truth

`schemas/document-spec-v2.schema.json` is the normative input contract and
`schemas/document-report-v2.schema.json` is the normative compose-report contract.
`hwp_cli::document_spec_v2` is their closed Rust/serde implementation. The v2 `document` property
contains a DocumentSpec v1 body.

The renderer and HWP line cache use the same body geometry for equal, left-to-right
newspaper columns. At a mid-page change, the new region starts 1136 HWPUNIT below the
lowest line bottom across the preceding columns, including an inline table's line.
The shared #954 calculation includes row growth, outer margins and a one-line
caption above or a caption with horizontal text below. A saved anchor that predates the growth cannot shorten this extent.
Trailing spacing does not enter that measurement. Later pages start at the body top.
The Hangul 12.30 saves and PDF exports for #881 cover text and standalone inline tables,
explicit column breaks, overflow and a return to full width. The same rule applies with
complete body line records or with all body lines laid out from scratch. Partial caches
and other objects retain the existing measured layout rules and fallback. Neither the
application stamp nor the source format establishes layout geometry.
Retained native paragraphs replay their column definitions, breaks and saved line positions
before an edited suffix is measured. Hyperlinks and click-here fields flow with their display
text. Compose checks the controls again after inserting v2 visuals. It refuses a table of
contents together with a multi-column section (#984). A section strip there is as wide as a line of
its column, and a column too narrow for a strip is refused. Compose also refuses line
spacing below 100 percent there, because the start of the next region does not count it (#881), and
table and image captions, because their width and lines are not measured (#1004), and tab
characters in the text, because the place a tab reaches is not measured and the leader of a stop past
the line would cross the next column (#1006). These refusals and the one for keep rules include blocks in table
cells. In a cell of such a section it also refuses a table, a chart, an equation, a floating image, and an
image that shares its paragraph with text or another object, whether the block or a 2.1 visual puts it there: the row height
leaves them out, so the next region would start inside the table (#1000). A line break at the end of a cell is refused too when
only merged cells cover a row of the table: the synthesized line of such a table can be lower than its grid
(#1013). In any cell there, text larger than the first character of its paragraph is refused as well, because the
synthesized line counts the first size only (#987). Known limits: an inline picture that is taller than the page body with its space before (#994), a page move right
after the return to one column (#998), the start of a region after paragraphs with line spacing other
than 160 percent in the `.hwpx` preview (#1005), and the position of text, tables and pictures at the end of a
column or page in a multi-column section, with the paragraph after a tall picture with space before
it or trailing line breaks (#1000), and in `.hwp` the paragraph after a table with wrapped text in a cell
narrower than 1440 HWPUNIT, in one column too (#1013). In `.hwp`, the first saved line of a
list leaves out the marker width (#1008) and saved line starts after adjacent fields are too early (#1009),
so such lines can pass the edge of the column; one column has both defects too.
A standalone, sized inline picture or HWPX chart without a caption or outer margins
that is taller than the text line of its paragraph uses its own height for the line and
85 percent of that height for the baseline. A smaller one keeps the text line.
Hangul 12.30 saved the 60 by 30 mm picture and 70 by 40 mm chart in #881 at
1900 HWPUNIT with heights 8504 and 11339, baseline offsets 7228 and 9638 and
line spacing 600. The next lines start at 11304 and 14139. Saved widths round
down to a multiple of four (22960 in two columns, 48188 on return). An unsupported
control that would disable column flow fails composition.
When Hangul balances columns before another definition without an explicit column break,
the renderer follows saved positions but fills columns sequentially without them, so
pagination can differ (GC-6).

Version 2 intentionally freezes only visual operations that the writers and post-write verifier can
prove:

- exact PNG, JPEG, GIF, or BMP embedding;
- deterministic crop/rotation/resize to PNG when fallback is explicitly allowed;
- a bounded, closed SVG geometry subset rasterized to deterministic PNG;
- native inline rectangle text boxes in HWPX
- inline chart visuals starting in 2.1;
- native inline shapes and shape groups in HWPX starting in 2.1;
- inline images at table cell paragraphs starting in 2.1;
- floating pictures at a stated place in the body, a header or a footer starting in 2.1;
- a one-page table of contents after a cover, over a stated range of body sections
  (`report_blocks.body_toc`), starting in 2.1.

Automatic diagram layout, connectors, freeform curves, shape rotation and opacity, native
floating shapes, SVG text, and any implicit visual fallback are outside this version. They require a later schema
version after a deterministic font/rendering or native writer contract exists.

## Target policy

Every visual has independent `policy.hwp` and `policy.hwpx` values:

- `required_native` (default): fail if the target cannot preserve the requested representation
  natively;
- `prefer_native`: use native representation when available, otherwise use only a proven visual
  fallback;
- `force_visual_fallback`: require the proven fallback path.

Omitted targets default to `required_native`. The deprecated CLI/MCP
`allow_visual_fallback` flag remains a DocumentSpec v1 compatibility input. Passing it with v2 is a
typed `policy_conflict`; it never overrides per-target v2 policy.

## Chart visuals in 2.1

For `content.type = chart`, `content.data` references the v1 `$defs/chartData` definition. The
visual supplies its own ID, paragraph location, dimensions, alt text and target policy. A chart
block inside `document` has no visual policy. HWP dry run and write both refuse that block with
`chart_control_unrepresentable`.

HWPX native selection reports `native_hwpx_chart_available`. HWP requires explicit
`prefer_native` or `force_visual_fallback` to render a picture. The affected visual's reason
contains `chart_picture`. The picture cannot carry editable chart values. Keep the source spec
for edits. Inspect `chart_font_resolved` and `chart_font_substituted` for the rendering fonts.
Missing fonts fail with `chart_font_missing`. Set `HWP_FONT_DIR` to the font directory or add
the requested font to the isolated font list. If `chart_font_load` names a file, check its path or replace it
with a readable font in the isolated list. A `chart_label_fit` warning calls for checking the
rendered labels at the requested size. Native editing and save/reopen fidelity require separate
verification in Hangul.

In [Hangul tests on clustered bars](https://github.com/STAIxBWLB/agent-hwp/pull/934#issuecomment-7975623952),
a series with its own label settings ignored chart defaults and hid values unless explicitly
enabled. The writer sets series visibility and writes the format and supported position on
each enabled point. For imported charts with conflicting point styles, the preview uses the
single style available for that series.

When importing a readable HWPX chart, ahwp keeps the values and supported styles.
It omits unsupported style groups independently. An unsupported grouping displays
the series unstacked. A missing or out-of-range point index is ignored, and a
repeated index has no point label override. The original chart part is retained.
DocumentSpec validation still rejects unsupported options.

## Shapes and groups in 2.1

`content.type = shape` draws one shape in the visual's box. `content.type = group` draws 2 to 500
shapes that move and scale as one object; Hangul does not draw the label of a group of one. Each entry of `children` gives a box in millimetres from the
top left of the group and a `shape`. A child box must stay inside the group, and later children paint
over earlier ones. Version 2.0 refuses both types with `shape_requires_v2_1`.

| `kind` | Geometry | HWPX element |
|---|---|---|
| `rect` | the box, with `corner_radius_percent` from 0 to 50 | `hp:rect` |
| `ellipse` | the ellipse inside the box | `hp:ellipse` |
| `line` | two `points_mm`, with optional `arrow_start` and `arrow_end` | `hp:line` |
| `polygon` | 3 to 1000 `points_mm` | `hp:polygon` |
| `arc` | `points_mm` for the centre, start and end of a quarter ellipse | `hp:arc` |
| `chevron`, `pentagon_arrow`, `hexagon`, `triangle`, `speech_bubble`, `ribbon` | fixed outline scaled to the box | `hp:polygon` |

`points_mm` are measured from the top left of the shape's box and must lie inside it. Once
rounded to HWPUNIT (1/7200 inch), a line needs two distinct points and an arc or polygon three that are not all on one line; a
shape without them is refused. A shape has a
solid `fill` or a two-color `gradient`, and an optional `border` with one of six dash styles. A line
and an arc need a border and take neither a fill nor text. A shape with no fill, gradient, border or
text is refused.

The gradient's `angle_deg` is the angle Hangul stores, in whole degrees. 0 and 180 run from the first
color at the top to the second at the bottom, and 90 and 270 run from left to right. At other angles
Hangul fades from a slanted line to both sides, while `ahwp render` draws one direction, so prefer 0
or 90.

`text.blocks` holds v1 paragraphs that use the document's styles. Lists, tables, fields, images and
hyperlinks inside a shape are refused, as is a character XML cannot hold. The text of one visual is at
most 32768 characters and 1000 line breaks. `vertical_align` defaults to `center` and `padding_mm` to 1
(at most 231.19). Padding must leave at least 8 pt (2.83 mm) of width and 1 mm of height for the text, and so must the
indent of a paragraph's style for the width, first-line or hanging. A
paragraph cannot end in a line break (use an empty paragraph), and its style needs a
`line_height_percent` of at least 100, because closer lines overlap. The box never grows to fit its text. Compose lays each label out with the fonts on this machine and
reports `shape_text_fit` with the path of the shape or child whose text needs more height or
width than the box has. `shape_text_fit_unchecked` means that the check could not run. The text is kept in both cases.
The check and the `.hwp` picture follow the lines Hangul saves for a text box: a line is as tall as the
largest character size on it, and paragraph spacing and margins count. `ahwp render` of the `.hwpx` file
is less exact until Hangul has saved it: it takes every line height from the paragraph's first run and
leaves out the space between paragraphs.

HWPX reports `native_hwpx_shape_available`. HWP has no native writer for shapes: `required_native`
is refused, and `prefer_native` or `force_visual_fallback` renders the shape or the whole group as one
picture, with `shape_picture` in the reason. The picture cannot be edited, so keep the source spec.
Borders and arrowheads reach outside the stated box. The picture includes them and keeps the shape at
its stated size, so the picture is larger than the box; the report gives its size in `dimensions`,
and the limit on the total pixels of one spec counts it. A shape or group whose dashed and dotted
outlines take over 900,000 dashes together is refused, because the picture could not show them.

A group holds shapes only, not pictures. Draw a simple icon from shapes, or place an image visual and a
shape in the same paragraph. `ahwp render` stacks several inline objects of one paragraph from the left
edge, whereas Hangul sets them along the line after the text, so give an object its own paragraph when
the rendered page matters.

## Accessibility and placement

`alt` is mandatory. The embedded object description is derived as `title + "\n\n" + alt` when a
distinct non-empty title exists, otherwise as trimmed `alt`. The result must be XML-safe, contain no
carriage return, and fit 65,535 UTF-16 code units. Text-box content has the same character gate.

Placement is `inline` unless a 2.1 visual states a floating one (next section). Multiple inline objects at one paragraph location retain visual
array order through paragraph control order; inline z-order is canonically zero in both HWP and HWPX.
`location.paragraph` counts the paragraphs of the compiled section. Paragraph 0 holds the section
settings, so the first block of a section is paragraph 1. A `columns` block has no paragraph of its
own: it belongs to the paragraph of the content after it. The same holds for a column break where the
section has several columns and a content block follows directly. Any other column break takes a
paragraph: one before another break or a `columns` block, one at the end of the section, and one where
the section has a single column. A page break always takes one.

## Floating visuals in 2.1

`placement` is the word `inline` (the default) or an object that puts the box at a stated place:

```json
"placement": {
  "mode": "floating", "anchor": "paper", "wrap": "behind_text",
  "horizontal": {"offset_mm": 0}, "vertical": {"align": "bottom"},
  "z_order": 0, "outer_margin_mm": 0, "allow_overlap": false
}
```

| `anchor` | `wrap` | Measured from | The box must stay in |
|---|---|---|---|
| `paper` | `behind_text`, `in_front_of_text` | the corner of the paper | the paper |
| `page` | `behind_text`, `in_front_of_text` | the corner of the body, inside the margins, header and footer | the paper |
| `paragraph` | `square`, `top_and_bottom` | the left edge of the column and the top of the paragraph | the column |

These six pairs are the ones a genuine Hangul file was measured for. Any other pair, `column` included,
fails with `unsupported_placement`, and the message lists the supported set. A word the format does
not know, such as `tight`, fails as `parse_error`, and the message lists the known words.

- `horizontal` and `vertical` each hold either `offset_mm` or `align` (`left`, `center`, `right`; `top`,
  `center`, `bottom`). The compiler never picks a position. It turns an alignment into the matching
  distance, so the file holds explicit offsets. A paragraph anchor aligns to `top` only.
- A box that leaves its area is refused with `layout_overflow` at the axis that does not fit. For a
  paragraph anchor the distance left on the page is known after layout only, so the vertical check uses
  the body height.
- Boxes at the same paragraph may overlap only when both set `allow_overlap`, otherwise the later one gets
  `visual_overlap`. With the same `wrap` they also need different `z_order` values
  (`ambiguous_z_order`); the higher number is painted later. Boxes at different body paragraphs are not
  compared, because their pages are known after layout only. `ahwp render` draws those in
  paragraph order, whatever their `z_order` (#1024).
- A body visual at `paper` or `page` needs a paragraph without a table, an inline object or a visual anchored
  to the paragraph, otherwise it fails with `unsupported_placement` at `placement.anchor`. The overlap of
  the two is not known before layout, and `ahwp render` would move the visual into the text.
- A visual cannot stand at or after a column break in its section, at a heading that
  `report_blocks.section_strips` replaces, or, whenever `report_blocks.toc` is on, at paragraph 0 of
  section 0: the option reserves that empty paragraph, even in a document without a heading to list. These fail with `unsupported_placement` at
  `placement`. A page break is allowed.
- When the paragraph of a `paper` or `page` visual crosses a page or moves whole to the next page,
  `ahwp render` draws the visual in the text and moves what follows (#1027). The file holds the stated
  place. A short paragraph right after a page break, such as a cover title, avoids this.
- A paragraph anchor was measured at paragraphs without a left margin. At an indented paragraph the box
  may be drawn to the right by that margin, which the column check does not count.
- An empty paragraph keeps its height when a visual is anchored to it. An empty list item is the
  exception: in `.hwpx`, `ahwp render` gives it a number and a slightly taller line, so the items after
  it count one higher than without the visual.
- The place, the area and the overlap are those of the stated box. The outline of a shape is drawn around
  its box, so half of the line width may reach past the paper edge or into a neighbor.
- `outer_margin_mm` applies to a paragraph anchor with `square` only.
- `location` names a body paragraph, or a header or footer paragraph as described below. Table cells
  take no floating visual yet, and neither does the body of a section with several columns, even where
  it returns to the full width. The object is anchored before the paragraph text, as in files Hangul saves: Hangul measures a paragraph
  anchor from the line that holds the object. It also comes before a field or hyperlink that starts the
  paragraph, so an edit of the field value keeps it. A header or footer that holds a picture is the exception in a
  saved `.hwp`: an edit of its text or fields stops with `raw_backed_edit`, so change the spec and compose
  again. Objects at one paragraph are written in ascending
  `z_order`; the report keeps the order of the spec.
- Only pictures were measured. A shape, group or chart needs `prefer_native` or `force_visual_fallback`
  and is then stored as a picture. With `prefer_native` the reason is
  `native_floating_object_unmeasured`. A text box has no picture fallback, so a floating one is refused;
  use a rectangle shape with text instead. The picture of a shape, group or chart has a white
  background, so a shape without a fill hides what lies behind its box.

Hangul lays text out around a `square` or `top_and_bottom` picture when it opens the file. `ahwp render`
does the same for body text in one column when the picture is the only object of its paragraph (picture,
table, shape, chart or equation) and comes before the paragraph's text; without
saved lines, as in every `.hwpx` from `ahwp compose`, a `square` picture must also touch the left or right
edge of the column. Lines beside a `square` picture are narrowed, and lines at a
`top_and_bottom` picture start below it. It does not yet do so, and can draw text over the picture, when
text would run on both sides of it, when the picture is rotated, when the paragraph holds
another object or has text before the picture, or when that paragraph crosses a page or moves whole to the next page (#1027). The same holds for
a `.hwp` from `ahwp compose`, because the lines it stores ignore the picture: preview the `.hwpx` instead.
Pictures behind or in front of the text are drawn at their stated place and move no text.

### Headers and footers

`location.header` or `location.footer` replaces `location.paragraph` for a picture that repeats on every
page its header or footer shows on, such as a chapter tab:

```json
"location": {"section": 1, "header": {"pages": "default", "paragraph": 0}}
```

- `pages` is `default` (the default), `odd` or `even`, and the section must author that header or footer.
  `paragraph` counts its paragraphs from 0.
- It needs version 2.1 (`header_footer_location_requires_v2_1`) and a floating placement on `paper` or
  `page` with `behind_text`. Anything else fails with `unsupported_placement`. A paragraph of a
  header or footer may also hold a table or an inline image.
- Offsets are measured as in the table above. The file stores them from the corner of the header or
  footer box instead, because Hangul measures both anchors from there, so `ahwp cat --format json` reports
  the stored distances.
- Hangul paints the body's `behind_text` pictures first, then the header's, then the footer's, then
  paragraph shading, and all text above them. `z_order` orders only the pictures of one of the three. A full-page
  `behind_text` body picture therefore never hides a chapter tab.
- Boxes certain to share a page need `allow_overlap` on both, as in the body: two in headers or footers
  shown on the same pages, or one at `paper` or `page` in the body and one in a header or footer that
  is shown on odd and even pages alike. That is the `default` one of a section without an `odd` or `even`
  one of the same kind. A body visual anchored to its paragraph is not compared with either.
- A header belongs to one section, so give each chapter its own section. `page_number.start` is stated
  for each section, so adding a page to one chapter does not renumber the next. The body sections of
  `report_blocks.body_toc` are the exception: their numbers run on from the first one.

`ahwp render` paints in the same order. One pair is not measured in Hangul yet: `ahwp render` draws
header and footer text after an `in_front_of_text` body picture, so the text stays visible on top of
the picture (#1024).

## Images in table cells in 2.1

`location.cell` replaces `location.paragraph` for an image that belongs to a table cell:

```json
"location": {"section": 0, "cell": {"table": "photos", "row": 0, "column": 1, "paragraph": 0}}
```

- `table` is the authored `id` of a table block directly in the section body. The id must be used once
  in the compiled section. Tables inside cells, headers and footers have no address.
- `row` and `column` are zero-based grid coordinates of the cell's top left corner. Columns covered by a
  merge from an earlier cell or row still count. A place inside a merged cell is refused with
  `covered_cell`, which names the corner to use.
- `paragraph` is the zero-based paragraph within the cell. An empty paragraph gives the picture its own
  line, and the next paragraph can hold an editable caption. In a paragraph with text the picture goes
  after the text. Hangul lays the line out again on opening and draws both on it, but `ahwp render`
  still draws the picture over the text, and the line height stored in a `.hwp` is that of the text.
  A body paragraph has the same limit (#977).

Targets are found before the contents table and section strips are generated, so those never move a
picture. Only `image` content is accepted (`cell_location_requires_image`), and version 2.0 refuses the
field with `cell_location_requires_v2_1`. A plain image keeps its source bytes, and the description,
asset and policy rules above and below are the same as in the body.

The image must fit between the cell's left and right padding: the sum of the covered column widths less
both paddings, each rounded to HWPUNIT as the writers do. The width of the image is converted the same
way, so an image as wide as an unpadded column fits. A cell without padding of its own has the
table's. One HWPUNIT more is accepted, for rounding: a 40 mm image (11339) fits in two unpadded 20 mm
columns (11338). An image wider than that is refused with `layout_overflow` at `$.visuals[i].width_mm`;
it is never scaled. An `image` block in the cell has the same limit, except in a table without any
formatting when the whole `sections[]` entry stays in one column: there the limit is the body width, as
it was before cells could be formatted.
An unknown table or an index out of range is `invalid_location`, and an id used twice is
`ambiguous_location`. Every index in a location, for a body paragraph too, is a whole number of zero or
more (`1`, `1.0` and `1e0` are the same); anything else is `invalid_value` at that field. Every refusal
exits 1 and leaves an existing output file as it was. Specs without cell locations compile to the same bytes.

## Contained assets and SVG fallback

Asset paths contain relative normal components only. The compiler opens them below the spec
directory without following links, rejects hard links, reads a bounded immutable snapshot once, and
uses those same bytes for validation, hashing, transformation, and embedding. A path is limited to
4,096 Unicode scalars and 4,096 UTF-8 bytes. JSON Schema `maxLength` expresses the scalar bound; the
runtime containment gate enforces both bounds.

The SVG subset permits only `svg`, `g`, `rect`, `ellipse`, `circle`, `line`, `polyline`, and `polygon`
with element-specific numeric/color attributes. It rejects DTDs, processing instructions, scripts,
styles, text, paths, transforms, prefixes, external references, resource elements, and unsupported
attributes. Canonical sanitized SVG is parsed with resource lookup disabled and rendered at the
declared output pixel size. Source SVG is never embedded. Reports distinguish source, sanitized SVG,
semantic, and final PNG hashes.

Per-item and aggregate byte, pixel, element, nesting, point, and render-work budgets run before
publication. Empty or fully transparent SVG renders fail.

Crop fields are independently bounded to 0..1 by JSON Schema. Because draft 2020-12 cannot express
arithmetic between sibling properties, the runtime semantic gate additionally requires
`x + width <= 1` and `y + height <= 1`; violations are typed `invalid_crop` errors.

## Execution and semantic verification

CLI and MCP dispatch by the top-level `version` and share the same compile/publish path. Non-dry-run
composition stages output atomically, rejects writer `DROP:` warnings, reopens the staged HWP/HWPX,
and compares the full canonical document projection. The projection normalizes only exact
writer-generated scaffolding and caches. PNG bytes and hash identity, dimensions, derived object
description, inline placement/order, and all other active semantics remain part of the comparison.

The report contains no source path, title, alternative text, description, or output path. It records
stable policy/representation reasons plus semantic, source, sanitizer, and media hashes.
