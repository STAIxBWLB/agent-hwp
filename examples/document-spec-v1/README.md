[한국어](README.ko.md) · [English](README.md)

# DocumentSpec v1 examples

`basic.json` and `comprehensive.yaml` are self-contained:

```bash
ahwp compose examples/document-spec-v1/basic.json -o /tmp/basic.hwpx
ahwp compose examples/document-spec-v1/comprehensive.yaml -o /tmp/comprehensive.hwpx
```

`image-block.yaml` demonstrates asset-relative image authoring. Put a valid PNG at
`examples/document-spec-v1/assets/logo.png`, or change `path` to an existing PNG/JPEG/GIF/BMP.
The generated document needs no manual editing; the asset file is embedded and an omitted
`height_mm` preserves its intrinsic aspect ratio.

`table-formatting.yaml` composes an unsigned approval grid, a metadata table and a purchase
table for HWP or HWPX. `table-blank.yaml` and `table-values.json` form a reusable HWPX
template and its fill data. See the [authoring manual](../../docs/manual/authoring.md#native-table-formatting)
for commands and formatting precedence.

`typography.json` sets character width, letter spacing, a hanging first-line indent and tab
stops with leaders, and writes the tab character inside its runs. See the
[authoring manual](../../docs/manual/authoring.md#typography-and-tab-stops).

`table-spans.json` combines a merged approval label, four metrics with separate unit runs,
a twelve-month strip and a two-row statistical header. The last table sets a 3 mm inset
and a thick green rule under the merged heading.
