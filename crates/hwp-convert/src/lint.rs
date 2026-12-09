//! Official-document lint engine (표기법·구조 규칙 검사).
//!
//! Pure, IO-free module colocated with `official.rs` (the official-document policy
//! home). Markdown input is parsed with the pulldown-cmark AST (D-01): fenced code
//! blocks, GFM tables and HTML blocks are skipped structurally via event depth, not
//! line heuristics. Both lint profiles run the same rule table in v1 (D-04); the
//! profile enum exists so calibration can diverge later without breaking the CLI.
//!
//! Rule table (ROADMAP SC1 + D-05): `notation-date`, `notation-time`,
//! `notation-money`, `notation-attach-colon`, `notation-attach-number`,
//! `notation-end-dot`, `notation-punctuation` and `ai-style-marks` at warning
//! severity; `struct-item-mark` and `struct-roman-heading` are the only two
//! error-severity rules.
//!
//! Detection runs per text block (paragraph or heading): the block's Text events
//! are concatenated with a source-offset map, so rules can anchor at line starts
//! and still report exact positions. Findings carry rule id, severity, 1-based
//! line and character-based column, and an advisory Korean message only — never
//! source-text excerpts (T-02.3-04).

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::LazyLock;

use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};
use regex::Regex;
use serde::Deserialize;

/// Versioned venue policy data loaded by `ahwp lint --venue`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VenueProfile {
    pub contract: String,
    pub id: String,
    pub source: VenueSource,
    pub abstract_length: Option<CountLimit>,
    pub abstract_en_words: Option<CountLimit>,
    pub keyword_count: Option<CountLimit>,
    pub page_limit: Option<usize>,
    pub required_blocks: Option<RequiredBlocks>,
    pub caption_language: Option<String>,
    pub caption_placement: Option<CaptionPlacement>,
    pub blind_review: Option<BlindReviewRule>,
    pub reference_format: Option<ReferenceFormat>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VenueSource {
    pub url: String,
    pub read_date: String,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CountUnit {
    Characters,
    Words,
    Items,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CountLimit {
    pub unit: CountUnit,
    pub min: Option<usize>,
    pub max: Option<usize>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequiredBlocks {
    #[serde(default)]
    pub all: Vec<String>,
    #[serde(default)]
    pub review: Vec<String>,
    #[serde(default)]
    #[serde(rename = "final")]
    pub final_variant: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaptionPlacement {
    pub figure: Option<String>,
    pub table: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VenueVariant {
    Review,
    Final,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlindReviewRule {
    pub required_on: Vec<VenueVariant>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceStyle {
    Any,
    Numeric,
    AuthorYear,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReferenceFormat {
    pub style: Option<ReferenceStyle>,
    pub doi_required: Option<bool>,
    pub korean_requires_english: Option<bool>,
    pub max_count: Option<usize>,
}

impl VenueProfile {
    /// Validate invariants that are not expressed by serde's structural checks.
    pub fn validate(&self) -> Result<(), String> {
        if self.contract != "venue-profile-v1" {
            return Err("venue profile contract must be venue-profile-v1".to_owned());
        }
        if self.id.trim().is_empty() || self.id.chars().count() > 64 {
            return Err("venue profile id must contain 1..=64 characters".to_owned());
        }
        let url_without_scheme = self
            .source
            .url
            .strip_prefix("https://")
            .or_else(|| self.source.url.strip_prefix("http://"));
        let authority = url_without_scheme
            .map(|rest| rest.split(['/', '?', '#']).next().unwrap_or_default())
            .unwrap_or_default();
        if authority.is_empty()
            || authority
                .chars()
                .any(|character| character.is_whitespace() || character.is_control())
            || self
                .source
                .url
                .chars()
                .any(|character| character.is_whitespace() || character.is_control())
        {
            return Err(
                "venue profile source.url must be an absolute HTTP(S) URL with a host and no whitespace; correct the URL"
                    .to_owned(),
            );
        }
        let date = self.source.read_date.as_bytes();
        if date.len() != 10
            || date[4] != b'-'
            || date[7] != b'-'
            || !date
                .iter()
                .enumerate()
                .all(|(index, byte)| matches!(index, 4 | 7) || byte.is_ascii_digit())
        {
            return Err("venue profile source.read_date must use YYYY-MM-DD".to_owned());
        }
        let year = self.source.read_date[0..4]
            .parse::<u32>()
            .map_err(|_| "venue profile source.read_date must use YYYY-MM-DD")?;
        let month = self.source.read_date[5..7]
            .parse::<u32>()
            .map_err(|_| "venue profile source.read_date must use YYYY-MM-DD")?;
        let day = self.source.read_date[8..10]
            .parse::<u32>()
            .map_err(|_| "venue profile source.read_date must use YYYY-MM-DD")?;
        let days_in_month = match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if year.is_multiple_of(4)
                && (!year.is_multiple_of(100) || year.is_multiple_of(400)) =>
            {
                29
            }
            2 => 28,
            _ => 0,
        };
        if day == 0 || day > days_in_month {
            return Err("venue profile source.read_date must be a calendar date".to_owned());
        }
        for (name, limit) in [
            ("abstract_length", self.abstract_length.as_ref()),
            ("abstract_en_words", self.abstract_en_words.as_ref()),
            ("keyword_count", self.keyword_count.as_ref()),
        ] {
            let Some(limit) = limit else { continue };
            if limit.min.is_none() && limit.max.is_none() {
                return Err(format!(
                    "venue profile {name} needs min or max; set at least one bound"
                ));
            }
            if limit.min.is_some_and(|min| min > 1_000_000) {
                return Err(format!(
                    "venue profile {name}.min exceeds 1000000; lower the bound"
                ));
            }
            if limit.max.is_some_and(|max| max == 0 || max > 1_000_000) {
                return Err(format!(
                    "venue profile {name}.max must be between 1 and 1000000; adjust the bound"
                ));
            }
            if limit.min.zip(limit.max).is_some_and(|(min, max)| min > max) {
                return Err(format!(
                    "venue profile {name}.min exceeds max; raise max or lower min"
                ));
            }
        }
        if self
            .abstract_length
            .as_ref()
            .is_some_and(|limit| limit.unit == CountUnit::Items)
        {
            return Err(
                "venue profile abstract_length unit must be characters or words".to_owned(),
            );
        }
        if self
            .abstract_en_words
            .as_ref()
            .is_some_and(|limit| limit.unit != CountUnit::Words)
        {
            return Err("venue profile abstract_en_words unit must be words".to_owned());
        }
        if self
            .keyword_count
            .as_ref()
            .is_some_and(|limit| limit.unit != CountUnit::Items)
        {
            return Err("venue profile keyword_count unit must be items".to_owned());
        }
        if self
            .page_limit
            .is_some_and(|page_limit| page_limit == 0 || page_limit > 1000)
        {
            return Err(
                "venue profile page_limit must be between 1 and 1000; adjust the limit".to_owned(),
            );
        }
        if let Some(required) = &self.required_blocks {
            const ALLOWED: &[&str] = &[
                "title",
                "title_en",
                "authors",
                "abstract",
                "abstract_en",
                "keywords",
                "keywords_en",
                "acknowledgement",
                "bio",
                "orcid",
                "references",
            ];
            for (name, blocks) in [
                ("all", &required.all),
                ("review", &required.review),
                ("final", &required.final_variant),
            ] {
                let mut seen = BTreeSet::new();
                for block in blocks {
                    if !ALLOWED.contains(&block.as_str()) {
                        return Err(format!(
                            "venue profile required_blocks.{name} has unknown block {block:?}; use a published block name"
                        ));
                    }
                    if !seen.insert(block) {
                        return Err(format!(
                            "venue profile required_blocks.{name} repeats {block:?}; remove the duplicate"
                        ));
                    }
                }
            }
        }
        if self
            .caption_language
            .as_deref()
            .is_some_and(|language| !matches!(language, "english" | "korean"))
        {
            return Err("venue profile caption_language must be english or korean".to_owned());
        }
        if self.caption_placement.as_ref().is_some_and(|placement| {
            [placement.figure.as_deref(), placement.table.as_deref()]
                .into_iter()
                .flatten()
                .any(|side| !matches!(side, "top" | "bottom"))
        }) {
            return Err("venue profile caption placement must be top or bottom".to_owned());
        }
        if let Some(rule) = &self.blind_review {
            let mut seen = Vec::new();
            for variant in &rule.required_on {
                if seen.contains(variant) {
                    return Err(
                        "venue profile blind_review.required_on repeats a variant; remove the duplicate"
                            .to_owned(),
                    );
                }
                seen.push(*variant);
            }
        }
        if self
            .reference_format
            .as_ref()
            .and_then(|format| format.max_count)
            .is_some_and(|max_count| max_count == 0 || max_count > 10_000)
        {
            return Err(
                "venue profile reference_format.max_count must be between 1 and 10000; adjust the limit"
                    .to_owned(),
            );
        }
        Ok(())
    }
}

/// Extracted manuscript facts shared by Markdown and mapped HWP/HWPX lint paths.
#[derive(Clone, Debug, Default)]
pub struct PaperLintMaterial {
    pub fields: BTreeMap<String, String>,
    pub keywords: Vec<String>,
    pub references: Vec<PaperReference>,
    pub captions: Vec<PaperCaption>,
    pub page_count: Option<usize>,
    pub page_count_basis: Option<PageCountBasis>,
    pub blind_review_issue: bool,
    pub blind_review_unverified_preview: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageCountBasis {
    MarkdownDefaultLayout,
    BuiltDocument,
}

#[derive(Clone, Debug, Default)]
pub struct PaperReference {
    pub text: String,
    pub language: Option<String>,
    pub doi: bool,
    pub english_fields: bool,
    pub numeric: bool,
    pub author_year: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaperCaption {
    pub role: String,
    pub text: String,
    pub placement: String,
}

/// Apply the profile's paper rules to normalized manuscript facts. This stays
/// independent of the HWP/HWPX readers so both source paths share one rule table.
pub fn lint_paper_material(
    profile: &VenueProfile,
    material: &PaperLintMaterial,
    variant: VenueVariant,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    let blind_review_required = profile
        .blind_review
        .as_ref()
        .is_some_and(|rule| rule.required_on.contains(&variant));
    if blind_review_required && material.blind_review_unverified_preview {
        findings.push(Finding {
            rule_id: RULE_PAPER_BLIND_REVIEW,
            severity: Severity::Warning,
            line: 1,
            col: 1,
            message: "저자 식별 검사는 통과했지만 저장된 미리보기 이미지는 확인할 수 없습니다. `ahwp paper anonymize -o`로 익명화 사본을 다시 만들거나 한컴에서 미리보기 저장을 끄고 다시 저장하세요".to_owned(),
        });
    }
    let mut add = |rule_id: &'static str, message: String| {
        findings.push(Finding {
            rule_id,
            severity: severity_of(rule_id),
            line: 1,
            col: 1,
            message,
        });
    };

    if let Some(limit) = &profile.abstract_length {
        let text = material
            .fields
            .get("abstract")
            .map(String::as_str)
            .unwrap_or("");
        let count = count_text(text, limit.unit, None);
        if !within_limit(count, limit) {
            add(
                RULE_PAPER_ABSTRACT_LENGTH,
                format!(
                    "국문 초록 길이 {count}가 프로필 허용 범위를 벗어납니다. 초록을 허용 범위에 맞게 수정하거나 `abstract_length` 설정을 확인한 뒤 다시 검사하세요"
                ),
            );
        }
    }
    if let Some(limit) = &profile.abstract_en_words {
        let text = material
            .fields
            .get("abstract_en")
            .map(String::as_str)
            .unwrap_or("");
        let count = text.split_whitespace().count();
        if !within_limit(count, limit) {
            add(
                RULE_PAPER_ABSTRACT_EN_WORDS,
                format!(
                    "영문 초록 단어 수 {count}가 프로필 허용 범위를 벗어납니다. 초록을 허용 범위에 맞게 수정하거나 `abstract_en_words` 설정을 확인한 뒤 다시 검사하세요"
                ),
            );
        }
    }
    if let Some(limit) = &profile.keyword_count {
        let invalid_count = keyword_counts(profile, material, variant)
            .into_iter()
            .find(|count| !within_limit(*count, limit));
        if let Some(count) = invalid_count {
            add(
                RULE_PAPER_KEYWORD_COUNT,
                format!(
                    "키워드 수 {count}가 프로필 허용 범위를 벗어납니다. 키워드 수를 조정하거나 `keyword_count` 설정을 확인한 뒤 다시 검사하세요"
                ),
            );
        }
    }
    if let Some(max_pages) = profile.page_limit
        && material.page_count.is_some_and(|pages| pages > max_pages)
    {
        let pages = material.page_count.unwrap_or_default();
        let (basis, next_step) = match material.page_count_basis {
            Some(PageCountBasis::MarkdownDefaultLayout) => (
                "기본 Markdown 가져오기 레이아웃 추정 페이지 수",
                "venue template을 반영하지 않으므로, 템플릿으로 빌드한 결과물을 다시 검사해 실제 적용 쪽수를 확인하세요",
            ),
            Some(PageCountBasis::BuiltDocument) => (
                "현재 HWP/HWPX 문서 렌더링 추정 페이지 수",
                "이 값은 한컴 쪽수와 같다는 보장이 없습니다. 한컴에서 쪽수를 확인하세요",
            ),
            None => (
                "레이아웃 패스 추정 페이지 수",
                "입력 레이아웃과 한컴 쪽수를 확인하세요",
            ),
        };
        add(
            RULE_PAPER_PAGE_LIMIT,
            format!("{basis} {pages}가 프로필 한도 {max_pages}를 넘습니다. {next_step}"),
        );
    }
    if let Some(required) = &profile.required_blocks {
        let mut blocks = required.all.clone();
        blocks.extend(match variant {
            VenueVariant::Review => required.review.clone(),
            VenueVariant::Final => required.final_variant.clone(),
        });
        blocks.sort();
        blocks.dedup();
        for block in blocks {
            let present = if block == "references" {
                !material.references.is_empty()
            } else {
                material
                    .fields
                    .get(&block)
                    .is_some_and(|value| !value.trim().is_empty())
            };
            if !present {
                add(
                    RULE_PAPER_REQUIRED_BLOCK,
                    format!(
                        "필수 블록 '{block}'이 없습니다. 해당 변형에서 출력되도록 원고를 수정하거나 venue profile의 `required_blocks` 변형 설정을 확인하세요. HWP/HWPX는 `--map`에서 해당 문단 역할을 지정한 뒤 다시 검사하세요"
                    ),
                );
            }
        }
    }
    if let Some(language) = profile.caption_language.as_deref() {
        let mismatch = material.captions.iter().any(|caption| match language {
            "english" => contains_hangul(&caption.text),
            "korean" => !contains_hangul(&caption.text),
            _ => false,
        });
        if mismatch {
            add(
                RULE_PAPER_CAPTION_LANGUAGE,
                format!(
                    "캡션이 프로필에서 요구하는 {language} 언어가 아닙니다. 캡션을 해당 언어로 바꾸거나 `caption_language` 설정을 확인한 뒤 다시 검사하세요"
                ),
            );
        }
    }
    if let Some(placement) = &profile.caption_placement {
        let mismatches = material
            .captions
            .iter()
            .filter_map(|caption| {
                let expected = match caption.role.as_str() {
                    "figure" => placement.figure.as_deref(),
                    "table" => placement.table.as_deref(),
                    _ => None,
                };
                expected
                    .filter(|expected| {
                        caption.placement != "unknown"
                            && !caption.placement.eq_ignore_ascii_case(expected)
                    })
                    .map(|expected| {
                        let role = if caption.role == "figure" {
                            "그림"
                        } else {
                            "표"
                        };
                        format!("{role} 캡션은 {expected} 위치")
                    })
            })
            .collect::<BTreeSet<_>>();
        if !mismatches.is_empty() {
            add(
                RULE_PAPER_CAPTION_PLACEMENT,
                format!(
                    "캡션 배치가 프로필 설정과 다릅니다: {}. 논문 맵의 `caption_placement`를 프로필에 맞게 수정한 뒤 다시 검사하세요",
                    mismatches.into_iter().collect::<Vec<_>>().join(", ")
                ),
            );
        }
    }
    if blind_review_required && material.blind_review_issue {
        add(
            RULE_PAPER_BLIND_REVIEW,
            "익명 심사 검사에서 식별 정보 또는 확인되지 않은 맵 역할을 찾았습니다. HWP/HWPX는 `ahwp paper anonymize <file> --map <map.json>`, Markdown은 `ahwp paper anonymize --from <file.md>`로 결과를 확인하고, 식별 정보를 지우거나 맵 역할을 검토한 뒤 다시 검사하세요".to_owned(),
        );
    }
    if let Some(format) = &profile.reference_format {
        let mut reasons = Vec::new();
        let style = format.style.unwrap_or(ReferenceStyle::Any);
        for (index, reference) in material.references.iter().enumerate() {
            let mut conditions = Vec::new();
            match style {
                ReferenceStyle::Any => {}
                ReferenceStyle::Numeric if !reference.numeric => {
                    conditions.push("숫자 항목 번호 누락")
                }
                ReferenceStyle::AuthorYear if !reference.author_year => {
                    conditions.push("저자-연도 표기 누락")
                }
                _ => {}
            }
            if format.doi_required == Some(true) && !reference.doi {
                conditions.push("DOI 누락");
            }
            if format.korean_requires_english == Some(true)
                && reference.language.as_deref() == Some("ko")
                && !reference.english_fields
            {
                conditions.push("영문 서지 정보 누락");
            }
            if !conditions.is_empty() {
                reasons.push(format!("{}번 항목: {}", index + 1, conditions.join(", ")));
            }
        }
        if let Some(max) = format.max_count
            && material.references.len() > max
        {
            reasons.push(format!(
                "총 {}개가 최대 {max}개를 초과",
                material.references.len()
            ));
        }
        if !reasons.is_empty() {
            add(
                RULE_PAPER_REFERENCE_FORMAT,
                format!(
                    "참고문헌 형식 오류: {}. `reference_format` 조건을 확인하고 해당 항목을 수정하세요",
                    reasons.join("; ")
                ),
            );
        }
    }
    findings
}

fn keyword_counts(
    profile: &VenueProfile,
    material: &PaperLintMaterial,
    variant: VenueVariant,
) -> Vec<usize> {
    let required_keywords = profile
        .required_blocks
        .as_ref()
        .map(|required| {
            required
                .all
                .iter()
                .chain(match variant {
                    VenueVariant::Review => required.review.iter(),
                    VenueVariant::Final => required.final_variant.iter(),
                })
                .map(String::as_str)
                .filter(|block| matches!(*block, "keywords" | "keywords_en"))
                .collect::<BTreeSet<_>>()
        })
        .unwrap_or_default();
    let mut counts = Vec::new();
    if required_keywords.contains("keywords") {
        counts.push(material.keywords.len());
    }
    if required_keywords.contains("keywords_en") {
        counts.push(
            material
                .fields
                .get("keywords_en")
                .map_or(0, |value| split_keywords(value).len()),
        );
    }
    if counts.is_empty() {
        if material.keywords.is_empty() {
            counts.push(
                material
                    .fields
                    .get("keywords_en")
                    .map_or(0, |value| split_keywords(value).len()),
            );
        } else {
            counts.push(material.keywords.len());
        }
    }
    counts
}

fn count_text(text: &str, unit: CountUnit, item_count: Option<usize>) -> usize {
    match unit {
        CountUnit::Characters => text.chars().count(),
        CountUnit::Words => text.split_whitespace().count(),
        CountUnit::Items => item_count.unwrap_or_else(|| split_keywords(text).len()),
    }
}

fn split_keywords(text: &str) -> Vec<&str> {
    text.split([',', ';', '·', '|', '\n'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .collect()
}

fn within_limit(count: usize, limit: &CountLimit) -> bool {
    limit.min.is_none_or(|min| count >= min) && limit.max.is_none_or(|max| count <= max)
}

fn contains_hangul(text: &str) -> bool {
    text.chars()
        .any(|character| matches!(character as u32, 0xAC00..=0xD7A3 | 0x1100..=0x11FF))
}

/// A lint profile (D-03). Both variants run the same rule table in v1 (D-04).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LintProfile {
    /// Statutory 공문서 rules (default).
    #[default]
    Gongmun,
    /// 보고서 conventions (reserved for later calibration).
    Report,
}

impl LintProfile {
    /// Stable canonical CLI/report name (echoed into the JSON report per D-04).
    pub const fn name(self) -> &'static str {
        match self {
            Self::Gongmun => "gongmun",
            Self::Report => "report",
        }
    }
}

/// Finding severity (D-05). Only `Error` affects the `--strict` exit code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

impl Severity {
    /// Lowercase report spelling (D-06).
    pub const fn name(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }
}

/// One lint finding. `line` is 1-based; `col` is character-based (Korean is 3
/// bytes/char in UTF-8, so byte columns would drift).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub rule_id: &'static str,
    pub severity: Severity,
    pub line: u32,
    pub col: u32,
    pub message: String,
}

// Rule IDs (kebab-case, stable — echoed into the hwp-lint-report-v1 JSON report).
const RULE_NOTATION_DATE: &str = "notation-date";
const RULE_NOTATION_TIME: &str = "notation-time";
const RULE_NOTATION_MONEY: &str = "notation-money";
const RULE_NOTATION_ATTACH_COLON: &str = "notation-attach-colon";
const RULE_NOTATION_ATTACH_NUMBER: &str = "notation-attach-number";
const RULE_NOTATION_END_DOT: &str = "notation-end-dot";
const RULE_NOTATION_PUNCTUATION: &str = "notation-punctuation";
const RULE_AI_STYLE_MARKS: &str = "ai-style-marks";
const RULE_STRUCT_ITEM_MARK: &str = "struct-item-mark";
const RULE_STRUCT_ROMAN_HEADING: &str = "struct-roman-heading";
const RULE_PAPER_ABSTRACT_LENGTH: &str = "paper/abstract-length";
const RULE_PAPER_ABSTRACT_EN_WORDS: &str = "paper/abstract-en-words";
const RULE_PAPER_KEYWORD_COUNT: &str = "paper/keyword-count";
const RULE_PAPER_PAGE_LIMIT: &str = "paper/page-limit";
const RULE_PAPER_REQUIRED_BLOCK: &str = "paper/required-block";
const RULE_PAPER_CAPTION_LANGUAGE: &str = "paper/caption-language";
const RULE_PAPER_CAPTION_PLACEMENT: &str = "paper/caption-placement";
const RULE_PAPER_BLIND_REVIEW: &str = "paper/blind-review";
const RULE_PAPER_REFERENCE_FORMAT: &str = "paper/reference-format";

/// D-05 severity split: exactly the two structure rules are error-severity;
/// every notation rule and ai-style-marks is a warning.
fn severity_of(rule_id: &str) -> Severity {
    match rule_id {
        RULE_STRUCT_ITEM_MARK
        | RULE_STRUCT_ROMAN_HEADING
        | RULE_PAPER_ABSTRACT_LENGTH
        | RULE_PAPER_ABSTRACT_EN_WORDS
        | RULE_PAPER_KEYWORD_COUNT
        | RULE_PAPER_PAGE_LIMIT
        | RULE_PAPER_REQUIRED_BLOCK
        | RULE_PAPER_CAPTION_LANGUAGE
        | RULE_PAPER_CAPTION_PLACEMENT
        | RULE_PAPER_BLIND_REVIEW
        | RULE_PAPER_REFERENCE_FORMAT => Severity::Error,
        _ => Severity::Warning,
    }
}

/// Candidate date span: `YYYY. M. D.` with optional spaces and optional final
/// period. The canonical form is `YYYY. M. D.` (space after each period, mandatory
/// final period, no leading zeros) per the 2020 행정업무운영 편람 표기법
/// (skills/hwp/references/korean-official-format.md §6 날짜). A 4-digit year is
/// required so `제3.01.호` and `v2.05.1` can never match. Digit classes are ASCII
/// (`[0-9]`, never `\d`): the regex crate's `\d` is Unicode-aware and would match
/// full-width `２０２６`, which then fails `parse::<u32>()` and panics the whole
/// lint run. Every notation rule here concerns 아라비아 숫자 (편람 §6 표기법), so
/// ASCII is also the semantically correct class.
static DATE_CANDIDATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([0-9]{4})\. ?([0-9]{1,2})\. ?([0-9]{1,2})\.?").unwrap());

/// Bounded bare-URL mask — the single sanctioned textual exception to D-01's
/// structural-only framing (adopted research Open Question 5). pulldown-cmark
/// 0.13.4 does not GFM-autolink bare URLs, so they arrive as plain Text events
/// and would otherwise fire the notation rules (`…/2026.8.20/…` dates,
/// `http://…:8080` colons). Inline links and `<…>` autolinks are structurally
/// safe (the destination is never a Text event; autolink text is skipped in the
/// walk). `\S+` keeps the scan linear (T-02.3-03).
static URL_MASK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:https?://|www\.)\S+").unwrap());

/// `오전/오후 N시( N분)?` — the meridiem form must be rewritten as 24-hour
/// `HH:MM` (§6 시각).
static TIME_MERIDIEM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:오전|오후)\s*[0-9]{1,2}\s*시(?:\s*[0-9]{1,2}\s*분)?").unwrap()
});
/// `H:MM` candidate; the leading zero is mandatory (`08:09`), so only a bare
/// single-digit hour fires. Two-digit hours are filtered after the match.
static TIME_HM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([0-9]{1,2}):([0-9]{2})").unwrap());

/// `345천원`-style abstract thousand-units (§6 금액).
static MONEY_ABBR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[0-9]+천원").unwrap());
/// `금NNN,NNN원` candidate; silent only when the alteration-proof Korean reading
/// `(금…원)` follows immediately (§6 금액).
static MONEY_GEUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"금[0-9][0-9,]*원").unwrap());

/// Line whose first token is `붙임` followed by a colon (must be `붙임∨∨`, §6
/// 붙임). Anchored at line starts so prose mentions of 붙임 never fire.
static ATTACH_COLON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^붙임[ \t]*:").unwrap());
/// Paragraph opening an attachment block: first token `붙임` with no colon.
static ATTACH_START: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^붙임(?:\s|$)").unwrap());
/// Attachment quantity candidate; silent only when closed by a period (`1부.`).
static ATTACH_QUANTITY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[0-9]+부").unwrap());

/// A complete parenthetical Korean amount reading, anchored at the position just
/// after `금NNN,NNN원`: `(금` … `원)` on one line (§6 금액).
static MONEY_READING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\(금[^)\n]*원\)").unwrap());
/// The `끝` end-mark candidate; followed by `.` it is the canonical `끝.`.
static END_MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new("끝").unwrap());
/// 공문서 markers that scope notation-end-dot (adopted research A5): a 붙임 line
/// or a 수신/시행 line. Plain markdown notes never match, so they stay silent.
static GONGMUN_MARKER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:붙임|수신|시행)(?:[\s:]|$)").unwrap());
/// 쌍점 candidate: a colon directly after a Hangul word. The rule requires one
/// space after the colon (`원장: 김갑동`), so a non-space follower fires.
static PUNCT_COLON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[가-힣]:").unwrap());
/// Minimal line-leading decorative set (adopted research A1). `□ `/`○ `
/// paragraph starts are the sanctioned ladder (markdown contract §1,
/// skills/hwp/templates/minutes.md) and `★` is statutory before 직위
/// (시행규칙 제6조제1항), so neither is in the set.
static AI_STYLE_MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^[■▶▲◆●※]").unwrap());
/// Hand-typed item marks at a line start (adopted research A2): statutory
/// ladder marks (`가.`, `1)`, `가)`, `(1)`, `(가)`, circled digits/letters) that
/// must come from nested-list depth, and the `-`/`·`/`ㆍ` rung symbols. The
/// Hangul class is the exact 14-letter ladder so prose like `밥. 먹자` stays
/// silent. Literal `□ `/`○ ` is the sanctioned ladder and is never in the set.
static ITEM_MARK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)^(?:[가나다라마바사아자차카타파하][.)]|\d{1,2}\)|\(\d{1,2}\)|\([가나다라마바사아자차카타파하]\)|[①-⑳㉑-㉟㉮-㉻]|[-·ㆍ])(?:\s|$)",
    )
    .unwrap()
});
/// ASCII roman-numeral heading start (`I.`, `II.`, … `XII.`). The full-width
/// forms `Ⅰ`-`Ⅻ` (U+2160…) are the correct form and never match. Longer
/// numerals come first so alternation preference cannot truncate a match.
static ROMAN_START: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:VIII|XII|VII|III|XI|IX|VI|IV|II|X|V|I)\.").unwrap());

/// Advisory messages — cite the rule source with its confidence tag, never
/// statutory-violation wording beyond the tag and never a source-text excerpt
/// (T-02.3-04).
const NOTATION_DATE_MESSAGE: &str = "날짜는 `2026. 6. 19.`처럼 표기합니다 (마침표 뒤 한 칸, 마지막 마침표 필수, 앞자리 0 제거) — 행정업무운영 편람 표기법";
const NOTATION_TIME_MESSAGE: &str = "시각은 `15:20`처럼 24시간제 `HH:MM`으로 표기합니다 (한 자리 시간도 `08:09`처럼 0을 채웁니다) — 행정업무운영 편람 표기법";
const NOTATION_MONEY_ABBR_MESSAGE: &str = "`345천원` 같은 천 단위 표기는 `345,000원` 또는 `34만 5천 원`처럼 표기합니다 — 행정업무운영 편람 표기법";
const NOTATION_MONEY_READING_MESSAGE: &str = "금액은 `금113,560원(금일십일만삼천오백육십원)`처럼 한글 금액을 괄호 안에 병기합니다 — 행정업무운영 편람 표기법";
const NOTATION_ATTACH_COLON_MESSAGE: &str =
    "`붙임` 뒤에는 쌍점(:)을 붙이지 않고 두 칸을 띄워 씁니다 — 행정업무운영 편람 표기법";
const NOTATION_ATTACH_NUMBER_MESSAGE: &str =
    "붙임이 하나일 때는 번호 `1.`을 붙이지 않습니다 — 행정업무운영 편람 표기법";
const NOTATION_ATTACH_QUANTITY_MESSAGE: &str =
    "붙임 수량은 `1부.`처럼 마침표로 닫습니다 — 행정업무운영 편람 표기법";
const NOTATION_END_DOT_MESSAGE: &str =
    "공문서 끝에는 `끝.`처럼 마침표를 붙입니다 — 행정업무운영 편람 표기법";
const NOTATION_PUNCT_TILDE_MESSAGE: &str =
    "범위에는 키보드 `~` 대신 물결표 `∼`를 사용합니다 — 행정업무운영 편람 표기법";
const NOTATION_PUNCT_COLON_MESSAGE: &str =
    "쌍점(:)은 앞말에 붙이고 뒤에 한 칸을 띄웁니다 (`원장: 김갑동`) — 행정업무운영 편람 표기법";
const AI_STYLE_MARKS_MESSAGE: &str =
    "장식 기호(■ ▶ ▲ ◆ ● ※)로 항목을 시작하지 말고 공문서 항목 기호(□ ○)나 중첩 목록을 사용합니다";
const STRUCT_ITEM_MARK_MESSAGE: &str = "항목 부호(`가.`, `(1)`, `①` 등)는 직접 입력하지 말고 중첩 목록 들여쓰기로 표현합니다 — 공문서 마크다운 계약";
const STRUCT_ITEM_MARK_DOUBLE_MESSAGE: &str = "목록 항목 앞에 부호를 직접 입력하면 엔진이 부여하는 부호와 겹칩니다 (직접 입력한 부호를 지웁니다) — 공문서 마크다운 계약";
const STRUCT_ROMAN_HEADING_MESSAGE: &str =
    "머리글 로마 숫자는 ASCII `I.` 대신 전각 `Ⅰ.`(U+2160)을 사용합니다 — 공문서 마크다운 계약";

impl Finding {
    /// English text report presentation with the details carried by the Korean finding.
    pub fn english_message_with_context(&self) -> String {
        if self.rule_id == RULE_PAPER_REQUIRED_BLOCK
            && let Some(block) = self
                .message
                .strip_prefix("필수 블록 '")
                .and_then(|message| message.split_once("'이 없습니다."))
                .map(|(block, _)| block)
        {
            return format!(
                "Required block '{block}' is missing. Add it to the output for this variant or adjust the profile's variant-specific `required_blocks`; for built HWP/HWPX, map the visible paragraph with `--map`, then lint again."
            );
        }
        if self.rule_id == RULE_PAPER_REFERENCE_FORMAT
            && let Some(reasons) = reference_reasons_english(&self.message)
        {
            return reasons;
        }
        if self.rule_id == RULE_PAPER_ABSTRACT_LENGTH
            && let Some(count) = message_count(&self.message, "국문 초록 길이 ")
        {
            return format!(
                "The Korean abstract count is {count}, outside the profile limit. Adjust the abstract to the allowed range or review `abstract_length`, then lint again."
            );
        }
        if self.rule_id == RULE_PAPER_ABSTRACT_EN_WORDS
            && let Some(count) = message_count(&self.message, "영문 초록 단어 수 ")
        {
            return format!(
                "The English abstract has {count} words, outside the profile limit. Adjust the abstract to the allowed range or review `abstract_en_words`, then lint again."
            );
        }
        if self.rule_id == RULE_PAPER_KEYWORD_COUNT
            && let Some(count) = message_count(&self.message, "키워드 수 ")
        {
            return format!(
                "The required keyword list has {count} items, outside the profile limit. Adjust the keywords or review `keyword_count`, then lint again."
            );
        }
        if self.rule_id == RULE_PAPER_PAGE_LIMIT
            && let (Some(pages), Some(max)) = (
                message_count(&self.message, "추정 페이지 수 "),
                message_count(&self.message, "프로필 한도 "),
            )
        {
            let (basis, detail) = if self.message.contains("기본 Markdown 가져오기 레이아웃")
            {
                (
                    "The default Markdown import layout estimate",
                    "Build with the venue template and lint the built file to check its rendered layout.",
                )
            } else if self.message.contains("현재 HWP/HWPX 문서 렌더링") {
                (
                    "The current HWP/HWPX rendered page estimate",
                    "This is the renderer's estimate, not a Hancom parity claim; inspect pagination in Hancom.",
                )
            } else {
                (
                    "The layout-pass page estimate",
                    "Inspect the input layout and verify pagination in Hancom.",
                )
            };
            return format!(
                "{basis} is {pages} pages, over the profile maximum of {max}. {detail}"
            );
        }
        if self.rule_id == RULE_PAPER_CAPTION_LANGUAGE {
            return "A caption does not use the language required by the venue profile. Translate the caption or review `caption_language`, then lint again.".to_owned();
        }
        if self.rule_id == RULE_PAPER_CAPTION_PLACEMENT {
            return "A figure or table caption is placed contrary to the venue profile. Update `caption_placement` in the paper map to match the profile, then lint again.".to_owned();
        }
        self.english_message().to_owned()
    }

    /// English presentation of the established finding. The stable JSON report
    /// continues to serialize the original message.
    pub fn english_message(&self) -> &'static str {
        match self.message.as_str() {
            NOTATION_DATE_MESSAGE => {
                "Write dates as YYYY. M. D. Use spaces after the periods and omit leading zeroes."
            }
            NOTATION_TIME_MESSAGE => {
                "Use 24-hour HH:MM with a leading zero for a single-digit hour."
            }
            NOTATION_MONEY_ABBR_MESSAGE => "Write the full amount in won, with digit grouping.",
            NOTATION_MONEY_READING_MESSAGE => {
                "Include the Korean reading of the amount in parentheses."
            }
            NOTATION_ATTACH_COLON_MESSAGE => "Leave two spaces after the attachment label.",
            NOTATION_ATTACH_NUMBER_MESSAGE => "Omit the number for a single attachment.",
            NOTATION_ATTACH_QUANTITY_MESSAGE => "End the attachment quantity with a period.",
            NOTATION_END_DOT_MESSAGE => "End the document's closing marker with a period.",
            NOTATION_PUNCT_TILDE_MESSAGE => "Use the mathematical tilde ∼ for a range.",
            NOTATION_PUNCT_COLON_MESSAGE => {
                "Place the colon immediately after the label and follow it with one space."
            }
            AI_STYLE_MARKS_MESSAGE => {
                "Use the official list markers or a nested list for these items."
            }
            STRUCT_ITEM_MARK_MESSAGE => "Express the item marker through nested list indentation.",
            STRUCT_ITEM_MARK_DOUBLE_MESSAGE => {
                "Remove the typed marker so the list engine can supply its own."
            }
            STRUCT_ROMAN_HEADING_MESSAGE => "Use the full-width Roman numeral Ⅰ. for the heading.",
            _ if self.rule_id == RULE_PAPER_BLIND_REVIEW
                && self.message.contains("저자 식별 검사는 통과했지만") =>
            {
                "The identity scan passed, but the saved preview image could not be checked. Recreate the anonymous copy with `ahwp paper anonymize -o` or save it in Hancom with preview-image saving disabled."
            }
            _ if self.rule_id == RULE_PAPER_ABSTRACT_LENGTH => {
                "The Korean abstract length is outside the venue profile limit."
            }
            _ if self.rule_id == RULE_PAPER_ABSTRACT_EN_WORDS => {
                "The English abstract word count is outside the venue profile limit."
            }
            _ if self.rule_id == RULE_PAPER_KEYWORD_COUNT => {
                "The keyword count is outside the venue profile limit."
            }
            _ if self.rule_id == RULE_PAPER_PAGE_LIMIT
                && self.message.contains("기본 Markdown 가져오기 레이아웃") =>
            {
                "The default Markdown import layout estimate exceeds the venue profile page limit. It does not model the venue template; build the manuscript with that template and lint the built file to check its rendered layout."
            }
            _ if self.rule_id == RULE_PAPER_PAGE_LIMIT
                && self.message.contains("현재 HWP/HWPX 문서 렌더링") =>
            {
                "The current HWP/HWPX document's rendered page count exceeds the venue profile limit. This is the renderer's estimate, not a Hancom parity claim; inspect the document in Hancom to confirm its pagination."
            }
            _ if self.rule_id == RULE_PAPER_PAGE_LIMIT => {
                "The layout-pass page estimate exceeds the venue profile limit; inspect the input layout and verify pagination in Hancom."
            }
            _ if self.rule_id == RULE_PAPER_REQUIRED_BLOCK => {
                "A block required by the venue profile is missing."
            }
            _ if self.rule_id == RULE_PAPER_CAPTION_LANGUAGE => {
                "A caption does not use the language required by the venue profile."
            }
            _ if self.rule_id == RULE_PAPER_CAPTION_PLACEMENT => {
                "A figure or table caption is placed contrary to the venue profile."
            }
            _ if self.rule_id == RULE_PAPER_BLIND_REVIEW => {
                "The anonymize scan found identifying data or unresolved map roles. Inspect HWP/HWPX with `ahwp paper anonymize <file> --map <map.json>` or Markdown with `ahwp paper anonymize --from <file.md>`; remove identifying data or correct the map roles, then lint again."
            }
            _ if self.rule_id == RULE_PAPER_REFERENCE_FORMAT => {
                "One or more references fail the configured style, DOI, English metadata or count limit. Review `reference_format` in the venue profile, correct the references, and lint again."
            }
            _ => "See the rule information in the JSON report.",
        }
    }
}

fn message_count(message: &str, prefix: &str) -> Option<usize> {
    message
        .get(message.find(prefix)? + prefix.len()..)?
        .split(|character: char| !character.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

fn reference_reasons_english(message: &str) -> Option<String> {
    let details = message
        .strip_prefix("참고문헌 형식 오류: ")?
        .split_once(". `reference_format`")?
        .0;
    let mut translated = Vec::new();
    for detail in details.split("; ") {
        if let Some((index, conditions)) = detail.split_once("번 항목: ") {
            let index = index.parse::<usize>().ok()?;
            let missing = conditions
                .split(", ")
                .map(|condition| match condition {
                    "숫자 항목 번호 누락" => Some("a numeric list number"),
                    "저자-연도 표기 누락" => Some("author-year notation"),
                    "DOI 누락" => Some("a DOI"),
                    "영문 서지 정보 누락" => Some("English bibliographic fields"),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            translated.push(format!(
                "Reference {index} is missing {}.",
                missing.join(", ")
            ));
        } else {
            let counts = detail.strip_prefix("총 ")?;
            let (actual, max) = counts.split_once("개가 최대 ")?;
            let max = max.strip_suffix("개를 초과")?;
            translated.push(format!(
                "There are {actual} references, exceeding the configured maximum of {max}."
            ));
        }
    }
    (!translated.is_empty()).then(|| {
        format!(
            "{} Review `reference_format` in the venue profile, correct the listed entries, and lint again.",
            translated.join(" ")
        )
    })
}

/// One linted text block: a paragraph or heading at structural depth 0, with
/// its Text events concatenated (`text`), a per-segment source-offset map
/// (`segs`: concat byte offset → source byte offset) and the masked URL spans
/// (`masked`, concat byte ranges) that notation rules must skip.
struct Para {
    text: String,
    segs: Vec<(usize, usize)>,
    masked: Vec<Range<usize>>,
    in_heading: bool,
    /// Inside a list item — drives the double-mark guard's message.
    in_item: bool,
    /// The block's first Text event arrived inside a Strong span — records the
    /// bold-wrapped case behind the A3 exactly-one-finding guard (see
    /// `lint_struct_item_mark`).
    first_text_in_strong: bool,
    /// Inside a 붙임 block: the 붙임 paragraph itself or an item of the
    /// attachment list that immediately follows it.
    attach_entry: bool,
}

impl Para {
    fn new(in_heading: bool, in_item: bool) -> Self {
        Self {
            text: String::new(),
            segs: Vec::new(),
            masked: Vec::new(),
            in_heading,
            in_item,
            first_text_in_strong: false,
            attach_entry: false,
        }
    }

    /// Append one Text event, masking bare-URL spans (the bounded D-01
    /// exception — see `URL_MASK`).
    fn push_text(&mut self, text: &str, source_start: usize, in_strong: bool) {
        if self.segs.is_empty() {
            self.first_text_in_strong = in_strong;
        }
        let base = self.text.len();
        for m in URL_MASK.find_iter(text) {
            self.masked.push((base + m.start())..(base + m.end()));
        }
        self.segs.push((base, source_start));
        self.text.push_str(text);
    }

    /// Append a synthetic line break for a soft/hard break so rules can anchor
    /// at line starts within a paragraph.
    fn push_break(&mut self, source_start: usize) {
        self.segs.push((self.text.len(), source_start));
        self.text.push('\n');
    }

    /// Map a concat byte offset back to a source byte offset.
    fn source_offset(&self, concat_idx: usize) -> usize {
        let i = self
            .segs
            .partition_point(|&(concat_start, _)| concat_start <= concat_idx);
        let (concat_start, source_start) = self.segs[i - 1];
        source_start + (concat_idx - concat_start)
    }

    /// True when the `[start, end)` concat span intersects a masked URL span.
    fn masked_overlap(&self, start: usize, end: usize) -> bool {
        self.masked.iter().any(|m| m.start < end && start < m.end)
    }
}

/// Lint markdown text and return findings in ascending source order.
///
/// The profile is recorded by callers (report echo, D-04) but selects no rules in
/// v1 — both profiles share one rule table.
pub fn lint_markdown(markdown: &str, profile: LintProfile) -> Vec<Finding> {
    let _ = profile; // Same rule table for every profile in v1 (D-04).

    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    // Parses strikethrough (`~~`) and footnotes (`[^N]`). Task lists (TASKLISTS) are excluded — no corresponding IR meaning.
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_FOOTNOTES);

    // 1-based line index: byte offset of each line start, for binary search.
    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(markdown.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let locate = |offset: usize| -> (u32, u32) {
        let idx = line_starts.partition_point(|&start| start <= offset);
        let line_start = line_starts[idx - 1];
        let col = markdown[line_start..offset].chars().count() as u32 + 1;
        (idx as u32, col)
    };

    let (paras, single_attach_lists) = collect_paras(markdown, options);

    // notation-end-dot scope (adopted research A5): fire only in documents
    // carrying a 공문서 marker (a 붙임 line or a 수신/시행 line) so plain
    // markdown notes stay silent.
    let has_gongmun_marker = paras.iter().any(|p| is_gongmun_marker(&p.text));

    let mut findings = Vec::new();
    for para in &paras {
        if para.text.is_empty() {
            continue;
        }
        lint_notation_date(para, &locate, &mut findings);
        lint_notation_time(para, &locate, &mut findings);
        lint_notation_money(para, &locate, &mut findings);
        lint_notation_punctuation(para, &locate, &mut findings);
        if has_gongmun_marker {
            lint_notation_end_dot(para, &locate, &mut findings);
        }
        if !para.in_heading {
            lint_notation_attach_colon(para, &locate, &mut findings);
            lint_notation_attach_number(para, &locate, &mut findings);
            lint_ai_style_marks(para, &locate, &mut findings);
            lint_struct_item_mark(para, &locate, &mut findings);
        }
        lint_struct_roman_heading(para, &locate, &mut findings);
        if para.attach_entry {
            lint_attach_quantity(para, &locate, &mut findings);
        }
    }
    // A single-item ordered list right after a 붙임 paragraph is the typed `1.`
    // number the rule forbids for a lone attachment.
    for idx in single_attach_lists {
        let para = &paras[idx];
        if para.text.is_empty() {
            // An empty first block (e.g. an image-only paragraph) carries no
            // typed `1.` text position — skip it like the main rule loop does.
            continue;
        }
        push(
            &mut findings,
            RULE_NOTATION_ATTACH_NUMBER,
            &locate,
            para.source_offset(0),
            NOTATION_ATTACH_NUMBER_MESSAGE,
        );
    }
    // D-07: ascending source order regardless of rule evaluation order.
    findings.sort_by_key(|f| (f.line, f.col));
    findings
}

/// Walk the pulldown-cmark AST and collect the lintable text blocks plus the
/// paragraph indices of single-item ordered attachment lists (the typed `1.`
/// number forbidden for a lone attachment).
fn collect_paras(markdown: &str, options: Options) -> (Vec<Para>, Vec<usize>) {
    let mut paras: Vec<Para> = Vec::new();
    let mut single_attach_lists: Vec<usize> = Vec::new();
    // Structural skip depth (D-01): Text inside code blocks, tables and HTML
    // blocks is never linted; InlineHtml events never reach a block's text.
    let mut skip_depth: u32 = 0;
    let mut item_depth: u32 = 0;
    let mut list_depth: u32 = 0;
    // `<…>` autolinks and `<addr>` email autolinks carry their URL as the link
    // text; that text is never prose, so it is skipped structurally.
    let mut autolink_depth: u32 = 0;
    let mut link_stack: Vec<bool> = Vec::new();
    // Image alt text is an attribute of an embedded resource, not document
    // prose (D-01); it arrives as ordinary Text inside the Image span and is
    // skipped structurally like autolink text.
    let mut image_depth: u32 = 0;
    // Strong-span depth — records whether a block's first text is bold-wrapped
    // (the A3 bold-x2 guard; detection itself stays paragraph-level).
    let mut strong_depth: u32 = 0;
    let mut cur: Option<Para> = None;
    // 붙임 block tracking: a paragraph opening with the `붙임` token starts an
    // attachment block; a list immediately following it is the attachment
    // ladder and its items are linted for quantity periods and counted for the
    // single-attachment number rule.
    let mut pending_attach = false;
    let mut attach_list = false;
    let mut attach_list_depth: u32 = 0;
    let mut attach_item_level: u32 = 0;
    let mut attach_item_count: u32 = 0;
    let mut attach_list_ordered = false;
    let mut expect_first_attach_para = false;
    let mut first_attach_para: Option<usize> = None;
    // Tight list items carry their Text directly under the Item tag with no
    // Paragraph wrapper; that text is collected in this implicit block and
    // flushed at the next block boundary.
    let mut implicit: Option<Para> = None;

    for (event, range) in Parser::new_ext(markdown, options).into_offset_iter() {
        match event {
            Event::Start(Tag::CodeBlock(_) | Tag::Table(_) | Tag::HtmlBlock) => {
                flush_implicit(&mut implicit, &mut paras, &mut pending_attach);
                skip_depth += 1;
                pending_attach = false;
            }
            Event::End(TagEnd::CodeBlock | TagEnd::Table | TagEnd::HtmlBlock) => {
                skip_depth = skip_depth.saturating_sub(1);
            }
            Event::Start(Tag::BlockQuote(_)) => {
                flush_implicit(&mut implicit, &mut paras, &mut pending_attach);
                pending_attach = false;
            }
            Event::Start(Tag::Heading { .. }) => {
                flush_implicit(&mut implicit, &mut paras, &mut pending_attach);
                pending_attach = false;
                if skip_depth == 0 {
                    cur = Some(Para::new(true, item_depth > 0));
                }
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some(para) = cur.take() {
                    paras.push(para);
                }
            }
            Event::Start(Tag::List(start)) => {
                flush_implicit(&mut implicit, &mut paras, &mut pending_attach);
                list_depth += 1;
                if pending_attach {
                    attach_list = true;
                    attach_list_depth = list_depth;
                    attach_item_level = item_depth + 1;
                    attach_item_count = 0;
                    attach_list_ordered = start.is_some();
                    first_attach_para = None;
                    pending_attach = false;
                }
            }
            Event::End(TagEnd::List(_)) => {
                if attach_list && list_depth == attach_list_depth {
                    if attach_list_ordered
                        && attach_item_count == 1
                        && let Some(idx) = first_attach_para
                    {
                        single_attach_lists.push(idx);
                    }
                    attach_list = false;
                }
                list_depth = list_depth.saturating_sub(1);
            }
            Event::Start(Tag::Item) => {
                flush_implicit(&mut implicit, &mut paras, &mut pending_attach);
                item_depth += 1;
                if attach_list && item_depth == attach_item_level {
                    attach_item_count += 1;
                    expect_first_attach_para = attach_item_count == 1;
                }
            }
            Event::End(TagEnd::Item) => {
                flush_implicit(&mut implicit, &mut paras, &mut pending_attach);
                item_depth = item_depth.saturating_sub(1);
            }
            Event::Start(Tag::Paragraph) => {
                flush_implicit(&mut implicit, &mut paras, &mut pending_attach);
                // A non-list block after the 붙임 paragraph closes the block.
                pending_attach = false;
                if skip_depth == 0 {
                    let mut para = Para::new(false, item_depth > 0);
                    if attach_list && item_depth == attach_item_level {
                        para.attach_entry = true;
                        if expect_first_attach_para {
                            first_attach_para = Some(paras.len());
                            expect_first_attach_para = false;
                        }
                    }
                    cur = Some(para);
                }
            }
            Event::End(TagEnd::Paragraph) => {
                if let Some(mut para) = cur.take() {
                    if is_attach_start(&para.text) {
                        para.attach_entry = true;
                        pending_attach = true;
                    }
                    paras.push(para);
                }
            }
            Event::Start(Tag::Strong) => {
                strong_depth += 1;
            }
            Event::End(TagEnd::Strong) => {
                strong_depth = strong_depth.saturating_sub(1);
            }
            Event::Start(Tag::Link { link_type, .. }) => {
                let autolink = matches!(link_type, LinkType::Autolink | LinkType::Email);
                if autolink {
                    autolink_depth += 1;
                }
                link_stack.push(autolink);
            }
            Event::End(TagEnd::Link) => {
                if link_stack.pop().unwrap_or(false) {
                    autolink_depth = autolink_depth.saturating_sub(1);
                }
            }
            Event::Start(Tag::Image { .. }) => {
                image_depth += 1;
            }
            Event::End(TagEnd::Image) => {
                image_depth = image_depth.saturating_sub(1);
            }
            Event::Text(text) => {
                if skip_depth == 0 && autolink_depth == 0 && image_depth == 0 {
                    // Tight list items carry their Text directly under the Item
                    // (no Paragraph wrapper) — collect it in an implicit block.
                    if cur.is_none() && item_depth > 0 && implicit.is_none() {
                        let mut para = Para::new(false, true);
                        if attach_list && item_depth == attach_item_level {
                            para.attach_entry = true;
                            if expect_first_attach_para {
                                first_attach_para = Some(paras.len());
                                expect_first_attach_para = false;
                            }
                        }
                        implicit = Some(para);
                    }
                    if let Some(para) = cur.as_mut().or(implicit.as_mut()) {
                        para.push_text(&text, range.start, strong_depth > 0);
                    }
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if skip_depth == 0
                    && let Some(para) = cur.as_mut().or(implicit.as_mut())
                {
                    para.push_break(range.start);
                }
            }
            _ => {}
        }
    }
    (paras, single_attach_lists)
}

/// Push a collected tight-list-item block, applying the same 붙임-block
/// classification as a real paragraph end.
fn flush_implicit(implicit: &mut Option<Para>, paras: &mut Vec<Para>, pending_attach: &mut bool) {
    if let Some(mut para) = implicit.take() {
        if is_attach_start(&para.text) {
            para.attach_entry = true;
            *pending_attach = true;
        }
        paras.push(para);
    }
}

/// Paragraph opening an attachment block (first token `붙임`, no colon).
fn is_attach_start(text: &str) -> bool {
    ATTACH_START.is_match(text)
}
/// Document-level 공문서 marker scoping notation-end-dot (adopted A5).
fn is_gongmun_marker(text: &str) -> bool {
    GONGMUN_MARKER.is_match(text)
}

fn is_hangul_syllable(c: char) -> bool {
    ('가'..='힣').contains(&c)
}

/// Append one finding, deriving severity from the rule id (D-05).
fn push(
    findings: &mut Vec<Finding>,
    rule_id: &'static str,
    locate: &impl Fn(usize) -> (u32, u32),
    source_offset: usize,
    message: &str,
) {
    let (line, col) = locate(source_offset);
    findings.push(Finding {
        rule_id,
        severity: severity_of(rule_id),
        line,
        col,
        message: message.to_string(),
    });
}

/// `notation-date` (warning): flag any date-like span that deviates from the
/// canonical `YYYY. M. D.` form — missing spaces (`2020.7.8`), a missing final
/// period (`2026. 8. 20`), or leading zeros (`1985.09.06.`).
fn lint_notation_date(
    para: &Para,
    locate: &impl Fn(usize) -> (u32, u32),
    findings: &mut Vec<Finding>,
) {
    let text = &para.text;
    for caps in DATE_CANDIDATE.captures_iter(text) {
        let whole = caps.get(0).unwrap();
        if para.masked_overlap(whole.start(), whole.end()) {
            continue;
        }
        // Guard: a digit on either side means a longer numeric run (e.g. the
        // `12026. 8. 20.` prefix or the `2020.7.8.1` 4-part version), not a date.
        let before = text[..whole.start()].bytes().next_back();
        let after = text[whole.end()..].bytes().next();
        if before.is_some_and(|b| b.is_ascii_digit()) || after.is_some_and(|b| b.is_ascii_digit()) {
            continue;
        }
        let year: u32 = caps[1].parse().unwrap();
        let month: u32 = caps[2].parse().unwrap();
        let day: u32 = caps[3].parse().unwrap();
        let canonical = format!("{year}. {month}. {day}.");
        if whole.as_str() == canonical {
            continue;
        }
        push(
            findings,
            RULE_NOTATION_DATE,
            locate,
            para.source_offset(whole.start()),
            NOTATION_DATE_MESSAGE,
        );
    }
}

/// `notation-time` (warning): meridiem forms (`오후 3시 20분`) and bare
/// single-digit hours (`8:09`) must be rewritten as 24-hour `HH:MM` (`15:20`,
/// `08:09`).
fn lint_notation_time(
    para: &Para,
    locate: &impl Fn(usize) -> (u32, u32),
    findings: &mut Vec<Finding>,
) {
    let text = &para.text;
    for m in TIME_MERIDIEM.find_iter(text) {
        if para.masked_overlap(m.start(), m.end()) {
            continue;
        }
        push(
            findings,
            RULE_NOTATION_TIME,
            locate,
            para.source_offset(m.start()),
            NOTATION_TIME_MESSAGE,
        );
    }
    for caps in TIME_HM.captures_iter(text) {
        let whole = caps.get(0).unwrap();
        // Canonical `HH:MM` keeps the leading zero; only a bare single-digit
        // hour violates the form.
        if caps[1].len() != 1 || para.masked_overlap(whole.start(), whole.end()) {
            continue;
        }
        // Guard: digits or colons on either side mean a longer numeric/time
        // run, not an `H:MM` time.
        let before = text[..whole.start()].bytes().next_back();
        let after = text[whole.end()..].bytes().next();
        if before.is_some_and(|b| b.is_ascii_digit() || b == b':')
            || after.is_some_and(|b| b.is_ascii_digit() || b == b':')
        {
            continue;
        }
        push(
            findings,
            RULE_NOTATION_TIME,
            locate,
            para.source_offset(whole.start()),
            NOTATION_TIME_MESSAGE,
        );
    }
}

/// `notation-money` (warning): abstract thousand-units (`345천원` → `345,000원`
/// or `34만 5천 원`) and `금NNN,NNN원` without the alteration-proof Korean
/// reading `(금…원)` in parentheses.
fn lint_notation_money(
    para: &Para,
    locate: &impl Fn(usize) -> (u32, u32),
    findings: &mut Vec<Finding>,
) {
    let text = &para.text;
    for m in MONEY_ABBR.find_iter(text) {
        if para.masked_overlap(m.start(), m.end()) {
            continue;
        }
        push(
            findings,
            RULE_NOTATION_MONEY,
            locate,
            para.source_offset(m.start()),
            NOTATION_MONEY_ABBR_MESSAGE,
        );
    }
    for m in MONEY_GEUM.find_iter(text) {
        if para.masked_overlap(m.start(), m.end()) {
            continue;
        }
        // Silent only when a *complete* Korean reading follows immediately.
        // A prefix test would accept the truncated `금113,560원(금` and a reading
        // that never closes; §6 requires the whole `(금…원)` parenthetical.
        if MONEY_READING.is_match(&text[m.end()..]) {
            continue;
        }
        push(
            findings,
            RULE_NOTATION_MONEY,
            locate,
            para.source_offset(m.start()),
            NOTATION_MONEY_READING_MESSAGE,
        );
    }
}

/// `notation-attach-colon` (warning): a line whose first token is `붙임` must
/// not carry a colon. Line-start anchoring keeps prose mentions of 붙임 silent.
fn lint_notation_attach_colon(
    para: &Para,
    locate: &impl Fn(usize) -> (u32, u32),
    findings: &mut Vec<Finding>,
) {
    for m in ATTACH_COLON.find_iter(&para.text) {
        push(
            findings,
            RULE_NOTATION_ATTACH_COLON,
            locate,
            para.source_offset(m.start()),
            NOTATION_ATTACH_COLON_MESSAGE,
        );
    }
}

/// `notation-attach-number` (warning), paragraph form: a 붙임 block with
/// exactly one entry must not carry the `1.` number (two or more keep the
/// `1. 2.` ladder). Conservative by design — only the unambiguous single-entry
/// case fires. The list form is detected in `collect_paras`.
fn lint_notation_attach_number(
    para: &Para,
    locate: &impl Fn(usize) -> (u32, u32),
    findings: &mut Vec<Finding>,
) {
    if !is_attach_start(&para.text) {
        return;
    }
    let mut lines = para.text.split('\n');
    let first = lines.next().unwrap_or_default();
    let rest = first["붙임".len()..].trim();
    let mut entries = vec![rest];
    for line in lines {
        let t = line.trim();
        if !t.is_empty() {
            entries.push(t);
        }
    }
    entries.retain(|e| !e.is_empty());
    if entries.len() == 1
        && entries[0].starts_with("1.")
        && let Some(idx) = para.text.find("1.")
    {
        push(
            findings,
            RULE_NOTATION_ATTACH_NUMBER,
            locate,
            para.source_offset(idx),
            NOTATION_ATTACH_NUMBER_MESSAGE,
        );
    }
}

/// `notation-attach-number` (warning), quantity form: inside a 붙임 block the
/// quantity must be closed by a period (`1부.`).
fn lint_attach_quantity(
    para: &Para,
    locate: &impl Fn(usize) -> (u32, u32),
    findings: &mut Vec<Finding>,
) {
    for m in ATTACH_QUANTITY.find_iter(&para.text) {
        if para.masked_overlap(m.start(), m.end()) {
            continue;
        }
        if para.text[m.end()..].starts_with('.') {
            continue;
        }
        push(
            findings,
            RULE_NOTATION_ATTACH_NUMBER,
            locate,
            para.source_offset(m.start()),
            NOTATION_ATTACH_QUANTITY_MESSAGE,
        );
    }
}

/// `notation-end-dot` (warning): a `끝` end mark without its period. Runs only
/// in documents carrying a 공문서 marker (adopted research A5).
fn lint_notation_end_dot(
    para: &Para,
    locate: &impl Fn(usize) -> (u32, u32),
    findings: &mut Vec<Finding>,
) {
    for m in END_MARK.find_iter(&para.text) {
        if para.masked_overlap(m.start(), m.end()) {
            continue;
        }
        match para.text[m.end()..].chars().next() {
            // Canonical `끝.`.
            Some('.') => {}
            // Part of a longer word (끝내다, 끝까지) — not the end mark.
            Some(c) if is_hangul_syllable(c) => {}
            _ => push(
                findings,
                RULE_NOTATION_END_DOT,
                locate,
                para.source_offset(m.start()),
                NOTATION_END_DOT_MESSAGE,
            ),
        }
    }
}

/// `notation-punctuation` (warning): keyboard `~` inside a date/number range
/// (the 물결표 `∼` is correct) and a 쌍점 without the required following space
/// (`원장:김갑동` → `원장: 김갑동`).
fn lint_notation_punctuation(
    para: &Para,
    locate: &impl Fn(usize) -> (u32, u32),
    findings: &mut Vec<Finding>,
) {
    let text = &para.text;
    for (idx, _) in text.match_indices('~') {
        if para.masked_overlap(idx, idx + 1) {
            continue;
        }
        // Fire only inside a date/number range — a digit or period on both
        // sides. Strikethrough markers never reach Text events, and `~` with
        // spaces or at a boundary is not a range.
        let range_edge = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit() || c == '.');
        let prev = text[..idx].chars().next_back();
        let next = text[idx + 1..].chars().next();
        if range_edge(prev) && range_edge(next) {
            push(
                findings,
                RULE_NOTATION_PUNCTUATION,
                locate,
                para.source_offset(idx),
                NOTATION_PUNCT_TILDE_MESSAGE,
            );
        }
    }
    for m in PUNCT_COLON.find_iter(text) {
        if para.masked_overlap(m.start(), m.end()) {
            continue;
        }
        // 쌍점: attached to the preceding word, one space after. A Hangul-word
        // colon directly followed by a non-space character fires; ASCII
        // scheme-like colons (`http:`) never match the Hangul anchor.
        if text[m.end()..]
            .chars()
            .next()
            .is_some_and(|c| !c.is_whitespace())
        {
            push(
                findings,
                RULE_NOTATION_PUNCTUATION,
                locate,
                para.source_offset(m.start()),
                NOTATION_PUNCT_COLON_MESSAGE,
            );
        }
    }
}

/// `ai-style-marks` (warning): paragraph/item text starting with a decorative
/// line-leading symbol (■ ▶ ▲ ◆ ● ※) — the AI-generation tell. The sanctioned
/// `□ `/`○ ` ladder and the statutory `★` are not in the set.
fn lint_ai_style_marks(
    para: &Para,
    locate: &impl Fn(usize) -> (u32, u32),
    findings: &mut Vec<Finding>,
) {
    for m in AI_STYLE_MARK.find_iter(&para.text) {
        push(
            findings,
            RULE_AI_STYLE_MARKS,
            locate,
            para.source_offset(m.start()),
            AI_STYLE_MARKS_MESSAGE,
        );
    }
}

/// `struct-item-mark` (error, D-05): hand-typed item marks where the markdown
/// contract requires nested-list depth — statutory ladder marks (`가.`, `1)`,
/// `가)`, `(1)`, `(가)`, circled digits/letters) and the `-`/`·`/`ㆍ` rung
/// symbols at a line start, plus any rung mark at the start of a list item's
/// own text (the double-mark case). Paragraph-initial literal `□ `/`○ ` is the
/// sanctioned ladder (contract §1, minutes.md) and is never flagged.
fn lint_struct_item_mark(
    para: &Para,
    locate: &impl Fn(usize) -> (u32, u32),
    findings: &mut Vec<Finding>,
) {
    // Adopted research A3 (the SC1 bold-x2 guard): detection is anchored at
    // line starts and emits once per position, so a Strong-wrapped mark
    // (`**가. 항목**`) yields exactly one finding — never zero (the bold span
    // is not a skip) and never two (no per-span re-emission).
    let _strong_wrapped = para.first_text_in_strong;
    for m in ITEM_MARK.find_iter(&para.text) {
        let message = if para.in_item {
            STRUCT_ITEM_MARK_DOUBLE_MESSAGE
        } else {
            STRUCT_ITEM_MARK_MESSAGE
        };
        push(
            findings,
            RULE_STRUCT_ITEM_MARK,
            locate,
            para.source_offset(m.start()),
            message,
        );
    }
}

/// `struct-roman-heading` (error, D-05): ASCII roman numerals (`I.`, `II.`, …)
/// where the contract requires the full-width forms (`Ⅰ.` U+2160). Inside a
/// `#` heading the numeral alone fires; in a paragraph the numeral must be
/// followed by `. ` + Hangul content so ordinary English sentences
/// ("I. Introduction") stay silent.
fn lint_struct_roman_heading(
    para: &Para,
    locate: &impl Fn(usize) -> (u32, u32),
    findings: &mut Vec<Finding>,
) {
    let Some(m) = ROMAN_START.find(&para.text) else {
        return;
    };
    let after = &para.text[m.end()..];
    let fires = if para.in_heading {
        after.chars().next().is_none_or(|c| c.is_whitespace())
    } else {
        after
            .trim_start()
            .chars()
            .next()
            .is_some_and(is_hangul_syllable)
    };
    if fires {
        push(
            findings,
            RULE_STRUCT_ROMAN_HEADING,
            locate,
            para.source_offset(m.start()),
            STRUCT_ROMAN_HEADING_MESSAGE,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lint(md: &str) -> Vec<Finding> {
        lint_markdown(md, LintProfile::Gongmun)
    }

    #[test]
    fn notation_date_fires_on_each_wrong_form() {
        for (md, why) in [
            ("시행: 2020.7.8\n", "missing spaces and final period"),
            ("시행: 2026. 8. 20\n", "missing final period"),
            ("시행: 1985.09.06.\n", "leading zeros and missing spaces"),
            ("시행: 2020. 7. 8\n", "missing final period only"),
        ] {
            let findings = lint(md);
            assert_eq!(findings.len(), 1, "{why}: {md:?} -> {findings:?}");
            assert_eq!(findings[0].rule_id, "notation-date");
            assert_eq!(findings[0].severity, Severity::Warning);
        }
    }

    #[test]
    fn notation_date_silent_on_correct_forms() {
        for md in [
            "시행: 2020. 7. 8.\n",
            "시행일: 2026. 6. 19.\n",
            "2023. 11. 11.(토) 개최\n",
            "기간: 2026. 4. 23.∼2026. 6. 15.\n",
        ] {
            assert!(lint(md).is_empty(), "{md:?} -> {:?}", lint(md));
        }
    }

    #[test]
    fn notation_date_never_matches_non_date_numeric_runs() {
        for md in [
            "제3.01.호 참조\n",  // no 4-digit year
            "버전 v2.05.1\n",    // no 4-digit year
            "버전 2020.7.8.1\n", // 4-part version: digit after the span
        ] {
            assert!(lint(md).is_empty(), "{md:?} -> {:?}", lint(md));
        }
    }

    #[test]
    fn structural_skips_code_table_and_html_blocks() {
        let md = "```\n2020.7.8\n```\n\n| 날짜 |\n|------|\n| 2020.7.8 |\n\n<div>\n2020.7.8\n</div>\n\n시행: 2020.7.8\n";
        let findings = lint(md);
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].line, 13);
    }

    #[test]
    fn line_and_col_are_1_based_and_character_based() {
        // Korean text before the date: byte cols would drift (3 bytes/char).
        let md = "본문입니다.\n\n시행: 2020.7.8\n";
        let findings = lint(md);
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].line, 3);
        // "시행: " is 4 characters, so the date starts at column 5.
        assert_eq!(findings[0].col, 5);
    }

    #[test]
    fn report_profile_runs_the_same_rule_table_v1() {
        let md = "시행: 2020.7.8\n";
        assert_eq!(
            lint_markdown(md, LintProfile::Gongmun),
            lint_markdown(md, LintProfile::Report)
        );
    }

    // ---- Task 1: notation families + ai-style-marks + bare-URL mask ----

    fn only_rule(md: &str, rule_id: &str) -> Vec<Finding> {
        let findings = lint(md);
        for f in &findings {
            assert_eq!(
                f.rule_id, rule_id,
                "unexpected rule in {md:?}: {findings:?}"
            );
        }
        findings
    }

    #[test]
    fn notation_time_fires_on_meridiem_and_single_digit_hour() {
        let findings = only_rule("일시: 오후 3시 20분\n", "notation-time");
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].severity, Severity::Warning);
        let findings = only_rule("회의는 8:09에 시작합니다\n", "notation-time");
        assert_eq!(findings.len(), 1, "{findings:?}");
    }

    #[test]
    fn notation_time_silent_on_canonical_24h_forms() {
        for md in ["일시: 15:20\n", "일시: 08:09\n", "15:20∼17:00\n"] {
            assert!(lint(md).is_empty(), "{md:?} -> {:?}", lint(md));
        }
    }

    #[test]
    fn notation_money_fires_on_abstract_thousand_and_missing_reading() {
        let findings = only_rule("비용: 345천원\n", "notation-money");
        assert_eq!(findings.len(), 1, "{findings:?}");
        let findings = only_rule("금액은 금113,560원이다\n", "notation-money");
        assert_eq!(findings.len(), 1, "{findings:?}");
    }

    #[test]
    fn notation_money_silent_on_canonical_amounts() {
        for md in [
            "금113,560원(금일십일만삼천오백육십원)\n",
            "참석 50여 명\n",
            "34만 5천 원\n",
        ] {
            assert!(lint(md).is_empty(), "{md:?} -> {:?}", lint(md));
        }
    }

    #[test]
    fn notation_attach_colon_fires_on_line_initial_colon() {
        let findings = only_rule("붙임: 계획서 1부.  끝.\n", "notation-attach-colon");
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].line, 1);
        assert_eq!(findings[0].col, 1);
    }

    #[test]
    fn notation_attach_colon_silent_in_prose() {
        for md in [
            "자세한 내용은 붙임 파일을 참고하시기 바랍니다.\n",
            "붙임  계획서 1부.  끝.\n",
        ] {
            assert!(lint(md).is_empty(), "{md:?} -> {:?}", lint(md));
        }
    }

    #[test]
    fn notation_attach_number_fires_on_single_number_and_missing_period() {
        // One attachment must not carry the `1.` number (inline form).
        let findings = only_rule("붙임  1. 계획서 1부.  끝.\n", "notation-attach-number");
        assert_eq!(findings.len(), 1, "{findings:?}");
        // One attachment in list form: the single-item ordered list is the
        // typed `1.` number.
        let findings = only_rule("붙임\n\n1. 계획서 1부.\n", "notation-attach-number");
        assert_eq!(findings.len(), 1, "{findings:?}");
        // Quantity missing the final period.
        let findings = only_rule("붙임  계획서 1부\n", "notation-attach-number");
        assert_eq!(findings.len(), 1, "{findings:?}");
    }

    #[test]
    fn single_attach_list_with_empty_first_paragraph_does_not_panic() {
        // CR-1 regression: a loose single-item ordered list after a 붙임
        // paragraph whose first block carries no Text events (an image-only
        // paragraph) used to underflow `Para::source_offset` (exit 101). The
        // empty block carries no typed `1.` position, so it is skipped.
        let md = "붙임\n\n1. ![](x.png)\n\n   추가 설명 문단\n";
        let findings = lint(md);
        assert!(
            findings
                .iter()
                .all(|f| f.rule_id != "notation-attach-number"),
            "{findings:?}"
        );
    }

    #[test]
    fn notation_attach_number_silent_on_ladder_and_canonical_single() {
        for md in [
            // Two or more attachments keep the 1. 2. ladder.
            "붙임  1. 계획서 1부.\n      2. 서류 1부.  끝.\n",
            "붙임\n\n1. 계획서 1부.\n2. 서류 1부.\n",
            // One attachment, unnumbered, quantity closed by a period.
            "붙임  계획서 1부.  끝.\n",
        ] {
            assert!(lint(md).is_empty(), "{md:?} -> {:?}", lint(md));
        }
    }

    #[test]
    fn notation_end_dot_fires_when_gongmun_marker_present() {
        let findings = only_rule("붙임  계획서 1부.  끝\n", "notation-end-dot");
        assert_eq!(findings.len(), 1, "{findings:?}");
        let findings = only_rule(
            "수신  교육부장관\n\n협조하여 주시기 바랍니다.  끝\n",
            "notation-end-dot",
        );
        assert_eq!(findings.len(), 1, "{findings:?}");
    }

    #[test]
    fn notation_end_dot_silent_without_markers() {
        for md in [
            "메모: 오늘 회의 끝\n",
            "붙임  계획서 1부.  끝.\n",
            "회의가 끝나는 대로 공유\n",
        ] {
            assert!(lint(md).is_empty(), "{md:?} -> {:?}", lint(md));
        }
    }

    #[test]
    fn notation_punctuation_fires_on_keyboard_tilde_and_tight_colon() {
        let findings = only_rule("기간: 2026. 4. 23.~2026. 6. 15.\n", "notation-punctuation");
        assert_eq!(findings.len(), 1, "{findings:?}");
        let findings = only_rule("원장:김갑동\n", "notation-punctuation");
        assert_eq!(findings.len(), 1, "{findings:?}");
    }

    #[test]
    fn notation_punctuation_silent_on_canonical_forms() {
        for md in ["기간: 2026. 4. 23.∼2026. 6. 15.\n", "원장: 김갑동\n"] {
            assert!(lint(md).is_empty(), "{md:?} -> {:?}", lint(md));
        }
    }

    #[test]
    fn ai_style_marks_fires_on_decorative_leading_symbols() {
        for md in ["■ 사업 개요\n", "▶ 추진 방향\n", "※ 참고 사항\n"] {
            let findings = only_rule(md, "ai-style-marks");
            assert_eq!(findings.len(), 1, "{md:?} -> {findings:?}");
            assert_eq!(findings[0].severity, Severity::Warning);
        }
    }

    #[test]
    fn ai_style_marks_silent_on_sanctioned_marks() {
        for md in [
            "□ 회의 명칭\n\n○ 안건\n",
            "★ 발의자 홍길동\n",
            "- 목록 항목\n",
        ] {
            assert!(lint(md).is_empty(), "{md:?} -> {:?}", lint(md));
        }
    }

    #[test]
    fn fp_guard_url_bare() {
        // A bare URL is plain Text (pulldown-cmark 0.13.4 has no GFM
        // autolinking); the bounded mask keeps every rule silent on it.
        let md = "참고: https://example.go.kr/2026.8.20/notice 입니다\n";
        assert!(lint(md).is_empty(), "{md:?} -> {:?}", lint(md));
        let md = "https://example.go.kr/2026.8.20/notice\n";
        assert!(lint(md).is_empty(), "{md:?} -> {:?}", lint(md));
    }

    #[test]
    fn fp_guard_url_inline() {
        // Inline-link destinations and `<…>` autolinks are structurally safe.
        for md in [
            "[공고문](https://example.go.kr/2026.8.20/notice)\n",
            "<https://example.go.kr/2026.8.20/notice>\n",
        ] {
            assert!(lint(md).is_empty(), "{md:?} -> {:?}", lint(md));
        }
    }

    #[test]
    fn fp_guard_image_alt_text() {
        // WR-2: image alt text is an attribute of an embedded resource, not
        // document prose — a date-like string in the alt produces no finding
        // (D-01 structural skip, consistent with autolink text).
        let md = "참고 ![2020.7.8 캡처](x.png) 입니다\n";
        assert!(lint(md).is_empty(), "{md:?} -> {:?}", lint(md));
    }

    // ---- Task 2: error-severity structure rules + the five FP-guard pins ----

    #[test]
    fn struct_item_mark_fires_on_typed_ladder_marks() {
        for md in [
            "가. 항목입니다\n",
            // `1)` at line start is an ordered-list marker in CommonMark;
            // the literal mark only reaches text when escaped.
            "1\\) 항목입니다\n",
            "가) 항목입니다\n",
            "(1) 항목입니다\n",
            "(가) 항목입니다\n",
            "① 항목입니다\n",
            "㉮ 항목입니다\n",
            "· 항목입니다\n",
            "ㆍ 항목입니다\n",
            "\\- 항목입니다\n",
        ] {
            let findings = only_rule(md, "struct-item-mark");
            assert_eq!(findings.len(), 1, "{md:?} -> {findings:?}");
            assert_eq!(findings[0].severity, Severity::Error);
        }
    }

    #[test]
    fn struct_item_mark_silent_on_sanctioned_forms() {
        // The literal □/○ ladder is the sanctioned authoring form (markdown
        // contract §1); minutes.md uses it and must stay silent (SC1). Nested
        // list markup carries the numbered path.
        let minutes_style = "{{회의명}} 회의록\n\n작성: {{작성자}}\n\n□ 회의 명칭\n\n○○ 회의\n\n□ 상정 안건\n\n1. 첫째 안건\n2. 둘째 안건\n\n□ 결정 사항\n\n○ 결정 1\n";
        assert!(lint(minutes_style).is_empty(), "{:?}", lint(minutes_style));
        for md in ["□ 회의 명칭\n", "○ 안건\n", "- 목록 항목\n"] {
            assert!(lint(md).is_empty(), "{md:?} -> {:?}", lint(md));
        }
    }

    #[test]
    fn struct_item_mark_fires_on_double_mark_in_list_item() {
        // A rung mark at the start of a list item's own text double-numbers
        // next to the engine-assigned mark.
        for md in [
            "- 가. 항목입니다\n",
            "1. (1) 항목입니다\n",
            "- · 항목입니다\n",
        ] {
            let findings = only_rule(md, "struct-item-mark");
            assert_eq!(findings.len(), 1, "{md:?} -> {findings:?}");
            assert_eq!(findings[0].severity, Severity::Error);
        }
    }

    #[test]
    fn struct_roman_heading_fires_on_ascii_numerals() {
        for md in ["# I. 사업 개요\n", "## III. 추진 계획\n", "I. 사업 개요\n"] {
            let findings = only_rule(md, "struct-roman-heading");
            assert_eq!(findings.len(), 1, "{md:?} -> {findings:?}");
            assert_eq!(findings[0].severity, Severity::Error);
        }
    }

    #[test]
    fn struct_roman_heading_silent_on_fullwidth_and_english() {
        for md in ["## Ⅰ. 사업 개요\n", "Ⅻ. 기타 사항\n", "I. Introduction\n"] {
            assert!(lint(md).is_empty(), "{md:?} -> {:?}", lint(md));
        }
    }

    #[test]
    fn fp_guard_ho_citation() {
        let md = "제3.01.호를 참조하시기 바랍니다.\n";
        assert!(lint(md).is_empty(), "{md:?} -> {:?}", lint(md));
    }

    #[test]
    fn fp_guard_version_string() {
        let md = "버전 v2.05.1 기준으로 작성\n";
        assert!(lint(md).is_empty(), "{md:?} -> {:?}", lint(md));
    }

    #[test]
    fn fp_guard_table_rule_row() {
        let md = "| 구분 | 내용 |\n| --- | --- |\n| 날짜 | 2020.7.8 |\n";
        assert!(lint(md).is_empty(), "{md:?} -> {:?}", lint(md));
    }

    #[test]
    fn fp_guard_bold_wrapped_mark() {
        // Adopted research A3 (bold-x2 guard): a Strong-wrapped hand-typed
        // mark yields exactly one finding — not zero and not two.
        let findings = only_rule("**가. 항목입니다**\n", "struct-item-mark");
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].severity, Severity::Error);
    }

    #[test]
    fn skips_code_and_tables() {
        let md = "```\n가. 항목\n오후 3시 20분\n345천원\n붙임: 계획서 1부\n2020.7.8\nI. 사업 개요\n■ 참고\n```\n\n| 규칙 |\n| --- |\n| 가. 항목 |\n\n평범한 문단입니다.\n";
        assert!(lint(md).is_empty(), "{md:?} -> {:?}", lint(md));
    }

    #[test]
    fn severity_split_matches_d05() {
        // D-05: exactly the two structure rules are error-severity; every
        // notation rule and ai-style-marks is a warning.
        let md = "시행: 2020.7.8\n\n일시: 오후 3시 20분\n\n비용: 345천원\n\n붙임: 계획서 1부.  끝.\n\n원장:김갑동\n\n기간: 10~20\n\n■ 참고\n\n가. 항목입니다\n\n# I. 개요\n\n붙임  1. 계획서 1부.  끝.\n\n끝\n";
        let findings = lint(md);
        let mut seen = std::collections::HashMap::new();
        for f in &findings {
            seen.insert(f.rule_id, f.severity);
        }
        assert_eq!(seen.len(), 10, "{findings:?}");
        for (rule, severity) in &seen {
            let expected = if matches!(*rule, "struct-item-mark" | "struct-roman-heading") {
                Severity::Error
            } else {
                Severity::Warning
            };
            assert_eq!(*severity, expected, "{rule}");
        }
    }

    #[test]
    fn full_width_digits_do_not_panic() {
        // Regression: the regex crate's `\d` is Unicode-aware, so full-width
        // digits matched the date candidate and then panicked in
        // `parse::<u32>()`, killing the CLI and the MCP server on user input.
        // ASCII digit classes keep them out of the span entirely.
        for md in [
            "２０２６. ８. ２０.\n",
            "일시: 오후 ３시\n",
            "비용: ３４５천원\n",
        ] {
            let _ = lint(md);
        }
    }

    #[test]
    fn money_reading_must_close() {
        // A prefix-only `(금` test accepted a truncated or unterminated reading;
        // §6 requires the whole `(금…원)` parenthetical.
        let money = |md: &str| {
            lint(md)
                .into_iter()
                .filter(|f| f.rule_id == "notation-money")
                .count()
        };
        assert_eq!(
            money("금13,500원(금일만삼천오백원)\n"),
            0,
            "complete reading is silent"
        );
        assert_eq!(money("금113,560원(금\n"), 1, "truncated reading fires");
        assert_eq!(
            money("금113,560원(금일십일만\n"),
            1,
            "unterminated reading fires"
        );
        assert_eq!(money("금99,000원\n"), 1, "missing reading fires");
    }

    fn venue_profile_for_rules() -> VenueProfile {
        VenueProfile {
            contract: "venue-profile-v1".to_owned(),
            id: "fixture".to_owned(),
            source: VenueSource {
                url: "https://example.org/rules".to_owned(),
                read_date: "2026-12-09".to_owned(),
            },
            abstract_length: Some(CountLimit {
                unit: CountUnit::Characters,
                min: Some(2),
                max: Some(20),
            }),
            abstract_en_words: Some(CountLimit {
                unit: CountUnit::Words,
                min: None,
                max: Some(3),
            }),
            keyword_count: Some(CountLimit {
                unit: CountUnit::Items,
                min: Some(2),
                max: Some(2),
            }),
            page_limit: Some(2),
            required_blocks: Some(RequiredBlocks {
                all: vec!["title".to_owned()],
                review: Vec::new(),
                final_variant: Vec::new(),
            }),
            caption_language: Some("english".to_owned()),
            caption_placement: Some(CaptionPlacement {
                figure: Some("bottom".to_owned()),
                table: Some("top".to_owned()),
            }),
            blind_review: Some(BlindReviewRule {
                required_on: vec![VenueVariant::Review],
            }),
            reference_format: Some(ReferenceFormat {
                style: Some(ReferenceStyle::Numeric),
                doi_required: Some(true),
                korean_requires_english: Some(true),
                max_count: Some(2),
            }),
        }
    }

    fn venue_material_for_rules() -> PaperLintMaterial {
        PaperLintMaterial {
            fields: BTreeMap::from([
                ("title".to_owned(), "A title".to_owned()),
                ("abstract".to_owned(), "초록 문장".to_owned()),
                ("abstract_en".to_owned(), "one two three".to_owned()),
            ]),
            keywords: vec!["alpha".to_owned(), "beta".to_owned()],
            references: vec![PaperReference {
                text: "[1] Lee (2020), https://doi.org/10/example".to_owned(),
                language: Some("en".to_owned()),
                doi: true,
                english_fields: true,
                numeric: true,
                author_year: true,
            }],
            captions: vec![
                PaperCaption {
                    role: "figure".to_owned(),
                    text: "English figure caption".to_owned(),
                    placement: "bottom".to_owned(),
                },
                PaperCaption {
                    role: "table".to_owned(),
                    text: "English table caption".to_owned(),
                    placement: "top".to_owned(),
                },
            ],
            page_count: Some(2),
            page_count_basis: None,
            blind_review_issue: false,
            blind_review_unverified_preview: false,
        }
    }

    #[test]
    fn venue_paper_rules_each_have_passing_and_failing_material() {
        let profile = venue_profile_for_rules();
        let good = venue_material_for_rules();
        assert!(
            lint_paper_material(&profile, &good, VenueVariant::Review).is_empty(),
            "valid material must pass all configured paper rules"
        );

        type RuleFixture = (&'static str, fn(&mut PaperLintMaterial));
        let cases: [RuleFixture; 9] = [
            (RULE_PAPER_ABSTRACT_LENGTH, |material| {
                material
                    .fields
                    .insert("abstract".to_owned(), "too long abstract text".to_owned());
            }),
            (RULE_PAPER_ABSTRACT_EN_WORDS, |material| {
                material
                    .fields
                    .insert("abstract_en".to_owned(), "one two three four".to_owned());
            }),
            (RULE_PAPER_KEYWORD_COUNT, |material| {
                material.keywords.push("gamma".to_owned())
            }),
            (RULE_PAPER_PAGE_LIMIT, |material| {
                material.page_count = Some(3)
            }),
            (RULE_PAPER_REQUIRED_BLOCK, |material| {
                material.fields.insert("title".to_owned(), String::new());
            }),
            (RULE_PAPER_CAPTION_LANGUAGE, |material| {
                material.captions[0].text = "그림 설명".to_owned()
            }),
            (RULE_PAPER_CAPTION_PLACEMENT, |material| {
                material.captions[0].placement = "top".to_owned()
            }),
            (RULE_PAPER_BLIND_REVIEW, |material| {
                material.blind_review_issue = true
            }),
            (RULE_PAPER_REFERENCE_FORMAT, |material| {
                material.references[0].numeric = false
            }),
        ];
        for (rule, break_fixture) in cases {
            let mut bad = good.clone();
            break_fixture(&mut bad);
            let findings = lint_paper_material(&profile, &bad, VenueVariant::Review);
            assert_eq!(
                findings
                    .iter()
                    .map(|finding| finding.rule_id)
                    .collect::<Vec<_>>(),
                [rule],
                "bad fixture for {rule}: {findings:?}"
            );
        }
    }

    #[test]
    fn markdown_page_limit_message_names_its_default_layout_and_next_step() {
        let profile = venue_profile_for_rules();
        let mut material = venue_material_for_rules();
        material.page_count = Some(3);
        material.page_count_basis = Some(PageCountBasis::MarkdownDefaultLayout);

        let finding = lint_paper_material(&profile, &material, VenueVariant::Review)
            .into_iter()
            .find(|finding| finding.rule_id == RULE_PAPER_PAGE_LIMIT)
            .expect("page count over the profile cap produces a finding");
        assert!(finding.message.contains("기본 Markdown 가져오기 레이아웃"));
        assert!(finding.message.contains("venue template"));
        let english = finding.english_message_with_context();
        assert!(english.contains("default Markdown import layout"));
        assert!(english.contains("3") && english.contains("maximum of 2"));
        assert!(english.contains("Build with the venue template"));

        material.page_count_basis = Some(PageCountBasis::BuiltDocument);
        let built_finding = lint_paper_material(&profile, &material, VenueVariant::Review)
            .into_iter()
            .find(|finding| finding.rule_id == RULE_PAPER_PAGE_LIMIT)
            .expect("built document over the profile cap produces a finding");
        assert!(built_finding.message.contains("현재 HWP/HWPX 문서 렌더링"));
        let english = built_finding.english_message_with_context();
        assert!(english.contains("3") && english.contains("maximum of 2"));
        assert!(english.contains("current HWP/HWPX"));
        assert!(english.contains("inspect pagination in Hancom"));
    }

    #[test]
    fn keyword_count_uses_the_required_english_keyword_list() {
        let mut profile = venue_profile_for_rules();
        profile.keyword_count = Some(CountLimit {
            unit: CountUnit::Items,
            min: Some(3),
            max: Some(3),
        });
        profile.required_blocks.as_mut().unwrap().all = vec!["keywords_en".to_owned()];
        let mut material = venue_material_for_rules();
        material.keywords.clear();
        material
            .fields
            .insert("keywords_en".to_owned(), "one, two, three".to_owned());

        assert!(
            lint_paper_material(&profile, &material, VenueVariant::Review)
                .iter()
                .all(|finding| finding.rule_id != RULE_PAPER_KEYWORD_COUNT),
            "the required English keyword list satisfies the profile"
        );

        material
            .fields
            .insert("keywords_en".to_owned(), "one, two".to_owned());
        let findings = lint_paper_material(&profile, &material, VenueVariant::Review);
        assert_eq!(
            findings
                .iter()
                .filter(|finding| finding.rule_id == RULE_PAPER_KEYWORD_COUNT)
                .count(),
            1
        );
    }

    #[test]
    fn unverified_preview_is_advisory_when_blind_review_scan_finds_no_identity() {
        let profile = venue_profile_for_rules();
        let mut material = venue_material_for_rules();
        material.blind_review_unverified_preview = true;
        let findings = lint_paper_material(&profile, &material, VenueVariant::Review);
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].rule_id, RULE_PAPER_BLIND_REVIEW);
        assert_eq!(findings[0].severity, Severity::Warning);
        assert!(findings[0].message.contains("미리보기 이미지"));
        assert!(
            findings[0]
                .english_message()
                .contains("could not be checked")
        );
        assert!(!findings[0].english_message().contains("author-identifying"));
    }

    #[test]
    fn blind_review_error_names_possible_cause_classes_and_recovery() {
        let profile = venue_profile_for_rules();
        let mut material = venue_material_for_rules();
        material.blind_review_issue = true;

        let finding = lint_paper_material(&profile, &material, VenueVariant::Review)
            .into_iter()
            .find(|finding| finding.rule_id == RULE_PAPER_BLIND_REVIEW)
            .expect("blind-review issue produces a finding");
        assert!(
            finding
                .message
                .contains("식별 정보 또는 확인되지 않은 맵 역할")
        );
        assert!(finding.message.contains("ahwp paper anonymize"));
        assert!(finding.message.contains("--map <map.json>"));
        assert!(finding.message.contains("다시 검사하세요"));
        assert!(finding.english_message().contains("unresolved map roles"));
        assert!(finding.english_message().contains("lint again"));
    }

    #[test]
    fn reference_format_error_names_each_failed_condition_and_recovery() {
        let profile = venue_profile_for_rules();
        let mut material = venue_material_for_rules();
        material.references[0].numeric = false;
        material.references[0].doi = false;
        material.references[0].language = Some("ko".to_owned());
        material.references[0].english_fields = false;
        material.references.push(PaperReference {
            text: "[2] Kim (2021), https://doi.org/10/second".to_owned(),
            language: Some("en".to_owned()),
            doi: true,
            english_fields: true,
            numeric: true,
            author_year: true,
        });
        material.references.push(PaperReference {
            text: "[3] Park (2022), https://doi.org/10/third".to_owned(),
            language: Some("en".to_owned()),
            doi: true,
            english_fields: true,
            numeric: true,
            author_year: true,
        });

        let finding = lint_paper_material(&profile, &material, VenueVariant::Review)
            .into_iter()
            .find(|finding| finding.rule_id == RULE_PAPER_REFERENCE_FORMAT)
            .expect("invalid reference conditions produce a finding");
        for expected in [
            "1번 항목",
            "숫자 항목 번호 누락",
            "DOI 누락",
            "영문 서지 정보 누락",
            "총 3개가 최대 2개를 초과",
            "`reference_format`",
            "해당 항목을 수정하세요",
        ] {
            assert!(finding.message.contains(expected), "{finding:?}");
        }
        let english = finding.english_message_with_context();
        for expected in [
            "Reference 1",
            "a numeric list number",
            "a DOI",
            "English bibliographic fields",
            "There are 3 references",
            "maximum of 2",
            "reference_format",
            "lint again",
        ] {
            assert!(english.contains(expected), "{english}");
        }
    }

    #[test]
    fn english_paper_diagnostics_keep_the_block_name_and_measured_counts() {
        let mut profile = venue_profile_for_rules();
        profile.required_blocks.as_mut().unwrap().all = vec!["authors".to_owned()];
        let mut material = venue_material_for_rules();
        material
            .fields
            .insert("abstract".to_owned(), "a".repeat(21));
        material
            .fields
            .insert("abstract_en".to_owned(), "one two three four".to_owned());
        material.keywords.push("gamma".to_owned());
        material.page_count = Some(3);
        material.references[0].numeric = false;

        let findings = lint_paper_material(&profile, &material, VenueVariant::Review);
        let english = findings
            .iter()
            .map(|finding| finding.english_message_with_context())
            .collect::<Vec<_>>();
        for expected in [
            "Required block 'authors' is missing",
            "Korean abstract count is 21",
            "English abstract has 4 words",
            "keyword list has 3 items",
            "page estimate is 3",
            "maximum of 2",
        ] {
            assert!(
                english.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {english:?}"
            );
        }
    }
}
