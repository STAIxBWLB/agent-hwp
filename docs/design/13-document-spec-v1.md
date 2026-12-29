[한국어](13-document-spec-v1.ko.md) · [English](13-document-spec-v1.md)

# DocumentSpec v1

## Status and source of truth

`schemas/document-spec-v1.schema.json` is the normative wire contract for native structured
authoring. `hwp_cli::document_spec` is the versioned Rust/serde implementation. A change to either
requires the other, examples, and contract tests to change in the same commit.

Consumers compiling `schemas/edit-ops-v1.schema.json` must also load
`schemas/document-spec-v1.schema.json` and register it under its `$id`,
`https://hwp-cli.staix.net/schemas/document-spec-v1.schema.json`. EditOps references its block,
style and list definitions; validators may resolve them when compiling any batch, even one
without `insert_blocks`. Load both schemas from the same bundle. The CLI embeds and registers
both resources, so validation needs no network fetch. Insertion compiles blocks against a
header-only copy of the target, so it no longer clones sections or binary streams per operation.
New image streams are grafted by name afterwards: an identical stream is shared and a same-named
stream with different bytes is refused.

Reporting and transport. The edit report lists the inserted segments: one creation pair
(`before` null) for each segment `ahwp cat --segments v2` publishes inside the inserted top-level
paragraphs, read from the document right after the op, so the ids equal what a fresh `cat` shows
and a run id is directly addressable by `set_format`. One exception (#521): an inserted top-level paragraph that
publishes no segment (an empty or break-only one) is named by its paragraph id, which a fresh
`cat` does not list but `move_para` and `delete_para` accept, so every inserted paragraph has an id. `edit-report-v1` caps `changed` at 10,000
items, and a valid request can publish more (one 100 x 50 table is 15,002 segments), so the
report keeps the first 10,000 pairs in document order and states the real count in the optional
`changed_total`; its absence means the list is complete. A coarser report cannot be bounded
either, since one request may carry 20,000 blocks. `hwp_edit` accepts the op as an
`insert_blocks` array (the item is the edit-ops object without its `op` tag, deserialized by the
ops channel's own entry type, so CLI and MCP share one parser). Its image paths resolve against
the `base_dir` argument, itself a sandbox-checked read path; the `--root` roots bind every asset
read. With no `base_dir` image blocks are refused rather than read from the server's working
directory.

The contract is deliberately closed:

- root `version` is exactly `"1.0"`;
- every object rejects unknown properties;
- every union is explicitly tagged by `type`;
- invalid references, unsupported values, non-finite dimensions, and unavailable assets are typed
  errors, never warnings or silent substitutions;
- JSON and YAML map to the same data model;
- Omit optional fields or provide a value of the declared type. Explicit `null` is valid only
  where the schema allows it. Integer fields accept integral numbers such as `160.0` within the
  existing bounds. Fractional values and forbidden nulls identify the JSON path in either format.
  The same rules apply under `document` in a v2 wrapper.
- object maps use deterministic key ordering and compilation never depends on hash iteration order.

## Authoring model

```text
DocumentSpec
├── metadata
├── page
├── styles: {name -> StyleSpec}
├── lists: {name -> ListSpec}
└── sections[]
    ├── page override
    ├── header/footer: default, first, odd, even block lists
    ├── page_number
    ├── columns -> count, gap_mm, divider
    └── blocks[]
        ├── paragraph -> runs[]
        ├── table -> columns[] + rows[].cells[].blocks[]
        ├── image
        ├── equation
        ├── field
        ├── columns -> count, gap_mm, divider
        └── break: page | column | section
```

Section `columns` sets one to four equal text columns. A body `columns` block replaces
the setting from the next content paragraph. Tables, images and charts must fit the
active column. Returning to one column restores the body width below the tallest
column. See the [authoring manual](../manual/authoring.md#text-columns).

Paragraph runs are `text`, `hyperlink`, `field`, `equation`, `image`, or `line_break`.
A `hyperlink` run requires a single-line, nonblank `text` label and an absolute HTTPS `url`
with a host and no user information or whitespace. Each value accepts 1 to 4096 Unicode scalars.
Both formats reject control characters, U+FFFE and U+FFFF in either value.

Text runs may combine a named style with explicit run formatting. Explicit values win.
Paragraphs may reference a named list and zero-based level. Table cells support rectangular
`col_span` and `row_span`. Omit covered cells from later rows and cells.

Ordered lists request the Digit format. HWP compose refuses a declared marker/start that the
existing NUMBERING fallback cannot preserve; every supplied level must match its default marker
and start 1. A referenced level must also use a Digit slot in that record (zero-based 0, 2 or 4).
The native default ladder is `1. 가. 1) 가) (1) (가) ①`, not seven plain-digit levels. The same
check is shared with HWP `insert_blocks`, including table cells and header/footer blocks at
compose time. Use HWPX for custom numbering that the HWP fallback cannot preserve.

Conversion remains allowed: CLI stderr and MCP `ConvertReport.warnings` report
`numbering_default_substitution` with definition/level IDs and the changed template/format/start
categories whenever an unbacked modeled definition becomes that fallback. The warning does not
echo private marker text. Definitions with raw NUMBERING records and modeled levels equal to the
actual defaults do not produce this warning. Levels beyond the fallback's seven slots count only
when a numbered paragraph references that definition and level; unused HWPX or Markdown extension
levels do not warn. Differences within the seven slots still warn even if unused. A successful conversion is not a claim that its
requested list markers were retained. Compose's HWP verification separately checks used levels
before generic fallback projection, so substituted templates/starts or known default format
selectors cannot pass silently even if an authoring guard regresses.

All physical dimensions are decimal millimetres (`*_mm`), font/paragraph spacing is points
(`*_pt`), line height is a percent, colors are `#RRGGBB`, list levels are zero-based at use sites,
and table columns are declared left-to-right. String limits count Unicode scalar values, matching
JSON Schema `maxLength`, rather than UTF-8 bytes. Section `id` values are unique logical diagnostic
keys; HWP/HWPX has no matching payload field, so they are not serialized into the document.
Image assets must be PNG, JPEG, GIF, or BMP. When `height_mm` is omitted, the compiler reads the
pixel dimensions and preserves the intrinsic aspect ratio; invalid or zero-sized headers fail.

### Table formatting (#878)

Tables accept `align` (`left`, `center`, `right`), `outer_margin_mm` and `cell_defaults`.
Rows accept a minimum `height_mm`, `header` and `cell_defaults`. A cell overrides the row,
which overrides the table. Each formatting property, including each border side, resolves
independently. The v1 additions are optional. Older readers reject the new fields, so omit
them when targeting those readers. Specs without the fields keep their existing bytes, except a
table with a row where every cell is merged: a merged cell over that row now stores at least the sum
of its rows (#1011). Such a row has no minimum of its own; its `height_mm` counts toward the merged
cells, and a neighbouring row that its text makes taller can use it up. Tables whose cells hold more
than text and pictures alone in their paragraph, or text that ends in a line break, keep their
existing bytes (#1013).

- `fill` is a solid `#RRGGBB` or `none` to clear inherited shading. `vertical_align` takes
  `top`, `middle` or `bottom`. Both `padding_mm` and `outer_margin_mm` take a scalar or four
  values ordered left, right, top, bottom. A cell uses its own margins when its resolved
  values differ from the table's. See [the native flag rule](07-hangul-compat-rules.md#cell-margin-overrides-878).
- `borders` accepts `left`, `right`, `top` and `bottom`. Each requires `style` (`solid`, `dotted`,
  `dashed`, `double` or `none` to remove the line). Optional `width_mm` and `color` default to
  0.12 and black. Shared edges take the most specific declaration, then the first authored
  cell in row order. A merged side and all overlapping shorter sides share the decision.
  Equal border fills reuse a header entry.
- Only consecutive leading rows may be headers. A span cannot cross the header boundary.
  Repeating headers require floating placement for pagination. Rows break at their boundaries.
- Invalid colors, alignments, styles, unsupported line widths and out-of-range dimensions
  fail at the input path. If padding consumes the combined width of the spanned columns,
  widen a column or reduce padding at the reported level. A row fully covered by earlier
  spans is unsupported. Shorten the spans or remove the row and adjust them.

## Native-first execution contract

`ahwp compose SPEC -o OUTPUT` follows one pipeline for CLI and MCP:

1. bound and parse JSON/YAML;
2. validate the closed v1 contract and all cross-references;
3. resolve styles and assets relative to the spec file;
4. compile deterministic `hwp_model::Document`;
5. in dry-run mode, return the plan/report without writing;
6. otherwise stage through the shared atomic publisher;
7. reject every writer `DROP:` warning;
8. reopen the staged HWP/HWPX and compare semantic signatures;
9. publish only after verification succeeds.

`deterministic=true` means byte-reproducible output for the same spec, asset bytes, and target
format, including across different output paths and wall-clock times. The report's `output` string
still reflects the caller's requested path and is not part of the document bytes.

Native compilation is the default and the report always sets `native=true`. An unsupported native
request fails with a stable issue code/path. Visual fallback is policy, not an implicit recovery:
it is disabled unless the caller sets `--allow-visual-fallback` (or the MCP boolean), and every
actual fallback must be listed in `visual_fallback_used`. v1 has no request that automatically
falls back, so opting in does not convert an unsupported native feature into success.

The v1 native intersection deliberately fails closed for distinct first-page headers/footers,
non-decimal page numbers, unequal page-number side characters, and non-empty
image `alt`. The last item remains in the schema for forward compatibility but is never silently
dropped; support requires a future Picture description model implemented by both writers.

## Limits

The implementation applies a 4 MiB spec limit, 64 sections, 20,000 blocks, 100,000 runs, 100,000
table grid slots, 16 nested block levels, 2,000,000 text scalars, 64 MiB per asset, and 128 MiB
total unique asset bytes. Names are at most 128 Unicode scalars, short strings 4,096, descriptions
32,768, and equation scripts 100,000. Page/dimension ranges are checked before allocating or
publishing. Every violation is returned as a typed validation issue.

## Compatibility

DocumentSpec 1.0 permits optional table formatting (#878), typography (#882), pagination
(#884) and column (#881) fields under the existing version. Styles and text runs can set
`char_width_percent` and `letter_spacing_percent`. Styles can also set `indent_first_line_mm` and
`tab_stops`. Paragraphs and styles can set `keep_with_next` and `keep_lines`. An explicit
`false` overrides an inherited `true`. A table can override `placement` and an inline table
can set `keep_with_next` on its host paragraph. The `columns` block changes the column layout.
A multi-column section refuses keep rules, line spacing below 100 percent and table and
image captions. Older readers can reject these additions.

Other additions that v1 readers would reject require a new explicit schema version. Existing v1
meanings stay the same. Future versions use separate Rust variants and schema files.
