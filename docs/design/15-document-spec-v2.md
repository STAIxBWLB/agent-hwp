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
The shared #954 calculation includes row growth, outer margins and a one-line caption
above or below. A saved anchor that predates the growth cannot shorten this extent.
Trailing spacing does not enter that measurement. Later pages start at the body top.
The Hangul 12.30 saves and PDF exports for #881 cover text and standalone inline tables,
explicit column breaks, overflow and a return to full width. The same rule applies with
complete body line records or with all body lines laid out from scratch. Partial caches
and other objects retain the existing measured layout rules and fallback. Neither the
application stamp nor the source format establishes layout geometry.
Retained native paragraphs replay their column definitions, breaks and saved line positions
before an edited suffix is measured. Hyperlinks and click-here fields flow with their display
text. Compose checks the controls again after inserting v2 visuals and section strips.
A standalone, sized inline picture or HWPX chart without a caption or outer margins
uses its own height for the line and 85 percent of that height for the baseline.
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
- inline chart visuals starting in 2.1.

Diagrams, arbitrary shapes, floating placement, SVG text, and any implicit visual fallback
are outside this version. They require a later schema version after a deterministic font/rendering
or native writer contract exists.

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

## Accessibility and placement

`alt` is mandatory. The embedded object description is derived as `title + "\n\n" + alt` when a
distinct non-empty title exists, otherwise as trimmed `alt`. The result must be XML-safe, contain no
carriage return, and fit 65,535 UTF-16 code units. Text-box content has the same character gate.

Version 2 supports `inline` placement only. Multiple objects at one paragraph location retain visual
array order through paragraph control order; inline z-order is canonically zero in both HWP and HWPX.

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
