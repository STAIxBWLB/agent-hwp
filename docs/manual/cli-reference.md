<!-- Generated document. Do not edit by hand. Regenerate with: HWP_UPDATE_DOCS=1 cargo test -p agent-hwp --test cli_reference -->

[한국어](cli-reference.ko.md) · [English](cli-reference.md)

# ahwp CLI command reference

This document is generated from the clap definitions of the `ahwp` CLI. Do not edit it by hand: when a command or flag changes, regenerate it with `HWP_UPDATE_DOCS=1 cargo test -p agent-hwp --test cli_reference`. A CI test enforces that it stays in sync with the code.

## Global options

| Option | Value | Default | Description |
|---|---|---|---|
| `--lang` | `en` \| `ko` |  | Language for help and common CLI diagnostics (default: locale, then English). HWP_LANG also works |
| `--color` | `auto` \| `always` \| `never` | `auto` | Color mode for human output |
| `--ascii` |  |  | Use ASCII markers in human output |

## Command index

- [`ahwp info`](#ahwp-info)
- [`ahwp cat`](#ahwp-cat)
- [`ahwp grep`](#ahwp-grep)
- [`ahwp convert`](#ahwp-convert)
- [`ahwp merge`](#ahwp-merge)
- [`ahwp split`](#ahwp-split)
- [`ahwp render`](#ahwp-render)
- [`ahwp new`](#ahwp-new)
- [`ahwp compose`](#ahwp-compose)
- [`ahwp template`](#ahwp-template)
- [`ahwp diff`](#ahwp-diff)
- [`ahwp compare`](#ahwp-compare)
- [`ahwp edit`](#ahwp-edit)
- [`ahwp fields`](#ahwp-fields)
- [`ahwp bookmarks`](#ahwp-bookmarks)
- [`ahwp styles`](#ahwp-styles)
- [`ahwp slots`](#ahwp-slots)
- [`ahwp fill`](#ahwp-fill)
- [`ahwp validate`](#ahwp-validate)
- [`ahwp redact`](#ahwp-redact)
- [`ahwp lint`](#ahwp-lint)
- [`ahwp certify`](#ahwp-certify)
- [`ahwp corpus`](#ahwp-corpus)
- [`ahwp mcp`](#ahwp-mcp)
- [`ahwp serve`](#ahwp-serve)
- [`ahwp update`](#ahwp-update)
- [`ahwp paper`](#ahwp-paper)
- [`ahwp paper inspect`](#ahwp-paper-inspect)
- [`ahwp paper build`](#ahwp-paper-build)
- [`ahwp paper anonymize`](#ahwp-paper-anonymize)
- [`ahwp skill`](#ahwp-skill)
- [`ahwp skill export`](#ahwp-skill-export)
- [`ahwp dump`](#ahwp-dump)

## `ahwp info`

Show document information

Show file information: format, version, properties and stream list

**Usage:** `ahwp info [OPTIONS] <file>`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `<file>` |  |  | Target HWP/HWPX file |
| `--json` |  |  | Print as JSON, including the HWP/HWPX protection rewrite verdict |
| `--body-stats` |  |  | Also parse the body and report table placement counts (tables/inline/floating). Off by default: plain info works on files whose body no longer parses |

**Examples**

```sh
ahwp info report.hwp
```

## `ahwp cat`

Extract document text

Extract text

**Usage:** `ahwp cat [OPTIONS] <file>`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `<file>` |  |  | Target HWP/HWPX file |
| `--format` | `plain` \| `markdown` \| `json` \| `html` \| `csv` | `plain` | Output format |
| `--json` |  |  | Print as JSON |
| `--preview` |  |  | Print only the PrvText preview, without parsing the body |
| `--with-header-footer` |  |  | Also extract header and footer text (default: excluded) |
| `--with-hidden` |  |  | Also extract hidden comment text (default: excluded) |
| `--with-memos` |  |  | Append the document's memos (comments) after the body: number, anchored text, UTC creation time and body (plain/markdown). Authors are omitted unless --memo-authors is also given |
| `--memo-authors` |  |  | With --with-memos, also print each memo's author (an account name) |
| `--with-segments` |  |  | Emit the output together with the source coordinates of each output character range, as a one-line JSON envelope. Version selected by --segments; v1 is markdown-only, v2 also accepts --format json |
| `--segments` | `v1` \| `v2` | `v1` | Segment envelope version for --with-segments. v1 is the pinned v0.8.x envelope (markdown only); v2 publishes the seven segment kinds, stable ids and per-segment style, and is accepted for markdown and json |
| `--password` | `<password>` |  | Password supplied directly on the command line |
| `--password-stdin` |  |  | Read one UTF-8 password line from standard input |

**Examples**

```sh
ahwp cat report.hwp
```

## `ahwp grep`

Search document text

Search paragraph text (grep semantics; non-zero exit when no match)

**Usage:** `ahwp grep [OPTIONS] <pattern> <file>`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `<pattern>` |  |  | Pattern to find (substring match) |
| `<file>` |  |  | Target HWP/HWPX file |
| `--ignore-case` |  |  | Case-insensitive match |

**Examples**

```sh
ahwp grep budget report.hwp
```

## `ahwp convert`

Convert a document to another format

Convert between formats

**Usage:** `ahwp convert [OPTIONS] <inputs>...`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `<inputs>` |  |  | Input HWP/HWPX files ("-" reads stdin; multiple inputs require --out-dir) (repeatable) |
| `-o, --output` | `<output>` |  | Output file path ("-" writes stdout for text formats: md/json/html/txt/csv; required with a single input) |
| `--out-dir` | `<out-dir>` |  | Output directory for multiple inputs (file names are "<stem>.<ext>", requires --to) |
| `--to` | `hwp` \| `hwpx` \| `md` \| `json` \| `html` \| `pdf` \| `odt` \| `txt` \| `csv` \| `docx` |  | Output format (inferred from the extension when omitted) |
| `--strict` |  |  | Fail when data that cannot be preserved (opaque) is found during conversion |
| `--loss-report` | `<loss-report>` |  | Write the typed preservation ledger (hwp-preservation-report-v1) as JSON to this path, even when the conversion succeeds without loss (single input only). The preservation inspection only runs for hwp/hwpx targets; for other output formats (docx, md, ...) the ledger holds only a legacy (HWPML, HWP 3.x) reader's omissions |
| `--preserve-layout` |  |  | Preserve the line layout cache (unmodified round-trips only; Hancom treats a layout inconsistent with the content as tampering, so it is dropped by default) |
| `--embed-bin` |  |  | Embed attached binaries (images) as base64 in JSON output (self-contained JSON) |
| `--media-dir` | `<media-dir>` |  | (md) Image extraction directory, default "<output stem>.media". A relative path resolves against the output file and links use the path as given (e.g. figs) |
| `--with-header-footer` |  |  | (md) Also include header and footer text (default: excluded) |
| `--with-hidden` |  |  | (md) Also include hidden comment text (default: excluded) |
| `--font-dir` | `<font-dir>` |  | (pdf) Additional font directory (repeatable; defaults to HWP_FONT_DIR or fonts/) |
| `--password` | `<password>` |  | Password supplied directly on the command line |
| `--password-stdin` |  |  | Read one UTF-8 password line from standard input |

**Examples**

```sh
ahwp convert report.hwp -o report.hwpx
```

## `ahwp merge`

Merge documents in input order

Combine several HWP5/HWPX inputs into one output, one Section per input in argument order (page/footnote/outline numbering keep each input's own start/continue settings and may need manual adjustment after merging)

**Usage:** `ahwp merge [OPTIONS] --output <output> <input> <input>...`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `<input>` |  |  | Input HWP/HWPX files, two or more, in the order they are concatenated (standard input "-" is not accepted; pass file paths directly) (repeatable) |
| `-o, --output` | `<output>` |  | Output file path (".hwp" writes HWP5, ".hwpx" writes HWPX) |
| `--strict` |  |  | Fail when data that cannot be preserved (opaque) is found while merging |
| `--loss-report` | `<loss-report>` |  | Write the typed preservation ledger (hwp-preservation-report-v1) as JSON to this path, even when the merge succeeds without loss |
| `--password` | `<password>` |  | Password supplied directly on the command line |
| `--password-stdin` |  |  | Read one UTF-8 password line from standard input |

**Examples**

```sh
ahwp merge cover.hwp report.hwp -o combined.hwp
```

## `ahwp split`

Split a document by section or page range

Divide one document into several outputs, one per section by default (page ranges are opt-in via --pages and are an estimate that may not match Hancom's own pagination)

**Usage:** `ahwp split [OPTIONS] --out-dir <out-dir> <input>`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `<input>` |  |  | Input HWP/HWPX file |
| `--out-dir` | `<out-dir>` |  | Output directory (file names are "<input stem>-NNN.<lowercased input extension>") |
| `--pages` | `<pages>` |  | Page range to split on instead of section boundaries, "N" or "N-M" (1-based, inclusive, repeatable). Boundaries come from the page starts Hancom itself saved in the document's layout cache — a boundary that falls inside a paragraph rounds forward to the next paragraph's start, and the estimate may not match what Hancom itself would paginate |
| `--from` | `<from>` |  | Start a fragment at a heading, bookmark or address Extract one typed range instead of splitting: where it starts, as "heading:<text>" (the one body paragraph whose own text equals it, as `ahwp cat` prints it: tabs, line breaks and non-breaking spaces count), "bookmark:<name>" or "at:<section>.<paragraph>" (both 0-based). The range is a run of top-level body paragraphs of one section, so a table is taken whole; the fragment keeps the section setup, the whole header and every binary it uses. A binary is left out only when nothing in the fragment provably uses it: a reference the tool cannot read (an image fill, a raw shape or OLE object) keeps them all and is reported |
| `--to` | `<to>` |  | End a fragment at a heading, bookmark or address Where the range ends, same syntax as --from (default: the end of the start's section) |
| `--end-exclusive` |  |  | Leave the --to paragraph out of the range (it is included by default) |
| `--source-sha256` | `<source-sha256>` |  | SHA-256 (hex) of the source file the selection was made against; a different file is refused before anything is written |
| `--range-report` | `<range-report>` |  | Write the range report (hwp-range-extraction-v1: source hash, selection by anchor kind and address, never anchor text, source-to-output addresses, the kept, kept-unverified, excluded and dropped-by-format binaries and the unreadable reference sites) as JSON to this path, published together with the fragment. Not written unless given; it may not be the same file as --loss-report |
| `--strict` |  |  | Fail when data that cannot be preserved (opaque) is found while splitting |
| `--loss-report` | `<loss-report>` |  | Write the typed preservation ledger (hwp-preservation-report-v1) as JSON to this path, even when the split succeeds without loss |
| `--password` | `<password>` |  | Password supplied directly on the command line |
| `--password-stdin` |  |  | Read one UTF-8 password line from standard input |

**Examples**

```sh
ahwp split report.hwp --out-dir sections
```

## `ahwp render`

Render document pages

Render pages

**Usage:** `ahwp render [OPTIONS] --output <output> <input>`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `<input>` |  |  | Input HWP/HWPX file |
| `-o, --output` | `<output>` |  | Output file path |
| `--pages` | `<pages>` | `all` | Page range: "1", "1-3", "all" |
| `--dpi` | `<dpi>` | `96` | Resolution in DPI (finite, 36..=600) |
| `--format` | `png` \| `svg` \| `pdf` \| `jpeg` \| `webp` |  | Output format (inferred from the extension when omitted) |
| `--report` | `<report>` |  | Write a closed machine-readable render report atomically |
| `--layout-json` | `<layout-json>` |  | Write layout geometry as JSON Write per-page segment geometry (hwp-render-layout-v1) atomically. Boxes are in points with the page origin at top-left, so the file is identical for PNG, SVG and PDF and at any --dpi. Recording is opt-in, and the cost is asymmetric: a render without this flag pays nothing at all, while a render with it lays the document out a second time to record spans, roughly doubling render time |
| `--receipt` | `<receipt>` |  | Bind one PDF render to its layout and report Write a receipt (hwp-render-receipt-v1) with the SHA-256 digests of the input, the PDF, the --layout-json file and the --report file, together with the selected pages, the renderer version and the font coverage. It needs PDF output, --layout-json and --report, and is written last, only when every other file was written. The path must not exist yet; nothing there is deleted or replaced |
| `--font-dir` | `<font-dir>` |  | Additional font directory (repeatable) |
| `--password` | `<password>` |  | Password supplied directly on the command line |
| `--password-stdin` |  |  | Read one UTF-8 password line from standard input |

**Examples**

```sh
ahwp render report.hwp -o report.pdf
```

## `ahwp new`

Create a document

Create a new document

**Usage:** `ahwp new [OPTIONS]`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `-o, --output` | `<output>` |  | Output HWP/HWPX path (not required with --list-templates) |
| `--from` | `<from>` |  | Input markdown or JSON file (empty document when omitted) |
| `--math` | `latex` \| `hwp` |  | Enable math parsing in Markdown (`latex` or `hwp`); without this flag dollar-delimited text stays literal |
| `--template` | `<template>` |  | Use an embedded document template by English slug or Korean alias (see --list-templates). Brings its own profile and native 두문/결문 frames, whose values default to the template's own {{slots}}. Mutually exclusive with --from; --preset and the frame flags override one template default each |
| `--list-templates` |  |  | List all embedded document templates (slug and Korean alias) and exit; needs no -o |
| `--set-meta` | `<set-meta>` |  | Set metadata "key=value" (keys: title\|author\|subject\|keywords; repeatable) |
| `--preset` | `<preset>` |  | Official-document profile (markdown input only): official, report, plan, notice, minutes, or press. Legacy and Korean aliases normalize to one profile. official and report also select the official heading-numbering ladder (Ⅰ./1./가./1)); other profiles and no preset keep the section ladder (1./1-1./1-1-1.) |
| `--margin-top` | `<margin-top>` |  | Top page margin in millimetres (0..=200) |
| `--margin-bottom` | `<margin-bottom>` |  | Bottom page margin in millimetres (0..=200) |
| `--margin-left` | `<margin-left>` |  | Left page margin in millimetres (0..=200) |
| `--margin-right` | `<margin-right>` |  | Right page margin in millimetres (0..=200) |
| `--strict` |  |  | Fail (non-zero exit) when markdown import drops content, e.g. an HTML block that violates the import contract. Default: warn and continue (exit 0) |
| `--doc-head` | `<doc-head>` |  | Document header block (두문) "key=value" (keys: 기관명\|수신\|경유; repeatable) |
| `--doc-foot` | `<doc-foot>` |  | Set a document footer field Document footer block (결문) "key=value" (repeatable). Keys: 발신명의, 기안자, 검토자, 결재자, 협조자, 시행번호, 시행일자, 접수번호, 접수일자, 주소, 홈페이지, 전화, 팩스, 이메일, 공개구분, 수신자. 수신자 is the recipient list of a document whose 두문 reads "수신자 참조", and is the one 결문 row emitted only when supplied) |
| `--notice-head` | `<notice-head>` |  | Notice (공고문) header block "key=value" (keys: 기관명\|공고번호; repeatable) |
| `--notice-foot` | `<notice-foot>` |  | Notice (공고문) footer block "key=value" (keys: 공고일자\|발신명의; repeatable) |
| `--press-head` | `<press-head>` |  | Press release (보도자료) header block "key=value" (keys: 기관명\|보도시점\|배포일\| 담당부서\|담당자\|연락처; repeatable) |
| `--table-placement` | `inline` \| `floating` |  | Table placement: inline keeps "treat as character" (글자처럼 취급), floating anchors each table to its paragraph so a long table can split across pages. Applies to every table the input produces; pictures are unaffected. Omit to keep the historical default (no explicit placement) |
| `--section-strips` |  |  | Turn each numbered level-3 heading (`### N. Title`) into a 1x3 section strip: a shaded number cell, a spacer and a bottom-bordered title. Reads back as the same heading in `cat --format markdown`. Markdown input only; off by default |
| `--toc` |  |  | Insert a front table of contents listing the `##` and `###` headings (styles 개요 2 and 개요 3; the `#` title is not listed), with page numbers taken from a layout pass. Body pages restart at 1 after the TOC page. Pagination depends on fonts: pass --font-dir (or HWP_FONT_DIR) with the document's fonts. Markdown input only; off by default |
| `--font-dir` | `<font-dir>` |  | Font directory for --toc: the TOC layout pass and, for .hwp output, the line-cache synthesis and preview (repeatable; overrides HWP_FONT_DIR) |

**Examples**

```sh
ahwp new -o blank.hwpx
```

## `ahwp compose`

Compose a document from a specification

Compose a structured document deterministically from DocumentSpec v1/v2 (JSON/YAML)

**Usage:** `ahwp compose [OPTIONS] --output <output> <spec>`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `<spec>` |  |  | DocumentSpec v1/v2 input file (.json, .yaml, .yml) |
| `-o, --output` | `<output>` |  | Output HWP/HWPX |
| `--format` | `json` \| `yaml` |  | Input format (inferred from the spec extension when omitted) |
| `--dry-run` |  |  | Produce the validation and compilation report without writing the file |
| `--report` |  |  | Print the run report as JSON |
| `--allow-visual-fallback` |  |  | [deprecated] v1 compatibility only; v2 rejects this policy override |

**Examples**

```sh
ahwp compose report.json -o report.hwpx
```

## `ahwp template`

Generate a document from a template and data

Generate typed native HWP/HWPX from TemplateSpec/Data v1

**Usage:** `ahwp template [OPTIONS] --data <data> --output <output> <template>`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `<template>` |  |  | TemplateSpec v1 input file (.json, .yaml, .yml) |
| `--data` | `<data>` |  | TemplateData v1 input file (.json, .yaml, .yml) |
| `-o, --output` | `<output>` |  | Output HWP/HWPX |
| `--template-format` | `json` \| `yaml` |  | TemplateSpec input format (inferred from the extension when omitted) |
| `--data-format` | `json` \| `yaml` |  | TemplateData input format (inferred from the extension when omitted) |
| `--dry-run` |  |  | Run the real expansion, writer and validation paths without publishing the result |
| `--report` |  |  | Print the preservation and expansion report as JSON |

**Examples**

```sh
ahwp template journal.json --data article.json -o article.hwpx
```

## `ahwp diff`

Compare a render with a reference PNG

Compare a page against a Hancom reference PNG at the same DPI. Ink ratio measures the amount of rendered ink relative to the reference. Position offset shows the horizontal and vertical alignment error in pixels. Pixel difference counts pixels beyond tolerance. Mean absolute error is on a 255-point scale.

**Usage:** `ahwp diff [OPTIONS] --ref <ref> <input>`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `<input>` |  |  | Input HWP/HWPX file |
| `--ref` | `<ref>` |  | Reference PNG exported from Hancom for the same page at the same DPI |
| `--page` | `<page>` | `1` | Page to compare (1-based) |
| `--dpi` | `<dpi>` | `96` | Resolution in DPI (finite, 36..=600) |
| `-o, --out` | `<out>` |  | Difference image output path (defaults to <ref>.diff.png) |
| `--font-dir` | `<font-dir>` |  | Additional font directory (repeatable) |
| `--tolerance` | `<tolerance>` | `16` | Per-channel tolerance; differences at or below this count as equal |
| `--format` | `text` \| `json` | `text` | Report output format (json = machine-readable, for the parity batch runner) |
| `--json` |  |  | Print as JSON |
| `--ours-png` | `<ours-png>` |  | Compare this raster (e.g. pdftoppm of our PDF) against --ref instead of rendering the input document; the input path is only recorded in the report |

**Examples**

```sh
ahwp diff report.hwp --ref reference.png
```

## `ahwp compare`

Compare two documents

Report text and structural differences between two documents, leaving both untouched (not `diff`, which compares a render against a Hancom reference PNG). Exit codes follow diff(1): 0 identical, 1 differences found, 2 the run failed

**Usage:** `ahwp compare [OPTIONS] <a> <b>`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `<a>` |  |  | First HWP/HWPX file |
| `<b>` |  |  | Second HWP/HWPX file |
| `--format` | `text` \| `json` | `text` | Report output format |
| `--json` |  |  | Print as JSON |
| `--password` | `<password>` |  | Password supplied directly on the command line |
| `--password-stdin` |  |  | Read one UTF-8 password line from standard input |

**Examples**

```sh
ahwp compare before.hwp after.hwp
```

## `ahwp edit`

Edit a document

Edit an existing document (text replacement, table cells); images and formatting preserved

**Usage:** `ahwp edit [OPTIONS] --output <output> <input>`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `<input>` |  |  | Input HWP or HWPX file. JSON IR (.json) input supports only JSON and Markdown output. For HWP or HWPX output, create a document with `ahwp new --from` first, then edit it |
| `-o, --output` | `<output>` |  | Output file path |
| `--ops` | `<file>` |  | Apply typed edit operations from a JSON file holding an edit-ops-v1 array ("-" reads stdin). The file's string payloads are taken as data, so "=>", "=", ":" and "@" inside them are kept verbatim instead of being parsed as CLI separators. Mutually exclusive with the individual edit flags |
| `--replace` | `<replace>` |  | Replace text, "find=>replace" (repeatable; replaces every match) |
| `--set-cell` | `<set-cell>` |  | Set a table cell, "table:row:col=value" (repeatable; 0-based indices) |
| `--set-cell-by-label` | `<set-cell-by-label>` |  | Fill the value cell immediately right of a form label, "label=value" (repeatable) |
| `--label-table` | `<label-table>` |  | Restrict every --set-cell-by-label request to this zero-based recursive table index |
| `--set-field` | `<set-field>` |  | Fill a field, "name=value" (repeatable; list names with ahwp fields) |
| `--set-meta` | `<set-meta>` |  | Set metadata, "key=value" (keys: title\|author\|subject\|keywords; repeatable) |
| `--create-field` | `<create-field>` |  | Create a field, "anchor=>name" or "anchor=>name=value": insert a %clk field after the anchor text (repeatable) |
| `--create-bookmark` | `<create-bookmark>` |  | Create a bookmark, "anchor=>name": insert a bokm marker after the anchor text (repeatable) |
| `--create-hyperlink` | `<create-hyperlink>` |  | Create a hyperlink, "anchor=>URL" or "anchor=>text=>URL": insert %hlk after the anchor (repeatable) |
| `--insert-image` | `<insert-image>` |  | Insert an image, "anchor=>path" or "anchor=>path@WxH" (mm): insert a picture after the anchor (repeatable) |
| `--seal` | `<seal>` |  | Stamp a seal, "anchor=>path" or "anchor=>path@size" (mm): float the seal over the anchor text; use an image with a transparent background, since the seal floats in front of the text and an opaque background hides whatever is under it (repeatable) |
| `--set-format` | `<set-format>` |  | Character formatting, "find:property=value,..." (properties: bold\|italic\|underline\|strike\|size\|color\|font; for example "Title:bold=on,size=16,color=#FF0000,font=Noto Sans") (repeatable) |
| `--set-align` | `<set-align>` |  | Paragraph alignment, "find=alignment" (left/right/center/justify/distribute) (repeatable) |
| `--insert-para` | `<insert-para>` |  | Insert a paragraph after a text anchor Insert a paragraph, "anchor=>text": after the paragraph containing the anchor; the anchor is also searched inside table cells, nested tables and captions (repeatable) |
| `--insert-para-before` | `<insert-para-before>` |  | Insert a paragraph before a text anchor Insert a paragraph before, "anchor=>text": before the paragraph containing the anchor; the anchor is also searched inside table cells, nested tables and captions (repeatable) |
| `--delete-para` | `<delete-para>` |  | Delete a paragraph by its text Delete a paragraph, "text": delete the paragraph containing the text, inside table cells and captions as well; every list keeps at least one paragraph (repeatable) |
| `--add-row` | `<add-row>` |  | Add rows to a table Add table rows, "table[:at[:count[:template_row]]]": at omitted or "end" appends, a number inserts before that row; count defaults to 1; template_row donates row height and cell/paragraph/character styling, never text (repeatable, 0-based; merged tables supported) |
| `--add-col` | `<add-col>` |  | Add columns to a table Add table columns, "table[:at[:count]]": at omitted or "end" appends, a number inserts before that column; count defaults to 1; total width is preserved by shrinking existing columns evenly. Merged tables supported (repeatable, 0-based) |
| `--delete-row` | `<delete-row>` |  | Delete a table row, "table:row" (repeatable, 0-based; a merged row is refused) |
| `--delete-col` | `<delete-col>` |  | Delete a table column, "table:col": total width is preserved by redistributing to the remaining columns; merged cells shrink (repeatable, 0-based) |
| `--merge-cells` | `<merge-cells>` |  | Merge cells, "table:r1:c1:r2:c2": merge a rectangular area into its top-left anchor (repeatable, 0-based) |
| `--split-cell` | `<split-cell>` |  | Split a cell, "table:row:col": break a merged cell back into 1x1 cells (repeatable, 0-based) |
| `--add-table` | `<add-table>` |  | Insert a table, "anchor=>json": insert a uniform table after the anchor paragraph; json is an array of row arrays (repeatable) |
| `--clone-table` | `<clone-table>` |  | Clone a table after a text anchor Clone a table, "source_table=>anchor[=>blank\|keep]": deep-copy table source_table (0-based, recursive) after the anchor paragraph; blank (default) keeps structure/styles with empty cells, keep also clones supported content (nested tables, images) with remapped ids (repeatable) |
| `--set-para` | `<set-para>` |  | Set paragraph formatting Paragraph shape properties, "find=>key:value[,key:value]" (keys: line-spacing (% or Npt), indent, left, right, top, bottom (mm), align (left\|right\|center\|justify\|distribute); repeatable) |
| `--set-cell-para` | `<set-cell-para>` |  | Set formatting for every paragraph in a cell Paragraph shape for a whole cell, "table:row:col=>key:value[,key:value]": applies to every paragraph of the addressed cell with no text anchor; same keys as --set-para and it runs after --set-cell in one invocation (repeatable, 0-based) |
| `--set-page` | `<set-page>` |  | Set page dimensions, margins or orientation Page setup, "key:value" (keys: width, height, margin-left, margin-right, margin-top, margin-bottom (mm), orientation (portrait\|landscape); repeatable) |
| `--delete-image` | `<delete-image>` |  | Delete an image, "anchor": delete the picture in the anchor paragraph (repeatable) |
| `--delete-table` | `<delete-table>` |  | Delete a table, "n" (0-based index) or "anchor" (table in the anchor paragraph) (repeatable) |
| `--delete-field` | `<delete-field>` |  | Delete a field by name, "name" (repeatable; list names with ahwp fields) |
| `--delete-bookmark` | `<delete-bookmark>` |  | Delete a bookmark by name, "name" (repeatable; list names with ahwp bookmarks) |
| `--style-tables` | `<style-tables>` |  | Style every eligible table (header shade/bold/center, content-proportional widths) under an official-document preset: official, report, plan, notice, minutes, or press. Skips single-column tables (frame blocks); byte-stable when applied twice |
| `--table-placement` | `inline` \| `floating` |  | Set table placement: inline restores "treat as character" (글자처럼 취급), floating anchors the table to its paragraph so it can split across pages. Applies to every table, or to one table with --table. Byte-stable when applied twice |
| `--table` | `<table>` |  | Restrict --table-placement to this zero-based recursive table index (same addressing as --label-table) |
| `--verify` |  |  | Verify by re-reading after writing |
| `--allow-partial` |  |  | Publish the matched edits even if some requests found no target (default: fail if any is unapplied) |
| `--report` | `<file>` |  | Write an edit-report-v1 JSON file naming every op's status, how many pieces it touched, and the segment ids it changed as before/after pairs. Unlike "ahwp compose --report" (a bare flag printing to stdout), this one takes a file path, matching --loss-report's shape |
| `--dry-run` |  |  | Apply the whole batch in memory and run the real writer and verifier, but publish no output file; prints the edit-report-v1 report to stdout unless --report is also given |

**Examples**

```sh
ahwp edit report.hwp --ops edits.json -o revised.hwp
```

## `ahwp fields`

List document fields

List fields (name, kind, value)

**Usage:** `ahwp fields [OPTIONS] <file>`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `<file>` |  |  | Target HWP/HWPX file |
| `--json` |  |  | Print as JSON |

**Examples**

```sh
ahwp fields report.hwp
```

## `ahwp bookmarks`

List document bookmarks

List bookmarks (name)

**Usage:** `ahwp bookmarks [OPTIONS] <file>`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `<file>` |  |  | Target HWP/HWPX file |
| `--json` |  |  | Print as JSON |

**Examples**

```sh
ahwp bookmarks report.hwp
```

## `ahwp styles`

List document styles

List named styles (resolved attributes; `used_by` is the paragraph segment ids `cat --with-segments --segments v2` publishes)

**Usage:** `ahwp styles [OPTIONS] <file>`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `<file>` |  |  | Target HWP/HWPX file |
| `--format` | `text` \| `json` | `text` | Output format |
| `--json` |  |  | Print as JSON |

**Examples**

```sh
ahwp styles report.hwp
```

## `ahwp slots`

List template placeholders

List `{{name}}` text placeholders (template slots; a name is any text without braces or control characters, padding inside the braces trimmed)

**Usage:** `ahwp slots [OPTIONS] <file>`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `<file>` |  |  | Target HWP/HWPX file |
| `--json` |  |  | Print as JSON |
| `--forms` |  |  | Also list Korean form fields - label cells, inline "label: value" and the slots - with key, label, source, confidence, occurrences and required (JSON "fields"; kordoc rules) |
| `--occurrences` |  |  | Discover exact source-bound form occurrences, including unsupported targets (requires --forms --json) |

**Examples**

```sh
ahwp slots template.hwpx
```

## `ahwp fill`

Fill template placeholders

Fidelity-preserving template fill (replace `{{name}}`, padded `{{ name }}` too, in hwpx; package preserved; values are literal)

**Usage:** `ahwp fill [OPTIONS] --output <output> <input>`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `<input>` |  |  | Input HWPX template |
| `-o, --output` | `<output>` |  | Output file path |
| `--set` | `<set>` |  | Set a placeholder value or insert a document part Fill a placeholder, "name=value" (repeatable; replaces `{{name}}`, padded `{{ name }}` too). "name=@part.md" splices a part file (markdown + HTML table blocks, docs/design/18 contract) into the `{{name}}` anchor paragraph instead — part-based composition for large documents. "@@" escapes a literal '@'. The name ends at the first '=': a name holding '=' goes through --data |
| `--data` | `<data>` |  | JSON object file mapping slot name to value (bulk fill; names are trimmed like `{{ name }}`; "parts": {"name": "path"} splices part files, "tables": [...] fills table rows) |
| `--json` |  |  | Print the replacement summary as JSON ({output, replaced, counts}) |
| `--allow-partial` |  |  | Publish the matched values even if some requests found no placeholder (default: fail if any is unreplaced). If none matched, the input is published unchanged with every count 0 |
| `--forms` |  |  | Fill Korean form fields as well as placeholders Also fill Korean form fields from the same values (hwpx): the cell next to or below a label cell, inline "label: value", "label( )" blanks, "□option" checkboxes and "(label: )" blanks. A non-empty value cell, and the inline text after "label:", is overwritten (a warning names each overwrite); a cell holding a field, picture or table is never written, and values are inserted literally. Keys match with spaces, colons and parentheses ignored; the report adds "unmatched". Output must be .hwpx |

**Examples**

```sh
ahwp fill template.hwpx --set name=Kim -o filled.hwpx
```

## `ahwp validate`

Validate document structure

Structural validation (mimetype, required entries, XML parsing); exit code 0 when valid

**Usage:** `ahwp validate [OPTIONS] <file>`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `<file>` |  |  | Target HWP/HWPX file |
| `--json` |  |  | Print as JSON |

**Examples**

```sh
ahwp validate report.hwpx
```

## `ahwp redact`

Redact personal information

Mask personal information (resident registration, phone, email, card, account, passport and driver's license numbers) in place, keeping every character count and separator so layout does not move. The output keeps the input format; the report and stderr never contain a matched value. A run with nothing to mask publishes a verified copy. Every mode, including --dry-run, refuses a protected input with HWP_DOCUMENT_NOT_WRITABLE

**Usage:** `ahwp redact [OPTIONS] --output <output> <input>`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `<input>` |  |  | Input .hwp/.hwpx file |
| `-o, --output` | `<output>` |  | Output path, same format as the input |
| `--only` | `<only>` |  | Only these categories (comma-separated or repeated): rrn, phone, email, card, account, passport, driver (repeatable) |
| `--exclude` | `<exclude>` |  | Skip these categories (comma-separated or repeated) (repeatable) |
| `--mask-char` | `<mask-char>` | `*` | Mask character: one BMP character that is not a letter, digit, space or separator |
| `--strict-accounts` | `true` \| `false` | `true` | Account numbers need a bank or account label in the same paragraph, table row or column header; false masks every account-shaped number |
| `--report` | `<report>` |  | Write the content-free hwp-redact-report-v1 JSON, including the protection verdict |
| `--dry-run` |  |  | Detect, write and verify a staged output without publishing it; prints the report to stdout unless --report is given |
| `--verify` |  |  | Also re-read the output and compare it with the masked document |
| `--metadata` |  |  | Also clear the author and last saver, and mask the title, subject, keywords and description. Every other stored property stays, and so does a name in those text properties. Refuses a file with memos, change-tracking authors or document history, or with properties stored in a form this version doesn't recognize |
| `--metadata-only` |  |  | Like --metadata, but leave the content alone: personal information in the body and previews is neither scanned nor masked |

**Examples**

```sh
ahwp redact report.hwpx -o redacted.hwpx
```

## `ahwp lint`

Check document notation and structure

Lint official-document notation and structure rules; advisory by default (always exit 0) - --strict exits 1 only when an error-severity finding exists. This diverges from `compare`, which follows the diff(1) convention (1 means differences were found)

**Usage:** `ahwp lint [OPTIONS] <file>`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `<file>` |  |  | Target .md/.hwp/.hwpx file ("-" reads stdin as markdown) |
| `--profile` | `gongmun` \| `report` | `gongmun` | Lint profile: gongmun (default) or report; both run the same rule table in v1 |
| `--json` |  |  | Print the hwp-lint-report-v1 JSON report |
| `--strict` |  |  | Exit 1 when an error-severity finding exists (default: always exit 0) |
| `--venue` | `<profile.json>` |  | Venue rule profile (venue-profile-v1 JSON) |
| `--variant` | `review` \| `final` | `review` | Paper variant used by variant-specific rules (default: review) |
| `--map` | `<paper-map.json>` |  | Paper map (paper-map-v1) the document was built with; required with --venue on .hwp/.hwpx |
| `--captions` | `<file>` |  | Caption record from paper build for a same_line_brackets map (default: <document>.captions.json) |

**Examples**

```sh
ahwp lint paper.md --venue profile.json --strict
ahwp lint built.hwp --venue profile.json --map paper-map.json --strict
```

## `ahwp certify`

Certify a document against a policy

Certify package, semantics, native render and independent import under a versioned policy

**Usage:** `ahwp certify --policy <policy> --report <report> <input>`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `<input>` |  |  | HWP/HWPX input to certify |
| `--policy` | `<policy>` |  | hwp-certification-policy-v1 JSON/YAML |
| `--report` | `<report>` |  | Atomic artifact directory to create (an existing path is refused) |

**Examples**

```sh
ahwp certify report.hwp --policy policy.json --report evidence
```

## `ahwp corpus`

Verify the structured document corpus

Generate the frozen structured corpus twice, reopen it and certify natively

**Usage:** `ahwp corpus --manifest <manifest> --report <report>`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `--manifest` | `<manifest>` |  | hwp-structured-corpus-v1 manifest JSON |
| `--report` | `<report>` |  | Atomic run report directory to create (an existing path is refused) |

**Examples**

```sh
ahwp corpus --manifest cases.json --report evidence
```

## `ahwp mcp`

Start the MCP stdio server

MCP (Model Context Protocol) stdio server: a tool interface for AI agents

**Usage:** `ahwp mcp [OPTIONS]`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `--font-dir` | `<font-dir>` |  | Default font directory for the render and diff tools (repeatable) |
| `--root` | `<root>` |  | Restrict all file access to this directory (repeatable). Default: unrestricted |

**Examples**

```sh
ahwp mcp --root .
```

## `ahwp serve`

Start the MCP HTTP server

MCP HTTP server for container deployment: the same tools over POST /mcp

**Usage:** `ahwp serve [OPTIONS] --root <root>`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `--addr` | `<addr>` | `0.0.0.0:8080` | Listen address. Port 0 picks a free port and prints the bound address to stderr |
| `--root` | `<root>` |  | Workspace root: all file access is restricted to this directory |
| `--font-dir` | `<font-dir>` |  | Default font directory for the render and diff tools (repeatable) |
| `--files` |  |  | Enable POST and GET /files/{name} upload and download inside the root |

**Examples**

```sh
ahwp serve --root . --addr 127.0.0.1:8080
```

## `ahwp update`

Check or install an ahwp update

Self-update: fetch the latest `ahwp` from GitHub releases and replace the running binary

**Usage:** `ahwp update [OPTIONS]`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `--check` |  |  | Report the current and latest versions without replacing |
| `--tag` | `<tag>` |  | Pin a specific release (for example "v0.2.0", to roll back) |
| `--force` |  |  | Re-download and replace even at the same version (to repair a broken install) |
| `--json` |  |  | Print as JSON |

**Examples**

```sh
ahwp update --check
```

## `ahwp paper`

Inspect templates and build journal manuscripts

Inspect a journal template, build a manuscript, or check it for blind review

**Usage:** `ahwp paper <COMMAND>`

_No arguments or flags_

**Examples**

```sh
ahwp paper inspect journal.hwp
```

## `ahwp paper inspect`

Propose a paper role-to-style map

Propose a paper role-to-style map

**Usage:** `ahwp paper inspect [OPTIONS] <template>`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `<template>` |  |  | HWP/HWPX journal template |
| `-o, --output` | `<output>` |  | Write a paper-map-v1 JSON file |
| `--json` |  |  | Print the paper map as JSON on stdout |

**Examples**

```sh
ahwp paper inspect journal.hwp -o map.json
```

## `ahwp paper build`

Build a journal manuscript from Markdown

Replace the sample body and populate the mapped journal styles.

**Usage:** `ahwp paper build --template <t> --map <m> --from <md> -o <out> [options]`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `--template` | `<file>` |  | HWP or HWPX journal template |
| `--map` | `<map>` |  | Reviewed paper-map-v1 JSON |
| `--from` | `<md>` |  | Markdown manuscript with YAML front matter |
| `--math` | `latex` \| `hwp` |  | Math syntax in manuscript equations; without this flag dollar-delimited text stays literal |
| `--root` | `<dir>` |  | Restrict referenced images to this directory (repeatable; images outside all roots fail) |
| `-o, --output` | `<out>` |  | Publish the built manuscript: .hwp writes HWP 5.0, .hwpx writes HWPX; other extensions are refused |
| `--variant` | `review` \| `final` | `final` | Build a review or final copy |
| `--bib` | `<bib>` |  | BibTeX or CSL-JSON file used to resolve citations and write references |
| `--report` |  |  | Print the paper-build-report-v1 JSON on stdout |

**Examples**

```sh
ahwp paper build --template t.hwp --map m.json --from p.md -o f.hwp
ahwp paper build --template t.hwp --map m.json --from p.md -o f.hwpx
```

## `ahwp paper anonymize`

Find or scrub author identity for blind review

Report what identifies the authors (document summary, history, author/affiliation/acknowledgement/bio role paragraphs from a paper map, supplied names, emails and ORCIDs, captions it cannot edit, the preview and stored bytes, the file name). With -o, write a scrubbed copy, published only when its rescan is clean; the input is never changed. Exits 1 when findings remain

**Usage:** `ahwp paper anonymize [OPTIONS] <input>`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `<input>` |  |  | HWP/HWPX manuscript |
| `--map` | `<map>` |  | paper-map-v1 JSON naming the author, affiliation, acknowledgement and bio styles |
| `--names` | `<names>` |  | Names, emails or ORCIDs to find, comma-separated (repeatable) |
| `--from` | `<from>` |  | Markdown manuscript whose front matter lists the authors |
| `-o, --output` | `<output>` |  | Write a scrubbed copy (never the input) |
| `--json` |  |  | Print the anonymize-report-v1 JSON on stdout |

**Examples**

```sh
ahwp paper anonymize paper.hwp --names Hong,hong@example.com
ahwp paper anonymize paper.hwp --map map.json --from paper.md -o review.hwp
```

## `ahwp skill`

Manage the bundled agent skill

Manage the bundled agent skill (SKILL.md for AI coding assistants)

**Usage:** `ahwp skill <COMMAND>`

_No arguments or flags_

**Examples**

```sh
ahwp skill export -o ./hwp
```

## `ahwp skill export`

Export or install the bundled skill

Write the embedded skill tree (SKILL.md, SKILL.ko.md, the official-documents and academic-papers guides, references/ and templates/) into a directory (default ./hwp)

**Usage:** `ahwp skill export [OPTIONS]`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `-o, --output` | `<output>` |  | Output directory for the skill tree (mutually exclusive with --install) |
| `--install` | `claude-code` \| `codex` \| `amazon-quick` |  | Install into a known agent skills directory instead |
| `--quick-profile` | `<id-or-absolute-path>` |  | Amazon Quick profile ID or absolute profile directory (Amazon Quick installs only) |

**Examples**

```sh
ahwp skill export --install codex
```

## `ahwp dump`

Inspect record and package structure

[developer] Dump record and package structure

**Usage:** `ahwp dump [OPTIONS] <file>`

| Argument/flag | Value | Default | Description |
|---|---|---|---|
| `<file>` |  |  | Target HWP/HWPX file |
| `--stream` | `<stream>` |  | Target stream or entry (for example "DocInfo", "BodyText/Section0", "Contents/header.xml") |
| `--raw` |  |  | Print record payloads as hex |
| `--json` |  |  | Print as JSON |

**Examples**

```sh
ahwp dump report.hwp --stream DocInfo
```
