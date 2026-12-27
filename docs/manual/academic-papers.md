[한국어](academic-papers.ko.md) · [English](academic-papers.md)

# Academic papers

Use `ahwp` to prepare an HWP or HWPX journal manuscript from Markdown. This manual covers the
template workflow, the supported manuscript conventions and checks for review and final copies.
The companion [hwp skill sub-guide](../../skills/hwp/academic-papers.md) gives an agent-oriented
checklist.

## When to use

Use this workflow when a Korean journal or conference provides an HWP/HWPX template and its
submission rules. Ask for the current template and instructions before choosing styles or limits.
The workflow creates a paper-map proposal, builds the selected variant, checks Markdown against a
venue profile, renders the document and checks for identifying information.

## Inputs to request

- Venue template in `.hwp` or `.hwpx` format. `paper inspect` does not accept legacy HWP 3.x or
  HWPML as a build template; convert those files to HWP 5.0 or HWPX first.
- The venue's current instructions URL or a source-dated `venue-profile-v1` JSON file.
- Manuscript title and supported YAML front matter, including which author details belong in the
  final copy.
- Manuscript Markdown, local images and their containing directories.
- Required variant (`review` or `final`), equation syntax and bibliography file when citations are
  used.
- Fonts supplied by the venue, if available for page-layout review.

## Workflow

### Inspect and review the template map

Use `paper inspect` to create a `paper-map-v1` proposal. It is bound to the template's SHA-256 so a
map for an earlier template is refused when the template changes.

```sh
ahwp paper inspect fixtures/samples/journal-template.hwp -o paper-map.json
```

Review the suggested roles and their style IDs against the actual template. Confirm the title,
author, abstract, body, caption and reference roles. The sample-body range and reference exemplar
range must match the intended paragraphs. If a role is absent from the proposal, choose a style from
`unmapped` only after checking it in the template; mark a confirmed role with `confidence: high`
and `evidence: reviewed`. Do not reuse one style for roles that must stay separate.

### Build the selected variant

Use the reviewed map, not an unreviewed proposal. The example builds a review variant from a Markdown
manuscript, with equations, a bibliography and images restricted to `figures/`. A review build is not
an anonymized document; run `paper anonymize` and confirm its clean report before using it as a blind-
review copy:

```sh
ahwp paper build --template fixtures/samples/journal-template.hwp \
  --map paper-map.json --from manuscript.md --variant review \
  --math latex --root figures --bib references.bib \
  -o paper-review.hwp --report
```

`--variant` defaults to `final`; state `review` when preparing a blind-review copy. Review builds
omit mapped author, affiliation, acknowledgement and bio blocks. The default citation style is
numeric, numbered in first-citation order; `.bib` and CSL-JSON bibliography inputs are accepted.
The map must include the reference heading and entry roles for bibliography insertion. Uncited
entries are omitted with a warning, and an undefined citation key stops the build with its source
line. Without `--bib`, the build removes the template's sample reference list, its reference
heading and entries, so only references written in the manuscript remain. If the mapped range is not
safe to remove, the whole sample list stays and the build warns; check the `reference_heading` and
`reference` roles in the map. Unsafe ranges are: only one of the two reference roles in the map, an
ambiguous heading, a style shared with another role, an overlap with the body, no entry right after
the heading, a reference-style paragraph outside the range (for example after an unmapped paragraph
inside the list), a control in a paragraph to remove, or a section that would be left empty. A map
without reference roles changes nothing.
The optional report is `paper-build-report-v1` JSON.

`--root` may be repeated for each allowed image directory. Relative image paths resolve from the
manuscript directory, while relative `--root` paths resolve from the current working directory. A
path outside all roots, including an in-root symlink that points outside, fails before output is
published. Without `--root`, the CLI keeps the default image-path behavior.

Dollar-delimited text remains literal unless `--math` is set. `--math latex` converts the supported
LaTeX subset; `--math hwp` treats delimited text as Hancom equation script. Unsupported LaTeX
commands stop the build with the command and source line.

### Lint the Markdown source

Venue lint reads the Markdown source and, with `--map`, the built HWP. Choose the same variant as the
planned build and use `--strict` so an error-severity finding exits 1:

```sh
ahwp lint manuscript.md --venue examples/venue-profiles/profile-b.json \
  --variant review --strict
```

Lint always runs the standard Markdown notation rules. With `--venue`, it runs only the checks declared
by that profile, which may include abstract length, English abstract word count, keyword count, required
blocks, caption language, blind-review text and reference format. A clean report covers only declared checks; if the
profile omits `caption_language` or `blind_review`, those conditions are not checked. The standard
structure rules also flag ASCII Roman-numeral headings such as `# I. Introduction`
and paragraph prefixes such as `(1)` or `가.` as errors. If the venue accepts Unicode/full-width Roman
numerals, `# Ⅰ. 서론` avoids the heading finding. If the venue requires ASCII numerals, follow
its rules and treat the standard-rule finding as a lint limitation; `--strict` can still exit 1 even
when the venue checks pass. Lint does not
enforce venue policies beyond the fields the profile declares. Inspect findings and
compare the profile source URL and read date with the current venue rules. Without `--venue`,
`ahwp lint --strict` runs only the standard rules and does not establish venue compliance.

On Markdown, the required `references` block rule only sees text under a `References` or
`참고문헌` heading and does not receive the bibliography passed to `paper build --bib`.

Source reference counts assume a math-enabled build. A paragraph containing only a formula
does not count as an entry. If math import fails, lint retries with literal dollar text.
When building without `--math`, check the built copy for the actual count because literal
formulas can count as entries.

Lint the built copy too, with the map it was built from. On a built `.hwp`/`.hwpx` the venue rules
also check page limit (a layout estimate, reported as a warning), caption placement, and the
reference list `paper build` wrote, including a `--bib` list. `paper/reference-format` checks DOI,
English fields of Korean entries, numeric or author-year style and entry count on both inputs.
The blind-review check on a built copy scans the document's metadata and history and the
identifying-role paragraphs, and passes whenever that scan finds nothing. When it reports
findings, make a scrubbed review copy with `paper anonymize -o` and lint that instead:

```sh
ahwp lint review.hwp --venue venue-profile.json --map paper-map.json --variant review --strict
```

With `same_line_brackets`, `paper build` saves a caption record such as `paper.hwp.captions.json`
alongside the document. Keep it with the manuscript and exclude it from your submission.
For a copy made with `paper anonymize -o`, add `--captions paper.hwp.captions.json` to the command
above to use the original record. Omit the flag for `next_line`, which produces no record.

Without `--bib`, `paper build` removes the template's sample reference list when its mapped range is
safe. If the range is unsafe, it keeps the list and warns, so built lint judges the retained sample
list.

A map may assign several roles to one style. Built lint checks every role that shares a style
among the body, body-first and reference roles, so sharing those styles never drops a check.
When a front-matter field role or a heading role shares a style with any other role, the two
cannot be told apart by style alone, so built lint refuses the map and asks for one style per
role instead of reporting clean on the dropped role. The refused field roles are `title`,
`title_en`, `abstract`, `abstract_en`, `keywords`, `keywords_en`, `author`, `acknowledgement`
and `bio`, plus every heading role. The three front-matter roles `author_en`, `affiliation`
and `affiliation_en` are not refused on their own: built lint reads them but does not
distinguish them. When the profile's blind-review rule applies, one of these roles sharing
its style with a role that does not identify the authors is refused instead, because every
paragraph in that style would count as identifying; sharing among `author_en`, `affiliation`
and `affiliation_en` only is accepted (`author`, `acknowledgement`, `bio` and `bio_heading`
are refused by the front-matter rule above). Sharing among roles built lint does not read (captions, table text, and
similar) is accepted.

### Render and inspect the pages

Render the built copy for a page-by-page check. PDF is convenient for scrolling and counting pages;
PNG or SVG output is also available.

```sh
ahwp render paper-review.hwp -o paper-review.pdf
```

Check the title and abstract, heading hierarchy, table and figure placement, equations, citation
markers, reference list and page breaks. Use venue fonts when available. `ahwp render` provides an
independent visual check, but it cannot promise the same pagination as Hancom Office.

### Anonymize and rescan the review copy

Scan the generated review file using the reviewed map and source manuscript. Use `-o` to write a
separate copy; the input is never overwritten.

```sh
ahwp paper anonymize paper-review.hwp --map paper-map.json \
  --from manuscript.md -o paper-review-blind.hwp --json
```

The scanner checks document metadata, history, mapped identity paragraphs, supplied names, emails
and ORCIDs, preview content and stored bytes. It cannot edit every identifying surface, such as
captions it reports. It publishes a scrubbed output only if a rescan is clean. Exit status 1 can mean
identity findings or unresolved mapped roles; in the latter case, `findings` may be empty while
`unresolved_roles` names the cause. Proceed only when the JSON report says `clean: true` and has a
non-null `output`. To scan without writing, omit `-o`. A scan-only run cannot validate a stored preview
image and may report it as unverified; use `-o` to create and rescan a separate copy.

## Markdown conventions

### YAML front matter

Start the file with YAML front matter between `---` lines. `title` is required and unknown keys are
rejected. Supported keys are:

| Key | Content |
|---|---|
| `title`, `title_en` | Korean title and optional English title |
| `authors` | List of author objects: `name`, `name_en`, `affiliation`, `affiliation_en`, `email`, `orcid`, `corresponding` |
| `abstract`, `abstract_en` | Korean abstract and optional English abstract |
| `keywords`, `keywords_en` | Lists of keywords |
| `acknowledgement` | Acknowledgements |
| `bio` | Mapping from author name to biography text |
| `header` | Optional `volume`, `number`, `pages` and `doi` values |

An author's email is written only in the corresponding-author footnote when that author has
`corresponding: true`; email values for other authors are ignored.

Example:

```yaml
---
title: Synthetic observations
title_en: Repeated observations of synthetic data
authors:
  - name: Example Researcher
    name_en: Example Researcher
    affiliation: Example Institute
    email: researcher@example.invalid
    corresponding: true
abstract: A short synthetic study.
abstract_en: A short synthetic study.
keywords: [synthetic data, observation]
keywords_en: [synthetic data, observation]
acknowledgement: Synthetic example only.
bio:
  Example Researcher: Studies synthetic examples.
header:
  volume: "1"
  number: "1"
  pages: 1-5
---
```

Each nonempty front matter block must have a mapped role and an exemplar paragraph in the template;
the builder stops with an error when either is missing. Add the role to the reviewed map or remove
that key before building. Review builds omit identifying roles, while final builds fill supplied
values through their mapped roles. The front matter does not infer missing details from the template.
The `header` block is different: `volume`, `number`, `pages` and `doi` use the map's header/footer
slots rather than paragraph roles, and slots without a match are silently omitted. Header values are
not applied in review builds. Map the needed slots and inspect the rendered final copy to confirm
that each value appears.

### Labels and cross-references

Attach stable labels to headings, images, tables and display equations. The builder assigns labels
and replaces references in the manuscript:

```markdown
# Method {#sec:method}

See @sec:method, @fig:architecture and @eq:energy.

![Architecture](figures/architecture.png){#fig:architecture caption_en="Architecture"}

$$E = mc^2$$ {#eq:energy}

| Item | Value |
| --- | --- |
| A | 1 |
Table: Results {#tbl:results caption_en="Results"}
```

Use `@sec:`, `@fig:`, `@tbl:` and `@eq:` for references. Define each label once. Figure captions
use the Markdown image alt text and attributes; table captions follow the table. Labels and numbers
are plain text in the output rather than native automatic-numbering fields.

### Equations

Use `--math latex` only for the supported LaTeX subset: fractions, roots, scripts, Greek letters,
common operators, accents, matrices, cases and aligned equations. For example:

```markdown
Inline text can contain $x_i^2$.

$$
\frac{a}{b} = \sqrt{x_1^2 + x_2^2}
$$ {#eq:distance}
```

Without `--math`, the dollar-delimited source stays literal. `--math hwp` is for equation script
already written in Hancom's syntax. Display equations in headings, list items and table cells stay
inside the enclosing block instead of being split into their own paragraph. Math in figure alt text
remains literal caption text. Unsupported LaTeX commands fail rather than being guessed.

### Citations and references

Write Pandoc-style citations in the body and provide a matching bibliography file to the build:

```markdown
Prior work reports the same pattern [@sample2026].
Compare the two studies [@sample2026; @model2025].
See [see @sample2026, p. 4; compare @model2025, pp. 5-7, author note].
Suppress the author with [-@sample2026, chap. 2].
@sample2026 [p. 4] describes the synthetic baseline.
```

Citation groups support textual prefixes and suffixes, page locators (`p.`, `pp.`), chapter
locators (`chap.`), and suppressed authors (`-@key`).
Page locator values are numbers, ranges, or comma-separated lists in digits or well-formed Roman numerals, with
an optional final `passim`; `chap.` takes one chapter number. Text after a locator value in a
bracketed group is suffix text and stays with the citation; authored `p.` and `pp.` labels are
preserved. After a narrative key, a bracket starting with `p.`, `pp.`, or `chap.` must contain only
one supported locator; other bracket text stays as ordinary prose. A prefix or suffix containing
square brackets, another `@` reference, inline Markdown formatting, a backslash escape, or a character
reference is refused with the key and source line. A semicolon-delimited segment without a citation
key or a recognized locator label without a valid value is also refused.

For a Korean narrative citation, separate a bare key from a following particle (`@key 은`) or bracket
the key (`[@key]은`). Without a separator, Hangul extends the key, so `@key은` looks up a different
citation.

`--bib` accepts BibTeX (`.bib`) or CSL-JSON (`.json` or `.csljson`). The current CLI uses numeric
citations and assigns numbers from first use. It writes only cited entries to the mapped reference
range. Do not type the numeric markers or reference entries manually in the template's exemplar
range. An unknown key stops the build and names the source line; unused entries are reported and
omitted. Without `--bib`, citation markers remain literal in the output, and the build reports no
error.

## Checks before submission

- Confirm that the template and `paper-map-v1` match and that all roles, sample ranges and reference
  exemplars were reviewed.
- Run venue lint with `--variant` and `--strict` on the Markdown source. It passes, or every remaining
  error is a documented lint limitation checked manually against the venue instructions; review
  warnings too because the CLI checks only its implemented rule set.
- Build both `review` and `final` variants when the workflow needs both. Never use the review copy
  as the final author-identified submission.
- Open the rendered output and the saved HWP/HWPX in Hancom Office. Verify page count, line breaks,
  captions, equation numbering, citation markers and references with the venue's fonts.
- Use `ahwp paper anonymize -o ... --json` and confirm it published a clean blind-review copy;
  do not proceed while the output report contains findings.
- Ask the author to confirm the final contents and current venue requirements before upload.

## What the tool does not do

`ahwp` does not submit files, run similarity or plagiarism checks, write or fact-check research
content, choose authorship, or certify compliance with all venue policies. Venue lint implements
only the rules listed above, and profile fields outside that set are not necessarily enforced. The
map is a human-reviewed proposal. Rendering and page counts can differ from Hancom Office, and
successful anonymization cannot establish that a journal will accept the paper.

## Fixture walkthrough

The committed fixture `fixtures/samples/journal-template.hwp` and the companion synthetic
`fixtures/samples/journal-manuscript.md` provide a repeatable starting point, including a table,
footnote and four heading levels. Copy the manuscript to a temporary working directory, add five
keywords in each language to satisfy the bundled `profile-b.json`, and add a citation such as
`[@example2026]` with a matching synthetic CSL-JSON entry. Leave the identities synthetic. Inspect
and review the map, build `review`, run venue lint on the Markdown source, render the HWP, then
anonymize it to a separate file. Keep the fixture itself unchanged. Record the exact commands and the
lint and anonymize results in the pull request so a reviewer can repeat the walkthrough.
