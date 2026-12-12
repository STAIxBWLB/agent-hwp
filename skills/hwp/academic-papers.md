[한국어](academic-papers.ko.md) · [English](academic-papers.md)

# Academic papers

Use this guide for a Korean journal or conference manuscript that must be built into an HWP or
HWPX venue template. English is canonical; `academic-papers.ko.md` is the full Korean mirror.

## When to use

Use the paper workflow when the venue supplies an HWP/HWPX template and the manuscript can be
authored in Markdown. Ask for the venue's current author instructions instead of inferring style,
page limits or required sections from another journal.

## Ask for these inputs

- The venue template (`.hwp` or `.hwpx`) and a link to the current submission instructions.
- The output variant: `review` or `final`.
- The manuscript title, author names, affiliations, contact details, abstracts, keywords,
  acknowledgements and bios that the selected variant needs.
- Figure and table files with their relative paths, and the directories that should be allowed for
  images.
- Whether equations use the supported LaTeX subset or Hancom equation script.
- The bibliography file (`.bib` or CSL-JSON) and citation keys when the manuscript cites sources.
- A venue profile JSON, if one is available. Do not invent venue rules; ask before creating a
  profile from a source link.

## Workflow

### Inspect the template

Create a map and review the proposed role-to-style assignments before building:

```sh
ahwp paper inspect journal.hwp -o paper-map.json
```

The map is bound to the template's SHA-256. If the venue supplies a revised template, inspect it
again. Confirm that the heading, title, abstract, body, caption and reference roles point to the
intended styles and exemplar ranges. A low-confidence or missing role needs human review.

### Build a review or final copy

Build the selected variant explicitly. For review, identifying front matter such as author,
affiliation, acknowledgement and bio roles is omitted by the builder.

```sh
ahwp paper build --template journal.hwp --map paper-map.json --from manuscript.md \
  --variant review --math latex --root figures --bib references.bib \
  -o paper-review.hwp --report
```

Use `--root` once per allowed image directory. `--bib` accepts BibTeX or CSL-JSON; citation keys
must exist in the file. The CLI emits numeric citations in first-use order and places generated
references in the mapped reference range. Uncited entries are omitted with a warning. Without
`--math`, dollar-delimited text stays literal. Omit options you do not need.

### Lint the manuscript

Venue lint reads Markdown. It does not lint the built HWP file as a substitute for the source. Run
the review variant with strict mode before rendering:

```sh
ahwp lint manuscript.md --venue venue-profile.json --variant review --strict
```

Review every finding against the current venue instructions. Strict mode exits nonzero for an
error-severity finding. If there is no venue profile, run `ahwp lint manuscript.md --strict` for
the standard Markdown notation checks, but do not treat that as venue compliance.

### Render and inspect pages

Render the review copy and inspect every page, especially title/abstract placement, tables,
figures, equations and the reference list:

```sh
ahwp render paper-review.hwp -o paper-review.pdf
```

Rendering is a review aid. Check page count and pagination with the venue's supplied fonts where
possible, and open the file in Hancom Office before submission.

### Anonymize the review copy

Run the identity scan using the map and manuscript, then write a separate scrubbed file:

```sh
ahwp paper anonymize paper-review.hwp --map paper-map.json --from manuscript.md \
  -o paper-review-blind.hwp --json
```

The command never overwrites its input. It publishes the output only after its rescan is clean.
Use the JSON report from this `-o` run. A scan-only run cannot verify a stored preview image and may
report it as unverified. If findings remain, review them and remove or mask the identity source before
trying again.

## Markdown conventions

- Put YAML front matter between opening and closing `---` lines. `title` is required. Supported
  keys are `title_en`, `authors`, `abstract`, `abstract_en`, `keywords`, `keywords_en`,
  `acknowledgement`, `bio` and `header`. Author entries accept `name`, `name_en`, `affiliation`,
  `affiliation_en`, `email`, `orcid` and `corresponding`. `header` accepts `volume`, `number`,
  `pages` and `doi`. Unknown keys are rejected.
- Add stable labels to headings and objects, then refer to them with `@sec:`, `@fig:`, `@tbl:` or
  `@eq:`. Figure labels use image attributes, table labels follow a Markdown table, and equation
  labels follow a display equation. The builder replaces references with the displayed labels.
- Use `$...$` or `$$...$$` for equations and pass `--math latex` for the supported subset:
  fractions, roots, scripts, Greek letters, common operators, accents, matrices, cases and aligned
  equations. Use `--math hwp` only when the delimited source is already Hancom equation script.
  Unsupported LaTeX commands fail with the command and source line.
- Write Pandoc citations as `[@key]`, groups as `[@key1; @key2]`, or narrative citations as
  `@key`. Pass the matching BibTeX or CSL-JSON file with `--bib`. Do not type reference numbers by
  hand; the builder assigns them from citation order.
- Use relative image paths and include each allowed asset directory with `--root`. A path outside
  every root, including a symlink that escapes a root, is refused before publication.

## Checks before submission

- The paper map matches the exact template and its reference range is reviewed.
- Venue lint passes for the selected variant with `--strict`; the source URL and date in the venue
  profile match the current instructions.
- The built output opens and its page count, figures, tables, equations, citations and references
  have been visually checked.
- The `ahwp paper anonymize -o ... --json` report is clean and the scrubbed review file was written.
  Use a separate `final` build for the non-blind submission copy.
- The selected output is opened in Hancom Office and checked against the venue's current
  requirements before upload.

## What the tool does not do

`ahwp` does not submit a paper, run a similarity or plagiarism check, write missing research
content, or certify that a manuscript meets every venue rule. Venue lint implements a limited set
of checks and does not enforce every field that a venue profile may describe. A paper map is a
proposal for human review, and rendered pagination may differ from Hancom Office. Ask the author to
resolve content, authorship, ethics and submission decisions.

For the worked walkthrough and full Markdown examples, read
[`docs/manual/academic-papers.md`](../../docs/manual/academic-papers.md).
