[한국어](README.ko.md) · [English](README.md)

# DocumentSpec v2 example

The example uses the closed SVG subset and explicitly opts into deterministic PNG fallback for both
targets:

```bash
ahwp compose examples/document-spec-v2/basic.json -o /tmp/document-spec-v2.hwpx --report
ahwp compose examples/document-spec-v2/basic.json -o /tmp/document-spec-v2.hwp --report
ahwp compose examples/document-spec-v2/native-text-box.json -o /tmp/native-text-box.hwpx --report
```

`visual.svg` is validated, canonicalized, and rasterized. Only the generated PNG is embedded.

## Charts in 2.1

`chart-options.json` uses editable charts in HWPX and explicitly allows pictures in HWP.
The compiled section starts with an empty paragraph at index 0. The five visuals occupy
paragraphs 0, 2, 4, 6 and 8. Each caption follows its chart in a separate paragraph.

```bash
ahwp compose examples/document-spec-v2/chart-options.json --report -o charts.hwpx
ahwp compose examples/document-spec-v2/chart-options.json --report -o charts.hwp
```

## Shapes in 2.1

`shapes.json` places a labelled box, an ellipse, an arrow, a chevron and a group of three
overlapping circles. They are drawing objects in HWPX and pictures in HWP. Hangul 12.30 opens the
HWPX file and saves the shapes and their text as its own objects; editing them by hand there has
not been checked.

`shape-diagrams.json` builds five diagrams from groups with explicit boxes: a pyramid with dashed
leaders, a cycle with arrows, a two by two matrix, a hub with six nodes and an icon with a label.

```bash
ahwp compose examples/document-spec-v2/shapes.json --report -o shapes.hwpx
ahwp compose examples/document-spec-v2/shapes.json --report -o shapes.hwp
```

## Images in table cells in 2.1

`cell-images.json` places three described pictures above their captions in a photo row, and a fourth
in a merged cell. The pictures are embedded unchanged in both formats.

```bash
ahwp compose examples/document-spec-v2/cell-images.json --report -o cell-images.hwpx
ahwp compose examples/document-spec-v2/cell-images.json --report -o cell-images.hwp
```

## Cover with floating pictures in 2.1

`cover.json` puts a picture over the whole paper behind the title, and a blue tab on it at the right
edge. The tab is a shape stored as a picture, because floating shapes were not measured in Hangul.

```bash
ahwp compose examples/document-spec-v2/cover.json --report -o cover.hwpx
ahwp compose examples/document-spec-v2/cover.json --report -o cover.hwp
```

## Chapter tabs in the running header in 2.1

`chapter-tabs.json` has a cover and two chapters, each its own section. The background shows on the cover
only. Each chapter's header holds its running title and a colored tab at its own height, so the tab repeats
on every page of that chapter, however many there are. Page numbers start at 1 after the cover.

```bash
ahwp compose examples/document-spec-v2/chapter-tabs.json --report -o chapter-tabs.hwpx
ahwp compose examples/document-spec-v2/chapter-tabs.json --report -o chapter-tabs.hwp
```
