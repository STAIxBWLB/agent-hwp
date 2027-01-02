//! Markdown → IR.
//!
//! Mapping: headings → "개요 N" styles, bold/italic/strikethrough → char-shape variants,
//! GFM tables → Table controls, ordered/bullet lists → head (NUMBER/BULLET) paragraphs,
//! footnotes/endnotes (`[^N]`/`[^eN]`) → fn/en controls, line breaks → CharCtrl(10).
//!
//! Symmetry with the exporter (markdown.rs) is the criterion for round-trip closure:
//! - strikethrough: the exporter reads `CharShape.strike`, so we create strike=true dedicated char shapes.
//! - footnotes/endnotes: the exporter reads `FOOTNOTE_ENDNOTE` ExtCtrl + the `paragraph_lists`
//!   of the `fn `/`en ` GenericControl, so we synthesize exactly that structure.
//! - lists: the exporter draws markers from `ParaShape.head_type()/head_level()/numbering_id`
//!   and `numbering_levels`/`bullet_chars`, so we create those definitions.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::path::{Path, PathBuf};

use hwp_model::{
    BinRef, BinStream, BorderFill, BorderFillId, BorderLine, Caption, CaptionDirection,
    CaptionSide, Cell, CharShape, CharShapeId, Control, DocMeta, Document, Equation, FaceName,
    GenericControl, HwpChar, HwpUnit, LANG_COUNT, NumLevel, ParaShape, ParaShapeId, Paragraph,
    ParagraphList, Picture, Section, Style, StyleId, Table, ctrl_char,
};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::frames::FrameFields;
use crate::math_latex::{MathConversion, MathMode, parse_latex_math, render_hwp_script};

pub const LATEX_MATH_ERROR_PREFIX: &str = "LaTeX math conversion failed:";

pub fn is_latex_math_conversion_error(error: &str) -> bool {
    error.starts_with(LATEX_MATH_ERROR_PREFIX)
}
use crate::official::{self, HeadingNumbering, OfficialPreset, PageMarginOverrides};

/// Number of base para shapes (indexes 0~4) created by default_header. List para shapes are
/// appended after these (5~). from_html's list para shapes use the same basis.
pub(crate) const BASE_PARA_SHAPES: u16 = 5;

/// Maximum authored list depth for official-document profiles.
pub(crate) const MAX_OFFICIAL_LIST_DEPTH: u16 = 8;

/// The numbering definition of an authored ordered list, one level per list depth, counting
/// `start` at `level` (1-based) (#382). Levels 1 to 7 take Hancom's default ladder,
/// `1. 가. 1) 가) (1) (가) ①`: the format selectors of the default NUMBERING record the HWP5
/// writer emits, and the default numbering of genuine HWPX files, so `.hwpx` output numbers a
/// list as `.hwp` output does. The eighth level stays a digit (`^8`): the default record has no
/// eighth level, and the official profile's circled Hangul syllable there would make an
/// unprofiled document match the official numbering contract. An empty template, which the
/// default `NumLevel` holds, draws no number in Hancom.
pub(crate) fn authored_ordered_levels(level: u16, start: u32) -> Vec<NumLevel> {
    use hwp_model::NumFmt::{CircledDigit, Digit, HangulSyllable};
    const LADDER: [(hwp_model::NumFmt, &str); MAX_OFFICIAL_LIST_DEPTH as usize] = [
        (Digit, "^1."),
        (HangulSyllable, "^2."),
        (Digit, "^3)"),
        (HangulSyllable, "^4)"),
        (Digit, "(^5)"),
        (HangulSyllable, "(^6)"),
        (CircledDigit, "^7"),
        (Digit, "^8"),
    ];
    let mut levels: Vec<NumLevel> = LADDER
        .iter()
        .map(|(fmt, template)| NumLevel {
            fmt: *fmt,
            template: (*template).to_string(),
            ..NumLevel::default()
        })
        .collect();
    levels[usize::from(level) - 1].start = start;
    levels
}

/// A rejected authored-list depth, shared by Markdown and embedded HTML importers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AuthoredListDepthError {
    pub observed: u16,
    pub maximum: u16,
}

impl std::fmt::Display for AuthoredListDepthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "authored list depth {} exceeds maximum {}",
            self.observed, self.maximum
        )
    }
}

/// Reject unsupported authored-list depth before creating shapes or definitions.
pub(crate) fn validate_official_list_depth(depth: usize) -> Result<u16, AuthoredListDepthError> {
    let observed = u16::try_from(depth).unwrap_or(u16::MAX);
    if observed > MAX_OFFICIAL_LIST_DEPTH {
        return Err(AuthoredListDepthError {
            observed,
            maximum: MAX_OFFICIAL_LIST_DEPTH,
        });
    }
    Ok(observed)
}

/// Gaejo-style unordered-list ladder (`□ → ○ → - → ·`) — one rung per depth, saturating at
/// the last rung for depth 5+ (#125). The workspace pins rung 4 to `·` (U+00B7) rather than
/// the guide's `•`. Rungs 1-2 (`□`/`○`) match the depths of the legacy paragraph-sourced
/// symbols (symbol_para_shape), so list-sourced and paragraph-sourced rungs render identically.
pub(crate) const BULLET_LADDER: [char; 4] = ['□', '○', '-', '·'];

/// Bullet glyph for a 1-based list depth — the ladder rung, saturating at `·` for depth 5+.
pub(crate) fn bullet_ladder_char(level: u16) -> char {
    BULLET_LADDER[(level.max(1) as usize - 1).min(BULLET_LADDER.len() - 1)]
}

/// Paragraph spacing of the symbol rungs — 600 above a □ (depth 1) block boundary, 300 below
/// both. Shared by symbol_para_shape and the bullet-list rungs 1-2 so list-sourced and legacy
/// paragraph-sourced □/○ rungs render identically (#125).
pub(crate) fn symbol_para_spacing(depth: u16) -> (i32, i32) {
    (if depth == 1 { 600 } else { 0 }, 300)
}

/// Normalizes an authored ordered-list start to the IR's persisted u32 range.
/// HTML and Markdown share this boundary so neither parser can silently narrow
/// a requested marker value.
pub(crate) fn normalize_authored_list_start(start: u64) -> Result<u32, String> {
    let start = start.max(1);
    u32::try_from(start).map_err(|_| {
        format!(
            "authored ordered-list start {start} exceeds maximum {}",
            u32::MAX
        )
    })
}

/// Rejects a list whose later item would require a marker outside the IR's
/// u32 number domain. The visible count is one-based.
pub(crate) fn validate_authored_list_item(start: u32, item: u32) -> Result<(), String> {
    let offset = item.saturating_sub(1);
    if start.checked_add(offset).is_none() {
        return Err(format!(
            "authored ordered-list start {start} with item {item} exceeds maximum {}",
            u32::MAX
        ));
    }
    Ok(())
}

/// Table object placement, whether a table is laid out inline with the text flow
/// (treatAsChar=1) or floats anchored to its paragraph (treatAsChar=0).
/// Only floating tables can split across pages; an inline table is placed as one character
/// and cannot divide (write/section.rs GE-8 note).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TablePlacement {
    Inline,
    Floating,
}

impl TablePlacement {
    /// The `GsoPlacement` value set for a synthesized (md/HTML-origin) table. The inline set
    /// reproduces exactly what the HWPX writer falls back to for `placement=None`, so an
    /// explicit `Inline` is byte-identical to the default HWPX output; it also fixes the
    /// hwp5 writer's floating fallback for None. Floating follows the writer's documented
    /// floating convention (treatAsChar=0, flowWithText=0 — Hancom renders allowOverlap=1
    /// from the treat bit). Width/height 0 lets the writer fall back to the computed totals.
    pub(crate) fn gso_placement(self) -> hwp_model::GsoPlacement {
        let floating = self == Self::Floating;
        hwp_model::GsoPlacement {
            treat_as_char: !floating,
            affect_line_spacing: false,
            flow_with_text: !floating,
            hold_anchor: false,
            vert_rel_to: 2, // PARA
            horz_rel_to: 3, // PARA
            vert_align: 0,
            horz_align: 0,
            vert_offset: 0,
            horz_offset: 0,
            z_order: 0,
            width: 0,
            height: 0,
            out_margins: [283; 4],
            // The writer's placement-free fallback (#802): TOP_AND_BOTTOM, so an explicit
            // Inline stays byte-identical to the default HWPX output.
            text_wrap: hwp_model::TextWrap::TopAndBottom,
            picture_settings: None,
        }
    }
}

/// Markdown import options.
#[derive(Default)]
pub struct MarkdownImportOptions<'a> {
    /// Base directory for resolving relative-path images (`![](fig.png)`) (location of the md file).
    /// If `None`, relative-path images keep only the alt text after a warning (absolute paths are tried as-is).
    pub base_dir: Option<&'a Path>,
    /// Sandbox roots binding image references (MCP `--root`, #56). Empty disables the check
    /// (CLI behavior — zero change). Roots must be canonical (the MCP server canonicalizes
    /// them at startup). With roots set, an image resolving outside every root is a hard
    /// error: the report variants fail the import instead of degrading to an alt-text warning.
    pub roots: &'a [PathBuf],
    /// Official-document preset — if set, adjusts page margins, fonts, numbering scheme, and
    /// page numbers to the regulation. `None` keeps the existing defaults (no change).
    pub preset: Option<OfficialPreset>,
    /// Side-specific page margins resolved after profile/plain defaults.
    pub page_margins: PageMarginOverrides,
    /// Document frames (`--doc-head`/`--doc-foot`/...), if any were supplied (GONG-03, D-01).
    /// `None`/empty keeps today's output unchanged.
    pub frames: Option<&'a FrameFields>,
    /// Table placement for every table the converter emits (#296). `None` keeps today's
    /// behaviour (inline in HWPX, the hwp5 writer's floating fallback in .hwp).
    pub table_placement: Option<TablePlacement>,
    /// Dialect for math-enabled Markdown import entry points. Ordinary imports keep dollar signs
    /// as text because they do not enable math events.
    pub math_mode: MathMode,
}

/// Caption label and placement settings used by the paper-build Markdown subset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaptionEnglishLayout {
    /// Render the English caption in brackets after the Korean caption.
    SameLineBrackets,
    /// Render the English caption in a second native caption paragraph.
    #[default]
    NextLine,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaperHeadingNumberingPattern {
    pub separator: char,
    pub depth: usize,
    pub suffix: Option<char>,
}

/// Paper-build presentation settings. Keys in `caption_labels` and
/// `caption_placements` are `figure`, `table`, `equation`, or `section`.
pub struct PaperMarkupOptions<'a> {
    pub caption_labels: &'a HashMap<String, String>,
    pub caption_placements: &'a HashMap<String, CaptionSide>,
    pub caption_en_layout: CaptionEnglishLayout,
    pub number_by_section: bool,
    pub native_caption_numbers: bool,
    /// Heading numbering copied from the paper template; `None` keeps the importer default.
    pub section_numbering: Option<[Option<PaperHeadingNumberingPattern>; 4]>,
    /// Number of source lines before this Markdown fragment, such as YAML front matter.
    pub source_line_offset: usize,
}

/// Caption text includes an atno number at the character that owns it, while
/// other extended controls keep the same text-only projection as `own_text`.
pub fn caption_paragraph_text(paragraph: &Paragraph) -> String {
    use hwp_model::text::{caption_number_text, char_text};
    let mut text = String::new();
    for character in &paragraph.chars {
        if let HwpChar::ExtCtrl {
            ctrl_id,
            ctrl_index: Some(index),
            ..
        } = character
            && ctrl_id == b"atno"
            && let Some(Control::Generic(generic)) = paragraph.controls.get(*index as usize)
            && generic.ctrl_id == *b"atno"
            && let Some(number) = caption_number_text(&generic.data)
        {
            text.push_str(&number);
        } else {
            char_text(character, &mut text);
        }
    }
    text
}

#[derive(Clone, Debug)]
struct PlannedCaption {
    caption: Caption,
    english: Option<String>,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum CaptionKind {
    Figure,
    Table,
}

/// A labelled caption consumed by an imported object, including an explicit
/// null when the author supplied no English translation.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WrittenCaption {
    pub kind: CaptionKind,
    pub text: String,
    #[serde(deserialize_with = "serde::Deserialize::deserialize")]
    pub caption_en: Option<String>,
}

impl PlannedCaption {
    fn emit(self, kind: CaptionKind, written: &mut Vec<WrittenCaption>) -> Caption {
        if let Some(first) = self.caption.paragraphs.first() {
            written.push(WrittenCaption {
                kind,
                text: caption_paragraph_text(first),
                caption_en: self
                    .english
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty()),
            });
        }
        self.caption
    }
}

#[derive(Clone, Debug, Default)]
struct PaperMarkupPlan {
    image_captions: VecDeque<Option<PlannedCaption>>,
    table_captions: VecDeque<Option<PlannedCaption>>,
    source_line_offset: usize,
}

struct PreparedPaperMarkup {
    markdown: String,
    plan: PaperMarkupPlan,
    equation_numbers: Vec<(String, String)>,
    warnings: Vec<String>,
}

#[derive(Clone, Copy)]
struct LabelAttribute<'a> {
    start: usize,
    end: usize,
    id: &'a str,
    english: Option<&'a str>,
}

struct ParsedImage {
    line_index: usize,
    attribute: Option<ImageLabelAttribute>,
    remove_attribute: Option<(usize, Range<usize>)>,
}

struct ParsedHeading {
    line_index: usize,
    level: usize,
    text: String,
}

pub(crate) fn markdown_options(enable_math: bool) -> Options {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_FOOTNOTES);
    if enable_math {
        options.insert(Options::ENABLE_MATH);
    }
    options
}

fn markdown_line_starts(markdown: &str) -> Vec<usize> {
    let mut starts = vec![0];
    starts.extend(
        markdown
            .bytes()
            .enumerate()
            .filter_map(|(index, byte)| (byte == b'\n').then_some(index + 1)),
    );
    starts
}

fn line_index_for_offset(line_starts: &[usize], offset: usize) -> usize {
    line_starts
        .partition_point(|start| *start <= offset)
        .saturating_sub(1)
}

fn add_markdown_range_lines(
    marked_lines: &mut HashSet<usize>,
    line_starts: &[usize],
    line_count: usize,
    range: &Range<usize>,
) {
    if line_count == 0 {
        return;
    }
    let start = line_index_for_offset(line_starts, range.start);
    let end = line_index_for_offset(line_starts, range.end.saturating_sub(1).max(range.start));
    let last_line = end.min(line_count - 1);
    if start <= last_line {
        marked_lines.extend(start..=last_line);
    }
}

fn markdown_delimiter_count(
    line: &str,
    line_start: usize,
    delimiter: &str,
    opaque_ranges: &[Range<usize>],
) -> usize {
    let mut count = 0;
    let mut cursor = 0;
    while let Some(offset) = line[cursor..].find(delimiter) {
        let start = cursor + offset;
        let end = start + delimiter.len();
        let absolute_start = line_start + start;
        let absolute_end = line_start + end;
        if !opaque_ranges
            .iter()
            .any(|range| range.start < absolute_end && range.end > absolute_start)
        {
            count += 1;
        }
        cursor = end;
    }
    count
}

fn starts_display_math_block(line: &str) -> bool {
    let mut content = line.trim_start();
    loop {
        if let Some(rest) = content.strip_prefix('>') {
            content = rest.trim_start();
            continue;
        }
        if let Some(rest) = content.strip_prefix(['-', '+', '*'])
            && rest.chars().next().is_some_and(char::is_whitespace)
        {
            content = rest.trim_start();
            continue;
        }
        let digit_end = content.bytes().take_while(u8::is_ascii_digit).count();
        if digit_end > 0
            && content
                .as_bytes()
                .get(digit_end)
                .is_some_and(|byte| matches!(byte, b'.' | b')'))
            && content[digit_end + 1..]
                .chars()
                .next()
                .is_some_and(char::is_whitespace)
        {
            content = content[digit_end + 1..].trim_start();
            continue;
        }
        break;
    }
    content.starts_with("$$")
}

fn image_label_attribute_after_event(
    markdown: &str,
    event_range: &Range<usize>,
    caption: &str,
) -> Option<(ImageLabelAttribute, Range<usize>)> {
    let line_end = markdown[event_range.end..]
        .find('\n')
        .map_or(markdown.len(), |offset| event_range.end + offset);
    let suffix = &markdown[event_range.end..line_end];
    let leading_whitespace = suffix.len() - suffix.trim_start().len();
    let attribute_source = &suffix[leading_whitespace..];
    if !attribute_source.starts_with("{#fig:") {
        return None;
    }
    let mut quoted = false;
    let mut escaped = false;
    let attribute_end = attribute_source
        .char_indices()
        .find_map(|(index, character)| {
            if character == '"' && !escaped {
                quoted = !quoted;
            }
            let end = (character == '}' && !quoted).then_some(index + character.len_utf8());
            escaped = character == '\\' && !escaped;
            if character != '\\' {
                escaped = false;
            }
            end
        })?;
    let attribute = trailing_label_attribute(&attribute_source[..attribute_end], "fig")?;
    if attribute.start != 0 {
        return None;
    }
    Some((
        ImageLabelAttribute {
            id: attribute.id.to_owned(),
            english: attribute.english.map(str::to_owned),
            caption: caption.to_owned(),
        },
        event_range.end + leading_whitespace..event_range.end + leading_whitespace + attribute.end,
    ))
}

fn prepare_paper_markup(
    markdown: &str,
    options: &PaperMarkupOptions<'_>,
    enable_math: bool,
) -> Result<PreparedPaperMarkup, String> {
    let mut warnings = Vec::new();
    let mut lines = markdown.lines().map(str::to_owned).collect::<Vec<_>>();
    let line_starts = markdown_line_starts(markdown);
    let trailing_newline = markdown.ends_with('\n');
    let mut labels = HashMap::<String, PaperLabel>::new();
    let mut code_lines = HashSet::new();
    let mut note_definition_lines = HashSet::new();
    let mut image_events = Vec::new();
    let mut parsed_headings = Vec::<ParsedHeading>::new();
    let mut table_ranges = Vec::new();
    let mut opaque_ranges = Vec::new();
    let mut pending_image: Option<(Range<usize>, String)> = None;
    let mut pending_heading: Option<ParsedHeading> = None;
    let mut in_note_definition = false;
    let mut display_math_ranges = Vec::new();

    for (event, range) in
        Parser::new_ext(markdown, markdown_options(enable_math)).into_offset_iter()
    {
        match event {
            Event::Start(Tag::FootnoteDefinition(_)) => {
                in_note_definition = true;
                add_markdown_range_lines(
                    &mut note_definition_lines,
                    &line_starts,
                    lines.len(),
                    &range,
                );
            }
            Event::End(TagEnd::FootnoteDefinition) => {
                add_markdown_range_lines(
                    &mut note_definition_lines,
                    &line_starts,
                    lines.len(),
                    &range,
                );
                in_note_definition = false;
            }
            Event::Start(Tag::Heading { level, .. }) if !in_note_definition => {
                let level = match level {
                    HeadingLevel::H1 => 0,
                    HeadingLevel::H2 => 1,
                    HeadingLevel::H3 => 2,
                    HeadingLevel::H4 => 3,
                    HeadingLevel::H5 => 4,
                    HeadingLevel::H6 => 5,
                };
                pending_heading = Some(ParsedHeading {
                    line_index: line_index_for_offset(&line_starts, range.start),
                    level,
                    text: String::new(),
                });
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some(heading) = pending_heading.take() {
                    parsed_headings.push(heading);
                }
            }
            Event::Start(Tag::CodeBlock(_)) | Event::End(TagEnd::CodeBlock) => {
                add_markdown_range_lines(&mut code_lines, &line_starts, lines.len(), &range);
            }
            Event::Code(text) => {
                opaque_ranges.push(range);
                if let Some(heading) = &mut pending_heading {
                    heading.text.push_str(&text);
                }
                if let Some((_, alt)) = &mut pending_image {
                    alt.push_str(&text);
                }
            }
            Event::InlineMath(source) => {
                let source = format!("${source}$");
                if let Some(heading) = &mut pending_heading {
                    heading.text.push_str(&source);
                }
                if let Some((_, alt)) = &mut pending_image {
                    alt.push_str(&source);
                }
            }
            Event::DisplayMath(source) => {
                display_math_ranges.push(range);
                let source = format!("$${source}$$");
                if let Some(heading) = &mut pending_heading {
                    heading.text.push_str(&source);
                }
                if let Some((_, alt)) = &mut pending_image {
                    alt.push_str(&source);
                }
            }
            Event::Html(_) | Event::InlineHtml(_) => {
                opaque_ranges.push(range);
            }
            Event::Start(Tag::Table(_)) if !in_note_definition => table_ranges.push(range),
            Event::Start(Tag::Image { .. }) if !in_note_definition => {
                pending_image = Some((range, String::new()));
            }
            Event::Text(text) => {
                if let Some(heading) = &mut pending_heading {
                    heading.text.push_str(&text);
                }
                if let Some((_, alt)) = &mut pending_image {
                    alt.push_str(&text);
                }
            }
            Event::SoftBreak | Event::HardBreak if pending_heading.is_some() => {
                if let Some(heading) = &mut pending_heading {
                    heading.text.push(' ');
                }
            }
            Event::End(TagEnd::Image) => {
                if let Some((range, alt)) = pending_image.take() {
                    let line_index = line_index_for_offset(&line_starts, range.start);
                    let (attribute, remove_attribute) =
                        image_label_attribute_after_event(markdown, &range, &alt)
                            .map(|(attribute, removal)| {
                                let removal_line =
                                    line_index_for_offset(&line_starts, removal.start);
                                (Some(attribute), Some((removal_line, removal)))
                            })
                            .unwrap_or((None, None));
                    image_events.push(ParsedImage {
                        line_index,
                        attribute,
                        remove_attribute,
                    });
                }
            }
            _ => {}
        }
    }

    let mut image_removals_by_line = HashMap::<usize, Vec<Range<usize>>>::new();
    for image in &image_events {
        if let Some((line_index, range)) = &image.remove_attribute {
            let line_start = line_starts[*line_index];
            image_removals_by_line
                .entry(*line_index)
                .or_default()
                .push(range.start - line_start..range.end - line_start);
        }
    }
    let mut headings = [0usize; 6];
    let headings_by_line = parsed_headings
        .into_iter()
        .map(|heading| (heading.line_index, heading))
        .collect::<HashMap<_, _>>();
    let mut sections_at_line = vec![String::new(); lines.len()];
    let mut current_section = String::new();

    for (index, line) in lines.iter_mut().enumerate() {
        if let Some(removals) = image_removals_by_line.get(&index) {
            for range in removals.iter().rev() {
                if range.end <= line.len() {
                    line.replace_range(range.clone(), "");
                }
            }
        }
        sections_at_line[index] = current_section.clone();
        if code_lines.contains(&index) || note_definition_lines.contains(&index) {
            continue;
        }
        if let Some(heading) = headings_by_line.get(&index) {
            let level = heading.level;
            headings[level] += 1;
            headings[level + 1..].fill(0);
            current_section = headings[0].max(1).to_string();
            if let Some(attribute) = trailing_label_attribute(line, "sec") {
                let number = section_reference_number(options, &headings, heading);
                let printed = format_label(options, "section", &number, &current_section);
                insert_paper_label(
                    &mut labels,
                    "sec",
                    attribute.id,
                    printed,
                    index + 1 + options.source_line_offset,
                )?;
                *line = line[..attribute.start].trim_end().to_owned();
            }
        }
    }

    let mut table_captions = VecDeque::new();
    let mut table_caption_sources = VecDeque::new();
    let mut removed_table_captions = HashSet::new();
    let mut table_lines = HashSet::new();
    for range in &table_ranges {
        add_markdown_range_lines(&mut table_lines, &line_starts, lines.len(), range);
    }
    let mut table_numbers = HashMap::<String, usize>::new();
    for range in &table_ranges {
        let table_line = line_index_for_offset(&line_starts, range.start);
        let last_table_line =
            line_index_for_offset(&line_starts, range.end.saturating_sub(1).max(range.start));
        let caption_line = if lines
            .get(last_table_line)
            .is_some_and(|line| line.trim_start().starts_with("Table:"))
        {
            last_table_line
        } else {
            let mut candidate = last_table_line + 1;
            while lines
                .get(candidate)
                .is_some_and(|line| line.trim().is_empty())
            {
                candidate += 1;
            }
            candidate
        };
        let mut caption = None;
        let mut english = None;
        let mut caption_source_line = None;
        if let Some(line) = lines.get(caption_line)
            && let Some(rest) = line.trim().strip_prefix("Table:")
            && let Some(attribute) = trailing_label_attribute(rest, "tbl")
        {
            let source_line = caption_line + 1 + options.source_line_offset;
            english = attribute.english.map(str::to_owned);
            caption_source_line = Some(source_line);
            let text = rest[..attribute.start].trim();
            let section = sections_at_line[table_line].clone();
            let table_number =
                next_object_number(&mut table_numbers, &section, options.number_by_section);
            let number = display_object_number(options, "table", &table_number, &section);
            let side = *options
                .caption_placements
                .get("table")
                .unwrap_or(&CaptionSide::Top);
            caption = if let Some(native_label) =
                native_caption_label(options, "table", 4, table_number, &section, &mut warnings)
            {
                Some(make_native_number_caption(
                    &native_label,
                    text,
                    attribute.english,
                    side,
                    options.caption_en_layout,
                ))
            } else {
                let printed = format_caption_text(
                    &number,
                    text,
                    attribute.english,
                    options.caption_en_layout,
                );
                Some(make_native_caption(
                    &printed,
                    attribute.english,
                    side,
                    options.caption_en_layout,
                ))
            };
            insert_paper_label(&mut labels, "tbl", attribute.id, number, source_line)?;
            removed_table_captions.insert(caption_line);
        }
        table_captions.push_back(caption.map(|caption| PlannedCaption { caption, english }));
        table_caption_sources.push_back(caption_source_line);
    }

    let mut image_captions = VecDeque::new();
    let mut image_caption_sources = VecDeque::new();
    let mut figure_numbers = HashMap::<String, usize>::new();
    for image in image_events {
        let Some(attribute) = image.attribute else {
            image_captions.push_back(None);
            image_caption_sources.push_back(None);
            continue;
        };
        image_caption_sources.push_back(Some(image.line_index + 1 + options.source_line_offset));
        let section = sections_at_line[image.line_index].clone();
        let figure_number =
            next_object_number(&mut figure_numbers, &section, options.number_by_section);
        let display = display_object_number(options, "figure", &figure_number, &section);
        let side = *options
            .caption_placements
            .get("figure")
            .unwrap_or(&CaptionSide::Bottom);
        let caption = if let Some(native_label) =
            native_caption_label(options, "figure", 3, figure_number, &section, &mut warnings)
        {
            make_native_number_caption(
                &native_label,
                &attribute.caption,
                attribute.english.as_deref(),
                side,
                options.caption_en_layout,
            )
        } else {
            let caption_text = format_caption_text(
                &display,
                &attribute.caption,
                attribute.english.as_deref(),
                options.caption_en_layout,
            );
            make_native_caption(
                &caption_text,
                attribute.english.as_deref(),
                side,
                options.caption_en_layout,
            )
        };
        image_captions.push_back(Some(PlannedCaption {
            caption,
            english: attribute.english,
        }));
        insert_paper_label(
            &mut labels,
            "fig",
            &attribute.id,
            display,
            image.line_index + 1 + options.source_line_offset,
        )?;
    }

    let mut equation_numbers_by_section = HashMap::<String, usize>::new();
    let mut equation_numbers = Vec::new();
    let mut prepared_lines = Vec::with_capacity(lines.len() + 8);
    let mut prepared_source_lines = Vec::with_capacity(lines.len() + 8);
    let mut equation_markers = Vec::new();
    let mut eq_open = false;
    let mut eq_section = String::new();
    let mut marker_index = 0usize;
    for (line_index, mut line) in lines.into_iter().enumerate() {
        if code_lines.contains(&line_index)
            || note_definition_lines.contains(&line_index)
            || removed_table_captions.contains(&line_index)
        {
            prepared_lines.push(if removed_table_captions.contains(&line_index) {
                String::new()
            } else {
                line
            });
            prepared_source_lines.push(line_index + 1 + options.source_line_offset);
            continue;
        }

        let section = sections_at_line[line_index].clone();
        let display_math_count = if table_lines.contains(&line_index) {
            0
        } else {
            markdown_delimiter_count(&line, line_starts[line_index], "$$", &opaque_ranges)
        };
        let mut equation_number_to_append = None;
        if !eq_open && display_math_count > 0 && starts_display_math_block(&line) {
            eq_section = section.clone();
            if display_math_count >= 2 {
                if let Some(attribute) = trailing_label_attribute(&line, "eq") {
                    let source_line = line_index + 1 + options.source_line_offset;
                    if enable_math {
                        require_parsed_display_math_label(
                            &display_math_ranges,
                            &line_starts,
                            line_index,
                            &line,
                            attribute.start,
                            attribute.id,
                            source_line,
                        )?;
                    }
                    let number = next_object_number(
                        &mut equation_numbers_by_section,
                        &eq_section,
                        options.number_by_section,
                    );
                    let display = display_object_number(options, "equation", &number, &eq_section);
                    insert_paper_label(
                        &mut labels,
                        "eq",
                        attribute.id,
                        display.clone(),
                        source_line,
                    )?;
                    line.replace_range(attribute.start..attribute.end, "");
                    equation_number_to_append = Some(display);
                }
            } else {
                eq_open = true;
            }
        } else if eq_open && display_math_count > 0 {
            eq_open = false;
            if let Some(attribute) = trailing_label_attribute(&line, "eq") {
                let source_line = line_index + 1 + options.source_line_offset;
                if enable_math {
                    require_parsed_display_math_label(
                        &display_math_ranges,
                        &line_starts,
                        line_index,
                        &line,
                        attribute.start,
                        attribute.id,
                        source_line,
                    )?;
                }
                let number = next_object_number(
                    &mut equation_numbers_by_section,
                    &eq_section,
                    options.number_by_section,
                );
                let display = display_object_number(options, "equation", &number, &eq_section);
                insert_paper_label(
                    &mut labels,
                    "eq",
                    attribute.id,
                    display.clone(),
                    source_line,
                )?;
                line.replace_range(attribute.start..attribute.end, "");
                equation_number_to_append = Some(display);
            }
        }
        prepared_lines.push(line);
        prepared_source_lines.push(line_index + 1 + options.source_line_offset);
        if let Some(number) = equation_number_to_append {
            let marker = equation_number_marker(&mut marker_index, markdown);
            equation_markers.push((line_index, marker, number));
        }
    }
    for (line_index, marker, number) in equation_markers {
        let Some(line) = prepared_lines.get_mut(line_index) else {
            return Err("equation number marker fell outside the prepared manuscript".to_owned());
        };
        line.push_str(&marker);
        equation_numbers.push((marker, number));
    }

    let mut resolved = prepared_lines.join("\n");
    if trailing_newline {
        resolved.push('\n');
    }
    resolved = replace_paper_references(&resolved, &prepared_source_lines, &labels, enable_math)?;
    for (caption, source_line) in image_captions.iter_mut().zip(image_caption_sources) {
        if let (Some(caption), Some(source_line)) = (caption.as_mut(), source_line) {
            resolve_caption_references(&mut caption.caption, source_line, &labels)?;
        }
    }
    for (caption, source_line) in table_captions.iter_mut().zip(table_caption_sources) {
        if let (Some(caption), Some(source_line)) = (caption.as_mut(), source_line) {
            resolve_caption_references(&mut caption.caption, source_line, &labels)?;
        }
    }

    Ok(PreparedPaperMarkup {
        markdown: resolved,
        plan: PaperMarkupPlan {
            image_captions,
            table_captions,
            source_line_offset: options.source_line_offset,
        },
        equation_numbers,
        warnings,
    })
}

#[derive(Clone)]
struct ImageLabelAttribute {
    id: String,
    english: Option<String>,
    caption: String,
}

struct PaperLabel {
    display: String,
    source_line: usize,
}

fn trailing_label_attribute<'a>(line: &'a str, kind: &str) -> Option<LabelAttribute<'a>> {
    let trimmed_end = line.trim_end();
    let end = trimmed_end.len();
    if !trimmed_end.ends_with('}') {
        return None;
    }
    let start = trimmed_end.rfind("{#")?;
    let content = &trimmed_end[start + 2..end - 1];
    let prefix = format!("{kind}:");
    let id = content.strip_prefix(&prefix)?.split_whitespace().next()?;
    if id.is_empty() || !id.chars().all(is_label_char) {
        return None;
    }
    let english = quoted_attribute(content, "caption_en");
    Some(LabelAttribute {
        start,
        end,
        id,
        english,
    })
}

fn quoted_attribute<'a>(content: &'a str, key: &str) -> Option<&'a str> {
    let start = content.find(&format!("{key}=\""))? + key.len() + 2;
    let rest = &content[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

fn is_label_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':')
}

fn insert_paper_label(
    labels: &mut HashMap<String, PaperLabel>,
    kind: &str,
    id: &str,
    display: String,
    line: usize,
) -> Result<(), String> {
    let label = format!("{kind}:{id}");
    if let Some(first) = labels.get(&label) {
        return Err(format!(
            "duplicate label {label} at source line {line}; first defined at source line {}. Rename one of the labels.",
            first.source_line
        ));
    }
    labels.insert(
        label,
        PaperLabel {
            display,
            source_line: line,
        },
    );
    Ok(())
}

fn format_label(
    options: &PaperMarkupOptions<'_>,
    kind: &str,
    number: &str,
    section: &str,
) -> String {
    options
        .caption_labels
        .get(kind)
        .map(|template| {
            template
                .replace("{section}", section)
                .replace("{n}", number)
        })
        .unwrap_or_else(|| number.to_owned())
}

fn section_reference_number(
    options: &PaperMarkupOptions<'_>,
    headings: &[usize; 6],
    heading: &ParsedHeading,
) -> String {
    let heading_text = heading.text.trim();
    let heading_text = trailing_label_attribute(heading_text, "sec")
        .map_or(heading_text, |attribute| {
            heading_text[..attribute.start].trim_end()
        });
    if let Some(number) = leading_heading_number(heading_text) {
        return number.to_owned();
    }
    if let Some(patterns) = options.section_numbering {
        if let Some(pattern) = patterns.get(heading.level).and_then(|pattern| *pattern) {
            let first = (heading.level + 1).saturating_sub(pattern.depth);
            let mut number = headings[first..=heading.level]
                .iter()
                .map(|count| (*count).max(1).to_string())
                .collect::<Vec<_>>()
                .join(&pattern.separator.to_string());
            number.extend(pattern.suffix);
            return number;
        }
        return heading_text.to_owned();
    }
    headings[..=heading.level]
        .iter()
        .map(|count| (*count).max(1).to_string())
        .collect::<Vec<_>>()
        .join("-")
}

fn leading_heading_number(text: &str) -> Option<&str> {
    let token = text.split_whitespace().next()?;
    let suffix = token.chars().last().filter(|c| matches!(c, '.' | ')'));
    let core = suffix.map_or(token, |last| token.strip_suffix(last).unwrap_or(token));
    let separator = if core.contains('-') { '-' } else { '.' };
    let mut depth = 0;
    for component in core.split(separator) {
        if component.is_empty() || !component.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        depth += 1;
    }
    (depth > 1 || suffix.is_some()).then_some(token)
}

fn display_object_number(
    options: &PaperMarkupOptions<'_>,
    kind: &str,
    number: &usize,
    section: &str,
) -> String {
    let joined = if options.number_by_section && !section.is_empty() {
        format!("{section}-{number}")
    } else {
        number.to_string()
    };
    format_label(options, kind, &joined, section)
}

fn next_object_number(
    counters: &mut HashMap<String, usize>,
    section: &str,
    by_section: bool,
) -> usize {
    let key = if by_section {
        section.to_owned()
    } else {
        String::new()
    };
    let count = counters.entry(key).or_default();
    *count += 1;
    *count
}

fn format_caption_text(
    label: &str,
    caption: &str,
    english: Option<&str>,
    layout: CaptionEnglishLayout,
) -> String {
    let mut text = label.to_owned();
    if !caption.trim().is_empty() {
        text.push(' ');
        text.push_str(caption.trim());
    }
    if layout == CaptionEnglishLayout::SameLineBrackets
        && let Some(english) = english.filter(|value| !value.trim().is_empty())
    {
        text.push_str(" [");
        text.push_str(english.trim());
        text.push(']');
    }
    text
}

struct NativeCaptionLabel {
    kind: u32,
    number: u16,
    prefix: String,
    suffix: String,
}

fn native_caption_label(
    options: &PaperMarkupOptions<'_>,
    role: &str,
    kind: u32,
    number: usize,
    section: &str,
    warnings: &mut Vec<String>,
) -> Option<NativeCaptionLabel> {
    if !options.native_caption_numbers {
        return None;
    }
    if options.number_by_section {
        push_caption_number_warning(
            warnings,
            format!(
                "Native {role} caption numbers stay as typed text because number_by_section restarts the counters. Turn off number_by_section or set native_caption_numbers to false."
            ),
        );
        return None;
    }
    let template = options
        .caption_labels
        .get(role)
        .map(String::as_str)
        .unwrap_or("{n}");
    let Some(number_start) = template.find("{n}") else {
        push_caption_number_warning(
            warnings,
            format!(
                "Native {role} caption numbers stay as typed text because caption_label must contain exactly one {{n}}. Use exactly one {{n}} in caption_label or set native_caption_numbers to false."
            ),
        );
        return None;
    };
    let number_end = number_start + "{n}".len();
    if template[number_end..].contains("{n}") {
        push_caption_number_warning(
            warnings,
            format!(
                "Native {role} caption numbers stay as typed text because caption_label must contain exactly one {{n}}. Use exactly one {{n}} in caption_label or set native_caption_numbers to false."
            ),
        );
        return None;
    }
    let Ok(number) = u16::try_from(number) else {
        push_caption_number_warning(
            warnings,
            format!(
                "Native {role} caption numbers stay as typed text because the number exceeds the HWP auto-number range. Set native_caption_numbers to false to keep the number as typed text."
            ),
        );
        return None;
    };
    Some(NativeCaptionLabel {
        kind,
        number,
        prefix: template[..number_start].replace("{section}", section),
        suffix: template[number_end..].replace("{section}", section),
    })
}

fn push_caption_number_warning(warnings: &mut Vec<String>, warning: String) {
    if !warnings.contains(&warning) {
        warnings.push(warning);
    }
}

fn resolve_caption_references(
    caption: &mut Caption,
    source_line: usize,
    labels: &HashMap<String, PaperLabel>,
) -> Result<(), String> {
    for paragraph in &mut caption.paragraphs {
        let mut resolved_chars = Vec::with_capacity(paragraph.chars.len());
        let mut text_run = String::new();
        let mut changed = false;
        for character in &paragraph.chars {
            if let HwpChar::Text(character) = character {
                text_run.push(*character);
            } else {
                resolve_caption_text_run(
                    &mut resolved_chars,
                    &mut text_run,
                    source_line,
                    labels,
                    &mut changed,
                )?;
                resolved_chars.push(character.clone());
            }
        }
        resolve_caption_text_run(
            &mut resolved_chars,
            &mut text_run,
            source_line,
            labels,
            &mut changed,
        )?;
        if changed {
            paragraph.chars = resolved_chars;
            paragraph.char_shape_runs = vec![(0, CharShapeId(0))];
        }
    }
    Ok(())
}

fn resolve_caption_text_run(
    output: &mut Vec<HwpChar>,
    text_run: &mut String,
    source_line: usize,
    labels: &HashMap<String, PaperLabel>,
    changed: &mut bool,
) -> Result<(), String> {
    if text_run.is_empty() {
        return Ok(());
    }
    let resolved = replace_paper_references_in_text(text_run, source_line, labels, false)?;
    if resolved != *text_run {
        *changed = true;
    }
    output.extend(resolved.chars().map(HwpChar::Text));
    text_run.clear();
    Ok(())
}

fn make_native_caption(
    first_line: &str,
    english: Option<&str>,
    side: CaptionSide,
    layout: CaptionEnglishLayout,
) -> Caption {
    make_native_caption_with_first_paragraph(caption_paragraph(first_line), english, side, layout)
}

fn make_native_number_caption(
    label: &NativeCaptionLabel,
    caption: &str,
    english: Option<&str>,
    side: CaptionSide,
    layout: CaptionEnglishLayout,
) -> Caption {
    let (number_char, number_control) = native_caption_atno(label.kind, label.number);
    let mut chars = label.prefix.chars().map(HwpChar::Text).collect::<Vec<_>>();
    chars.push(number_char);
    chars.extend(label.suffix.chars().map(HwpChar::Text));
    if !caption.trim().is_empty() {
        chars.push(HwpChar::Text(' '));
        chars.extend(caption.trim().chars().map(HwpChar::Text));
    }
    if layout == CaptionEnglishLayout::SameLineBrackets
        && let Some(english) = english.filter(|value| !value.trim().is_empty())
    {
        chars.extend(" [".chars().map(HwpChar::Text));
        chars.extend(english.trim().chars().map(HwpChar::Text));
        chars.push(HwpChar::Text(']'));
    }
    chars.push(HwpChar::CharCtrl(13));
    let paragraph = Paragraph {
        chars,
        char_shape_runs: vec![(0, CharShapeId(0))],
        controls: vec![number_control],
        ..Paragraph::default()
    };
    make_native_caption_with_first_paragraph(paragraph, english, side, layout)
}

fn native_caption_atno(kind: u32, number: u16) -> (HwpChar, Control) {
    let mut data = Vec::with_capacity(12);
    data.extend_from_slice(&kind.to_le_bytes());
    data.extend_from_slice(&number.to_le_bytes());
    data.extend_from_slice(&[0; 6]);
    let mut payload = vec![0u8; 12];
    payload[..4].copy_from_slice(b"onta");
    (
        HwpChar::ExtCtrl {
            code: ctrl_char::AUTO_NUMBER,
            ctrl_id: *b"atno",
            payload,
            ctrl_index: Some(0),
        },
        Control::Generic(GenericControl {
            ctrl_id: *b"atno",
            data,
            paragraph_lists: Vec::new(),
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: Vec::new(),
            equation: None,
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        }),
    )
}

fn make_native_caption_with_first_paragraph(
    first_paragraph: Paragraph,
    english: Option<&str>,
    side: CaptionSide,
    layout: CaptionEnglishLayout,
) -> Caption {
    let mut paragraphs = vec![first_paragraph];
    if layout == CaptionEnglishLayout::NextLine
        && let Some(english) = english.filter(|value| !value.trim().is_empty())
    {
        paragraphs.push(caption_paragraph(english.trim()));
    }
    Caption {
        side,
        direction: CaptionDirection::Horizontal,
        gap: 0,
        width: None,
        last_width: 0,
        paragraphs,
    }
}

fn caption_paragraph(text: &str) -> Paragraph {
    Paragraph {
        chars: text
            .chars()
            .map(HwpChar::Text)
            .chain(std::iter::once(HwpChar::CharCtrl(13)))
            .collect(),
        char_shape_runs: vec![(0, CharShapeId(0))],
        ..Paragraph::default()
    }
}

fn equation_number_marker(marker_index: &mut usize, markdown: &str) -> String {
    *marker_index += 1;
    loop {
        let candidate = format!("AHWP_EQNUM_{:04}", *marker_index);
        if !markdown.contains(&candidate) {
            return candidate;
        }
        *marker_index += 1;
    }
}

fn require_parsed_display_math_label(
    display_math_ranges: &[Range<usize>],
    line_starts: &[usize],
    line_index: usize,
    line: &str,
    attribute_start: usize,
    label: &str,
    source_line: usize,
) -> Result<(), String> {
    let close_offset = line
        .get(..attribute_start)
        .and_then(|before_label| before_label.rfind("$$"))
        .map(|delimiter| line_starts[line_index] + delimiter);
    let is_parsed_display_math = close_offset.is_some_and(|close_offset| {
        display_math_ranges
            .iter()
            .any(|range| range.start <= close_offset && range.end >= close_offset)
    });
    if is_parsed_display_math {
        Ok(())
    } else {
        Err(format!(
            "equation label eq:{label} at source line {source_line} does not follow a complete parsed `$$...$$` display block. Put the label after a complete display equation"
        ))
    }
}

fn replace_equation_number_marker(
    document: &mut Document,
    marker: &str,
    number: &str,
    require_native_equation: bool,
) -> Result<usize, String> {
    let marker_chars = marker.chars().collect::<Vec<_>>();
    let paragraphs = document
        .sections
        .iter()
        .enumerate()
        .flat_map(|(section_index, section)| {
            section
                .paragraphs
                .iter()
                .enumerate()
                .map(move |(paragraph_index, paragraph)| {
                    (section_index, paragraph_index, paragraph)
                })
        });
    let marker_location =
        paragraphs
            .enumerate()
            .find_map(|(order, (section_index, paragraph_index, paragraph))| {
                paragraph
                    .chars
                    .windows(marker_chars.len())
                    .position(|window| {
                        window.iter().zip(&marker_chars).all(|(character, expected)| {
                        matches!(character, HwpChar::Text(actual) if actual == expected)
                    })
                    })
                    .map(|start| (section_index, paragraph_index, start, order))
            });
    let Some((marker_section, marker_paragraph, marker_start, marker_order)) = marker_location
    else {
        return Err(format!(
            "internal paper-build equation number marker {marker} was not found. Re-run the build; if it repeats, report the manuscript equation block"
        ));
    };

    let target = document
        .sections
        .iter()
        .enumerate()
        .flat_map(|(section_index, section)| {
            section
                .paragraphs
                .iter()
                .enumerate()
                .map(move |(paragraph_index, paragraph)| {
                    (section_index, paragraph_index, paragraph)
                })
        })
        .enumerate()
        .filter_map(|(order, (section_index, paragraph_index, paragraph))| {
            let is_adjacent = order == marker_order || order.checked_add(1) == Some(marker_order);
            if !is_adjacent {
                return None;
            }
            let is_block_equation = paragraph.controls.iter().any(|control| {
                matches!(control, Control::Generic(generic)
                    if generic.equation.as_ref().is_some_and(|equation| !equation.inline))
            });
            let already_numbered = paragraph.chars.iter().any(|character| {
                matches!(
                    character,
                    HwpChar::InlineCtrl {
                        code: ctrl_char::TAB,
                        ..
                    }
                )
            });
            (is_block_equation && !already_numbered).then_some((
                section_index,
                paragraph_index,
                order,
            ))
        })
        .last();
    let target = target.or_else(|| {
        (!require_native_equation).then_some((marker_section, marker_paragraph, marker_order))
    });
    let Some((target_section, target_paragraph, target_order)) = target else {
        return Err(format!(
            "numbered display equation at marker {marker} did not produce a native block equation. Put the labeled formula in a `$$...$$` display block"
        ));
    };

    let replacement = std::iter::once(HwpChar::InlineCtrl {
        code: ctrl_char::TAB,
        payload: vec![0; 12],
    })
    .chain(number.chars().map(HwpChar::Text))
    .collect::<Vec<_>>();
    if target_order == marker_order {
        let paragraph = &mut document.sections[target_section].paragraphs[target_paragraph];
        paragraph
            .chars
            .splice(marker_start..marker_start + marker_chars.len(), replacement);
        return Ok(paragraph_order_index(
            document,
            target_section,
            target_paragraph,
        ));
    }

    let marker_block = &mut document.sections[marker_section].paragraphs[marker_paragraph];
    marker_block
        .chars
        .splice(marker_start..marker_start + marker_chars.len(), []);
    let marker_is_empty = marker_block.controls.is_empty()
        && marker_block.extras.is_empty()
        && marker_block.chars.iter().all(|character| match character {
            HwpChar::CharCtrl(13) => true,
            HwpChar::Text(character) => character.is_whitespace(),
            _ => false,
        });
    if marker_is_empty {
        document.sections[marker_section]
            .paragraphs
            .remove(marker_paragraph);
    }

    let paragraph = &mut document.sections[target_section].paragraphs[target_paragraph];
    let position = paragraph
        .chars
        .iter()
        .rposition(|character| matches!(character, HwpChar::CharCtrl(13)))
        .unwrap_or(paragraph.chars.len());
    paragraph.chars.splice(position..position, replacement);
    Ok(paragraph_order_index(
        document,
        target_section,
        target_paragraph,
    ))
}

fn paragraph_order_index(
    document: &Document,
    section_index: usize,
    paragraph_index: usize,
) -> usize {
    document.sections[..section_index]
        .iter()
        .map(|section| section.paragraphs.len())
        .sum::<usize>()
        + paragraph_index
}

fn replace_paper_references(
    markdown: &str,
    source_lines: &[usize],
    labels: &HashMap<String, PaperLabel>,
    enable_math: bool,
) -> Result<String, String> {
    let line_starts = markdown_line_starts(markdown);
    let mut edits = Vec::<(Range<usize>, String)>::new();
    let mut in_code_block = false;
    for (event, range) in
        Parser::new_ext(markdown, markdown_options(enable_math)).into_offset_iter()
    {
        match event {
            Event::Start(Tag::CodeBlock(_)) => in_code_block = true,
            Event::End(TagEnd::CodeBlock) => in_code_block = false,
            Event::Text(_) if !in_code_block => {
                let line_index = line_index_for_offset(&line_starts, range.start);
                let source_line = source_lines
                    .get(line_index)
                    .copied()
                    .unwrap_or(line_index + 1);
                let source = &markdown[range.clone()];
                let replaced = replace_paper_references_in_text(source, source_line, labels, true)?;
                if replaced != source {
                    edits.push((range, replaced));
                }
            }
            _ => {}
        }
    }

    let mut output = String::with_capacity(markdown.len());
    let mut cursor = 0usize;
    for (range, replacement) in edits {
        debug_assert!(cursor <= range.start, "text event ranges must not overlap");
        output.push_str(&markdown[cursor..range.start]);
        output.push_str(&replacement);
        cursor = range.end;
    }
    output.push_str(&markdown[cursor..]);
    Ok(output)
}

fn replace_paper_references_in_text(
    text: &str,
    source_line: usize,
    labels: &HashMap<String, PaperLabel>,
    escape_markdown: bool,
) -> Result<String, String> {
    let mut output = String::with_capacity(text.len());
    let mut cursor = 0usize;
    while cursor < text.len() {
        let rest = &text[cursor..];
        if rest.starts_with('@') {
            let Some(colon) = rest.find(':') else {
                output.push('@');
                cursor += 1;
                continue;
            };
            let kind = &rest[1..colon];
            if !matches!(kind, "fig" | "tbl" | "eq" | "sec") {
                output.push('@');
                cursor += 1;
                continue;
            }
            let id_start = cursor + colon + 1;
            let mut id_end = text[id_start..]
                .char_indices()
                .find_map(|(offset, c)| (!is_label_char(c)).then_some(id_start + offset))
                .unwrap_or(text.len());
            if id_end == id_start {
                output.push('@');
                cursor += 1;
                continue;
            }
            let mut key = &text[cursor + 1..id_end];
            let mut display = labels.get(key);
            while display.is_none()
                && id_end > id_start
                && matches!(text.as_bytes()[id_end - 1], b'.' | b':' | b'-')
            {
                id_end -= 1;
                key = &text[cursor + 1..id_end];
                display = labels.get(key);
            }
            let Some(display) = display else {
                return Err(format!(
                    "undefined reference @{key} at source line {source_line}; define it with {{#{key}}} on a figure, table, equation or heading, or correct the reference"
                ));
            };
            if escape_markdown {
                output.push_str(&escape_markdown_literal(&display.display));
            } else {
                output.push_str(&display.display);
            }
            cursor = id_end;
            continue;
        }
        let c = rest.chars().next().expect("non-empty suffix");
        output.push(c);
        cursor += c.len_utf8();
    }
    Ok(output)
}

pub(crate) fn escape_markdown_literal(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        if character == '\\' {
            escaped.push_str("\\\\");
        } else if character.is_ascii_punctuation() {
            escaped.push('\\');
            escaped.push(character);
        } else {
            escaped.push(character);
        }
    }
    escaped
}

#[cfg(test)]
mod official_depth_limit_tests {
    use super::{
        MarkdownImportOptions, OfficialPreset, from_markdown_report, normalize_authored_list_start,
        validate_authored_list_item,
    };

    fn nested_markdown(depth: usize) -> String {
        (0..depth)
            .map(|level| format!("{}1. level {}", "   ".repeat(level), level + 1))
            .collect::<Vec<_>>()
            .join("\n")
            + "\n"
    }

    fn nested_html(depth: usize) -> String {
        let mut html = String::new();
        for level in 1..=depth {
            html.push_str(&format!("<ol><li>level {level}"));
        }
        for _ in 0..depth {
            html.push_str("</li></ol>");
        }
        html
    }

    fn official_options() -> MarkdownImportOptions<'static> {
        MarkdownImportOptions {
            preset: Some(OfficialPreset::Gian),
            ..Default::default()
        }
    }

    #[test]
    fn official_depth_limit() {
        assert!(from_markdown_report(&nested_markdown(8), &official_options()).is_ok());
        assert_eq!(
            from_markdown_report(&nested_markdown(9), &official_options()).unwrap_err(),
            "authored list depth 9 exceeds maximum 8"
        );
    }

    #[test]
    fn embedded_html_official_depth_limit() {
        assert!(from_markdown_report(&nested_html(8), &official_options()).is_ok());
        assert_eq!(
            from_markdown_report(&nested_html(9), &official_options()).unwrap_err(),
            "authored list depth 9 exceeds maximum 8"
        );
    }

    #[test]
    fn ordered_list_start_outside_u32_is_hard_error() {
        assert_eq!(
            normalize_authored_list_start(u64::from(u32::MAX)).unwrap(),
            u32::MAX
        );
        let error = normalize_authored_list_start(u64::from(u32::MAX) + 1)
            .expect_err("ordered-list start above u32 must fail");
        assert!(error.contains("exceeds maximum"), "{error}");
        assert!(validate_authored_list_item(u32::MAX, 1).is_ok());
        assert!(validate_authored_list_item(u32::MAX, 2).is_err());
    }

    #[test]
    fn empty_markdown_and_mixed_html_order_remain_valid() {
        let (empty, _) = from_markdown_report("", &official_options()).unwrap();
        assert_eq!(empty.sections[0].paragraphs.len(), 1);

        let input = "before\n\n<ol><li>inside</li></ol>\n\nafter\n";
        let (document, _) = from_markdown_report(input, &official_options()).unwrap();
        let text: String = document.sections[0]
            .paragraphs
            .iter()
            .flat_map(|paragraph| paragraph.chars.iter())
            .filter_map(|character| match character {
                hwp_model::HwpChar::Text(value) => Some(*value),
                _ => None,
            })
            .collect();
        let before = text.find("before").unwrap();
        let inside = text.find("inside").unwrap();
        let after = text.find("after").unwrap();
        assert!(before < inside && inside < after, "text order: {text}");
    }
}

/// Char shape ID layout (must match default_header). from_html uses the same palette.
pub(crate) mod shapes {
    pub const NORMAL: u16 = 0;
    pub const BOLD: u16 = 1;
    pub const ITALIC: u16 = 2;
    pub const BOLD_ITALIC: u16 = 3;
    /// H1~H6 → 4~9
    pub const HEADING_BASE: u16 = 4;
    /// Hyperlink display text (blue + underline)
    pub const HYPERLINK: u16 = 10;
    /// Strikethrough combinations (body/bold/italic/bold+italic + strike) → 11~14
    pub const STRIKE: u16 = 11;
    pub const BOLD_STRIKE: u16 = 12;
    pub const ITALIC_STRIKE: u16 = 13;
    pub const BOLD_ITALIC_STRIKE: u16 = 14;
    /// Inline code (HCR Dotum + light-gray shading) → 15
    pub const CODE: u16 = 15;
}

/// Index of HCR Dotum in the default_header font table (for inline code). HCR Batang=0.
const FONT_DOTUM: u16 = 1;

/// Border/fill ID layout: 1·2 = no border (default/reference), 3 = solid 0.12mm.
pub(crate) const TABLE_BORDER_FILL: u16 = 3;

/// Cell LIST_HEADER vertical alignment = center (bits5-6=1 → 0x20). Nearly all genuine Hancom
/// table cells (work_report·color_fill·corpus measurements) set this bit. Leaving it 0 (top)
/// makes the hwp5 writer emit it as-is, so cell content sticks to the top (top margin < bottom
/// margin). The hwpx writer emits vertAlign="CENTER" as a constant, so hwpx output is unaffected.
pub(crate) const CELL_VALIGN_CENTER: u32 = 0x20;

/// Body area width (A4 default margins, HWPUNIT). from_html's table width calculation uses the same basis.
pub(crate) const BODY_WIDTH: i32 = 42520;

/// Number of border/fill entries `default_header()` creates (`none, none, solid, blockquote,
/// code-block`). A new entry appended after `default_header()` returns is referenced as this
/// count's 1-based successor (Pitfall 1) — mirrors `BASE_PARA_SHAPES` for `header.border_fills`.
pub(crate) const BASE_BORDER_FILLS: u16 = 5;

/// The base "no spacing" table-cell `ParaShape` (index 0 of `default_header()`'s `para_shapes`,
/// shared by the default paragraph and every table cell). Extracted so `style::style_table` can
/// clone it as the base for centered header/narrow-column `ParaShape`s without needing the
/// fully-assembled document header, which does not exist yet while a table is being built during
/// markdown import.
pub(crate) fn table_cell_para_shape() -> ParaShape {
    ParaShape {
        attr1: 0x180,
        line_spacing_old: 160,
        border_fill_id: 2,
        line_spacing: 160,
        ..ParaShape::default()
    }
}

/// Default document header for `hwp new` — minimal configuration comparable to a blank Hancom document.
pub fn default_header() -> hwp_model::DocHeader {
    // Body HCR Batang 10pt (1000 HWPUNIT). Heading size = body × ratio (1800/1500/1300/1200/1100/1100).
    let body = 1000;
    let h = |factor: i32| (body * factor) / 100;
    let mut header = hwp_model::DocHeader::default();
    for fonts in header.fonts.iter_mut().take(LANG_COUNT) {
        *fonts = vec![
            FaceName {
                name: "함초롬바탕".to_string(),
                // Hancom's integrity check expects a default font name (attr bit5, 0x20) for font
                // substitution. The healthy sample hello_world.hwp's 'HCR Batang' has
                // default_name="HCR Batang", attr=0x21. attr low 0x01 = font type TTF (table 20).
                // emit_face_name automatically ORs the 0x20 bit.
                attr: 0x01,
                default_name: Some("HCR Batang".to_string()),
                ..FaceName::default()
            },
            // Index 1 = HCR Dotum (gothic/sans-serif) — for inline code. The renderer also draws
            // real glyphs with the bundled fonts/ HCRDotum. Both writers (hwp5 emit_face_name
            // loop, hwpx write_fontfaces) emit the whole per-slot fonts and the ID_MAPPINGS count
            // is also derived from len, so they stay consistent.
            FaceName {
                name: "함초롬돋움".to_string(),
                attr: 0x01,
                default_name: Some("HCR Dotum".to_string()),
                ..FaceName::default()
            },
        ];
    }

    let base = CharShape {
        base_size: 1000,
        ratios: [100; LANG_COUNT],
        rel_sizes: [100; LANG_COUNT],
        // The shade color (shade_color) must be 0xFFFFFFFF = 'none' marker. The default 0 is
        // interpreted by Hancom as 'opaque black shading (character background highlight)',
        // drawing a black bar on every character cell so the (black) text becomes invisible on
        // top of it — the cause of the 'black bar' in round-14 field testing. Healthy samples
        // (ganada.hwp 5.1.1.0, hello_world.hwp 5.1.0.1) all have shade_color=0xFFFFFFFF,
        // shadow_gap=(10,10), shadow_color≈0xC0C0C0.
        // (face_id=0 is harmless — hello_world also has char_shape[0].face_ids=0 and renders fine.)
        shade_color: 0xFFFF_FFFF,
        shadow_color: 0x00C0_C0C0,
        shadow_gap: (10, 10),
        ..CharShape::default()
    };
    let cs = |size: i32, bold: bool, italic: bool| CharShape {
        base_size: size,
        attr: u32::from(bold) << 1 | u32::from(italic),
        ..base.clone()
    };
    header.char_shapes = vec![
        cs(body, false, false),  // 0 body
        cs(body, true, false),   // 1 bold
        cs(body, false, true),   // 2 italic
        cs(body, true, true),    // 3 bold+italic
        cs(h(180), true, false), // 4 H1
        cs(h(150), true, false), // 5 H2
        cs(h(130), true, false), // 6 H3
        cs(h(120), true, false), // 7 H4
        cs(h(110), true, false), // 8 H5
        cs(h(110), true, false), // 9 H6
        // 10 hyperlink: blue (COLORREF 0x00BBGGRR=RGB(0,0,255)) + underline type 1.
        // Same rule as field.rs::hyperlink_char_shape — required for Hancom to recognize/display it as a link.
        CharShape {
            base_size: body,
            text_color: 0x00FF_0000,
            underline_color: 0x00FF_0000,
            attr: 1 << 2,
            ..base.clone()
        },
    ];
    // 11~14 strikethrough combinations. The exporter (markdown.rs) detects strikethrough via
    // CharShape.strike (explicit flag), so a strike=true dedicated char shape is needed for `~~`
    // to round-trip. hwp5 does not write strike as a byte (no effect); hwpx emits <hh:strikeout SOLID>.
    let cs_strike = |bold: bool, italic: bool| CharShape {
        base_size: body,
        attr: u32::from(bold) << 1 | u32::from(italic),
        strike: true,
        ..base.clone()
    };
    header.char_shapes.push(cs_strike(false, false)); // 11 strikethrough
    header.char_shapes.push(cs_strike(true, false)); // 12 bold+strikethrough
    header.char_shapes.push(cs_strike(false, true)); // 13 italic+strikethrough
    header.char_shapes.push(cs_strike(true, true)); // 14 bold+italic+strikethrough
    // 15 inline code: HCR Dotum (face_id=1) + light-gray shading (0xF0F0F0). Hancom draws
    // shade_color as a character background highlight, giving code spans a gray background
    // (contrast with 0xFFFFFFFF='none').
    header.char_shapes.push(CharShape {
        base_size: body,
        face_ids: [FONT_DOTUM; LANG_COUNT],
        shade_color: 0x00F0_F0F0,
        ..base.clone()
    });

    // Tab definitions — Hancom's 3 default left/center/right auto tabs. Healthy samples
    // (hello_world etc. 5.1.0.1) all have these 3, and every PARA_SHAPE references tab_def_id=0.
    // Leaving it empty creates a dangling reference and Hancom rejects the file as
    // 'corrupted/tampered'.
    // 8 bytes each: attr u32(0/1/2) + count i16=0 + reserved u16 (spec table 36, count=0→8B).
    header.tab_defs = vec![
        hwp_model::RawEntry {
            data: vec![0, 0, 0, 0, 0, 0, 0, 0],
            children: Vec::new(),
        },
        hwp_model::RawEntry {
            data: vec![1, 0, 0, 0, 0, 0, 0, 0],
            children: Vec::new(),
        },
        hwp_model::RawEntry {
            data: vec![2, 0, 0, 0, 0, 0, 0, 0],
            children: Vec::new(),
        },
    ];
    // Semantic copy used by the HWPX writer/renderer. Fills left/center/right auto tab attrs in
    // the same order as the raw TAB_DEF so user meaning is not lost to defaults on cross-save.
    header.tab_stops = vec![
        hwp_model::TabDef {
            attr: 0,
            items: Vec::new(),
        },
        hwp_model::TabDef {
            attr: 1,
            items: Vec::new(),
        },
        hwp_model::TabDef {
            attr: 2,
            items: Vec::new(),
        },
    ];

    // 0 default/table cell (justify, no spacing), 1 heading (left + top/bottom spacing),
    // 2 body (justify + bottom spacing).
    //
    // Body paragraphs get bottom spacing (spacing_bottom) so md output looks like a real document
    // with separated paragraphs. Table cells use 0 (no spacing) so cells do not grow
    // unnecessarily — flush_paragraph_inner distinguishes the two by the presence of self.table.
    //
    // PARA_SHAPE[0] of healthy samples (ganada.hwp 5.1.1.0, hello_world.hwp 5.1.0.1) is
    // attr1=0x180 (bit 7 serializes as HWPX KEEP_WORD and allows glyph wrapping in the
    // measured Hangul text, plus bit 8 for the line grid), line_spacing_old=160,
    // border_fill_id=2. These are the reference values for when Hancom recomputes body line
    // layout; 0 (our previous value) makes the line grid/line-break basis diverge from healthy
    // samples. The direct cause of the black bar is the char_shape shade color, but we match the
    // healthy sample bytes so Hancom stays safe when it re-lays out lines. (BodyText's
    // PARA_LINE_SEG cache is filled by the synthesizer.)
    let base_para = table_cell_para_shape();
    header.para_shapes = vec![
        base_para.clone(),
        ParaShape {
            attr1: 0x180 | (1 << 2), // healthy attr1 + left align
            spacing_top: 600,
            spacing_bottom: 300,
            ..base_para.clone()
        },
        ParaShape {
            spacing_bottom: 600, // body paragraph bottom spacing
            ..base_para.clone()
        },
        // 3 blockquote: left indent + left bar (border_fill 1-based id 4).
        ParaShape {
            attr1: 0x180 | (1 << 2),
            margin_left: 3000,
            border_fill_id: 4,
            spacing_top: 300,
            spacing_bottom: 300,
            ..base_para.clone()
        },
        // 4 code block: left/right indent + gray background (border_fill 1-based id 5).
        ParaShape {
            attr1: 0x180 | (1 << 2),
            margin_left: 2500,
            margin_right: 2500,
            border_fill_id: 5,
            spacing_top: 300,
            spacing_bottom: 300,
            ..base_para
        },
    ];

    header.styles = vec![Style {
        name: "바탕글".to_string(),
        english_name: "Normal".to_string(),
        ..Style::default()
    }];
    for n in 1..=6u16 {
        header.styles.push(Style {
            name: format!("개요 {n}"),
            english_name: format!("Outline {n}"),
            para_shape: ParaShapeId(1),
            char_shape: CharShapeId(shapes::HEADING_BASE + n - 1),
            ..Style::default()
        });
    }

    let none = BorderFill {
        diagonal: BorderLine {
            line_type: 1,
            width: 0,
            color: 0,
        },
        ..BorderFill::default()
    };
    let solid_line = BorderLine {
        line_type: 1,
        width: 1,
        color: 0,
    }; // solid 0.12mm black
    header.border_fills = vec![
        none.clone(),
        none,
        BorderFill {
            sides: [solid_line; 4],
            diagonal: BorderLine {
                line_type: 1,
                width: 0,
                color: 0,
            },
            ..BorderFill::default()
        },
        // 3 (1-based id 4) blockquote: left gray bar (1.5mm), other sides none. Hancom draws hwpx
        // paragraph borders thinner than hwp5, so raised 1.0mm→1.5mm to stay crisp in hwpx too.
        BorderFill {
            sides: [
                BorderLine {
                    line_type: 1,
                    width: 11,
                    color: 0x0080_8080,
                },
                BorderLine::default(),
                BorderLine::default(),
                BorderLine::default(),
            ],
            ..BorderFill::default()
        },
        // 4 (1-based id 5) code block: light-gray background + thin gray border.
        BorderFill {
            sides: [BorderLine {
                line_type: 1,
                width: 0,
                color: 0x00C0_C0C0,
            }; 4],
            fill_type: 1,
            bg_color: Some(0x00F0_F0F0),
            ..BorderFill::default()
        },
    ];
    header
}

/// Converts markdown text into a document (existing signature — relative-path images keep alt after a warning).
pub fn from_markdown(md: &str) -> Document {
    from_markdown_with(md, &MarkdownImportOptions::default())
}

/// Variant that takes options. If `base_dir` is set, embeds relative-path images (`![](fig.png)`).
/// Remote URLs, missing files, and unsupported formats keep only the alt text in the body after a warning (stderr).
pub fn from_markdown_with(md: &str, opts: &MarkdownImportOptions) -> Document {
    let (doc, warnings, hard_error, ..) = from_markdown_inner(md, opts, true, None, None, false);
    print_warnings(&warnings);
    if let Some(e) = hard_error {
        // Infallible entry point — the sandbox violation still surfaces on stderr, but the
        // document build itself cannot fail here. Fail-closed callers use the report variants.
        print_warnings(&[e]);
    }
    doc
}

/// Variant for part fragments — does not touch section/column definition (secd/cold) injection.
/// The block is grafted into the middle of a composed document, so injecting a section definition
/// would split the document in two. Used by `hwp fill --set name=@part.md` (template + part filling).
pub fn from_markdown_blocks(md: &str, opts: &MarkdownImportOptions) -> Document {
    let (doc, warnings, hard_error, ..) = from_markdown_inner(md, opts, false, None, None, false);
    print_warnings(&warnings);
    if let Some(e) = hard_error {
        // Same policy as from_markdown_with — see there.
        print_warnings(&[e]);
    }
    doc
}

/// Warnings (image failures, etc.) go to stderr (document generation itself succeeds).
fn print_warnings(warnings: &[String]) {
    for w in warnings {
        eprintln!("경고: {w}");
    }
}

/// Like [`from_markdown_with`], but also returns the import warnings (image failures, HTML block
/// contract violations, ...) instead of only printing them to stderr. Lets callers (`hwp new`,
/// MCP `hwp_new`) surface them in their reports. A sandbox violation (image reference outside
/// the `roots` option, #56) is a hard error and fails the import with `Err`.
pub fn from_markdown_report(
    md: &str,
    opts: &MarkdownImportOptions,
) -> Result<(Document, Vec<String>), String> {
    let (doc, warnings, hard_error, ..) = from_markdown_inner(md, opts, true, None, None, false);
    match hard_error {
        Some(error) => Err(error),
        None => Ok((doc, warnings)),
    }
}

/// Like [`from_markdown_report`], with the original LaTeX and emitted HWP script for review.
pub fn from_markdown_report_with_math(
    md: &str,
    opts: &MarkdownImportOptions,
) -> Result<(Document, Vec<String>, Vec<MathConversion>), String> {
    let (doc, warnings, hard_error, conversions, _) =
        from_markdown_inner(md, opts, true, None, None, true);
    match hard_error {
        Some(e) => Err(e),
        None => Ok((doc, warnings, conversions)),
    }
}

/// [`from_markdown_blocks`] variant that also returns the import warnings. A sandbox violation
/// (image reference outside the `roots` option, #56) is a hard error (`Err`).
pub fn from_markdown_blocks_report(
    md: &str,
    opts: &MarkdownImportOptions,
) -> Result<(Document, Vec<String>), String> {
    let (doc, warnings, hard_error, ..) = from_markdown_inner(md, opts, false, None, None, false);
    match hard_error {
        Some(e) => Err(e),
        None => Ok((doc, warnings)),
    }
}

/// Import manuscript blocks without the default Markdown heading numbering.
pub fn from_manuscript_blocks_report(
    md: &str,
    opts: &MarkdownImportOptions,
) -> Result<(Document, Vec<String>), String> {
    let (doc, warnings, hard_error, ..) = from_markdown_inner(
        md,
        opts,
        false,
        Some(HeadingNumbering::Unnumbered),
        None,
        false,
    );
    match hard_error {
        Some(error) => Err(error),
        None => Ok((doc, warnings)),
    }
}

/// Import paper markup with math disabled, preserving dollar-delimited text as Markdown text.
/// Equation labels are recognized before any math parser, so `{#eq:...}` remains stable
/// when callers opt into an equation dialect with [`from_paper_manuscript_blocks_report_with_math`].
pub fn from_paper_manuscript_blocks_report(
    md: &str,
    opts: &MarkdownImportOptions,
    markup: &PaperMarkupOptions<'_>,
) -> Result<(Document, Vec<String>, Vec<usize>), String> {
    from_paper_manuscript_blocks_report_without_math(md, opts, markup)
}

/// Level 5 and 6 headings of a Markdown body, with each heading's source text (#832).
///
/// Read from the parser events with the importer's options, so a `#####` line inside a code
/// block, an HTML block or a comment does not count. The text is the heading's source line
/// without its `#` markers, closing `#` sequence and a trailing `{#sec:...}` label the importer
/// takes off, so math and other inline markup read as written. Headings inside footnote
/// definitions are skipped: those are never written to the body. Nothing is imported and no asset is read.
pub fn deep_headings(markdown: &str) -> Vec<(u16, String)> {
    let mut headings = Vec::new();
    let mut footnote_depth = 0usize;
    for (event, range) in Parser::new_ext(markdown, markdown_options(true)).into_offset_iter() {
        let level = match event {
            Event::Start(Tag::FootnoteDefinition(_)) => {
                footnote_depth += 1;
                continue;
            }
            Event::End(TagEnd::FootnoteDefinition) => {
                footnote_depth = footnote_depth.saturating_sub(1);
                continue;
            }
            // A footnote definition is never written to the body.
            Event::Start(Tag::Heading { level, .. }) if footnote_depth == 0 => level,
            _ => continue,
        };
        let level = match level {
            HeadingLevel::H5 => 5,
            HeadingLevel::H6 => 6,
            _ => continue,
        };
        let line = markdown[range].lines().next().unwrap_or_default().trim();
        let mut text = line.trim_start_matches('#').trim();
        // In the importer's order: a `{#sec:...}` label at the end of the source line comes off
        // first (only a label its own parser accepts), then the closing `#` sequence.
        if let Some(label) = trailing_label_attribute(text, "sec") {
            text = text[..label.start].trim_end();
        }
        let closing = text.trim_end_matches('#');
        if closing.len() < text.len() && (closing.is_empty() || closing.ends_with(' ')) {
            text = closing.trim_end();
        }
        headings.push((level, text.to_owned()));
    }
    headings
}

/// Import paper markup without enabling Markdown math events. Dollar-delimited text stays literal.
pub fn from_paper_manuscript_blocks_report_without_math(
    md: &str,
    opts: &MarkdownImportOptions,
    markup: &PaperMarkupOptions<'_>,
) -> Result<(Document, Vec<String>, Vec<usize>), String> {
    let ((document, warnings, equation_number_paragraphs, _), _) =
        from_paper_manuscript_blocks_report_inner(md, opts, markup, false, false)?;
    Ok((document, warnings, equation_number_paragraphs))
}

pub type PaperManuscriptMathReport = (Document, Vec<String>, Vec<usize>, Vec<MathConversion>);

/// Paper-manuscript importer with line-aware source and converted HWP scripts for review.
pub fn from_paper_manuscript_blocks_report_with_math(
    md: &str,
    opts: &MarkdownImportOptions,
    markup: &PaperMarkupOptions<'_>,
) -> Result<PaperManuscriptMathReport, String> {
    from_paper_manuscript_blocks_report_inner(md, opts, markup, true, false)
        .map(|(report, _)| report)
}

/// Import a manuscript for venue reference checks. Resolve labels in the original
/// captions before suppressing Markdown image loads and fallback alt text in the entry list.
pub fn paper_reference_document(
    md: &str,
    opts: &MarkdownImportOptions<'_>,
    markup: &PaperMarkupOptions<'_>,
    enable_math: bool,
) -> Result<Document, String> {
    from_paper_manuscript_blocks_report_inner(md, opts, markup, enable_math, true)
        .map(|(report, _)| report)
        .map(|(document, _, _, _)| document)
}

fn reference_body(markdown: &str, math: bool) -> String {
    let mut output = String::with_capacity(markdown.len());
    let mut cursor = 0;
    let options = markdown_options(math);
    for (event, range) in Parser::new_ext(markdown, options).into_offset_iter() {
        if range.start >= cursor && matches!(event, Event::Start(Tag::Image { .. })) {
            output.push_str(&markdown[cursor..range.start]);
            output.push_str("![]()");
            cursor = range.end;
        }
    }
    output.push_str(&markdown[cursor..]);
    output
}

/// Import a manuscript and retain the captions of emitted objects for venue lint.
pub fn import_paper_with_captions(
    md: &str,
    opts: &MarkdownImportOptions,
    markup: &PaperMarkupOptions<'_>,
    enable_math: bool,
) -> Result<(PaperManuscriptMathReport, Vec<WrittenCaption>), String> {
    from_paper_manuscript_blocks_report_inner(md, opts, markup, enable_math, false)
}

fn from_paper_manuscript_blocks_report_inner(
    md: &str,
    opts: &MarkdownImportOptions,
    markup: &PaperMarkupOptions<'_>,
    enable_math: bool,
    for_references: bool,
) -> Result<(PaperManuscriptMathReport, Vec<WrittenCaption>), String> {
    let PreparedPaperMarkup {
        markdown,
        plan,
        equation_numbers,
        warnings: mut markup_warnings,
    } = prepare_paper_markup(md, markup, enable_math)?;
    let markdown = if for_references {
        reference_body(&markdown, enable_math)
    } else {
        markdown
    };
    let (mut document, mut warnings, hard_error, conversions, captions) = from_markdown_inner(
        &markdown,
        opts,
        false,
        Some(HeadingNumbering::Unnumbered),
        Some(plan),
        enable_math,
    );
    if let Some(error) = hard_error {
        return Err(error);
    }
    warnings.append(&mut markup_warnings);
    let mut equation_number_paragraphs = Vec::new();
    for (marker, number) in equation_numbers {
        equation_number_paragraphs.push(replace_equation_number_marker(
            &mut document,
            &marker,
            &number,
            enable_math,
        )?);
    }
    Ok((
        (document, warnings, equation_number_paragraphs, conversions),
        captions,
    ))
}

fn convert_math_source(
    source: &str,
    source_line: usize,
    inline: bool,
    mode: MathMode,
    conversions: &mut Vec<MathConversion>,
    hard_error: &mut Option<String>,
) -> String {
    if mode == MathMode::HwpScript {
        return source.to_owned();
    }
    match parse_latex_math(source, source_line) {
        Ok(tokens) => {
            let hwp_script = render_hwp_script(&tokens);
            conversions.push(MathConversion {
                source_latex: source.to_owned(),
                hwp_script: hwp_script.clone(),
                source_line,
                inline,
            });
            hwp_script
        }
        Err(error) => {
            hard_error.get_or_insert_with(|| format!("{LATEX_MATH_ERROR_PREFIX} {error}"));
            String::new()
        }
    }
}

#[cfg(test)]
mod math_error_tests {
    use super::{LATEX_MATH_ERROR_PREFIX, is_latex_math_conversion_error};

    #[test]
    fn latex_remedy_classification_uses_the_dedicated_error_prefix() {
        assert!(is_latex_math_conversion_error(
            "LaTeX math conversion failed: unsupported LaTeX command \\unknown at source line 3"
        ));
        assert!(!is_latex_math_conversion_error(
            "image path /tmp/LaTeX/plot.png is outside the manuscript directory"
        ));
        assert!(!is_latex_math_conversion_error(
            LATEX_MATH_ERROR_PREFIX.trim_end_matches(':')
        ));
    }
}

/// Returns the document and the import warnings, plus the first sandbox violation if any.
/// The build never aborts mid-way: a rejected image is dropped like a soft failure and the
/// violation is reported through the third tuple element, so the infallible entry points can
/// still return a document (only reachable with a non-empty `roots` option).
type ImportResult = (
    Document,
    Vec<String>,
    Option<String>,
    Vec<MathConversion>,
    Vec<WrittenCaption>,
);

fn from_markdown_inner(
    md: &str,
    opts: &MarkdownImportOptions,
    inject: bool,
    heading_override: Option<HeadingNumbering>,
    paper_markup: Option<PaperMarkupPlan>,
    enable_math: bool,
) -> ImportResult {
    let options = markdown_options(enable_math);
    // Math conversion happens before note extraction and body traversal so equations in footnotes
    // follow the same dialect and the report preserves their original source.
    let line_starts = markdown_line_starts(md);
    let line_offset = paper_markup
        .as_ref()
        .map_or(0, |plan| plan.source_line_offset);
    let mut math_conversions = Vec::new();
    let mut math_error = None;
    let mut in_image_alt = false;
    let events: Vec<(Event, usize)> = Parser::new_ext(md, options)
        .into_offset_iter()
        .map(|(event, range)| {
            let source_line = line_index_for_offset(&line_starts, range.start) + 1 + line_offset;
            let event = match event {
                event @ Event::Start(Tag::Image { .. }) => {
                    in_image_alt = true;
                    event
                }
                event @ Event::End(TagEnd::Image) => {
                    in_image_alt = false;
                    event
                }
                Event::InlineMath(source) if in_image_alt => {
                    Event::Text(format!("${source}$").into())
                }
                Event::DisplayMath(source) if in_image_alt => {
                    Event::Text(format!("$${source}$$").into())
                }
                Event::InlineMath(source) => {
                    let source_latex = source.to_string();
                    let script = convert_math_source(
                        &source_latex,
                        source_line,
                        true,
                        opts.math_mode,
                        &mut math_conversions,
                        &mut math_error,
                    );
                    Event::InlineMath(script.into())
                }
                Event::DisplayMath(source) => {
                    let source_latex = source.to_string();
                    let script = convert_math_source(
                        &source_latex,
                        source_line,
                        false,
                        opts.math_mode,
                        &mut math_conversions,
                        &mut math_error,
                    );
                    Event::DisplayMath(script.into())
                }
                other => other,
            };
            (event, source_line)
        })
        .collect();

    // 1) Pre-render footnote/endnote definition bodies (reused by references).
    let note_bodies = collect_note_bodies(&events, opts.base_dir, opts.roots);

    // 2) Body processing.
    let mut b = Builder {
        note_bodies: note_bodies.bodies,
        bin_streams: note_bodies.bin_streams,
        warnings: note_bodies.warnings,
        hard_error: math_error.or(note_bodies.hard_error),
        base_dir: opts.base_dir.map(Path::to_path_buf),
        roots: opts.roots.to_vec(),
        // The preset selects the heading number ladder; no preset keeps the section ladder.
        heading_numbering: heading_override.unwrap_or_else(|| {
            opts.preset
                .map_or(HeadingNumbering::Section, OfficialPreset::heading_numbering)
        }),
        table_placement: opts.table_placement,
        image_captions: paper_markup
            .as_ref()
            .map(|plan| plan.image_captions.clone())
            .unwrap_or_default(),
        table_captions: paper_markup
            .map(|plan| plan.table_captions)
            .unwrap_or_default(),
        ..Builder::default()
    };
    for (event, source_line) in &events {
        b.source_line = Some(*source_line);
        b.event(event.clone());
    }
    b.flush_html(); // closes any block HTML left in the buffer
    b.flush_paragraph();
    number_authored_notes(&mut b.paragraphs);

    if b.paragraphs.is_empty() {
        // Close even an empty document with one paragraph. The writer guarantees the paragraph-end char.
        b.paragraphs.push(Paragraph::default());
    }
    // Splice leading frames in front of the body BEFORE section-control injection, so the
    // leading table becomes paragraph 0 and receives secd/cold/pgnp (D-02/D-03; Pattern 5 —
    // inject_section_controls does not inspect the paragraph it decorates).
    if let Some(fields) = opts.frames {
        let leading = crate::frames::leading_frames(fields);
        if !leading.is_empty() {
            b.paragraphs.splice(0..0, leading);
        }
    }
    if inject {
        // Inject section/column definitions into the first paragraph — prerequisite for hwp5/Hancom compatibility
        inject_section_controls(&mut b.paragraphs[0], opts.preset, opts.page_margins);
    }

    // Merges the para shapes and numbering/bullet definitions created for lists into the header.
    let mut header = default_header();
    header.char_shapes.extend(b.extra_char_shapes);
    header.para_shapes.extend(b.extra_para_shapes);
    header.border_fills.extend(b.extra_border_fills);
    for slot in &mut header.fonts {
        slot.extend(b.extra_fonts.iter().cloned());
    }
    header.numbering_levels = b.numbering_levels;
    header.bullet_chars = b.bullet_chars;
    if let Some(preset) = opts.preset {
        official::apply_profile(&mut header, preset);
    }
    // Splice trailing frames after the body AND after `apply_profile` — `apply_profile`
    // overwrites every existing char shape's `base_size` by table position (official.rs), so a
    // 22pt bold shape allocated before it would be immediately clobbered back to the profile's
    // body size. Allocating (value-deduped) after profile sizing keeps the frame's own typography
    // (D-02/D-03/D-04). The `끝.` guard inspects `b.paragraphs` as assembled so far.
    if let Some(fields) = opts.frames {
        let trailing = crate::frames::trailing_frames(
            fields,
            &b.paragraphs,
            &mut header.para_shapes,
            &mut header.char_shapes,
        );
        b.paragraphs.extend(trailing);
    }

    (
        Document {
            meta: DocMeta {
                source_format: "markdown".to_string(),
                source_version: String::new(),
            },
            metadata: Default::default(),
            header,
            sections: vec![Section {
                paragraphs: b.paragraphs,
                extras: Vec::new(),
            }],
            bin_streams: b.bin_streams,
            hwpx_settings_xml: None,
            hwpx_version_xml: None,
            hwpx_preview_image: None,
            hwp5_xml_template: Vec::new(),
            hwp5_doc_history: Vec::new(),
            hwpx_extra_entries: Vec::new(),
            hwpx_bin_manifest: Vec::new(),
            hwpx_opf_extra_items: Vec::new(),
            hwpx_section_xmlns: Vec::new(),
        },
        b.warnings,
        b.hard_error,
        math_conversions,
        b.written_captions,
    )
}

/// Whether a footnote/endnote label is an endnote (`eN`) — symmetric with the exporter's convention of writing endnotes as `[^eN]`.
fn is_endnote_label(label: &str) -> bool {
    label
        .strip_prefix('e')
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

struct CollectedNoteBodies {
    bodies: HashMap<String, Vec<Paragraph>>,
    hard_error: Option<String>,
    bin_streams: Vec<BinStream>,
    warnings: Vec<String>,
}

/// Pre-renders footnote/endnote definition (`[^N]: body`) blocks into label→body paragraphs.
/// Pre-collection is needed because a reference (`[^N]`) can appear before its definition.
fn collect_note_bodies(
    events: &[(Event, usize)],
    base_dir: Option<&Path>,
    roots: &[PathBuf],
) -> CollectedNoteBodies {
    let mut map = HashMap::new();
    let mut hard_error = None;
    let mut bin_streams = Vec::new();
    let mut warnings = Vec::new();
    let mut note_index = 0usize;
    let mut i = 0;
    while i < events.len() {
        let Event::Start(Tag::FootnoteDefinition(label)) = &events[i].0 else {
            i += 1;
            continue;
        };
        // Collects inner events up to the matching End (definitions do not nest, but guard by depth).
        let mut depth = 1usize;
        let start = i + 1;
        let mut j = start;
        while j < events.len() {
            match &events[j].0 {
                Event::Start(Tag::FootnoteDefinition(_)) => depth += 1,
                Event::End(TagEnd::FootnoteDefinition) => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            j += 1;
        }
        note_index += 1;
        let mut sub = Builder {
            base_dir: base_dir.map(Path::to_path_buf),
            roots: roots.to_vec(),
            image_name_prefix: Some(format!("md_note_{note_index}")),
            ..Builder::default()
        };
        for (ev, source_line) in &events[start..j] {
            sub.source_line = Some(*source_line);
            sub.event(ev.clone());
        }
        sub.flush_html();
        sub.flush_paragraph();
        if hard_error.is_none() {
            hard_error = sub.hard_error.take();
        }
        bin_streams.append(&mut sub.bin_streams);
        warnings.append(&mut sub.warnings);
        let mut body = sub.paragraphs;
        if body.is_empty() {
            body.push(note_body_para());
        }
        // Note bodies cannot reference list para shapes (output of a sub-builder that is not
        // merged), so reset them to the default body shape (lists inside notes are unsupported in v1 — text only).
        for p in &mut body {
            if p.para_shape.0 >= BASE_PARA_SHAPES {
                p.para_shape = ParaShapeId(2);
            }
        }
        map.insert(label.to_string(), body);
        i = j + 1;
    }
    CollectedNoteBodies {
        bodies: map,
        hard_error,
        bin_streams,
        warnings,
    }
}

/// Gives every authored footnote/endnote its own number, the way Hancom stores it: the first body
/// paragraph opens with an `atno` (kind 1 footnote, 2 endnote; DIGIT with suffix `)`, the
/// `footNotePr`/`endNotePr` default this header writes) followed by a space. Genuine `kt.hwpx`
/// notes carry exactly `<hp:autoNum num="N" numType="FOOTNOTE">` + DIGIT `)` + `" 각주 예시 N"`.
/// The renderer draws only that number (rule B19, #672), so a note without it would show none.
/// Footnotes and endnotes count separately in source order, notes in table cells included. That
/// stored value is ahwp's own choice, not a Hancom order for cell notes (#677): the renderer
/// prints the number it computes for the body marker instead, so the two always agree. A note
/// whose first paragraph already holds an atno keeps it.
pub(crate) fn number_authored_notes(paragraphs: &mut [Paragraph]) {
    let mut counters = [0u16; 2];
    number_notes_in(paragraphs, &mut counters);
}

fn number_notes_in(paragraphs: &mut [Paragraph], counters: &mut [u16; 2]) {
    for para in paragraphs {
        for control in &mut para.controls {
            match control {
                Control::Table(t) => {
                    for cell in &mut t.cells {
                        number_notes_in(&mut cell.paragraphs, counters);
                    }
                }
                Control::Generic(g) if matches!(&g.ctrl_id, b"fn  " | b"en  ") => {
                    let slot = usize::from(g.ctrl_id == *b"en  ");
                    counters[slot] = counters[slot].saturating_add(1);
                    let kind = slot as u32 + 1;
                    if let Some(first) = g
                        .paragraph_lists
                        .first_mut()
                        .and_then(|l| l.paragraphs.first_mut())
                    {
                        prepend_note_number(first, kind, counters[slot]);
                    }
                }
                _ => {}
            }
        }
    }
}

fn prepend_note_number(para: &mut Paragraph, kind: u32, number: u16) {
    let has_atno = para
        .controls
        .iter()
        .any(|c| matches!(c, Control::Generic(g) if g.ctrl_id == *b"atno"));
    if has_atno {
        return;
    }
    // atno payload (한글문서파일형식 5.0 §4.3.10.5): props = kind | DIGIT(0) << 4, number, user,
    // prefix, suffix `)`.
    let mut data = Vec::with_capacity(12);
    data.extend_from_slice(&kind.to_le_bytes());
    for value in [number, 0, 0, u16::from(b')')] {
        data.extend_from_slice(&value.to_le_bytes());
    }
    let mut payload = vec![0u8; 12];
    payload[..4].copy_from_slice(b"onta");
    para.chars.splice(
        0..0,
        [
            HwpChar::ExtCtrl {
                code: ctrl_char::AUTO_NUMBER,
                ctrl_id: *b"atno",
                payload,
                ctrl_index: Some(0),
            },
            HwpChar::Text(' '),
        ],
    );
    para.controls.insert(
        0,
        Control::Generic(GenericControl {
            ctrl_id: *b"atno",
            data,
            paragraph_lists: Vec::new(),
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: Vec::new(),
            equation: None,
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        }),
    );
    // 9 WCHAR inserted (8 for the control, 1 for the space): shift every run but the first.
    for (i, run) in para.char_shape_runs.iter_mut().enumerate() {
        if i > 0 || run.0 > 0 {
            run.0 += 9;
        }
    }
    if para.char_shape_runs.first().is_none_or(|r| r.0 != 0) {
        let id = para.char_shape_runs.first().map_or(CharShapeId(0), |r| r.1);
        para.char_shape_runs.insert(0, (0, id));
    }
    para.line_segs.clear();
    crate::field::relink_ctrl_index(para);
}

/// Empty footnote/endnote body paragraph (satisfies the mandatory 1 char-shape run invariant).
fn note_body_para() -> Paragraph {
    Paragraph {
        char_shape_runs: vec![(0, CharShapeId(0))],
        ..Paragraph::default()
    }
}

/// Builds a footnote/endnote anchor pair — FOOTNOTE_ENDNOTE ExtCtrl (code 17) + fn/en
/// GenericControl carrying the body paragraph list. Shared by the md path (push_footnote) and
/// the HTML fragment path (fnref marker reattachment, #47). `ctrl_index` is the caller's control
/// slot; relink_ctrl_index at paragraph flush does the final reassignment.
pub(crate) fn footnote_anchor(
    label: &str,
    body: Vec<Paragraph>,
    ctrl_index: u32,
) -> (HwpChar, Control) {
    let ctrl_id = if is_endnote_label(label) {
        *b"en  "
    } else {
        *b"fn  "
    };
    // Anchor: ExtCtrl (code 17). First 4B of the 12B payload = reversed ctrl_id (same convention as other anchors).
    let mut payload = vec![0u8; 12];
    let mut rev = ctrl_id;
    rev.reverse();
    payload[..4].copy_from_slice(&rev);
    let ch = HwpChar::ExtCtrl {
        code: ctrl_char::FOOTNOTE_ENDNOTE,
        ctrl_id,
        payload,
        ctrl_index: Some(ctrl_index),
    };
    let control = Control::Generic(GenericControl {
        ctrl_id,
        data: Vec::new(),
        paragraph_lists: vec![ParagraphList {
            header_data: Vec::new(),
            paragraphs: body,
        }],
        extras: Vec::new(),
        raw_children: Vec::new(),
        gso_shapes: Vec::new(),
        equation: None,
        column_def: None,
        caption: None,
        hwpx_raw_xml: None,
        chart: None,
        container_box: None,
    });
    (ch, control)
}

#[derive(Default)]
struct Builder {
    paragraphs: Vec<Paragraph>,
    // current paragraph state
    chars: Vec<HwpChar>,
    runs: Vec<(u32, CharShapeId)>,
    controls: Vec<Control>, // extended controls of the current paragraph (hyperlinks, etc.)
    wchar_pos: u32,
    style: u16,
    bold: bool,
    italic: bool,
    strike: bool,              // strikethrough span (`~~`)
    underline: bool,           // underline span (inline HTML `<u>`)
    sup: bool,                 // superscript span (inline HTML `<sup>`)
    sub: bool,                 // subscript span (inline HTML `<sub>`)
    in_code: bool,             // inline code span (`code` — HCR Dotum + shading)
    in_link: bool,             // hyperlink display text span (blue + underline)
    link_end: Option<HwpChar>, // FIELD_END char to emit when the link ends
    in_blockquote: u32,        // blockquote nesting depth (>0 means a quote paragraph)
    in_codeblock: bool,        // code block span (gray background paragraph)
    heading: Option<u16>,      // 1..=6
    // Heading number ladder (#125): `section` numbers H1~H3 as 1. / 1-1. / 1-1-1. (dotted join of
    // ancestor counters); `official` leaves H1 unnumbered (document title) and numbers H2~H5 as
    // Ⅰ. / 1. / 가. / 1) with per-level counters. If a heading already starts with a number
    // (1. / Ⅰ. / hangul.), the prefix is omitted (prevents double numbering).
    heading_numbering: HeadingNumbering,
    h_counters: [u32; 5],
    pending_heading_num: Option<String>,
    section_para_shape: Option<u16>, // para shape index for H2/H3 indent (left 2000)
    // Outdent para shapes for body paragraphs starting with gaejo-style symbols (□·○) (allocated once per symbol).
    symbol_para_shapes: HashMap<char, u16>,
    // table collection state
    table: Option<TableBuilder>,
    written_captions: Vec<WrittenCaption>,
    image_captions: VecDeque<Option<PlannedCaption>>,
    table_captions: VecDeque<Option<PlannedCaption>>,
    // list state — per-level frame stack (nested); item paragraphs get the head para shape.
    list_stack: Vec<ListFrame>,
    rejected_list_depths: usize,
    // para shapes created for lists (header index BASE_PARA_SHAPES~) and numbering/bullet definitions (0~).
    extra_para_shapes: Vec<ParaShape>,
    // border/fill entries created for table header shading (header index BASE_BORDER_FILLS+1~,
    // 1-based on-disk id — Pitfall 1). Merged into header.border_fills the same way
    // extra_para_shapes merges into header.para_shapes (D-07/D-08).
    extra_border_fills: Vec<BorderFill>,
    numbering_levels: Vec<Vec<NumLevel>>,
    bullet_chars: Vec<char>,
    // footnotes/endnotes: pre-collected definition bodies (label→paragraphs) + definition block skip depth.
    note_bodies: HashMap<String, Vec<Paragraph>>,
    skip_note_def: u32,
    // images: relative-path base directory + embedded binaries + warnings + alt suppression state.
    base_dir: Option<PathBuf>,
    /// Source line of the event currently being processed, when imported from Markdown.
    source_line: Option<usize>,
    /// Sandbox roots for image containment (MCP `--root`, #56). Empty = no check.
    roots: Vec<PathBuf>,
    /// Optional image-name namespace for footnote sub-builders. Keeps their streams unique
    /// before the body image count is known.
    image_name_prefix: Option<String>,
    /// First sandbox violation (image reference outside `roots`) — a hard import error that
    /// fails the report variants, never degraded to an alt-text warning (#56).
    hard_error: Option<String>,
    bin_streams: Vec<BinStream>,
    warnings: Vec<String>,
    // HTML blocks (tables/images — contract docs/design/18): buffer of consecutive Html events +
    // off-palette char shapes for underline/superscript etc. (allocated once after the palette) + allocation cache.
    html_buf: String,
    html_source_line: Option<usize>,
    extra_char_shapes: Vec<CharShape>,
    html_shape_cache: HashMap<(bool, bool, bool, bool, bool, bool), u16>,
    // Additional fonts restored from `<style>` rules in HTML blocks (contract v2 — extended across all slots).
    extra_fonts: Vec<FaceName>,
    in_image_suppress: bool, // suppresses alt text when image embedding succeeds
    // Table placement switch (#296) — applied to every table this build emits. None keeps
    // the historical default (placement=None on the Table).
    table_placement: Option<TablePlacement>,
}

pub(crate) fn image_root_error(reference: &str, source_line: Option<usize>, cause: &str) -> String {
    image_root_error_with_line_label(reference, source_line, cause, "원본 줄")
}

pub(crate) fn html_image_root_error(
    reference: &str,
    source_line: Option<usize>,
    cause: &str,
) -> String {
    image_root_error_with_line_label(reference, source_line, cause, "HTML 블록 시작 줄")
}

fn image_root_error_with_line_label(
    reference: &str,
    source_line: Option<usize>,
    cause: &str,
    line_label: &str,
) -> String {
    let line = source_line.map_or_else(String::new, |line| format!(" ({line_label} {line})"));
    format!(
        "{cause}: 이미지 참조 '{reference}'{line}. 이미지를 --root 디렉터리 아래로 옮기거나 해당 디렉터리를 --root로 추가하세요"
    )
}

/// One list level (frame). Created per `Start(List)`; items use this head para shape.
struct ListFrame {
    /// Para shape index this list's item paragraphs reference.
    para_shape_id: u16,
    /// Whether an item at this level is currently open (whether to grant the head on paragraph flush).
    item_open: bool,
    /// `Some` for ordered lists; bullets have no numeric range to validate.
    ordered_start: Option<u32>,
    /// Number of observed items, used to reject starts whose subsequent
    /// markers would exceed the representable u32 domain.
    item_count: u32,
}

#[derive(Default)]
struct TableBuilder {
    rows: Vec<Vec<Paragraph>>,
    current_row: Vec<Paragraph>,
    in_head: bool,
    caption: Option<Caption>,
}

impl Builder {
    fn current_shape(&self) -> u16 {
        // Inline code dominates other formatting with HCR Dotum + shading (highest priority).
        if self.in_code {
            return shapes::CODE;
        }
        if self.in_link {
            return shapes::HYPERLINK;
        }
        if let Some(level) = self.heading {
            return shapes::HEADING_BASE + level - 1;
        }
        match (self.bold, self.italic, self.strike) {
            (false, false, false) => shapes::NORMAL,
            (true, false, false) => shapes::BOLD,
            (false, true, false) => shapes::ITALIC,
            (true, true, false) => shapes::BOLD_ITALIC,
            (false, false, true) => shapes::STRIKE,
            (true, false, true) => shapes::BOLD_STRIKE,
            (false, true, true) => shapes::ITALIC_STRIKE,
            (true, true, true) => shapes::BOLD_ITALIC_STRIKE,
        }
    }

    /// Char shape ID for the current state. With underline/superscript mixed in, palette
    /// combinations are insufficient, so allocate once after the palette (extra_char_shapes) (same rule as from_html).
    fn shape_id(&mut self) -> u16 {
        if !self.underline && !self.sup && !self.sub {
            return self.current_shape();
        }
        if self.in_code {
            return shapes::CODE;
        }
        if self.in_link {
            return shapes::HYPERLINK;
        }
        if let Some(level) = self.heading {
            return shapes::HEADING_BASE + level - 1;
        }
        let key = (
            self.bold,
            self.italic,
            self.underline,
            self.strike,
            self.sup,
            self.sub,
        );
        if let Some(&id) = self.html_shape_cache.get(&key) {
            return id;
        }
        let id = crate::from_html::PALETTE_LEN + self.extra_char_shapes.len() as u16;
        let normal = default_header().char_shapes[shapes::NORMAL as usize].clone();
        let mut attr = u32::from(self.bold) << 1 | u32::from(self.italic);
        if self.underline {
            attr |= 1 << 2; // underline type 1 (under the character)
        }
        if self.sup {
            attr |= 1 << 15;
        }
        if self.sub {
            attr |= 1 << 16;
        }
        self.extra_char_shapes.push(CharShape {
            attr,
            strike: self.strike,
            ..normal
        });
        self.html_shape_cache.insert(key, id);
        id
    }

    fn push_text(&mut self, text: &str) {
        let shape = CharShapeId(self.shape_id());
        if self.runs.last().map(|(_, s)| *s) != Some(shape) {
            self.runs.push((self.wchar_pos, shape));
        }
        for c in text.chars() {
            match c {
                // Tab: HWP stores code 9 as an 8-WCHAR inline control (§3.2.3 table 6).
                // Storing it as Text('\t') (1 WCHAR) breaks both hwp5 PARA_TEXT and hwpx <hp:t>,
                // so store it separately as InlineCtrl per the IR invariant.
                '\t' => {
                    self.wchar_pos += 8;
                    self.chars.push(HwpChar::InlineCtrl {
                        code: hwp_model::ctrl_char::TAB,
                        payload: vec![0; 12],
                    });
                }
                // Other C0 control chars (0x00~0x1F) can corrupt the document, so drop them.
                // Markdown newlines are handled separately as SoftBreak/HardBreak events, so only
                // normal text remains in this Text (code block newlines are also split into CharCtrl by push_code_text).
                c if (c as u32) < 0x20 => {}
                c => {
                    self.wchar_pos += c.len_utf16() as u32;
                    self.chars.push(HwpChar::Text(c));
                }
            }
        }
    }

    /// Code block text: preserves line boundaries `\n` as CharCtrl(10) (line break). One trailing
    /// newline is removed to avoid an empty line at the end of the code box (fenced blocks usually end with `\n`).
    fn push_code_text(&mut self, text: &str) {
        let text = text.strip_suffix('\n').unwrap_or(text);
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                self.chars.push(HwpChar::CharCtrl(10));
                self.wchar_pos += 1;
            }
            if !line.is_empty() {
                self.push_text(line);
            }
        }
    }

    fn flush_paragraph(&mut self) {
        self.flush_paragraph_inner(false);
    }

    /// Closes the paragraph. With `force`, creates an empty paragraph even without content.
    ///
    /// A table cell must have at least 1 paragraph (LIST_HEADER nparas≥1). Dropping an empty
    /// markdown cell (`| |`) would leave the cell with no PARA_HEADER at all, making an nparas=0
    /// cell, which Hancom rejects as 'corrupted'. Called with force=true at cell end so even an
    /// empty cell gets an empty paragraph.
    fn flush_paragraph_inner(&mut self, force: bool) {
        if self.chars.is_empty() && self.runs.is_empty() && !force {
            return;
        }
        // Hancom paragraph invariants — paragraph-end char (0x0d), nchars bit31, char_shape run
        // merging, etc. — are applied uniformly by the hwp5 writer (emit_paragraph) across the
        // whole synthesis path (md+hwpx). However, every paragraph must have at least 1
        // PARA_CHAR_SHAPE (genuine full-coverage: PARA_HEADER count == PARA_CHAR_SHAPE count; even
        // empty cell paragraphs hold one (0,id) run). The writer emits no PARA_CHAR_SHAPE at all
        // when char_shape_runs is empty, so empty paragraphs (empty cells made via force, etc.)
        // get one (0, body shape) run filled in here. Missing it makes Hancom reject the file as
        // 'corrupted' and crashes the pyhwp parser too.
        let mut runs = std::mem::take(&mut self.runs);
        if runs.is_empty() {
            runs.push((0, CharShapeId(self.shape_id())));
        }
        // If a list item is open, the head (NUMBER/BULLET) para shape takes precedence.
        // Otherwise: code block→4 (gray background), quote→3 (indent+bar), heading→1,
        // table cell→0 (no spacing), gaejo-style symbol body (□·○)→outdent shape, body→2.
        let symbol = leading_symbol(&self.chars);
        let para_shape = if let Some(id) = self.active_list_para_shape() {
            id
        } else if self.in_codeblock {
            4
        } else if self.in_blockquote > 0 {
            3
        } else if let Some(h) = self.heading {
            // H2/H3 use the indent (SECTION) para shape; other headings use the default heading shape.
            if (2..=3).contains(&h) {
                self.section_para_shape.unwrap_or(1)
            } else {
                1
            }
        } else if self.table.is_some() {
            0
        } else if let Some(sym) = symbol {
            self.symbol_para_shape(sym)
        } else {
            2
        };
        let mut para = Paragraph {
            para_shape: ParaShapeId(para_shape),
            style: StyleId(self.style),
            chars: std::mem::take(&mut self.chars),
            char_shape_runs: runs,
            controls: std::mem::take(&mut self.controls),
            ..Paragraph::default()
        };
        // Links FIELD_START (hyperlink, etc.) ExtCtrl ↔ controls in order of appearance.
        crate::field::relink_ctrl_index(&mut para);
        self.wchar_pos = 0;
        match &mut self.table {
            Some(tb) => tb.current_row.push(para),
            None => self.paragraphs.push(para),
        }
    }

    /// Head para shape of the currently open list item (None if none).
    fn active_list_para_shape(&self) -> Option<u16> {
        self.list_stack
            .last()
            .filter(|f| f.item_open)
            .map(|f| f.para_shape_id)
    }

    /// List entry — closes the parent item paragraph and creates this level's head para shape/definition.
    fn start_list(&mut self, start: Option<u64>) -> Result<(), String> {
        // Close the parent item's paragraph first (e.g. "second" before a nested list).
        self.flush_paragraph();
        let level = validate_official_list_depth(self.list_stack.len() + 1)
            .map_err(|error| error.to_string())?;
        let para_shape_id = match start {
            // Ordered list: numbering definition (the exporter draws markers from numbering_levels) + NUMBER head.
            Some(s) => {
                let start = normalize_authored_list_start(s)?;
                let def_id = self.numbering_levels.len() as u16;
                // Keeps this list level's start number (the exporter reflects start).
                self.numbering_levels
                    .push(authored_ordered_levels(level, start));
                self.push_list_para_shape(2, level, def_id)
            }
            // Bullet list: bullet char + BULLET head. The bullet chars follow the gaejo-style
            // ladder (□ → ○ → - → ·) by depth, saturating at `·` for depth 5+ (#125).
            None => {
                let def_id = self.bullet_chars.len() as u16;
                self.bullet_chars.push(bullet_ladder_char(level));
                self.push_list_para_shape(3, level, def_id)
            }
        };
        self.list_stack.push(ListFrame {
            para_shape_id,
            item_open: false,
            ordered_start: start.map(normalize_authored_list_start).transpose()?,
            item_count: 0,
        });
        Ok(())
    }

    fn end_list(&mut self) {
        self.flush_paragraph();
        self.list_stack.pop();
    }

    /// Inline HTML tags — toggles contract marks (`u`/`s`/`sup`/`sub`/`strong`/`em`) and `<br/>`.
    /// Other tags (arbitrary `<a>`, `<span>`, etc.) are ignored with only a warning.
    fn inline_html_tag(&mut self, h: &str) {
        let tag = h.trim().trim_end_matches('/').to_ascii_lowercase();
        let tag = tag.trim_end_matches('>');
        match tag {
            "<u" => self.underline = true,
            "</u" => self.underline = false,
            "<s" => self.strike = true,
            "</s" => self.strike = false,
            "<sup" => self.sup = true,
            "</sup" => self.sup = false,
            "<sub" => self.sub = true,
            "</sub" => self.sub = false,
            "<strong" | "<b" => self.bold = true,
            "</strong" | "</b" => self.bold = false,
            "<em" | "<i" => self.italic = true,
            "</em" | "</i" => self.italic = false,
            "<br" => {
                self.chars.push(HwpChar::CharCtrl(10));
                self.wchar_pos += 1;
            }
            _ => self
                .warnings
                .push(format!("인라인 HTML 태그 무시: {}", h.trim())),
        }
    }

    /// Parses the block HTML collected in the buffer and merges it into paragraphs (contract
    /// docs/design/18). A parse failure (contract violation) is left as a warning without aborting
    /// document generation — the existing policy of letting markdown conversion itself succeed (same as image failure warnings).
    /// A sandbox violation (image reference outside `roots`, #56) is the exception: it stays a hard error.
    fn flush_html(&mut self) {
        let html = std::mem::take(&mut self.html_buf);
        let source_line = self.html_source_line.take();
        if html.trim().is_empty() {
            return;
        }
        self.flush_paragraph();
        let opts = crate::from_html::HtmlImportOptions {
            base_dir: self.base_dir.as_deref(),
            roots: &self.roots,
            source_line,
            bin_seed: self.bin_streams.len(),
            bin_name_prefix: self.image_name_prefix.as_deref(),
            // fnref markers inside the fragment reattach to the pre-collected GFM bodies (#47).
            note_bodies: Some(&self.note_bodies),
            table_placement: self.table_placement,
            ..Default::default()
        };
        let parsed = crate::from_html::parse_fragment(&html, &opts);
        match parsed {
            Ok(blocks) => self.merge_html_blocks(blocks),
            Err(crate::from_html::FragmentError::Sandbox(e)) => {
                self.hard_error.get_or_insert(e);
            }
            Err(crate::from_html::FragmentError::AuthoredList(error)) => {
                self.hard_error.get_or_insert(error);
            }
            Err(crate::from_html::FragmentError::Contract(e)) => self
                .warnings
                .push(format!("HTML 블록을 무시합니다(계약 위반): {e}")),
        }
    }

    /// Merges from_html output into the current document. Each header collection (para shapes,
    /// numbering/bullet definitions, extra char shapes) indexes from 0, so shift by the offsets before appending.
    fn merge_html_blocks(&mut self, mut blocks: crate::from_html::HtmlBlocks) {
        let ps_off = self.extra_para_shapes.len() as u16;
        let num_off = self.numbering_levels.len() as u16;
        let bul_off = self.bullet_chars.len() as u16;
        let cs_off = self.extra_char_shapes.len() as u16;
        let font_off = self.extra_fonts.len() as u16;
        for mut ps in blocks.extra_para_shapes {
            match (ps.attr1 >> 23) & 0x3 {
                2 => ps.numbering_id += num_off, // numbering definition reference
                3 => ps.numbering_id += bul_off, // bullet definition reference
                _ => {}
            }
            self.extra_para_shapes.push(ps);
        }
        self.numbering_levels.extend(blocks.numbering_levels);
        self.bullet_chars.extend(blocks.bullet_chars);
        // Face id rebase — each fragment's additional fonts start at the same id (default font
        // count~), so they must be shifted by the number of already-merged additional fonts to
        // prevent the second block's shapes from pointing at the first block's fonts (contract v2).
        if font_off > 0 {
            let default_fonts = default_header().fonts[0].len() as u16;
            for shape in &mut blocks.extra_char_shapes {
                for face in &mut shape.face_ids {
                    if *face >= default_fonts {
                        *face += font_off;
                    }
                }
            }
        }
        self.extra_char_shapes.extend(blocks.extra_char_shapes);
        self.extra_fonts.extend(blocks.extra_fonts);
        self.bin_streams.extend(blocks.bin_streams);
        self.warnings.extend(blocks.warnings);
        for mut para in blocks.paragraphs {
            remap_para_ids(&mut para, ps_off, cs_off);
            self.paragraphs.push(para);
        }
    }

    /// Creates a para shape for list items and returns its index.
    /// head_type: 2=number, 3=bullet. HWPX list levels 1..=8 are retained semantically.
    fn push_list_para_shape(&mut self, head_type: u32, level: u16, def_id: u16) -> u16 {
        let idx = BASE_PARA_SHAPES + self.extra_para_shapes.len() as u16;
        // Indent per level (HWPUNIT) — makes nesting visible in Hancom. The exporter's nesting
        // detection is head_level based, so this has no effect on round-trip closure (the margin is for on-screen display).
        let step = 2000i32;
        // Bullet rungs 1-2 reuse the symbol-para spacing (symbol_para_spacing) so list-sourced
        // and legacy paragraph-sourced □/○ rungs render identically (#125).
        let (spacing_top, spacing_bottom) = if head_type == 3 && level <= 2 {
            symbol_para_spacing(level)
        } else {
            (0, 0)
        };
        self.extra_para_shapes.push(ParaShape {
            // Healthy body para shape (0x180: Hangul line-break + line grid) + left align + head type/level.
            // HWP5 has only three persisted level bits. HWPX level 8 stays semantic through
            // `list_level`, while the direct HWP5 writer uses its separately evidenced path.
            attr1: 0x180
                | (1 << 2)
                | (head_type << 23)
                | (u32::from(if level > 7 { 7 } else { level }) << 25),
            margin_left: i32::from(level) * step,
            indent: -step, // outdent: aligns marker and body text
            spacing_top,
            spacing_bottom,
            line_spacing_old: 160,
            line_spacing: 160,
            border_fill_id: 2,
            numbering_id: def_id,
            list_level: (level > 7).then_some(level as u8),
            ..ParaShape::default()
        });
        idx
    }

    /// Creates (once per symbol) an outdent para shape for gaejo-style symbol paragraphs (`□ `·`○ `)
    /// and returns the index. Uses the same margin ladder as push_list_para_shape but does not set
    /// the head (BULLET) bits — the symbol is already in the body text, so Hancom must not draw a marker over it.
    fn symbol_para_shape(&mut self, sym: char) -> u16 {
        if let Some(&id) = self.symbol_para_shapes.get(&sym) {
            return id;
        }
        let step = 2000i32;
        // □=level 1, ○=level 2. The outdent (-step) aligns wrapped lines with the body after the symbol.
        let depth = if sym == '□' { 1 } else { 2 };
        // Paragraph spacing makes □ block boundaries visible — 600 above □ matches the heading (1)
        // spacing_top; the common 300 below matches the heading spacing_bottom convention.
        // Shared with bullet-list rungs 1-2 (symbol_para_spacing, #125).
        let (spacing_top, spacing_bottom) = symbol_para_spacing(depth);
        let idx = BASE_PARA_SHAPES + self.extra_para_shapes.len() as u16;
        self.extra_para_shapes.push(ParaShape {
            attr1: 0x180 | (1 << 2), // healthy body + left align (no head type/level)
            margin_left: i32::from(depth) * step,
            indent: -step,
            spacing_top,
            spacing_bottom,
            line_spacing_old: 160,
            line_spacing: 160,
            border_fill_id: 2,
            ..ParaShape::default()
        });
        self.symbol_para_shapes.insert(sym, idx);
        idx
    }

    /// Adds a native equation control to the current paragraph.
    fn push_equation(&mut self, script: &str, inline: bool) {
        // A top-level display equation gets its own paragraph. Inside a table cell, heading, or
        // list item, keep it with the surrounding content so it cannot split the enclosing block.
        let block_paragraph = !inline
            && self.table.is_none()
            && self.heading.is_none()
            && !self.list_stack.iter().any(|frame| frame.item_open);
        if block_paragraph {
            self.flush_paragraph();
        }
        let index = self.controls.len() as u32;
        let ctrl_id = *b"eqed";
        self.chars.push(HwpChar::ExtCtrl {
            code: ctrl_char::OBJECT,
            ctrl_id,
            payload: crate::field::rev_payload(&ctrl_id),
            ctrl_index: Some(index),
        });
        self.controls.push(Control::Generic(GenericControl {
            ctrl_id,
            data: Vec::new(),
            paragraph_lists: Vec::new(),
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: Vec::new(),
            equation: Some(Box::new(Equation {
                script: script.to_owned(),
                width: 0,
                height: 0,
                inline,
                placement: (!inline).then_some(hwp_model::GsoPlacement {
                    treat_as_char: true,
                    flow_with_text: true,
                    vert_rel_to: 2,
                    horz_rel_to: 3,
                    ..Default::default()
                }),
                ..Equation::authored()
            })),
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        }));
        self.wchar_pos += 8;
        if block_paragraph {
            self.flush_paragraph();
        }
    }

    /// Plants a footnote/endnote reference in the current paragraph — FOOTNOTE_ENDNOTE ExtCtrl
    /// (anchor) + fn/en GenericControl (body paragraph list). The exporter reads this structure to emit `[^N]`.
    fn push_footnote(&mut self, label: &str) {
        let body = self
            .note_bodies
            .get(label)
            .cloned()
            .unwrap_or_else(|| vec![note_body_para()]);
        let idx = self.controls.len() as u32;
        let (ch, control) = footnote_anchor(label, body, idx);
        self.chars.push(ch);
        self.wchar_pos += 8;
        self.controls.push(control);
    }

    /// Embeds an image reference in the current paragraph — a local file is inserted as
    /// BinStream and inline Picture (as-char, natural size) and alt is suppressed; on
    /// failure (remote/missing/unsupported) the alt text is kept after a warning.
    /// A sandbox violation (outside `roots`, #56) is a hard import error instead.
    fn start_image(&mut self, dest_url: &str) {
        let caption = self.image_captions.pop_front().flatten();
        match self.load_image(dest_url) {
            Ok((data, name, w, h)) => {
                let idx = self.controls.len() as u32;
                self.controls.push(Control::Picture(Picture {
                    instance_id: None,
                    common_data: Vec::new(),
                    width: HwpUnit(w.max(1)),
                    height: HwpUnit(h.max(1)),
                    treat_as_char: true, // inline (as-char) placement — the writer synthesizes the shape record
                    z_order: 0,
                    vert_offset: 0,
                    horz_offset: 0,
                    description: None,
                    crop: None,
                    flip: 0,
                    rotation: None,
                    brightness: 0,
                    contrast: 0,
                    effect_flags: 0,
                    effects_raw: Vec::new(),
                    placement: None,
                    caption: caption
                        .map(|c| c.emit(CaptionKind::Figure, &mut self.written_captions)),
                    bin_ref: BinRef::ItemRef(name.clone()),
                    extras: Vec::new(),
                }));
                // gso anchor char (code 11) — same convention as insert_image. relink reassigns ctrl_index.
                self.chars.push(HwpChar::ExtCtrl {
                    code: 11,
                    ctrl_id: *b"gso ",
                    payload: crate::field::rev_payload(b"gso "),
                    ctrl_index: Some(idx),
                });
                self.wchar_pos += 8;
                self.bin_streams.push(BinStream { name, data });
                self.in_image_suppress = true;
            }
            Err(crate::image::ImageOpenError::Hard(cause)) => {
                // Sandbox violation (#56) — a hard import error, never an alt-text fallback.
                self.hard_error
                    .get_or_insert_with(|| image_root_error(dest_url, self.source_line, &cause));
                self.in_image_suppress = false; // keep alt text as the fallback
            }
            Err(crate::image::ImageOpenError::Soft(warn)) => {
                self.warnings.push(warn);
                self.in_image_suppress = false; // keep alt text as the fallback
            }
        }
    }

    /// Resolves an image reference to a local path: the `file://` prefix is stripped, absolute
    /// paths are taken as-is, and relative paths are joined onto `base_dir`. Remote URLs and
    /// base-less relative paths are soft rejections (alt text kept after a warning).
    fn resolve_image_path(&self, dest_url: &str) -> Result<PathBuf, String> {
        let lower = dest_url.to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") {
            return Err(format!(
                "원격 이미지 URL은 지원하지 않습니다(alt 보존): {dest_url}"
            ));
        }
        // Strip the file: scheme prefix and treat it as a local path.
        let raw = dest_url.strip_prefix("file://").unwrap_or(dest_url);
        let path = Path::new(raw);
        if path.is_absolute() {
            Ok(path.to_path_buf())
        } else {
            match &self.base_dir {
                Some(dir) => Ok(dir.join(path)),
                None => Err(format!(
                    "상대 경로 이미지의 기준 디렉터리를 알 수 없습니다(alt 보존): {dest_url}"
                )),
            }
        }
    }

    /// Resolves and reads an image path. On success returns (bytes, bin name, display width, display height).
    /// Only local paths (absolute + relative to base_dir) are allowed — no network dependence on remote URLs.
    /// With sandbox roots set, containment is verified against the opened file handle and the
    /// bytes are read from that same handle; an outside-root reference is a `Hard` error (#56).
    fn load_image(
        &self,
        dest_url: &str,
    ) -> Result<(Vec<u8>, String, i32, i32), crate::image::ImageOpenError> {
        use crate::image::ImageOpenError;
        let resolved = self
            .resolve_image_path(dest_url)
            .map_err(ImageOpenError::Soft)?;
        let soft =
            |e: std::io::Error| format!("이미지 읽기 실패 {}: {e} (alt 보존)", resolved.display());
        let mut file = crate::image::open_image_under_roots(&resolved, &self.roots, soft)?;
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut file, &mut data).map_err(|e| {
            ImageOpenError::Soft(format!(
                "이미지 읽기 실패 {}: {e} (alt 보존)",
                resolved.display()
            ))
        })?;
        if data.is_empty() {
            return Err(ImageOpenError::Soft(format!(
                "빈 이미지 파일(alt 보존): {}",
                resolved.display()
            )));
        }
        // Format detection by magic bytes — unknown (.bin) is treated as unsupported (alt preserved).
        let (ext, _) = crate::image::image_kind(&data);
        if ext == "bin" {
            return Err(ImageOpenError::Soft(format!(
                "지원하지 않는 이미지 형식(alt 보존): {}",
                resolved.display()
            )));
        }
        let (w, h) =
            crate::image::display_size(&data, &crate::image::ImageSize::Natural, BODY_WIDTH);
        let name = match &self.image_name_prefix {
            Some(prefix) => format!("{prefix}_image{}.{ext}", self.bin_streams.len() + 1),
            None => format!("md_image{}.{ext}", self.bin_streams.len() + 1),
        };
        Ok((data, name, w, h))
    }

    fn event(&mut self, event: Event<'_>) {
        // Footnote/endnote definition blocks are pre-collected by collect_note_bodies, so skip
        // them in the body (depth tracking only). All other events are ignored while skipping.
        if let Event::Start(Tag::FootnoteDefinition(_)) = &event {
            self.skip_note_def += 1;
            return;
        }
        if let Event::End(TagEnd::FootnoteDefinition) = &event {
            self.skip_note_def = self.skip_note_def.saturating_sub(1);
            return;
        }
        if self.skip_note_def > 0 {
            return;
        }
        // The block HTML buffer is closed on non-Html events. pulldown wraps each HTML block in
        // Start/End(HtmlBlock), but consecutive blocks like `<style>`+`<table>` must be collected
        // into one fragment for the <style> rules to apply to the following block (contract v2).
        let is_html_seq = matches!(
            event,
            Event::Html(_) | Event::Start(Tag::HtmlBlock) | Event::End(TagEnd::HtmlBlock)
        );
        if is_html_seq {
            if self.html_buf.is_empty() {
                self.html_source_line = self.source_line;
            }
        } else {
            self.flush_html();
        }
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                self.flush_paragraph();
                let n = heading_level(level);
                self.heading = Some(n);
                self.style = n; // "개요 N" style
                // Heading number computation: +1 at this level, reset lower to 0. The section
                // ladder additionally promotes zero upper counters to 1 (dotted join needs every
                // ancestor); the official ladder leaves them at 0 (levels count independently).
                self.pending_heading_num = match self.heading_numbering {
                    HeadingNumbering::Section if n <= 3 => {
                        let i = (n - 1) as usize;
                        self.h_counters[i] += 1;
                        for c in &mut self.h_counters[i + 1..] {
                            *c = 0;
                        }
                        for c in &mut self.h_counters[..i] {
                            if *c == 0 {
                                *c = 1;
                            }
                        }
                        let nums: Vec<String> =
                            self.h_counters[..=i].iter().map(u32::to_string).collect();
                        Some(format!("{}. ", nums.join("-")))
                    }
                    // H1 is the document title and gets no number; H2~H5 get the per-level
                    // official rung. H6 stays unnumbered like the deeper section levels.
                    HeadingNumbering::Official if (2..=5).contains(&n) => {
                        let i = (n - 1) as usize;
                        self.h_counters[i] += 1;
                        for c in &mut self.h_counters[i + 1..] {
                            *c = 0;
                        }
                        Some(official_heading_num(n, self.h_counters[i]))
                    }
                    _ => None,
                };
                // H2/H3 indent para shape (allocated once).
                if (2..=3).contains(&n) && self.section_para_shape.is_none() {
                    let idx = BASE_PARA_SHAPES + self.extra_para_shapes.len() as u16;
                    self.extra_para_shapes.push(ParaShape {
                        attr1: 0x180 | (1 << 2),
                        margin_left: 2000,
                        line_spacing_old: 160,
                        line_spacing: 160,
                        border_fill_id: 2,
                        ..ParaShape::default()
                    });
                    self.section_para_shape = Some(idx);
                }
            }
            Event::End(TagEnd::Heading(_)) => {
                self.flush_paragraph();
                self.heading = None;
                self.style = 0;
                self.pending_heading_num = None;
            }
            Event::Start(Tag::Paragraph) => {}
            Event::End(TagEnd::Paragraph) => self.flush_paragraph(),
            Event::Start(Tag::Strong) => self.bold = true,
            Event::End(TagEnd::Strong) => self.bold = false,
            Event::Start(Tag::Emphasis) => self.italic = true,
            Event::End(TagEnd::Emphasis) => self.italic = false,
            Event::Start(Tag::Strikethrough) => self.strike = true,
            Event::End(TagEnd::Strikethrough) => self.strike = false,
            Event::Text(t) => {
                // Heading number prefix: inserted before the heading's first text (skipped for headings that already have a number).
                if self.heading.is_some()
                    && let Some(num) = self.pending_heading_num.take()
                    && !starts_with_literal_number(&t)
                {
                    self.push_text(&num);
                }
                if self.in_image_suppress {
                    // Image embedded successfully → suppress alt text (the picture replaces it).
                } else if self.in_codeblock {
                    self.push_code_text(&t); // \n in code block text → line break
                } else {
                    self.push_text(&t);
                }
            }
            // ── Inline code (`code`) → HCR Dotum + shading char-shape run ──
            Event::Code(t) => {
                self.in_code = true;
                self.push_text(&t);
                self.in_code = false;
            }
            Event::InlineMath(script) => {
                if self.heading.is_some()
                    && let Some(number) = self.pending_heading_num.take()
                {
                    self.push_text(&number);
                }
                if !self.in_image_suppress {
                    self.push_equation(&script, true);
                }
            }
            Event::DisplayMath(script) => {
                if self.heading.is_some()
                    && let Some(number) = self.pending_heading_num.take()
                {
                    self.push_text(&number);
                }
                if !self.in_image_suppress {
                    self.push_equation(&script, false);
                }
            }
            // ── Image (`![alt](path)`) → inline Picture + BinStream (local paths only) ──
            Event::Start(Tag::Image { dest_url, .. }) => self.start_image(&dest_url),
            Event::End(TagEnd::Image) => self.in_image_suppress = false,
            // ── Footnote/endnote reference (`[^N]`/`[^eN]`) → FOOTNOTE_ENDNOTE ExtCtrl + fn/en control ──
            Event::FootnoteReference(label) => self.push_footnote(&label),
            // ── Hyperlink: [text](url) → %hlk field (FIELD_START + blue-underlined text + FIELD_END) ──
            Event::Start(Tag::Link { dest_url, .. }) => {
                let (start, _end, control) = crate::field::hyperlink_field_parts(&dest_url);
                self.chars.push(start);
                self.wchar_pos += 8; // FIELD_START ExtCtrl = 8 WCHAR
                self.controls.push(control);
                self.in_link = true; // subsequent display text uses the HYPERLINK char shape
                self.link_end = Some(_end);
            }
            Event::End(TagEnd::Link) => {
                if let Some(end) = self.link_end.take() {
                    self.chars.push(end);
                    self.wchar_pos += 8; // FIELD_END InlineCtrl = 8 WCHAR
                }
                self.in_link = false;
            }
            Event::SoftBreak => self.push_text(" "),
            Event::HardBreak => {
                self.chars.push(HwpChar::CharCtrl(10));
                self.wchar_pos += 1;
            }
            // ── Blockquote (> ) → indent + left-bar paragraph (para_shape 3) ──
            Event::Start(Tag::BlockQuote(_)) => {
                self.flush_paragraph();
                self.in_blockquote += 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                self.flush_paragraph();
                self.in_blockquote = self.in_blockquote.saturating_sub(1);
            }
            // ── Code block (```) → gray background paragraph (para_shape 4), line breaks preserved ──
            Event::Start(Tag::CodeBlock(_)) => {
                self.flush_paragraph();
                self.in_codeblock = true;
            }
            Event::End(TagEnd::CodeBlock) => {
                self.flush_paragraph();
                self.in_codeblock = false;
            }
            // ── Ordered/bullet lists → head (NUMBER/BULLET) paragraphs, nesting by level ──
            Event::Start(Tag::List(start)) => match self.start_list(start) {
                Ok(()) => {}
                Err(error) => {
                    self.hard_error.get_or_insert(error.to_string());
                    self.rejected_list_depths += 1;
                }
            },
            Event::End(TagEnd::List(_)) => {
                if self.rejected_list_depths > 0 {
                    self.rejected_list_depths -= 1;
                } else {
                    self.end_list();
                }
            }
            Event::Start(Tag::Item) => {
                if let Some(f) = self.list_stack.last_mut() {
                    if let Some(start) = f.ordered_start {
                        let Some(next_item) = f.item_count.checked_add(1) else {
                            self.hard_error.get_or_insert_with(|| {
                                "authored ordered-list item count exceeds u32 maximum".to_string()
                            });
                            return;
                        };
                        if let Err(error) = validate_authored_list_item(start, next_item) {
                            self.hard_error.get_or_insert(error);
                        } else {
                            f.item_count = next_item;
                        }
                    }
                    f.item_open = true;
                }
            }
            Event::End(TagEnd::Item) => {
                self.flush_paragraph();
                if let Some(f) = self.list_stack.last_mut() {
                    f.item_open = false;
                }
            }
            // ── GFM table ──
            Event::Start(Tag::Table(_)) => {
                self.flush_paragraph();
                self.table = Some(TableBuilder {
                    caption: self
                        .table_captions
                        .pop_front()
                        .flatten()
                        .map(|c| c.emit(CaptionKind::Table, &mut self.written_captions)),
                    ..TableBuilder::default()
                });
            }
            Event::Start(Tag::TableHead) => {
                if let Some(tb) = &mut self.table {
                    tb.in_head = true;
                }
            }
            Event::End(TagEnd::TableHead) => {
                if let Some(tb) = &mut self.table {
                    let row = std::mem::take(&mut tb.current_row);
                    tb.rows.push(row);
                    tb.in_head = false;
                }
            }
            Event::End(TagEnd::TableRow) => {
                if let Some(tb) = &mut self.table {
                    let row = std::mem::take(&mut tb.current_row);
                    tb.rows.push(row);
                }
            }
            Event::Start(Tag::TableCell) => {
                if self.table.as_ref().is_some_and(|tb| tb.in_head) {
                    self.bold = true;
                }
            }
            Event::End(TagEnd::TableCell) => {
                // Even an empty cell must get 1 paragraph (guarantees nparas≥1 + column count consistency).
                self.flush_paragraph_inner(true);
                self.bold = false;
            }
            Event::End(TagEnd::Table) => {
                if let Some(tb) = self.table.take() {
                    self.paragraphs.push(table_paragraph(
                        tb,
                        &mut self.extra_para_shapes,
                        &mut self.extra_border_fills,
                        &mut self.extra_char_shapes,
                        self.table_placement,
                    ));
                }
            }
            // ── Block HTML (tables/images — contract docs/design/18): collect consecutive events in the buffer ──
            Event::Html(h) => self.html_buf.push_str(&h),
            // ── Inline HTML (`<u>`·`<sup>`·`<sub>`·`<s>`·`<br/>`) → mark toggles/line breaks ──
            Event::InlineHtml(h) => self.inline_html_tag(&h),
            _ => {}
        }
    }
}

/// If a paragraph starts with a gaejo-style symbol `□ `/`○ `, returns that symbol. Markdown strips
/// leading line whitespace and flattens the ladder, so only these paragraphs restore the levels
/// via margins (exactly these two prefixes).
/// HTML block merge shift — recursively shifts para shape ids (≥BASE_PARA_SHAPES) and extra char
/// shape ids (≥PALETTE_LEN) (including nested table cells and Generic paragraph lists).
fn remap_para_ids(para: &mut Paragraph, ps_off: u16, cs_off: u16) {
    if para.para_shape.0 >= BASE_PARA_SHAPES {
        para.para_shape.0 += ps_off;
    }
    for (_, id) in &mut para.char_shape_runs {
        if id.0 >= crate::from_html::PALETTE_LEN {
            id.0 += cs_off;
        }
    }
    for control in &mut para.controls {
        match control {
            Control::Table(t) => {
                for cell in &mut t.cells {
                    for p in &mut cell.paragraphs {
                        remap_para_ids(p, ps_off, cs_off);
                    }
                }
            }
            Control::Generic(g) => {
                for list in &mut g.paragraph_lists {
                    for p in &mut list.paragraphs {
                        remap_para_ids(p, ps_off, cs_off);
                    }
                }
                // ID remapping changes the shape references of paragraphs inside the object, so the
                // raw XML is stale.
                g.hwpx_raw_xml = None;
            }
            _ => {}
        }
    }
}

fn leading_symbol(chars: &[HwpChar]) -> Option<char> {
    match (chars.first(), chars.get(1)) {
        (Some(HwpChar::Text(sym @ ('□' | '○'))), Some(HwpChar::Text(' '))) => Some(*sym),
        _ => None,
    }
}

/// Whether a heading already carries a number — condition for skipping the automatic heading
/// number prefix (prevents double numbering): Arabic digits (`1.`), full-width Roman numerals
/// (`Ⅰ.`·`ⅰ.`), Hangul item markers (syllable + `.`/`)`). Numberless word headings are not caught
/// and receive the automatic number as-is.
fn starts_with_literal_number(t: &str) -> bool {
    let mut chars = t.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_digit()
        || ('\u{2160}'..='\u{217F}').contains(&first)
        || (('\u{AC00}'..='\u{D7A3}').contains(&first) && matches!(chars.next(), Some('.' | ')')))
}

fn heading_level(level: HeadingLevel) -> u16 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// Official-ladder heading number for one level (#125): H2 `Ⅰ.`, H3 `1.`, H4 `가.`, H5 `1)`.
/// The counter is the level's own (no ancestor join).
fn official_heading_num(level: u16, n: u32) -> String {
    match level {
        2 => format!("{}. ", fullwidth_roman(n)),
        3 => format!("{n}. "),
        4 => format!(
            "{}. ",
            hwp_model::list::format_number(n, hwp_model::NumFmt::HangulSyllable)
        ),
        _ => format!("{n}) "),
    }
}

/// Fullwidth Roman numeral for the official heading ladder — `Ⅰ` is U+2160, never ASCII `I`.
/// 1..=12 use the precomposed forms (Ⅰ..Ⅻ); larger values compose fullwidth letters, and
/// values beyond the Roman range fall back to decimal (same rule as the IR's list formatter).
fn fullwidth_roman(n: u32) -> String {
    if (1..=12).contains(&n) {
        return char::from_u32(0x215F + n).map_or_else(|| n.to_string(), |c| c.to_string());
    }
    hwp_model::list::format_number(n, hwp_model::NumFmt::RomanUpper)
        .chars()
        .map(|c| match c {
            'I' => 'Ⅰ',
            'V' => 'Ⅴ',
            'X' => 'Ⅹ',
            'L' => 'Ⅼ',
            'C' => 'Ⅽ',
            'D' => 'Ⅾ',
            'M' => 'Ⅿ',
            _ => c,
        })
        .collect()
}

/// Inserts secd/cold extended controls (+ pgnp with a preset) before the first paragraph
/// (including the 8-WCHAR shift per control).
pub(crate) fn inject_section_controls(
    para: &mut Paragraph,
    preset: Option<OfficialPreset>,
    margins: PageMarginOverrides,
) {
    use hwp_model::{Control, GenericControl, SectionDef};
    if para
        .controls
        .iter()
        .any(|c| matches!(c, Control::SectionDef(_)))
    {
        return;
    }
    // Number of extended controls to insert: secd + cold (+ profile page number pgnp).
    let has_page_number = official::has_page_number(preset);
    let n_ctrl = if has_page_number { 3 } else { 2 };
    // Shift existing references
    for ch in &mut para.chars {
        if let HwpChar::ExtCtrl {
            ctrl_index: Some(i),
            ..
        } = ch
        {
            *i += n_ctrl;
        }
    }
    for (pos, _) in &mut para.char_shape_runs {
        *pos += n_ctrl * 8;
    }
    for seg in &mut para.line_segs {
        seg.text_start += n_ctrl * 8;
    }
    let first_shape = para
        .char_shape_runs
        .first()
        .map_or(CharShapeId(0), |(_, id)| *id);
    if para.char_shape_runs.first().map(|(p, _)| *p) != Some(0) {
        para.char_shape_runs.insert(0, (0, first_shape));
    }
    // Merging consecutive same-id runs (e.g. the [(0,0),(16,0)] duplication created by secd/cold
    // insertion) is applied by the writer across the whole synthesis path.

    let mut page = official::page_def(preset);
    margins.apply(&mut page);
    para.controls.insert(
        0,
        Control::SectionDef(SectionDef {
            data: Vec::new(),
            page: Some(page),
            extras: Vec::new(),
            secpr_raw_children: Vec::new(),
            secpr_xmlns: Vec::new(),
            footnote_shape_raw: None,
            endnote_shape_raw: None,
            page_border_fills_raw: Vec::new(),
        }),
    );
    para.controls.insert(
        1,
        Control::Generic(GenericControl {
            ctrl_id: *b"cold",
            data: Vec::new(),
            paragraph_lists: Vec::new(),
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: Vec::new(),
            equation: None,
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        }),
    );
    let ext = |code: u16, ctrl_id: [u8; 4], idx: u32| {
        let mut payload = vec![0u8; 12];
        let mut rev = ctrl_id;
        rev.reverse();
        payload[..4].copy_from_slice(&rev);
        HwpChar::ExtCtrl {
            code,
            ctrl_id,
            payload,
            ctrl_index: Some(idx),
        }
    };
    para.chars.insert(0, ext(2, *b"secd", 0));
    para.chars.insert(1, ext(2, *b"cold", 1));
    if has_page_number {
        // Page number bottom center (pgnp, regulation §10). 12B: props (u32: format DIGIT=0 |
        // position BOTTOM_CENTER=5 <<8) + reserved 6B + sideChar WCHAR — genuine measurement
        // (same layout as hwpx read build_pgnp) has sideChar '-' ("- 1 -" notation).
        let mut data = vec![0u8; 12];
        data[..4].copy_from_slice(&(5u32 << 8).to_le_bytes());
        data[10..12].copy_from_slice(&(u16::from(b'-')).to_le_bytes());
        para.controls.insert(
            2,
            Control::Generic(GenericControl {
                ctrl_id: *b"pgnp",
                data,
                paragraph_lists: Vec::new(),
                extras: Vec::new(),
                raw_children: Vec::new(),
                gso_shapes: Vec::new(),
                equation: None,
                column_def: None,
                caption: None,
                hwpx_raw_xml: None,
                chart: None,
                container_box: None,
            }),
        );
        para.chars.insert(2, ext(21, *b"pgnp", 2));
    }
    // break_type of the section's first paragraph — every single-paragraph sample saved directly
    // by Hancom (ganada·hello_world·outline·bookmark) has 0x03 (bit0 section break + bit1 column
    // break). It is the value Hancom always uses on a 'section first paragraph' carrying secd/cold
    // ExtCtrls; 0x00 breaks header-control consistency and is judged corrupted. (The hwp5
    // round-trip path preserves the original break_type in body_text.rs and does not pass through
    // this function, so the byte-identical gate is unaffected.)
    para.header.break_type = 0x03;
}

/// Turns the collected table into an anchor paragraph (one extended control). `para_shapes`/
/// `border_fills` are the Builder's staging vectors (`extra_para_shapes`/`extra_border_fills`) —
/// merged into `header.para_shapes`/`header.border_fills` after `BASE_PARA_SHAPES`/
/// `BASE_BORDER_FILLS` base entries, which is why those two constants are passed as the offset
/// `style::style_table` needs to compute the final, correct shape/fill ids up front (D-07/D-08).
/// `char_shapes` is the Builder's `extra_char_shapes` staging vector; unlike the para-shape/
/// border-fill offset scheme, `style::style_table` addresses `CharShapeId` with no base offset,
/// so the fixed `PALETTE_LEN`-entry base palette is materialized in front of it before the call
/// and split back off afterward (Pitfall 5: the base palette is always the same fixed entries,
/// so this never duplicates or renumbers anything already relied on elsewhere).
fn table_paragraph(
    tb: TableBuilder,
    para_shapes: &mut Vec<ParaShape>,
    border_fills: &mut Vec<BorderFill>,
    char_shapes: &mut Vec<CharShape>,
    table_placement: Option<TablePlacement>,
) -> Paragraph {
    let rows = tb.rows.len().max(1);
    let cols = tb.rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let row_h = 1700i32; // 10pt text + cell top/bottom margins

    let mut cells = Vec::new();
    for (r, row) in tb.rows.iter().enumerate() {
        for c in 0..cols {
            cells.push(Cell {
                origin: Default::default(),
                list_attr: CELL_VALIGN_CENTER,
                col: c as u16,
                row: r as u16,
                col_span: 1,
                row_span: 1,
                // Placeholder — style::style_table below overwrites every cell's width with the
                // content-proportional value (D-07 rule 2). table_paragraph itself no longer
                // divides BODY_WIDTH evenly across columns.
                width: HwpUnit(0),
                height: HwpUnit(row_h),
                margins: [510, 510, 141, 141],
                border_fill: BorderFillId(TABLE_BORDER_FILL),
                header_tail: Vec::new(),
                // A cell must have at least 1 paragraph (nparas≥1). Slots missing from short rows
                // are filled with empty paragraphs — an nparas=0 cell is treated as corrupted by
                // Hancom. The fill paragraph must also hold 1 PARA_CHAR_SHAPE run (genuine
                // full-coverage invariant; the writer emits no record when char_shape_runs is empty).
                paragraphs: row.get(c).cloned().map_or_else(
                    || {
                        vec![Paragraph {
                            char_shape_runs: vec![(0, CharShapeId(0))],
                            ..Paragraph::default()
                        }]
                    },
                    |p| vec![p],
                ),
            });
        }
    }
    let mut table = Table {
        instance_id: None,
        common_data: Vec::new(),
        placement: None,
        attr: 0,
        rows: rows as u16,
        cols: cols as u16,
        cell_spacing: 0,
        inner_margins: [510, 510, 141, 141],
        row_cell_counts: vec![cols as u16; rows],
        border_fill: BorderFillId(TABLE_BORDER_FILL),
        table_tail: Vec::new(),
        caption: tb.caption,
        cells,
        extras: Vec::new(),
    };
    // #296: an explicit placement switch fills `placement`. That flips the writer's
    // `synthesized` check (common_data empty && placement none), so the synthesized attr
    // defaults (pageBreak=CELL, repeatHeader=1 → attr 0b110) must be set explicitly here
    // to keep today's rendering behaviour.
    if let Some(tp) = table_placement {
        table.placement = Some(tp.gso_placement());
        table.attr = 0b110;
    }

    // D-07: every GFM table gets header shading/centering + content-proportional widths. A GFM
    // table always has exactly one header row (row 0), so header detection is free.
    let mut full_char_shapes = default_header().char_shapes;
    full_char_shapes.extend(char_shapes.iter().cloned());
    crate::style::style_table(
        &mut table,
        1,
        BODY_WIDTH,
        para_shapes,
        BASE_PARA_SHAPES,
        border_fills,
        BASE_BORDER_FILLS,
        &mut full_char_shapes,
    );
    *char_shapes = full_char_shapes.split_off(crate::from_html::PALETTE_LEN as usize);

    let mut payload = vec![0u8; 12];
    payload[..4].copy_from_slice(b" lbt"); // reversed ctrl_id
    Paragraph {
        chars: vec![
            HwpChar::ExtCtrl {
                code: 11,
                ctrl_id: *b"tbl ",
                payload,
                ctrl_index: Some(0),
            },
            HwpChar::CharCtrl(13),
        ],
        char_shape_runs: vec![(0, CharShapeId(0))],
        controls: vec![Control::Table(table)],
        ..Paragraph::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolving_a_caption_reference_keeps_an_existing_atno_control_in_place() {
        let mut payload = vec![0u8; 12];
        payload[..4].copy_from_slice(b"onta");
        let mut data = 3u32.to_le_bytes().to_vec();
        data.extend_from_slice(&1u16.to_le_bytes());
        data.extend_from_slice(&[0; 6]);
        let mut paragraph = Paragraph {
            chars: "<Fig. ".chars().map(HwpChar::Text).collect(),
            char_shape_runs: vec![(0, CharShapeId(0))],
            controls: vec![Control::Generic(GenericControl {
                ctrl_id: *b"atno",
                data,
                paragraph_lists: Vec::new(),
                extras: Vec::new(),
                raw_children: Vec::new(),
                gso_shapes: Vec::new(),
                equation: None,
                column_def: None,
                caption: None,
                hwpx_raw_xml: None,
                chart: None,
                container_box: None,
            })],
            ..Paragraph::default()
        };
        paragraph.chars.push(HwpChar::ExtCtrl {
            code: ctrl_char::AUTO_NUMBER,
            ctrl_id: *b"atno",
            payload,
            ctrl_index: Some(0),
        });
        paragraph
            .chars
            .extend("> See @fig:next".chars().map(HwpChar::Text));
        paragraph.chars.push(HwpChar::CharCtrl(13));
        let mut caption = Caption {
            side: CaptionSide::Bottom,
            direction: CaptionDirection::Horizontal,
            gap: 0,
            width: None,
            last_width: 0,
            paragraphs: vec![paragraph],
        };
        let labels = HashMap::from([(
            "fig:next".to_owned(),
            PaperLabel {
                display: "Fig. 2".to_owned(),
                source_line: 1,
            },
        )]);

        resolve_caption_references(&mut caption, 1, &labels).unwrap();

        let paragraph = &caption.paragraphs[0];
        let atno_index = paragraph
            .chars
            .iter()
            .position(|character| matches!(character, HwpChar::ExtCtrl { ctrl_id, .. } if ctrl_id == b"atno"))
            .expect("the existing atno character survives reference resolution");
        let before = paragraph.chars[..atno_index]
            .iter()
            .filter_map(|character| match character {
                HwpChar::Text(character) => Some(*character),
                _ => None,
            })
            .collect::<String>();
        let after = paragraph.chars[atno_index + 1..]
            .iter()
            .filter_map(|character| match character {
                HwpChar::Text(character) => Some(*character),
                _ => None,
            })
            .collect::<String>();
        assert_eq!(before, "<Fig. ");
        assert_eq!(after, "> See Fig. 2");
        assert!(paragraph.controls.iter().any(
            |control| matches!(control, Control::Generic(generic) if generic.ctrl_id == *b"atno")
        ));
    }

    fn note_numbers(paras: &[Paragraph], out: &mut Vec<(u8, Option<Vec<u8>>, String)>) {
        for p in paras {
            for c in &p.controls {
                match c {
                    Control::Table(t) => {
                        for cell in &t.cells {
                            note_numbers(&cell.paragraphs, out);
                        }
                    }
                    Control::Generic(g) if matches!(&g.ctrl_id, b"fn  " | b"en  ") => {
                        let first = &g.paragraph_lists[0].paragraphs[0];
                        // The number leads the body: first char, first control, first run.
                        let atno = match (first.chars.first(), first.controls.first()) {
                            (
                                Some(HwpChar::ExtCtrl {
                                    code: 18,
                                    ctrl_index: Some(0),
                                    ..
                                }),
                                Some(Control::Generic(a)),
                            ) if a.ctrl_id == *b"atno" => Some(a.data.clone()),
                            _ => None,
                        };
                        assert_eq!(first.char_shape_runs.first().map(|r| r.0), Some(0));
                        let text: String = first
                            .chars
                            .iter()
                            .filter_map(|c| match c {
                                HwpChar::Text(t) => Some(*t),
                                _ => None,
                            })
                            .collect();
                        out.push((g.ctrl_id[0], atno, text));
                    }
                    _ => {}
                }
            }
        }
    }

    /// #672: the renderer draws only a note's own autoNum, so every authored note carries one,
    /// numbered per kind in source order (cell notes included, ahwp's choice, see #677), in the DIGIT `)` form
    /// genuine `kt.hwpx` notes hold, followed by a space.
    #[test]
    fn authored_notes_carry_their_own_number() {
        let md = "A[^1] B[^e1] C[^2].\n\n| h |\n|---|\n| D[^3] |\n\n[^1]: One.\n[^2]: Two.\n[^3]: Three.\n[^e1]: End.\n";
        let doc = from_markdown(md);
        let mut got = Vec::new();
        note_numbers(&doc.sections[0].paragraphs, &mut got);
        let atno = |kind: u8, n: u8| Some(vec![kind, 0, 0, 0, n, 0, 0, 0, 0, 0, b')', 0]);
        assert_eq!(
            got,
            vec![
                (b'f', atno(1, 1), " One.".to_string()),
                (b'e', atno(2, 1), " End.".to_string()),
                (b'f', atno(1, 2), " Two.".to_string()),
                (b'f', atno(1, 3), " Three.".to_string()),
            ]
        );
    }

    #[test]
    fn default_header_크기() {
        let h = default_header();
        assert_eq!(h.char_shapes[0].base_size, 1000); // body 10pt
        assert_eq!(h.char_shapes[4].base_size, 1800); // H1 = body × 1.8
    }

    #[test]
    fn 표_셀_세로정렬_가운데() {
        // Genuine Hancom table cell default = vertical center (list_attr bits5-6=1=0x20). With 0
        // (top), the hwp5 writer emits it as-is and cell content sticks to the top (top margin < bottom margin).
        use hwp_model::Control;
        let doc = from_markdown("| 가 | 나 |\n|----|----|\n| 1 | 2 |\n");
        let table = doc.sections[0]
            .paragraphs
            .iter()
            .flat_map(|p| &p.controls)
            .find_map(|c| match c {
                Control::Table(t) => Some(t),
                _ => None,
            })
            .expect("표 없음");
        assert!(!table.cells.is_empty());
        for c in &table.cells {
            assert_eq!(
                (c.list_attr >> 5) & 3,
                1,
                "셀 세로정렬 가운데(0x20): {:#x}",
                c.list_attr
            );
        }
    }

    /// #296: default keeps placement=None (writer fallback decides, HWPX output unchanged).
    #[test]
    fn 표_배치_기본은_none() {
        use hwp_model::Control;
        let doc = from_markdown("| 가 |\n|----|\n| 1 |\n");
        let table = doc.sections[0]
            .paragraphs
            .iter()
            .flat_map(|p| &p.controls)
            .find_map(|c| match c {
                Control::Table(t) => Some(t),
                _ => None,
            })
            .expect("표 없음");
        assert!(table.placement.is_none());
        assert_eq!(table.attr, 0);
    }

    /// #296: explicit floating/inline fill placement; attr carries the synthesized defaults
    /// (pageBreak=CELL, repeatHeader=1) the writer's `synthesized` fallback would have given.
    #[test]
    fn 표_배치_스위치() {
        use hwp_model::Control;
        let table_of = |tp: TablePlacement| {
            let doc = from_markdown_with(
                "| 가 |\n|----|\n| 1 |\n",
                &MarkdownImportOptions {
                    table_placement: Some(tp),
                    ..Default::default()
                },
            );
            doc.sections[0]
                .paragraphs
                .iter()
                .flat_map(|p| &p.controls)
                .find_map(|c| match c {
                    Control::Table(t) => Some(t.clone()),
                    _ => None,
                })
                .expect("표 없음")
        };
        let floating = table_of(TablePlacement::Floating);
        let fl = floating.placement.expect("placement");
        assert!(!fl.treat_as_char);
        assert!(!fl.flow_with_text);
        assert_eq!(fl.vert_rel_to, 2, "vertRelTo=PARA");
        assert_eq!(fl.horz_rel_to, 3, "horzRelTo=PARA");
        assert_eq!(floating.attr, 0b110);
        let inline = table_of(TablePlacement::Inline);
        let il = inline.placement.expect("placement");
        assert!(il.treat_as_char);
        assert!(il.flow_with_text);
        assert_eq!(inline.attr, 0b110);
    }

    /// #296: HTML-block tables on the md-mixed path honour the same switch.
    #[test]
    fn 표_배치_html_블록() {
        use hwp_model::Control;
        let doc = from_markdown_with(
            "<table><tr><td>1</td></tr></table>\n",
            &MarkdownImportOptions {
                table_placement: Some(TablePlacement::Floating),
                ..Default::default()
            },
        );
        let table = doc.sections[0]
            .paragraphs
            .iter()
            .flat_map(|p| &p.controls)
            .find_map(|c| match c {
                Control::Table(t) => Some(t),
                _ => None,
            })
            .expect("표 없음");
        let pl = table.placement.as_ref().expect("placement");
        assert!(!pl.treat_as_char);
        assert!(!pl.flow_with_text);
    }

    /// GI-1/GI-2 round-trip (a): footnotes, strikethrough, ordered list (start), and nesting are preserved across md → IR → md.
    #[test]
    fn 왕복_각주_취소선_순서목록_중첩() {
        let md = "\
문단에 각주[^1]가 있다.

~~지운 글~~ 과 보통 글.

1. 첫째
2. 둘째
   - 안쪽 가
   - 안쪽 나
3. 셋째

[^1]: 각주 본문이다.
";
        let doc = from_markdown(md);
        let out = crate::markdown::to_markdown(&doc);

        // Footnote: body marker + definition at document end.
        assert!(out.contains("[^1]"), "각주 마커: {out}");
        assert!(out.contains("[^1]: 각주 본문이다."), "각주 정의: {out}");
        // Strikethrough.
        assert!(out.contains("~~지운 글~~"), "취소선: {out}");
        // Ordered list (1./2./3.).
        assert!(out.contains("1. 첫째"), "순서1: {out}");
        assert!(out.contains("2. 둘째"), "순서2: {out}");
        assert!(out.contains("3. 셋째"), "순서3: {out}");
        // Nested bullet list (indented `-`).
        assert!(out.contains("- 안쪽 가"), "중첩 불릿: {out}");
        let idx = out.find("안쪽 가").unwrap();
        let line_start = out[..idx].rfind('\n').map_or(0, |p| p + 1);
        assert!(
            out[line_start..idx].starts_with(' '),
            "중첩은 들여쓰기: {out}"
        );
    }

    /// Ordered list start preservation: starting at `3.` stays `3.` after round-trip.
    #[test]
    fn 왕복_순서목록_start_보존() {
        let doc = from_markdown("3. 셋\n4. 넷\n");
        let out = crate::markdown::to_markdown(&doc);
        assert!(out.contains("3. 셋"), "start=3 보존: {out}");
        assert!(out.contains("4. 넷"), "다음 번호: {out}");
    }

    /// Endnotes (`[^eN]`) round-trip symmetrically too.
    #[test]
    fn 왕복_미주() {
        let doc = from_markdown("본문[^e1] 끝.\n\n[^e1]: 미주 본문.\n");
        let out = crate::markdown::to_markdown(&doc);
        assert!(out.contains("[^e1]"), "미주 마커: {out}");
        assert!(out.contains("[^e1]: 미주 본문."), "미주 정의: {out}");
    }

    /// Whether the footnote control is synthesized as an fn GenericControl + FOOTNOTE_ENDNOTE anchor (structural assertion).
    #[test]
    fn 각주_컨트롤_구조() {
        let doc = from_markdown("가[^1]나\n\n[^1]: 각주.\n");
        let para = &doc.sections[0].paragraphs[0];
        let has_anchor = para.chars.iter().any(|c| {
            matches!(c, HwpChar::ExtCtrl { code, ctrl_id, .. }
                if *code == hwp_model::ctrl_char::FOOTNOTE_ENDNOTE && ctrl_id == b"fn  ")
        });
        assert!(has_anchor, "각주 앵커 존재");
        let has_ctrl = para.controls.iter().any(|c| {
            matches!(c,
            Control::Generic(g) if g.ctrl_id == *b"fn  " && !g.paragraph_lists.is_empty())
        });
        assert!(has_ctrl, "각주 컨트롤+본문 존재");
    }

    /// Writes a minimal PNG (dimensions header only) for tests and returns the path.
    fn write_png(dir: &std::path::Path, name: &str, w: u32, h: u32) -> std::path::PathBuf {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend([0, 0, 0, 13]);
        png.extend(b"IHDR");
        png.extend(w.to_be_bytes());
        png.extend(h.to_be_bytes());
        png.extend([0u8; 8]);
        let p = dir.join(name);
        std::fs::write(&p, &png).unwrap();
        p
    }

    /// GI-3: local image `![alt](fig.png)` → inline Picture + BinStream (natural size).
    #[test]
    fn 이미지_로컬_임베드() {
        let dir = std::env::temp_dir().join(format!("hwp-md-img-embed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        write_png(&dir, "fig.png", 96, 48);
        let doc = from_markdown_with(
            "본문\n\n![대체텍스트](fig.png)\n",
            &MarkdownImportOptions {
                base_dir: Some(&dir),
                preset: None,
                ..Default::default()
            },
        );
        assert_eq!(doc.bin_streams.len(), 1, "BinStream 1개 임베드");
        let pic = doc.sections[0]
            .paragraphs
            .iter()
            .flat_map(|p| &p.controls)
            .find_map(|c| match c {
                Control::Picture(p) => Some(p),
                _ => None,
            })
            .expect("Picture 존재");
        assert!(pic.treat_as_char, "인라인(글자처럼) 배치");
        assert!(pic.extras.is_empty(), "writer 합성용 빈 extras");
        assert!(doc.resolve_bin(&pic.bin_ref).is_some(), "bin_ref 해석");
        assert_eq!(pic.width.0, 96 * 7200 / 96, "자연 크기(96px→7200)");
        // The alt text of a successfully embedded image is suppressed.
        assert!(!doc.plain_text().contains("대체텍스트"), "alt 억제");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 각주_이미지와_본문_이미지는_서로_다른_bin_stream을_참조한다() {
        use std::sync::atomic::{AtomicU64, Ordering};

        static NEXT_DIR: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "hwp-md-footnote-bin-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let body_path = write_png(&dir, "body.png", 1, 1);
        let note_path = write_png(&dir, "note.png", 2, 1);
        let body_bytes = std::fs::read(body_path).unwrap();
        let note_bytes = std::fs::read(note_path).unwrap();
        let roots = [std::fs::canonicalize(&dir).expect("canonical test root")];
        let (doc, warnings) = from_markdown_report(
            "본문 ![본문](body.png)[^1].\n\n[^1]: 각주 ![각주](note.png) ![누락](missing.png)\n",
            &MarkdownImportOptions {
                base_dir: Some(&dir),
                roots: &roots,
                ..Default::default()
            },
        )
        .expect("in-root images import");

        assert_eq!(
            doc.bin_streams.len(),
            2,
            "본문과 각주 이미지가 모두 임베드됨"
        );
        assert_ne!(doc.bin_streams[0].name, doc.bin_streams[1].name);
        assert!(
            warnings
                .iter()
                .any(|warning| warning.contains("missing.png")),
            "각주 하위 빌더의 경고가 보존됨: {warnings:?}"
        );
        let body_picture = doc.sections[0].paragraphs[0]
            .controls
            .iter()
            .find_map(|control| match control {
                Control::Picture(picture) => Some(picture),
                _ => None,
            })
            .expect("본문 Picture");
        let note_picture = doc.sections[0].paragraphs[0]
            .controls
            .iter()
            .find_map(|control| match control {
                Control::Generic(generic) if generic.ctrl_id == *b"fn  " => generic
                    .paragraph_lists
                    .iter()
                    .flat_map(|list| &list.paragraphs)
                    .flat_map(|paragraph| &paragraph.controls)
                    .find_map(|nested| match nested {
                        Control::Picture(picture) => Some(picture),
                        _ => None,
                    }),
                _ => None,
            })
            .expect("각주 Picture");

        assert_eq!(
            doc.resolve_bin(&body_picture.bin_ref),
            Some(body_bytes.as_slice())
        );
        assert_eq!(
            doc.resolve_bin(&note_picture.bin_ref),
            Some(note_bytes.as_slice())
        );
        assert_ne!(
            doc.resolve_bin(&body_picture.bin_ref),
            doc.resolve_bin(&note_picture.bin_ref),
            "각주 gso가 본문 이미지와 다른 BinStream을 참조함"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// GI-3: missing files, remote URLs, and relative paths (no base) keep the alt text after a warning.
    #[test]
    fn 이미지_실패는_alt_보존() {
        let dir = std::env::temp_dir().join(format!("hwp-md-img-fail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Missing file.
        let d1 = from_markdown_with(
            "![없음alt](nope.png)\n",
            &MarkdownImportOptions {
                base_dir: Some(&dir),
                preset: None,
                ..Default::default()
            },
        );
        assert!(d1.bin_streams.is_empty(), "임베드 없음");
        assert!(d1.plain_text().contains("없음alt"), "alt 보존");
        // Remote URL (no network).
        let d2 = from_markdown("![원격alt](https://example.com/a.png)\n");
        assert!(d2.bin_streams.is_empty());
        assert!(d2.plain_text().contains("원격alt"), "원격은 alt 보존");
        // Relative path + no base directory.
        let d3 = from_markdown("![상대alt](fig.png)\n");
        assert!(d3.bin_streams.is_empty());
        assert!(d3.plain_text().contains("상대alt"), "기준없음은 alt 보존");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// GI-3 round-trip: image data is preserved on re-export through md(image)→IR→#8 exporter (media_dir).
    #[test]
    fn 이미지_왕복_exporter_데이터보존() {
        let dir = std::env::temp_dir().join(format!("hwp-md-img-rt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png_path = write_png(&dir, "rt.png", 32, 32);
        let orig = std::fs::read(&png_path).unwrap();
        let doc = from_markdown_with(
            "![x](rt.png)\n",
            &MarkdownImportOptions {
                base_dir: Some(&dir),
                preset: None,
                ..Default::default()
            },
        );
        let media = dir.join("out_media");
        let _ = std::fs::remove_dir_all(&media);
        let md = crate::markdown::to_markdown_with(
            &doc,
            &crate::markdown::MarkdownOptions {
                media_dir: Some(&media),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(md.contains("!["), "이미지 참조 재수출: {md}");
        let extracted = std::fs::read(media.join("image1.png")).expect("추출 이미지");
        assert_eq!(extracted, orig, "추출 이미지 바이트 == 원본(무손실)");
        let _ = std::fs::remove_dir_all(&media);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #56: with sandbox roots set, an image reference resolving outside every root (absolute
    /// path or `../` escape) is a hard import error; inside-root references embed as usual;
    /// empty roots keeps the CLI behavior (an absolute outside path still loads).
    #[test]
    fn 이미지_샌드박스_루트_검사() {
        let base = std::env::temp_dir().join(format!(
            "hwp-md-img-roots-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let root = base.join("sandbox");
        let sub = root.join("sub");
        let outside = base.join("outside");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        write_png(&sub, "in.png", 8, 8);
        let outside_png = write_png(&outside, "out.png", 8, 8);
        // Markdown link destinations treat `\` as an escape — use forward slashes (Windows CI).
        let outside_ref = outside_png.display().to_string().replace('\\', "/");
        // Roots are pre-canonicalized by the caller (mirrors the MCP startup).
        let roots = vec![std::fs::canonicalize(&root).unwrap()];
        // A fn (not a closure) so the two reference lifetimes unify by name.
        fn rooted_opts<'a>(
            base_dir: Option<&'a std::path::Path>,
            roots: &'a [PathBuf],
        ) -> MarkdownImportOptions<'a> {
            MarkdownImportOptions {
                base_dir,
                roots,
                preset: None,
                ..Default::default()
            }
        }

        // Inside the root: embeds as usual.
        let (doc, _) = from_markdown_report("![in](in.png)\n", &rooted_opts(Some(&sub), &roots))
            .expect("루트 안 이미지는 임베드");
        assert_eq!(doc.bin_streams.len(), 1, "루트 안 이미지는 임베드");

        // Absolute path outside the root: hard error (not an alt-text warning).
        let err = from_markdown_report(
            &format!("![out]({outside_ref})\n"),
            &rooted_opts(Some(&sub), &roots),
        )
        .expect_err("루트 밖 절대 경로는 하드 에러");
        assert!(err.contains("샌드박스"), "{err}");

        // `../` relative escape outside the root: hard error.
        let err = from_markdown_report(
            "![esc](../../outside/out.png)\n",
            &rooted_opts(Some(&sub), &roots),
        )
        .expect_err("'../' 탈출은 하드 에러");
        assert!(err.contains("샌드박스"), "{err}");

        // Same through an HTML block inside markdown (the flush_html path).
        let err = from_markdown_report(
            &format!("<p><img src=\"{outside_ref}\"/></p>\n"),
            &rooted_opts(Some(&sub), &roots),
        )
        .expect_err("HTML 블록 이미지도 하드 에러");
        assert!(err.contains("샌드박스"), "{err}");

        // Missing file with roots set: still the soft alt-text fallback, not a hard error.
        let (doc, _) =
            from_markdown_report("![없음alt](nope.png)\n", &rooted_opts(Some(&sub), &roots))
                .expect("없는 파일은 소프트 실패(alt 보존)");
        assert!(doc.bin_streams.is_empty(), "임베드 없음");
        assert!(doc.plain_text().contains("없음alt"), "alt 보존");

        // Empty roots: previous CLI behavior — the absolute outside path still loads.
        let (doc, _) = from_markdown_report(
            &format!("![out]({outside_ref})\n"),
            &MarkdownImportOptions {
                base_dir: Some(&sub),
                preset: None,
                ..Default::default()
            },
        )
        .expect("루트 미설정이면 기존 동작");
        assert_eq!(doc.bin_streams.len(), 1, "루트 미설정이면 절대 경로 로드");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn 각주_이미지는_상대경로와_샌드박스_루트를_상속한다() {
        let base = std::env::temp_dir().join(format!(
            "hwp-md-footnote-img-roots-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let root = base.join("sandbox");
        let outside = base.join("outside");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        write_png(&outside, "out.png", 8, 8);
        let roots = vec![std::fs::canonicalize(&root).unwrap()];

        let err = from_markdown_report(
            "Body[^note].\n\n[^note]: ![out](../outside/out.png)\n",
            &MarkdownImportOptions {
                base_dir: Some(&root),
                roots: &roots,
                preset: None,
                ..Default::default()
            },
        )
        .expect_err("각주 이미지의 상대 경로가 루트 밖이면 하드 에러");
        assert!(err.contains("샌드박스"), "{err}");
        assert!(err.contains("../outside/out.png"), "{err}");
        assert!(err.contains("원본 줄 3"), "{err}");

        let _ = std::fs::remove_dir_all(&base);
    }

    /// #56 (handle-bound check): an in-root symlink whose target is outside the roots is a
    /// hard error — the verdict comes from the opened handle, so the escape works even though
    /// the request pathname sits inside the sandbox. An in-root symlink target still loads.
    #[cfg(unix)]
    #[test]
    fn 이미지_샌드박스_심링크_탈출_차단() {
        let base = std::env::temp_dir().join(format!(
            "hwp-md-img-symlink-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let root = base.join("sandbox");
        let outside = base.join("outside");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        write_png(&root, "real.png", 8, 8);
        let secret = write_png(&outside, "secret.png", 8, 8);
        std::os::unix::fs::symlink(&secret, root.join("escape.png")).unwrap();
        std::os::unix::fs::symlink(root.join("real.png"), root.join("alias.png")).unwrap();
        let roots = vec![std::fs::canonicalize(&root).unwrap()];

        // The symlink itself is inside the root, but its target is not: hard error.
        let err = from_markdown_report(
            "![x](escape.png)\n",
            &MarkdownImportOptions {
                base_dir: Some(&root),
                roots: &roots,
                preset: None,
                ..Default::default()
            },
        )
        .expect_err("루트 밖을 가리키는 심링크는 하드 에러");
        assert!(err.contains("샌드박스"), "{err}");

        // Control: a symlink chain staying inside the root loads as usual.
        let (doc, _) = from_markdown_report(
            "![x](alias.png)\n",
            &MarkdownImportOptions {
                base_dir: Some(&root),
                roots: &roots,
                preset: None,
                ..Default::default()
            },
        )
        .expect("루트 안 심링크는 임베드");
        assert_eq!(doc.bin_streams.len(), 1, "루트 안 심링크는 임베드");

        let _ = std::fs::remove_dir_all(&base);
    }

    /// GI-4: inline code `code` → HCR Dotum (face_id=1) + light-gray shading char-shape run.
    #[test]
    fn 인라인_코드_글자모양() {
        let doc = from_markdown("이건 `let x = 1;` 코드다.\n");
        let code_id = shapes::CODE;
        let cs = &doc.header.char_shapes[code_id as usize];
        assert_eq!(cs.face_ids[0], FONT_DOTUM, "함초롬돋움 face_id");
        assert_eq!(cs.shade_color, 0x00F0_F0F0, "연회색 음영");
        // Whether the code text was stored as a CODE char-shape run.
        let para = &doc.sections[0].paragraphs[0];
        let has_code_run = para.char_shape_runs.iter().any(|(_, id)| id.0 == code_id);
        assert!(has_code_run, "CODE run 존재: {:?}", para.char_shape_runs);
        // The HCR Dotum font is in the table.
        assert_eq!(doc.header.fonts[0][FONT_DOTUM as usize].name, "함초롬돋움");
    }

    /// push_text: tab goes to InlineCtrl(9), other C0 control chars are dropped, normal chars become Text.
    #[test]
    fn push_text_탭_인라인컨트롤_제어문자_드롭() {
        let mut b = Builder::default();
        b.push_text("A\tB\u{0001}C");
        let kinds: Vec<_> = b.chars.to_vec();
        assert_eq!(kinds.len(), 4, "A, 탭, B, C (0x01 드롭): {kinds:?}");
        assert!(matches!(kinds[0], HwpChar::Text('A')));
        assert!(matches!(kinds[1], HwpChar::InlineCtrl { code: 9, .. }));
        assert!(matches!(kinds[2], HwpChar::Text('B')));
        assert!(matches!(kinds[3], HwpChar::Text('C')));
        // wchar_pos = 1 + 8 + 1 + 1 (0x01 is not consumed).
        assert_eq!(b.wchar_pos, 11);
    }

    /// H1~H3 section number ladder: counter increment, lower reset, upper 0 promotion + H2/H3 indent shape.
    #[test]
    fn 헤딩_절번호_카운터() {
        let doc = from_markdown("# 서론\n## 배경\n## 목적\n# 본론\n### 세부\n");
        let text = doc.plain_text();
        for want in [
            "1. 서론",
            "1-1. 배경",
            "1-2. 목적",
            "2. 본론",
            "2-1-1. 세부",
        ] {
            assert!(text.contains(want), "{want} 없음: {text}");
        }
        // H2/H3 paragraphs use the SECTION para shape (margin_left 2000).
        let ps_of = |needle: &str| {
            let p = doc.sections[0]
                .paragraphs
                .iter()
                .find(|p| {
                    p.chars.iter().any(|c| matches!(c, HwpChar::Text(_)))
                        && plain_of(p).contains(needle)
                })
                .unwrap();
            p.para_shape.0
        };
        fn plain_of(p: &Paragraph) -> String {
            p.chars
                .iter()
                .filter_map(|c| match c {
                    HwpChar::Text(ch) => Some(*ch),
                    _ => None,
                })
                .collect()
        }
        let section_ps = ps_of("1-1. 배경");
        assert!(section_ps >= BASE_PARA_SHAPES, "SECTION은 확장 모양");
        assert_eq!(ps_of("2-1-1. 세부"), section_ps, "H2/H3 동일 모양");
        assert_eq!(
            doc.header.para_shapes[section_ps as usize].margin_left,
            2000
        );
        assert_eq!(ps_of("1. 서론"), 1, "H1은 기본 제목 모양");
    }

    /// Headings starting with a number skip the section number prefix (prevents double numbering).
    #[test]
    fn 헤딩_이중번호_방지() {
        let doc = from_markdown("# 1. 서론\n");
        let text = doc.plain_text();
        assert!(text.contains("1. 서론"), "{text}");
        assert!(!text.contains("1. 1. 서론"), "이중 번호 금지: {text}");
    }

    /// Official heading ladder (#125): `#` is the unnumbered document title, `##`~`#####` get
    /// `Ⅰ.` / `1.` / `가.` / `1)` with per-level counters (deeper levels restart). `Ⅰ` is the
    /// fullwidth form (U+2160), never ASCII `I`.
    #[test]
    fn 헤딩_공문서_번호_사다리() {
        let opts = |p| MarkdownImportOptions {
            preset: p,
            ..Default::default()
        };
        let md = "# 보고서 제목\n\n## 개요\n\n### 배경\n\n#### 세부\n\n##### 하위\n\n## 계획\n\n### 일정\n";
        let report = from_markdown_with(md, &opts(Some(OfficialPreset::Report))).plain_text();
        for want in [
            "Ⅰ. 개요",
            "1. 배경",
            "가. 세부",
            "1) 하위",
            "Ⅱ. 계획",
            "1. 일정", // H3 counter restarts under the new H2
        ] {
            assert!(report.contains(want), "{want} 없음: {report}");
        }
        assert!(
            report.contains("보고서 제목") && !report.contains("1. 보고서 제목"),
            "H1은 번호 없는 문서 제목: {report}"
        );
        assert!(
            !report.contains("I. 개요"),
            "ASCII I 금지 (U+2160이어야 함): {report}"
        );

        // official (= legacy alias gian) selects the same ladder.
        let official = from_markdown_with(md, &opts(Some(OfficialPreset::Official))).plain_text();
        assert!(official.contains("Ⅰ. 개요"), "{official}");

        // The other profiles keep the section ladder.
        let plan = from_markdown_with("## 개요\n", &opts(Some(OfficialPreset::Plan))).plain_text();
        assert!(plan.contains("1-1. 개요"), "{plan}");
        // Bare conversion (no preset) keeps today's section behavior.
        let plain = from_markdown("# 서론\n## 배경\n### 세부\n").plain_text();
        for want in ["1. 서론", "1-1. 배경", "1-1-1. 세부"] {
            assert!(plain.contains(want), "{want} 없음: {plain}");
        }
    }

    /// Legacy compatibility (#125): paragraph-sourced `□ `/`○ ` and a literal `Ⅰ.` heading
    /// convert unchanged under the official ladder — no doubled symbols or numbers.
    #[test]
    fn 헤딩_공문서_레거시_혼합_방지() {
        let doc = from_markdown_with(
            "## Ⅰ. 사업 개요\n\n□ 현황\n\n○ 세부\n\n- 목록\n",
            &MarkdownImportOptions {
                preset: Some(OfficialPreset::Report),
                ..Default::default()
            },
        );
        let text = doc.plain_text();
        assert!(text.contains("Ⅰ. 사업 개요"), "{text}");
        assert!(!text.contains("Ⅰ. Ⅰ."), "이중 번호 금지: {text}");
        assert!(text.contains("□ 현황"), "{text}");
        assert!(!text.contains("□ □"), "이중 기호 금지: {text}");
        assert!(text.contains("○ 세부"), "{text}");
        assert_eq!(doc.header.bullet_chars, vec!['□'], "목록 rung 1 = □");
    }

    /// Gaejo-style literal numbers (full-width Roman numerals, Hangul item markers) also block the
    /// automatic section number. Numberless word headings still receive the automatic number (prevents guard overreach).
    #[test]
    fn 헤딩_리터럴_번호_이중번호_방지() {
        let doc = from_markdown("# Ⅰ. 사업 개요\n## 가. 배경\n## 나) 세부\n");
        let text = doc.plain_text();
        assert!(text.contains("Ⅰ. 사업 개요"), "{text}");
        assert!(!text.contains("1. Ⅰ."), "전각 로마 숫자 이중 번호: {text}");
        assert!(!text.contains("1-1. 가."), "한글 `가.` 이중 번호: {text}");
        assert!(!text.contains("1-2. 나)"), "한글 `나)` 이중 번호: {text}");

        let plain = from_markdown("## 사업 개요\n").plain_text();
        assert!(
            plain.contains("1-1. 사업 개요"),
            "낱말 제목은 자동 번호: {plain}"
        );
    }

    /// Bullet char ladder (#125): depth 1-4 map to `□`/`○`/`-`/`·`, saturating at `·` for
    /// depth 5+. Rungs 1-2 reuse the symbol-para spacing (600/300 above, 300 below).
    #[test]
    fn 글머리_사다리_수준별_문자() {
        let doc = from_markdown("- 상위\n  - 하위\n");
        assert_eq!(doc.header.bullet_chars, vec!['□', '○']);
    }

    #[test]
    fn 글머리_사다리_4단_포화() {
        let md = "- l1\n  - l2\n    - l3\n      - l4\n        - l5\n";
        let doc = from_markdown(md);
        assert_eq!(doc.header.bullet_chars, vec!['□', '○', '-', '·', '·']);

        let shape_of = |needle: &str| {
            let p = doc.sections[0]
                .paragraphs
                .iter()
                .find(|p| {
                    p.chars
                        .iter()
                        .filter_map(|c| match c {
                            HwpChar::Text(ch) => Some(*ch),
                            _ => None,
                        })
                        .collect::<String>()
                        .contains(needle)
                })
                .unwrap_or_else(|| panic!("{needle} 문단 없음"));
            &doc.header.para_shapes[p.para_shape.0 as usize]
        };
        // Rungs 1-2 carry the symbol-para spacing; deeper rungs keep no spacing.
        let l1 = shape_of("l1");
        assert_eq!(l1.head_type(), 3, "BULLET 머리 유지");
        assert_eq!((l1.spacing_top, l1.spacing_bottom), (600, 300));
        let l2 = shape_of("l2");
        assert_eq!((l2.spacing_top, l2.spacing_bottom), (0, 300));
        let l3 = shape_of("l3");
        assert_eq!((l3.spacing_top, l3.spacing_bottom), (0, 0));
    }

    /// `□ `/`○ ` body paragraphs get the outdent para shape (margin ladder), and the head (BULLET)
    /// bits are not set (the symbol is already in the text). Other paragraphs stay body (2).
    #[test]
    fn 개조식_기호_문단_내어쓰기() {
        let doc = from_markdown("□ 현황\n\n○ 세부\n\n□ 계획\n\n일반 문단\n");
        let ps_of = |needle: &str| {
            doc.sections[0]
                .paragraphs
                .iter()
                .find(|p| {
                    p.chars
                        .iter()
                        .filter_map(|c| match c {
                            HwpChar::Text(ch) => Some(*ch),
                            _ => None,
                        })
                        .collect::<String>()
                        .contains(needle)
                })
                .unwrap_or_else(|| panic!("{needle} 문단 없음"))
                .para_shape
                .0
        };
        let square = ps_of("□ 현황");
        let circle = ps_of("○ 세부");
        assert_eq!(ps_of("□ 계획"), square, "같은 기호는 문단모양 재사용");
        assert_eq!(ps_of("일반 문단"), 2, "기호 없는 본문은 기본 본문 모양");

        let shape = |id: u16| &doc.header.para_shapes[id as usize];
        assert_eq!(
            (shape(square).margin_left, shape(square).indent),
            (2000, -2000)
        );
        assert_eq!(
            (shape(circle).margin_left, shape(circle).indent),
            (4000, -2000)
        );
        assert_eq!(shape(square).head_type(), 0, "머리(BULLET) 비트 없음");
        assert_eq!(shape(circle).head_type(), 0, "머리(BULLET) 비트 없음");
        // Paragraph spacing: 600 above so □ block boundaries are visible, common 300 below (○ gets 0 above).
        assert_eq!(
            (shape(square).spacing_top, shape(square).spacing_bottom),
            (600, 300)
        );
        assert_eq!(
            (shape(circle).spacing_top, shape(circle).spacing_bottom),
            (0, 300)
        );
    }

    /// Table cells, headings, and list items are unaffected by the symbol para shapes.
    #[test]
    fn 개조식_기호_예외_경로() {
        use hwp_model::Control;
        let doc = from_markdown("# □ 제목\n\n- □ 항목\n\n| □ 머리 |\n|----|\n| □ 셀 |\n");
        let heading = &doc.sections[0].paragraphs[0];
        assert_eq!(heading.para_shape.0, 1, "제목은 제목 문단모양");
        let table = doc.sections[0]
            .paragraphs
            .iter()
            .flat_map(|p| &p.controls)
            .find_map(|c| match c {
                Control::Table(t) => Some(t),
                _ => None,
            })
            .expect("표 없음");
        for cell in &table.cells {
            // D-07 table styling now centers this narrow single-column table's cells (a distinct,
            // intentional para shape) — the property this test actually guards is that cells
            // never pick up the □/○ body-paragraph OUTDENT shape (margin_left/indent != 0).
            let shape = &doc.header.para_shapes[cell.paragraphs[0].para_shape.0 as usize];
            assert_eq!(
                (shape.margin_left, shape.indent),
                (0, 0),
                "표 셀은 □/○ 내어쓰기 문단모양을 쓰지 않음"
            );
        }
        let item = doc.sections[0]
            .paragraphs
            .iter()
            .find(|p| p.para_shape.0 >= BASE_PARA_SHAPES)
            .expect("목록 항목 없음");
        assert_eq!(
            doc.header.para_shapes[item.para_shape.0 as usize].head_type(),
            3,
            "목록 항목은 BULLET 머리 유지"
        );
    }

    /// #382: an authored ordered list's numbering definition draws a number at every level; the
    /// empty templates it used to carry draw nothing in Hancom. The start number stays on the
    /// list's own level.
    #[test]
    fn ordered_list_levels_carry_templates() {
        let doc = from_markdown("1. 하나\n2. 둘\n   3. 셋\n");
        let levels = &doc.header.numbering_levels;
        assert!(!levels.is_empty());
        for definition in levels {
            assert_eq!(definition.len(), usize::from(MAX_OFFICIAL_LIST_DEPTH));
            assert!(definition.iter().all(|level| !level.template.is_empty()));
        }
        use hwp_model::NumFmt::{CircledDigit, Digit, HangulSyllable};
        let formats: Vec<_> = levels[0].iter().map(|level| level.fmt).collect();
        assert_eq!(
            formats,
            [
                Digit,
                HangulSyllable,
                Digit,
                HangulSyllable,
                Digit,
                HangulSyllable,
                CircledDigit,
                Digit
            ]
        );
        assert_eq!(levels[0][0].template, "^1.");
        assert_eq!(levels[0][2].template, "^3)");
        let nested = authored_ordered_levels(2, 3);
        assert_eq!((nested[0].start, nested[1].start), (1, 3));
    }

    /// Official profiles apply their locked typography, margins, numbering, and page-number policy.
    #[test]
    fn 공문서_프리셋() {
        use hwp_model::{Control, NumFmt};
        let md = "# 제목\n\n1. 하나\n   1. 둘\n\n본문\n";
        let opts = |p| MarkdownImportOptions {
            base_dir: None,
            preset: p,
            ..Default::default()
        };
        let page_of = |doc: &Document| {
            doc.sections[0].paragraphs[0]
                .controls
                .iter()
                .find_map(|c| match c {
                    Control::SectionDef(sd) => sd.page,
                    _ => None,
                })
                .expect("PageDef 있어야")
        };

        // Default (no preset): existing margins, sizes, and number formats are kept.
        let plain = from_markdown_with(md, &opts(None));
        let p = page_of(&plain);
        assert_eq!(
            (
                p.margin_left.0,
                p.margin_top.0,
                p.margin_right.0,
                p.margin_bottom.0
            ),
            (8504, 5668, 8504, 4252)
        );
        assert_eq!(plain.header.char_shapes[0].base_size, 1000);
        assert_eq!(plain.header.numbering_levels[0][1].template, "^2.");
        assert!(
            !plain.sections[0].paragraphs[0]
                .controls
                .iter()
                .any(|c| matches!(c, Control::Generic(g) if g.ctrl_id == *b"pgnp"))
        );

        // report: margins top20/bottom10/left20/right20mm, HCR Batang 15pt, H1 18pt.
        let report = from_markdown_with(md, &opts(Some(OfficialPreset::Report)));
        let p = page_of(&report);
        assert_eq!(
            (
                p.margin_left.0,
                p.margin_top.0,
                p.margin_right.0,
                p.margin_bottom.0
            ),
            (5668, 5668, 5668, 2834)
        );
        assert_eq!(report.header.fonts[0][0].name, "함초롬바탕");
        assert_eq!(report.header.char_shapes[0].base_size, 1500);
        assert_eq!(report.header.char_shapes[4].base_size, 1800); // H1
        assert_eq!(report.header.char_shapes[15].base_size, 1500); // inline code gets the body size too

        // official: Malgun Gothic 12pt, H1 15pt.
        let official = from_markdown_with(md, &opts(Some(OfficialPreset::Official)));
        assert_eq!(official.header.fonts[0][0].name, "맑은 고딕");
        assert_eq!(
            official.header.fonts[0][1].name, "함초롬돋움",
            "인라인 코드 글꼴 유지"
        );
        assert_eq!(official.header.char_shapes[0].base_size, 1200);
        assert_eq!(official.header.char_shapes[4].base_size, 1500);

        // Statutory eight-level numbering ladder, including the two circled levels.
        let levels = &report.header.numbering_levels[0];
        let fmt_tpl: Vec<(NumFmt, &str)> = levels
            .iter()
            .map(|l| (l.fmt, l.template.as_str()))
            .collect();
        assert_eq!(
            fmt_tpl,
            vec![
                (NumFmt::Digit, "^1."),
                (NumFmt::HangulSyllable, "^2."),
                (NumFmt::Digit, "^3)"),
                (NumFmt::HangulSyllable, "^4)"),
                (NumFmt::Digit, "(^5)"),
                (NumFmt::HangulSyllable, "(^6)"),
                (NumFmt::CircledDigit, "^7"),
                (NumFmt::CircledHangulSyllable, "^8"),
            ]
        );

        // Page number: pgnp (bottom center + sideChar '-') control and ExtCtrl anchor.
        let first = &report.sections[0].paragraphs[0];
        let pgnp = first
            .controls
            .iter()
            .find_map(|c| match c {
                Control::Generic(g) if g.ctrl_id == *b"pgnp" => Some(g),
                _ => None,
            })
            .expect("pgnp 있어야");
        let props = u32::from_le_bytes(pgnp.data[..4].try_into().unwrap());
        assert_eq!((props >> 8) & 0xFF, 5, "BOTTOM_CENTER");
        assert_eq!(
            u16::from_le_bytes(pgnp.data[10..12].try_into().unwrap()),
            u16::from(b'-')
        );
        assert!(
            first
                .chars
                .iter()
                .any(|ch| matches!(ch, HwpChar::ExtCtrl { ctrl_id, .. } if ctrl_id == b"pgnp"))
        );
    }

    #[test]
    fn official_profile_matrix() {
        let matrix = [
            ("official", "맑은 고딕", 1200, 160, 0, false),
            ("report", "함초롬바탕", 1500, 160, 4252, true),
            ("plan", "함초롬바탕", 1500, 160, 4252, true),
            ("notice", "맑은 고딕", 1500, 160, 2834, true),
            ("minutes", "함초롬바탕", 1400, 130, 0, false),
            ("press", "함초롬바탕", 1400, 160, 2834, true),
        ];

        for (name, font, body, spacing, header_footer, page_number) in matrix {
            let preset = OfficialPreset::parse(name).expect("canonical preset");
            let doc = from_markdown_with(
                "1. item\n",
                &MarkdownImportOptions {
                    preset: Some(preset),
                    ..Default::default()
                },
            );
            let page = doc.sections[0].paragraphs[0]
                .controls
                .iter()
                .find_map(|control| match control {
                    Control::SectionDef(section) => section.page,
                    _ => None,
                })
                .expect("page definition");
            assert_eq!(doc.header.fonts[0][0].name, font, "{name}");
            assert_eq!(doc.header.char_shapes[0].base_size, body, "{name}");
            assert!(
                doc.header
                    .para_shapes
                    .iter()
                    .all(|shape| shape.line_spacing == spacing),
                "{name}"
            );
            assert_eq!(page.margin_top.0, 5668, "{name}");
            assert_eq!(page.margin_bottom.0, 2834, "{name}");
            assert_eq!(page.margin_left.0, 5668, "{name}");
            assert_eq!(page.margin_right.0, 5668, "{name}");
            assert_eq!(page.margin_header.0, header_footer, "{name}");
            assert_eq!(page.margin_footer.0, header_footer, "{name}");
            assert_eq!(
                doc.sections[0].paragraphs[0]
                    .controls
                    .iter()
                    .filter(
                        |control| matches!(control, Control::Generic(g) if g.ctrl_id == *b"pgnp")
                    )
                    .count(),
                usize::from(page_number),
                "{name}"
            );
            assert_eq!(doc.header.numbering_levels[0].len(), 8, "{name}");
        }
    }

    // ── md + HTML mixing (contract docs/design/18) ──

    #[test]
    fn html_표_블록_혼합() {
        let doc = from_markdown(
            "본문입니다.\n\n<table>\n<tr><td colspan=\"2\">가로병합</td></tr>\n\
             <tr><td>a</td><td>b</td></tr>\n</table>\n",
        );
        let table = doc.sections[0]
            .paragraphs
            .iter()
            .flat_map(|p| &p.controls)
            .find_map(|c| match c {
                Control::Table(t) => Some(t),
                _ => None,
            })
            .expect("HTML 표 컨트롤");
        assert_eq!((table.rows, table.cols), (2, 2));
        assert_eq!(table.cells.len(), 3, "앵커 셀만: {}", table.cells.len());
        assert_eq!(table.cells[0].col_span, 2);
        assert_eq!(table.row_cell_counts, vec![1, 2]);
    }

    #[test]
    fn 인라인_html_마크_왕복() {
        // <u>/<sup>/<sub> mixed into md are preserved through IR to md re-export (GH-8 symmetry).
        let doc = from_markdown("이건 <u>밑줄</u>이고 x<sup>2</sup>입니다\n");
        let md = crate::markdown::to_markdown(&doc);
        assert!(md.contains("<u>밑줄</u>"), "밑줄 왕복: {md}");
        assert!(md.contains("<sup>2</sup>"), "위첨자 왕복: {md}");
    }

    #[test]
    fn 계약_위반_html은_경고로_무시() {
        // Blocks with unsupported tags are ignored without breaking document generation (same as the existing image warning policy).
        let doc = from_markdown("본문\n\n<div><p>무시됨</p></div>\n");
        let text: String = doc.sections[0]
            .paragraphs
            .iter()
            .flat_map(|p| &p.chars)
            .filter_map(|c| match c {
                HwpChar::Text(c) => Some(*c),
                _ => None,
            })
            .collect();
        assert!(text.contains("본문"), "{text}");
        assert!(!text.contains("무시됨"), "{text}");
    }

    #[test]
    fn html_목록_병합_오프셋() {
        // When an HTML ol follows an md list, both numbering definitions must survive (offset merge).
        let doc = from_markdown("1. md 항목\n\n<ol><li>html 항목</li></ol>\n");
        assert_eq!(
            doc.header.numbering_levels.len(),
            2,
            "md+html 번호 정의: {}",
            doc.header.numbering_levels.len()
        );
        let text: String = doc.sections[0]
            .paragraphs
            .iter()
            .flat_map(|p| &p.chars)
            .filter_map(|c| match c {
                HwpChar::Text(c) => Some(*c),
                _ => None,
            })
            .collect();
        assert!(
            text.contains("md 항목") && text.contains("html 항목"),
            "{text}"
        );
    }

    #[test]
    fn html_두_블록_글꼴_face_리베이스() {
        // Merging two HTML blocks that use different additional fonts must rebase the second
        // block's face ids — otherwise both point at the first font (review regression).
        let md = "본문\n\n\
            <style>.cs0{font-family:\"글꼴가\",serif;font-size:10pt;}</style>\n\
            <table><tr><td><span class=\"cs0\">첫째</span></td></tr></table>\n\n\
            <style>.cs0{font-family:\"글꼴ㄴ\",serif;font-size:10pt;}</style>\n\
            <table><tr><td><span class=\"cs0\">둘째</span></td></tr></table>\n";
        let doc = from_markdown(md);
        let fonts: Vec<&str> = doc.header.fonts[0]
            .iter()
            .map(|f| f.name.as_str())
            .collect();
        assert!(
            fonts.contains(&"글꼴가") && fonts.contains(&"글꼴ㄴ"),
            "두 글꼴 모두 등록: {fonts:?}"
        );
        // Check that each cell paragraph's shape points at the correct font.
        let mut seen = std::collections::BTreeMap::new();
        for para in &doc.sections[0].paragraphs {
            for control in &para.controls {
                let Control::Table(t) = control else {
                    continue;
                };
                for cell in &t.cells {
                    let text: String = cell.paragraphs[0]
                        .chars
                        .iter()
                        .filter_map(|c| match c {
                            HwpChar::Text(c) => Some(*c),
                            _ => None,
                        })
                        .collect();
                    let (_, cs_id) = cell.paragraphs[0].char_shape_runs[0];
                    seen.insert(text, cs_id.0);
                }
            }
        }
        let first = &doc.header.char_shapes[seen["첫째"] as usize];
        let second = &doc.header.char_shapes[seen["둘째"] as usize];
        assert_eq!(
            doc.header.fonts[0][first.face_ids[0] as usize].name,
            "글꼴가"
        );
        assert_eq!(
            doc.header.fonts[0][second.face_ids[0] as usize].name, "글꼴ㄴ",
            "두 번째 블록 face 리베이스"
        );
    }
}
