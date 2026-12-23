//! Bibliography parsing, formatting, and Markdown citation resolution.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::str::FromStr;

use biblatex::{Bibliography as BibLatexBibliography, Entry as BibLatexEntry};
use hayagriva::citationberg::{
    IndependentStyle, LocaleFile,
    json::{
        DateValue as CslJsonDateValue, Item as CslJsonItem, NameValue as CslJsonName,
        Value as CslJsonValue,
    },
    taxonomy::Locator,
};
use hayagriva::{
    BibliographyDriver, BibliographyRequest, CitationItem, CitationRequest, CitePurpose, Entry,
    LocatorPayload, SpecificLocator,
    types::{Date, EntryType, FormatString, MaybeTyped, Person, Publisher, QualifiedUrl},
};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use thiserror::Error;

const EN_LOCALE: &str = r#"<locale xmlns="http://purl.org/net/xbiblio/csl" version="1.0" xml:lang="en-US">
  <terms>
    <term name="and">and</term>
    <term name="et-al">et al.</term>
    <term name="page" form="short"><single>p.</single><multiple>pp.</multiple></term>
    <term name="chapter" form="short">chap.</term>
  </terms>
</locale>"#;

// Reserved by the formatter to separate translated title fields in rendered CSL output.
const TITLE_EN_LINE_MARKER: &str = "__HWP_BIB_TITLE_EN_LINE__";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CitationStyle {
    #[default]
    Numeric,
    AuthorYear,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KoreanReferenceRule {
    #[default]
    TranslationNextLine,
    KoreanAndEnglish,
    EnglishThenKorean,
    RomanizedAuthor,
    TranslatedAtEnd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BibliographyFormat {
    BibTeX,
    CslJson,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BibliographyOptions {
    pub style: CitationStyle,
    pub korean_rule: KoreanReferenceRule,
    pub korean_first: bool,
    /// Number of names shown before the style emits "et al.".
    pub et_al_after: usize,
    pub doi: bool,
    pub english_only: bool,
}

impl Default for BibliographyOptions {
    fn default() -> Self {
        Self {
            style: CitationStyle::Numeric,
            korean_rule: KoreanReferenceRule::TranslationNextLine,
            korean_first: true,
            et_al_after: 6,
            doi: false,
            english_only: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct BibliographyEntry {
    pub key: String,
    pub language: Option<String>,
    pub title: String,
    /// The source's actual short title (BibTeX `shorttitle` / CSL-JSON `title-short`).
    /// `title_en` remains separate and takes precedence only in bilingual rendering.
    pub title_short: Option<String>,
    pub title_en: Option<String>,
    pub container_title: Option<String>,
    pub container_en: Option<String>,
    pub authors: Vec<String>,
    pub author_sort: Option<String>,
    /// Parsed English author names. Keep person boundaries intact because an institution's
    /// literal name may itself contain the word "and".
    pub author_en: Vec<Person>,
    pub author_en_sort: Option<String>,
    pub author_roman: Vec<String>,
    pub(crate) engine_entry: Entry,
}

impl BibliographyEntry {
    pub fn is_korean(&self) -> bool {
        self.language.as_deref().is_some_and(|language| {
            language
                .split(['-', '_'])
                .next()
                .is_some_and(|base| base.eq_ignore_ascii_case("ko"))
        })
    }
}

#[derive(Clone, Debug)]
pub struct FormattedReference {
    pub key: String,
    pub number: Option<usize>,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct ResolvedBibliography {
    pub markdown: String,
    /// Keys in first-citation order, with duplicate citations removed.
    pub used_keys: Vec<String>,
    /// Uncited bibliography keys, sorted for stable output.
    pub unused_keys: Vec<String>,
    /// References rendered by the same Hayagriva driver that rendered `markdown`.
    pub references: Vec<FormattedReference>,
}

#[derive(Debug, Error)]
pub enum BibliographyError {
    #[error("BibTeX could not be parsed: {detail}. Correct the BibTeX syntax and retry")]
    BibTeXParse { detail: String },
    #[error("CSL-JSON could not be parsed: {detail}. Provide a CSL-JSON object or array and retry")]
    CslJsonParse { detail: String },
    #[error(
        "bibliography entry `{key}` has no usable `id` or citation key. Add a unique `id` and retry"
    )]
    MissingId { key: String },
    #[error(
        "bibliography citation key `{key}` is empty, ends with ASCII punctuation, or contains unsupported characters. Use a nonempty key without whitespace, `]`, or `;`; non-ASCII characters and ASCII letters, digits, `_`, `-`, `:`, `.`, `/`, `#`, `%`, `+`, `?`, `&`, or `~` are supported internally, then retry"
    )]
    UnsupportedCitationKey { key: String },
    #[error(
        "bibliography citation key `{key}` contains Markdown delimiter `{character}` ({reason}). Rename the key and retry"
    )]
    UnsafeMarkdownKey {
        key: String,
        character: char,
        reason: &'static str,
    },
    #[error("bibliography contains duplicate citation key `{key}`. Rename one entry and retry")]
    DuplicateKey { key: String },
    #[error(
        "citation key `{key}` is undefined at source line {line}. Add `{key}` to the bibliography or correct the citation"
    )]
    UndefinedKey { key: String, line: usize },
    #[error(
        "unsupported citation form near key `{key}` at source line {line}. Use a valid `p.`, `pp.`, or `chap.` locator; narrative locator brackets must contain only the locator. Citation prefixes and suffixes cannot contain square brackets, another `@` reference, inline Markdown formatting, backslash escapes, or character references; each semicolon-delimited segment needs a citation key. Correct the citation and retry"
    )]
    UnsupportedCitationForm { key: String, line: usize },
    #[error(
        "used bibliography key `{key}` is missing from the parsed entries. Add the entry or correct the key, then retry"
    )]
    UnknownUsedKey { key: String },
    #[error(
        "bibliography entry `{key}` is missing required field `{field}` at source line {line} for this Korean reference rule. Add the field or select another Korean reference rule"
    )]
    MissingEnglishField {
        key: String,
        field: &'static str,
        line: usize,
    },
    #[error(
        "bibliography entry `{key}` has {found} `author_roman` names for {expected} Korean authors. Provide exactly one romanized name per author and retry"
    )]
    InvalidRomanizedAuthorCount {
        key: String,
        expected: usize,
        found: usize,
    },
    #[error(
        "bibliography entry `{key}` cannot be converted: {detail}. Correct its CSL-JSON metadata and retry"
    )]
    InvalidEntry { key: String, detail: String },
    #[error(
        "bibliography input contains reserved title-layout marker `{marker}`. Remove it from entry text and retry"
    )]
    ReservedFormattingMarker { marker: &'static str },
    #[error(
        "bibliography entry `{key}` has no renderable reference text. Add an author, title, date, or other reference field and retry"
    )]
    EmptyReference { key: String },
    #[error(
        "bibliography formatting failed: {detail}. Correct the bibliography metadata or style options and retry"
    )]
    Formatting { detail: String },
    #[error("et_al_after must be at least 1. Choose a positive author count")]
    InvalidEtAlAfter,
}

#[derive(Clone, Debug)]
struct CitationEdit {
    range: Range<usize>,
    request_index: usize,
}

#[derive(Clone, Debug)]
struct CitationSourceKey {
    key: String,
    offset: usize,
    prefix: String,
    prefix_has_trailing_space: bool,
    suffix: String,
    suffix_has_leading_space: bool,
    locator: Option<CitationLocator>,
    suppress_author: bool,
}

#[derive(Clone, Debug)]
struct CitationLocator {
    kind: CitationLocatorKind,
    plural: bool,
    value: String,
    passim: bool,
    passim_separator: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CitationLocatorKind {
    Page,
    Chapter,
}

#[derive(Clone, Debug)]
struct CitationRequestSpec {
    keys: Vec<CitationSourceKey>,
    narrative: bool,
}

enum CitationRenderPlan {
    Whole(usize),
    Compose(Vec<usize>),
    Narrative(usize),
}

impl CitationSourceKey {
    fn plain(key: String) -> Self {
        Self {
            key,
            offset: 0,
            prefix: String::new(),
            prefix_has_trailing_space: false,
            suffix: String::new(),
            suffix_has_leading_space: false,
            locator: None,
            suppress_author: false,
        }
    }
}

struct ParsedCitationItem {
    citation: CitationSourceKey,
    key_end: usize,
    end: usize,
}

struct CitationToken {
    range: Range<usize>,
    keys: Vec<CitationSourceKey>,
    narrative: bool,
}

#[derive(Clone, Debug)]
struct PendingCitation {
    range: Range<usize>,
    request: CitationRequestSpec,
}

#[derive(Clone, Debug)]
struct CitationSourceRange {
    range: Range<usize>,
    block: Range<usize>,
}

/// Parse BibTeX or CSL-JSON into entries with bilingual sidecar metadata.
pub fn parse_bibliography(
    input: &str,
    format: BibliographyFormat,
) -> Result<BTreeMap<String, BibliographyEntry>, BibliographyError> {
    if input.contains(TITLE_EN_LINE_MARKER) {
        return Err(BibliographyError::ReservedFormattingMarker {
            marker: TITLE_EN_LINE_MARKER,
        });
    }
    let mut entries = BTreeMap::new();
    match format {
        BibliographyFormat::BibTeX => {
            let parsed = BibLatexBibliography::parse(input).map_err(|error| {
                BibliographyError::BibTeXParse {
                    detail: error.to_string(),
                }
            })?;
            if bibtex_values_contain_formatting_marker(&parsed) {
                return Err(BibliographyError::ReservedFormattingMarker {
                    marker: TITLE_EN_LINE_MARKER,
                });
            }
            for raw in parsed.iter() {
                validate_citation_key(&raw.key)?;
            }
            validate_raw_bibtex_dates(&parsed)?;
            let library = hayagriva::io::from_biblatex(&parsed).map_err(|errors| {
                BibliographyError::BibTeXParse {
                    detail: errors
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join("; "),
                }
            })?;
            for raw in parsed.iter() {
                let key = raw.key.clone();
                let Some(engine_entry) = library.get(&key).cloned() else {
                    return Err(BibliographyError::InvalidEntry {
                        key,
                        detail: "Hayagriva did not return the parsed entry".to_owned(),
                    });
                };
                let record = from_biblatex_entry(raw, engine_entry);
                insert_unique(&mut entries, record)?;
            }
        }
        BibliographyFormat::CslJson => {
            let root: serde_json::Value =
                serde_json::from_str(input).map_err(|error| BibliographyError::CslJsonParse {
                    detail: error.to_string(),
                })?;
            if csl_json_values_contain_formatting_marker(&root) {
                return Err(BibliographyError::ReservedFormattingMarker {
                    marker: TITLE_EN_LINE_MARKER,
                });
            }
            validate_raw_csl_dates(&root)?;
            let values = match root {
                serde_json::Value::Array(items) => items,
                serde_json::Value::Object(_) => vec![root],
                _ => {
                    return Err(BibliographyError::CslJsonParse {
                        detail: "top-level value must be an object or array".to_owned(),
                    });
                }
            };
            for value in values {
                let item: CslJsonItem = serde_json::from_value(value).map_err(|error| {
                    BibliographyError::CslJsonParse {
                        detail: error.to_string(),
                    }
                })?;
                let key = item.id().map(|id| id.into_owned()).unwrap_or_default();
                if key.trim().is_empty() {
                    return Err(BibliographyError::MissingId { key });
                }
                validate_citation_key(&key)?;
                let record = from_csl_json_item(&key, item)?;
                insert_unique(&mut entries, record)?;
            }
        }
    }
    Ok(entries)
}

fn csl_json_values_contain_formatting_marker(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::String(text) => text.contains(TITLE_EN_LINE_MARKER),
        serde_json::Value::Array(values) => {
            values.iter().any(csl_json_values_contain_formatting_marker)
        }
        serde_json::Value::Object(fields) => fields
            .values()
            .any(csl_json_values_contain_formatting_marker),
        _ => false,
    }
}

fn bibtex_values_contain_formatting_marker(bibliography: &BibLatexBibliography) -> bool {
    bibliography.iter().any(|entry| {
        entry.fields.keys().any(|field| {
            entry
                .get_as::<String>(field)
                .is_ok_and(|value| value.contains(TITLE_EN_LINE_MARKER))
        })
    })
}

fn validate_raw_bibtex_dates(bibliography: &BibLatexBibliography) -> Result<(), BibliographyError> {
    for entry in bibliography.iter() {
        for field in [
            "date",
            "eventdate",
            "origdate",
            "urldate",
            "year",
            "month",
            "day",
        ] {
            let Some(value) = entry.get_as::<String>(field).ok() else {
                continue;
            };
            validate_bibtex_date_text(field, &value).map_err(|detail| {
                BibliographyError::BibTeXParse {
                    detail: format!("entry `{}` field `{field}` is invalid: {detail}", entry.key),
                }
            })?;
        }
    }
    Ok(())
}

fn validate_bibtex_date_text(field: &str, raw: &str) -> Result<(), String> {
    if raw
        .chars()
        .any(|character| character.is_numeric() && !character.is_ascii_digit())
    {
        return Err("date components must use ASCII digits".to_owned());
    }

    let normalized = raw.trim().to_ascii_uppercase();
    if field == "month" {
        return validate_bibtex_month_text(&normalized);
    }
    if field == "year" {
        return validate_bibtex_year_text(&normalized);
    }
    if field == "day" {
        let day = normalized
            .parse::<u8>()
            .map_err(|_| "day must be an integer from 1 to 31".to_owned())?;
        if !(1..=31).contains(&day) {
            return Err("day must be between 1 and 31".to_owned());
        }
        return Ok(());
    }

    let date = if let Some(date) = normalized.strip_suffix('?') {
        date
    } else if let Some(date) = normalized.strip_suffix('~') {
        date
    } else if let Some(date) = normalized.strip_suffix('%') {
        date
    } else {
        normalized.as_str()
    };
    for endpoint in date.split('/') {
        let endpoint = endpoint.trim_start();
        let unsigned_year = if let Some(unsigned_year) = endpoint
            .strip_prefix('-')
            .or_else(|| endpoint.strip_prefix('+'))
        {
            if unsigned_year
                .as_bytes()
                .first()
                .is_none_or(|byte| !byte.is_ascii_digit())
            {
                return Err("a date sign must be followed immediately by year digits".to_owned());
            }
            unsigned_year
        } else {
            endpoint
        };
        let year_len = unsigned_year.bytes().take_while(u8::is_ascii_digit).count();
        if year_len > 4 && (endpoint.contains('X') || date.len() != normalized.len()) {
            return Err("uncertain dates support at most four leading year digits".to_owned());
        }
        let mut rest = unsigned_year[year_len..].trim_start();
        if !rest.starts_with('-') {
            continue;
        }
        rest = rest[1..].trim_start();
        let month_len = rest.bytes().take_while(u8::is_ascii_digit).count();
        if month_len > 2 {
            return Err("month must use one or two ASCII digits".to_owned());
        }
        if month_len > 0 {
            let month = rest[..month_len]
                .parse::<u8>()
                .map_err(|_| "month must use one or two ASCII digits".to_owned())?;
            if !(1..=12).contains(&month) {
                return Err("month must be between 1 and 12".to_owned());
            }
        }
        let remainder = rest[month_len..].trim_start();
        if let Some(day_part) = remainder.strip_prefix('-') {
            let day_part = day_part.trim_start();
            let day_len = day_part.bytes().take_while(u8::is_ascii_digit).count();
            if day_len > 2 {
                return Err("day must use one or two ASCII digits".to_owned());
            }
            if day_len > 0 {
                let day = day_part[..day_len]
                    .parse::<u8>()
                    .map_err(|_| "day must be between 1 and 31".to_owned())?;
                if !(1..=31).contains(&day) {
                    return Err("day must be between 1 and 31".to_owned());
                }
            } else if !day_part.starts_with("XX") && !day_part.is_empty() {
                return Err("date day must be numeric or XX".to_owned());
            }
        }
    }
    Ok(())
}

fn validate_bibtex_month_text(raw: &str) -> Result<(), String> {
    let value = raw.trim_start();
    let month_len = value.bytes().take_while(u8::is_ascii_digit).count();
    let rest = if month_len > 0 {
        if month_len > 2 {
            return Err("month must use one or two ASCII digits".to_owned());
        }
        let month = value[..month_len]
            .parse::<u8>()
            .map_err(|_| "month must use one or two ASCII digits".to_owned())?;
        if !(1..=12).contains(&month) {
            return Err("month must be between 1 and 12".to_owned());
        }
        &value[month_len..]
    } else {
        let name_len = value.bytes().take_while(u8::is_ascii_alphabetic).count();
        let name = &value[..name_len];
        if !matches!(
            name,
            "JANUARY"
                | "JAN"
                | "FEBRUARY"
                | "FEB"
                | "MARCH"
                | "MAR"
                | "APRIL"
                | "APR"
                | "MAY"
                | "JUNE"
                | "JUN"
                | "JULY"
                | "JUL"
                | "AUGUST"
                | "AUG"
                | "SEPTEMBER"
                | "SEP"
                | "OCTOBER"
                | "OCT"
                | "NOVEMBER"
                | "NOV"
                | "DECEMBER"
                | "DEC"
        ) {
            return Err("month must be 1-12 or a recognized month name".to_owned());
        }
        &value[name_len..]
    };

    let day_part =
        rest.trim_start_matches(|character: char| character.is_whitespace() || character == '-');
    if day_part.is_empty() {
        return Ok(());
    }
    if day_part.len() == rest.len() {
        return Err("month suffix must be separated from the month".to_owned());
    }
    let day_len = day_part.bytes().take_while(u8::is_ascii_digit).count();
    if day_len == 0 {
        return Err("month suffix must be a day number".to_owned());
    }
    let day = day_part[..day_len]
        .parse::<u8>()
        .map_err(|_| "day must be an integer from 1 to 31".to_owned())?;
    if !(1..=31).contains(&day) || !day_part[day_len..].trim().is_empty() {
        return Err("day must be between 1 and 31".to_owned());
    }
    Ok(())
}

fn validate_bibtex_year_text(raw: &str) -> Result<(), String> {
    let value = raw.trim();
    let (has_sign, unsigned) = match value.strip_prefix('-').or_else(|| value.strip_prefix('+')) {
        Some(unsigned) => (true, unsigned),
        None => (false, value),
    };
    if has_sign && unsigned.chars().next().is_some_and(char::is_whitespace) {
        return Err("a year sign must be adjacent to its digits".to_owned());
    }
    let year_len = unsigned.bytes().take_while(u8::is_ascii_digit).count();
    if year_len == 0 || year_len > 4 {
        return Err("year must contain one to four ASCII digits".to_owned());
    }
    let era = unsigned[year_len..].trim().to_ascii_uppercase();
    if has_sign && !era.is_empty() {
        return Err("signed years cannot include an era marker".to_owned());
    }
    if !matches!(era.as_str(), "" | "AD" | "CE" | "BC" | "BCE") {
        return Err("year has an unrecognized suffix".to_owned());
    }
    Ok(())
}

fn validate_raw_csl_dates(root: &serde_json::Value) -> Result<(), BibliographyError> {
    let values: &[serde_json::Value] = match root {
        serde_json::Value::Array(items) => items,
        serde_json::Value::Object(_) => std::slice::from_ref(root),
        _ => return Ok(()),
    };
    for item in values {
        let key = item
            .get("id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        let Some(fields) = item.as_object() else {
            continue;
        };
        for (field, value) in fields {
            let Some(raw) = value.get("raw").and_then(serde_json::Value::as_str) else {
                continue;
            };
            validate_raw_csl_date(raw).map_err(|detail| BibliographyError::InvalidEntry {
                key: key.to_owned(),
                detail: format!("CSL-JSON field `{field}` is invalid: {detail}"),
            })?;
        }
    }
    Ok(())
}

fn validate_raw_csl_date(raw: &str) -> Result<(), String> {
    let (start, end) = raw
        .split_once('/')
        .map_or((raw, None), |(start, end)| (start, Some(end)));
    validate_raw_csl_date_endpoint(start)?;
    if let Some(end) = end {
        validate_raw_csl_date_endpoint(end)?;
    }
    Ok(())
}

fn validate_raw_csl_date_endpoint(raw: &str) -> Result<(), String> {
    let year_len = raw.bytes().take_while(u8::is_ascii_digit).count();
    if year_len == 0 {
        return Ok(());
    }
    let mut rest = &raw[year_len..];
    if !rest.starts_with('-') {
        return Ok(());
    }

    rest = &rest[1..];
    let month_len = rest.bytes().take_while(u8::is_ascii_digit).count();
    if let Ok(month) = rest[..month_len].parse::<u8>()
        && !(1..=12).contains(&month)
    {
        return Err("month must be between 1 and 12".to_owned());
    }
    rest = &rest[month_len..];
    if !rest.starts_with('-') {
        return Ok(());
    }

    rest = &rest[1..];
    let day_len = rest.bytes().take_while(u8::is_ascii_digit).count();
    if let Ok(day) = rest[..day_len].parse::<u8>()
        && !(1..=31).contains(&day)
    {
        return Err("day must be between 1 and 31".to_owned());
    }
    Ok(())
}

fn insert_unique(
    entries: &mut BTreeMap<String, BibliographyEntry>,
    record: BibliographyEntry,
) -> Result<(), BibliographyError> {
    if entries.contains_key(&record.key) {
        return Err(BibliographyError::DuplicateKey { key: record.key });
    }
    entries.insert(record.key.clone(), record);
    Ok(())
}

fn validate_citation_key(key: &str) -> Result<(), BibliographyError> {
    if let Some(character) = key
        .chars()
        .find(|character| matches!(character, '$' | '<' | '>'))
    {
        let reason = match character {
            '$' => "the importer reads `$` as math",
            _ => "the importer reads `<` and `>` as inline HTML",
        };
        return Err(BibliographyError::UnsafeMarkdownKey {
            key: key.to_owned(),
            character,
            reason,
        });
    }
    if key.is_empty()
        || key
            .bytes()
            .last()
            .is_some_and(|byte| byte.is_ascii_punctuation() && is_key_byte(byte))
        || !key.chars().all(|character| {
            character.is_alphanumeric()
                || (!character.is_ascii()
                    && !character.is_whitespace()
                    && !matches!(character, ']' | ';'))
                || matches!(
                    character,
                    '_' | '-' | ':' | '.' | '/' | '#' | '%' | '+' | '?' | '&' | '~'
                )
        })
    {
        return Err(BibliographyError::UnsupportedCitationKey {
            key: key.to_owned(),
        });
    }
    Ok(())
}

fn from_biblatex_entry(raw: &BibLatexEntry, engine_entry: Entry) -> BibliographyEntry {
    let author_people = engine_entry
        .authors()
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let authors = author_people
        .iter()
        .map(|person| person_name(person))
        .collect();
    let author_sort = (!author_people.is_empty()).then(|| {
        author_people
            .iter()
            .map(|person| person_sort_key(person))
            .collect::<Vec<_>>()
            .join("\0")
    });
    let container_title = engine_entry
        .parents()
        .first()
        .and_then(Entry::title)
        .map(|title| title.value.to_string());
    let language = bib_string(raw, "language").or_else(|| bib_string(raw, "langid"));
    let author_en = bib_people(raw, "author_en");
    let author_en_sort = (!author_en.is_empty()).then(|| {
        author_en
            .iter()
            .map(person_sort_key)
            .collect::<Vec<_>>()
            .join("\0")
    });
    BibliographyEntry {
        key: raw.key.clone(),
        language,
        title: engine_entry
            .title()
            .map(|title| title.value.to_string())
            .unwrap_or_default(),
        title_short: engine_entry
            .title()
            .and_then(|title| title.short.as_deref().map(ToString::to_string)),
        title_en: bib_string(raw, "title_en"),
        container_title,
        container_en: bib_string(raw, "container_en"),
        authors,
        author_sort,
        author_en,
        author_en_sort,
        author_roman: bib_names(raw, "author_roman"),
        engine_entry,
    }
}

fn bib_string(entry: &BibLatexEntry, field: &str) -> Option<String> {
    entry
        .get_as::<String>(field)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn bib_names(entry: &BibLatexEntry, field: &str) -> Vec<String> {
    entry
        .get_as::<Vec<biblatex::Person>>(field)
        .ok()
        .map(|people| {
            people
                .into_iter()
                .map(|person| person.to_string())
                .map(|name| name.trim().to_owned())
                .filter(|name| !name.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn bib_people(entry: &BibLatexEntry, field: &str) -> Vec<Person> {
    entry
        .get_as::<Vec<biblatex::Person>>(field)
        .ok()
        .map(|people| {
            people
                .into_iter()
                .map(|person| Person {
                    name: person.name,
                    given_name: (!person.given_name.is_empty()).then_some(person.given_name),
                    prefix: (!person.prefix.is_empty()).then_some(person.prefix),
                    suffix: (!person.suffix.is_empty()).then_some(person.suffix),
                    comma_suffix: false,
                    alias: None,
                })
                .collect()
        })
        .unwrap_or_default()
}

fn from_csl_json_item(
    key: &str,
    item: CslJsonItem,
) -> Result<BibliographyEntry, BibliographyError> {
    let title = csl_string(&item, "title").unwrap_or_default();
    let container_title = csl_string(&item, "container-title");
    let authors = csl_names(&item, "author");
    let mut engine_entry = csl_entry_to_hayagriva(key, &item)?;
    let language = csl_string(&item, "language");
    let title_en = csl_string(&item, "title_en");
    let container_en = csl_string(&item, "container_en");
    let author_en = csl_people(&item, "author_en");
    let author_sort = csl_name_sort_key(&item, "author");
    let author_en_sort = csl_name_sort_key(&item, "author_en").or_else(|| {
        csl_string(&item, "author_en")
            .as_deref()
            .map(author_sort_key)
    });
    let author_roman = csl_names(&item, "author_roman");
    let title_short = csl_string(&item, "title-short");
    if engine_entry.title().is_none() && !title.is_empty() {
        engine_entry.set_title(FormatString::with_value(title.clone()));
    }
    Ok(BibliographyEntry {
        key: key.to_owned(),
        language,
        title,
        title_short,
        title_en,
        container_title,
        container_en,
        authors,
        author_sort,
        author_en,
        author_en_sort,
        author_roman,
        engine_entry,
    })
}

fn csl_entry_to_hayagriva(key: &str, item: &CslJsonItem) -> Result<Entry, BibliographyError> {
    let csl_type = item
        .type_()
        .map(|value| value.into_owned())
        .unwrap_or_else(|| "article-journal".to_owned());
    let (entry_type, parent_type) = match csl_type.as_str() {
        "article-journal" | "article-magazine" | "article-newspaper" | "paper-conference" => (
            EntryType::Article,
            Some(if csl_type == "paper-conference" {
                EntryType::Proceedings
            } else {
                EntryType::Periodical
            }),
        ),
        "book" | "book-set" => (EntryType::Book, None),
        "chapter" => (EntryType::Chapter, Some(EntryType::Book)),
        "entry-dictionary" | "entry-encyclopedia" => (EntryType::Entry, Some(EntryType::Reference)),
        "report" => (EntryType::Report, None),
        "thesis" => (EntryType::Thesis, None),
        "webpage" | "post-weblog" => (EntryType::Article, Some(EntryType::Blog)),
        "post" | "post-social-media" => (EntryType::Post, None),
        "dataset" => (EntryType::Misc, None),
        _ => (EntryType::Misc, None),
    };
    let mut entry = Entry::new(key, entry_type);
    if let Some(title) = csl_string(item, "title") {
        let short = csl_string(item, "title-short");
        entry.set_title(match short {
            Some(short) => FormatString::with_short(title, short),
            None => FormatString::with_value(title),
        });
    }
    let authors = csl_persons(item, "author");
    if !authors.is_empty() {
        entry.set_authors(authors);
    }
    let editors = csl_persons(item, "editor");
    if !editors.is_empty() {
        entry.set_editors(editors);
    }
    if let Some(date) = csl_date(item, "issued", key)? {
        entry.set_date(date);
    }
    if let Some(doi) = csl_string(item, "DOI") {
        entry.set_keyed_serial_number("doi", doi);
    }
    if let Some(url) = csl_metadata_string(item, "URL", key)? {
        let url =
            QualifiedUrl::from_str(&url).map_err(|error| BibliographyError::InvalidEntry {
                key: key.to_owned(),
                detail: format!("CSL-JSON field `URL` is invalid: {error}"),
            })?;
        entry.set_url(url);
    }
    if let Some(page) = csl_string(item, "page") {
        entry.set_page_range(MaybeTyped::String(page));
    }
    if let Some(volume) = csl_string(item, "volume") {
        entry.set_volume(MaybeTyped::String(volume));
    }
    if let Some(issue) = csl_string(item, "issue") {
        entry.set_issue(MaybeTyped::String(issue));
    }
    if let Some(edition) = csl_string(item, "edition") {
        entry.set_edition(MaybeTyped::String(edition));
    }
    if let Some(publisher) = csl_metadata_string(item, "publisher", key)? {
        let publisher =
            Publisher::from_str(&publisher).map_err(|error| BibliographyError::InvalidEntry {
                key: key.to_owned(),
                detail: format!("CSL-JSON field `publisher` is invalid: {error}"),
            })?;
        entry.set_publisher(publisher);
    }
    if let Some(container) = csl_string(item, "container-title") {
        let parent_kind = parent_type.unwrap_or(EntryType::Periodical);
        let mut parent = Entry::new(&format!("{key}:container"), parent_kind);
        let short = csl_string(item, "container-title-short");
        parent.set_title(match short {
            Some(short) => FormatString::with_short(container, short),
            None => FormatString::with_value(container),
        });
        entry.set_parents(vec![parent]);
    }
    Ok(entry)
}

fn csl_string(item: &CslJsonItem, field: &str) -> Option<String> {
    item.0
        .get(field)?
        .to_str()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn csl_metadata_string(
    item: &CslJsonItem,
    field: &str,
    key: &str,
) -> Result<Option<String>, BibliographyError> {
    let Some(value) = item.0.get(field) else {
        return Ok(None);
    };
    let Some(value) = value.to_str() else {
        return Err(BibliographyError::InvalidEntry {
            key: key.to_owned(),
            detail: format!("CSL-JSON field `{field}` must be a string"),
        });
    };
    let value = value.trim();
    Ok((!value.is_empty()).then(|| value.to_owned()))
}

fn csl_names(item: &CslJsonItem, field: &str) -> Vec<String> {
    let Some(CslJsonValue::Names(names)) = item.0.get(field) else {
        return csl_string(item, field).into_iter().collect();
    };
    names
        .iter()
        .map(|name| match name {
            CslJsonName::Literal(value) => value.literal.trim().to_owned(),
            CslJsonName::Item(value) => {
                let given = value.given.as_deref().unwrap_or_default();
                let particle = value.non_dropping_particle.as_deref().unwrap_or_default();
                format!("{given} {particle} {}", value.family)
                    .trim()
                    .to_owned()
            }
        })
        .filter(|name| !name.is_empty())
        .collect()
}

fn csl_people(item: &CslJsonItem, field: &str) -> Vec<Person> {
    match item.0.get(field) {
        Some(CslJsonValue::Names(_)) => csl_persons(item, field),
        Some(value) => value
            .to_str()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .map(|name| vec![person_from_literal(name)])
            .unwrap_or_default(),
        None => Vec::new(),
    }
}

fn csl_name_sort_key(item: &CslJsonItem, field: &str) -> Option<String> {
    let names = csl_persons(item, field);
    if names.is_empty() {
        return None;
    }
    Some(
        names
            .iter()
            .map(person_sort_key)
            .collect::<Vec<_>>()
            .join("\0"),
    )
}

fn author_sort_key(value: &str) -> String {
    let name = value.trim();
    let (family, given) = if let Some((family, given)) = name.split_once(',') {
        (family.trim(), given.trim())
    } else if let Some((given, family)) = name.rsplit_once(char::is_whitespace) {
        (family.trim(), given.trim())
    } else {
        (name, "")
    };
    format!("{} {}", family.to_lowercase(), given.to_lowercase())
}

fn person_sort_key(person: &Person) -> String {
    [
        person.name.as_str(),
        person.prefix.as_deref().unwrap_or_default(),
        person.given_name.as_deref().unwrap_or_default(),
        person.suffix.as_deref().unwrap_or_default(),
    ]
    .into_iter()
    .map(str::trim)
    .filter(|part| !part.is_empty())
    .map(str::to_lowercase)
    .collect::<Vec<_>>()
    .join(" ")
}

fn csl_persons(item: &CslJsonItem, field: &str) -> Vec<Person> {
    let Some(CslJsonValue::Names(names)) = item.0.get(field) else {
        return Vec::new();
    };
    names
        .iter()
        .map(|name| match name {
            CslJsonName::Literal(value) => Person {
                name: value.literal.clone(),
                given_name: None,
                prefix: None,
                suffix: None,
                comma_suffix: false,
                alias: None,
            },
            CslJsonName::Item(value) => Person {
                name: if let Some(non_dropping_particle) = &value.non_dropping_particle {
                    format!("{non_dropping_particle} {}", value.family)
                } else {
                    value.family.clone()
                },
                given_name: value.given.clone(),
                prefix: value.dropping_particle.clone(),
                suffix: value.suffix.clone(),
                comma_suffix: value.comma_suffix.unwrap_or_default(),
                alias: None,
            },
        })
        .collect()
}

fn csl_date(item: &CslJsonItem, field: &str, key: &str) -> Result<Option<Date>, BibliographyError> {
    let Some(value) = item.0.get(field) else {
        return Ok(None);
    };
    let CslJsonValue::Date(date) = value else {
        return Err(BibliographyError::InvalidEntry {
            key: key.to_owned(),
            detail: format!("CSL-JSON field `{field}` must be a date object"),
        });
    };
    let fixed = checked_fixed_csl_date(key, field, date)?;
    let date = fixed.start;
    Ok(Some(Date {
        year: i32::from(date.year),
        month: date.month,
        day: date.day,
        approximate: date.circa,
        season: date.season,
    }))
}

fn checked_fixed_csl_date(
    key: &str,
    field: &str,
    date: &CslJsonDateValue,
) -> Result<hayagriva::citationberg::json::FixedDateRange, BibliographyError> {
    let validation = validate_csl_date_parts(date).and_then(|()| {
        hayagriva::citationberg::json::FixedDateRange::try_from(date.clone())
            .map_err(|_| "date-parts must contain one date or a two-date range".to_owned())
    });
    validation.map_err(|detail| BibliographyError::InvalidEntry {
        key: key.to_owned(),
        detail: format!("CSL-JSON field `{field}` is invalid: {detail}"),
    })
}

fn validate_csl_date_parts(date: &CslJsonDateValue) -> Result<(), String> {
    if let CslJsonDateValue::DateParts { date_parts, .. } = date {
        if date_parts.0.is_empty() || date_parts.0.len() > 2 {
            return Err("expected one date or a two-date range".to_owned());
        }
        for part in &date_parts.0 {
            validate_csl_date_part(part)?;
        }
    }
    Ok(())
}

fn validate_csl_date_part(part: &hayagriva::citationberg::json::VecDate) -> Result<(), String> {
    if part.0.is_empty() {
        return Err("date range component has no year".to_owned());
    }
    if part.0.len() > 3 {
        return Err("date parts may contain only year, month, and day".to_owned());
    }
    if part.0.get(1).is_some_and(|month| !(1..=12).contains(month)) {
        return Err("month must be between 1 and 12".to_owned());
    }
    if part.0.get(2).is_some_and(|day| !(1..=31).contains(day)) {
        return Err("day must be between 1 and 31".to_owned());
    }
    Ok(())
}

fn person_name(person: &Person) -> String {
    person.name_first(false, false)
}

/// Resolve Pandoc-style citations outside code, math, and explicit link/image labels.
/// Citation-looking text inside link or image labels remains authored text so labels and
/// destinations are not rewritten during citation substitution.
pub fn resolve_citations(
    markdown: &str,
    entries: &BTreeMap<String, BibliographyEntry>,
    options: &BibliographyOptions,
    source_line_offset: usize,
) -> Result<ResolvedBibliography, BibliographyError> {
    resolve_citations_with_math(markdown, entries, options, source_line_offset, false)
}

/// Resolve citations while matching the importer's treatment of dollar-delimited math.
pub fn resolve_citations_with_math(
    markdown: &str,
    entries: &BTreeMap<String, BibliographyEntry>,
    options: &BibliographyOptions,
    source_line_offset: usize,
    enable_math: bool,
) -> Result<ResolvedBibliography, BibliographyError> {
    if options.et_al_after == 0 {
        return Err(BibliographyError::InvalidEtAlAfter);
    }
    let mut parser_options = crate::from_markdown::markdown_options(enable_math);
    let formatted_starts = formatted_citation_starts(markdown, parser_options);
    // Keep strikethrough delimiters in source text so paired tildes in valid keys stay intact.
    parser_options.remove(Options::ENABLE_STRIKETHROUGH);
    let mut pending = Vec::new();
    let mut used = Vec::new();
    let mut used_set = BTreeSet::new();
    let mut first_citation_lines = BTreeMap::new();
    let source_ranges = citation_source_ranges(markdown, parser_options);
    for source_range in &source_ranges {
        let source = &markdown[source_range.range.clone()];
        let eligible_ranges = source_ranges
            .iter()
            .filter(|candidate| candidate.block == source_range.block)
            .map(|candidate| candidate.range.clone())
            .collect::<Vec<_>>();
        for token in citation_tokens(
            source,
            source_range.range.start,
            markdown,
            source_line_offset,
            &source_range.block,
            &eligible_ranges,
            &formatted_starts,
        )? {
            for source_key in &token.keys {
                if !entries.contains_key(&source_key.key) {
                    return Err(BibliographyError::UndefinedKey {
                        key: source_key.key.clone(),
                        line: source_line(markdown, source_key.offset, source_line_offset),
                    });
                }
                if used_set.insert(source_key.key.clone()) {
                    used.push(source_key.key.clone());
                    first_citation_lines.insert(
                        source_key.key.clone(),
                        source_line(markdown, source_key.offset, source_line_offset),
                    );
                }
            }
            pending.push(PendingCitation {
                range: source_range.range.start + token.range.start
                    ..source_range.range.start + token.range.end,
                request: CitationRequestSpec {
                    keys: token.keys,
                    narrative: token.narrative,
                },
            });
        }
    }
    let requests = pending
        .iter()
        .map(|citation| citation.request.clone())
        .collect::<Vec<_>>();
    let (rendered_citations, references) =
        render_batch(entries, &used, &first_citation_lines, &requests, options)?;
    let mut edits = pending
        .iter()
        .enumerate()
        .map(|(request_index, citation)| CitationEdit {
            range: citation.range.clone(),
            request_index,
        })
        .collect::<Vec<_>>();
    edits.sort_by_key(|edit| edit.range.start);
    let mut resolved = markdown.to_owned();
    for edit in edits.into_iter().rev() {
        resolved.replace_range(
            edit.range,
            &crate::from_markdown::escape_markdown_literal(&rendered_citations[edit.request_index]),
        );
    }
    let unused_keys = entries
        .keys()
        .filter(|key| !used_set.contains(*key))
        .cloned()
        .collect();
    Ok(ResolvedBibliography {
        markdown: resolved,
        used_keys: used,
        unused_keys,
        references,
    })
}

/// Only a parser-confirmed opening delimiter can turn an adjoining underscore or
/// tilde into a citation boundary. Use the full manuscript so escapes, flanking
/// rules, nesting and unmatched runs have the same context as in the importer.
/// The separate source-range pass still treats tildes within keys as literal.
fn formatted_citation_starts(markdown: &str, options: Options) -> BTreeSet<usize> {
    let mut starts = BTreeSet::new();
    if !markdown.contains(['_', '~']) {
        return starts;
    }
    let mut opening = false;
    for (event, range) in Parser::new_ext(markdown, options).into_offset_iter() {
        if opening
            && matches!(&event, Event::Text(text) if text.starts_with('@') || text.starts_with("-@"))
        {
            starts.insert(range.start);
        }
        opening = matches!(
            event,
            Event::Start(Tag::Emphasis | Tag::Strong | Tag::Strikethrough)
        );
    }
    starts
}

fn citation_source_ranges(markdown: &str, options: Options) -> Vec<CitationSourceRange> {
    fn flush(current: &mut Option<Range<usize>>, ranges: &mut Vec<Range<usize>>) {
        if let Some(range) = current.take()
            && !range.is_empty()
        {
            ranges.push(range);
        }
    }

    fn finish_block(
        current: &mut Option<Range<usize>>,
        block_start: &mut Option<usize>,
        pending_ranges: &mut Vec<Range<usize>>,
        ranges: &mut Vec<CitationSourceRange>,
        block_end: usize,
    ) {
        flush(current, pending_ranges);
        if let Some(start) = block_start.take() {
            let block = start..block_end;
            ranges.extend(pending_ranges.drain(..).map(|range| CitationSourceRange {
                range,
                block: block.clone(),
            }));
        } else {
            pending_ranges.clear();
        }
    }

    let mut ranges = Vec::new();
    let mut pending_ranges = Vec::new();
    let mut current = None;
    let mut block_start = None;
    let mut in_text_block = false;
    let mut in_code_block = false;
    let mut link_or_image_depth = 0usize;
    let mut follows_line_break = false;
    for (event, range) in Parser::new_ext(markdown, options).into_offset_iter() {
        match event {
            Event::Start(Tag::Paragraph) | Event::Start(Tag::Heading { .. }) => {
                finish_block(
                    &mut current,
                    &mut block_start,
                    &mut pending_ranges,
                    &mut ranges,
                    range.start,
                );
                block_start = Some(range.start);
                in_text_block = true;
                follows_line_break = false;
            }
            Event::End(TagEnd::Paragraph) | Event::End(TagEnd::Heading(_)) => {
                finish_block(
                    &mut current,
                    &mut block_start,
                    &mut pending_ranges,
                    &mut ranges,
                    range.end,
                );
                in_text_block = false;
                follows_line_break = false;
            }
            Event::Start(Tag::TableCell) => {
                finish_block(
                    &mut current,
                    &mut block_start,
                    &mut pending_ranges,
                    &mut ranges,
                    range.start,
                );
                block_start = Some(range.start);
                in_text_block = true;
                follows_line_break = false;
            }
            Event::End(TagEnd::TableCell) => {
                finish_block(
                    &mut current,
                    &mut block_start,
                    &mut pending_ranges,
                    &mut ranges,
                    range.end,
                );
                in_text_block = false;
                follows_line_break = false;
            }
            Event::Start(Tag::Item) => {
                finish_block(
                    &mut current,
                    &mut block_start,
                    &mut pending_ranges,
                    &mut ranges,
                    range.start,
                );
                block_start = Some(range.start);
                in_text_block = true;
                follows_line_break = false;
            }
            Event::End(TagEnd::Item) => {
                finish_block(
                    &mut current,
                    &mut block_start,
                    &mut pending_ranges,
                    &mut ranges,
                    range.end,
                );
                in_text_block = false;
                follows_line_break = false;
            }
            Event::Start(Tag::CodeBlock(_)) => {
                flush(&mut current, &mut pending_ranges);
                in_code_block = true;
            }
            Event::End(TagEnd::CodeBlock) => {
                flush(&mut current, &mut pending_ranges);
                in_code_block = false;
            }
            Event::Start(Tag::Link { .. }) | Event::Start(Tag::Image { .. }) => {
                flush(&mut current, &mut pending_ranges);
                link_or_image_depth += 1;
                follows_line_break = false;
            }
            Event::End(TagEnd::Link) | Event::End(TagEnd::Image) => {
                flush(&mut current, &mut pending_ranges);
                link_or_image_depth = link_or_image_depth.saturating_sub(1);
                follows_line_break = false;
            }
            Event::Text(_) if in_text_block && !in_code_block && link_or_image_depth == 0 => {
                if let Some(previous) = current.as_mut() {
                    if previous.end <= range.start
                        && citation_gap_can_join(
                            &markdown[previous.end..range.start],
                            follows_line_break,
                        )
                    {
                        previous.end = range.end;
                    } else {
                        flush(&mut current, &mut pending_ranges);
                        current = Some(range);
                    }
                } else {
                    current = Some(range);
                }
                follows_line_break = false;
            }
            Event::SoftBreak | Event::HardBreak
                if in_text_block && !in_code_block && link_or_image_depth == 0 =>
            {
                if let Some(previous) = current.as_mut() {
                    if previous.end <= range.start
                        && citation_gap_can_join(&markdown[previous.end..range.start], false)
                    {
                        previous.end = range.end;
                        follows_line_break = true;
                    } else {
                        flush(&mut current, &mut pending_ranges);
                        follows_line_break = false;
                    }
                } else {
                    follows_line_break = true;
                }
            }
            _ => {
                flush(&mut current, &mut pending_ranges);
                follows_line_break = false;
            }
        }
    }
    finish_block(
        &mut current,
        &mut block_start,
        &mut pending_ranges,
        &mut ranges,
        markdown.len(),
    );
    ranges
}

fn citation_gap_can_join(gap: &str, follows_line_break: bool) -> bool {
    if gap.bytes().all(|byte| byte.is_ascii_whitespace()) {
        return true;
    }

    let mut at_line_start = follows_line_break;
    let mut saw_blockquote_prefix = false;
    for byte in gap.bytes() {
        match byte {
            b'\n' | b'\r' => at_line_start = true,
            b' ' | b'\t' => {}
            b'>' if at_line_start => {
                saw_blockquote_prefix = true;
                at_line_start = true;
            }
            _ => return false,
        }
    }
    saw_blockquote_prefix
}

fn is_backslash_escaped(markdown: &str, offset: usize) -> bool {
    let bytes = markdown.as_bytes();
    let mut start = offset.min(bytes.len());
    while start > 0 && bytes[start - 1] == b'\\' {
        start -= 1;
    }
    (offset.min(bytes.len()) - start) % 2 == 1
}

fn citation_tokens(
    text: &str,
    source_start: usize,
    markdown: &str,
    source_line_offset: usize,
    block_range: &Range<usize>,
    eligible_ranges: &[Range<usize>],
    formatted_starts: &BTreeSet<usize>,
) -> Result<Vec<CitationToken>, BibliographyError> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'[' && !is_backslash_escaped(markdown, source_start + index) {
            if let Some((end, keys)) = parse_citation_group(text, index) {
                found.push(CitationToken {
                    range: index..end,
                    keys: keys
                        .into_iter()
                        .map(|mut source_key| {
                            source_key.offset += source_start;
                            source_key
                        })
                        .collect(),
                    narrative: false,
                });
                index = end;
                continue;
            }
            if let Some(source_key) = first_citation_key_in_rejected_group(
                markdown,
                block_range,
                source_start + index,
                eligible_ranges,
                formatted_starts,
            ) {
                return Err(BibliographyError::UnsupportedCitationForm {
                    key: source_key.key,
                    line: source_line(markdown, source_key.offset, source_line_offset),
                });
            }
        }
        if matches!(bytes[index], b'@' | b'-')
            && !is_backslash_escaped(markdown, source_start + index)
            && (bytes[index] == b'@' || bytes.get(index + 1) == Some(&b'@'))
        {
            match parse_narrative_citation_item(
                text,
                index,
                formatted_starts.contains(&(source_start + index)),
            ) {
                Ok(Some((end, mut key))) => {
                    key.offset += source_start;
                    found.push(CitationToken {
                        range: index..end,
                        keys: vec![key],
                        narrative: true,
                    });
                    index = end;
                    continue;
                }
                Ok(None) => {}
                Err(key) => {
                    let mut key = *key;
                    key.offset += source_start;
                    return Err(BibliographyError::UnsupportedCitationForm {
                        key: key.key,
                        line: source_line(markdown, key.offset, source_line_offset),
                    });
                }
            }
        }
        index += 1;
    }
    Ok(found)
}

fn first_citation_key_in_rejected_group(
    markdown: &str,
    block_range: &Range<usize>,
    opening_offset: usize,
    eligible_ranges: &[Range<usize>],
    formatted_starts: &BTreeSet<usize>,
) -> Option<CitationSourceKey> {
    let start = opening_offset.checked_sub(block_range.start)?;
    let block = markdown.get(block_range.clone())?;
    let bytes = block.as_bytes();
    let mut depth = 0usize;
    let mut citation_at_depth = None;
    let mut fallback_citation = None;
    let mut closed_opening_before_citation = false;

    for cursor in start..bytes.len() {
        let source_offset = block_range.start + cursor;
        let escaped = is_backslash_escaped(markdown, source_offset);
        match bytes[cursor] {
            b'[' if depth == 0 && closed_opening_before_citation => return None,
            b'[' if !escaped => {
                depth += 1;
            }
            b']' if !escaped => {
                if depth > 0 {
                    depth -= 1;
                    if citation_at_depth
                        .as_ref()
                        .is_some_and(|(_, citation_depth)| depth < *citation_depth)
                    {
                        return citation_at_depth.map(|(citation, _)| citation);
                    }
                    if depth == 0 {
                        closed_opening_before_citation = true;
                    }
                } else if let Some(citation) = fallback_citation {
                    return Some(citation);
                }
            }
            b'@' if !escaped
                && citation_at_depth.is_none()
                && eligible_ranges
                    .iter()
                    .any(|range| range.contains(&source_offset)) =>
            {
                let suppressed_boundary = cursor >= 2
                    && bytes[cursor - 1] == b'-'
                    && (formatted_starts.contains(&(source_offset - 1))
                        || matches!(
                            bytes[cursor - 2],
                            b'[' | b';' | b' ' | b'\t' | b'\r' | b'\n'
                        ));
                let candidate = parse_narrative_citation(
                    block,
                    cursor,
                    formatted_starts.contains(&source_offset),
                )
                .or_else(|| {
                    suppressed_boundary
                        .then(|| parse_citation_key(block, cursor))
                        .flatten()
                });
                if let Some((_, key)) = candidate {
                    let citation = CitationSourceKey {
                        key,
                        offset: source_offset + 1,
                        prefix: String::new(),
                        prefix_has_trailing_space: false,
                        suffix: String::new(),
                        suffix_has_leading_space: false,
                        locator: None,
                        suppress_author: false,
                    };
                    if depth > 0 {
                        citation_at_depth = Some((citation, depth));
                    } else if closed_opening_before_citation {
                        fallback_citation = Some(citation);
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_citation_group(text: &str, start: usize) -> Option<(usize, Vec<CitationSourceKey>)> {
    let mut segment_start = start + 1;
    let mut keys = Vec::new();
    loop {
        let item_start = next_citation_item_start(text, segment_start)?;
        let mut parsed = parse_citation_item(text, item_start).ok()??;
        let prefix = &text[segment_start..item_start];
        if prefix.contains(';') || citation_affix_has_unsupported_content(prefix) {
            return None;
        }
        (
            parsed.citation.prefix,
            _,
            parsed.citation.prefix_has_trailing_space,
        ) = normalize_citation_affix(prefix);
        let parsed_locator = parse_comma_locator(text, parsed.end).ok()?;
        if let Some((end, locator)) = parsed_locator {
            parsed.citation.locator = Some(locator);
            parsed.end = end;
        }
        let (delimiter, delimiter_byte) = citation_group_delimiter(text, parsed.end)?;
        let suffix = &text[parsed.end..delimiter];
        if citation_affix_has_unsupported_content(suffix)
            || next_citation_item_start(suffix, 0).is_some()
        {
            return None;
        }
        (
            parsed.citation.suffix,
            parsed.citation.suffix_has_leading_space,
            _,
        ) = normalize_citation_affix(suffix);
        keys.push(parsed.citation);
        match delimiter_byte {
            b';' => segment_start = delimiter + 1,
            b']' => {
                // Parsing the two affixes separately misses a strike spanning the key.
                // Leave paired tildes internal to a key alone.
                let group = &text[start..=delimiter];
                if group.contains('~')
                    && Parser::new_ext(group, Options::ENABLE_STRIKETHROUGH)
                        .into_offset_iter()
                        .any(|(event, range)| {
                            matches!(event, Event::Start(Tag::Strikethrough))
                                && keys
                                    .iter()
                                    .any(|key| range.contains(&(key.offset - start - 1)))
                        })
                {
                    return None;
                }
                return Some((delimiter + 1, keys));
            }
            _ => return None,
        }
    }
}

fn next_citation_item_start(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    for index in start..bytes.len() {
        if bytes[index] == b']' && !is_backslash_escaped(text, index) {
            return None;
        }
        if bytes[index] == b'@' && !is_backslash_escaped(text, index) {
            let item_start = if index > start && bytes[index - 1] == b'-' {
                index - 1
            } else {
                index
            };
            let Some(_) = parse_citation_key(text, index) else {
                continue;
            };
            if citation_has_boundary(text, item_start) {
                return Some(item_start);
            }
        }
    }
    None
}

fn citation_group_delimiter(text: &str, start: usize) -> Option<(usize, u8)> {
    let bytes = text.as_bytes();
    let mut nested_brackets = 0usize;
    for (index, byte) in bytes.iter().enumerate().skip(start) {
        if is_backslash_escaped(text, index) {
            continue;
        }
        match *byte {
            b'[' => nested_brackets += 1,
            b']' if nested_brackets == 0 => return Some((index, b']')),
            b']' => nested_brackets -= 1,
            b';' if nested_brackets == 0 => return Some((index, b';')),
            _ => {}
        }
    }
    None
}

fn parse_citation_item(text: &str, start: usize) -> Result<Option<ParsedCitationItem>, ()> {
    let bytes = text.as_bytes();
    let (at_start, suppress_author) =
        if bytes.get(start) == Some(&b'-') && bytes.get(start + 1) == Some(&b'@') {
            (start + 1, true)
        } else if bytes.get(start) == Some(&b'@') {
            (start, false)
        } else {
            return Ok(None);
        };
    let Some((key_end, key)) = parse_citation_key(text, at_start) else {
        return Ok(None);
    };
    Ok(Some(ParsedCitationItem {
        citation: CitationSourceKey {
            key,
            offset: at_start + 1,
            prefix: String::new(),
            prefix_has_trailing_space: false,
            suffix: String::new(),
            suffix_has_leading_space: false,
            locator: None,
            suppress_author,
        },
        key_end,
        end: key_end,
    }))
}

fn parse_comma_locator(text: &str, start: usize) -> Result<Option<(usize, CitationLocator)>, ()> {
    let bytes = text.as_bytes();
    let comma = skip_citation_space(bytes, start);
    if bytes.get(comma) != Some(&b',') {
        return Ok(None);
    }
    let Some((content_end, _)) = citation_group_delimiter(text, comma + 1) else {
        return Err(());
    };
    parse_locator_value(text, comma + 1, content_end)
}

fn parse_locator_value(
    text: &str,
    label_start: usize,
    content_end: usize,
) -> Result<Option<(usize, CitationLocator)>, ()> {
    let Some((label_end, kind, plural)) = parse_locator_label(text, label_start)? else {
        return Ok(None);
    };
    let bytes = text.as_bytes();
    let value_start = skip_citation_space(bytes, label_end);
    let Some(mut value_end) = parse_locator_component(text, value_start, content_end, kind)? else {
        return Err(());
    };
    let mut consumed_end = value_end;
    let mut passim = false;
    let mut passim_separator = String::new();

    if kind == CitationLocatorKind::Page {
        loop {
            let after_space = skip_citation_space(bytes, value_end);
            if bytes.get(after_space) == Some(&b',') {
                let next_start = skip_citation_space(bytes, after_space + 1);
                if let Some(passim_end) = page_passim_end(text, next_start, content_end) {
                    consumed_end = passim_end;
                    passim = true;
                    passim_separator = citation_passim_separator(&text[value_end..next_start]);
                    break;
                }
                match parse_locator_component(text, next_start, content_end, kind) {
                    Ok(Some(component_end)) => {
                        value_end = component_end;
                        consumed_end = component_end;
                        continue;
                    }
                    Ok(None) | Err(()) => break,
                }
            }
            if after_space > value_end
                && let Some(passim_end) = page_passim_end(text, after_space, content_end)
            {
                consumed_end = passim_end;
                passim = true;
                passim_separator = citation_passim_separator(&text[value_end..after_space]);
            }
            break;
        }
    }

    let value = normalize_citation_affix(&text[value_start..value_end])
        .0
        .replace('-', "–");
    if value.is_empty() {
        return Err(());
    }
    Ok(Some((
        consumed_end,
        CitationLocator {
            kind,
            plural,
            value,
            passim,
            passim_separator,
        },
    )))
}

fn parse_locator_label(
    text: &str,
    start: usize,
) -> Result<Option<(usize, CitationLocatorKind, bool)>, ()> {
    let bytes = text.as_bytes();
    let cursor = skip_citation_space(bytes, start);
    let (label_end, kind, plural) = if text[cursor..].starts_with("pp.") {
        (cursor + 3, CitationLocatorKind::Page, true)
    } else if text[cursor..].starts_with("p.") {
        (cursor + 2, CitationLocatorKind::Page, false)
    } else if text[cursor..].starts_with("chap.") {
        (cursor + 5, CitationLocatorKind::Chapter, false)
    } else {
        return Ok(None);
    };
    if bytes
        .get(label_end)
        .is_none_or(|byte| !byte.is_ascii_whitespace())
    {
        return Err(());
    }
    Ok(Some((label_end, kind, plural)))
}

fn parse_locator_component(
    text: &str,
    start: usize,
    end: usize,
    kind: CitationLocatorKind,
) -> Result<Option<usize>, ()> {
    let mut component_end = start;
    for (relative, character) in text[start..end].char_indices() {
        if !matches!(
            character,
            '0'..='9'
                | 'i'
                | 'v'
                | 'x'
                | 'l'
                | 'c'
                | 'd'
                | 'm'
                | 'I'
                | 'V'
                | 'X'
                | 'L'
                | 'C'
                | 'D'
                | 'M'
                | '-'
                | '–'
        ) {
            break;
        }
        component_end = start + relative + character.len_utf8();
    }
    if component_end == start {
        return Ok(None);
    }
    let component = &text[start..component_end];
    if component
        .bytes()
        .all(|byte| roman_numeral_value(byte).is_some())
        && text[component_end..end]
            .strip_prefix('.')
            .and_then(|tail| tail.chars().next())
            .is_some_and(char::is_alphabetic)
    {
        return Ok(None);
    }
    let valid = match kind {
        CitationLocatorKind::Page => is_locator_number_or_range(component),
        CitationLocatorKind::Chapter => is_page_locator_number(component),
    };
    if !valid
        || text[component_end..end]
            .chars()
            .next()
            .is_some_and(char::is_alphanumeric)
    {
        return Err(());
    }
    Ok(Some(component_end))
}

fn is_locator_number_or_range(value: &str) -> bool {
    let mut endpoints = value.split(['-', '–']);
    let Some(first) = endpoints.next() else {
        return false;
    };
    let Some(second) = endpoints.next() else {
        return is_page_locator_number(first);
    };
    endpoints.next().is_none() && is_page_locator_number(first) && is_page_locator_number(second)
}

fn page_passim_end(text: &str, start: usize, end: usize) -> Option<usize> {
    let passim_end = start.checked_add("passim".len())?;
    if passim_end > end || !text.get(start..passim_end)?.eq_ignore_ascii_case("passim") {
        return None;
    }
    if text
        .get(passim_end..end)?
        .chars()
        .next()
        .is_some_and(|character| character.is_alphanumeric() || character == '_')
    {
        return None;
    }
    Some(passim_end)
}

fn is_page_locator_number(value: &str) -> bool {
    !value.is_empty()
        && (value.bytes().all(|byte| byte.is_ascii_digit()) || is_well_formed_roman_numeral(value))
}

fn roman_numeral_value(byte: u8) -> Option<usize> {
    match byte.to_ascii_uppercase() {
        b'I' => Some(1),
        b'V' => Some(5),
        b'X' => Some(10),
        b'L' => Some(50),
        b'C' => Some(100),
        b'D' => Some(500),
        b'M' => Some(1_000),
        _ => None,
    }
}

fn is_well_formed_roman_numeral(value: &str) -> bool {
    let values = value
        .bytes()
        .map(roman_numeral_value)
        .collect::<Option<Vec<_>>>();
    let Some(values) = values else {
        return false;
    };
    let total = values
        .iter()
        .enumerate()
        .map(|(index, current)| {
            if values.get(index + 1).is_some_and(|next| next > current) {
                -(*current as isize)
            } else {
                *current as isize
            }
        })
        .sum::<isize>();
    if total <= 0 {
        return false;
    }

    let mut remaining = total as usize;
    let mut canonical = String::new();
    for (number, numeral) in [
        (1_000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ] {
        while remaining >= number {
            canonical.push_str(numeral);
            remaining -= number;
        }
    }
    remaining == 0 && canonical.eq_ignore_ascii_case(value)
}

fn citation_passim_separator(text: &str) -> String {
    if text.contains(',') {
        if text.chars().any(char::is_whitespace) {
            ", ".to_owned()
        } else {
            ",".to_owned()
        }
    } else {
        " ".to_owned()
    }
}

fn skip_citation_space(bytes: &[u8], mut cursor: usize) -> usize {
    let mut at_line_start = false;
    while let Some(byte) = bytes.get(cursor) {
        match byte {
            b'\\'
                if bytes
                    .get(cursor + 1)
                    .is_some_and(|byte| matches!(*byte, b'\n' | b'\r')) =>
            {
                cursor += 1;
                if bytes.get(cursor) == Some(&b'\r') {
                    cursor += 1;
                }
                if bytes.get(cursor) == Some(&b'\n') {
                    cursor += 1;
                }
                at_line_start = true;
            }
            b'\n' | b'\r' => {
                at_line_start = true;
                cursor += 1;
            }
            b' ' | b'\t' => cursor += 1,
            b'>' if at_line_start => cursor += 1,
            _ => break,
        }
    }
    cursor
}

/// Return normalized text and its leading and trailing space flags in the same pass.
fn normalize_citation_affix(text: &str) -> (String, bool, bool) {
    let mut leading = text.starts_with(char::is_whitespace);
    let bytes = text.as_bytes();
    let mut cursor = 0;
    let mut needs_space = false;
    let mut output = String::new();
    while cursor < bytes.len() {
        let next = skip_citation_space(bytes, cursor);
        if next > cursor {
            leading |= cursor == 0;
            cursor = next;
            needs_space = true;
            continue;
        }
        let character = text[cursor..]
            .chars()
            .next()
            .expect("cursor is within the citation affix");
        if needs_space && !output.is_empty() {
            output.push(' ');
        }
        output.push(character);
        cursor += character.len_utf8();
        needs_space = false;
    }
    (
        output,
        leading,
        needs_space || text.ends_with(char::is_whitespace),
    )
}

fn parse_narrative_citation(text: &str, start: usize, formatted: bool) -> Option<(usize, String)> {
    let (end, key) = parse_citation_key(text, start)?;
    if !formatted && !citation_has_boundary(text, start) {
        return None;
    }
    Some((end, key))
}

fn parse_narrative_citation_item(
    text: &str,
    start: usize,
    formatted: bool,
) -> Result<Option<(usize, CitationSourceKey)>, Box<CitationSourceKey>> {
    let parsed = match parse_citation_item(text, start) {
        Ok(Some(parsed)) => parsed,
        Ok(None) => return Ok(None),
        Err(()) => return Ok(None),
    };
    if !formatted && !citation_has_boundary(text, start) {
        return Ok(None);
    }
    let mut end = parsed.key_end;
    let mut citation = parsed.citation;
    match parse_bracket_locator(text, end) {
        Ok(Some((locator_end, locator))) => {
            citation.locator = Some(locator);
            end = locator_end;
        }
        Ok(None) => {}
        Err(()) => return Err(Box::new(citation)),
    }
    Ok(Some((end, citation)))
}

fn citation_has_boundary(text: &str, start: usize) -> bool {
    let previous = text[..start].chars().next_back();
    !previous.is_some_and(|character| {
        character.is_alphanumeric() || matches!(character, '_' | '.' | '%' | '+' | '-' | '~')
    })
}

fn parse_bracket_locator(text: &str, start: usize) -> Result<Option<(usize, CitationLocator)>, ()> {
    let bytes = text.as_bytes();
    let bracket = skip_citation_space(bytes, start);
    if bytes.get(bracket) != Some(&b'[') {
        return Ok(None);
    }
    if parse_locator_label(text, bracket + 1)?.is_none() {
        return Ok(None);
    }
    let mut close = bracket + 1;
    while let Some(byte) = bytes.get(close) {
        if *byte == b'[' && !is_backslash_escaped(text, close) {
            return Err(());
        }
        if *byte == b']' && !is_backslash_escaped(text, close) {
            break;
        }
        close += 1;
    }
    if bytes.get(close) != Some(&b']') {
        return Err(());
    }
    let Some((value_end, locator)) = parse_locator_value(text, bracket + 1, close)? else {
        return Err(());
    };
    if !text[value_end..close].trim().is_empty() {
        return Err(());
    }
    Ok(Some((close + 1, locator)))
}

fn parse_citation_key(text: &str, start: usize) -> Option<(usize, String)> {
    let (end, key) = parse_citation_reference(text, start)?;
    (!is_paper_reference_prefix(&key)).then_some((end, key))
}

fn parse_citation_reference(text: &str, start: usize) -> Option<(usize, String)> {
    let bytes = text.as_bytes();
    if bytes.get(start) != Some(&b'@') {
        return None;
    }
    let mut cursor = start + 1;
    while bytes.get(cursor).is_some_and(|byte| is_key_byte(*byte)) {
        cursor += 1;
    }
    let mut end = cursor;
    while end > start + 1 && bytes[end - 1].is_ascii_punctuation() && is_key_byte(bytes[end - 1]) {
        end -= 1;
    }
    if end == start + 1 {
        return None;
    }
    let key = &text[start + 1..end];
    if validate_citation_key(key).is_err() {
        return None;
    }
    Some((end, key.to_owned()))
}

fn citation_affix_has_unsupported_content(text: &str) -> bool {
    if text.bytes().any(|byte| matches!(byte, b'[' | b']'))
        || citation_affix_has_backslash_escape(text)
        || citation_affix_has_inline_markdown(text)
        || citation_affix_has_character_reference(text)
    {
        return true;
    }
    for (start, byte) in text.bytes().enumerate() {
        if byte != b'@' || is_backslash_escaped(text, start) {
            continue;
        }
        let Some(_) = parse_citation_reference(text, start) else {
            continue;
        };
        if citation_has_boundary(text, start) {
            return true;
        }
    }
    false
}

fn citation_affix_has_backslash_escape(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes
        .iter()
        .enumerate()
        .any(|(index, byte)| *byte == b'\\' && !matches!(bytes.get(index + 1), Some(b'\n' | b'\r')))
}

fn citation_affix_has_inline_markdown(text: &str) -> bool {
    Parser::new_ext(text, Options::all()).any(|event| {
        matches!(
            event,
            Event::Start(Tag::Emphasis | Tag::Strong | Tag::Strikethrough) | Event::Code(_)
        )
    })
}

fn citation_affix_has_character_reference(text: &str) -> bool {
    let bytes = text.as_bytes();
    for (start, byte) in bytes.iter().enumerate() {
        if *byte != b'&' {
            continue;
        }
        let mut cursor = start + 1;
        if bytes.get(cursor) == Some(&b'#') {
            cursor += 1;
            let hexadecimal = matches!(bytes.get(cursor), Some(b'x' | b'X'));
            if hexadecimal {
                cursor += 1;
            }
            let digits_start = cursor;
            while bytes.get(cursor).is_some_and(|byte| {
                if hexadecimal {
                    byte.is_ascii_hexdigit()
                } else {
                    byte.is_ascii_digit()
                }
            }) {
                cursor += 1;
            }
            if cursor > digits_start && bytes.get(cursor) == Some(&b';') {
                return true;
            }
        } else if bytes.get(cursor).is_some_and(u8::is_ascii_alphabetic) {
            cursor += 1;
            while bytes.get(cursor).is_some_and(u8::is_ascii_alphanumeric) {
                cursor += 1;
            }
            if bytes.get(cursor) == Some(&b';') {
                return true;
            }
        }
    }
    false
}

fn is_key_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || byte >= 0x80
        || matches!(
            byte,
            b'_' | b'-' | b':' | b'.' | b'/' | b'#' | b'%' | b'+' | b'?' | b'&' | b'~'
        )
}

fn is_paper_reference_prefix(key: &str) -> bool {
    ["fig:", "tbl:", "eq:", "sec:"]
        .iter()
        .any(|prefix| key.starts_with(prefix))
}

fn source_line(markdown: &str, offset: usize, source_line_offset: usize) -> usize {
    source_line_offset + count_line_breaks(&markdown.as_bytes()[..offset]) + 1
}

/// Count source line breaks in a manuscript prefix, treating CRLF as one break.
pub fn count_line_breaks(bytes: &[u8]) -> usize {
    let mut line_breaks = 0;
    let mut previous_was_carriage_return = false;
    for byte in bytes {
        match byte {
            b'\r' => {
                line_breaks += 1;
                previous_was_carriage_return = true;
            }
            b'\n' => {
                if !previous_was_carriage_return {
                    line_breaks += 1;
                }
                previous_was_carriage_return = false;
            }
            _ => previous_was_carriage_return = false,
        }
    }
    line_breaks
}

/// Render used references. Numbering is assigned from first citation order;
/// bibliography sorting is allowed to move entries without renumbering markers.
pub fn render_references(
    entries: &BTreeMap<String, BibliographyEntry>,
    used_keys: &[String],
    options: &BibliographyOptions,
) -> Result<Vec<FormattedReference>, BibliographyError> {
    if options.et_al_after == 0 {
        return Err(BibliographyError::InvalidEtAlAfter);
    }
    let used_keys = unique_keys(used_keys);
    let requests = used_keys
        .iter()
        .map(|key| CitationRequestSpec {
            keys: vec![CitationSourceKey::plain(key.clone())],
            narrative: false,
        })
        .collect::<Vec<_>>();
    let first_citation_lines = used_keys
        .iter()
        .map(|key| (key.clone(), 1))
        .collect::<BTreeMap<_, _>>();
    render_batch(
        entries,
        &used_keys,
        &first_citation_lines,
        &requests,
        options,
    )
    .map(|(_, references)| references)
}

fn unique_keys(keys: &[String]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    keys.iter()
        .filter(|key| seen.insert(key.as_str()))
        .cloned()
        .collect()
}

fn render_batch(
    entries: &BTreeMap<String, BibliographyEntry>,
    used_keys: &[String],
    first_citation_lines: &BTreeMap<String, usize>,
    requests: &[CitationRequestSpec],
    options: &BibliographyOptions,
) -> Result<(Vec<String>, Vec<FormattedReference>), BibliographyError> {
    if options.et_al_after == 0 {
        return Err(BibliographyError::InvalidEtAlAfter);
    }
    let used_keys = unique_keys(used_keys);
    if used_keys.is_empty() {
        return Ok((vec![String::new(); requests.len()], Vec::new()));
    }
    let records = used_keys
        .iter()
        .map(|key| {
            entries
                .get(key)
                .ok_or_else(|| BibliographyError::UnknownUsedKey { key: key.clone() })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let adapted = records
        .iter()
        .map(|record| {
            adapted_entry(
                record,
                options,
                first_citation_lines.get(&record.key).copied().unwrap_or(1),
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let positions = used_keys
        .iter()
        .enumerate()
        .map(|(index, key)| (key.as_str(), index))
        .collect::<BTreeMap<_, _>>();
    let style_xml = style_xml(options);
    let (style, locales) = parse_style(&style_xml)?;
    let unframed_style_xml = style_xml_with_citation_layout(options, false, false);
    let (unframed_style, _) = parse_style(&unframed_style_xml)?;
    let suppressed_author_style = if options.style == CitationStyle::AuthorYear {
        let xml = style_xml_with_citation_layout(options, false, true);
        Some(parse_style(&xml)?.0)
    } else {
        None
    };
    let mut driver = BibliographyDriver::new();
    let probe_count = if options.style == CitationStyle::AuthorYear {
        // The CSL engine compares complete citation strings when assigning year suffixes. Probe
        // every key in normal form so prose and parenthetical requests share one disambiguation set.
        for entry in &adapted {
            driver.citation(CitationRequest::from_items(
                vec![CitationItem::with_entry(entry)],
                &style,
                &locales,
            ));
        }
        adapted.len()
    } else {
        0
    };
    let mut citation_plans = Vec::with_capacity(requests.len());
    let mut citation_request_count = 0;
    for request in requests {
        if request.keys.iter().any(citation_item_has_metadata) {
            let prose_narrative = request.narrative
                && options.style == CitationStyle::AuthorYear
                && request.keys.len() == 1
                && !request.keys[0].suppress_author;
            let mut item_indexes = Vec::with_capacity(request.keys.len());
            for citation in &request.keys {
                let Some(index) = positions.get(citation.key.as_str()) else {
                    return Err(BibliographyError::UnknownUsedKey {
                        key: citation.key.clone(),
                    });
                };
                let item_style = if citation.suppress_author
                    && let Some(suppressed_author_style) = &suppressed_author_style
                {
                    suppressed_author_style
                } else if prose_narrative {
                    &style
                } else {
                    &unframed_style
                };
                let item = citation_item(&adapted[*index], citation);
                let item = if prose_narrative {
                    item.kind(CitePurpose::Prose)
                } else {
                    item
                };
                driver.citation(CitationRequest::from_items(
                    vec![item],
                    item_style,
                    &locales,
                ));
                item_indexes.push(citation_request_count);
                citation_request_count += 1;
            }
            if prose_narrative {
                citation_plans.push(CitationRenderPlan::Narrative(item_indexes[0]));
            } else {
                citation_plans.push(CitationRenderPlan::Compose(item_indexes));
            }
        } else {
            let items = request
                .keys
                .iter()
                .map(|citation| {
                    let Some(index) = positions.get(citation.key.as_str()) else {
                        return Err(BibliographyError::UnknownUsedKey {
                            key: citation.key.clone(),
                        });
                    };
                    let item = citation_item(&adapted[*index], citation);
                    Ok(
                        if request.narrative && options.style == CitationStyle::AuthorYear {
                            item.kind(CitePurpose::Prose)
                        } else {
                            item
                        },
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
            driver.citation(CitationRequest::from_items(items, &style, &locales));
            citation_plans.push(CitationRenderPlan::Whole(citation_request_count));
            citation_request_count += 1;
        }
    }
    let rendered = driver.finish(BibliographyRequest {
        style: &style,
        locale: None,
        locale_files: &locales,
    });
    let raw_citations = rendered
        .citations
        .into_iter()
        .skip(probe_count)
        .map(|citation| format!("{:#}", citation.citation))
        .collect::<Vec<_>>();
    if raw_citations.len() != citation_request_count {
        return Err(BibliographyError::Formatting {
            detail: format!(
                "style emitted {} citation results for {} rendered requests",
                raw_citations.len(),
                citation_request_count
            ),
        });
    }
    let mut citations = Vec::with_capacity(requests.len());
    for (request, plan) in requests.iter().zip(citation_plans) {
        match plan {
            CitationRenderPlan::Whole(index) => citations.push(raw_citations[index].clone()),
            CitationRenderPlan::Compose(indexes) => {
                let items = request
                    .keys
                    .iter()
                    .zip(indexes)
                    .map(|(citation, raw_index)| {
                        decorate_citation_item(&raw_citations[raw_index], citation, false)
                    })
                    .collect::<Vec<_>>();
                citations.push(wrap_citation_group(items, options.style));
            }
            CitationRenderPlan::Narrative(index) => {
                let citation = &request.keys[0];
                citations.push(decorate_citation_item(
                    &raw_citations[index],
                    citation,
                    true,
                ));
            }
        }
    }
    for (index, request) in requests.iter().enumerate() {
        if !request.narrative || request.keys.len() != 1 || request.keys[0].suppress_author {
            continue;
        }
        let key = &request.keys[0].key;
        let record_index = positions[key.as_str()];
        let entry = &adapted[record_index];
        if options.style == CitationStyle::Numeric && entry_has_author(entry) {
            let prefix =
                numeric_narrative_author(&entries[key], options, first_citation_lines[key])?;
            citations[index] = format!("{prefix} {}", citations[index].trim());
        } else if options.style == CitationStyle::Numeric
            && !entry_has_author(entry)
            && let Some(title) = entry.title().map(|title| title.value.to_string())
        {
            citations[index] = format!("{title} {}", citations[index].trim());
        }
    }
    let mut rendered_references = BTreeMap::new();
    if let Some(bibliography) = rendered.bibliography {
        for item in bibliography.items {
            rendered_references.insert(item.key, format!("{:#}", item.content));
        }
    }
    let ordered = ordered_records(&records, options);
    let numbers = used_keys
        .iter()
        .enumerate()
        .map(|(index, key)| (key.as_str(), index + 1))
        .collect::<BTreeMap<_, _>>();
    let references = ordered
        .into_iter()
        .map(|record| {
            let Some(mut text) = rendered_references.remove(&record.key) else {
                return Err(BibliographyError::Formatting {
                    detail: format!("style did not emit reference `{}`", record.key),
                });
            };
            let is_korean = record.is_korean() && !options.english_only;
            if is_korean && options.korean_rule == KoreanReferenceRule::TranslationNextLine {
                text = text.replace(TITLE_EN_LINE_MARKER, "\n");
            } else {
                text = text.replace(TITLE_EN_LINE_MARKER, "");
            }
            text = text.trim().to_owned();
            if text.is_empty() {
                return Err(BibliographyError::EmptyReference {
                    key: record.key.clone(),
                });
            }
            let number =
                (options.style == CitationStyle::Numeric).then(|| numbers[record.key.as_str()]);
            if options.style == CitationStyle::Numeric {
                if is_korean {
                    text.push_str(" (in Korean)");
                }
                text = format!("[{}] {text}", number.unwrap());
            }
            Ok(FormattedReference {
                key: record.key.clone(),
                number,
                text,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok((citations, references))
}

fn citation_item_has_metadata(citation: &CitationSourceKey) -> bool {
    !citation.prefix.is_empty()
        || !citation.suffix.is_empty()
        || citation.locator.is_some()
        || citation.suppress_author
}

fn citation_item<'a>(entry: &'a Entry, citation: &'a CitationSourceKey) -> CitationItem<'a, Entry> {
    let locator = citation.locator.as_ref().map(|locator| {
        SpecificLocator(
            match locator.kind {
                CitationLocatorKind::Page => Locator::Page,
                CitationLocatorKind::Chapter => Locator::Chapter,
            },
            LocatorPayload::Str(&locator.value),
        )
    });
    CitationItem::new(entry, locator, None, false, None)
}

fn wrap_citation_group(items: Vec<String>, style: CitationStyle) -> String {
    let (prefix, suffix, delimiter) = match style {
        CitationStyle::Numeric => ("[", "]", ", "),
        CitationStyle::AuthorYear => ("(", ")", "; "),
    };
    format!("{prefix}{}{suffix}", items.join(delimiter))
}

fn decorate_citation_item(
    text: &str,
    citation: &CitationSourceKey,
    full_narrative: bool,
) -> String {
    let mut output = String::new();
    let prefix = citation.prefix.trim();
    if !prefix.is_empty() {
        output.push_str(prefix);
        if citation.prefix_has_trailing_space {
            output.push(' ');
        }
    }
    let mut citation_text = citation
        .locator
        .as_ref()
        .map(|locator| apply_authored_locator_label(text, locator))
        .unwrap_or_else(|| text.to_owned());
    if let Some(locator) = citation.locator.as_ref().filter(|locator| locator.passim) {
        let separator = &locator.passim_separator;
        let passim = format!("{separator}passim");
        if full_narrative && let Some(index) = citation_text.rfind(')') {
            citation_text.insert_str(index, &passim);
        } else {
            citation_text.push_str(&passim);
        }
    }
    output.push_str(citation_text.trim());
    let suffix = citation.suffix.trim();
    if !suffix.is_empty() {
        if citation.suffix_has_leading_space {
            output.push(' ');
        }
        output.push_str(suffix);
    }
    output
}

fn apply_authored_locator_label(text: &str, locator: &CitationLocator) -> String {
    let expected = match locator.kind {
        CitationLocatorKind::Page if locator.plural => "pp.",
        CitationLocatorKind::Page => "p.",
        CitationLocatorKind::Chapter => "chap.",
    };
    let Some((index, current)) = rendered_locator_label(text, locator) else {
        return text.to_owned();
    };
    if current == expected {
        return text.to_owned();
    }
    format!(
        "{}{expected}{}",
        &text[..index],
        &text[index + current.len()..]
    )
}

fn rendered_locator_label(text: &str, locator: &CitationLocator) -> Option<(usize, &'static str)> {
    let rendered_labels: &[&str] = match locator.kind {
        CitationLocatorKind::Page => &["p.", "pp."],
        CitationLocatorKind::Chapter => &["chap.", "chapter", "ch."],
    };
    rendered_labels
        .iter()
        .flat_map(|label| {
            text.match_indices(label).filter_map(move |(index, _)| {
                let has_label_boundary = index == 0
                    || !text[..index]
                        .chars()
                        .next_back()
                        .is_some_and(|character| character.is_ascii_alphabetic());
                (has_label_boundary
                    && text[index + label.len()..]
                        .chars()
                        .next()
                        .is_some_and(char::is_whitespace))
                .then_some((index, *label))
            })
        })
        .max_by_key(|(index, _)| *index)
}

fn ordered_records<'a>(
    records: &[&'a BibliographyEntry],
    options: &BibliographyOptions,
) -> Vec<&'a BibliographyEntry> {
    let mut order = (0..records.len()).collect::<Vec<_>>();
    let translate_to_end = options.korean_rule == KoreanReferenceRule::TranslatedAtEnd;
    if options.style == CitationStyle::AuthorYear || translate_to_end {
        order.sort_by(|left_index, right_index| {
            let left = records[*left_index];
            let right = records[*right_index];
            let left_bucket = language_bucket(left, options, translate_to_end);
            let right_bucket = language_bucket(right, options, translate_to_end);
            left_bucket
                .cmp(&right_bucket)
                .then_with(|| sort_author(left, options).cmp(&sort_author(right, options)))
                .then_with(|| {
                    let left_year = (options.style == CitationStyle::AuthorYear)
                        .then(|| left.engine_entry.date_any().map(|date| date.year));
                    let right_year = (options.style == CitationStyle::AuthorYear)
                        .then(|| right.engine_entry.date_any().map(|date| date.year));
                    left_year.cmp(&right_year)
                })
                .then_with(|| left_index.cmp(right_index))
        });
    }
    order.into_iter().map(|index| records[index]).collect()
}

fn entry_has_author(entry: &Entry) -> bool {
    entry.authors().is_some_and(|authors| !authors.is_empty())
        || entry.editors().is_some_and(|editors| !editors.is_empty())
}

fn numeric_narrative_author(
    record: &BibliographyEntry,
    options: &BibliographyOptions,
    line: usize,
) -> Result<String, BibliographyError> {
    let use_english = uses_english_translation(record, options);
    let adapted = (!use_english && options.korean_rule == KoreanReferenceRule::RomanizedAuthor)
        .then(|| adapted_entry(record, options, line))
        .transpose()?;
    let citation_entry = adapted.as_ref().unwrap_or(&record.engine_entry);
    let people = if use_english && !record.author_en.is_empty() {
        record.author_en.as_slice()
    } else if use_english
        && (citation_entry
            .authors()
            .is_some_and(|authors| !authors.is_empty())
            || citation_entry
                .editors()
                .is_some_and(|editors| !editors.is_empty()))
    {
        return Err(BibliographyError::MissingEnglishField {
            key: record.key.clone(),
            field: "author_en",
            line,
        });
    } else if use_english {
        return required_english(record, "title_en", record.title_en.as_deref(), line);
    } else if let Some(authors) = citation_entry
        .authors()
        .filter(|authors| !authors.is_empty())
    {
        authors
    } else if let Some(editors) = citation_entry
        .editors()
        .filter(|editors| !editors.is_empty())
    {
        editors
    } else {
        return Ok(record.title.clone());
    };

    let use_et_al = people.len() > options.et_al_after;
    let visible = if use_et_al {
        &people[..options.et_al_after]
    } else {
        people
    };
    let names = visible
        .iter()
        .map(|person| {
            if person.name.trim().is_empty() {
                person_display_name(person)
            } else {
                person.name.trim().to_owned()
            }
        })
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    if use_et_al {
        Ok(format!("{names} et al."))
    } else {
        Ok(names)
    }
}

fn person_display_name(person: &Person) -> String {
    let mut name = [
        person.given_name.as_deref().unwrap_or_default(),
        person.prefix.as_deref().unwrap_or_default(),
        person.name.as_str(),
    ]
    .into_iter()
    .map(str::trim)
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" ");
    if let Some(suffix) = person
        .suffix
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if person.comma_suffix {
            name.push(',');
        }
        if !name.is_empty() {
            name.push(' ');
        }
        name.push_str(suffix);
    }
    name
}

fn language_bucket(
    record: &BibliographyEntry,
    options: &BibliographyOptions,
    translate_to_end: bool,
) -> u8 {
    let language = record
        .language
        .as_deref()
        .unwrap_or("en")
        .split(['-', '_'])
        .next()
        .unwrap_or("en")
        .to_ascii_lowercase();
    if translate_to_end {
        if language == "en" {
            0
        } else if language == "ko" {
            2
        } else {
            1
        }
    } else if options.korean_first {
        if language == "ko" {
            0
        } else if language == "en" {
            2
        } else {
            1
        }
    } else {
        0
    }
}

fn sort_author(record: &BibliographyEntry, options: &BibliographyOptions) -> String {
    let use_english = uses_english_translation(record, options);
    let author = if use_english {
        record.author_en_sort.as_deref()
    } else {
        record.author_sort.as_deref()
    };
    author
        .map(str::to_owned)
        .or_else(|| {
            record
                .engine_entry
                .editors()
                .filter(|editors| !editors.is_empty())
                .map(|editors| {
                    editors
                        .iter()
                        .map(person_sort_key)
                        .collect::<Vec<_>>()
                        .join("\0")
                })
        })
        .or_else(|| record.title_en.as_ref().filter(|_| use_english).cloned())
        .unwrap_or_else(|| record.title.clone())
        .trim()
        .to_lowercase()
}

fn uses_english_translation(record: &BibliographyEntry, options: &BibliographyOptions) -> bool {
    record.is_korean()
        && (options.english_only || options.korean_rule == KoreanReferenceRule::TranslatedAtEnd)
}

fn adapted_entry(
    record: &BibliographyEntry,
    options: &BibliographyOptions,
    line: usize,
) -> Result<Entry, BibliographyError> {
    let mut entry = record.engine_entry.clone();
    if !record.is_korean() {
        clear_short_title(&mut entry);
        return Ok(entry);
    }
    let translated = uses_english_translation(record, options);
    if translated {
        let title = required_english(record, "title_en", record.title_en.as_deref(), line)?;
        entry.set_title(FormatString::with_value(title));
        if record.container_title.is_some() || record.container_en.is_some() {
            let container =
                required_english(record, "container_en", record.container_en.as_deref(), line)?;
            let mut parents = entry.parents().to_vec();
            if parents.is_empty() {
                let mut parent =
                    Entry::new(&format!("{}:container", record.key), EntryType::Periodical);
                parent.set_title(FormatString::with_value(container));
                parents.push(parent);
            } else {
                parents[0].set_title(FormatString::with_value(container));
            }
            entry.set_parents(parents);
        }
        if !record.author_en.is_empty() {
            if record.authors.is_empty()
                && entry.editors().is_some_and(|editors| !editors.is_empty())
            {
                entry.set_editors(record.author_en.clone());
            } else {
                entry.set_authors(record.author_en.clone());
            }
        } else if !record.authors.is_empty()
            || entry.editors().is_some_and(|editors| !editors.is_empty())
        {
            return Err(BibliographyError::MissingEnglishField {
                key: record.key.clone(),
                field: "author_en",
                line,
            });
        }
        return Ok(entry);
    }
    match options.korean_rule {
        KoreanReferenceRule::TranslationNextLine | KoreanReferenceRule::KoreanAndEnglish => {
            let title_en = required_english(record, "title_en", record.title_en.as_deref(), line)?;
            entry.set_title(FormatString::with_short(record.title.clone(), title_en));
        }
        KoreanReferenceRule::EnglishThenKorean => {
            let title_en = required_english(record, "title_en", record.title_en.as_deref(), line)?;
            entry.set_title(FormatString::with_short(title_en, record.title.clone()));
        }
        KoreanReferenceRule::RomanizedAuthor => {
            if !record.authors.is_empty() {
                if record.author_roman.len() != record.authors.len() {
                    return Err(BibliographyError::InvalidRomanizedAuthorCount {
                        key: record.key.clone(),
                        expected: record.authors.len(),
                        found: record.author_roman.len(),
                    });
                }
                let pairs = record
                    .author_roman
                    .iter()
                    .enumerate()
                    .map(|(index, roman)| {
                        let korean = record.authors.get(index).cloned().unwrap_or_default();
                        if korean.is_empty() {
                            roman.clone()
                        } else {
                            format!("{roman} [{korean}]")
                        }
                    })
                    .collect::<Vec<_>>();
                entry.set_authors(pairs.into_iter().map(person_from_literal).collect());
            }
        }
        KoreanReferenceRule::TranslatedAtEnd => unreachable!("translated rule returned above"),
    }
    Ok(entry)
}

fn required_english(
    record: &BibliographyEntry,
    field: &'static str,
    value: Option<&str>,
    line: usize,
) -> Result<String, BibliographyError> {
    value
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned)
        .ok_or_else(|| BibliographyError::MissingEnglishField {
            key: record.key.clone(),
            field,
            line,
        })
}

fn clear_short_title(entry: &mut Entry) {
    if let Some(title) = entry.title().map(|title| title.value.to_string()) {
        // CSL `title-short` falls back to the full title when no short form exists. Keep an
        // explicit empty value so the bilingual title layout does not print English titles twice.
        entry.set_title(FormatString::with_short(title, ""));
    }
}

fn person_from_literal(name: impl Into<String>) -> Person {
    Person {
        name: name.into(),
        given_name: None,
        prefix: None,
        suffix: None,
        comma_suffix: false,
        alias: None,
    }
}

fn style_xml(options: &BibliographyOptions) -> String {
    style_xml_with_citation_layout(options, true, false)
}

fn style_xml_with_citation_layout(
    options: &BibliographyOptions,
    framed: bool,
    suppress_author: bool,
) -> String {
    let name_options = format!(
        "et-al-min=\"{}\" et-al-use-first=\"{}\"",
        options.et_al_after.saturating_add(1),
        options.et_al_after
    );
    let author_bibliography = format!(
        "<names variable=\"author\"><name name-as-sort-order=\"all\" sort-separator=\", \" delimiter=\", \" initialize-with=\". \" {name_options}/><substitute><names variable=\"editor\"/></substitute></names>"
    );
    let author_citation = format!(
        "<names variable=\"author\"><name form=\"short\" {name_options}/><substitute><names variable=\"editor\"/><text variable=\"title\"/></substitute></names>"
    );
    let author_citation = if suppress_author {
        "".to_owned()
    } else {
        author_citation
    };
    let title = if options.english_only {
        "<text variable=\"title\"/>".to_owned()
    } else {
        match options.korean_rule {
            KoreanReferenceRule::TranslationNextLine => format!("<group delimiter=\"{TITLE_EN_LINE_MARKER}\"><text variable=\"title\"/><text variable=\"title-short\"/></group>"),
            KoreanReferenceRule::KoreanAndEnglish => "<group delimiter=\" / \"><text variable=\"title\"/><text variable=\"title-short\"/></group>".to_owned(),
            KoreanReferenceRule::EnglishThenKorean => "<group delimiter=\" \"><text variable=\"title\"/><text variable=\"title-short\" prefix=\"(\" suffix=\")\"/></group>".to_owned(),
            KoreanReferenceRule::RomanizedAuthor | KoreanReferenceRule::TranslatedAtEnd => "<text variable=\"title\"/>".to_owned(),
        }
    };
    let doi = if options.doi {
        "<text variable=\"DOI\" prefix=\"https://doi.org/\"/>"
    } else {
        ""
    };
    // Suppressing names can make distinct authors with the same year look ambiguous. Normal-form
    // probes still assign real suffixes for same-author works; the suppressed layout must not
    // create new suffixes just because it omits those names.
    let year_suffix_disambiguation = if suppress_author { "false" } else { "true" };
    let publication_metadata =
        "<text variable=\"publisher\"/><text variable=\"edition\"/><text variable=\"URL\"/>";
    let citation_delimiter = match options.style {
        CitationStyle::Numeric => ", ",
        CitationStyle::AuthorYear => "; ",
    };
    let layout_frame = if framed {
        match options.style {
            CitationStyle::Numeric => "prefix=\"[\" suffix=\"]\"",
            CitationStyle::AuthorYear => "prefix=\"(\" suffix=\")\"",
        }
    } else {
        ""
    };
    let (format, citation) = match options.style {
        CitationStyle::Numeric => (
            "numeric",
            format!(
                "<citation><layout {layout_frame} delimiter=\"{citation_delimiter}\"><group delimiter=\", \"><text variable=\"citation-number\"/><group><label variable=\"locator\" form=\"short\" suffix=\" \"/><text variable=\"locator\"/></group></group></layout></citation>"
            ),
        ),
        CitationStyle::AuthorYear => (
            "author-date",
            format!(
                "<citation disambiguate-add-year-suffix=\"{year_suffix_disambiguation}\"><layout {layout_frame} delimiter=\"{citation_delimiter}\"><group delimiter=\", \">{author_citation}<group><choose><if variable=\"issued\"><date variable=\"issued\"><date-part name=\"year\"/></date></if><else><text value=\"n.d.\"/></else></choose><text variable=\"year-suffix\"/></group><group><label variable=\"locator\" form=\"short\" suffix=\" \"/><text variable=\"locator\"/></group></group></layout></citation>"
            ),
        ),
    };
    let style_variant = if framed {
        ""
    } else if suppress_author {
        "-suppressed-author"
    } else {
        "-unframed"
    };
    let bibliography_year = match options.style {
        CitationStyle::Numeric => "<date variable=\"issued\"><date-part name=\"year\"/></date>",
        CitationStyle::AuthorYear => {
            "<group><date variable=\"issued\"><date-part name=\"year\"/></date><text variable=\"year-suffix\"/></group>"
        }
    };
    let bibliography_sort = match options.style {
        CitationStyle::Numeric => "<sort><key variable=\"citation-number\"/></sort>",
        CitationStyle::AuthorYear => {
            "<sort><key variable=\"author\"/><key variable=\"issued\"/></sort>"
        }
    };
    format!(
        "<style xmlns=\"http://purl.org/net/xbiblio/csl\" version=\"1.0.2\" class=\"in-text\"><info><title>Agent HWP {format}{style_variant}</title><id>https://hwp-cli.staix.net/styles/{format}{style_variant}</id><link href=\"https://hwp-cli.staix.net/styles/{format}{style_variant}\" rel=\"self\"/></info><category citation-format=\"{format}\"/>{citation}<bibliography>{bibliography_sort}<layout>{}</layout></bibliography></style>",
        match options.style {
            CitationStyle::Numeric => format!(
                "<group delimiter=\". \">{author_bibliography}{bibliography_year}{title}<text variable=\"container-title\"/><text variable=\"volume\"/><text variable=\"issue\"/><text variable=\"page\"/>{doi}{publication_metadata}</group>"
            ),
            CitationStyle::AuthorYear => format!(
                "<group delimiter=\". \">{author_bibliography}{bibliography_year}{title}<text variable=\"container-title\"/><text variable=\"volume\"/><text variable=\"issue\"/><text variable=\"page\"/>{doi}{publication_metadata}</group>"
            ),
        }
    )
}

fn parse_style(
    xml: &str,
) -> Result<(IndependentStyle, Vec<hayagriva::citationberg::Locale>), BibliographyError> {
    let style = IndependentStyle::from_xml(xml).map_err(|error| BibliographyError::Formatting {
        detail: format!("{error}: {}", error.source),
    })?;
    let locale =
        LocaleFile::from_xml(EN_LOCALE).map_err(|error| BibliographyError::Formatting {
            detail: format!("{error}: {}", error.source),
        })?;
    Ok((style, vec![locale.into()]))
}

/// Convert formatted references to plain Markdown lines for the mapped reference role.
pub fn references_markdown(references: &[FormattedReference]) -> String {
    references
        .iter()
        .map(|reference| {
            let escaped = crate::from_markdown::escape_markdown_literal(&reference.text);
            escaped.replace('\n', "  \n")
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries() -> BTreeMap<String, BibliographyEntry> {
        parse_bibliography(
            r#"@article{ko,
  author={홍길동}, title={한글 제목}, title_en={Korean Title},
  journal={학술지}, container_en={Journal}, language={ko}, year={2024},
  author_roman={Hong Gil-dong}, author_en={Hong Gil-dong}, doi={10.1234/ko}
}
@article{en,
  author={Adams, Amy}, title={English Title}, journal={Journal}, year={2023},
  doi={10.1234/en}
}
"#,
            BibliographyFormat::BibTeX,
        )
        .unwrap()
    }

    #[test]
    fn parses_bibtex_sidecar_and_csl_json_inputs() {
        let bib = entries();
        assert!(bib["ko"].is_korean());
        assert_eq!(bib["ko"].title_en.as_deref(), Some("Korean Title"));
        assert_eq!(bib["ko"].container_en.as_deref(), Some("Journal"));
        assert_eq!(bib["ko"].author_roman, ["Hong Gil-dong"]);
        let json = r#"[{"id":"x","type":"article-journal","title":"A title","author":[{"family":"Lee","given":"Min"}],"issued":{"date-parts":[[2025]]},"language":"ko","title_en":"English title"}]"#;
        let parsed = parse_bibliography(json, BibliographyFormat::CslJson).unwrap();
        assert_eq!(parsed["x"].title, "A title");
        assert_eq!(parsed["x"].title_en.as_deref(), Some("English title"));
        assert!(parsed["x"].is_korean());
    }

    #[test]
    fn pandoc_citation_keys_with_slashes_and_unicode_resolve_in_both_formats() {
        let bibtex = r#"@misc{smith/2024, title={A title}, year={2024}}
@misc{김2024, title={Korean title}, year={2024}}"#;
        let from_bibtex = parse_bibliography(bibtex, BibliographyFormat::BibTeX);
        assert!(
            from_bibtex.is_ok(),
            "BibTeX keys with slash and Unicode should load: {:?}",
            from_bibtex.as_ref().err()
        );
        let bibtex_result = resolve_citations(
            "[@smith/2024; @김2024]",
            from_bibtex.as_ref().unwrap(),
            &BibliographyOptions::default(),
            0,
        )
        .unwrap();
        assert_eq!(bibtex_result.used_keys, ["smith/2024", "김2024"]);
        assert_eq!(bibtex_result.markdown, "\\[1\\, 2\\]");
        let bibtex_narrative = resolve_citations(
            "@smith/2024 and @김2024",
            from_bibtex.as_ref().unwrap(),
            &BibliographyOptions::default(),
            0,
        )
        .unwrap();
        assert_eq!(bibtex_narrative.used_keys, ["smith/2024", "김2024"]);

        let csl_json = r#"[
          {"id":"smith/2024","type":"article-journal","title":"A title","issued":{"date-parts":[[2024]]}},
          {"id":"김2024","type":"article-journal","title":"Korean title","issued":{"date-parts":[[2024]]}}
        ]"#;
        let from_csl_json = parse_bibliography(csl_json, BibliographyFormat::CslJson);
        assert!(
            from_csl_json.is_ok(),
            "CSL-JSON IDs with slash and Unicode should load: {:?}",
            from_csl_json.as_ref().err()
        );
        let csl_result = resolve_citations(
            "[@smith/2024; @김2024]",
            from_csl_json.as_ref().unwrap(),
            &BibliographyOptions::default(),
            0,
        )
        .unwrap();
        assert_eq!(csl_result.used_keys, ["smith/2024", "김2024"]);
        assert_eq!(csl_result.markdown, "\\[1\\, 2\\]");
        let csl_narrative = resolve_citations(
            "@smith/2024 and @김2024",
            from_csl_json.as_ref().unwrap(),
            &BibliographyOptions::default(),
            0,
        )
        .unwrap();
        assert_eq!(csl_narrative.used_keys, ["smith/2024", "김2024"]);

        let trailing_dot = r#"[{"id":"ending-dot.","type":"article-journal","title":"A title"}]"#;
        assert!(matches!(
            parse_bibliography(trailing_dot, BibliographyFormat::CslJson),
            Err(BibliographyError::UnsupportedCitationKey { .. })
        ));
    }

    #[test]
    fn malformed_csl_date_parts_return_errors_without_panicking() {
        for date_parts in [
            "[[]]",
            "[[2024],[]]",
            "[[2024,-32768,1]]",
            "[[2024,0,0]]",
            "[[2024,1,1,4]]",
            "[[],[2025]]",
        ] {
            let json = format!(
                r#"[{{"id":"malformed-date","type":"article-journal","title":"A title","issued":{{"date-parts":{date_parts}}}}}]"#
            );
            let parsed =
                std::panic::catch_unwind(|| parse_bibliography(&json, BibliographyFormat::CslJson));
            assert!(
                parsed.is_ok(),
                "date-parts {date_parts} panicked instead of returning an error"
            );
            assert!(
                matches!(
                    parsed.unwrap(),
                    Err(BibliographyError::InvalidEntry { key, detail })
                        if key == "malformed-date" && detail.contains("issued")
                ),
                "date-parts {date_parts} did not return a controlled error"
            );
        }

        let json = r#"[{"id":"malformed-issued","type":"article-journal","title":"A title","issued":"not-a-date"}]"#;
        assert!(
            matches!(
                parse_bibliography(json, BibliographyFormat::CslJson),
                Err(BibliographyError::InvalidEntry { key, detail })
                    if key == "malformed-issued" && detail.contains("issued")
            ),
            "a present `issued` value with the wrong type must return a controlled error"
        );
    }

    #[test]
    fn malformed_raw_csl_dates_return_errors_without_panicking() {
        for raw in [
            "2024-00",
            "2024-01-00",
            "2024-00~",
            "2024-01-00~",
            "2024-01-01/2024-00-01",
        ] {
            let json = format!(
                r#"[{{"id":"malformed-raw-date","type":"article-journal","title":"A title","issued":{{"raw":"{raw}"}}}}]"#
            );
            let parsed =
                std::panic::catch_unwind(|| parse_bibliography(&json, BibliographyFormat::CslJson));
            assert!(
                parsed.is_ok(),
                "raw date {raw} panicked before controlled validation"
            );
            assert!(
                matches!(
                    parsed.unwrap(),
                    Err(BibliographyError::InvalidEntry { key, detail })
                        if key == "malformed-raw-date" && detail.contains("issued")
                ),
                "raw date {raw} did not return a controlled issued-date error"
            );
        }
    }

    #[test]
    fn csl_raw_and_date_parts_preserve_month_and_day() {
        for (issued, expected_reference) in [
            (
                r#""issued":{"raw":"2024-02-03"}"#,
                "[1] Lee, M. 2024. A title",
            ),
            (
                r#""issued":{"date-parts":[[2024,2,3]]}"#,
                "[1] Lee, M. 2024. A title",
            ),
        ] {
            let json = format!(
                r#"[{{"id":"dated","type":"article-journal","title":"A title","author":[{{"family":"Lee","given":"Min"}}],{issued}}}]"#
            );
            let entries = parse_bibliography(&json, BibliographyFormat::CslJson).unwrap();
            let date = entries["dated"]
                .engine_entry
                .date_any()
                .expect("the CSL date survives conversion");
            assert_eq!(date.year, 2024);
            assert_eq!(date.month, Some(1), "February is zero-based month 1");
            assert_eq!(date.day, Some(2), "the third day is zero-based day 2");

            let references =
                render_references(&entries, &["dated".into()], &BibliographyOptions::default())
                    .unwrap();
            assert!(
                references[0].text.contains("2024"),
                "{}",
                references[0].text
            );
            assert!(
                references[0].text.contains("A title"),
                "{}",
                references[0].text
            );
            assert_eq!(references[0].text, expected_reference);
        }
    }

    #[test]
    fn csl_json_bilingual_sidecars_render_through_the_adapter() {
        let json = r#"[{"id":"ko","type":"article-journal","title":"한국어 제목","title-short":"Real short title","container-title":"한국 저널","author":[{"literal":"홍길동"}],"issued":{"date-parts":[[2024]]},"language":"ko","title_en":"Korean Title","container_en":"Korean Journal","author_en":[{"literal":"Hong Gil-dong"}]}]"#;
        let entries = parse_bibliography(json, BibliographyFormat::CslJson).unwrap();
        assert_eq!(
            entries["ko"].title_short.as_deref(),
            Some("Real short title")
        );
        assert_eq!(
            entries["ko"]
                .author_en
                .iter()
                .map(person_name)
                .collect::<Vec<_>>(),
            ["Hong Gil-dong"]
        );

        let options = BibliographyOptions {
            korean_rule: KoreanReferenceRule::TranslatedAtEnd,
            ..BibliographyOptions::default()
        };
        let references = render_references(&entries, &["ko".into()], &options).unwrap();
        assert_eq!(
            references[0].text,
            "[1] Hong Gil-dong. 2024. Korean Title. Korean Journal (in Korean)"
        );
    }

    #[test]
    fn citations_skip_code_emails_and_paper_cross_reference_prefixes() {
        let bibliography = entries();
        let source = "Mail me at author@example.org. `[@missing]` and @fig:chart; see [@ko; @en].";
        let result = resolve_citations(source, &bibliography, &BibliographyOptions::default(), 0);
        assert!(
            result.is_ok(),
            "citation-like text in code spans must not be resolved: {:?}",
            result.as_ref().err()
        );
        let result = result.unwrap();
        assert!(result.markdown.contains("author@example.org"));
        assert!(result.markdown.contains("`[@missing]`"));
        assert!(result.markdown.contains("@fig:chart"));
        assert!(result.markdown.contains("\\[1\\, 2\\]"));
        assert_eq!(result.used_keys, ["ko", "en"]);
    }

    #[test]
    fn citations_skip_fenced_and_indented_code_blocks() {
        let bibliography = entries();
        let source = "```text\n[@missing]\n```\n\n    @missing\n";
        let result = resolve_citations(source, &bibliography, &BibliographyOptions::default(), 0);
        assert!(
            result.is_ok(),
            "citation-like text in code blocks must not be resolved: {:?}",
            result.as_ref().err()
        );
        let result = result.unwrap();
        assert_eq!(result.markdown, source);
        assert!(result.used_keys.is_empty());
    }

    #[test]
    fn backslash_escaped_at_signs_remain_literal() {
        let bibliography = entries();
        let source = r"Literal \@missing.";
        let result = resolve_citations(source, &bibliography, &BibliographyOptions::default(), 0);
        assert!(
            result.is_ok(),
            "an escaped at sign must stay literal: {:?}",
            result.as_ref().err()
        );
        let result = result.unwrap();
        assert_eq!(result.markdown, source);
        assert!(result.used_keys.is_empty());
    }

    #[test]
    fn narrative_key_after_double_underscore_opener_is_accepted() {
        let text = "__@en__";
        let starts = formatted_citation_starts(text, crate::from_markdown::markdown_options(false));
        let (end, key) = parse_narrative_citation(text, 2, starts.contains(&2))
            .expect("narrative key inside emphasis should parse");
        assert_eq!(end, 5);
        assert_eq!(key, "en");
    }

    #[test]
    fn narrative_key_inside_strikethrough_with_following_prose_is_accepted() {
        let text = "~~@en reports~~";
        let starts = formatted_citation_starts(text, crate::from_markdown::markdown_options(false));
        let (end, key) = parse_narrative_citation(text, 2, starts.contains(&2))
            .expect("narrative key inside strikethrough should parse");
        assert_eq!(end, 5);
        assert_eq!(key, "en");
    }

    #[test]
    fn escaped_opening_brackets_keep_inner_narrative_citations() {
        let source = r"Literal \[@en] and \[literal @en], but \@en stays literal.";
        let result = resolve_citations(source, &entries(), &BibliographyOptions::default(), 0)
            .expect("escaped opening brackets still allow narrative citations");
        assert_eq!(result.used_keys, ["en"]);
        assert!(
            result.markdown.contains(r"\[Adams \[1\]]"),
            "citation in an escaped bracket pair was not rendered: {}",
            result.markdown
        );
        assert!(
            result.markdown.contains(r"\[literal Adams \[1\]]"),
            "citation after escaped bracket text was not rendered: {}",
            result.markdown
        );
        assert!(result.markdown.contains(r"\@en stays literal"));
    }

    #[test]
    fn numeric_narrative_markers_are_escaped_before_link_reference_definitions() {
        let source = "@en.\n\n[1]: https://example.com";
        let result = resolve_citations(source, &entries(), &BibliographyOptions::default(), 0)
            .expect("narrative citation should resolve");
        assert_eq!(
            result.markdown,
            "Adams \\[1\\].\n\n[1]: https://example.com"
        );
        let has_link = Parser::new_ext(&result.markdown, Options::all())
            .any(|event| matches!(event, Event::Start(Tag::Link { .. })));
        assert!(
            !has_link,
            "the numeric marker became a link: {}",
            result.markdown
        );
    }

    #[test]
    fn pandoc_tilde_keys_parse_and_resolve() {
        let json = r#"[{"id":"key~2024","type":"article-journal","title":"A title"}]"#;
        let parsed = parse_bibliography(json, BibliographyFormat::CslJson);
        assert!(
            parsed.is_ok(),
            "pandoc citation keys may contain `~`: {:?}",
            parsed.as_ref().err()
        );
        let entries = parsed.unwrap();
        let result = resolve_citations("[@key~2024]", &entries, &BibliographyOptions::default(), 0);
        assert!(
            result.is_ok(),
            "citation token keys may contain `~`: {:?}",
            result.as_ref().err()
        );
        assert_eq!(result.unwrap().used_keys, ["key~2024"]);
    }

    #[test]
    fn citations_with_multiple_tildes_resolve_with_importer_markdown_extensions() {
        let json = r#"[
          {"id":"key~2024~rev","type":"article-journal","title":"A title"},
          {"id":"key.~2024~.rev","type":"article-journal","title":"Another title"}
        ]"#;
        let entries = parse_bibliography(json, BibliographyFormat::CslJson).unwrap();
        for (key, source) in [
            ("key~2024~rev", "[@key~2024~rev]"),
            ("key~2024~rev", "@key~2024~rev"),
            ("key.~2024~.rev", "[@key.~2024~.rev]"),
            ("key.~2024~.rev", "@key.~2024~.rev"),
        ] {
            let result = resolve_citations(source, &entries, &BibliographyOptions::default(), 0)
                .expect("tilde key remains a single citation with importer extensions");
            assert_eq!(result.used_keys, [key], "{source}");
        }
    }

    #[test]
    fn bibliography_rejects_the_reserved_title_layout_marker() {
        let bibtex = format!("@article{{marker, title={{{TITLE_EN_LINE_MARKER}}}, year={{2024}}}}");
        let csl_json = format!(
            r#"[{{"id":"marker","type":"article-journal","title":"{TITLE_EN_LINE_MARKER}"}}]"#
        );
        for (format, input) in [
            (BibliographyFormat::BibTeX, bibtex.as_str()),
            (BibliographyFormat::CslJson, csl_json.as_str()),
        ] {
            let error = parse_bibliography(input, format)
                .expect_err("a bibliography field cannot collide with the title-layout marker");
            assert!(matches!(
                &error,
                BibliographyError::ReservedFormattingMarker { .. }
            ));
            assert!(error.to_string().contains(TITLE_EN_LINE_MARKER), "{error}");
            assert!(
                error.to_string().to_ascii_lowercase().contains("remove"),
                "{error}"
            );
        }
    }

    #[test]
    fn escaped_csl_json_title_marker_is_rejected_after_decoding() {
        let escaped_marker = TITLE_EN_LINE_MARKER.replacen('_', r"\u005f", 1);
        let csl_json =
            format!(r#"[{{"id":"marker","type":"article-journal","title":"{escaped_marker}"}}]"#);
        let result = parse_bibliography(&csl_json, BibliographyFormat::CslJson);
        assert!(
            matches!(
                result,
                Err(BibliographyError::ReservedFormattingMarker { .. })
            ),
            "a decoded CSL-JSON field cannot collide with the title-layout marker: {result:?}"
        );
    }

    #[test]
    fn citation_resolution_preserves_explicit_link_and_image_labels() {
        let markdown = "[@en](https://example.test) ![@en](figure.png) [Reference @en][source]\n\n[source]: https://example.test/reference";
        let result = resolve_citations(markdown, &entries(), &BibliographyOptions::default(), 0)
            .expect("citation-looking text in link and image labels is left authored");
        assert_eq!(result.markdown, markdown);
        assert!(result.used_keys.is_empty());
    }

    #[test]
    fn markdown_delimiters_in_bibliography_keys_return_rename_errors() {
        for key in ["price$2024", "tag<2024", "tag>2024"] {
            let csl_json =
                format!(r#"[{{"id":"{key}","type":"article-journal","title":"A title"}}]"#);
            for (format, input) in [
                (BibliographyFormat::CslJson, csl_json.as_str()),
                (
                    BibliographyFormat::BibTeX,
                    match key {
                        "price$2024" => "@article{price$2024, title={A title}, year={2024}}",
                        "tag<2024" => "@article{tag<2024, title={A title}, year={2024}}",
                        _ => "@article{tag>2024, title={A title}, year={2024}}",
                    },
                ),
            ] {
                let parsed = parse_bibliography(input, format);
                let error = parsed.unwrap_err();
                let message = error.to_string();
                assert!(
                    matches!(error, BibliographyError::UnsafeMarkdownKey { key: ref found, .. } if found == key),
                    "key {key:?} returned the wrong error: {message}"
                );
                assert!(
                    message.contains(key),
                    "error does not name {key:?}: {message}"
                );
                assert!(
                    message.to_ascii_lowercase().contains("rename"),
                    "error has no next step: {message}"
                );
            }
        }
    }

    #[test]
    fn escaped_bracket_in_prior_paragraph_does_not_suppress_later_citation() {
        let source = "\\[literal bracket\n\nSee @en.";
        let result =
            resolve_citations(source, &entries(), &BibliographyOptions::default(), 0).unwrap();
        assert_eq!(result.used_keys, ["en"]);
        assert!(
            result
                .markdown
                .contains("\\[literal bracket\n\nSee Adams \\[1\\]."),
            "the escaped bracket and later narrative citation should both survive: {}",
            result.markdown
        );
    }

    #[test]
    fn bracketed_citations_handle_even_backslashes_before_the_opening_bracket() {
        let result =
            resolve_citations(r"\\[@en]", &entries(), &BibliographyOptions::default(), 0).unwrap();
        assert_eq!(result.used_keys, ["en"]);
        assert_eq!(result.markdown, r"\\\[1\]");
    }

    #[test]
    fn author_year_sort_uses_year_before_key_for_the_same_author() {
        let json = r#"[
          {"id":"a-2024","type":"article-journal","title":"Newer","author":[{"family":"Adams","given":"Amy"}],"issued":{"date-parts":[[2024]]}},
          {"id":"z-2020","type":"article-journal","title":"Older","author":[{"family":"Adams","given":"Amy"}],"issued":{"date-parts":[[2020]]}}
        ]"#;
        let entries = parse_bibliography(json, BibliographyFormat::CslJson).unwrap();
        let options = BibliographyOptions {
            style: CitationStyle::AuthorYear,
            ..BibliographyOptions::default()
        };
        let references =
            render_references(&entries, &["a-2024".into(), "z-2020".into()], &options).unwrap();
        assert_eq!(
            references
                .iter()
                .map(|reference| reference.key.as_str())
                .collect::<Vec<_>>(),
            ["z-2020", "a-2024"]
        );
    }

    #[test]
    fn bibtex_sidecar_names_use_and_delimited_name_lists() {
        let entries = parse_bibliography(
            r#"@article{ko,
  author={홍길동 and 김철수}, title={한글 제목}, title_en={Korean Title},
  language={ko}, year={2024},
  author_roman={Hong, Gil-dong and Kim, Cheol-su},
  author_en={Adams, Amy and Baker, Bob}
}"#,
            BibliographyFormat::BibTeX,
        );
        assert!(
            entries.is_ok(),
            "BibTeX sidecar names separated by `and` should parse: {:?}",
            entries.as_ref().err()
        );
        let entries = entries.unwrap();
        assert_eq!(
            entries["ko"].author_roman,
            ["Gil-dong Hong", "Cheol-su Kim"]
        );
        assert_eq!(
            entries["ko"]
                .author_en
                .iter()
                .map(person_display_name)
                .collect::<Vec<_>>(),
            ["Amy Adams", "Bob Baker"]
        );

        let options = BibliographyOptions {
            korean_rule: KoreanReferenceRule::RomanizedAuthor,
            ..BibliographyOptions::default()
        };
        let references = render_references(&entries, &["ko".into()], &options).unwrap();
        assert!(references[0].text.contains("Gil-dong Hong [홍길동]"));
        assert!(references[0].text.contains("Cheol-su Kim [김철수]"));

        let translated_options = BibliographyOptions {
            korean_rule: KoreanReferenceRule::TranslatedAtEnd,
            ..BibliographyOptions::default()
        };
        let translated = render_references(&entries, &["ko".into()], &translated_options).unwrap();
        assert!(
            translated[0].text.contains("Adams, A."),
            "{}",
            translated[0].text
        );
        assert!(
            translated[0].text.contains("Baker, B."),
            "{}",
            translated[0].text
        );
    }

    #[test]
    fn bibtex_sidecar_names_split_uncommaed_and_delimited_people() {
        let entries = parse_bibliography(
            r#"@article{ko,
  author={홍길동 and 김철수}, title={한글 제목}, title_en={Korean Title},
  language={ko}, year={2024},
  author_roman={Hong Gil-dong and Kim Cheol-su},
  author_en={Amy Adams and Bob Baker}
}"#,
            BibliographyFormat::BibTeX,
        );
        assert!(
            entries.is_ok(),
            "BibTeX sidecar names without commas should parse: {:?}",
            entries.as_ref().err()
        );
        let entries = entries.unwrap();
        assert_eq!(
            entries["ko"].author_roman,
            ["Hong Gil-dong", "Kim Cheol-su"]
        );
        assert_eq!(
            entries["ko"]
                .author_en
                .iter()
                .map(person_display_name)
                .collect::<Vec<_>>(),
            ["Amy Adams", "Bob Baker"]
        );

        let romanized = BibliographyOptions {
            korean_rule: KoreanReferenceRule::RomanizedAuthor,
            ..BibliographyOptions::default()
        };
        let references = render_references(&entries, &["ko".into()], &romanized).unwrap();
        assert!(references[0].text.contains("Hong Gil-dong [홍길동]"));
        assert!(references[0].text.contains("Kim Cheol-su [김철수]"));
    }

    #[test]
    fn author_year_sort_uses_given_and_secondary_author_names_before_year() {
        let csl_json = r#"[
          {"id":"amy-baker-2024","type":"article-journal","title":"Amy and Baker","author":[{"family":"Adams","given":"Amy"},{"family":"Baker","given":"Bob"}],"issued":{"date-parts":[[2024]]}},
          {"id":"amy-young-2020","type":"article-journal","title":"Amy and Young","author":[{"family":"Adams","given":"Amy"},{"family":"Young","given":"Zoe"}],"issued":{"date-parts":[[2020]]}},
          {"id":"bob-adams-2019","type":"article-journal","title":"Bob Adams","author":[{"family":"Adams","given":"Bob"}],"issued":{"date-parts":[[2019]]}}
        ]"#;
        let entries = parse_bibliography(csl_json, BibliographyFormat::CslJson).unwrap();
        let options = BibliographyOptions {
            style: CitationStyle::AuthorYear,
            ..BibliographyOptions::default()
        };
        let references = render_references(
            &entries,
            &[
                "amy-baker-2024".into(),
                "amy-young-2020".into(),
                "bob-adams-2019".into(),
            ],
            &options,
        )
        .unwrap();
        assert_eq!(
            references
                .iter()
                .map(|reference| reference.key.as_str())
                .collect::<Vec<_>>(),
            ["amy-baker-2024", "amy-young-2020", "bob-adams-2019"]
        );

        let bibtex = r#"@article{amy-baker-2024,
  author={Adams, Amy and Baker, Bob}, title={Amy and Baker}, year={2024}}
@article{amy-young-2020,
  author={Adams, Amy and Young, Zoe}, title={Amy and Young}, year={2020}}
@article{bob-adams-2019,
  author={Adams, Bob}, title={Bob Adams}, year={2019}}"#;
        let entries = parse_bibliography(bibtex, BibliographyFormat::BibTeX).unwrap();
        let references = render_references(
            &entries,
            &[
                "amy-baker-2024".into(),
                "amy-young-2020".into(),
                "bob-adams-2019".into(),
            ],
            &options,
        )
        .unwrap();
        assert_eq!(
            references
                .iter()
                .map(|reference| reference.key.as_str())
                .collect::<Vec<_>>(),
            ["amy-baker-2024", "amy-young-2020", "bob-adams-2019"]
        );
    }

    #[test]
    fn narrative_citation_keeps_trailing_sentence_punctuation() {
        let result =
            resolve_citations("See @en.", &entries(), &BibliographyOptions::default(), 0).unwrap();
        assert!(
            result.markdown.contains("Adams \\[1\\]."),
            "{}",
            result.markdown
        );
    }

    #[test]
    fn undefined_citation_reports_original_line_and_key() {
        let error = resolve_citations(
            "line 1\n[@missing]",
            &entries(),
            &BibliographyOptions::default(),
            4,
        )
        .unwrap_err();
        assert!(
            matches!(error, BibliographyError::UndefinedKey { key, line: 6 } if key == "missing")
        );
    }

    #[test]
    fn render_references_rejects_used_keys_missing_from_entries() {
        let bibliography = entries();
        for used_keys in [
            &["missing".to_owned()][..],
            &["en".to_owned(), "missing".to_owned()][..],
        ] {
            let result =
                render_references(&bibliography, used_keys, &BibliographyOptions::default());
            assert!(
                result
                    .as_ref()
                    .err()
                    .is_some_and(|error| error.to_string().contains("missing")),
                "used key absent from entries must return a controlled error: {result:?}"
            );
        }
    }

    #[test]
    fn render_references_deduplicates_used_keys_before_numbering() {
        let bibliography = entries();
        let references = render_references(
            &bibliography,
            &["ko".into(), "en".into(), "ko".into()],
            &BibliographyOptions::default(),
        )
        .unwrap();
        assert_eq!(
            references
                .iter()
                .map(|reference| reference.key.as_str())
                .collect::<Vec<_>>(),
            ["ko", "en"]
        );
        assert_eq!(
            references
                .iter()
                .map(|reference| reference.number)
                .collect::<Vec<_>>(),
            [Some(1), Some(2)]
        );
    }

    #[test]
    fn numeric_form_five_sorts_translated_korean_last_without_renumbering() {
        let bib = entries();
        let options = BibliographyOptions {
            korean_rule: KoreanReferenceRule::TranslatedAtEnd,
            ..BibliographyOptions::default()
        };
        let resolved = resolve_citations("[@ko] then [@en]", &bib, &options, 0).unwrap();
        assert!(resolved.markdown.contains("\\[1\\]"));
        assert!(resolved.markdown.contains("\\[2\\]"));
        let refs = &resolved.references;
        assert_eq!(
            refs.iter()
                .map(|reference| reference.key.as_str())
                .collect::<Vec<_>>(),
            ["en", "ko"]
        );
        assert_eq!(refs[0].number, Some(2));
        assert_eq!(refs[1].number, Some(1));
        assert!(refs[1].text.contains("Korean Title"));
        assert!(refs[1].text.contains("Journal"));
    }

    #[test]
    fn korean_first_author_year_uses_korean_alphabetical_bucket() {
        let json = r#"[
          {"id":"kor-b","type":"article-journal","title":"나 논문","author":[{"literal":"나"}],"issued":{"date-parts":[[2024]]},"language":"ko","title_en":"Na paper"},
          {"id":"eng-a","type":"article-journal","title":"A paper","author":[{"family":"Adams","given":"Amy"}],"issued":{"date-parts":[[2023]]},"language":"en"},
          {"id":"kor-a","type":"article-journal","title":"가 논문","author":[{"literal":"가"}],"issued":{"date-parts":[[2022]]},"language":"ko","title_en":"Ga paper"}
        ]"#;
        let bib = parse_bibliography(json, BibliographyFormat::CslJson).unwrap();
        let options = BibliographyOptions {
            style: CitationStyle::AuthorYear,
            ..BibliographyOptions::default()
        };
        let references = render_references(
            &bib,
            &["kor-b".into(), "eng-a".into(), "kor-a".into()],
            &options,
        )
        .unwrap();
        assert_eq!(
            references
                .iter()
                .map(|reference| reference.key.as_str())
                .collect::<Vec<_>>(),
            ["kor-a", "kor-b", "eng-a"]
        );
    }

    #[test]
    fn each_korean_reference_rule_formats_with_engine_and_adapter() {
        let bib = entries();
        for (rule, expected) in [
            (
                KoreanReferenceRule::TranslationNextLine,
                ["한글 제목", "Korean Title"],
            ),
            (
                KoreanReferenceRule::KoreanAndEnglish,
                ["한글 제목", "Korean Title"],
            ),
            (
                KoreanReferenceRule::EnglishThenKorean,
                ["Korean Title", "한글 제목"],
            ),
            (
                KoreanReferenceRule::RomanizedAuthor,
                ["Hong Gil-dong", "홍길동"],
            ),
            (
                KoreanReferenceRule::TranslatedAtEnd,
                ["Korean Title", "Journal"],
            ),
        ] {
            let options = BibliographyOptions {
                korean_rule: rule,
                ..BibliographyOptions::default()
            };
            let refs = render_references(&bib, &["ko".into()], &options).unwrap();
            for fragment in expected {
                assert!(
                    refs[0].text.contains(fragment),
                    "{rule:?}: {}",
                    refs[0].text
                );
            }
        }
    }

    #[test]
    fn romanized_author_rule_rejects_extra_romanized_names() {
        let bibliography = parse_bibliography(
            r#"@article{ko,
  author={홍길동}, title={한국어 제목}, title_en={Korean Title},
  journal={한국 학술지}, container_en={Korean Journal}, language={ko}, year={2024},
  author_roman={Hong Gil-dong and Kim Cheol-su}
}
"#,
            BibliographyFormat::BibTeX,
        )
        .unwrap();
        let options = BibliographyOptions {
            korean_rule: KoreanReferenceRule::RomanizedAuthor,
            ..BibliographyOptions::default()
        };
        let result = render_references(&bibliography, &["ko".into()], &options);
        assert!(
            result.is_err(),
            "extra romanized names must not become authors: {result:?}"
        );
        let error = result.unwrap_err().to_string();
        assert!(
            error.contains("ko") && error.contains("author_roman"),
            "the refusal must name the key and sidecar: {error}"
        );
    }

    #[test]
    fn author_year_citations_and_references_are_rendered() {
        let bib = entries();
        let options = BibliographyOptions {
            style: CitationStyle::AuthorYear,
            ..BibliographyOptions::default()
        };
        let result = resolve_citations("Prior work [@en].", &bib, &options, 0).unwrap();
        assert!(result.markdown.contains("Adams"), "{}", result.markdown);
        assert!(result.markdown.contains("2023"), "{}", result.markdown);
        let refs = &result.references;
        assert!(refs[0].text.contains("English Title"));

        let narrative = resolve_citations("Adams argued @en.", &bib, &options, 0).unwrap();
        assert!(
            narrative.markdown.contains("Adams"),
            "{}",
            narrative.markdown
        );
        assert!(
            narrative.markdown.contains("2023"),
            "{}",
            narrative.markdown
        );
        assert!(
            narrative.markdown.contains("Adams \\(2023\\)"),
            "narrative citation was parenthesized: {}",
            narrative.markdown
        );
    }

    #[test]
    fn english_only_uses_author_en_in_numeric_narrative_citations() {
        let bibliography = entries();
        let options = BibliographyOptions {
            english_only: true,
            ..BibliographyOptions::default()
        };
        let result = resolve_citations("Prior work by @ko.", &bibliography, &options, 0).unwrap();
        assert!(
            result.markdown.contains("Gil\\-dong"),
            "{}",
            result.markdown
        );
        assert!(!result.markdown.contains("홍길동"), "{}", result.markdown);
    }

    #[test]
    fn english_only_uses_author_en_in_both_author_year_citation_forms() {
        let bibliography = entries();
        let options = BibliographyOptions {
            style: CitationStyle::AuthorYear,
            english_only: true,
            ..BibliographyOptions::default()
        };
        for source in ["Prior work by @ko.", "Prior work [@ko]."] {
            let result = resolve_citations(source, &bibliography, &options, 0).unwrap();
            assert!(
                result.markdown.contains("Gil\\-dong"),
                "{source}: {}",
                result.markdown
            );
            assert!(
                !result.markdown.contains("홍길동"),
                "{source}: {}",
                result.markdown
            );
        }
    }

    #[test]
    fn english_only_body_citations_require_author_en() {
        let json = r#"[{"id":"ko","type":"article-journal","title":"한국어 제목","author":[{"literal":"홍길동"}],"issued":{"date-parts":[[2024]]},"language":"ko","title_en":"Korean Title"}]"#;
        let bibliography = parse_bibliography(json, BibliographyFormat::CslJson).unwrap();
        for style in [CitationStyle::Numeric, CitationStyle::AuthorYear] {
            let options = BibliographyOptions {
                style,
                english_only: true,
                ..BibliographyOptions::default()
            };
            let error =
                resolve_citations("As @ko reports.", &bibliography, &options, 0).unwrap_err();
            assert!(
                matches!(&error, BibliographyError::MissingEnglishField { key, field: "author_en", .. } if key == "ko"),
                "{style:?}: {error}"
            );
        }
    }

    #[test]
    fn author_year_citations_apply_the_et_al_cutoff() {
        let csl_json = r#"[{"id":"many-authors","type":"article-journal","title":"A title","author":[{"family":"Adams","given":"Amy"},{"family":"Baker","given":"Bob"},{"family":"Clark","given":"Casey"}],"issued":{"date-parts":[[2024]]}}]"#;
        let bibliography = parse_bibliography(csl_json, BibliographyFormat::CslJson).unwrap();
        let options = BibliographyOptions {
            style: CitationStyle::AuthorYear,
            et_al_after: 2,
            ..BibliographyOptions::default()
        };
        for source in ["See [@many-authors].", "Adams et al. cite @many-authors."] {
            let result = resolve_citations(source, &bibliography, &options, 0).unwrap();
            assert!(result.markdown.contains("et al\\."), "{}", result.markdown);
            assert!(result.markdown.contains("Adams"), "{}", result.markdown);
            assert!(result.markdown.contains("Baker"), "{}", result.markdown);
            assert!(!result.markdown.contains("Clark"), "{}", result.markdown);
        }
    }

    #[test]
    fn author_year_reference_year_is_escaped_from_markdown_list_syntax() {
        let references = [FormattedReference {
            key: "anonymous-2024".into(),
            number: None,
            text: "2024. A title".into(),
        }];
        assert_eq!(references_markdown(&references), "2024\\. A title");
    }
}
