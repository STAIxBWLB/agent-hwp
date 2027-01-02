[한국어](07-hangul-compat-rules.ko.md) · [English](07-hangul-compat-rules.md)

## Overview: why this document is the project's most valuable asset

hwp-cli passes 100% of its own reader and renderer checks, and pyhwp's, on files that Hancom Office
nonetheless **rejects or misdisplays as corrupt, blank, or covered in black bars**. Each of the rules
below was caught one at a time by testing in Hancom Office and by comparing bytes against ground
truth (`.hwp`/`.hwpx` files the user created directly in Hancom). These rules are **implicit
invariants** absent or unstated in the public specification (HWP 5.0 §), so they were in principle
undiscoverable by static analysis, reading the specification, or validating with an external parser.
The thesis running through all of it:

> **"Our renderer and pyhwp are lenient; only Hancom is strict (that is, Hancom-specific)."**
> Hancom rejects files that lenient tools accept. "Re-reads without warnings and looks right when
> rendered" is therefore only a necessary condition; **the real answer key is what Hancom Office does**.

Each rule below is tabulated as `[symptom | cause | fix | ground truth and evidence | file:function
(commit)]`, with a lesson on **why it could only be caught by Hancom testing and ground truth rather
than static analysis**.

> **Index maintenance**: the rule IDs here (A1 … E6) are cited by the spec-supplement index
> [19-hwp5-spec-supplement](19-hwp5-spec-supplement.md). When adding or renumbering a rule, update
> the corresponding row there.

---

## Diagnostic methodology (the meta-asset learned before the rules)

| Technique | What it is | Why it was necessary |
|---|---|---|
| **Genuine byte comparison** | Diff our synthesized bytes record by record against ground truth saved by the user in Hancom (가나다, 다문단, 첫째문단, 테스트, 테스트2, 도형정답지2 .hwp/.hwpx) | Hancom's accept/reject decision is a black box, so "what bytes differ from a known-good sample" is the only observable signal |
| **Four-axis parallel multi-agent diagnosis** | spec / web / sample comparison / corruption tracing, plus adversarial verification (28 agents) | Five causes of corruption were entangled at once (75fb581, 1f0139b), so no single hypothesis could isolate it |
| **Bisection** | Only tables with empty cells corrupted, isolating empty cell = empty paragraph (4b57b8a) | Narrows the corrupting element to an atomic unit inside a composite document |
| **Injection diagnosis** | Inject only our element into a ground-truth document to separate "element vs context" (b472070) | Confirmed our ellipse element renders fine, decisively isolating the problem as z-order context rather than the element |
| **Placement diagnosis** | Vary shape count and position, observing the render/no-render boundary (1438a1e) | Found the non-specified limit of roughly 21 shapes per run by twenty questions |
| **Adversarial hypothesis rejection** | Reject plausible hypotheses such as "PARA_SHAPE must be 58B" with counter-samples | work_report passes at 46B too, establishing that **version consistency**, not length, is the point |

---

## Typed preservation gate

Native writers expose `hwp-preservation-report-v1`, a content-free ledger whose event code, resource
class and disposition are closed enums. Counts are aggregate only. Document text, package names,
container paths, payload fragments and hashes are never part of the public report.

- Writer omissions and unrepresentable payloads are typed loss events. The old `Vec<String>` APIs
  remain compatibility wrappers, but publication policy never parses a `DROP:` prefix.
- Source-free HWP/HWPX authoring rejects every typed loss event before atomic publication.
- Same-format conversion and editing additionally inventory HWP streams/storages or HWPX entries.
  Any unexpected removal or change to an opaque non-target item blocks publication even without
  `--strict`.
- Cross-format `--strict` rejects semantic asset, control, relationship or metadata loss, and
  package/container-level assets the IR cannot carry (HWPX extra entries → HWP; HWP
  XMLTemplate/DocHistory slots → HWPX). `--loss-report <PATH>` writes the ledger as JSON even on
  success. Non-strict conversion may publish only while returning the explicit typed ledger.

This gate prevents known silent loss; it does not certify Hancom compatibility. The current full HWP
rewriter still requires the source-preserving repair and independent Hancom-open checks tracked by
issue #90. Package-surgical HWPX editing remains a later #90 step.

---

## A. The file "corrupt/tampered" gate (rules that block opening at all)

The most fatal layer. When Hancom shows `"파일이 손상되었습니다"` (the file is corrupt) or
`"문서가 변조되었을 가능성 — 보안 수준을 낮춤"` (the document may have been tampered with), nothing is
displayed at all. Hancom checks the consistency between the declared 5.1.x version and the record layout.

| # | Symptom | Cause | Fix | Ground truth | File:function (commit) |
|---|---|---|---|---|---|
| A1 | Immediate "corrupt file" rejection | The cfb crate defaults to CFB **V4** (4096B sectors); Hancom accepts only **V3** (512B). Even byte-identical records are rejected on container version | Force `create_with_version(Version::V3)` and include sample-isomorphic auxiliary streams (DocOptions, _LinkDoc, Scripts, HwpSummaryInformation) | pyhwp passed because olefile reads V4 too: a **blind spot** | `hwp5/src/write.rs:167` (1dcf49d) |
| A2 | "Security warning (possible tampering)" | FileHeader **EncryptVersion=0**. All six genuine samples are unencrypted yet carry `encver=4` (the Hancom 7.0+ save marker); 0 is rejected | `encrypt_version: 4` | All samples measure 4 | `hwp5/src/write.rs:144` (75fb581) |
| A3 | Only 5.1.x synthesis is "tampered" (original round-trips are fine) | The document **declares 5.1.0.1** while records use the old layout: `PARA_SHAPE 54→58B`, `PARA_HEADER 22→24B` (the 5.0.3.2+ merged change-tracking UINT16). Version/layout mismatch reads as tampering | Version gate: synthesis (5.1.x) uses 58/24B, older round-trips (5.0.2.x) stay at 22B | Compared against the good sample hello_world (5.1.0.1) | `hwp5/src/write.rs:emit_paragraph` (1f0139b) |
| A4 | 5.1.x synthesis "corrupt" even at lowered security | **Missing COMPATIBLE_DOCUMENT subtree**, which 5.1.x requires in DocInfo. The first workflow looked only at the older work_report (5.0.2.4, exempt) and wrongly concluded it was optional | When the source is not hwp5, add `COMPATIBLE_DOCUMENT(0x1E,4B=0) > LAYOUT_COMPATIBILITY(0x1F,20B=0) + TRACKCHANGE(0x20,1032B)` right after ID_MAPPINGS | Genuine 가나다 (5.1.1.0) and hello_world both have it; bytes replicated from measurement | `hwp5/src/write.rs:1260-1272` (5844ec8) |
| A5 | Only tables with empty cells are "corrupt with empty body" | An empty paragraph becomes `chars=[0x0d]` and is emitted as `PARA_TEXT=[0x0d]`. Hancom treats **a PARA_TEXT whose only content is the paragraph terminator** as corruption | Emit PARA_TEXT only when `char_count>1`. Empty paragraphs keep `nchars=1` but **omit** PARA_TEXT (implicit terminator) | Bisection isolated empty cell = corruption. Every empty paragraph in genuine work_report and the university document: nchars=1 with no PARA_TEXT | `hwp5/src/write.rs:1605-1618` (4b57b8a) |
| A6 | Markdown conversions with empty GFM table cells are "corrupt" | An empty GFM `\| \|` cell got no PARA_HEADER, giving `LIST_HEADER nparas=0`, which Hancom treats as corruption | On cell close, `flush_paragraph_inner(force=true)` guarantees one paragraph even in empty cells, and short rows are padded | Every genuine file: even empty cells hold one paragraph | `hwp-convert/from_markdown.rs:265` (f64165f) |
| A7 | Corruption plus a pyhwp crash | Empty paragraphs had **zero PARA_CHAR_SHAPE runs**, violating Hancom's invariant `count(PARA_HEADER) == count(PARA_CHAR_SHAPE)` | Pad empty paragraphs with one `(0, current shape)` run | The invariant holds across all genuine files | `hwp-convert/from_markdown.rs:515` (f64165f) |
| A8 | Synthesis judged abnormal | DOCUMENT_PROPERTIES **start numbers (page, footnote, endnote, picture, table, equation) = 0** and PARA_HEADER **instance_id=0** | Apply `max(1)`, and assign unique ids from `0x10000001` on the synthesis path (source ≠ hwp5). Original hwp5 round-trips preserve the original values, including 0 | Compared our byte-identical round-trip against the failing sample_m6. All sample start numbers are 1 and all instance_ids are unique and non-zero | `hwp5/src/write.rs:emit_doc_info` (9efd9ce) |
| A9 | Round-tripped hwp "corrupt" for documents with shapes | Nested gso `SHAPE_COMPONENT` lost its LIST_HEADER/paragraphs and was hoisted to a sibling, destroying the record tree | Preserve and re-emit the original child subtree losslessly through `GenericControl.raw_children` (later replaced by safe degradation, see E6) | The dominant cause of round-trip corruption | `hwp-model/src/control.rs`, `hwp5/src/write.rs` (75fb581) |
| A10 | Residual corruption triggers | PARA_HEADER `ctrl_mask` included CharCtrl (character-like controls such as the paragraph terminator), setting bit13 wrongly; ID_MAPPINGS always padded to 18 (older versions use 16); secd missing FOOTNOTE_SHAPE×2 and PAGE_BORDER_FILL×3; dangling TAB_DEF/NUMBERING references | Exclude CharCtrl from ctrl_mask, use per-version ID_MAPPINGS (5.0.2.x=16, 5.0.3.2+=18), synthesize the required secd children, and synthesize three TAB defaults plus one NUMBERING | Measured bytes of genuine hello_world | `hwp5/src/write.rs` (75fb581, 1f0139b) |
| A11 | Opening an **hwpx** hangs Hancom completely (infinite rows), without even a dialog | **Cause confirmed 2026-07-18 (Phase 2 audit C15)**: a body tab modeled in the IR as `Text('\t')` was emitted as a **raw 0x09 byte** inside `<hp:t>`; a raw control character inside hp:t hangs Hancom. Tab definitions (tabPr) are entirely innocent (E/F/G bisection: base F1 without any tab surgery also hangs, while real-document round-trip E1 is fine, and only the base contains a tab character). The first hypothesis (naked tabItem) was disproved, but the `hp:switch>case(HWPUNIT, pos=X)/default(pos=2X)` structure established then remains a measured fact | Invariant that a tab is always `InlineCtrl(9)` → `<hp:tab/>`: block it at the from_markdown entry, defend on write (sanitize control characters), and normalize on read (backward compatibility for polluted files) | Three rounds of Hancom bisection (D3→E→F/G), a full-part diff of F1 against C1, and triangulation against genuine files | `hwp-convert/from_markdown.rs`, `hwpx/write/section.rs`, `templates.rs` (esc), `read/section.rs` |
| A12 | An **hwpx** body tab is **ignored with zero width** (text runs together; the file opens fine) | `<hp:tab/>` was emitted as a sibling **outside** `<hp:t>`, with no attributes. Hancom recognizes only tabs as **mixed content inside `<hp:t>`**: `<hp:t>개요<hp:tab width=".." leader=".." type=".."/>1</hp:t>` | Nest the tab in `hp:t`. Set `type` to kind + 1 and `leader` to the fill byte (#896). A `width` of 4000 works in HWPX without a line cache (#902). | Hancom testing (D3 zero-width run-together) then reverse-engineering all 91 inline tabs in a genuine `.hwpx` (51 with type2/leader3 = RIGHT/DASH, 40 with type1/leader0 = default) | `hwpx/src/write/section.rs` (tab_xml), `read/section.rs` (in-t tab arm) |
| A13 | `hwp merge` to **hwp** is "corrupt" when an **hwpx** input follows an **hwp** first input (HWPX-only and HWP5-only merges open) | The merged document keeps the first input's source format, so it took the source-preserving write, which skips the synthesis path's paragraph materialization. The hwpx input's paragraphs were written raw: no `0x0d` terminator, no bit31 on the last paragraph (B4), break_type 0 on the section's first paragraph, instance_id 0 (A8) | Write through the structural path (`write_hwp_merged` with structural materialization) whenever any merge input is not HWP5; an HWP5-only merge keeps non-synthesis materialization, with the merge-only ID normalization below | The refused `merge a.hwp h.hwpx` and the accepted `merge a.hwp h.hwp` differ only in BodyText/Section1; patching those four fields made it byte-identical. Hancom testing (Mac, 2026-09-27): v1.2.0 outputs refused, the fix's four combinations open | `hwp-cli/commands/merge.rs` (#381) |
| A14 | A synthesized **hwp** with a **captioned** picture or table is "corrupt"; the same document without the caption opens | Two values were missing, and Hancom needs both: bit 29 (`0x2000_0000`) of the object common attribute, and nchars bit31 (B4) on the caption's last paragraph. One without the other is still refused | Set bit 29 on every synthesized object common attribute when the object has a caption, and let `set_last_para_flag` visit caption paragraphs. `ahwp validate` reports a captioned object that lacks either value | Hancom testing (Mac): patching bit 29 only or the last-paragraph flag only into a refused file leaves it refused (picture caption, `paper build` output); patching both opens it (also a table caption). Genuine files: both values on all 2,885 captioned objects in 385 files; bit 29 clear on 97,324 uncaptioned objects and set on 24 other uncaptioned objects, all tables. Refused equations and shapes were not tried; the rule covers them from the genuine drawing objects | `hwp5/src/write.rs:set_last_para_flag`, synthesized object common attributes; `hwp5/src/structure_check.rs:caption_flag_errors` (#830) |
| A15 | A paragraph that references tab definition 1 or 2 in an **hwpx** without a tab table got **automatic tabs** in **hwp** output (#906) | With no tab table the writer adds the three defaults of A10 (attr 0, 1, 2), so an undefined reference to id 1 or 2 landed on a default with an automatic tab. Hangul reads a reference to an undefined id as an empty definition | Keep the three defaults and write an undefined reference to id 1 or 2 as id 0, which is empty (`tab_def_id_for_write`). Any other undefined id gets an empty definition of its own. HWPX output and `merge` already gave an empty definition. A10 is unchanged for documents that reference only defined ids or only id 0 | Hangul on real hardware (macOS 12.30.0 build 6589, 2026-12-19): the probes for id 1 and id 2 open without an alert, and Save As `.hwpx` writes one `tabPr` without automatic tabs, referenced as id 0. Save As `.hwp` is not measured | `hwp5/src/write.rs` |

**Merge implementation follow-ups (#390/#393):** Conversion paragraph-shape defaults now run
on each non-HWP5 input before grafting, so genuine HWP5 zero border references and old line
spacing survive in either input order, and converted border references receive their own offset.
Converted palettes with fewer than two border fills receive the missing canonical no-border
entries before normalization, so default fill 2 cannot bind to another input or dangle.
For `.hwp` merge output, a separate record-tree pass preserves the first nonzero paragraph ID
and replaces later duplicates and zeros across all sections, including raw-backed control trees.
Both behaviors are explicit merge options; ordinary HWP5 round trips preserve source values.
Automated coverage checks both input orders, nested records and unchanged non-ID bytes. This
extends the implementation contract, not the historical Hancom acceptance evidence in A8/A13.

### Tab positions and leaders (#896)

On 2026-12-18, Hancom Office HWP for macOS 12.30.0 (build 6589) on macOS 27.2.1 opened
`gt882-tab-kinds-probe.hwpx` and `gt882-tab-leaders-probe.hwpx`. Each was saved as both
HWP and HWPX. Issue #896 lists SHA-256 hashes for all six local files.

The single stop in each paragraph appeared about 106 mm from the left margin.
The model's `TabItem.pos` and HWPX `hp:case` use 30000 HWPUNIT. Both `hp:default`
and HWP5 `TAB_DEF` (§4.2.7) store 60000. Read only the case in a switch.
Divide the binary position by two toward zero on read and double it on new records.

| `hh:tabItem` | HWP5 byte | Inline `hp:tab` | Hangul display |
|---|---|---|---|
| `type="LEFT"` | kind 0 | `type="1"` | Start at the stop |
| `type="RIGHT"` | kind 1 | `type="2"` | End at the stop |
| `type="CENTER"` | kind 2 | `type="3"` | Center on the stop |
| `type="DECIMAL"` | kind 3 | `type="4"` | Align the decimal point |
| `leader="NONE"` | fill 0 | `leader="0"` | No line |
| `leader="SOLID"` | fill 1 | `leader="1"` | Solid |
| `leader="DOT"` | fill 2 | `leader="2"` | Dashes |
| `leader="DASH"` | fill 3 | `leader="3"` | Dots |
| `leader="DASH_DOT"` | fill 4 | `leader="4"` | Dash-dot |
| `leader="DASH_DOT_DOT"` | fill 5 | `leader="5"` | Dash-dot-dot |
| `leader="LONG_DASH"` | fill 6 | `leader="6"` | Long dashes |
| `leader="CIRCLE"` | fill 7 | `leader="7"` | Round dots |
| `leader="DOUBLE_SLIM"` | fill 8 | `leader="8"` | Double line |
| `leader="SLIM_THICK"` | fill 9 | `leader="9"` | Thin over thick |
| `leader="THICK_SLIM"` | fill 10 | `leader="10"` | Thick over thin |
| `leader="SLIM_THICK_SLIM"` | fill 11 | `leader="11"` | Triple line |

On saving, Hangul changed inline widths from 4000 to values between 11708 and 21988.
The probes did not measure older versions, nonzero attributes, multiple stops per definition
or stops in cells.

For HWP5 output, a native record takes precedence at its own id even if the modeled stop
changes. This preserves odd positions, reserved bytes, children and even zero-length
payloads. To change such a stop, reference a new id or replace the raw record. Merge marks
ids that lack a native record so the writer encodes only those slots from the model.
When HWPX omits the tab table, HWP5 verification accounts for the three defaults in A10 and
the rewritten reference in A15.
HWPX retains the previous `DASH` fallback outside the measured fill range.

### HWP5 inline tabs on first open (#902)

Measured on 2026-12-19 with Hancom Office HWP for macOS 12.30.0 (build 6589)
on macOS 27.2.1. Issue #902 lists the hashes of the local kinds probe and its
Hangul saves. In all ten paragraphs the HWP5 tab and the saved HWPX
`hp:tab` agreed on width, leader and type. For example, the first left tab
spanned 21948 HWPUNIT to reach a stop at 30000.

With a `PARA_LINE_SEG` cache, Hangul draws the tab from `PARA_TEXT` on first
open. Only `BodyText/Section0` changed in the five variants of the saved HWP.
All opened without an alert.

| Variant | Change | First display |
|---|---|---|
| A | Zero all twelve payload bytes | No gap or leader |
| B | Zero the width only | No gap or leader |
| C | Zero the leader and kind only | Original gap without a leader |
| D | Set the width to 4000 | Gap of 4000 HWPUNIT with the original leader |
| E | Apply A and remove every line cache | Original gap and leader |

Keep existing HWP5 controls when retaining a paragraph's layout. On reflow,
store the measured advance in HWPUNIT, the selected stop's fill byte and
its kind plus one, then three space words. A default interval uses leader 0
and kind 1. Read all three attributes from HWPX so the saved values survive
when the cache is kept. Continue to write caches under B2. Variant E tested
removing all caches together.

The HWPX probes with width 4000 and no `linesegarray` displayed correctly.
Cached HWPX with a placeholder, Windows, nested paragraphs, default intervals,
multiple tabs and wrapped lines were outside that first probe. The same
layout pass supplies advances for body, cell, caption and text-box caches.
Widths can differ from Hangul's with different fonts.

#### Aligned tabs before a page number (#902)

In the body, header and footer, count each plain DIGIT page-number control
(`atno`) after an aligned tab as one em of its own character shape. Include
text and leading spaces in the segment width and omit trailing ordinary
spaces. Subtract that width from the right or decimal stop, or half of it
from a center stop. The cached gap runs from the pen to that position.

Three HCR Batang probes saved by the same Hangul build establish this rule
([measurements and SHA-256 hashes](https://github.com/STAIxBWLB/agent-hwp/pull/907#issuecomment-7857829887)).
At 10 pt with a stop at 30000 HWPUNIT and a label taking 1408, the saved
right-tab gap was 27592 on both page 1 and page 100. Two page-number
controls took 2000 HWPUNIT. At 18 pt the label took 2536 and one control
took 1800, leaving a gap of 25664. A literal digit uses its glyph advance.

The preview measures the displayed digits, so its alignment can differ.
The one-em rule has no measurement for decorated or non-DIGIT numbers,
non-default width or spacing, cells or Windows.

The same build saved a [two-tab body probe](https://github.com/STAIxBWLB/agent-hwp/pull/907#issuecomment-7860394013)
on page 100 in HCR Batang 10 pt. Each line had `QQ`, a left or center tab
at 12000, the field, `QQ`, a right tab at 30000 and `QQ`. The second tab
retains the one-em reservation for a plain page number. Its saved gap in
HWPUNIT depends on the first stop and the field.

| First stop | No field | Automatic page 100 | Literal `100` |
|---|---:|---:|---:|
| Left | 15184 | 14184 | 13528 |
| Center | 15888 | 15388 | 15060 |

The automatic number reduces the second gap by 1000 after a left tab
and 500 after a center tab. The literal digits reduce it by 1656 and 828.

#### Inline tables and equations after an aligned tab (#902)

The same build saved a [fourth probe](https://github.com/STAIxBWLB/agent-hwp/pull/907#issuecomment-7857981194)
with inline objects in body paragraphs. For a table, add both horizontal
outer margins to its object width, even when it ends the paragraph. At
a stop of 30000 HWPUNIT after a label of 1408, a 4252-wide table left a
gap of 24340 for right and decimal tabs and 26466 for center. Margins of
283 on each side reduced the right-tab gap to 23774. Following text adds
its own advance. A decimal tab without a separator acts like a right tab.

Hangul sizes an equation again on load and counts the resulting width
plus the outer margins. It changed `a over b` from 3402 x 2268 to
1025 x 2250 and `x^2` from 0 x 0 to 975 x 1163. The renderer uses its
own equation metrics, so the cached gap can differ from Hangul's.
When an unsized equation overflows its line, the renderer wraps the
whole body paragraph again. It records each affected gap in source tab
order, even when the new lines start at different text positions.
Note markers and objects in headers, footers, cells, captions and text
boxes follow renderer rules. The probe did not cover those cases,
oversized tables, other equation fonts or base sizes, or Windows.

For mixed or wrapped segments, the cache follows the renderer. If an
equation or another unmeasured control shares a segment with a measured
field, use the gap drawn for that segment. An unmeasured object can
advance past a stop, changing the stops reached by all later tabs.
Until a hard line break, take each subsequent tab's starting position
and stop from the drawing pass. A separate plain page number still
takes one em.
When text after an aligned tab wraps, use only the portion drawn on
the tab's line. A decimal point in the leading text run remains the
alignment point even if a field follows. These cases have synthetic
tests and no Hangul measurement.

### Tab stops measured from the column edge (#898)

Measured on 2026-12-19 with Hancom Office HWP for macOS 12.30.0 (build 6589) on macOS 27.2.1.
Hangul opened `gt882-tab-layout-probe.hwpx` and saved it as HWP and HWPX. Six body paragraphs and
four cell paragraphs vary the left margin and the first-line or hanging indent against one or two
stops. Issue #898 lists the local files and the acceptance.

The measured scope is one line and one stop kind: the first line of a justified or left-aligned
paragraph with no right margin and no list marker, and a LEFT stop. There a tab stop is measured
from the column's left edge, and in a cell from the cell content's left edge; the paragraph's left
margin and its indent do not move the stop. A line starts `col_start` (that left margin) plus its
own indent past the edge, so a stop at `pos` lands the pen at `pos` on the column whatever that
inset is.
Comparing a pen read from the edge with a stop measured from the edge made a stop inside the inset
look passed, so the default interval won.

Everything the probe does not measure keeps the line-start origin:
a tab on the second and later lines of a wrapped paragraph (a wrapped line's rest indent is not a
column edge), a centred or right-aligned paragraph, a stop in a paragraph with a right margin, a
stop in a paragraph that carries a list marker (outline, number or bullet), a right, centre or
decimal stop, and the default interval. A marker paragraph is left out whole: the renderer paints
the marker left of the first line and shifts that line by its advance, so the advance would land
inside the measured inset while the synthesized advance is stored from the line start, and
Hangul's tab position beside a marker is unmeasured. The renderer frames every line at its own
start, measured or not, so a first-line indent or a marker's advance does not move a stop relative
to the line it sits on: a right, centre or decimal stop and the default interval read that start on
a measured first line too, where the cached renderer and the synthesized cache already read them,
and only a left stop keeps the column edge's position.
Box content the probe never opened - a caption, a text box, a header, a footer and a note - keeps
it too: the probe measured the body and
a table cell, and every other container shares the cell's layout path without being one, so it
stays outside the scope. `autoTabRight` is not synthesized at all,
so a tab under it already lands on the default interval. `tab_origin: Option<f32>` carries the
edge and `None` is that base behaviour; `crates/hwp-render/src/tab.rs:column_edge_paragraph` holds
the paragraph's three terms, the callers hold "the first line of a body or table-cell paragraph", and
`next_tab_at_inset` measures each stop from its own origin before taking the nearest one past the
pen, so a non-left stop needs no re-selection. The synthesized cache asks the same question of the
list it is filling rather than of the paragraph: `lineseg::CacheArea::measures_tab_origin` is true
for the body and for a table cell's `Cell` list and false for `Nested` and `HeaderFooter` - a
caption, a text box, another generic list or a note, and a header or a footer - because a cell
shares `Nested`'s bookkeeping path with the captions and text boxes and only the list itself tells
them apart, so a conversion stores the advance the renderer draws.

In the measured scope a definition whose `attr` bit0 (§4.2.7 table 37, `autoTabLeft`) is set also
stops where a hanging indent's body starts, `margin_left - indent` from the edge, as a LEFT stop
with leader 0. That automatic stop comes after the declared ones, so a declared stop at the same
position wins and the stable sort keeps it first. P03 declares no stop and its tab lands on the
automatic 160 pt. The stop is not declared, so it carries `auto` and `next_tab_at_inset` skips it
on an unmeasured line: a second line, a centred or right-aligned paragraph, a paragraph with a
right margin and a paragraph that carries a list marker never reach it and keep the default
interval they had before the stop existed. Being
measured is a flag, not a distance - `Option<f32>` where `None` is the line's own start and
`Some(distance)` the measured line's inset - because a measured first line can start exactly on the
edge (a hanging indent with no left margin) and keeps the automatic stop there.

What moves is where a measured stop lands and the advance it synthesizes; the preview image the
writer regenerates follows the corrected layout. A paragraph the scope excludes keeps the
line-start origin in the renderer too, so its stop never follows the edge: it sits the stop's own
distance past the line's start, which a first-line indent or a marker's advance has already moved,
the frame the cached renderer and the synthesized cache use. A same-format conversion stays
byte-identical for every fixture, so a file's own HWP5 line cache and inline tab control survive a
round trip, and every conversion to HWPX is unchanged whatever its input format; the renderer
writes the corrected advance into the #902 payload only for a paragraph it lays out again, and a
cached line reads its inset from the stored `col_start` plus the line's indent, so Hangul's own
cache (with `col_start` at the left margin) needs no conversion. The one path that lays cached cell
lines out again, `reflow_equation_cell_lines` for a cell paragraph whose stored line overflows and
carries an inline equation, hands that same edge to its wrap as the tab frame's origin when the
paragraph is measured, through the one `column_edge_paragraph` decision the cached draw and the
overflow measurement read, so the break it picks is the break the draw of those lines takes. It
read the line start before, so a 200 pt LEFT stop under a 40 pt margin sat 240 pt from the line
start instead of 160 pt and the line broke early.
A forced break inside a stored line starts its next line on that line's own origin, so the width
estimate the overflow decision reads (`items_width`) clears the inset at that break too: a tab
after it is measured from the same start the draw uses.
A base-versus-head sweep over
`fixtures/{hwp5,hwpx,samples}`, same-format and cross-format, differs in two `hwpx` to `hwp5`
conversions only: this probe's, where Section0 changes in five `PARA_TEXT` payloads - each tab
control's advance, the four explicit stops smaller by that paragraph's own first-line inset and
the automatic one larger (below) - and the preview image is redrawn as well (6510 to 6562 bytes)
while DocInfo, PrvText and the script streams do not, and the save-as of the same probe, where
only PrvImage changes (6497 to 6566 bytes). The preview image is the one stream redrawn in both
files, beside Section0 in the raw probe and alone in the save-as.

| Case | Paragraph | Before | After | Hangul |
|---|---|---:|---:|---:|
| P00 | left 0, indent 0, stop 200 | 161.32 | 161.32 | 164.80 |
| P01 | left 40, indent 0, stop 200 | 161.32 | 121.32 | 124.80 |
| P02 | left 80, indent -80, stop 200 | 161.32 | 81.32 | 84.80 |
| P03 | left 80, indent -80, `autoTabLeft`, no stop | 1.32 | 41.32 | 44.80 |
| P05 | left 0, indent 40, stop 200 | 161.32 | 121.32 | 124.80 |
| C10 | cell, left 20, stop 120 | 81.28 | 61.28 | 64.00 |

Each advance is in points, from the pen to the stop. Four of the changes are the paragraph's own
first-line inset taken out of the advance, because the stop is measured from the edge and the old
pen from the line start, so the advance was that far too large: P01 and P05 lose 40 pt, P02 80 pt
and the cell C10 20 pt (the body stops sit at 200 pt, C10's at 120 pt). P03 moves the other
way, 1.32 to 41.32 pt, and it is the one case where the change is not the inset: its first line
starts 80 pt in from the edge and its body at 160 pt, which is where `autoTabLeft` puts the
automatic stop, while the old pen fell just short of the first 40 pt default grid stop (120 pt),
so reaching 160 pt lengthens the advance by 40 pt against an inset of 80. Every paragraph whose
first line starts on the edge keeps its bytes (P00, P04, C00, C01, C11).
The head is 3.48 pt short of Hangul on every left body tab, including the untouched P00, and
2.72 pt short on every left cell tab, including the untouched C00 and C01, so what remains is the
shaped label's width. The two right tabs (P04's second, C11) have inset 0, did not move and differ
by 0.13 pt and 2.39 pt. Before the change the same five differed from Hangul by +36.52, +76.52,
-43.48, +36.52 and +17.28 pt: the four explicit stops overshot by their own inset less the shaped
label's 3.48 pt in the body and 2.72 pt in a cell, and P03 alone fell short, by 43.48 pt - the
40 pt from its grid stop up to the automatic one (160 - 120) plus the same 3.48 pt the pen ends
short by.

Measured for LEFT stops only, on the first line of a justified or left-aligned paragraph with no
right margin and no list marker: an explicit left stop in the body and in a cell, and the
automatic left stop. The classes listed above are unmeasured and keep the line-start origin, and
`crates/hwp-render/tests/tab_origin.rs` pins each of them at that position, with and without a
synthesized line cache. Other fonts and base sizes, captions and text boxes, and Windows are
unmeasured. The inset is carried by `hwp-render/tab.rs:next_tab_at_inset`,
`layout.rs:cached_tab_advance` and `items_width`; the first-line gate by `layout.rs:place_wrapped`,
`measure_cached_equation_lines` and the cached body and cell paths; and the cache gate by
`lineseg.rs:compute_linesegs_from_items`.

**Lesson for layer A: why testing beat static analysis**

- pyhwp and olefile are **lenient parsers**: they accept V4 containers, nparas=0, PARA_TEXT=[0x0d]
  and start number 0. A1 (CFB V3) taught painfully that passing external validation does not imply
  passing Hancom.
- Corruption had **five simultaneous causes** (75fb581), so fixing one hypothesis left the dialog
  unchanged. Isolation was impossible without parallel multi-agent work plus bisection.
- The decisive insight was **"version consistency, not length"** (A3): the plausible hypothesis that
  "58B is the universal layout" was rejected by the counter-example of work_report passing at 46B.
  Statically we would have concluded "the sample is 58B, so 58B is right".

---

## B. Render consistency: black bars, empty content, multiple paragraphs, vertical position

The file opens, but text is covered by black bars, everything after the first paragraph disappears, or
the spacing between paragraphs collapses. The 5.1.x line-layout cache (PARA_LINE_SEG) and the meaning
of the top bit of nchars are the crux.

| # | Symptom | Cause | Fix | Ground truth | File:function (commit) |
|---|---|---|---|---|---|
| B1 | **Black bars** (a black bar where each character should be; text invisible) | `char_shape.shade_color` defaults to **0, an opaque black shade**. Hancom draws a black background highlight per character cell, hiding the black text | `shade_color=0xFFFFFFFF` (the "none" marker). `shadow_color=0xC0C0C0`, `shadow_gap=(10,10)`, PARA_SHAPE `attr1=0x180` (line break plus line grid) and `border_fill_id=2` also match genuine files | Every genuine file has shade_color ≠ 0 (가나다 = 0x00C0C0C0, hello_world = 0xFFFFFFFF). The **face_id=0 hypothesis was rejected** (genuine hello also has face_id=0 and is fine, so it is harmless) | `hwp-convert/from_markdown.rs:51-57` (dad441b) |
| B2 | 5.1.x body drawn at **zero height**, so empty content or black bars | Body paragraphs lack **PARA_LINE_SEG**. Genuine 5.1.x files have linesegs on 100% of body paragraphs (work_report at 5.0.2.4 recomputes without them). bit31 SET with zero linesegs is a contradiction | Synthesize per-paragraph line layout with `synthesize_linesegs`. The genuine formula: `line_height = font size`, `baseline_gap = base × 0.85`, `line_spacing = base × 0.6` (160%), `flags = 0x00060000` | PARA_LINE_SEG bytes identical to genuine 가나다. Table cell paragraphs are handled recursively | `hwp5/src/write.rs`, `hwp-render/lineseg.rs:synthesize_linesegs` (a7abdfc) |
| B3 | Handling **bit31** of nchars (the revert saga) | bit31 (0x80000000) declares "the PARA_LINE_SEG cache is consistent with the content" (bit31=1 ⟺ that paragraph has linesegs). Declaring consistency with zero cache entries gives black bars or corruption | SET bit31 only when linesegs are actually emitted, then **abandoned (reverted in e41b440)**: inaccurate linesegs re-triggered "tampering" and contradicted multi-paragraph v_pos. The final approach synthesizes linesegs and sets bit31 only on the last paragraph | work_report 73/73 and 가나다 1/1 have bit31=1. **A rule that was reverted once**, undiscoverable statically | `hwp5/src/write.rs` (e32a2a8 → e41b440 → a7abdfc) |
| B4 | **Everything from the second paragraph onward is invisible** | bit31 of nchars was **SET on every paragraph**. bit31 actually marks **the last paragraph of a list (section or cell)**. Setting it on the first paragraph makes Hancom treat that as the last and ignore the rest | `set_last_para_flag`: only the **last paragraph** of each list (section, table cell, text box or caption) gets `chars_flags \| 0x80`; the rest are cleared | Genuine 다문단.hwp (5.1.1.0): of four paragraphs in the section, only the fourth is SET. Single-paragraph 가나다 worked only **by coincidence**, since one paragraph is also the last | `hwp5/src/write.rs:set_last_para_flag` (ae73e3c; captions #830) |
| B5 | Body paragraph spacing used raw serialized values and omitted section-start space-before | Hangul 12.30.0 build 6544 G1 stores twice the HWPUNIT value for spacing; the earlier zero section-start observation had zero space-before | Body synthesis, including native HWP5 edits and saved-predecessor seeds, adds previous bottom/2 plus current top/2. Section starts without floating objects and explicit page breaks keep top/2; zero top stays zero. The floating anchor prepass uses the same plain-body section-start rule; a section-first paragraph anchoring a floating table omits space-before, confirmed by the #570 saved pair; pictures/GSO/unknown placement remain conservative exclusions, without a measured claim. Nested lists and per-line wrapping stay unchanged | #540 G1, 2026-11-14, six single-line ASCII body paragraphs; #570 paragraph-anchored floating table saves retain host v_pos 4412 for raw top 2400 and 0. Tables and full hashes below. No nested-list, multiline or table-relative host-line placement inference | `hwp-render/lineseg.rs:synthesize_linesegs_inner`, `layout.rs:layout_document_inner` (#570) |
| B6 | Only **multi-page documents** are "corrupt" | Synthesized v_pos accumulated monotonically across the section without a page reset (up to 354408), exceeding the page body height (75686) | For markdown sources, reset v_pos to 0 when `content_h` is exceeded (next page), and move a whole table to the next page when the remainder is insufficient. For hwpx sources, preserve the original linesegarray instead of overwriting it | Genuine university hwpx: body vertpos resets to 0 on each page, the maximum 59668 is below the body height, and reset attempts keep flags 0x60000 | `hwp-render/lineseg.rs:38-48`, `convert.rs` (78d478b) |
| B7 | Only **hwp5 bullet markers** are missing (the file opens; footnotes and numbering are fine) | The synthesized BULLET record followed specification table 42 at 20B with the character at offset 8. The real layout is **25B**: offsets [8..12] hold a 4B numbering character-shape id (0xFFFFFFFF, isomorphic to NUMBERING) and **the bullet character is at offset 12**. Hancom read a null at 12 and drew nothing (table 42 has a history of self-contradictory total length; it is a typo) | Rewrite `make_bullet_data` to the genuine 25B layout, and **fix the reader from @8 to @12** as well; it had been misreading the bullet character of genuine files as the low word of the character-shape id (0xFFFF) | Hancom testing (H2 missing markers) then byte comparison of all five BULLET records in a genuine business-plan .hwp (identical structure, only the character differing) | `hwp5/src/write.rs:make_bullet_data`, `doc_info.rs` (reader fix) |
| B8 | (Rule established) hwp5 strikethrough is **write-only bit18** | CHAR_SHAPE attr bit18 (§4.2.7 table 35, strikethrough) **must not be trusted on read**: corpus measurement shows a change-tracking deletion template (fixed value 0x3c0400f8) sets bit18, making 92% of one file falsely struck through. The reader keeps strike:false | Record `attr \|= 1<<18` only for synthesis where strikethrough is certain (for example markdown origin). **Confirmed in Hancom (2026-07-19 H2): bit18 alone makes Hancom render strikethrough** (shape bits 26 to 29 are unnecessary). The worst case is that it is not displayed, never corruption | Exhaustive corpus attr measurement (plain samples have bit18=0; the polluted pattern is isolated) plus H2 testing | `hwp5/src/write.rs:emit_char_shape` (write), `doc_info.rs` (read stays distrustful) |

| B9 | Text is **the right width per word but drifts along the line**, overflowing table cells and shifting every wrapped line | Three shaping rules were wrong at once, all invisible on full-width Hangul: (a) 자간 was added as a fixed fraction of the font size instead of scaling each glyph's own advance, (b) `글꼴에 어울리는 빈칸` (CHAR_SHAPE bit25) was ignored, so a space took the font's space glyph instead of the fixed half em Hancom uses when the bit is off, and (c) `useKerning` (bit30) was ignored while rustybuzz enables `kern` by default | `advance × (100 + pct) / 100` per glyph; a space is `0.5 em × 장평` when bit25 is clear; pass `kern=0` to rustybuzz when bit30 is clear | Per-word `pdftotext -bbox` against the Hancom oracle. 20pt 자간 -10%: 4-glyph Hangul word 74.00 vs 74.04pt (both readings agree), the space gap 2.66 → 6.96pt, the whole title line 430.62 → 461.04pt. 11pt Latin `Career` decides between the readings: multiplicative 31.99, additive 29.52, oracle 32.07. An 11pt 자간-0 line fixes the space at 5.49pt = 0.499 em. The public one-page oracle gate improves from bad_pixel 0.0179/MAE 2.87 to **0.0057/0.75** | `hwp-render/shape.rs:letter_spacing_ratio, fixed_space_pt, shape_with_font` |
| B10 | An **hwpx** numbered list shows **no numbers** (the file opens; bullets are fine) | A `hh:paraHead` with no text (a self-closed element) draws no number in Hancom. Markdown and HTML import built ordered-list definitions from `NumLevel::default()`, whose template is empty, and since #182 the writer keeps an empty template verbatim (a genuine empty level must round-trip) | Give every authored ordered-list level Hancom's default ladder (`authored_ordered_levels`): `^1.` DIGIT, `^2.` HANGUL_SYLLABLE, `^3)` DIGIT, `^4)` HANGUL_SYLLABLE, `(^5)` DIGIT, `(^6)` HANGUL_SYLLABLE, `^7` CIRCLED_DIGIT, and `^8` DIGIT (not the official profile's circled Hangul, which would match the official numbering contract). The writer keeps writing empty templates as they are | The ladder is the default HWP5 NUMBERING record's level selectors (0x0c, 0x010c, 0x2c, paired with formats in `hwp5::numbering::OFFICIAL_SLOTS`) and the default numbering (id 1) of the genuine HWPX set `fixtures/hwpx/*.hwpx` (local only, listed in `fixtures/README.md`), whose levels read DIGIT `^1.`, HANGUL_SYLLABLE `^2.`, DIGIT `^3)`, HANGUL_SYLLABLE `^4)`, DIGIT `(^5)`, HANGUL_SYLLABLE `(^6)`, CIRCLED_DIGIT `^7`; `.hwp` output was unaffected because the HWP5 writer writes that record regardless of the templates (the HWP5 reader drops the selectors and reports every level as a digit). Hancom testing (Mac, 2026-09-27): empty paraHead shows no numbers on v1.2.0; with templates the numbers show. Our renderer fell back to `1.1.`/`1.1.1.` and docx to `%1.` for an empty template, so self-rendering never showed it | `hwp-convert/from_markdown.rs:authored_ordered_levels` (#382) |
| B11 | A **table-only inline anchor** pushed everything after it up, so pages filled further than in Hangul and TOC page numbers drifted (#644) | The synthesized anchor line kept the font height, and the flow advanced by the table height alone. Hangul saves that line as tall as the table object block (object height plus outer top/bottom margins) and keeps the paragraph's line spacing; with the object's affect-line-spacing bit set, the percentage spacing applies to that block height. Separately, the `--toc` builder wrote 1700-high rows under a 1500 line with 141+141 cell margins, and Hangul grows such a row to 1782 on reflow | Anchor line: `line_height = text_height = block`, `line_spacing` = the font-based spacing (or `advance(block) - block` with the affect bit), next `v_pos = v + block + line_spacing + spacing`; the cacheless layout cursor advances the same way. `text_height` = the block and `baseline_gap` = 85% of it, rounded half up: the #620 T4 strip and TOC anchors and the #644 inline-table sample matched Hangul's re-saved caches byte-for-byte in these fields too. The advance replaces ahwp's measured block unless the cell grid outgrew the object (an edited cell), where the flow still clears the grown table; without a saved line, also where neighbouring paragraphs keep theirs, the preview takes the line of such a grown table from the row rule of #954 below, as synthesis does: `rows + outer top/bottom margins` (`s912-a.hwp`: table 16282, margins 283 + 283, line 16848, next line at 3330 + 16848 + 600 = 20778, #969). A table shorter than an empty text line, grown or not, whose rows all state a height that adds up to the height of its object, whose cells all leave their text 1440 HWPUNIT or more and hold no saved line that starts again above the one before it, and whose text is nowhere set closer than its letters are tall, is the line at its own height in the preview too: the next paragraph starts below it. To stay on a page or column the line still needs the height of its paragraph's letters. For any other table, beside a list number or a visible control character, after a column break (#1079), in a section with notes, and in a document with a keep rule, the preview keeps the empty text line (#987). That file has plain text cells; other text cells (cell spacing, merged cells, rows without a stored height, fixed or tight lines) follow synthesis, with only the evidence given for #954 and #1011. A table with a cell that the preview paints at another width than synthesis measures is left out (#997): the preview scales the columns by the ratio of the widest row to the sum of the column widths, and synthesis does not (#1022). Two rows that both add up to 10000 but split it differently can give columns of 6000 each, which the preview shrinks to 5000. The preview keeps the stored object height as a floor, so where the rows are shorter it still differs from synthesis (three rows of 3000, object 12000, margins 141 + 141: synthesis 9282, preview 12282). A table with a caption, the affect-line-spacing bit or an object in a cell, and any table in a section with notes or a document with keep rules, keeps the stored line, or the bare rows where those end lower (#997; in an uncaptioned table without vertical outer margins and with font-based line spacing, the cell spacing around the rows counts with them, both where the table is fitted to the page and in the advance, #987), as does a line taller than the body (#986); that measured block and its 566 `TABLE_BLOCK_PADDING` are ahwp's own fallback with no genuine-file evidence for this case. A table without a saved line follows the row rule of #954 below instead of its stored object height. A table moved whole to the next page starts the line at the new body top. TOC rows: base size plus the cell's own top and bottom margins, at least the former 1700. Page-fit rule A is unchanged: break when `cursor + next.line_height > body` (spacing excluded). For a paragraph with saved lines, page fitting uses the larger of the block and ahwp's measured table (a fallback unverified on genuine files). Without saved lines it uses the height from #954 below, with the outer margins where #969 counts them, and no less than the letters of the paragraph need. When the whole table moves, the anchor line and its prepass slot move with it. B11 applies to body paragraphs only: kept or synthesized paragraphs in nested lists (cells, captions, text boxes) keep the earlier reading, since the evidence is body anchors (#410). The anchor must be one line: a line break or tab takes it off B11. Reading a kept anchor's saved cache floors it at the block, so an ahwp anchor saved before #644 (font line height) still clears its table | ~210 local genuine .hwp files (our own output excluded), aggregates only. 315 table-only inline anchors: the advance held 315/315, `line_height` = object + outer margins 300/315 (15 large multi-row tables unexplained), `line_spacing` = font spacing 257/315 (50 within 1-2 HU, 8 not). The affect bit is 0 in the B11 inline table corpus (315 HWP5, 451 HWPX). Rule A over 30 files: 16/17 breaks and 554/555 stays (adding spacing gives 11 wrong stays). The bit-set T4 output before #649 matched 66/67 body line caches on a Hancom re-save. With the authored bit clear, Hancom opens the T4 report at 22 pages, all 16 TOC entries match its PDF heading pages, and all 67 T4 and 4 DocumentSpec body paragraph caches match their Hancom re-saves with segment width excluded. Segment width is the sole differing field (four lines per sample). The TOC anchor line spacing is 900 HWPUNIT. Under-height rows in genuine files are not grown by layout (#647). | `hwp-render/lineseg.rs:inline_table_line_height / inline_table_line_advance`, `layout.rs` cacheless body cursor, `hwp-convert/report_blocks.rs:insert_toc` (#644) |
| B12 | Lines ended about 10 pt short of the right edge, so paragraphs took extra lines and pages filled differently from Hangul (#643) | When a space overflowed the line, the renderer moved it to the start of the next line. Hangul keeps the overflowing space at the end of the line: genuine Hancom-authored line caches start a line with a space in 0 of 100 HWPX line starts and 14 of 504 HWP5 ones, and Hancom's PDF of the cacheless T4 `.hwpx` fills each line to the right margin | `place_wrapped` and `compute_linesegs` never break before an ordinary space (`shape::source_is_space`: U+0020 text only, not the FW_SPACE control, which is shaped from a literal space but marked `ShapedRun::fw_space` and keeps its old wrap and 1em advance), and the page and cell paths collapse a non-final line's trailing spaces to zero advance before aligning and drawing it (the glyphs and source ranges stay), so right and center alignment keep the visible text inside the edge. The cacheless wrap path (`place_wrapped`) likewise keeps an overflowing space on the outgoing line at zero advance, so an underline or background on it never paints past the right edge, and the next glyph still opens a new line even when it would fit the width the space left, matching the synthesized cache. Non-Latin word wrapping is described in B15. | 35 local `.hwp` and 11 local `.hwpx` files authored and saved in Hancom by third parties (aggregates only). ahwp output and Hancom re-saves of it are excluded, since a re-save keeps ahwp's cached breaks (67 of 67 `text_start` unchanged on the #620 T4 re-save). Wrap evidence: Hancom's PDF of the cacheless T4 `report-toc.hwpx` only |
| B13 | Synthesized body segments and wrapping exceed the available paragraph width (#652) | The synthesize path used the raw page body width and applied only indentation when wrapping | For a single-column body, take the drawn paper width (`height` when PAGE_DEF attr bit 0 is set), subtract the side margins and the left-binding gutter, and round down to a multiple of 4 HWPUNIT (page body below). Then subtract both paragraph margins. Use that width for `seg_width` and the wrap limit, with the existing per-line indent adjustment applied only to wrapping. Keep `col_start` equal to the left paragraph margin. Leave nested lists on the existing path | 211/211 nonzero body lines from 27 genuine HWP5 files match width and offset. The controlled Hancom re-save matches 125/125, including 60 with two paragraph margins, 20 first-line indents and 20 hanging indents. Raw body widths 48190 and 48191 both yield 48188 before paragraph margins. The controlled Save As changed the stored width in 31/35 paragraphs and the line-start vectors in 18/35. Its input already had the same column starts. Landscape and gutter: see "Page body" below (#881) | `hwp-render/lineseg.rs:synthesize_linesegs_inner` (#652) |
| B14 | A **floating table** drew its grid 2.83 pt above and left of Hancom's on a Hancom-authored document (#655) | The renderer placed a floating table's grid at the anchor line top and the column's left edge, ignoring the object's outer margins (`out_margins`, HWP 5.0 §4.3.9 table 69 @24..32 left/right/top/bottom). Hancom draws the grid one left and one top outer margin in from the anchor | For a top-level body floating table (not treat-as-char) anchored to the paragraph vertically and the column horizontally, aligned top and left, with both offsets zero, the grid origin (and a side caption with it) moves right by the left outer margin and down by the top outer margin. The table is laid out at that shifted origin, so pagination fits the grid where it is drawn and the text that follows starts below it (never overlapping it); when the shifted grid would cross the column's right edge it keeps the anchor origin (`layout::floating_table_margin_shift`, from the HWPX placement or the HWP5 object-common bytes). Every other floating case keeps the anchor origin until measured: a PARA horizontal relation, a non-top/left alignment, non-zero offsets, tables in nested lists (cells, text boxes: body evidence does not carry over, #410), a grid that would cross the column width, and whether the right or bottom margin moves the grid or the text that follows (probe staged in `corpus/hancom-repro/issue-655/probe/`; its Hancom run shows offsets add to the margins and the right/bottom margins do not move the grid, follow-up #659. The text after the table fits no simple rule yet: Hancom places the probe's MARKER at 193.34 pt, ahwp at 168.47 with B14 and 159.97 without, so advancing the flow by the top margin is a lower bound that moves it toward Hancom without overshooting; the remaining gap stays open in #659). Vertical PAGE/PAPER relations are unmeasured: no Hancom-authored file in the corpus uses them. Inline tables are unaffected here (B11 already folds their top and bottom margins into the anchor line) | The Hancom-authored 3x3 baseline (`corpus/hancom-repro/issue-647/probe/hancom-baseline.hwp`: floating, PARA/COLUMN, offsets 0, margins 283 x4) in Hancom's own PDF: grid left/top 87.8/120.9 pt against ahwp's 84.9/118.0 before and 87.7/120.9 after; body text left 85.08 vs 85.04. Corpus: 35 Hancom-authored `.hwp` (ahwp output and re-saves excluded), 69 floating tables, all vertically PARA-relative (30 COLUMN, 39 PARA horizontally; 20 with zero offsets) and 67 with uniform margins | `hwp-render/layout.rs:floating_table_margin_shift`, `layout_para_objects` (#655) |
| B15 | The non-Latin break setting had no effect on newly laid out Hangul text (#643) | Hancom Save As writes HWP5 ParaShape bit 7 set for HWPX KEEP_WORD and clear for BREAK_WORD. In the controlled Hangul paragraphs, BREAK_WORD moves a word to the next line before splitting it when necessary. KEEP_WORD can break inside the same word | Keep the serialized bit and token mapping. In uncached body layout and synthesized body line caches, use the combined advance of a space-delimited Hangul-syllable-only token to choose its starting line when bit 7 is clear. Cells, captions and text boxes keep their previous glyph wrapping. Use glyph breaks when an overlong word is alone on a line. Preserve saved line starts when their caches are usable | Two cacheless HWPX inputs with identical font, width and text differed only in that token. BREAK_WORD moved the next word at its boundary in 9/12 paragraphs. KEEP_WORD filled into the same word in 8 of those 9. With a short prefix followed by a 71-syllable word, HWP5 Save As stored starts 0/8/51 under BREAK_WORD and 0/44 under KEEP_WORD. Among genuine HWPX BREAK_WORD caches, 3/7 line starts split Hangul inside a single 6–7-syllable token set at 10 pt in a 4692 HU line with no earlier space. All three are in table cells. They are consistent with overlong-token fallback and do not establish a nested-list rule. Tokens containing punctuation, digits or other scripts keep glyph wrapping. The body re-wrap for an incomplete saved cache still uses glyph wrapping. The Hancom default when HWPX omits breakSetting is unmeasured. | `hwp-render/shape.rs:hangul_word_widths`, `layout.rs:place_wrapped`, `lineseg.rs:compute_linesegs` |
| B16 | A **floating table with offsets or a paragraph-relative horizontal anchor** kept its anchor origin, up to 28 pt left and 14 pt above Hancom's grid (#659) | B14 shifted only the zero-offset, column-relative case. Hancom adds the offsets to the outer margins, and a paragraph-relative table also starts at the anchor paragraph's left margin | Extends B14 to the paragraph horizontal relation and non-negative offsets for the same top-level body table (vertical PARA, top/left aligned): grid x = column left + (PARA ? anchor paragraph left margin : 0) + horizontal offset + left outer margin, y = anchor line top + vertical offset + top outer margin. The first-line indent is not part of the origin. The grid may cross the column's right edge, as Hancom draws it; this replaces B14's column guard. Only a grid that would cross the paper's right edge keeps the anchor origin, and that paper limit is a guard, not a measured rule (no probe reached it). flowWithText and allowOverlap are not conditions: the d2 variants with only flowWithText="0" (`variants/d2-*-fwt0`) or only allowOverlap="0" (`variants/d2-*-ov0`) open in Hancom and draw the same grid as d2 (x 144.40-564.20). The table is laid out at the shifted origin, so the text after it and page breaks move down by the vertical offset plus the top margin: a no-overlap lower bound, not Hancom's flow, which is unestablished (Hancom moved the probe's MARKER 4.80 pt up, from 193.34 to 188.54 pt, for a 1417 HU offset). On d2/d3 ahwp's MARKER yMin is 182.64 pt, between the grid bottom (179.33) and Hancom's 188.54. Negative offsets, other alignments and nested lists stay unmeasured | Hancom PDFs of the `corpus/hancom-repro/issue-659/probe/` set (paragraph left 2834 HU, first-line indent 1417 HU, margins 283 x4): d0 COLUMN grid left/top/right 87.90/126.65/507.45 pt, d1 PARA 116.25/126.65/535.75, d2 PARA with vertical 1417 / horizontal 2834 HU offsets 144.55/140.85/564.05, d3 plain paragraph COLUMN with offsets 116.25/140.85, d2 fwt0 and ov0 variants identical to d2; ahwp after the change 87.87/126.70, 116.21/126.70, 144.55/140.87 and 116.21/140.87, right edges within 0.06 pt | `hwp-render/layout.rs:floating_table_margin_shift`, `layout_para_objects` (#659) |
| B17 | A **cacheless right- or center-aligned paragraph that soft-wraps** drew every line from the left margin, so its lines sat up to 195 pt left of Hancom's (#668) | The cacheless layout shifted a right/center paragraph only when its whole width fit on one line (a forced break got per-line alignment in #662). Hancom aligns each visual line on its own | Each visual line of a cacheless right- or center-aligned paragraph aligns within its own indented line by its visible width: right edge = column right - right paragraph margin on every line, whatever the indent; center = midpoint of [column left + left margin + that line's indent, column right - right margin], where a positive first-line indent narrows line 1 and a hanging indent narrows lines 2 and later. Non-final lines exclude ordinary trailing spaces (B12) and keep a fixed-width space's advance. It uses the same per-line path as forced breaks (#662), and the cached path is unchanged. Line breaks change in two cases only: a right/center paragraph whose natural width fits the line but not its indented line used to stay on one line with its indent dropped, and now wraps at the indented width, where synthesized caches (B13) and left-aligned paragraphs already wrap; and, in every alignment, a first glyph or Hangul word wider than the indented first line but narrower than the line now stays on the first baseline instead of opening a blank first line, because the indent alone is not content, as synthesized caches already treat it. Table cells measured the same per-line outcome (18/18 lines), reached through the cell layout's synthesized render line segments, not this code path. Headers, footers, footnotes, text boxes and table captions reach this path and Hancom aligns them the same way, each within its own line box. ahwp draws two of those boxes differently before any alignment: a text box's lines span the column instead of the box's inner margin, and a footnote's text starts 16 pt after its marker, where Hancom's note lines span the body column. The alignment inside each box is right, but those edges and centers inherit the box difference, which predates this change and is tracked in [#672](https://github.com/STAIxBWLB/agent-hwp/issues/672) | Hancom PDF of `corpus/hancom-repro/issue-668/soft-wrap-alignment.hwpx` (cacheless, KEEP_WORD, the same 124-character text per row), `pdftotext -bbox` per visual line: right body rows RB0-RB3 (no indent, +2400, -2400 HU, margins 3400/2200) 12/12 lines end at the expected right edge within 0.06 pt; centered rows CB0-CB3 12/12 lines center on their indented line within 0.05 pt, including CB1 line 1 and CB2 lines 2-3 at 309.6 pt against 297.6 for the unindented center; table cells RC0/CC0 18/18 lines likewise (cell right edge 507.90, cell centers 446.61-446.67 against 446.63). Each non-final line ends in a soft wrap after an ordinary space. ahwp before the change: right edges up to 195.33 pt and centers up to 97.68 pt off on the body lines; after: every body line's right edge or center within 0.06 pt of Hancom's (24/24), which holds even where a local substitute font moves a wrap by one word, because an aligned edge or center does not depend on the line's content. The cell lines were already aligned per line before and after (their remaining 2.76-2.87 pt is the inline table's origin, [#670](https://github.com/STAIxBWLB/agent-hwp/issues/670)). Nested contexts, from the Hancom PDF of `corpus/hancom-repro/issue-668/nested-contexts.hwpx` (a right paragraph and a centered one with a +2400 HU first-line indent in each of header, footer, footnote, text box and bottom table caption): 20/20 lines align per line within their own box within 0.06 pt (header, footer, footnote, caption right edge 510.18 and centers 309.63-309.69 / 297.63; text box right edge 507.42, inside its 283 HU inner margin, centers 309.69 / 297.63). ahwp before: every nested wrapped line started at its box's left edge (plus the first-line indent on line 1). After: header, footer and caption 12/12 lines within 0.06 pt; text box right edges 510.24 against 507.42 (2.82 pt, its inner margin), centers within 0.05; footnote right edges within 0.06, centers 8.01 pt right of Hancom's (its 16 pt text inset) | `hwp-render/layout.rs:place_cacheless_paragraph`, `place_wrapped` (#668) |
| B18 | An **inline (treat-as-char) table** started its grid at the pen, one left outer margin left of Hancom's (2.83 pt for 283 HU, 14.17 pt for 1417 HU) (#670). Text on either side joined over the grid (#674) | B14/B16 shift only floating tables; the inline path ignored the outer margins horizontally | An inline table's grid starts at the pen plus its left outer margin, in the body and in nested lists (table cell, text box) alike. The horizontal offset does not apply to a treat-as-char table. The right outer margin adds to the advance: the text after the table starts at grid right + right outer margin. Top and bottom margins stay folded into the anchor line (B11), so the vertical origin is unchanged. ahwp applies the left shift. Hancom keeps the full left margin and the stored width even where the grid then crosses the column or the paper's right edge, so the B16 paper guard and the column-width clamp apply to floating tables only (probe `inline-table-wide.hwpx`, below). In the body, a table cell, or a direct rectangle text box, a single-row inline table between text runs advances as one unit by left margin + grid width + right margin (#674). When it exceeds the remainder, the table moves whole to the next line. Keep saved line ranges when the anchor line is tall enough for the grid and its vertical margins. A text-only cache uses block placement. For inline placement, subsequent flow clears the actual grid bottom, and a following empty cell paragraph retains its own height. Line-cache synthesis still omits the table advance. Before planning lines, take the larger of the renderer-measured grid and the object height. Keep block placement when a saved line cannot contain that height and the vertical margins. Cacheless layout counts that height and its vertical margins once and derives an 85% baseline gap from the single measured height. Spacing after the table line, nested wrapping, and vertical position or row height in cells and text boxes are unmeasured in Hancom. Cacheless nested paragraphs use the generic wrapper, which can change baselines, line advance, and row height relative to text-only synthesis. Multiple tables, multirow tables, text on just one side or whitespace alone on a side, captions, tables with cell notes (B21), paragraphs with unsized inline equations, multicolumn body layout, and tables wider than a fresh line or taller than the available page body retain their prior layout. Headers, footers, notes, captions, and other drawing text retain block placement. For native HWP text boxes, the first direct shape geometry record must be a rectangle. | Hancom PDF of `corpus/hancom-repro/issue-670/inline-table-margins.hwpx` (cacheless, 6 cases, cell margin 510 HU) and its Hancom Save As `.hwp`: cell text xMin = pen + left margin + 5.10 in 6/6 cases within 0.05 pt (A 283 HU: 93.00; B 1417 HU: 104.40; C after `CL` 117.24 = 97.95 + 19.27; D the same with horzOffset 1417: 117.60 = 98.31 + 19.27; E in a table cell 121.80 = 102.51 + 19.27; F in a text box 119.40 = 100.11 + 19.27). Text after a 140 pt grid with a 567 HU right margin, 4/4 within 0.05 pt (C 257.76, D 258.12, E 262.32, F 259.92 = grid right + 5.67). Genuine corpus: 24 inline tables in 7 HWPX files (10 body, 14 nested), all with uniform margins (140 x12, 283 x9, 0 x2, 141 x1) and horzOffset 0. ahwp before: A/B cell text 90.14 (the pen + 5.10); after, identical for the HWPX and the Hancom-saved `.hwp`: A 92.97 and B 104.31 (within 0.09 pt of Hancom), and the nested rows E 109.41 = cell pen 90.14 + 14.17 + 5.10. In the additional `inline-table-overflow.hwpx` probe, row J moves the entire 159.84 pt table to the next line after 40 leading Ws in a 425.20 pt column. Its Hancom Save As starts that line at the table anchor (WCHAR 42). ahwp xMin (leading text, cell text, trailing text) in both formats: C 85.04/117.21/257.78, D 85.04/117.55/258.12, E 90.14/121.73/262.30, F 87.87/119.36/259.93 pt. The saved C-F lines have height 2266 HU and baseline gap 1926 HU. Grids past the edges, Hancom PDF and Save As `.hwp` of `corpus/hancom-repro/issue-670/inline-table-wide.hwpx`: G (column-wide grid, left margin 9000 HU) cell text 180.24 = 85.08 + 90.00 + 5.10, grid drawn 174.96-600.48 past the 595.28 pt paper; H (50500 HU grid in a 425.2 pt column, left 1417) cell text 104.40, grid drawn 99.12-604.44 (505.3 pt, not clamped). ahwp before: G 90.14 (the paper guard dropped the shift), H grid clamped to 425.2 pt; after, HWPX and resave alike: G cell text 180.14 and grid 175.0-600.2, H 104.31 and 99.2-604.2 | `hwp-render/layout.rs:inline_table_left_margin`, `floating_table_margin_shift`, `layout_table` (#670), `inline_table_in_text`, `draw_inline_table`, `place_wrapped`, `shape_range_flow` (#674) |
| B19 | **Text-box text** ran the full box width, one left text margin left of Hancom's, and **note text** started 16 pt in behind a fixed `N)` marker (#672) | The text-box path ignored `hp:textMargin` (HWPX) and the LIST_HEADER margins (HWP5) horizontally. Notes drew their own marker and inset instead of the note's autoNum, and the HWPX reader dropped the autoNum's kind and format | A text box lays its text out inside the box minus its left and right text margins: the line box starts at box left + L and is width - L - R wide (HWPX `hp:drawText/hp:textMargin`, HWP5 text-box LIST_HEADER @8/@10/@12/@14 left/right/top/bottom, width @16). HWP5 -> HWPX carries the LIST_HEADER margins into `hp:textMargin`. The text starts T below the box top (2.9 and 5.7 pt for 283 and 567 in the same Hancom PDF, #879), and an HWPX shape's `hp:subList@vertAlign` CENTER or BOTTOM places it in the height between T and B. A footnote or endnote lays its text out from the column left with the full column width and has no marker of its own: the number is the note's own autoNum control (atno kind 1 footnote, 2 endnote), drawn inline at its natural width in its stored shape and decorations (a superscript note number at 75% of the body size, baseline raised 0.2 em of the body, not the generic 65% superscript), and the text after it follows the literal space Hancom stores. Wrapped lines have no hanging indent. A note without an autoNum shows no number, so ahwp's own authoring (markdown/HTML import, `new --from`) gives every note a leading autoNum plus a space, DIGIT with suffix `)`, numbered per kind in source order, the form genuine `kt.hwpx` notes hold. The value printed is the same computed number as the body marker (not the stored atno number, which a merge or a cell note can leave different), in the atno's own shape and decorations; B21 records how Hancom numbers notes inside cells and text boxes (#677). HWPX autoNum fidelity (#675): the reader keeps an `hp:autoNum` FOOTNOTE/ENDNOTE number's kind, number and `hp:autoNumFormat` in the atno payload, and the writer emits them back through one shared code/name table (DIGIT, CIRCLED_DIGIT, ROMAN_CAPITAL/SMALL, LATIN_CAPITAL/SMALL, HANGUL_SYLLABLE, HANGUL_JAMO; §4.3.10.5 shape codes, ROMAN_SMALL measured). The footnote-shape `footNotePr` writer keeps its old mapping (no Hancom evidence). PAGE and every numType with no Hancom bytes yet (PICTURE, TABLE, EQUATION, unknown) keep the old fixed page payload and `numType="PAGE"` output | Hancom PDFs and Save As `.hwp` of `corpus/hancom-repro/issue-672/`. Text box (`textbox.hwpx`, 4 boxes): Hancom wraps at the narrower width and every resave caches seg_width = width - L - R. Lines span 99.24-504.54 in box Tb (L 1417, R 567 HU); ahwp before 85.04-510.24, after 99.21-504.57, within 0.1 pt in all 4 boxes. Notes (`notes-a/b/c.hwpx`): seg_width 42520 in every cache. In `notes-c` (ROMAN_SMALL, `(` `)`, superscript) Hancom draws `(i)` at 85.08 and the text at 97.08, the resave stores atno `31100000 0100 0000 2800 2900`; in `notes-a` (no autoNum) the text starts at 85.08 with no number. ahwp before: `1)` at 85.04 and the text at 101.04/106.04; after, HWPX and resave alike, with HCR Batang: `(i)` at 85.04 and the text at 96.99, 11.95 pt after the number against Hancom's 12.00. Hancom's `(i)` `(ii)` `(iii)` are 6.978/9.136/11.295 pt wide, 7.53 pt each against the HCR Batang advances, baseline 2.02 pt up. `notes-a` text at 85.04. `kt.hwpx` (genuine) HWPX -> HWPX keeps numType, num and autoNumFormat of all three notes | `hwp-render/layout.rs:text_box_inset`, `hwp5_text_box_margins`, `render_one_note`; `hwp-render/shape.rs:note_auto_text`, `apply_auto_superscript`; `hwp-convert/from_markdown.rs:number_authored_notes`; `hwpx/read/section.rs:build_note_atno`; `hwpx/write/section.rs:auto_num_xml`, `hwp5_list_text_margins`; `hwpx/num_format.rs`; `hwp-render/layout.rs:with_note_number` (#672) |
| B20 | A **floating picture's position relations, alignment and text wrap** were dropped across formats: the HWPX reader ignored `hp:pos` relations and `textWrap`, the HWPX writer hardcoded PARA/PARA TOP/LEFT IN_FRONT_OF_TEXT, and the HWP5 writer synthesized the same, so a converted picture lost what its offsets are measured from (#633) | The picture IR had no placement | A floating picture keeps its relations (vertical PAPER/PAGE/PARA, horizontal PAPER/PAGE/COLUMN/PARA), alignment (TOP/LEFT, CENTER, BOTTOM/RIGHT) and text wrap through HWPX read/write and HWP5 read/write (§4.3.9.1 table 70 bits 3-12 and 21-23; OWPML `hp:pos`, `textWrap`). The HWPX reader keeps a placement only when all four `hp:pos` names and `textWrap` are present and named for their axis (COLUMN and LEFT/RIGHT horizontally only, TOP/BOTTOM vertically only); otherwise the picture has no placement and both writers keep main's fixed PARA/PARA TOP/LEFT IN_FRONT_OF_TEXT, so no value the file never named is invented. This fallback is our choice, not a measured Hancom rule. The HWP5 reader does the same for a relation or alignment code with no name (vertical relation 3, alignment 3-7). An HWP5 wrap code 4-7 is still reported on HWPX output then, read from the attribute word itself, but only for a picture that keeps its native records (`extras`): without `extras` or `placement` both writers ignore the raw header, as on main; a named wrap or relation that falls back to main's values this way is not reported, as on main, so not every wrap change is reported. Offsets live only on the picture itself, so an edited offset survives saving to HWP (the writer patches object-common @4/@8). Edited placement survives too: the HWP5 writer applies wrap, relations and alignment to every floating picture through one function (`hwp_model::apply_picture_placement`), pictures read from `.hwp` included, so an unedited picture keeps its attribute word byte for byte. Only a floating picture with a `placement` takes its position from the JSON: its offsets are written (@4/@8; a missing JSON offset is 0, its JSON default) with its placement. Any other picture read from `.hwp`, inline or floating without a `placement`, keeps its stored header byte for byte, edited or missing offsets included, as on main. Main and 2.1.1 never export a picture `placement`, so JSON from either is unchanged by this. JSON IR read by `new --from` is checked before either format is written (not when it is loaded, so commands that only read it, such as `cat` and `render`, still accept it), for pictures anywhere in the document: a relation or alignment outside the named ranges, or an `{"Hwp5Code": n}` other than a picture's own stored code 4-7 in its native records, is refused with the values to use instead. Before writing `.hwp`, `new` applies one rule to every floating picture with a `placement`: the header `.hwp` will hold must read back as that placement (`hwp-cli` `raw_picture_placement`). Placement edits inside a container that keeps its native records are refused for `.hwp`: a header, footer, footnote, endnote, shape, text box or other object read from `.hwp` is written from its original records, so its pictures (at any depth, tables included) are compared by position with what the reader derives from those records (`hwp5::body_text::read_raw_control`, the control node as `.hwp` writes it, read by the normal `parse_control`); the picture's JSON `common_data` is not consulted there. A picture with a `placement` is refused when its position holds no matching picture, which a placement edit or an added, removed or reordered picture can cause; a picture without a `placement` is never refused (an added one is not written, as on main). The refusal names every such container kind and offers only undoing the picture list edit and restoring the original `placement`; no refusal suggests another output format, since another picture in the document can make that format refuse too. A picture read from `.hwp` outside such a container is written with its stored header, offsets and placement from the JSON (`hwp_model::control::hwp5_picture_header`, which the writer calls too); a header that is inline, empty or too short to hold a placement is refused (restore the picture), and an edit that would make a header that is not ahwp's default identical to it is refused, since a later conversion could then not report its wrap code (restore the placement, or use a named wrap). A missing `placement` is never refused. The same position rule applies to `.hwpx` output for an object the HWPX writer copies from its captured XML (`hwpx_raw_xml`, e.g. `hp:container`; `hwpx::write::section::writes_hwpx_raw_xml` follows the writer's arms): the XML is read by the normal HWPX reader (`hwpx::read::section::read_raw_run_object`), and the refusal says the object's original HWPX XML is kept, with only the undo and restore step. Other JSON edits inside raw-kept containers remain an existing limit. The text wrap is a named mode in the IR. HWP5 stores it in object-common bits 21-23 as Hancom writes them, which do not follow our earlier reading of the specification table: 0 SQUARE, 1 TOP_AND_BOTTOM, 2 BEHIND_TEXT, 3 IN_FRONT_OF_TEXT. TIGHT and THROUGH have no measured HWP5 code, and HWP5 codes 4-7 have no measured meaning. Across formats a TIGHT/THROUGH picture is written to HWP5 as SQUARE and an HWP5 code 4-7 to HWPX as IN_FRONT_OF_TEXT (main's stamp), keeping relations, alignment and offsets, and each is reported as `text_wrap_unrepresentable` (`--strict` refuses; the refusal says how to keep the wrap or accept the change; for `new` from JSON IR it names the format that keeps each kind, and for JSON holding both kinds it says to set the TIGHT/THROUGH pictures' `"text_wrap"` to `"Square"` and create `.hwp`; it warns that `.hwp` output can currently lose an image when a picture read from `.hwp` and a synthesized one share it, #702; the `merge` advice warns that merging `.hwp` inputs to `.hwp` can currently give a picture another image, #701). JSON IR omits `text_wrap` at its default (SQUARE), including generated charts and inline pictures. A table placement always writes it, SQUARE included; when it is missing (JSON from 2.8.0), it is read from bits 21-23 of the table's `common_data`, or as TOP_AND_BOTTOM when the table has none (#802). The floating picture reader records its named placement. The HWP5 writer's placement-less floating default is 0x046a4310 (code 3, Hancom's IN_FRONT_OF_TEXT) since #696: in Hancom a stamp with it stays over the text in the `.hwp`, after a `.hwp` resave, after editing its anchor paragraph, and after an HWPX save (`textWrap="IN_FRONT_OF_TEXT"`) and reopen, while 0x04aa4310 (code 5) became TOP_AND_BOTTOM in that HWPX save and pushed the text down on reopen (local probe `corpus/hancom-repro/issue-696/`, 2026-12-05). The default before #696, 0x04aa4310, is still not reported, so files written with it keep converting without a loss and re-serialize byte for byte: HWPX output recognizes it only when the whole object-common header is the writer's generated one (`hwp_model::is_hwp5_generated_floating_picture_header`: the word, the picture's own offsets, size and z-order, zero margins, an instance ID in the generated range, the zero field and the description), and any `placement` must match it too. If the picture keeps code 5 but its relation or alignment changes, HWPX output reports a wrap loss. If the wrap changes to a named mode, HWPX writes that mode without reporting a wrap loss. The picture extras are not compared there, because rebuilding them needs hwp5 and they do not carry the wrap mode; HWP output keeps the full check including extras and media. Code 5 is not another code for IN_FRONT_OF_TEXT: Hancom draws it over the text in the HWP file but saves it to HWPX as TOP_AND_BOTTOM (#696). Renumbering never makes a header pass that failed before: `merge` and table cloning number objects from the highest ID + 1 as before, and when that ID would turn a foreign header into the generated one, the counter jumps past the generated instance IDs and their picture record IDs (to 0x3020_0000) and from then on skips every ID the inputs hold. Our own default that `merge` or a table clone moves out of the generated range is no longer proven and is reported on HWPX output, so strict `convert` and `edit` to `.hwpx` now refuse a picture main accepted without a report. That refusal is deliberate: after renumbering, the header no longer proves the picture is our default. Workaround: run `convert` without `--strict` (it publishes and shows the loss), then edit the `.hwpx`. The HWPX reader records named chart alignment and the measured floating IN_FRONT_OF_TEXT wrap. The native chart configurations documented under HWPX chart references use the same frame resolver. **Layout (#152)**: one decision, `hwp-render` `gso::b20_plan`, places a floating picture by these relations only when it is IN_FRONT_OF_TEXT or BEHIND_TEXT, every code is named, its size is positive, it has no caption or a BOTTOM one, and it is anchored in a top-level body paragraph of a section that is still one column, where the paragraph's first placed line gives the anchor and no page or column boundary, cacheless split or earlier table split or move in that paragraph has invalidated it, and no other object follows such a picture in the same paragraph. It then sits at its frame plus its alignment and offsets: PAPER the sheet, PAGE the body box (below the header band and above the footer band), COLUMN the column, PARA the anchor paragraph (left = column left + left margin, top = first line top - spacing-above); LEFT/TOP add the offset, RIGHT/BOTTOM measure it in from the far edge, CENTER centres and adds it, a PARA vertical CENTER or BOTTOM resolves as TOP, nothing is clamped, and a BOTTOM caption joins the vertically aligned box. It takes no room in the flow, so the next paragraph and pagination are as if it were absent, and it paints after every body item of its page (IN_FRONT_OF_TEXT) or before every paragraph background of its page (BEHIND_TEXT), in document order, before notes and header and footer text; under a behind layer the page's paragraph background fills move, in their order, before its first body item, so a behind picture paints below every paragraph background, as Hangul paints it (#992), and a shape an earlier paragraph drew stays above them. The continuation of a BEHIND_TEXT table from the page before keeps the earlier order when it draws anything: the backgrounds, the table, the behind pictures of the body, then those of the header and footer. A behind picture of the body that draws a caption also stays above the backgrounds, with the behind pictures after it and those of the header and footer; the ones before it paint below. Among the pictures of the header and footer, the first that draws a caption and those after it paint above the backgrounds that a behind layer of the body moved; on a page without such a layer they all paint before the first body item. Hangul's order for that table and for a caption is not measured. Character shading, table cell fills and paragraph borders also paint above a behind picture; that order is not measured in Hangul and is unchanged. Everything else keeps the previous placement, flow and paint order: SQUARE and TOP_AND_BOTTOM outside the conditions of #989 (see "When the renderer lays text around a picture" below), TIGHT, THROUGH and HWP5 codes 4-7; TOP and side captions; unmeasured chart configurations; headers and footers (except a PAPER/PAGE picture, see the header and footer picture rule), notes and captions; a paragraph that crosses a page or column or whose first cached line is empty; objects after a table split or move; sections with more than one column or a column break (#710), except after #713's measured one-to-two switch (below); a paragraph with another object after a B20 picture (its flow is not measured). **Phase B (#158)**: a picture in a table cell or a text box of a top-level body paragraph resolves against that paragraph's anchor and the body column (floats p12-13, nested N1/N2; #152's former main rows P21/P22) and is drawn where its cell or text box draws, in document order, not in the page's paint layers. A table that would split or move to another page gives its cells no anchor, decided once before layout so its measure and draw passes agree (`layout::flow_table_cell_anchor`: no notes of its own, no equation cells, the grid measured with the anchor fits above the body bottom less the page's notes). After #713's measured one-to-two switch, a paragraph in the right column resolves COLUMN and PARA against that column (round 1 p14, round 3 N4: 309.0 + 10); the left column after the switch has no measurement and keeps main. The cells of a treat-as-char table that sits in mixed text (`inline_table_in_text`, rule B18) receive no anchor and keep main: no Q7 probe covered that case. Hancom PDFs (colour raster, 144 dpi) of the local probes `corpus/hancom-repro/issue-633/floats.hwpx` p1-9, `round2/floats2.hwpx` p13-18, `round3/wrap.hwpx` p5 and `round3/cont2.hwpx` Q1-Q5 against ahwp: HWPX source 20/21 within 1 pt (floats2 p14 is 7.5 pt high: its caption height comes from the local font), Hancom's HWP resave 21/21, Hancom's HWPX resave of floats/floats2 15/15; before the change 0/21. Flow: on cont2 Hancom puts the paragraph after the anchor one 20.5 pt line step below it on the anchor's page (Q1 631.6 -> 652.10), as on wrap p5 (230.06 -> 250.58), where ahwp used to push it below the picture. Paint: floats p2's picture covers the body lines it crosses, and wrap p5's text paints over its BEHIND_TEXT picture. Design table with every case and its label: `corpus/hancom-repro/issue-633/design-152.md` | Each HWP5 wrap code pairs a Hancom-saved `.hwp` with the `textWrap` of the same object in its `.hwpx` save: Hancom resaves of the local probes `corpus/hancom-repro/issue-633-round3/wrap.hwpx` (0x040a4108, 0x042a4108, 0x044a4108) and `corpus/hancom-repro/issue-633-round2/floats2.hwpx` (0x046a4000 for a drawing rect, 0x246a4000 for a picture); TOP_AND_BOTTOM = 1 is also in the genuine pair `equation-ampersand-groundtruth` (0x0c2a2311). The other three modes rest on resaves of our probes only. Hancom stored TIGHT and THROUGH as SQUARE on save, which does not define their codes. Relations and alignment are §4.3.9.1 bits 3-12 and round-trip on the probe's Hancom resaves | `hwpx/read/section.rs:parse_picture`, `picture_pos_codes`, `text_wrap_code`; `hwpx/write/section.rs` picture `hp:pos`; `hwp5/body_text.rs` picture placement, `text_wrap_from_attr`, `text_wrap_code`; `hwp5/write.rs:generated_picture_attr`, `emit_picture`; `hwp-model` `apply_picture_placement`, `picture_placement_from_attr`; `hwp-convert/picture_placement_check.rs`; `hwp-cli/commands/raw_picture_placement.rs`; `hwp_model::control::hwp5_picture_header`; `hwp-model` `TextWrap`, `is_hwp5_generated_floating_picture_header`, `object_ids::used_object_ids`; `hwp-convert/object_id_alloc.rs` (#633); `hwp-render/gso.rs:b20_plan`, `resolve_float_origin`; `hwp-render/layout.rs:place_b20_picture`, `PageLayers`, `flush_layers`; `hwp-render/segment_map.rs:items_attached` (#152) |
| B21 | Cell and text-box notes omitted their anchor markers and note text (#677) | The note collector stopped at top-level body paragraphs | Number each kind separately in depth-first anchor order, recursing into nested tables and text boxes. Cross-row order is unmeasured in Hancom and follows stored cell row and column coordinates. Shape visible nested anchors with the body note marker. For the measured floating, CELL-splittable single-row table, reserve footnote space on the final fragment, including an unsplit row on its own page. As an unmeasured fallback, split a row on the current page when usable CELL boundaries meet the note band, including footnotes already queued for that page. Keep prior table geometry when the notes and the minimum fragment cannot fit together on a fresh page. This fallback is unmeasured in Hancom. Other table modes reserve note space on the first emitted fragment as an unmeasured fallback. Marker replay on repeated headers is unmeasured. Text-box coverage is native HWP gso text lists and HWPX rectangles, with evidence for rectangles. A native gso text box omitted for invalid geometry retains its note text without a visible marker. If cacheless layout clips an anchor, retain its note text and numbering while the marker follows existing clipping. Endnotes enter the existing section-closing flow | The Hancom HWPX PDF and native HWP Save As under `corpus/hancom-repro/issue-677/hancom/` agree on the nine anchors per kind. The marker-to-body bbox height ratio is 0.759 in cells, nested table, text box and body (#410). Footnotes 1-6 are on page 1. Early split-row marker 7 is on page 2 and footnotes 7-9 are on page 4, where the row ends. On page 4, the final grid bottom is y=179.40 pt and the footnote separator is y=706.56 pt. Endnotes 1-9 are on page 5. Per-note positions and resave cache widths are recorded on #677 | `hwp-render/footnote.rs:collect_notes`, `hwp-render/layout.rs:layout_para_objects`, `layout_table`, `layout_box_para_iter` |
| B22 | Body anchors in the right column appeared at the left edge or a page late (#710) | The body renderer used the section's initial column definition for every paragraph. Cacheless lines used the full body width and advanced directly to a new page. Saved vertical resets exhausted the single active band | Apply the measured change from one column to an equal-width left-to-right newspaper pair at its explicit page break. Wrap cacheless body lines inside the active column and advance through the right column before opening a page. In saved body lines, retain column-relative horizontal positions and use the active count when a vertical reset advances a band. Since #881 a section also takes the measured region flow when it opens with a column definition, every definition has one to four equal-width left-to-right newspaper columns and none after the first carries a page break, and its paragraphs either all have saved lines or all lack them. Each definition opens a region at the page's remaining height, 1136 HU below the lowest line bottom across the preceding columns (a line without a saved record ends at its line box, before line spacing), explicit column breaks advance one column, and a return to one column starts below the taller side. Such a body may hold text, hyperlinks and click-here fields, standalone inline tables, and standalone sized inline pictures and HWPX charts without a caption or outer margins. The native line cache follows the same regions: a retained paragraph replays its definition, breaks and saved line starts before an edited line is measured, and a column-start flag on the first line after a definition or an explicit break marks that same boundary, so it counts once. Outside that scope, other definition changes, balanced or parallel layouts, explicit column breaks, nested lists, and columns containing other body controls keep their prior behavior. The one-to-two-column switch described in the rest of this rule keeps its own conditions. The switched body may hold pictures (#713) and, since #726, floating text boxes, shapes and equations that take the B20/B23 placement (`gso::b20_switch_object` with design row F2 decided once per paragraph; round 6 R6-1: they take no flow room). A switched section does not measure inline equations, so a text box whose text holds an unsized inline equation keeps the fallback. Since #730, floating tables are admitted too when they take B23 in both columns (horizontal COLUMN or PARA, vertical PARA; see B23), and only while every one of them fits the body or takes #738's measured continuation: any other switched-body table that crosses the body bottom keeps the whole section on the prior behavior (a second layout pass, Q9-2C-2/3). Any other body control keeps the section on the prior behavior. A column divider does not change B22 flow: it is a separate COLDEF / `colPr` attribute that leaves the gap and the column widths as they are, so a divider definition takes the switch too (#777). Since #780 the divider is painted in a text-only switched body: on every switched page, at the gap midpoint, from the body top to the bottom of the lowest line in either column (saved v_pos + line height; a cacheless line's descent), not to the body bottom. A switched body that holds any object keeps the line unpainted (unmeasured). Since #787 a text-only switched body also takes the switch in mid-page, with no page break: the two-column region opens 1136 HU below the bottom of the last one-column line (its top + saved line height), both columns start at that region top (a cacheless switched body flows from it as well), and the switched lines' saved v_pos count from it on the switch page and from the body top on later pages. The columns fill in order (left, right, then a new page), not balanced, and the last page is not balanced either. A switched line saved at the v_pos of the line before it opens the next column, as a lower v_pos does. The divider starts at the region top on the switch page. The rule needs a saved line above the switch: a mid-page switch after a cacheless paragraph or one with an unsized inline equation keeps the prior behavior (no measured line bottom). So does a mid-page switch whose switched body holds any control, or whose one-column part draws an object (table, picture, drawing, text box, equation, chart), which may end below its host line and move the region; #789 measures these. Since #789 a mid-page switch also takes a switched body that holds treat-as-char tables and equations, treat-as-char pictures, floating objects and pictures that take the B20/B23 placement, and footnotes anchored on a saved left-column line. An inline object rides its saved line: it is drawn at its own width from the line's left edge in its column (a table wider than the column runs across the gap, unclipped), the text after it moves down by the line's growth only, and an object whose line does not fit the column bottom moves with its line to the next column top. A B20/B23 float takes no flow room, as after a page-break switch. A top-and-bottom float keeps the fallback: Hancom moves the text of its column below the box (of both columns for a page-wide float), which the switched layout does not model. A footnote's note sits under its anchor's column (placement EACH_COLUMN) and the body renderer sets notes from the body left, so a footnote anchored in a right column keeps the fallback, and a left-column note is set at the column width. Inline objects and footnotes are admitted on saved lines only (a cacheless paragraph holding one keeps the fallback), an inline table whose cell holds a note or an unsized inline equation keeps the fallback, and so does a B20/B23 object whose own text holds a note. A paragraph that mixes a B20/B23 object with an inline object keeps the fallback (design row F2), as does a switched footnote in a section that also anchors a footnote in its one-column part. The footnote column follows the saved page/column start flags first, then the v_pos resets, as the body layout does. A page-break switch keeps its notes at the body width. An inline object anchored on a later saved line of its paragraph keeps the fallback (the probes anchored each on its paragraph's first line). Owner ruling 2026-12-09 (narrow): in the mid-page path, footnotes and B20/B23 objects are admitted only in a paragraph with a saved line cache whose lines cross no page or column boundary (no start flag and no v_pos reset after its first line), and a switched body holding a footnote needs every paragraph cached. Follow-ups, each keeping the fallback: B20 objects in a paragraph that crosses a saved page or column boundary, footnote column tracking across cacheless paragraphs, and footnotes on a later page of a multi-page cached paragraph. Inline objects take the same boundary-free paragraph rule, one per paragraph (as in every probe). The divider is painted over such a body as over a text-only one, and on a switched page that holds a note it runs to the body bottom. After a page-break switch inline tables, inline equations and footnotes stay unmeasured and keep the prior behavior | In both #710 probes the initial column count is 1, followed by a two-column definition with a 2268 HU gap at a page break. Both native resaves retain 20124 HU line widths, zero horizontal starts, and flag 0x00060000. K14 resets from 63950 to 300 HU between paragraphs. N4 resets from 64600 to 0 HU within a paragraph. Hancom puts both anchors on their original page in the right column. #780 divider probes (journal-template content, solid 0.12 mm `colLine`; Hancom PDF vector paths, 0.36 pt stroke at x 297.60, body top 107.72): (a) page-break switch, short body: p2 107.76 to 209.16 against a lowest line bottom of 10122 HU below the body top (208.94); (b) page-break switch over two pages: p2 107.76 to 760.92 (column bottoms 65102 and 65300 HU, max 760.72), p3 107.76 to 754.20 (64632 HU, 754.04); no line on the one-column page. Mid-page switch (c, the journal template; d, a longer body): the line starts at the switch point (487.56) on the switch page and at the body top after it, and ends at the lowest line again (c: p1 762.72, p2 504.60; d: p1 751.56, p2 759.36, p3 552.60). Every end sits 0.12 to 0.22 pt below the line bottom, within one PDF grid step plus half the stroke. #787 region-top probes (d's body, Hancom PDF and resaved HWPX, body top 107.76): the region top is the last one-column line's top + its line height + 1136 HU in all six: d (line 900 HU, spacing 404, space-after 100, switch space-before 150: 467.20 to 487.56), e (no divider: same text geometry, no line), f (line spacing 540, space-after 0, switch space-before 0: 487.56), g (switch near the page bottom: 713.56 + 20.36 = 733.92; one paragraph per column, the right one saved at the same v_pos 150, then page 2), h (previous paragraph removed, spacing 452: 452.68 to 473.04), i (previous line 1200 HU: 467.20 to 490.56) and j (switch paragraph in the 10 pt body style, saved v_pos 0: 487.56). Columns fill in order on every probe; continuation pages start both columns at the body top. #789 probes (local, one HWPX per case: 8 one-column lines, a mid-page switch with gap 2268, 4 lines, the anchor paragraph, 40 lines; Hancom PDF and Hancom-resaved HWPX; line tops from `pdftotext -bbox`, object boxes from fill-colour extents at 144 dpi; region top 286.94 in all): T1 inline table 113.4 x 56.7 pt: box 85.0 391.5 198.5 448.5 in the left column, its line grows and the lines below move by that growth, the overflow continues at the right column top. T4 inline table 300 pt wide: box 85.0 to 385.0 across the gap, right column text unchanged. D1 inline table 226.8 pt tall below 22 lines: moves with its line to the right column top (box 309.0 289.0 422.5 516.0). E1 inline equation and P1 inline captioned picture (box 85.0 391.5 141.5 448.5): in their line, the lines below move by its growth. T3 in-front table and P3 in-front captioned picture (COLUMN/PARA 10, 10): box from 95.0 398.5, every line as the text-only control. Top-and-bottom floats: T2, E2 and P2 push the anchor line and the lines after it below the box; D2 (226.8 pt table below 22 lines) moves its anchor paragraph to the right column top while the table goes to the next page's right column at the body top with no flow room; W1 (a page-relative picture 425 x 85 pt, authored as a float) spans both columns at 85.0 398.5 510.0 484.0, the left column text resumes below it and the right column skips the band from 368.9 to 502.94. Hancom resaves W1 as the same page-relative top-and-bottom float inside the two-column body, with no column definition change. ahwp on the resaved probes matches each admitted case's columns, line tops (within the 2 pt baseline offset of the substitute font) and object boxes (within 0.5 pt); the text after an inline object starts at the column left in ahwp and after the object in Hancom, as in a one-column body. Journal template variants (Hancom PDF divider paths): v0 as is: 487.56 to 762.72 and 107.76 to 504.60; v1 without the footnote: page 1 ends at 711.12, the lowest line; v2 without the table: 762.72; v3 with the footnote moved to the right column: the note at x 309.00 under that column, separator 309.00 to 450.84. The body bottom is 762.52, so the page 1 end of #780's probe c is the body bottom of a page holding a note, not a line bottom | `hwp-render/layout.rs:measured_two_column_switch`, `layout_document_pages`; `mid_page_switch_object`, `switched_body_is_measured_mid_page`, `switched_footnotes_stay_left` (#789); `hwp-render/gso.rs:b20_switch_object` (#726), `b20_switch_picture` (#789); `layout.rs:flowing_columns`, `unsupported_column_paragraph`, `hwp-render/lineseg.rs:ColumnPage` (#881) |
| B23 | **Floating text boxes, shapes, equations and tables** ignored their position relations and alignment: text boxes, shapes and equations sat at their raw offsets read as PAPER LEFT/TOP, and a floating table outside B14/B16 sat in the flow and pushed the following text (#633 part 2) | Only pictures went through the B20 decision; the HWPX shape IR had no placement | The same decision, `hwp-render` `gso::b20_plan`, and the same frames, alignment and offsets as B20 now apply to: HWP5 text boxes and text-free shapes (object-common attribute word, §4.3.9.1 table 70), HWPX shapes and text boxes with one shape and their own `hp:pos` (`ShapeGeom.placement`, new optional JSON field, read only), floating equations (wrap from the HWP5 attribute word or the HWPX start tag, since the equation placement does not carry it) and floating tables outside B14/B16 with zero outer margins and no caption (an HWP5 table from its object-common header, an HWPX table from `Table.placement`, whose wrap the reader takes from `hp:tbl@textWrap` since #802). All B20 conditions hold (IN_FRONT_OF_TEXT or BEHIND_TEXT, every code named, positive size, top-level body anchor in a one-column section, no other object after a B20 object in the paragraph). A bottom caption joins the aligned extent of a text box (R5-2); a captioned shape or equation aligned CENTER or BOTTOM against PAPER or PAGE keeps main. A table lays out at its origin without pagination and the flow cursor is restored after its notes are queued, so following text is not pushed (Q4, R5-1); a table whose grid, measured as it will be laid out (`b23_table_origin`, `measured_table_height`), would end below the anchor page's body bottom keeps main (Hancom clips it, Q9). Paint order stays main's for these kinds (not measured). The body-bottom gate reads the grid measured as it will be laid out (cells anchored), so a row that grows in measurement counts, and a B20 object before a table that fails it keeps main with it (F2). Known limit: the caption extent uses the stored box height, so a text box whose text overflows the box draws its caption lower than the aligned edge. An HWPX equation is placed only when its `hp:pos` names are all present and named for their axis (any XML attribute form: quotes, whitespace). **Phase B (#158)**: text boxes, shapes and floating tables in a table cell or a text box of a top-level body paragraph resolve PARA against that paragraph's anchor and the body column (round 4 G14, S4-S6; round 3 N1, N2); nested, B14/B16 do not apply, so a PARA L/T table is placed too. Cells of a treat-as-char table in mixed text keep main (not probed). Nested equations keep main (round 4 G13 did not isolate their ink). **#726**: #713's measured one-to-two switch also admits text boxes, shapes and equations that take this placement (`gso::b20_switch_object`, F2 once per paragraph): round 6 R6-1 measured that none of them takes flow room in two columns, and R6-2 that COLUMN resolves against the right column (309.0 + 10), as round 4 G16/G18. **#730**: left-column paragraphs after the switch get an anchor too, for the relations the left-column probe measured: horizontal COLUMN or PARA with vertical PARA (L2: COLUMN LEFT 10 at the left column's edge 85.0 + 10, PARA TOP 10 at the anchor paragraph top + 10). PAPER- and PAGE-relative objects in a left-column paragraph keep main (not probed). Floating tables are admitted after the switch: L1 measured IN_FRONT and BEHIND tables, text boxes and pictures anchored in the left column taking no flow room in either column (every line equal to the object-free control page C1), as R6-1 did in the right column. **Switched-section exception to B14/B16**: in the switched body, an IN_FRONT or BEHIND table in the B14/B16 configuration (vertical PARA TOP, horizontal COLUMN or PARA LEFT, non-negative offsets) takes B23, not B14/B16, in both columns, because L1/L2 and R6-1 measured exactly that configuration (PARA/COLUMN L/T 10,10, zero margins); one-column B14/B16 are unchanged. A switched-body table must take B23 in both columns (COLUMN or PARA horizontally, PARA vertically) and fit the body: Q9-2C-1 measured that a table crossing the body bottom still takes no flow room, but Hancom splits a left-column one, the rest on an extra textless page in the right column (Q9-2C-2), and moves a right-column one whole to the next page's right column (Q9-2C-3). **#738**: in a left-column paragraph a crossing 1x1 CELL-policy table without caption continues at the next page's right column, body top, keeping its horizontal offset from the column edge but not its vertical offset (D1: right column 309.0, piece 319.0 99.0; probe X1-X8: the right column even when the next page's left column is empty), whatever the wrap (D5). With room (body bottom minus the grid top) of at least 20.5 pt it splits, the first piece ending at the body bottom (D2: X2, X4, X7, X8, Q9-2C-2); with room of at most 10.4 pt it moves whole (X1, X3, X6). The piece waits in the page's paint layers for the next page (`PageLayers::carry`), and when no body text reaches that page a page holding only the piece is added at the section end (X3, X4, X6, X7, X8); when section endnotes overflow the last body page, the first endnote page is that next page. Cell and cell-paragraph rows, source ranges, and bookmark points follow both pieces (`SegmentRecorder::fork`, `absorb`, `attach_carried`). Paint-only attachments such as picture captions do not add source characters. A whole move keeps the fallback if the detached layout would extend below the continuation page's body bottom. The D2 check reads the fragment planner's cut, not the table's decoration. The pieces come from the CELL fragment planner run on scratch pages (`TableSplitCtx::detached`); text flow is unchanged (every probe line equals its control page). Not measured, so the section keeps the fallback: a room between 10.4 and 20.5 pt, a continuation taller than one column (D3; X8 measured 194 pt in one piece), a second continuation for the same next page (D4: X5 never emitted its second table), other table shapes, policies or a caption, footnotes or endnotes inside the table, a first piece that does not reach the body bottom, a right-column anchor (Q9-2C-3 moved it whole, but the room was not varied), and a plan the fragment planner does not cut into exactly two pieces. The fallback is a second pass (`layout_document_inner` lays out once more with scratch diagnostics, bounded by the caller's page and display-item budget; an exhausted scratch pass fails the bounded layout). The same fallback applies whenever an admitted switched-body table does not take B23 at placement: its paragraph lost the anchor at a page or column boundary (P16/P17, saved or cacheless) or F2 dropped it (for example a PAGE-relative object after the table in a left-column paragraph). Other controls after the switch keep the fallback too. Kept at main: linked text boxes, containers and HWP5 native groups (SC_CONTAINER), unmeasured chart configurations (see HWPX chart references below), OLE objects, multi-column sections, SQUARE/TOP_AND_BOTTOM/TIGHT/THROUGH | Hancom PDFs of the local probes `corpus/hancom-repro/issue-633/round4` (Q1-Q9: text boxes, shapes and equations at the picture positions; BEHIND tables do not push the flow) and `round5/round5.hwpx` (R5-1: T1a-T1c, an IN_FRONT table at PAGE or PARA leaves the next line one 20.4 pt step below the anchor, as BEHIND; T2a/T2b: a text box and a shape at the same box and flow; R5-2: T3a-T3c, a text box's bottom caption ends at the PAGE BOTTOM edge and centres with the box for CENTER) and `corpus/hancom-repro/issue-730/` (#730: `issue730.hwpx`, L1/L2 above, object boxes 95.0 264.0 208.5 321.0 for tables and text boxes and 95.0 264.0 151.75 321.0 for pictures, anchor top 255.14, every line in both columns equal to C1; `issue730q9b.hwpx`, Q9-2C: a left-column crossing table at 95.0 735.5 208.5 756.0 then 319.0 99.0 432.5 192.5 on a new textless page, a right-column one whole at 319.0 99.0 432.5 213.0 on the next page, text equal to the controls) and `round6/round6.hwpx` (#726, after a one-to-two switch, objects at COLUMN/PARA L/T 10,10 in the right column. R6-1: on S1-S8, IN_FRONT and BEHIND text boxes, shapes, equations and tables, the anchor and its six following lines keep the 20.52 pt pitch of the object-free control page C0, offset by the same 38.88 pt the title line and one spilled line explain. R6-2: every box starts at 319.0 = right column 309.0 + 10). Design table: `corpus/hancom-repro/issue-633/design-150.md` | `hwp-render/gso.rs:b20_plan`, `object_candidate`, `equation_wrap`; `hwp-render/layout.rs:b20_object_origin`, `b23_table_origin`, `b23_crossing_plan`, `place_b23_crossing`, `measured_table_height`, `flow_table_cell_anchor`, `layout_para_objects`; `hwpx/read/section.rs:collect_shape`, `object_pos_codes` |
| B24 | A **picture alone in a table-cell paragraph** of composed `.hwp` output was cached as a text line, so layout read the picture as overflowing its row (#888) | Nested-list synthesis (`fill_list`) gave every cell paragraph the font line (1000/1000/850 at 10 pt), with no object height | In a table cell, a paragraph that holds exactly one treat-as-char picture and nothing else (no text, line break, tab, caption or other object; outer margins 0; affect-line-spacing bit clear) and that synthesizes one line gets `line_height = text_height = picture height`, `baseline_gap` = 85% of it rounded half up, and keeps the font-based `line_spacing`; the cell cursor moves down by the added height. A picture no taller than the text line keeps the text line. Captions, text boxes and body paragraphs are unchanged. Rule #912 rounds the inner width from 13153 to 13152. Rule #933 adds the 300 HU of space-after once the picture line has its final height. Outer margins and the affect bit remain unmeasured | Hancom Save As `.hwp` of four ahwp-composed probes (`corpus/hancom-repro/issue-888/`, one 50 mm column; rows: picture + text, picture alone, text alone). 18 x 12 mm picture (3402 HU) at 160%: `(0, 3402, 3402, 2892, 600)`, text below at 4302; 24 mm (6803 HU) at 160%: `(0, 6803, 6803, 5783, 600)`, text at 7703; 6803 at 130%: spacing 300, text at 7403; 3402 at 130%: spacing 300, text at 4002. Text-only cells `(0, 1000, 1000, 850, 600 or 300)` in all four | `hwp-render/lineseg.rs:raise_inline_picture_line, inline_picture_line_height` (#888) |

| B25 | An **inline (treat-as-char) table's grid ignored its anchor paragraph's alignment**: a centred, right-aligned, justified or distributed anchor drew the grid at the column's left edge, so only the table's outer margin moved it (#890) | B18 placed the grid at the pen plus the left outer margin; the paragraph's margins and its alignment never reached the inline path | An inline table's grid is aligned over the **band** its anchor paragraph leaves. The band starts at the column start plus the paragraph's left margin plus the table's left outer margin, and is `container width - paragraph left margin - paragraph right margin - table left outer margin - table right outer margin` wide; the grid's left edge sits at the band start plus `(band - grid width) * f`, with `f` 0 for LEFT, JUSTIFY and DISTRIBUTE, 0.5 for CENTER and 1 for RIGHT. It holds in the body and in a table cell alike; a cell's paragraph carries no margin of its own, so the band there is the cell's inner width. The cell arm applies to every cell, wherever its table sits - a header, a footer, a note, a caption, a text box, another cell, or a column of a multi-column body - because the shift is computed against that box's own origin and inner width and moves no carrier: the outer table keeps the placement its own carrier already gave it. Probed were the body and a cell of a one-column body table; no test composes a cell in any other carrier, and that is the only shape in this rule that rests on the box's own geometry rather than a reading of its carrier. The grid width is the one that gets drawn (every row's cells, derived widths). These keep the previous position, as unmeasured: a carrier other than the body and a table cell (text box, header, footer, note, caption, container), a paragraph right margin, a paragraph left margin together with any outer margin, a negative paragraph left margin, which the paragraph's own text geometry clamps to zero, a paragraph left margin in a table cell, whose probe carried none, an outer margin on an inline table inside a cell, whose probe carried none either (the grid there still starts one left outer margin past the cell's content edge, added by `margin_dx` whatever the band rule returns), a first-line indent, a grid as wide as the band, DIVIDE alignment, a floating table (B14/B16/B23 decide its origin, and an HWP5 table without the treat-as-char attribute bit takes that path too), and a column of a multi-column body, switched or plain, where the band to fill would be the column and not the body (the call sites fail closed there). An anchor paragraph keeps its previous position unless it holds its table alone up to the invisible markers a save leaves there (a column definition, a section definition, a bookmark) and, in HWP5, the paragraph break `PARA_TEXT` ends every paragraph with (HWPX's `<hp:t>` stores none, so only a `.hwp` carries it): `inline_table_in_text` places the mixed shapes it accepts (#674), and this arm fails closed on text - whitespace on either side of the table counts as text - a second table, a picture, an equation or a drawing beside the table, and a table carrying a caption, which is drawn beside the object rectangle rather than inside the grid the band aligns | Hancom Office Hangul 12.30.0 (build 6589), two probes composed by this CLI with `compose` and read from screen at 5.43 px/mm to 0.1 mm (+-0.2 mm); the first probe was confirmed by a "Save As" `.hwp` reopened in Hancom. Both files are local only and never committed. 210 mm page, 20 mm margins (170 mm body): an 80 mm grid reads 19.9/65.0/110.0 mm for left/centre/right with no outer margin, 30.0/65.0/100.0 mm with 10 mm on each side, justify and distribute read like left (19.9, and 30.0 with the 10 mm margins), and a 10 mm paragraph left margin narrows the band to 30..190 mm (30.0/70.0/110.0). Nested in a 170 mm parent cell with a 5 mm padding (band 25..185 mm), a 60 mm grid reads 24.9/75.0/125.1 mm. All 16 readings agree with the rule within the reading's 0.2 mm. ahwp before: every body case drew the grid at the column start plus its outer margin (56.69 pt = 20.00 mm, 85.04 pt = 30.00 mm) whatever the alignment, and all three cell cases at 25.00 mm; after: 16/16 within 0.1 pt of the rule. `crates/hwp-cli/tests/inline_table_align.rs` pins the rule on `render --layout-json`, never on glyphs, and pins the unmeasured body shapes - among them a column of a switched two-column body, a column of a plain two-column section, a paragraph holding text beside its table, whitespace on either side of the table, a table carrying a side or top caption, a negative paragraph left margin, a cell paragraph carrying its own left margin and a cell's inner table carrying outer margins, - at their previous position, and pins a `.hwp` anchor at the rule's pen, the paragraph break being the one character a HWP5 save always leaves beside the table | `hwp-render/layout.rs:inline_table_band_shift`, `layout_para_objects` (#890); `hwp-cli/tests/inline_table_align.rs` |
| B26 | **Shape gradients** ran across the direction Hangul draws, and **rounded rectangles** had half of Hangul's corner radius (#879) | The renderer took `hc:gradation@angle` as the direction of the colours, and halved `hp:rect@ratio` twice | The angle is the direction of the line on which the first colour lies, through the stored centre. With the centre 0/0 that Hangul writes, angles 0 and 180 run from top to bottom and 90 and 270 from left to right; Hangul keeps the same values when it saves `.hwp`. An angle of 30 gives a band that fades to both sides, which ahwp draws one way only. The corner radius is `ratio` percent of the short side: 20 gives 6 mm on a 30 mm side and 50 gives semicircle ends. Cell and paragraph background gradients are not measured |

**Indent flags in synthesized HWP5 text lines (#910)**

Hangul reads bit 20 of the `PARA_LINE_SEG` flag word (offset 32, HWP 5.0 §4.3.4)
to decide which lines use the paragraph indent. For a positive indent, set
`0x0010_0000` on line 1 only. For a negative indent, set it on every line after
line 1. A one-line hanging paragraph therefore has no marked line. Zero indent
leaves all lines unmarked. Keep the other bits, the left margin in `col_start`
and the line box width in `seg_width` (B13). Apply this only when synthesizing
text lines, leaving retained records and fixed control caches alone.

Hangul 12.30.0 (build 6589), macOS 27.2.1, Save As HWP from cacheless HWPX.
The shape columns use twice HWPUNIT. The line columns use HWPUNIT.
A flag pair gives line 1 and all later lines, respectively.

| Context | Left / indent | Start | Width | Flags |
| --- | ---: | ---: | ---: | --- |
| Body | 0 / 0 | 0 | 48188 | `0x60000` / `0x60000` |
| Body | 5668 / -5670 | 2834 | 45354 | `0x60000` / `0x160000` |
| Body | 0 / 5670 | 0 | 48188 | `0x160000` / `0x60000` |
| Table cell | 5668 / -5670 | 2834 | 18822 | `0x60000` / `0x160000` |
| Table cell | 0 / 5670 | 0 | 21656 | `0x160000` / `0x60000` |

The paired saves for #668 and #910 also give the same two flag patterns at
`+4800` and `-4800`. Both lines start at 0 and have width 42520 in the body,
header, footer, footnote and table caption, and 41952 in the text box.
[Issue #910](https://github.com/STAIxBWLB/agent-hwp/issues/910) records the four
file hashes and the 258-file tally. The 70 clear continuation flags in hanging
body paragraphs all came from one earlier ahwp output. The synthesis rule is
shared across paragraph lists. Endnotes have measurements for first-line indent
only. Hanging indents in endnotes and both signs in shape captions and hidden comments remain unmeasured.

**Line box of header, footer and cell paragraphs (#912)**

In a synthesized cache, a header, footer or table-cell paragraph takes its line box from the
container width: the body width for a header or footer, and the cell width minus the left and right
cell margins for a cell. Round that width down to a multiple of 4 HWPUNIT, then subtract half of
each stored paragraph margin without rounding again. `col_start` is half the stored left margin. If
the result is under 1440, write `col_start` 0 and `seg_width` 1440. Text wraps at the same width.
`v_pos` starts at 0 in each list, and every paragraph, the first included, starts half its stored
space-before further down. Add half the preceding paragraph's stored space-after to that start.
The last space-after does not increase table height. Hangul 12.30 saved the three paragraphs of
both the header and footer in `s912-b.hwp` at 500, 2900 and 10100 HWPUNIT with stored spacing
1000 before and 600 after. Rendering a list with no saved lines uses the same margins and spacing
as synthesis (#950). Rendering a list with saved lines keeps its previous placement rules.

| Inner width | Left / right (HWPUNIT) | Start | Width |
| ---: | ---: | ---: | ---: |
| 7980 | 1001 / 600 | 1001 | 6379 |
| 7980 | 3000 / 3000 | 3000 | 1980 |
| 7980 | 3300 / 3200 | 3300 | 1480 |
| 7980 | 3300 / 3300 | 0 | 1440 |

Hangul 12.30.0, macOS 27.2.1, Save As HWP from three cacheless HWPX probes. The rule gives the
start and width of all 465 nested segments in them. [Issue
#912](https://github.com/STAIxBWLB/agent-hwp/issues/912) records the hashes and the measured
ranges. The limit 1440 is fitted: a result of 1380 falls back and 1480 does not. Headers and footers
in landscape, multi-column or gutter sections, captions, text boxes and notes are unmeasured and
keep their previous line boxes; those headers and footers take the body width of their page (see
"Page body: orientation and gutter"). Only retained native caches stay unchanged; when a conversion has no
body line caches, it recomputes the cells too, even if they carried their own cache. A header or
footer in the measured geometry that holds only some line caches keeps those before its first
paragraph without one, places the next paragraph below them, and recomputes the rest. This is ahwp's
choice to avoid overlapping lines; no file saved by Hangul was measured for it.

### Page body: orientation and gutter (#881)

PAGE_DEF (and `hp:pagePr`) keep the portrait extent of a landscape page and mark it with attr bit 0
(`landscape="NARROWLY"`). The drawn page swaps the two. The gutter of a page bound on the left lies
between the left margin and the body, in both orientations.

- body left = left margin + gutter
- body width = drawn paper width - left margin - gutter - right margin

Hangul 12.30.0, macOS, saved these line widths for 59528 x 84189 paper with 5669 side margins and a
2268 column gap (HWPUNIT):

| Page | Gutter | Columns | Saved line width |
| --- | ---: | ---: | ---: |
| Portrait | 5669 | 1 | 42520 |
| Portrait | 5669 | 2 | 20124 |
| Landscape | 0 | 2 | 35288 |
| Landscape | 5669 | 2 | 32456 |
| Landscape, extent stored already swapped | 0 | 2 | 22960, drawn as a portrait page |

In 88 of 93 single-column landscape sections of local genuine HWPX files with saved lines, the widest saved line equals the
rotated body width rounded down to 4 HWPUNIT, including 27 whose raw width is not a multiple of 4.
In the same files, 8 of 8 landscape headers store that width as `textWidth`. An HWP 5.0 header or footer
list stores the raw width, not rounded: 45921 for a 59528 page with 4252 and 7087 side margins and a 2268
gutter, and the exact difference in all 7 local genuine portrait files checked. A header
after a 5669 gutter gets the same body: Hangul 12.30.0, macOS, laid out a header without saved lines at 42520
on the portrait page above and at 67180 on the single-column landscape page (SHA-256 of the saved `.hwpx` files:
`6e36d7b64a1fb8a0da4a12c6907b99fcbc2001692c96a22404a69e55e08c679a` and
`4189a3b91e5df706d66c6b7eccc9782206694bf8d392b5622ecc602e15413ca3`). Facing-page and top binding were not
measured; ahwp gives their gutter no room.

A vertically merged cell that needs more height than the rows it covers makes the table taller by
the difference, added to its last row; merged cells are taken by their end row. In 113 tables saved
by Hangul where a merged cell needs more, 71 stored heights equal the rows plus that difference,
none equals the rows without it, and 42 match neither (issue #912). The saved cell heights do not
show which row grows; in a two-row probe Hangul 12.30.0 drew it in the last one. ahwp 2.8.0 already lacked this for long
text in a merged cell: the next body paragraph started beside the cell. The body flow
(`lineseg::table_height`) and the renderer (`measure_table_rows`) follow the same order.

**Spacing between table-cell paragraphs (#933)**

Add the previous paragraph's last line position, height, line spacing and space-after,
then add the next paragraph's space-before. Divide each stored HWP5 paragraph spacing
by two to get HWPUNIT. Apply B24 to a picture-only line before advancing. Retain saved
lines and use the same rule when resuming synthesis after them. The last paragraph's
space-after does not contribute to cell height.

In the Hangul 12.30 save `s912-a.hwp`, eight adjacent pairs in tables 10, 11, 14 and 15
follow this rule. In table 10 the first line starts at 500 and the second paragraph at
500 + 1000 + 600 + 300 + 500 = 2900. The middle paragraph's last line starts at 14100
and the final paragraph at 16500. With only space-after of 300 or 900 the second
paragraph starts at 1900 or 2500. With only space-before of 500 or 1200 the first two
starts are 500/2600 or 1200/4000. Table 1 measures 15000 + 1000 + 282 (cell margins)
= 16282. The inner widths 13153 and 10319 become 13152 and 10316 under #912.

**Height of an inline table without a saved line (#954)**

When Hangul lays out a paragraph that holds only an inline table and has no saved line:

- A row is as tall as the largest stored height of its single-row cells or as its text needs,
  whichever is more. A merged cell that stores or needs more than its rows give raises them by the
  difference; one that stores less changes nothing. A row where every cell is merged has no height of
  its own; the next section gives it.
- The object height is the sum of the rows plus the cell spacing, counted once per row plus one. The
  stored object height is ignored, whether it is smaller or larger.
- The line height is the object height plus the table's own top and bottom outer margins. A caption
  above or below adds its gap and its text, down to the bottom of its last line, to the line and not
  to the object. In two files saved by Hangul a 1700 table with an 850 gap and a bottom caption of two
  paragraphs, whose last line starts at 5100 and is 1000 high, stands on a line of 8650. Several lines were measured below the table only, so a caption above counts only when it is one line; one line measured the same above and below.

| Rows (stored / needed by text) | Stored object | Outer margins | Line |
| --- | ---: | ---: | ---: |
| 3000 / 1282, three rows | 5000 | 141 / 141 | 9282 |
| 3000 / 1282, three rows | 12000 | 141 / 141 | 9282 |
| 3000 / 1282, three rows | 9000 | 283 / 850 | 10133 |
| 500 / 1282, three rows | 1500 | 141 / 141 | 4128 |
| 1282, 1282, 6000; a cell over the first two needs 9282 | 8564 | 283 / 283 | 15848 |
| 1282, 6000, 1282; the first needs 36482 | 8564 | 283 / 283 | 44330 |

Hangul for Mac 12.30.0, 17 cacheless HWPX tables saved as HWPX.
[Issue #954](https://github.com/STAIxBWLB/agent-hwp/issues/954) lists all of them. Synthesis follows
the rule (`lineseg::uncached_inline_table_line_height`), also where the layout prepass sets the
positions. The 566 of C2 is the sum of the default outer margins, 283 + 283. ahwp still adds it for
tables that share their paragraph with other content, and in edits of `.hwp` files with saved
lines, which keep reading the stored object height. In a section with equal columns such an edit
measures a table it changed from the rows. One that only moved keeps the height of its saved line,
unless its rows need more; rows taller than the body have no measured height, as without a saved
line (#985). There an edit also keeps the columns when only a part of the paragraphs has saved lines; the
all-or-none rule of B22 is for the preview.

One part is ahwp's fallback, not a measured Hangul rule: the lines ahwp writes in a cell do not
include the height of an object there, so a table with a nested table, shape, equation or unmeasured
picture in a cell keeps its stored object height as a minimum. Captions at the side, nested
tables and tables taller than the page are unmeasured. Those captions add nothing, and a table
taller than the body keeps its stored object height.

**Rows that only merged cells size (#1011)**

A row where no single-row cell starts has no stored height of its own. Hangul starts it at 0 and
takes the merged cells by their end row: a merged cell that stores or needs more than its rows give
adds the difference to its last row. The row can end up lower than one line of text.

| Rows in mm; `-` where no single-row cell starts | Merged cells (first row, rows: mm) | Row borders in Hangul, mm | Object |
| --- | --- | --- | ---: |
| 20, -, 20 | (1, 2: 22), (2, 2: 22) | 20.0, 22.0, 41.9 | 11905 |
| 15, -, -, -, 15 | (1, 2: 17), (3, 3: 19), (2, 3: 6), (1, 3: 20), (4, 2: 16) | 15, 17, 20, 21, 36 | 10204 |

The borders were read by screen (+-0.2 mm) from cacheless HWPX files that ahwp composed and Hangul
12.30.0 for Mac laid out; the object is the sum of the rows by this rule. Two tables in files Hangul
saved agree with the same arithmetic: one of 27 rows, 15 of them without a single-row cell, stores
the object height 64082, and one of 12 rows stores 44849. The renderer (`measure_table_rows`) and the
synthesis of an inline table without a saved line follow the rule. Two choices of ahwp are not
measured: a row that no merged cell with a stored height covers keeps its fallback height, and the
renderer does not use the stored height of a merged cell whose rows all have their own in a table
that floats or has saved lines in its cells (#987).

ahwp applies the rule only to tables whose cells hold text or a picture alone in its paragraph. The
renderer and the synthesized line measure other content differently: a nested table, an equation, a
shape, a chart, a picture with a caption or beside other content, and text that ends in a forced
line break. In a table with any of them, every row without a single-row cell keeps its fallback
height in the preview, in the synthesized line and in the cell heights that `compose` stores. This is
a limit of ahwp, not something Hangul does (#1013).

The two also measure some text differently, in every table: lines closer than their height (line
spacing below 100 percent) and lines that mix font sizes. The rule applies to such tables, and the
synthesized line can still come out shorter than the drawn table (#987).

**T4 line fill and pagination (#643).**

The 16-entry report was regenerated as HWP and cacheless HWPX with HCR Batang and HCR Dotum. Both ahwp and Hancom rendered 10 lines in each of the 48 body paragraphs of 40 sentences, with all 480 normalized body lines matching in order. Both Hancom exports have 562 nonempty PDF extraction rows by the historical count, 20 pages including the TOC, and all 16 TOC entries on their listed pages. macOS Hancom Office opened both formats and both HWPX cache probes without repair or tamper warnings. Save As preserved all nine attributes of the 480 injected HWPX body segments. An 11-line control preserved all 528 text offsets and rendered line texts, while Hancom recomputed the vertical position of 508 segments and paginated to 22 pages (ahwp rendered 21). In 11 deduplicated local Hancom HWPX packages, all 1,515 saved segments had all nine attributes. All 974 arrays had strictly increasing text offsets starting at zero. The probe establishes cache consumption for body paragraphs on this sample.

**Authored inline table line spacing (#649).**

Clear the affect-line-spacing bit when creating report TOC tables, section strips or
DocumentSpec tables. The table remains inline and B11 uses the paragraph's font-based spacing
after it. Existing tables retain their saved flag.

The B11 corpus had the bit clear on all 315 HWP5 and 451 HWPX inline tables. A focused check of
seven local HWPX inline tables also found it clear. The separately saved
[public parity source pair](../../fixtures/pdf-parity/public/recipes/public-safety-rfp-p1.md)
has it set on both inline tables in each format, as HWP5 object attribute bit 2 and HWPX
`affectLSpacing="1"`. Its post-save edit affects only page number character shape.

The documented Mac table insertion and table properties expose `Treat as Character`. The route
that enabled the affect bit in the public pair remains unknown. [Create Table](https://help.hancom.com/hoffice_mac/ko_kr/hwp/table/table.htm) · [Table Properties](https://help.hancom.com/hoffice_mac/webhelp/9.0/ko_kr/hwp/table/tableattribute/table(general).htm)

**G1 body spacing evidence (#540, 2026-11-14):** Hancom Office Hangul 12.30.0 build 6544,
macOS 27.2.1. Agent-performed desktop interaction at the owner's instruction, not person-run.
The owner-authored ASCII class D `hancom-spacing.hwp` stays local, SHA-256
`402bf4896b36655b9de83fa5ce23d030c2a5c2b99f2ca1c57979b81b274efd6b`.
Entering 10 pt stores 2000; stored 600 displays as 3 pt. Every measured paragraph has one line,
`line_height=1000`, `line_spacing=600`, `flags=0x60000`.

| Paragraph | Raw top/bottom | Hancom v_pos | ahwp 2.0.0 v_pos |
|---|---|---|---|
| S1 section start | 2000/1000 | 1000 | 0 |
| S2 | 0/0 | 3100 | 2600 |
| S3 | 4000/2000 | 6700 | 8200 |
| S4 | 4000/2000 | 11300 | 15800 |
| S5 after explicit break | 2400/0 | 1200 | 2400 |
| S6 | 0/600 | 2800 | 4000 |

Without a floating host, the section's first line starts at `top_raw/2`; explicit breaks also keep it. The next paragraph starts at
`prev_v_pos + line_height + line_spacing + prev_bottom_raw/2 + top_raw/2`.
Native changed paragraphs and body-flow seeds use the same conversion: the G3 predecessor at
4412 plus line advance 1600 and raw bottom 600/2 yields 6312; explicit-break raw top 2400
yields 1200 (#584). Retained source caches are not normalized or rewritten.
Tests reproduce this bounded body rule without a fixture or host font, including the floating
anchor path with no floating object in the first paragraph. The separate #570 receipt below
confirms omission of space-before for a paragraph-anchored floating table host. No golden repin
or Hancom open of newly edited output is implied.

**Paragraph-anchored floating table host (#570, 2026-11-14):**
[Hangul-saved evidence](https://github.com/STAIxBWLB/agent-hwp/issues/570#issuecomment-6872394010)
from Hangul 12.30.0 on macOS, agent-performed through desktop use, not person-run.
The section-first host line has `v_pos=4412` (table height 3846 plus outer margins 283 + 283)
for both raw `spacing_top=2400` and `0`: no space-before is added. The next paragraph is at
6312 in both. A 70-row variant also keeps the same host position (26206) for both top values.

- `hancom-host-top2400-small.hwp`: SHA-256 `25c6fe067a46b150b5acbd78153d435d334e9c564c1d15f2e3050a1a3a9cbe5a`
- `hancom-host-top0-small.hwp`: SHA-256 `7200b90f04e3e3883677f92c5455c01d505927a155557cc1623745fddaad313d`

This establishes only omission of space-before for a floating table anchored to the paragraph.
Where the host line sits relative to the table depends on wrap mode and is outside #570.
The code's exclusions for pictures, GSO and unknown placement are conservative; this receipt
makes no measured claim about those kinds.

**Native floating-host reflow (#590, 2026-11-14):**
The [saved-byte receipt](https://github.com/STAIxBWLB/agent-hwp/issues/590) uses owner-authored
class D files and agent-operated Hangul 12.30.0 (6544). After a preceding line is added, the
150-row floating-table host moves from 3800 to 5400 (previous paragraph 3500 + line advance
1600 + raw bottom 600/2), retaining `seg_width=0`. A floating table's whole height must not
reset that host to page top or become its body advance.

The [source-preservation ruling](https://github.com/STAIxBWLB/agent-hwp/issues/590#issuecomment-6877345745)
keeps unchanged same-position successor caches at their source offsets translated by the host's
movement. A page/column-start flag, a non-increasing source line position (including a later line
inside a paragraph), or a translated line bottom outside the body ends that run before the whole
paragraph; ordinary synthesis resumes from the pending cursor. The host itself can be matched by
source identity and unchanged content after insertion/deletion changes its index. Its successor
offset comes from that source index; shifted successors still use ordinary synthesis, and the
#585 verbatim-keep rule remains same-position-only.
A changed/new successor instead starts at the source successor offset when available, otherwise
at the host's own line advance and paragraph spacing, then uses ordinary synthesis. This is
bounded preservation for an unchanged, source zero-width floating-table host; it is not a
floating-pagination formula. Height-neutral edits retain the existing verbatim-cache path.

**Unresolved:** a moved table can change its page split. The 150-row source host-to-successor
interval is 612, but Hangul's re-save makes it 294. A 70-row table that fits on one page instead
has interval 26252 (host 3800, successor 30052). Preserving the source interval 612 therefore
does not reproduce the re-save interval 294; Hangul recomputes it on opening. Neither number is
a synthesis rule. The [reviewer Hancom re-check](https://github.com/STAIxBWLB/agent-hwp/pull/591#issuecomment-6878308763)
at the fixing head found the host matching Hangul exactly (5400, 5700 and 1900 after a grown
line, an inserted and a deleted paragraph). Hangul placed the first successor where the table
ends on its last page (5694, 5694, 1848), whatever the host position.

**Lessons for layer B:**

- The true cause of black bars (B1) was **the default value of a single UINT32 field**. Our renderer
  and pyhwp leniently read shade_color=0 as "no shading"; only Hancom draws an opaque black
  highlight. The specification carries no warning that 0 means opaque, so it looks harmless statically.
- The meaning of bit31 (B3/B4) is documented only as "line layout cache consistency", while its
  **second meaning as the last-paragraph-of-a-list marker** emerged only from measuring genuine
  다문단.hwp. With single-paragraph samples the two interpretations are indistinguishable (one
  paragraph is also the last), so we passed by luck: **insufficient sample diversity produces static
  misjudgment**.
- B3 is the only rule that was **adopted and then reverted**. Static reasoning ("genuine files always
  have bit31=1, so always SET it") caused black bars in Hancom and was rolled back. Only Hancom
  decides whether a rule is true.

---

### Floating picture settings (#705)

The same six floating SQUARE pictures were saved as HWP and HWPX by Hancom Office. Both
position relations were PARA. In the HWP5 object-common payload after the four-byte control
ID, the attribute word at +0 carries affectLSpacing in bit 2, flowWithText in bit 13 and
allowOverlap in bit 14. HoldAnchorAndSO is the byte at +36 after the instance ID, observed
only as 0 and 1. Left, right, top and bottom outer margins are unsigned little-endian 16-bit
values at +24, +26, +28 and +30. The margin-only probe held 283, 567, 850 and 1134 HU.
The local evidence table records the matched IDs, sizes and SHA-256 digests.

Both formats read and write these settings as the optional `placement.picture_settings`
group for paragraph-relative floating SQUARE pictures and the five #880 combinations below. An incomplete or unknown HWPX group
leaves the B20 placement intact and omits the group. A short HWP5 header or a +36 byte outside
0 and 1 also leaves the group missing. Missing settings preserve an existing native HWP5
header and use the historical writer defaults when a header is synthesized. JSON created
before this change keeps that behavior. `new --from` rejects settings outside the measured
placement and refuses edits that a raw copied container or an incompatible header cannot
write. Readers used by `cat` and `render` do not run those authoring checks.

One picture saved by Hangul with each relation and wrap (gt880 set, #880) extends the group to five
more combinations: PARA/PARA with TOP_AND_BOTTOM, and PAPER/PAPER and PAGE/PAGE with BEHIND_TEXT or
IN_FRONT_OF_TEXT. Hangul stored every one with flowWithText 1, allowOverlap 0, TOP/LEFT
alignment and zero margins; the HWP attribute words were 0x042A2310, 0x044A2000, 0x046A2000,
0x044A2108 and 0x046A2108. Other genuine files hold flowWithText 0 with allowOverlap 1, and one
HWPX file holds 1 with 1. Compose writes only the first two pairs. In the paragraph-relative files
of the set the picture control comes before the paragraph text, and compose does the same. Hangul
12.30.0 drew a composed SQUARE picture beside the last line when its control came after the text,
and beside the first line when it came before.

The saved lines of these files and of two re-saved probes in `corpus/hancom-repro/`
(`issue-633-round4/wrap2`, `issue-705`) give the line rules the renderer follows (#989). Lines are
1000 high with 600 spacing, and all values are HWPUNIT:

- SQUARE at the left edge of a 42520 column, 18000 wide: every line whose box overlaps the picture's box starts
  at 18000 and is 24520 wide, in the picture's paragraph (tops 0, 1600, 3200, 4800) and in the next
  one (6700, 8300). The first line past the picture (9900) has the full width again.
- TOP_AND_BOTTOM at the top of its paragraph, 9000 high: the paragraph's lines start at 9000. A
  following paragraph that would overlap the picture starts at exactly its lower edge, and the
  space before the paragraph is absorbed.
- SQUARE away from both edges of the column: Hangul puts text on both sides. The renderer does not
  when it lays the lines out itself. Hangul saves such a line as two parts with one vertical position:
  in `wrap2` one part starts at 0 and is 2000 wide, the other starts at 7670 and is 34850 wide. The
  renderer draws saved parts side by side when the second starts at or after the end of the first.
- TOP_AND_BOTTOM with a negative vertical offset and its control inside the text
  (`issue-633-wrapcode5`, `issue-696`): Hangul pushed no line, and the renderer pushes none.

No file shows the effect of the outer margins on the lines, of a caption, of indents and paragraph
margins beside a picture, or of a paragraph that crosses the page or moves whole (#1027). The
renderer widens the picture's box by the outer margins. Synthesized native line caches ignore the
wrapping in every case.

When the renderer lays text around a picture: the wrap is SQUARE or TOP_AND_BOTTOM; the picture is
the only laid object (picture, table, shape, chart, equation) of its paragraph, comes before the
paragraph's text and has neither a caption nor a rotation; its vertical relation is PARA with an
offset of 0 or more, and its horizontal relation is COLUMN or PARA; the body has one column; and,
where the renderer breaks the lines itself, a SQUARE picture touches the left or right edge of the
column. Saved lines beside a SQUARE picture need no such edge. A picture that misses one of these,
or whose paragraph crosses the page or moves whole, keeps the older placement of rule B20.

Hangul compares a line's box with the picture's box. The renderer also counts the part of the
letters below their baseline, a quarter of the letter size, so that it never draws a picture over
them. A picture that starts just below a line's box, by less than that part, therefore narrows or
pushes a line that Hangul may leave alone. The renderer counts everything the
letters paint (slant, stroke, shadow, relief, character offset), above and below the picture as well
as at its sides, not only their advance. When a line beside a SQUARE picture would start with a piece
wider than the room there (the list marker, or letters that no break may separate), the first line
that meets the picture and every line after it start below the picture; lines above the picture stay
where they are. Letters that no break may separate and that fit a line but not the rest of it move to
the next line together. The objects of a paragraph keep their distance from its first line when a
picture of an earlier paragraph moves that line down on its page.

Saved lines beside or below a picture are drawn where they are saved; when a line above them grew,
they and the picture move down by the same distance. A later paragraph starts below the picture all
the same when the picture would cover its saved lines, when it holds a column definition, or when it
holds an object that takes space in the flow (a floating table that rule B23 places on the page takes
none). The picture itself can also move, above the saved line
of its paragraph, when the lines show that it pushed them: the first line lies below the end of the
previous saved line by the height of the picture, plus less than the paragraph spacing and one more
line. Without that proof the picture starts at its line, as before. This test is the renderer's own
reading of saved files, not a rule taken from Hangul.

Hangul 12.30.0 on macOS (2026-12-28, #880) treats a picture in a header or footer differently:

- Both PAPER and PAGE offsets start at the corner of the header or footer box. With left 15, right 25,
  gutter 8, top 12, header 18, bottom 10 and footer 22 mm, a zero offset landed at (23.3, 12.2) mm in
  the header and (23.3, 265.0) mm in the footer: left margin plus gutter, then the top margin, or the
  paper height less the bottom margin and the footer height. The gt880-header and gt880-footer pairs
  are Hangul's own saves. A negative offset is honoured and saved as an unsigned 32-bit number; a
  signed `-` value in HWPX is read as 0.
- From the bottom, Hangul paints the body's BEHIND_TEXT pictures, the header's pictures, the footer's
  pictures, paragraph backgrounds, text, and the body's IN_FRONT_OF_TEXT pictures. `z_order` decides
  only among pictures of the same body, header or footer. Text in the body, header and footer covers a
  header or footer picture even when that picture is stored as IN_FRONT_OF_TEXT. The renderer keeps
  another order on a page where a continued BEHIND_TEXT table or the caption of such a picture draws
  (rule B20).
- Compose writes and the renderer places PAPER and PAGE pictures by these rules. One difference
  may remain: header and footer text is drawn after an IN_FRONT_OF_TEXT body picture, and Hangul's
  order for that pair is not measured (#1024).
- HWP5 stores the header or footer box size in its LIST_HEADER. Compose fills it from the page
  settings, and an edit of a document compose wrote treats the filled and the empty form as the same.

Other relations, wrap modes, header variants and layout effects are unmeasured. Layout never
reads the group. See [the format index](19-hwp5-spec-supplement.md).


## C. Table layout consistency

| # | Symptom | Cause | Fix | Ground truth | File:function (commit) |
|---|---|---|---|---|---|
| C1 | Body text after a table overlaps it and is "corrupt" | The v_pos of the paragraph anchoring a table advanced only by `line_advance` (1600, one line), so the following body text overlapped the table | For paragraphs containing a table, correct to `v_pos = entry value + Σ table heights` | Genuine 첫째문단.hwp: in body + table (3x7) + body, the table advance is 4412 | `hwp-render/lineseg.rs:88` (0e2d568) |
| C2 | Table height constant | `table height = Σ_rows max(top margin + line block + bottom margin) + **566**` (TABLE_BLOCK_PADDING, 2.0mm), where `line block = last cell lineseg.v_pos + line_height` | Implement the table_height formula | 3x7: 3×(141+1000+141)+566 = **4412 exactly**; work_report 1x2 (two-line cell) = 6048 also matches, cross-validating on two samples | `hwp-render/lineseg.rs:194 table_height` (0e2d568) |
| C3 | Empty table cell corruption | Same axis as A6/A7: empty cell nparas=0 or zero char_shape runs | Guarantee one paragraph and one char_shape run per cell | All 60 empty cells in genuine files have nchars=1 | `hwp-convert/from_markdown.rs` (f64165f) |

**Lesson for layer C:** 566 (2.0mm cell block padding) is an **empirical constant absent from the
specification**, adopted only because it matched **exactly and simultaneously** on two ground-truth
files (첫째문단 3x7 = 4412 and work_report 1x2 = 6048). With a single sample it is indistinguishable
from coincidence; cross-measurement is the only way to fix such a constant. (Limitation: it assumes
base 1000 with 160% line spacing, so a different cell font size may make it inaccurate. The current
writer always uses body 1000, so it is safe.)

### HWP5 verification of a partially specified table size (#916)

When a table has no native common data and either dimension is nonpositive,
`edit --verify` expects the HWP5 writer's cell-grid totals for **both** dimensions.
A different width or height still fails verification. A positive pair is compared
exactly, and an existing native payload never triggers this fallback. This changes
only the comparison. HWP5 output bytes and HWPX verification are unchanged.

On 2026-12-23, Hangul 12.30.0 on macOS 27.2.1 saved three cacheless HWPX probes
with a 2 × 2 grid as HWP. Stored sizes of 42520 × 0 and 30000 × 0 both became
42520 × 3400 HWPUNIT (SHA-256 prefixes `c49353f44a6a` and `d1ed84c2e992`).
The 30000 × 5000 control also became 42520 × 3400 (`451a757c52a5`). The writer
continues to preserve fully positive sizes by design.

### Render-only cacheless CELL breaks (#689)

In the local #677 `cell-notes` probe, Hancom exports the 63 labelled lines and both note anchors
once each across pages 2–4 from both cacheless HWPX and native HWP. The HWPX resave records
1000 HU line height, 600 HU line spacing and 2050 HU between successive paragraphs. The
2050 HU is the 1600 HU line advance plus 300 HU before and 150 HU after each paragraph.
Page runs restart at 300 HU in the cell. The two Hancom PDFs agree on the line ranges,
01–29, 30–60, and 61–63. This establishes cell paragraph advance for the measured case.

For the floating over-height CELL table with one top-aligned cell, single-line paragraphs
and optional note anchors, use those paragraph spacing fields in the render-only line geometry
fed to the CELL fragment planner. Saved caches and the typed diagnostics outside the measured
scope retain their existing behavior. The projected fragment keeps its first paragraph's
before-space both in page fitting and in the painted origin. A note marker is included in
the width check before accepting a single-line projection. Outline, numbered and bulleted
paragraphs keep the existing diagnostics because the projection does not reserve list-marker
width.

In the ahwp probe, retaining the 300 HU start space shifts the first label on each
cacheless fragment down by 3 pt. The break lines remain 30 and 62 in both ahwp inputs
(cacheless HWPX and cached native HWP), compared with 29 and 60 in Hancom. The residual
difference is in page packing. For example, at the top of page 3 ahwp fits lines
against the remaining body height and draws the fragment border down to about 750 pt
from the page top, while Hancom closes the fragment at about 733 pt. The probe does
not establish Hancom's criterion for ending the fragment there.

### Cell margin overrides (#878)

Hangul uses a cell's stored margins only when HWPX `hp:tc@hasMargin` is 1 or the HWP5 cell
`LIST_HEADER` attribute has bit 16 set (`0x00010000`). The model keeps this bit in
`Cell::list_attr`. A clear flag selects the table's inner margins even if the stored cell
numbers differ. Compare the four rounded HWPUNIT values with the table defaults when
authoring a new cell. Preserve the flag and raw numbers when reading and rewriting.

The preview and `cat --format json` use the same resolved values. A flagged zero is explicit
and a flagged `0xffff` inherits that side. A table's own four values follow one rule as well
(#893): a stated zero is a zero, and only a `0xffff` side inherits `DEFAULT_CELL_MARGINS`. An
all-zero table used to mean "no margins stated" and took the defaults instead. Every producer
that means the defaults now writes them into the table, so the readers carry no second
convention. Native line-cache synthesis uses the same resolved values (#1022, below).

**Evidence.** In Hangul 12.30.0 build 6589 on macOS 27.2.1, a 3 x 2 grid had a cell spanning
two rows. With the cell margins held at 2835/510/1417/141 (left/right/top/bottom), changing
only the HWPX flag from 0 to 1 moved its text right and down. A conversion that lost the
flag displayed the default position. Hangul saved the enabled file in both formats. Only
that cell had `hasMargin="1"` and `0x00010020`. The other four had `hasMargin="0"` and
`0x00000020`, with the same 510/510/141/141 as the table. All five were vertically centered.
The initial flag was edited in XML before opening and saving in Hangul. The experiment did
not measure the cell properties dialog or a zero override.

- HWPX SHA-256 `adeedda7fc61f25a53c061b2f26f4a51e99019bb8a3eb45d6cac8f78685cdc9c`
- HWP5 SHA-256 `fca152cae29b87102bf8b7f64e77224ad578252364b3c8297cec6827e7413ccd`

### HWPX tables that state no inner margins (#914)

Hangul reads a table without `hp:inMargin` as 510/510/141/141 (left/right/top/bottom). The value
is a default, not a copy of the cells' margins, and unflagged cells are laid out with it. A stated
zero stays zero. The reader does the same. It also keeps the default for a side of `hp:inMargin`
that is missing or is not a valid number; no saved file with such a side has been seen.

An unflagged cell without `hp:cellMargin` gets the table's margins as its stored numbers. No file
without `hp:cellMargin` was measured: this follows from the line widths below.
A flagged cell without `hp:cellMargin` is not measured and still reads as zero.

The HWP 3.0 reader parses no margins in a table header. Its tables and cells state the same
defaults until a genuine sample shows the stored ones (#683).

**Evidence.** Hangul 12.30.0 on macOS 27.2.1, HCR Batang, opened three `.hwpx` files without line
caches whose cells are 21260 wide and have `hasMargin="0"`, and saved a copy of each:

| `hp:inMargin` in the source | `hp:cellMargin` | Saved `hp:inMargin` | Line width |
|---|---|---|---|
| absent | 510/510/141/141 | 510/510/141/141 | 20240 |
| absent | 1200/800/300/400 | 510/510/141/141 | 20240 |
| 0/0/0/0 | 510/510/141/141 | 0/0/0/0 | 21260 |

The `.hwp` copy of the first row stores the same four values in its TABLE record. Hangul for
Windows was not checked. SHA-256 of the saved files:

- first row `.hwpx` `041907c936cb1dcf28c7fd57a590da4c1e58f455d15925bca89731c70ecc0aaf`
- first row `.hwp` `4b5c8ee41528d940620e1aa986dbb187e90246ece1bbbfb9727463967ee56586`
- second row `.hwpx` `82c62548261377f47e98daa29a5b41ee196992f7a443486faa0afd8d7762ab2f`
- third row `.hwpx` `030119dd40650fb6ab6e7e3eea7b84dc2ccc3e7a6971ee3912152bae33339908`

### Dashed and dotted HWPX table borders (#892)

On the left, right, top and bottom edges of `hh:borderFill`, Hangul draws `DOT` as dashes
(HWP5 code 2) and `DASH` as dots (code 3). Apply this pairing on both read and write.
An HWPX rewrite preserves the names. Diagonals and other line properties need separate evidence.

Hangul 12.30.0 build 6589 on macOS 27.2.1 saved the two directions below. The neighboring
right and left edges were 0.2 mm wide (HWP5 width index 3) in both pairs. Each SHA-256
identifies the local file saved by Hangul.

- HWP5 code 3 became HWPX `DASH`.
  `04cb899feabcda64e61ed6e8f31cf68d56b23a7148b6c6c695d25a292f5a7ce3`
- HWPX `DOT` became HWP5 `BORDER_FILL` code 2.
  `108525894e39d8580efaf84e862eb52443c7219d86e2a5a88152ec76b1e4f76a`

Two 0.4 mm bottom borders shown side by side confirmed the appearance.
Hangul for Windows remains unverified.

### Native-cache cell margins and widths (#540 G2, #576, #1022)

Native line-cache synthesis takes the margins of a cell from `Table::cell_margins`, as the preview
does (#878): the table's inner margins where the own-margin flag is clear, whatever the cell stores,
and the cell's own where it is set, zero included, with `0xffff` inheriting that side. `fill_nested`
subtracts the left and right margins from the cell width; `table_height` adds the top and bottom
ones. The width of a cell is the larger of the stored one and the sum of its columns, a column being
as wide as its widest single-column cell. A merged cell over a column without such a cell keeps its
stored width. Raw IR margins and widths remain unchanged for identity serialization.

**Evidence (#1022, aggregates only).** Width of the first saved line of each cell in 485 `.hwpx`
files that Hangul saved, some of them versions of one document, within 8 HWPUNIT and with the
paragraph margins taken off. Cells whose first paragraph has an indent, and cells that fit both
readings, are left out. The cells under "Neither" are unexplained.

| Cells | Follows the rule | Follows the other reading | Neither |
|---|---|---|---|
| Flag clear, left/right margins differ from the table's | 114,938, the table's margins | 632, the cell's | 6,808 |
| Flag set, left/right margins differ from the table's | 105,515, the cell's margins | 0, the table's | 2,856 |
| One column, stored narrower than the column | 412, the column width | 3, the stored width | 282 |
| Merged, stored narrower than its columns | 141, their sum | 0, the stored width | 1 |
| Merged, stored wider than its columns | 15, the stored width | 0, their sum | 0 |

- Most of the 632 cells store margins a few HWPUNIT from the table's (138 or 140 against 141), so
  they hardly tell the readings apart. Where the two sums differ by more than 16 HWPUNIT, no cell
  follows its own margins in the 413 files whose ZIP package is as Hangul wrote it (116,564 follow
  the table's). The 829 paragraphs that do, in 10 files, are all among the 72 files whose package
  holds entries of another ZIP writer, so a later edit may have changed the flag or the margins and
  kept the old lines. This count takes every paragraph of a cell and leaves paragraph margins on.
- All-zero margins follow the flag too: 2,828 cells with the flag set keep zero, and 5,514 with it
  clear take the table's margins.
- Top and bottom margins show only in the stored cell height, which is not always the height of the
  row. With the flag clear, 27,940 cells are exactly as tall as their lines and the table's margins,
  and 1,573 as their lines and their own. With the flag set the heights are mixed: 7,968 fit the
  cell's margins and 9,913 the table's. The flagged reading rests on the experiment of #878, where
  the top margin moved the text down.
- Where the widest row and the sum of the column widths differ, the lines of 416 cells fit the
  unscaled columns. Three merged cells fit the scaled widths, which are also the widths they store.
  The preview still scales the columns, up or down, by the ratio of the two.

**Sentinel evidence and limits (#540 G2, #576):** horizontal inheritance is evidenced. Vertical inheritance uses the
same per-side rule by inference: only the absence of a 65535 term is evidenced by saved table
heights. Those heights do not distinguish table-default vertical margins from zero. No
single-side sentinel was observed; synthetic cases check the per-side implementation contract,
not additional Hangul behavior. No new Hancom-acceptance claim is made.

**Class D default table:** owner-authored ASCII, agent-performed desktop interaction at the
owner's instruction, not person-run; Hangul 12.30.0 build 6544, macOS 27.2.1 (#540 G2).
The table and every cell store `[510, 510, 141, 141]`, copied values rather than sentinels.
The native cache width is `13984 - 510 - 510 = 12964`, with `col_start=0`. All nine HWPX cells
have `hasMargin="0"` but still store those copied margins. No sentinel was seen in these saves.

- HWP5 SHA-256: `accc245aaa341ed9a3d557a50ce41cd84ad55dba999692327a01e58ebae79dcb`
- HWPX SHA-256: `a2ab8896a10173b635c46e78e3504e27fabd69745e9c6f581e9d30c479a49f5f`

**Class C public-corpus aggregates only:** 25 documents (18 HWP, 7 HWPX). Sentinels occur in
2 of 5009 HWP cells, in one table with all four sides set; 0 of 321 HWPX cells have them.
Both measurable sentinel cells support the table-default horizontal reading. The one table's
stored height has no 65535 term, but does not establish its vertical margin value. All-zero
arrays occur in 147 HWP cells; 4 of 4 measurable zero-margin cells support explicit zero despite
nonzero table defaults (their flags were not recorded; see the #1022 counts above). No public-document names, sources or hashes are recorded here.

---

## D. Drawing objects: the ring diagram on page 6 of annual_report

The longest and hardest investigation. Cover and infographic shapes that failed to render in bulk,
but only in Hancom, were isolated over eight rounds using the user's ground truth (테스트2.hwpx,
도형정답지2.hwpx) plus injection and placement diagnosis.

| # | Symptom | Cause | Fix | Ground truth | File:function (commit) |
|---|---|---|---|---|---|
| D1 | **Blank cover page** (many shapes not rendered) | Elements Hancom requires were missing entirely from `<hp:rect>` and friends: `hc:pt0` to `pt3` (the four outline corners), `hc:fillBrush`, `hp:shadow`, pos flowWithText/allowOverlap, textWrap | Emit the four bbox corners pt0 to pt3 for Rect/Ellipse/Arc, always emit fillBrush, emit shadow NONE, `textWrap=IN_FRONT_OF_TEXT`, and flowWithText=0 / allowOverlap=1 for floating shapes | Byte comparison against ground truth 테스트2.hwpx (the only remaining differences were linesegarray, recomputed, and shapeComment, a comment). **Our renderer and pyhwp are fine with document order plus bbox, so this is Hancom-specific** | `hwpx/write/section.rs:661 write_shape_element` (99d6b87) |
| D2 | Text box text is misplaced | Shape text paragraphs lacked `<hp:linesegarray>` (convert defaults to preserve_linesegs=false) | Force `preserve_linesegs=true` on the write_paragraph call inside write_draw_text (shape text only) | Measured on genuine files: Hancom recomputes when a text-box paragraph has no lineseg | `hwpx/write/section.rs:591 write_draw_text` (0e397de) |
| D3 | **Nearly blank cover page** (143 shapes) | The original gso z-orders were all unique (1 to 143), but parse_gso_header read only up to offset 16 and write_shape_element hardcoded `zOrder="0"`, so every shape had z=0. Hancom draws equal z in undefined order, letting cover shapes hide the content | Read z-order (offset 20) in parse_gso_header and emit the real value | work_report, structurally identical and rendering each shape, differed only in z-order | `hwpx/write/section.rs:parse_gso_header` (241f8d3) |
| D4 | Fifteen ellipse/arc rings not rendered | We put pt0 to pt3 (rectangle corners) on ellipses and arcs, but Hancom defines them by **center and axes**. SC_ARC (0x51) was excluded as "not v1" by gso.rs, dropping all four arcs entirely | Ellipse uses `center/ax1/ax2/start-end`, arc uses `center/ax1/ax2`, and pt0 to pt3 are Rect-only. Added SC_ARC (0x51) parsing (BYTE kind + center + ax1 + ax2, 25B) | Ground truth 도형정답지2.hwpx. ★ Side benefit: annual hwp→hwpx **DROP went from 80+ to 0** | `hwpx/write/section.rs`, `hwp-convert/gso.rs:280` (43948ff) |
| D5 | Ellipse rings still not rendered | The only remaining difference was `curSz`. Genuine ellipses and arcs carry `<hp:curSz width="0" height="0"/>` (the "not pre-sized" marker) while we emitted (w,h) | Ellipse and arc use curSz=(0,0); rectangles and others keep (w,h) | Value comparison against 도형정답지2 (center, axes, start-end and fillBrush already matched) | `hwpx/write/section.rs:704` (73910e8) |
| D6 | Donuts and the center circle not rendered (only arcs visible) | The change in an earlier round to "emit #FFFFFF even for no fill" turned the **large unfilled guide circles into opaque white discs** that covered the donuts behind them | Emit fillBrush **only when there is a fill**; omit it for no fill (0xFFFFFFFF), leaving it transparent | Parsing the fill flag showed the original large ellipse has fill=0x0 (no fill). **Our renderer and pyhwp are lenient; only Hancom paints it opaque, so this is Hancom-specific** | `hwpx/write/section.rs:725` (7efac19) |
| D7 | Four donuts not rendered | In a grouped shape (a donut is a grey outer plus a white hole, two ellipses in one gso) both ellipses had **the same z**, and Hancom draws only one and skips the other on a z collision. Duplicated z = 94/96/98/100 gave exactly four donuts | write_gso assigns unique z to multiple shapes within one gso: `zorder * Z_SCALE(64) + shape index` | **Injection diagnosis**: injecting our ellipse into the ground truth rendered fine (unique z), decisively isolating the problem as context (z collision) rather than the element | `hwpx/write/section.rs:820 write_gso` (b472070) |
| D8 | **No rings render at all** (only arcs), the root cause | Hancom renders only about the **first 21 shapes in a single `<hp:run>`** and discards the rest. write_paragraph packed shapes with equal char_shape into one run (35 on page 6), truncating every ellipse from the 22nd onward (positions 22 to 34). Arcs (12 to 15) and polygons (16 to 19) were inside the limit and rendered | Count shapes per run and force a run split at `SHAPE_RUN_LIMIT(12)` even with the same char_shape | **Confirmed in Hancom**: with annual_run분할.hwpx (12 per run) page 6 shows all four donuts, the center circle and the arcs. Contrast with page 3 (29 shapes, ellipses at early positions 7 to 20), which rendered | `hwpx/write/section.rs:94 SHAPE_RUN_LIMIT / write_paragraph` (1438a1e) |
| D9 | Arcs render as **full ellipse loops** (our renderer) | The arc path in shape_draw.rs treated arcs like ellipses (full bbox ellipse) because the reader discarded arc center/ax1/ax2, leaving points empty | The reader captures center/ax1/ax2 and the renderer draws **a quarter elliptical arc as a cubic Bezier** from three points (affine-invariant, so non-perpendicular shear axes stay accurate) | Rendering page 6 of the converted hwpx now matches direct rendering of the original hwp, arcs included | `hwp-render/shape_draw.rs:192`, `hwpx/read/section.rs` (a5aae3f) |
| D10 | Arcs skew into a **pinwheel** (in Hancom) | Hancom's OWPML arc interprets center/ax1/ax2 as **an ellipse with two perpendicular axes** only. The converter baked the gso matrix (rotation plus non-uniform scale, that is shear) into the three points, making the axes non-perpendicular | In gso.rs `geometry()`, **isotropize** the two arc axes to ±45° around their bisector with the mean length (approximating a perpendicular circular quarter arc). Rotation and position are preserved perfectly; only slight ellipticity is lost | Measured on ground truth 도형정답지2 (Hancom interprets perpendicular axes only). Verified the axis dot product ≈ 0 with equal lengths | `hwp-convert/gso.rs:geometry` (0ebeef2) |
| D11 | A floating seal (`edit --seal`, D1) centred horizontally on "(인)" but **not vertically**: the disc's top sits at the text line's top and it hangs below (owner, Hancom 12.30.0 build 6446, macOS) | Our hwpx writer emitted a negative `<hp:pos>` offset as signed decimal (`vertOffset="-2051"`). Hancom writes a negative offset as its **unsigned 32-bit two's complement**. Working hypothesis: Hancom does not read the signed form, falls back to 0 and places the seal at the paragraph top. **Open, not established**: nothing yet shows that Hancom rejects the signed form | Every `<hp:pos>` vertOffset/horzOffset goes through `pos_offset` (`v as u32`): -2051 is written as `4294965245`; non-negative values are byte-identical to before. The reader already maps both forms back to i32 (`attr_offset_i32`, i64 then cast) | Owner-authored local files, Hancom 12.30.0 (6446), macOS: a seal set to a PARA-relative -2.81 mm stored `vertOffset="4294966499"` (= -797); the dragged PAPER-relative seal stored `9123`. Local hwpx corpus scan (930 unique files, 688 written by Hancom): Hancom `<hp:pos>` offsets with a `-` sign 0, values at or above 2^31 in 127 files (vertOffset) and 73 files (horzOffset); `<hp:offset x/y>` follows the same convention. Final verdict: the owner's re-observation of the regenerated D1 | `hwpx/write/section.rs:pos_offset` |

**Lessons for layer D:**

- D8 (the roughly 21 shapes per run limit) is **an internal renderer limit that appears in no
  specification**. Our renderer and pyhwp draw everything in document order, so it is unobservable
  statically. Without the experiment design of diffing "page 3 works, page 6 does not", analyzing
  shape positions per run, and then placement diagnosis, it could not have been found.
- D6, D1, D3, D7 and D10 all follow the **"our renderer and pyhwp are lenient, only Hancom is strict"**
  pattern: no fill as transparent, z=0 as document order, bbox without pt0 to pt3, non-perpendicular
  axes as-is. Our tools accept all of it; only Hancom refuses. This is the concentrated reason why
  passing static analysis means nothing.
- **Injection diagnosis (D7) was decisive**: transplanting only our element into the ground truth
  separated "the element is fine, the context (z collision) is the problem". Pure static analysis has
  no way to distinguish element from context.

---

## E. Hyperlinks and fields (the click-through gate)

The link looks blue and underlined but does not respond to clicks. Fields work only when
FIELD_START/FIELD_END pairing, the instance id and the per-kind attr all line up, four layers deep.

| # | Symptom | Cause | Fix | Ground truth | File:function (commit) |
|---|---|---|---|---|---|
| E1 | A hyperlink is **treated as plain text** (not recognized as a link) | The display text had no hyperlink character shape (blue plus underline) | create_hyperlink obtains and applies a `#0000FF` underlined CharShape (including guarding against shade_color=0) | In genuine work_report, "설치하기" has its own charPr | `hwp-convert/field.rs:548,710` (cea2b66) |
| E2 | hwp5 hyperlinks do not work (hwpx does) | The field **instance id was 0**, and Hancom does not treat an id=0 field as a hyperlink | Deterministic non-zero id per URL from an FNV-1a hash | Genuine %hlk id = 0xd707bf6d (non-zero). Contrast with hwpx B4, which worked because its id was non-zero | `hwp-convert/field.rs:472` (87bd62e) |
| E3 | Per-kind field attr mismatch | The hwpx read path emitted attr=0 for both %hlk and %fmu | Per kind: `%hlk=(0x00008800,0)`, `%fmu=(0,0x08)`, others `(0,0)` | Measured on genuine files | `hwp-convert/field.rs:make_field_command_data` (87bd62e) |
| E4 | Blue and underlined, but **clicking does nothing** | %hlk attr was `0x00008800` (copied from work_report, missing bit 0x2000); without that bit Hancom does not follow the link | attr `0x8800 → 0xa800` (measured on genuine files) | A genuine %hlk authored in Hancom is 0x0000a800 | `hwp-convert/field.rs:477` (241f8d3) |
| E5 | **Still no click-through** (the final cause) | The FIELD_END payload was all zeros. Hancom closes a field by **pairing FIELD_START and FIELD_END through ctrl_id**, and a zero END leaves it unfinished | `field_end_payload(ctrl_id)`: the reversed 3B ctrl_id (excluding %) plus 0. hwpx finds the matching START LIFO | Genuine 테스트.hwp: %hlk END = `6b 6c 68 00` ("klh\0"). attr, id, character shape and command were all identical; only END differed | `hwp-convert/field.rs:420 field_end_payload` (39c728c) |
| E6 | Round-tripped hwp is corrupt (documents with text boxes) | The gso re-synthesis SHAPE_COMPONENT template was 252B against 239B in genuine files, off by 13B. Hancom offers no self-validation, so re-synthesis risks recurring corruption | **Safe degradation**: a text box (which holds text) has its paragraphs **hoisted into the body** (preserving text and fields), and purely decorative shapes are dropped | Compared against ground truth. Corruption gone, text preserved | `hwp5/src/write.rs:467 degrade_hwpx_gso` (cea2b66) |

**Lesson for layer E:** a hyperlink click works only when **four conditions hold simultaneously**
(character shape, non-zero id, attr 0xa800, END payload). Four rounds of Hancom testing peeled them
off one at a time (E1 → E2 → E4 → E5). Only once the ground truth provided a minimal counter-example
where "attr, id, character shape and command are all the same and only END differs" (E5) could the
last condition be isolated. Without genuine ground truth we would have stalled at "everything matches,
so why does it not work?". **A ground-truth file that differs by exactly one variable is a truth table.**

---

## F. Open or under investigation (property fidelity is the leading hypothesis)

| # | Symptom | Current state and hypothesis | Evidence and direction | File:function |
|---|---|---|---|---|
| F1 | **Text box drop** (the text-box frame itself is lost in a round-tripped hwp) | Provisionally resolved by **deliberate safe degradation** (E6): text is hoisted into the body and preserved while the shape wrapper is omitted. A real fix (lossless gso re-synthesis) requires **property fidelity**, that is byte agreement with the genuine 239B SHAPE_COMPONENT across every field (border, fill, attr, zorder, desc). That is the leading cause | The 252B template was off by 13B and caused corruption. Every field of the genuine 239B record needs measuring. Hancom offers no self-validation, so only testing can verify | `hwp5/src/write.rs:degrade_hwpx_gso` |
| F2 | **Page overflow** (synthesized multi-page documents overflow vertically) | Markdown sources are defended by the content_h reset (B6), and hwpx sources preserve the original linesegarray. The remaining risk is font shaping line breaks differing slightly from genuine files so page boundaries drift; **line layout property fidelity** (seg_width, line_height, spacing) is the leading cause | Verified exact reproduction of the genuine university document's max v_pos of 59668; markdown gives 72712 < 75686. Needs wider testing across font sizes and multi-column documents | `hwp-render/lineseg.rs:synthesize_linesegs / compute_linesegs` |

**Direction for layer F:** the leading hypothesis is that both open items **resolve naturally once
property fidelity (full-field agreement with genuine bytes) is high enough**. Every rule solved so far
followed the same principle, that matching one differing field at a time against genuine ground truth
makes Hancom accept the file, so the remainder should be narrowed the same way, by repeated testing
and by obtaining more ground truth. Static analysis cannot supply the criterion for "what fidelity is
sufficient"; only Hancom decides.

---

## Appendix 1. Ground-truth assets

| Ground truth | Version | Truth table for | Rules established |
|---|---|---|---|
| hello_world.hwp | 5.1.0.1 | A minimal well-formed 5.1.x sample | A3 (58/24B), A4 (COMPATIBLE), B1 (shade), B2 (lineseg) |
| 가나다.hwp | 5.1.1.0 | A user-authored single paragraph | A4, B1, the B2 lineseg formula |
| 다문단.hwp | 5.1.1.0 | bit31 distribution across paragraphs | B4 (only the last paragraph gets bit31) |
| 첫째문단입니다.hwp | 5.1.1.0 | body + table + body | C1/C2 (table height 4412 exactly) |
| work_report.hwp | 5.0.2.4 | The older version (exempt rules) | The A3 version gate, C2 cross-validation (6048), E1/E4 |
| 테스트.hwp | - | Plain text plus a Hancom-authored hyperlink | E5 (FIELD_END ctrl_id) |
| 테스트2.hwpx | - | Rectangle plus text | D1 (pt0 to pt3, fillBrush, shadow, pos, textWrap) |
| 도형정답지2.hwpx | - | Ellipse plus arc | D4 (center/axes), D5 (curSz 0,0), D10 (perpendicular axes) |
| 타원진단, annual_run분할 and others | - | Injection and placement diagnosis files | D7 (z collision), D8 (run limit) |

## Appendix 2. File and function index

- `hwp5/src/write.rs`: `create_with_version` (A1), `encrypt_version` (A2), `emit_paragraph`
  (A3 58/24B, A5 PARA_TEXT), `emit_doc_info` (A4 COMPATIBLE, A8 start numbers and ids),
  `set_last_para_flag` (B4), `degrade_hwpx_gso` (E6/F1)
- `hwp-convert/from_markdown.rs`: `default_header` (B1 shade_color), `flush_paragraph_inner`
  (A6/A7 empty cells)
- `hwp-render/lineseg.rs`: `synthesize_linesegs` (B2/B6 page reset), `table_height` (C2 566),
  paragraph spacing (B5)
- `hwpx/write/section.rs`: `write_shape_element` (D1), `write_draw_text` (D2), `parse_gso_header`
  (D3 z), `SHAPE_RUN_LIMIT` / `write_paragraph` (D8), fillBrush (D6), curSz (D5), `write_gso`
  (D7 Z_SCALE)
- `hwp-convert/gso.rs`: SC_ARC parsing (D4), `geometry` (D10 isotropization)
- `hwp-render/shape_draw.rs:192`: cubic Bezier arcs (D9)
- `hwp-convert/field.rs`: `make_field_command_data` (E2/E3/E4), `field_end_payload` (E5),
  hyperlink charPr (E1)

---

## G. Source-preserving native HWP edits

| # | Symptom | Cause | Fix | Ground truth |
|---|---|---|---|---|
| G1 | A text edit corrupts an otherwise genuine complex document | Re-emitting a whole section moves level-sensitive typed-control children such as `CTRL_DATA` around `PAGE_DEF` and `PAGE_BORDER_FILL` | Copy the source CFB and merge unchanged paragraph/control subtrees into only the changed section stream | BodyText bisection plus a complex genuine proposal fragment; all unchanged subtrees are byte-identical |
| G2 | Removing stale line layout or globally regenerating it causes a corruption warning or layout churn | A changed 5.1.x paragraph needs a content-consistent `PARA_LINE_SEG`, while unchanged paragraphs must retain their original caches | Synthesize layout for the edited document, then restore every semantically unchanged native paragraph from the immutable snapshot | Hancom opened no-op, metadata, text, paragraph insertion, table-cell edit and image insertion outputs without warnings |
| G3 | Same-format no-op loses auxiliary streams or changes CFB metadata | A fresh container assembly cannot reproduce unknown streams, storages and directory properties | Treat no-op as an exact file copy; on edits patch only streams named by the mutation plan | Exact-file comparison plus preservation of `MemoExtended`, untouched BinData and unknown entries |

The Hancom acceptance procedure is now part of the native writer contract, not an optional smoke
test. Internal re-read and typed preservation checks must pass first, followed by real Hancom opens of
the six edit classes in [the checklist](../hancom-verification-checklist.md).

---

## H. Password-protected input

| # | Symptom | Cause | Fix | Ground truth |
|---|---|---|---|---|
| H1 | A genuine document opens in Hangul with a Korean password but every read here refuses it, with the same refusal a missing password produces | The key is derived from the password's **CP949 bytes**, not its UTF-8 bytes. An ASCII password is byte-identical in both encodings, so the divergence is invisible until a password contains a non-ASCII character | Derive from a closed, ordered candidate list: UTF-8 first, then CP949 when the password is not already ASCII and encodes without replacement | A genuine ODF-encrypted HWPX saved by Hangul 12.30.0.6446 (macOS) with the password `비밀번호1` authenticates all four protected entries under CP949 and none under UTF-8, UTF-16LE, UTF-16BE or UTF-8+NUL. Its encryption profile is otherwise identical to a working ASCII fixture: same AES-256-CBC, PBKDF2/1024, SHA-256 start key and sha256-1k checksum |

Widening the encoding list is safe because it does not widen what authenticates. Every candidate
still has to clear the boundary a single candidate had to clear (the per-entry checksum for hwpx,
strict record identity for hwp5), and a wrong key fails there before any state is committed. What
the list must never become is an open search: an encoding that cannot represent the password
contributes no candidate rather than a replacement-mangled one.

Only HWPX is established. The HWP5 transform consumes the same candidate list because it makes the
same `as_bytes()` assumption, but no genuine HWP5 document with a non-ASCII password has been
measured, so that half is inference and is marked as such in
[12 §GA](12-feature-gaps.md).

---

## I. Equation script grammar (mini-TeX): a bare ampersand is Hancom's own reserved token, not free text

| # | Symptom | Cause | Fix | Ground truth |
|---|---|---|---|---|
| I1 | A literal `&` typed directly into a Hancom equation shows nothing on screen, both before and after reopening the file | Hancom's own equation grammar reserves a bare `&` as the matrix column-alignment token and produces no visible glyph outside a matrix context. Hancom's own matrix template writes the same bare `&` (and `#` for the row break) as its column/row separators, unprompted | Wrapping the character in ASCII double quotes, `"&"`, made Hancom display a single literal `&` with the quotes stripped: Hancom's grammar treats a double-quoted span as literal text rather than a token stream. `tools/gen_effects_cases.py`'s `l1_equation_hwpx` now writes that quoted spelling so the regenerated L1 artifact shows a literal ampersand in genuine Hancom. The writer only serializes the caller-supplied script verbatim and never rewrites an ampersand. The renderer recognizes the quoted-literal escape and uses bare separators within matrices (#621). | Owner-authored `equation-ampersand-groundtruth.hwpx`/`.hwp` (`fixtures/hwpx`, `fixtures/hwp5`; local, gitignored, saved 2026-09-19, Hancom 12.30.0 build 6446, macOS). This project's own reader (`.planning/.../checks/equation_scripts.py`) recomputed both stored scripts fresh from the saved bytes: equation 1 is the 3-character string `"&"` in both formats; equation 2, built from Hancom's own 2x2 matrix template (not hand-typed), is `{pmatrix{1&2#3&4}}`, confirming the bare `&`/`#` separators inside a matrix are Hancom's own output |

Issue #621 adds matrix column alignment and the quoted ampersand escape to the renderer. Both genuine
HWP5 equations carry a zero WORD after the baseline, followed by length-prefixed UTF-16 version and
font strings. Native writes preserve any original value of the reserved WORD.

**Unsized inline equations (#680).** ahwp's HWP and HWPX writers retain a zero size and
baseline 86 when no dimensions are supplied. In the Hancom PDF exports and Save As files under
`corpus/hancom-repro/issue-621/1bb3b7f/hancom/` and `corpus/hancom-repro/issue-680-hwp/`, Hancom
recomputes both values. In the measured HWP resave, the equation line takes the tallest equation's
height and keeps the saved line gap. A later automatic page break moves forward, and the old
unflagged reset no longer opens a page. The gap at the suppressed break is 900 HU, made up of the
600 HU line gap and 300 HU paragraph space below with no space above on the next paragraph.
The unsplit one-line table cell keeps its 1700 HU declared height as a minimum. The visible row
grows to 3507 HU, the relocated equation line's 3225 HU plus 141 HU on each side.

Render-time fallback uses the existing typesetter and its own font metrics. It keeps saved line
starts unless the measured advance overflows the line. Using the maximum ascent/descent across
equations and text, paragraph-only width reflow, nonzero space above at a suppressed break,
resets inside a paragraph, row spans, and cells containing several saved lines are unmeasured.
When the original CELL-policy plan at the table's actual position splits any cell, the
whole table uses the original geometry and equation layout, including the unsplit rows and
repeated headers. Floating and one-sided equations, multi-column layouts and explicit column
breaks, over-height rows, nested tables, headers, footers and note bodies retain their old
layout. Overlap can remain in these contexts. Explicit paragraph page breaks remain boundaries.
Saved page/column flags are honored in paragraphs that keep their saved lines. A paragraph reflowed
for equation width uses the renderer's new line breaks and does not use flags inside that paragraph.
Note placement and floating offsets use the existing page-finishing paths when the body flow
advances, which has not been measured in Hancom.

An equation wider than its entire available line is an unmeasured exception. ahwp draws its
natural size on a separate line starting at the line's own left edge. It can extend past the
right edge. The equation is neither scaled nor split, and adjacent text occupies other lines.
Cacheless text boxes and supported cells apply the same rule to their inner line width, with
their existing clipping behavior. Saved text-box line geometry stays outside this change.
There is no width-specific warning for the over-wide case. An equation that fits a fresh
continuation line wraps there instead.

**What remains open:** only the one escape spelling the owner tried (ASCII double quotes) is measured; whether Hancom accepts any other spelling for a literal ampersand is untested. The equation editor auto-converted straight quotes to curly quotes while the owner was typing; the owner corrected them back to ASCII before saving, so the measured escape is specifically the ASCII-quoted form `"&"`, never a curly-quoted one.

---

## J. Page-break-before and the keep-together bits (#420)

| # | Symptom | Cause | Fix | Ground truth |
|---|---|---|---|---|
| J1 | A request to start a paragraph on a new page has two candidate encodings (the paragraph-header break type and the paragraph-shape attribute) and writing the wrong one, or writing it in a placement Hangul never saved, risks a file Hangul reads differently | The earlier genuine-file corpus marked page breaks in the paragraph header: HWP5 `break_type` bit 0x04, HWPX `pageBreak="1"` on `hp:p`. The earlier corpus did not set paragraph-shape bit 19; G4 below now establishes that independent encoding | `set_break_before` sets or clears only the header page bit (0x04) on ONE body paragraph. It refuses a paragraph inside a table cell or any nested list, and the first paragraph of a section (it owns the section setup, whose `break_type` the writer sets itself). A column break (0x08) is not offered. Line caches are page-relative, so a change also drops the caches of the target and of the following body paragraphs up to the next break paragraph, and the native HWP5 cache synthesis restarts its cursor at an explicit break exactly as the cacheless path already did (`v_pos` 0 plus the paragraph's own space-before, no page-start flag). Before this, the native path kept the running cursor, so a new break paragraph recorded the old page's accumulated offset and the paragraphs after it kept offsets measured on the old page | 8 body paragraphs in 8 genuine HWP5 files carry `break_type` 0x04; 82 paragraphs in 102 files recorded as saved by "Hancom Office Hangul" in `version.xml` carry `pageBreak="1"`. In every case the paragraph has text, none is a section's first paragraph, none is inside a table cell, and no `columnBreak="1"` or 0x08 appears. Counts are aggregates over a local corpus of 902 parseable HWP5/HWPX files; the files themselves are not committed. The 20 further HWPX files with the attribute were written by this project's own writer and are excluded. **Line-cache geometry at a break** (a second local read-only probe, aggregates only; HWP5 limited to files whose summary stream names Hancom and not hwp-cli, HWPX to files recorded as saved by "Hancom Office Hangul"): of the table-free body paragraphs with the break bit, the first line sits at `v_pos` 0 (no space-before) or at the paragraph's own space-before in 132 of 132 HWP5 cases (130 and 2) and 4,623 of 4,674 HWPX cases (the 51 exceptions are unexplained), and none of them (HWP5 132 of 132, HWPX 4,674 of 4,674) sets the page-start flag bit 0. The next plain paragraph continues from the target's last line plus its line height, line spacing, the target's space-after and its own space-before in 63 of 80 HWP5 and 2,670 of 2,850 HWPX cases. It starts at the page top in 17 HWP5 and 159 HWPX cases (the target filled its page), and 21 HWPX cases are neither. After a table the same first-line rule holds in 59 of 59 HWP5 and 2,614 of 2,623 HWPX cases. The HWP5 sample is small (231 break paragraphs in 802 Hancom-marked files); these counts differ from the first probe's 8 files because the second probe walked a wider, deduplicated local tree and selected HWP5 files by the summary-stream application name, not by the 902-file corpus; the rule is the one the cacheless path already followed, now confirmed for HWP5 by bytes, not a new geometry. |
| J2 | Paragraph-shape keep flags must be independent of paragraph-header page breaks | Hangul 12.30.0 build 6544 saved one option per paragraph in HWP5 and HWPX (#540 G4, 2026-11-14): keep-with-next is attr1 bit 17, keep-lines bit 18, page-break-before bit 19; widow/orphan bit 16 was observed only | `keep_together` copies the addressed paragraph shape, sets or clears only supplied fields, reuses an identical shape and clears line caches on change. Like `set_align`, it accepts body and nested paragraph addresses; other bits and header `break_type` stay unchanged. No widow/orphan edit field or renderer pagination change | Owner-authored ASCII class D samples, saved by an agent through desktop UI at the owner's instruction, not by a person. Full hashes and observed values below; edited-output Hancom open remains a follow-up receipt |
| J3 | Replacing a list of typed leading spaces with real indentation is easy to get wrong twice: stripping text that is not leading blanks, and appending a new paragraph shape on every run | Leading ASCII, ideographic (U+3000) and no-break spaces are removed only up to the first visible character. Invisible controls (the `secd`/`cold` pair a section's first paragraph opens with, a field start, a bookmark, a page control) may precede the blanks and stay in place; an auto number, tab or object is visible, so blanks after it are a separator. Inner and trailing spaces and labels are text. The character-shape runs are rebased by hand because the replace path (`adjust_runs`) keeps the shape of the DELETED blanks when they end on a run boundary, which would unbold a bold label after a plain blank. Text moves under HWP5 `PARA_RANGE_TAG` records (§4.3.5, table 63: start, end and tag, kept opaque in `extras`) are not rebased by any splice path in this crate (#470), so `set_indent_level` refuses a paragraph carrying one when blanks would be removed, before changing anything, instead of leaving a highlight on the wrong characters. A no-change request also leaves the native line layout alone: the shape is applied only when it differs, since applying it always drops `line_segs`. The shape is found or inserted by value, so an identical request finds the existing shape | `set_indent_level` removes only the leading blanks and sets `margin_left = level * step` and `indent = -hanging` through the existing paragraph-property path. A second run strips nothing, appends no shape and reports no change | Recipe behaviour, pinned by `crates/hwp-cli/tests/pagination_ops.rs` in both formats. It writes only fields the property path already writes; it adds no new bit |

**What remains open:** the HWP5 paragraph header's bit 0x04 is what the saved files show, but whether Hangul also honours a page break set on the first paragraph of a later section, or inside a table cell, is untested. Those placements are refused, not guessed. The inline-spacing-units question is tracked separately in #415.

G4 (Hancom 12.30.0 build 6544, #540):

| Option | HWP5 attr1 | HWPX `hh:breakSetting` |
|---|---|---|
| keep with next | bit 17 (`0x20180`) | `keepWithNext="1"` |
| protect paragraph | bit 18 (`0x40180`) | `keepLines="1"` |
| page break before (shape) | bit 19 (`0x80180`) | `pageBreakBefore="1"` |
| widow/orphan (observed only) | bit 16 (`0x10180`) | `widowOrphan="1"` |

Base attr1 is `0x180`; every paragraph header keeps `pageBreak="0"`. Each enabled option adds only its own bit. Samples stay local; no originals or specification derivatives are committed.

- `hancom-keep-on.hwp`: SHA-256 `94466d703494982b1c7c94d2cbb70aade86ad892e0b522fa827744301945f4f0`
- `hancom-keep-on.hwpx`: SHA-256 `9876fb7d09afd9ea8c5ea5dc496d1fe7d0c276a87d855254da32125b2f30e25c`

---

## K. Numbered-paragraph level in HWP5

| # | Symptom | Cause | Fix | Ground truth |
|---|---|---|---|---|
| K1 | An ordered list written to HWP 5.0 (`insert_blocks` into an HWP target, `hwp convert` from HWPX, `compose` to `.hwp`) drew Hangul syllables ("가.") at level 0 in Hancom, while HWPX drew "1." (#472) | HWP5 stores a numbered paragraph's level zero-based in PARA_SHAPE attr1 bits 25..=27 and repeats it in the final u32 of the 16-byte tail; Hancom draws NUMBERING slot level+1. `list_para_shape` wrote the one-based semantic level into those bits, which is the IR convention for HWPX- and spec-built documents, and the HWP5 writer emitted attr1 unchanged, so level 0 landed on slot 2. An HWP5-read IR keeps the on-disk bits as they are | The HWP5 writer (`encode_numbered_levels_zero_based`, on the synthesize path) re-encodes every numbered paragraph shape of a non-HWP5 document: attr1 bits 25..=27 become level-1 (at most 6) and the tail's final u32 the same level (at most 7), unless the official eight-level contract applies, which encodes its own levels. For an HWP5-read target, `list_para_shape` writes the same encoding directly and keeps the semantic level in `list_level`. The semantic verifier projects the expected document the same way. The HWP5 reader reads every numbered shape the same way back: `list_level` = bits+1 (8 for bits 6 with tail 7), leaving attr1 and the tail bytes untouched so identity re-serialization stays byte-identical; before this it read the bits one-based outside the official eight-level contract, so a genuine raw-0 and raw-1 item both read as level 1 and our own output reread one level shallow. An edit that changes a read level (`indent_para`/`outdent_para` via `set_head_level`), and a numbered shape grafted into an HWP5 target by a merge or a fill, are re-encoded zero-based when the shape is emitted. Bullets are unchanged (not measured here). The deepest measured form is bits 6 with tail 7, so deeper HWPX levels (9, 10) are bounded there | A local read-only probe (aggregates only, files not committed) over 2,703 parseable HWP5 files not written by hwp-cli, 409 of them with numbered paragraphs: of 5,336 numbered paragraphs with text, 5,300 carry a 16-byte tail; in 5,205 of those its final u32 equals attr1 bits 25..=27, in 75 the bits are 6 and the u32 is 7 (the eighth level clamped to three bits), and 20 differ otherwise (unexplained). The template at the raw-bit index is the level's own wherever one is recorded (`^1.` at raw 0 in 1,466 paragraphs, `^2.` at 1 in 109, `^3)` at 2 in 36, `^4)` at 3, `(^5)` at 4, `(^6)` at 5, `^7` at 6), and no paragraph at raw 0 has a `^2` template there. Hancom display of the fixed output still needs a person-run open check |

## L. Memos (`MEMO` fields, #110)

| # | Symptom | Cause | Fix | Ground truth |
|---|---|---|---|---|
| L1 | Every memo in an HWP5 file read with an `ExtCtrl ctrl_id` mismatch warning | Hangul writes the memo field's inline control char as `%%me` but its CTRL_HEADER as `%unk`. The pair is consistent across every memo saved | The reader accepts exactly the `%%me` char / `%unk` header pair without a warning (`link_controls`). A memo is recognized by its field command (`MEMO/...`), never by ctrl_id alone (`hwp_model::memo::is_memo_anchor`) | 4 owner-authored memo documents saved by Hangul in both containers (local only, not committed): every memo has the pair |
| L2 | Where the memo bodies live | HWP5: the `MEMO_LIST` (0x5D, u32 memo number) + LIST_HEADER + body paragraphs always sit in the records of the section's **last** paragraph, not next to the anchor. HWPX: the body is a `subList` inside `fieldBegin type="MEMO"` | The HWP5 writer keeps an HWP5-read memo's body verbatim and, on a same-format edit, writes an op-created memo's body as `MEMO_LIST` + LIST_HEADER + paragraphs on the section's last paragraph; it never emits `%%me` without that body. The HWPX writer re-emits a read memo `fieldBegin` raw, closes it with the original id, and synthesizes an op-created one as `fieldBegin type="MEMO"` with its `subList`. Cross-format text-body memos use the measured target representations in L9 | Same 4 documents |
| L3 | The memo's creation time | The field command is `MEMO/65535/<number>/<FILETIME low>/<FILETIME high>/<author>/...` in both containers, and that FILETIME is UTC. HWPX's `CreateDateTime` parameter is local time labelled `Z` | Only the FILETIME is used (`Memo::created_utc`) | Same 4 documents, compared against the save time |
| L4 | HWP5 memo FIELD_END payload | It is `em%\0`, one flag byte (05 on the last memo, 01 on earlier ones, independent of span length), `ff ff 00` and the u32 memo number | Copied verbatim from a genuine file; an op-created memo emits the measured flag, recomputed as 05 on the paragraph's last memo and 01 on earlier ones on every memo edit | Same 4 documents |
| L5 | The memo anchor's instance id (`CTRL_HEADER` in HWP5, `fieldBegin id` in HWPX) | The HWP5 `CTRL_HEADER` ends with `[u32 id][u32 memo number]`, and the id is a document-unique field instance id in the same family as HWPX's `fieldBegin id`: `0x4B006638`, `0x4B006639`, `0x4B00663A` in memo1/memo2 against `0x4B006635`, `0x4B006636`, `0x4B006637`, and `0x4B017F00`, `0x4B017F01`, `0x4B017BCE` in memo3/memo4 against `0x4B017F02`, `0x4B017F03`, `0x4B017BCF`. It increments per memo within one file, and the offsets differ because the two containers are separate saves | A synthesized anchor takes one more than the highest field instance id in the document and checks that it collides with none, falling back to `field_instance_id` (FNV-1a of the command, forced nonzero) when the document holds no field id, because E2 measured an id-0 field as ignored. Never 0. Hancom opened the memo anchors in the six samples described in L6 | The memos of the same 4 documents, `ahwp dump` with each payload sliced to its own record size |
| L6 | The byte shape of a memo the editor synthesizes | HWP5 body group: `MEMO_LIST` (u32 number), a 16-byte LIST_HEADER (u16 paragraph count, then zeros), and one version-sized PARA_HEADER per body line (22 bytes before 5.0.3.2 and 24 bytes from 5.0.3.2) with instance id 0, break_type 0, no line segments and nchars bit31 following B4 (set on the body's last line, clear on the earlier ones), followed by PARA_TEXT (text + 0x0D) and PARA_CHAR_SHAPE (0, shape id) children. HWPX: the fieldBegin carries 7 parameters (Prop 0, Command, ID `memo<number>`, Number, Author, MemoShapeIDRef 65535, CreateDateTime), `fieldid` 623209829 (the little-endian bytes of `em%%`, identical in all four files) and a fresh `id` | The writer emits exactly that; an op-created body paragraph inherits the anchor paragraph's para shape where the fixture used memo shape 3, and CreateDateTime is written from the UTC FILETIME. The four fixtures hold only single-line memo bodies, so every body paragraph they show carries bit31 and none of them can show the earlier-line case on its own; B4 supplies that half of the rule. The HWP5 anchor reproduces the measured instance-id increment (`0x4B006639` after the fixture's `0x4B006638`), but the HWPX `@id` comes from the writer's element-id sequence (for example `3`) instead of the field-instance family a Hancom save writes (`1258317365`). The reader retains the saved ID in the captured XML and encodes it in the generic control data for HWP5 conversion. The HWPX writer reserves captured IDs before allocating new ones. On 2026-11-27, Hancom opened six samples with the expected content: in each format, an add beside an existing memo, a first-memo add, and a body rewrite. This verification covers those six sample shapes | `ahwp dump` of the four fixtures plus the generated outputs of `crates/hwp-cli/tests/memo_edit_ops.rs` |
| L7 | Hangul rejects a document after adding an HWP5 memo | In the genuine memo1-4 sections, the last paragraph's `CTRL_HEADER` siblings all precede the `MEMO_LIST` body groups. On add, replaying the saved child slots and emitting unmatched controls last put a memo anchor `CTRL_HEADER` after the first body group. With no surviving prior memo, the only anchor header was after the group. DocInfo was identical across memo1-3 and the two failing outputs: no `MEMO_SHAPE` and the same `ID_MAPPINGS` | On edited HWP5 writes, put the memo body suffix after all paragraph controls, including controls beyond the saved child slots. Identity replays the original order | Hancom-saved memo1-4 and the two rejected add outputs at `4c60fcb4`; raw section and DocInfo records |
| L8 | Editing an HWP5 memo drains unrelated sibling records | The memo marker is followed by a `LIST_HEADER` whose first u16 counts the body paragraphs. Each counted `PARA_HEADER` contains its own child records in the record tree | Read and replace only that numbered body group. Stop at the count or the first sibling that cannot be a body paragraph | Hancom-saved memo1-4 show count 1 per group and one consecutive paragraph record with nested text and shape records |
| L9 | Memo fields across HWP5 and HWPX | The Command carries the number, author and UTC FILETIME. HWP5 joins the body by memo number, and HWPX pairs the anchor with the fieldBegin instance ID. The saved HWPX ID supplies the HWP5 CTRL_HEADER instance ID. The shared paragraph IR carries the body | Write the HWP5 `%%me` start and `%unk` header with end flag 05 for the last memo in a paragraph and 01 for earlier memos (L4). Write HWPX fieldid 623209829 and the matching beginIDRef (L6). Synthesize the target body. Both target writers remove a cross-paragraph or unsupported memo field as a typed loss and preserve its anchor text | On 2026-11-28 Hancom opened all eight memo1-4 conversions in both directions with the expected memos. Verification is bounded to those eight outputs |

---

## Overall lessons: why this project stakes everything on Hancom testing and ground truth

1. **Lenient tools give false passes.** pyhwp and our own renderer can pass 100% while Hancom refuses
   (A1 CFB V3, D6 no fill, D8 the run limit all pass in our tools). "Re-reads without warnings" is
   necessary, never sufficient.
2. **Implicit invariants absent from the specification dominate.** bit31 as the last-paragraph marker
   (B4), roughly 21 shapes per run (D8), the 566 cell padding (C2) and the black highlight of
   shade_color=0 (B1) are written down nowhere. Genuine bytes are the only specification.
3. **Version consistency beats field presence.** The rule is not "58B is the layout" but "a 5.1.x
   declaration needs the 5.1.x layout" (A3). One sample cannot distinguish length from consistency;
   only cross-samples of an older version (work_report) and a newer one (hello) reveal the real rule.
4. **A minimal counter-example is a truth table.** E5 isolated the final variable thanks to ground
   truth where "everything is the same and only END differs". A file the user made in Hancom by
   changing exactly one variable is the experimental control.
5. **Hancom judges a rule, and a wrong rule gets reverted.** B3 (always SET bit31) looked right
   statically but caused black bars in Hancom and was rolled back (e41b440). Genuine Hancom rendering
   is the only final arbiter.

## HWPX chart references

A saved file from Hancom Office on macOS uses the package path
`chartIDRef="Chart/chart1.xml"`. The chart is in the OOXML chart case of an `hp:switch`,
with an OLE fallback in `hp:default`. The saved OPF manifest lists the OLE item and has no
chart item.

Changing only the reference to a package path made Hancom on macOS display the supplied data
for all seven synthesized kinds (#618 AC4). Synthesized files keep the direct chart wrapper
and the chart OPF item. Reads resolve both package paths and legacy manifest IDs. Rewrites of
saved charts retain the complete switch wrapper.

For floating chart placement (#633), the Hancom-saved HWPX probe `floats`, pages 10-11,
keeps a native chart with `IN_FRONT_OF_TEXT`, `flowWithText=0`, and explicit TOP/LEFT
PARA or PAGE relations. The renderer admits those top-level one-column configurations
to the same frame resolver as B20/B23. The HWP resave stores these charts as OLE.

A series fill does not color a line or scatter series. At `d510c6a1` a line series emitted a bare
`c:ser/c:spPr/a:ln` fill with no width and a scatter series emitted only `c:ser/c:spPr/a:solidFill`;
Hancom Office on macOS drew both in its default colors. At `59f1ee13` a pen with an explicit width
colored the line stroke and `c:marker/c:spPr` colored the scatter markers, while the line's markers
and the scatter's connecting stroke stayed default, because the line emitted no `c:marker` and the
scatter no pen. At `c1965f11` both kinds emit the same block: a pen, `c:ser/c:spPr/a:ln` with
`w="28575" cap="flat" cmpd="sng" algn="ctr"` plus a solid dash and a round join, and a `c:marker`
whose `c:spPr` holds that same fill twice, once as the marker's own fill and once inside an
`a:ln w="28575"`, with none of the pen's `cap`, `cmpd` or `algn`, dash or round join. At that head
Hancom Office on macOS drew the strokes, markers and legend swatches of both kinds in the supplied
color. Unverified there: whether those exact width, dash and symbol values are required rather
than sufficient, and how Windows Hancom draws the same parts.

A horizontal bar chart (`c:barDir val="bar"`) follows `c:orientation` of its category axis (#938).
Measured in Hancom Office on macOS (12.30.0) with categories North and South, series Before and
After, the legend at the bottom and the value axis at `minMax`:

| Grouping | Category axis | Bars, top to bottom | Value labels | Legend, left to right |
|---|---|---|---|---|
| clustered | `minMax` | South/After, South/Before, North/After, North/Before | bottom | After, Before |
| clustered | `maxMin` | North/Before, North/After, South/Before, South/After | top | Before, After |
| stacked | `minMax` | South, North (segments Before, After) | bottom | Before, After |
| stacked | `maxMin` | North, South (segments Before, After) | top | Before, After |

`ahwp` writes `minMax`. The renderer draws all four rows of the table, percent-stacked charts like
stacked ones, and the chart picture in an `.hwp` as `minMax`. A legend in another position reverses
its entries in the same case as the bottom one; that is our choice, not a measurement. Also not
measured: where Hancom puts the axis titles of a `maxMin` chart, a reversed value axis, and a
`c:crosses` other than `autoZero`.

## HWPX tables with a row in which no cell starts (#877)

Hancom Office on macOS (12.30.0) refuses an HWPX file whose table has a row in which no cell
starts, that is, a row covered completely by row-spanning cells from above (`rowCnt` larger than
the number of rows that own a `cellAddr rowAddr`). Adding an empty `<hp:tr/>` for the covered row,
with or without a matching table height, is refused too. The `.hwp` output of the same table
opens, and Hancom writes it back to `.hwp` with the covered row kept.

Ground truth (local-only `gt877-*` fixtures, saved by Hancom on macOS):

- Built in Hancom: merging cells until one row owns no cell makes Hancom remove that row. The saved
  `.hwpx` and `.hwp` have the row dropped, the spans that crossed it reduced by one, the rows below
  renumbered, and the merged cells keep their combined height. Both reopen.
- Hancom's own `.hwpx` save of an `.hwp` with a covered row keeps `rowCnt="3"` with an empty
  `<hp:tr/>`, and Hancom then refuses that file. It is not a form to copy.
- The same table collapsed by hand into the native form opens with the same visible cells.

Rule: a table row in which no cell starts cannot be carried in HWPX. The creating and converting
commands (`new --from`, `paper build`, `convert` to `.hwpx`) bring such a table to the form Hancom
produces natively with `hwpx::project_covered_rows`, once, before anything is written, reported or
verified: drop each such row, reduce by one the row span of every cell that crossed it, renumber
the rows below and keep every cell's size and content (a stored table height of 0 or less takes
the writer's fallback, the sum of the collapsed rows, which `convert` of a 2.7.0 all-span table
needs). `convert` warns that rows were renumbered. When a table it would change holds a formula
field (`%fmu`) in one of its own cells, the command refuses before writing anything (batch
`convert` checks every input first) and names the table: formula commands address cells by row, so
renumbering would point them at other cells. Hancom cannot open the `.hwpx` form of such a table,
so the refusal and `validate` give the route that works: `ahwp convert` to `.hwp` (the `.hwp`
keeps the row and Hancom opens it), fix the merge and check the formula in Hangul, save, and
convert that `.hwp` to `.hwpx`; for `new --from` and `paper build`, fix the source grid. Because
`convert` refuses the whole document, `validate` gives that route for every covered-row table of
such a document, pointing at the formula table. A table
with no cells, with a cell at or beyond
`rowCnt`, or inside captured XML the writer copies as is (`hp:container`) is left as it is. The
`.hwp` writer keeps the row (Hancom opens it). `ahwp validate` (and MCP `hwp_validate`) reports an
HWPX table whose `rowCnt` exceeds the rows that own a cell, which includes the empty `<hp:tr/>`
form, located by its owning body paragraph and a content-free cell or object path; it names the
convert repair only when convert repairs that table, and otherwise advises rebuilding it at the
source. Every other command that writes `.hwpx` from an existing document (`edit` in every mode
including form bindings and MCP `hwp_edit`, `fill`, `redact`, `split`, `merge`, `template`,
`paper anonymize`) refuses an input that holds a table convert repairs, before it resolves any
address or writes any report, with the table locations (`merge`: of the first
affected input; `template`: the first one and a count) and the repair: `convert` (whose row
renumbering means addresses and form discovery are read again on the repaired file), or the `.hwp`
route when convert refuses the document for a formula field (#904). The check keys on the format
the command writes, not the output name, so `.hwp` output is unchanged; a staged-output check also
refuses a gap the operation itself creates, and an unreadable staged package fails that check. The
caller hands that check the format its writer emitted (`output::Emitted`), never the destination
suffix or the ZIP signature, so `convert --to docx -o out.hwpx` publishes. One report is still written: `edit --report` and MCP `hwp_edit`'s
`report` record the refusal as edit-report-v1, as for any refused edit. The repair has one source, `commands/covered_row_repair.rs`: it takes the input kind,
the protection, whether a formula field blocks convert, the operation and the caller (CLI or MCP),
and returns the text that every refusal, the staged-output check, `validate` and the `template`
envelope render. The text describes the repair in words. It names commands, tools and options by
their bare names and never prints an invocation, a placeholder, an invented file name or the
caller's own edit options: printed commands failed for a native file named `*.json` and for an
input already named like the printed output. The repaired document goes to a new file whose name
differs from the input and every existing file. The repair of a document
always starts with one step: copy it to a new regular file with the extension of its real format,
and work on that copy. The text is the same for every name and for a symbolic link, because the
loader trusts a `.json` suffix and `convert` refuses to copy a symlinked `.hwp` to `.hwp`. JSON IR
reaches this repair only through `new --from` (MCP `hwp_new`), since `edit` refuses it for native
output (#955), and a covered-row refusal of `convert` or `fill` gives their signature error for it
instead; that text says "this JSON IR" and creates a new `.hwp`. Over MCP the text also
offers `hwp_put_file` to a caller that cannot copy files. MCP conversion turns `strict` off,
because the strict default refuses some of these inputs. Operation notes: `split --pages` adds the
Hancom re-save step for the line layout, a typed range selects its anchors again and refreshes
`--source-sha256`, an edit batch that splits a cell takes the manual `.hwp` route of a formula
table (convert would shorten the merge it wants to split; the text says to leave out a split that
fixing the merge already made), and an encrypted input that `split` or `merge` unlocks names
`--password-stdin` (MCP: the per-call `password`) and warns that the converted files are plaintext.
`tests/hwpx_covered_row_guard.rs` performs each route and repeats the refused operation; saving in
Hangul is simulated there. Order kept from before: an
in-place edit of a protected document gets its protection refusal first, and form bindings apply
their 64 MiB input limit before the check. A byte copy is not a document writer: MCP
`hwp_put_file` stores a damaged upload so `hwp_validate` and `hwp_convert` can reach it.
Unverified: Windows Hancom, and columns in which no cell starts.

Cells that do not fit the rows of their table (#913). Hancom Office on macOS (12.30.0) on synthetic
two-row tables:

| Table | `.hwpx` | `.hwp` written from it |
|---|---|---|
| A cell in the last row has `rowSpan="3"` | opens, drawn as if the span ended at the last row; a save keeps the value | refused |
| Rows but no cells | refused | opens without the table; a save drops it |
| Second-row cells start past the last row | not checked | opens with the first row only; a save drops those cells |

Rule: the HWP5 writer ends a row span at the last row of the table and warns. It repairs the records
it is about to write, so tables kept from a source `.hwp` or as raw records are covered; an unchanged
`.hwp` that is copied to `.hwp` stays byte-identical. The HWPX writer keeps the value. `validate`
reports the span as an error in `.hwp` and as a warning in `.hwpx`. It reports a cell that starts past
the last row of a `.hwp` table as lost, not as a file Hancom refuses. The reader took such a cell for
a caption. It now tells them apart by the size of the list header: the fixed cell fields take 34
bytes, and in 298 local files (1,424 tables) caption headers have 22 or 30 bytes and cell headers at
least 46. Bit 29 cannot decide this, because uncaptioned objects can have it (A14). A
table without cells, or with a cell outside `rowCnt`, keeps the advice to rebuild it at the source:
the `.hwp` route loses the table or the cells. A table inside `hp:container` keeps its advice too,
because converting to `.hwp` drops that table. Not checked: column spans past the last column.

## HWP5 column definitions without a native payload (#876)

A column definition read from HWPX (`hp:colPr`) or built by the IR carries no native COLDEF
payload. The HWP5 writer used to write the one-column default for it, so a two-column `.hwpx`
became a one-column `.hwp` without a warning. It now builds the 12-byte payload from
`column_def` in the layout the reader decodes (한글문서파일형식 5.0 §4.3.10.2): attribute u16
(kind bits 0-1, count bits 2-9, direction bits 10-11, same-width bit 12), gap i16, a second
attribute u16 written as 0, divider type u8, divider width index u8 and divider COLORREF u32.
Evidence: the payload built from the parsed definition of the Hancom-saved two-column COLDEF in
`fixtures/samples/journal-template.hwp` (`08 10 dc 08 00 00 01 01 00 00 00 00`) equals that
record byte for byte. A native payload is written unchanged, and a missing or one-column
definition still writes the one-column default bytes. A count above 255, a gap outside i16, a kind
or direction above 3 (their fields have two bits) and a divider width outside the 0-15 table are
clamped, written as 0 or left out with a warning. The warning advises `.hwpx` only for the count
and the gap: ahwp's HWPX path writes an out-of-range divider width as 0.12 mm. `edit --verify`
ignores a multi-column payload only when it equals what the writer builds from the definition,
which stays compared.

**Columns of unequal width (#935).** With same width off, the payload is attribute u16, a gap u16
of 0, then for each column its width u16 and the gap after it u16, then the same 6 divider bytes
(4 + 4 x count + 6 bytes, no second attribute). `hp:colPr` holds the same numbers in one
`hp:colSz width gap` per column, after `hp:colLine`. The numbers are **proportions of 32768, not
HWPUNIT**: a column is `body width x stored / 32768` wide. Evidence, three Hangul saves with a
42520 HWPUNIT body: the "left" preset `08 00 00 00 63 28 d3 06 ca 50 00 00 00 00 00 00 00 00`
stores 10339 and 20682, and Hangul's own line caches place those columns 13416 and 26837 wide; a
definition of 14000, gap 2268 and 26252 is `08 00 00 00 b0 36 dc 08 8c 66 00 00 01 06 11 22 33 00`,
and Hangul keeps those numbers although they add up to more than 32768, so ahwp does not normalise
them. The same definition with divider type `NONE` differs only in the type byte (`00`): the
divider's width index and color stay. A width list that does not have one entry per column, or a
number outside u16, cannot be written; ahwp writes equal columns and warns.

The divider names follow the pairing of border edges (#892) and tab leaders (#896), not the shared
line table: `DOT` is code 2 and `DASH` is code 3. Measured on 2026-12-23 with Hancom Office HWP for
macOS 12.30.0: a probe with one two-column definition per `hp:colLine` type (0.4 mm, `#112233`) was
saved as `.hwp`, and that file was saved again as `.hwpx`. COLDEF byte 6 is NONE 0, SOLID 1, DOT 2,
DASH 3, DASH_DOT 4, DASH_DOT_DOT 5, LONG_DASH 6, CIRCLE 7, DOUBLE_SLIM 8, SLIM_THICK 9,
THICK_SLIM 10 and SLIM_THICK_SLIM 11; byte 7 is `06` and bytes 8-11 are `11 22 33 00`. The second
save gives the same names back. For NONE, Hangul keeps the width and the colour, while ahwp writes
zeros. The files stay local: probe `badad0f540af1083f47951f59980c17d537b98313dee327b18aee61211bd2295`,
`.hwp` `f12f6af65848073c4ddc4431140eb07f3ba9a046ca7c392a9a4572ea60268b56`, `.hwpx`
`e54090da4bdfb61641dd55cdc9055b625a9070022d06d6cbca07f0d0afe54440` (SHA-256). Unverified: other
divider widths, and Hangul for Windows.
