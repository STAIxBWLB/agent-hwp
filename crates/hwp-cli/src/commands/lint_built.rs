//! Venue-lint facts read from a document produced by `ahwp paper build` (#819).
//!
//! Roles are read the way `paper build` assigns them: a paragraph carries a map
//! role when its DocInfo style is the role's style (same id and name, the check
//! `paper anonymize` uses). Imported Markdown references are Body/BodyFirst
//! paragraphs under a Heading-role `References`/`참고문헌` heading; a
//! `--bibliography` build writes Reference-role paragraphs instead. Captions are
//! the native captions of tables and pictures, with the side `paper build` wrote
//! from the map's `caption_placement` and the English text laid out by the map's
//! `caption_en_layout`.

use std::collections::BTreeMap;
use std::path::Path;

use super::paper_captions::{self, Lookup, Record};
use anyhow::Context as _;
use hwp_cli::paper_map::{
    CaptionEnglishLayout, PaperCaptionRole, PaperMap, PaperRole, RoleProposal,
};
use hwp_cli::{
    i18n::{Lang, ReportLabel},
    terminal_output::OutputPolicy,
};
use hwp_convert::from_markdown::{CaptionKind, caption_paragraph_text};
use hwp_convert::lint::{
    PaperCaption, PaperLintMaterial, PaperReference, VenueProfile, VenueVariant,
};
use hwp_model::{Caption, CaptionSide, Control, Document, Paragraph};
use regex::Regex;

pub(crate) fn material_from_built(
    path: &Path,
    map_path: &Path,
    venue: &VenueProfile,
    variant: VenueVariant,
    captions: Option<&Path>,
    output: &OutputPolicy,
) -> anyhow::Result<PaperLintMaterial> {
    let map_bytes = std::fs::read(map_path).with_context(|| {
        format!(
            "--map 논문 맵을 열 수 없습니다: {}. paper build에 쓴 paper-map-v1 파일을 지정하세요",
            map_path.display()
        )
    })?;
    let map: PaperMap = serde_json::from_slice(&map_bytes).with_context(|| {
        format!(
            "--map 파일이 paper-map-v1 형식이 아닙니다: {}. ahwp paper inspect -o로 만든 맵을 지정하세요",
            map_path.display()
        )
    })?;
    let default_path = paper_captions::beside(path);
    let record_path = captions.unwrap_or(&default_path);
    let mut lookup = match map.caption_en_layout {
        CaptionEnglishLayout::NextLine => {
            anyhow::ensure!(
                captions.is_none(),
                "next_line 맵에서는 --captions를 빼세요. same_line_brackets 문서에만 캡션 기록을 씁니다"
            );
            Lookup::default()
        }
        CaptionEnglishLayout::SameLineBrackets => match Record::read(record_path) {
            Ok(record) => Lookup::from(record),
            Err(error) if captions.is_some() => {
                return Err(error).with_context(|| {
                    format!(
                        "--captions 파일을 읽을 수 없습니다: {}. paper build가 만든 paper-captions-v1 파일을 지정하거나 --captions를 빼세요",
                        record_path.display()
                    )
                });
            }
            Err(_) => Lookup::default(),
        },
    };
    let doc = crate::commands::cat::load_document(path)?;
    let unresolved = unresolved_roles(&doc, &map);
    if !unresolved.is_empty() {
        let role_names = unresolved
            .iter()
            .map(|role| {
                serde_json::to_string(role)
                    .map(|name| name.trim_matches('"').to_owned())
                    .unwrap_or_else(|_| format!("{role:?}"))
            })
            .collect::<Vec<_>>()
            .join(", ");
        anyhow::bail!(
            "--map의 역할 스타일이 문서와 일치하지 않습니다 (역할: {role_names}). paper build에 사용한 맵을 지정하거나 이 문서로 ahwp paper inspect -o를 다시 실행하세요"
        );
    }
    reject_shared_distinguishing_roles(&doc, &map, map_path)?;
    let blind_review_applies = venue.blind_review.as_ref().is_some_and(|rule| {
        variant == VenueVariant::Review && rule.required_on.contains(&VenueVariant::Review)
    });
    if blind_review_applies {
        reject_shared_identifying_roles(&doc, &map, map_path)?;
    }
    let mut material =
        material_from_document(&doc, &map, venue.caption_language.as_deref(), &mut lookup);
    let count = lookup.inferred;
    if count > 0 && venue.caption_language.is_some() {
        let name = record_path.display();
        let message = match output.language() {
            Lang::En => format!(
                "Inferred the English caption from trailing brackets for {count} caption(s). Check {name} or specify the build record with --captions."
            ),
            Lang::Ko => format!(
                "캡션 {count}개의 끝 대괄호에서 영문 캡션을 추정했습니다. {name} 파일을 확인하거나 --captions로 빌드 기록을 지정하세요."
            ),
        };
        output.warning(ReportLabel::DocumentLint, &message);
    }
    if venue.page_limit.is_some() {
        material.page_count = Some(hwp_render::count_pages(&doc, &Default::default()));
    }
    if blind_review_applies {
        material.blind_review_issue =
            crate::commands::paper_anonymize::lint_blind_review_built(path, &map)?;
    }
    Ok(material)
}

fn material_from_document(
    doc: &Document,
    map: &PaperMap,
    caption_language: Option<&str>,
    lookup: &mut Lookup,
) -> PaperLintMaterial {
    let roles = resolved_roles(doc, map);
    // Field and heading styles resolve to exactly one role: the refusal in
    // `material_from_built` bars any other role sharing them. Only the
    // body/body_first/reference lookup below may see several roles per style.
    let role_of = |paragraph: &Paragraph| {
        roles
            .get(&paragraph.style.0)
            .and_then(|roles| roles.first().copied())
    };
    let mut material = PaperLintMaterial {
        built_document: true,
        ..PaperLintMaterial::default()
    };
    let mut fields: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();

    for paragraph in doc.sections.iter().flat_map(|section| &section.paragraphs) {
        let text = paragraph.own_text();
        if text.trim().is_empty() {
            continue;
        }
        let Some(role) = role_of(paragraph) else {
            continue;
        };
        if heading_level(role).is_some()
            || matches!(
                role,
                PaperRole::ReferenceHeading
                    | PaperRole::AppendixHeading
                    | PaperRole::BioHeading
                    | PaperRole::AbstractHeading
            )
        {
            continue;
        }
        if let Some(field) = field_name(role) {
            fields
                .entry(field)
                .or_default()
                .push(text.trim().to_owned());
        }
    }

    for (field, values) in fields {
        material.fields.insert(field.to_owned(), values.join("\n"));
    }
    if let Some(author) = material.fields.get("authors")
        && author.contains("ORCID:")
    {
        material
            .fields
            .insert("orcid".to_owned(), "present".to_owned());
    }
    for (field, list) in [
        ("keywords", &mut material.keywords),
        ("keywords_en", &mut material.keywords_en),
    ] {
        if let Some(values) = material
            .fields
            .get(field)
            .and_then(|text| super::lint::split_non_empty_keywords(text))
        {
            *list = values;
        } else {
            material.fields.remove(field);
        }
    }
    material.references = reference_entries_from_document(
        doc,
        |paragraph| {
            roles
                .get(&paragraph.style.0)
                .and_then(|roles| {
                    roles
                        .iter()
                        .find(|role| {
                            heading_level(**role).is_some()
                                || matches!(
                                    **role,
                                    PaperRole::Reference | PaperRole::ReferenceHeading
                                )
                        })
                        .copied()
                })
                .or_else(|| role_of(paragraph))
        },
        |_, role| role.and_then(heading_level),
        |paragraph, role| {
            role.is_some_and(|role| matches!(role, PaperRole::Body | PaperRole::BodyFirst))
                || roles.get(&paragraph.style.0).is_some_and(|roles| {
                    roles
                        .iter()
                        .any(|role| matches!(role, PaperRole::Body | PaperRole::BodyFirst))
                })
        },
        |paragraph, role| {
            role == Some(PaperRole::Reference)
                || roles
                    .get(&paragraph.style.0)
                    .is_some_and(|roles| roles.contains(&PaperRole::Reference))
        },
    );
    if !material.references.is_empty() {
        material
            .fields
            .insert("references".to_owned(), "present".to_owned());
    }

    let labels = CaptionLabels::new(map);
    for paragraph in doc.sections.iter().flat_map(|section| &section.paragraphs) {
        collect_captions(
            paragraph,
            map.caption_en_layout,
            &labels,
            caption_language,
            &mut material.captions,
            lookup,
        );
    }
    material
}

/// Read reference paragraphs from the same imported document shape used by
/// `paper build`. Callers supply role and heading lookups for their source; the
/// paragraph walk and emitted-entry rules stay shared between Markdown and HWP.
pub(super) fn reference_entries_from_document(
    doc: &Document,
    mut role_for: impl FnMut(&Paragraph) -> Option<PaperRole>,
    mut heading_level_for: impl FnMut(&Paragraph, Option<PaperRole>) -> Option<u8>,
    mut body_entry_for: impl FnMut(&Paragraph, Option<PaperRole>) -> bool,
    mut role_entry_for: impl FnMut(&Paragraph, Option<PaperRole>) -> bool,
) -> Vec<PaperReference> {
    let mut entries = Vec::new();

    for section in &doc.sections {
        // A section break ends any bibliography opened in an earlier
        // section: a later section without its own heading must not
        // inherit the reference range.
        let mut reference_level: Option<u8> = None;
        let mut in_bibliography = false;
        for paragraph in &section.paragraphs {
            let text = paragraph.own_text();
            let role = role_for(paragraph);
            let is_role_entry = role_entry_for(paragraph, role);
            if role == Some(PaperRole::ReferenceHeading) {
                in_bibliography = true;
            } else if !is_role_entry {
                in_bibliography = false;
            }

            if let Some(level) = heading_level_for(paragraph, role) {
                if reference_level.is_some_and(|reference| level <= reference) {
                    reference_level = None;
                }
                if is_reference_heading(&text) {
                    reference_level = Some(level);
                }
                continue;
            }
            if matches!(
                role,
                Some(
                    PaperRole::ReferenceHeading
                        | PaperRole::AppendixHeading
                        | PaperRole::BioHeading
                        | PaperRole::AbstractHeading
                )
            ) {
                reference_level = None;
                continue;
            }
            if text.trim().is_empty() {
                continue;
            }
            if reference_level.is_some() && body_entry_for(paragraph, role) {
                entries.push(PaperReference::new(
                    collapse_whitespace(&text),
                    list_numbered(doc, paragraph),
                ));
            }
            if in_bibliography && is_role_entry {
                entries.push(PaperReference::new(
                    collapse_whitespace(&text),
                    list_numbered(doc, paragraph),
                ));
            }
        }
    }
    entries
}

/// A role whose paragraph is identified only by its style: a front-matter
/// field or a heading. Sharing its style with any other role makes the two
/// indistinguishable to a style-only read, so `lint --venue --map` refuses
/// the map instead of checking one role and silently dropping the other.
/// Body/body_first/reference sharing stays supported, as does sharing among
/// roles this lint never reads. The three roles built lint reads without
/// distinguishing them (`author_en`, `affiliation`, `affiliation_en`) join
/// this refusal only when the blind-review rule applies; see
/// `reject_shared_identifying_roles`.
fn is_distinguishing(role: PaperRole) -> bool {
    field_name(role).is_some()
        || heading_level(role).is_some()
        || matches!(
            role,
            PaperRole::ReferenceHeading
                | PaperRole::AppendixHeading
                | PaperRole::BioHeading
                | PaperRole::AbstractHeading
        )
}

fn reject_shared_distinguishing_roles(
    doc: &Document,
    map: &PaperMap,
    map_path: &Path,
) -> anyhow::Result<()> {
    let mut seen: BTreeMap<u16, PaperRole> = BTreeMap::new();
    for (role, proposal) in &map.roles {
        let Some(id) = resolved_role_style_id(doc, proposal) else {
            continue;
        };
        if let Some(previous) = seen.get(&id) {
            if is_distinguishing(*previous) || is_distinguishing(*role) {
                let previous = serde_json::to_value(*previous)?;
                let role = serde_json::to_value(role)?;
                anyhow::bail!(
                    "{} 역할과 {} 역할이 같은 스타일을 사용합니다: {}. 맵을 열어 각 역할에 다른 문단 스타일을 지정한 뒤 `paper build`로 다시 빌드하고, 새 출력으로 린트를 다시 실행하세요",
                    previous.as_str().unwrap_or_default(),
                    role.as_str().unwrap_or_default(),
                    map_path.display()
                );
            }
            continue;
        }
        seen.insert(id, *role);
    }
    Ok(())
}

/// When the blind-review rule applies, `author_en`, `affiliation` and
/// `affiliation_en` are identifying roles read by the blind-review scan.
/// If one of them shares its style with a role outside
/// `IDENTIFYING_ROLES`, every paragraph in that style would count as
/// identifying, so the map is refused instead of reporting a finding
/// for ordinary body text. Sharing among `author_en`, `affiliation`
/// and `affiliation_en` only (for example `affiliation` with
/// `affiliation_en`) stays accepted: `author`, `acknowledgement`,
/// `bio` and `bio_heading` are refused earlier by
/// `reject_shared_distinguishing_roles`. This
/// refusal runs only under the blind-review rule; without it, sharing
/// these roles is accepted as before.
fn reject_shared_identifying_roles(
    doc: &Document,
    map: &PaperMap,
    map_path: &Path,
) -> anyhow::Result<()> {
    use crate::commands::paper_anonymize::IDENTIFYING_ROLES;
    let mut by_style: BTreeMap<u16, Vec<PaperRole>> = BTreeMap::new();
    for (role, proposal) in &map.roles {
        if let Some(id) = resolved_role_style_id(doc, proposal) {
            by_style.entry(id).or_default().push(*role);
        }
    }
    for roles in by_style.values() {
        for role in roles {
            if !IDENTIFYING_ROLES.contains(role)
                && roles.iter().any(|other| IDENTIFYING_ROLES.contains(other))
            {
                let identifying = roles
                    .iter()
                    .find(|other| IDENTIFYING_ROLES.contains(other))
                    .copied()
                    .expect("guarded above");
                let role = serde_json::to_value(role)?;
                let identifying = serde_json::to_value(identifying)?;
                anyhow::bail!(
                    "blind-review 규칙이 적용되는 프로필에서 {} 역할과 {} 역할이 같은 스타일을 사용합니다: {}. 이 스타일의 모든 문단이 식별 문단으로 세어지므로 맵을 열어 각 역할에 다른 문단 스타일을 지정한 뒤 `paper build`로 다시 빌드하고, 새 출력으로 린트를 다시 실행하세요. 그래도 식별 문단이 남으면 `paper anonymize -o`로 익명 심사용 사본을 만드세요. 이 단계에서는 수정된 맵을 새로 빌드한 파일에 적용하세요.",
                    role.as_str().unwrap_or_default(),
                    identifying.as_str().unwrap_or_default(),
                    map_path.display()
                );
            }
        }
    }
    Ok(())
}

/// Map roles whose style is present in this document under the same name.
/// Body/body_first/reference may share one style (the refusal only bars
/// distinguishing roles), so keep every role for a style id.
fn resolved_roles(doc: &Document, map: &PaperMap) -> BTreeMap<u16, Vec<PaperRole>> {
    let mut roles: BTreeMap<u16, Vec<PaperRole>> = BTreeMap::new();
    for (role, proposal) in &map.roles {
        if let Some(id) = resolved_role_style_id(doc, proposal) {
            roles.entry(id).or_default().push(*role);
        }
    }
    roles
}

fn unresolved_roles(doc: &Document, map: &PaperMap) -> Vec<PaperRole> {
    map.roles
        .iter()
        .filter(|(_, proposal)| resolved_role_style_id(doc, proposal).is_none())
        .map(|(role, _)| *role)
        .collect()
}

/// Match the same DocInfo style id and name pair used by `paper_anonymize::role_styles`.
fn resolved_role_style_id(doc: &Document, proposal: &RoleProposal) -> Option<u16> {
    let style = doc.header.styles.get(proposal.style.id)?;
    (style.name == proposal.style.name)
        .then(|| u16::try_from(proposal.style.id).ok())
        .flatten()
}

fn heading_level(role: PaperRole) -> Option<u8> {
    match role {
        PaperRole::Heading1 => Some(1),
        PaperRole::Heading2 => Some(2),
        PaperRole::Heading3 => Some(3),
        PaperRole::Heading4 => Some(4),
        _ => None,
    }
}

fn field_name(role: PaperRole) -> Option<&'static str> {
    Some(match role {
        PaperRole::Title => "title",
        PaperRole::TitleEn => "title_en",
        PaperRole::Abstract => "abstract",
        PaperRole::AbstractEn => "abstract_en",
        PaperRole::Keywords => "keywords",
        PaperRole::KeywordsEn => "keywords_en",
        PaperRole::Author => "authors",
        PaperRole::Acknowledgement => "acknowledgement",
        PaperRole::Bio => "bio",
        _ => return None,
    })
}

/// A heading reads `References`/`참고문헌` once the section number `paper build`
/// prefixes (`5.`, `Ⅴ.`, `5.1`, `2-1`) is removed.
fn is_reference_heading(text: &str) -> bool {
    let title = text
        .trim()
        .trim_start_matches(|character: char| {
            character.is_ascii_digit()
                || matches!(character, '.' | '-' | ')' | '(' | 'Ⅰ'..='Ⅻ')
                || character.is_whitespace()
        })
        .trim();
    title.eq_ignore_ascii_case("references") || title == "참고문헌"
}

/// Join a reference entry's lines and runs of whitespace with one space, the way
/// the Markdown path joins soft and hard breaks, so both inputs judge the same text.
fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn list_numbered(doc: &Document, paragraph: &Paragraph) -> bool {
    doc.header
        .para_shapes
        .get(usize::from(paragraph.para_shape.0))
        .is_some_and(|shape| shape.head_type() == 2)
}

/// Caption labels as `paper build` writes them, used to strip the label so only
/// the caption text is judged.
struct CaptionLabels {
    figure: Regex,
    table: Regex,
}

impl CaptionLabels {
    fn new(map: &PaperMap) -> Self {
        let label = |role: PaperCaptionRole, default: &str| {
            let template = map.caption_label.get(&role).map_or(default, String::as_str);
            let pattern = regex::escape(template)
                .replace(r"\{section\}", r"(?:[0-9]+(?:[.\-][0-9]+)*)?")
                .replace(r"\{n\}", r"[0-9]+(?:[.\-][0-9]+)*");
            Regex::new(&format!(r"^\s*{pattern}\s*")).expect("escaped caption label")
        };
        Self {
            figure: label(PaperCaptionRole::Figure, "<Fig. {n}>"),
            table: label(PaperCaptionRole::Table, "<Table {n}>"),
        }
    }
}

fn collect_captions(
    paragraph: &Paragraph,
    layout: CaptionEnglishLayout,
    labels: &CaptionLabels,
    language: Option<&str>,
    captions: &mut Vec<PaperCaption>,
    lookup: &mut Lookup,
) {
    for control in &paragraph.controls {
        let (kind, caption) = match control {
            Control::Table(table) => {
                for cell in &table.cells {
                    for nested in &cell.paragraphs {
                        collect_captions(nested, layout, labels, language, captions, lookup);
                    }
                }
                ("table", table.caption.as_ref())
            }
            Control::Picture(picture) => ("figure", picture.caption.as_ref()),
            _ => continue,
        };
        if let Some(caption) = caption {
            let (label, role) = if kind == "table" {
                (&labels.table, CaptionKind::Table)
            } else {
                (&labels.figure, CaptionKind::Figure)
            };
            captions.push(PaperCaption {
                text: caption_text(caption, layout, label, language, role, lookup),
                kind: Some(kind),
                placement: Some(side_name(caption.side)),
            });
        }
    }
}

/// The text the caption-language rule judges, matching the Markdown rule: the
/// English caption alone when the profile asks for English and one was written
/// (the next line or the recorded translation, inferring a balanced suffix only without a match),
/// otherwise the caption text without its label.
fn caption_text(
    caption: &Caption,
    layout: CaptionEnglishLayout,
    label: &Regex,
    language: Option<&str>,
    kind: CaptionKind,
    lookup: &mut Lookup,
) -> String {
    let mut lines = caption.paragraphs.iter().map(caption_paragraph_text);
    let printed = lines.next().unwrap_or_default();
    let first = label.replace(printed.trim(), "").into_owned();
    let (main, english) = match layout {
        CaptionEnglishLayout::NextLine => {
            let rest = lines
                .map(|line| line.trim().to_owned())
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            (first, (!rest.is_empty()).then_some(rest))
        }
        CaptionEnglishLayout::SameLineBrackets => match lookup.get(kind, &printed) {
            Some(None) => (first, None),
            Some(Some(english)) => {
                let main = first
                    .strip_suffix(&format!("[{english}]"))
                    .unwrap_or(&first);
                (main.to_owned(), Some(english.clone()))
            }
            None => match trailing_bracket_group(&first) {
                Some((main, english)) => {
                    lookup.inferred += 1;
                    (main.to_owned(), Some(english.to_owned()))
                }
                None => (first, None),
            },
        },
    };
    match english.filter(|english| !english.trim().is_empty()) {
        Some(english) if language == Some("english") => english.trim().to_owned(),
        _ => main.trim().to_owned(),
    }
}

/// Split the final balanced square-bracket group when it follows a space or starts the text.
/// Unbalanced brackets have no suffix interpretation, so the caller judges the full caption.
fn trailing_bracket_group(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_end();
    if !text.ends_with(']') {
        return None;
    }

    let mut balance = 0usize;
    for character in text.chars() {
        match character {
            '[' => balance += 1,
            ']' => {
                balance = balance.checked_sub(1)?;
            }
            _ => {}
        }
    }
    if balance != 0 {
        return None;
    }

    let mut depth = 0usize;
    let mut opening = None;
    for (index, character) in text.char_indices().rev() {
        match character {
            ']' => depth += 1,
            '[' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    opening = Some(index);
                    break;
                }
            }
            _ => {}
        }
    }
    let opening = opening?;
    let prefix = &text[..opening];
    if !prefix.is_empty() && !prefix.chars().next_back().is_some_and(char::is_whitespace) {
        return None;
    }
    Some((prefix.trim_end(), &text[opening + 1..text.len() - 1]))
}

fn side_name(side: CaptionSide) -> &'static str {
    match side {
        CaptionSide::Top => "top",
        CaptionSide::Bottom => "bottom",
        CaptionSide::Left => "left",
        CaptionSide::Right => "right",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hwp_model::HwpChar;

    #[test]
    fn reference_heading_numbers_with_dots_and_hyphens_are_stripped() {
        for heading in [
            "References",
            "5. References",
            "5.1 References",
            "2-1 References",
            "Ⅴ. 참고문헌",
            "2-1-3 참고문헌",
        ] {
            assert!(is_reference_heading(heading), "{heading}");
        }
        assert!(!is_reference_heading("2-1 Results"));
    }

    fn set_text(paragraph: &mut Paragraph, text: &str) {
        paragraph.chars = text
            .chars()
            .map(HwpChar::Text)
            .chain(std::iter::once(HwpChar::CharCtrl(13)))
            .collect();
    }

    fn role_map(pairs: &[(PaperRole, usize, &str)]) -> hwp_cli::paper_map::PaperMap {
        let mut roles = BTreeMap::new();
        for &(role, id, name) in pairs {
            roles.insert(
                role,
                hwp_cli::paper_map::RoleProposal {
                    style: hwp_cli::paper_map::PaperStyle {
                        id,
                        name: name.to_owned(),
                        english_name: name.to_owned(),
                        kind: hwp_cli::paper_map::StyleKind::Paragraph,
                        body_paragraphs: 1,
                    },
                    confidence: hwp_cli::paper_map::Confidence::High,
                    evidence: hwp_cli::paper_map::NameEvidence::Reviewed,
                },
            );
        }
        hwp_cli::paper_map::PaperMap {
            contract: hwp_cli::paper_map::PaperMapContract::V1,
            template_sha256: String::new(),
            roles,
            missing: Vec::new(),
            unmapped: Vec::new(),
            sections: Vec::new(),
            sample_body: None,
            header_footer_slots: Vec::new(),
            summary: hwp_model::Metadata::default(),
            caption_label: BTreeMap::new(),
            caption_placement: BTreeMap::new(),
            caption_en_layout: hwp_cli::paper_map::CaptionEnglishLayout::default(),
            number_by_section: false,
            native_caption_numbers: false,
        }
    }

    /// A document with a distinct style per role, each named by its role. The
    /// first paragraph carries the heading style, the second the body style,
    /// so a test can move one role onto another's style by editing the map.
    fn doc_with_distinct_styles() -> (Document, usize, usize) {
        let mut doc = hwp_convert::from_markdown("References\n\nShared source (Kim, 2025).\n");
        let body_id = usize::from(doc.sections[0].paragraphs[1].style.0);
        let heading_id = 1;
        doc.header.styles[body_id].name = "본문".to_owned();
        doc.sections[0].paragraphs[0].style = hwp_model::StyleId(heading_id as u16);
        (doc, heading_id, body_id)
    }

    fn refuse(doc: &Document, pairs: &[(PaperRole, usize, &str)], expect: &[&str]) {
        let map = role_map(pairs);
        let err = reject_shared_distinguishing_roles(doc, &map, std::path::Path::new("map.json"))
            .expect_err("a distinguishing role sharing a style must be refused");
        let message = err.to_string();
        for needle in expect {
            assert!(
                message.contains(needle),
                "refusal must name {needle:?}: {message}"
            );
        }
        assert!(
            message.contains("map.json"),
            "refusal must name the map path: {message}"
        );
    }

    #[test]
    fn front_matter_role_sharing_a_style_is_refused() {
        let (doc, heading_id, body_id) = doc_with_distinct_styles();
        // Abstract on the body style, with a separate heading style.
        refuse(
            &doc,
            &[
                (PaperRole::Abstract, body_id, "본문"),
                (PaperRole::Body, body_id, "본문"),
                (
                    PaperRole::ReferenceHeading,
                    heading_id,
                    &doc.header.styles[heading_id].name.clone(),
                ),
            ],
            &["abstract", "body"],
        );
    }

    #[test]
    fn heading_role_sharing_a_style_is_refused() {
        let (doc, _heading_id, body_id) = doc_with_distinct_styles();
        // Heading1 on the body style: the heading and body paragraphs become
        // indistinguishable to a style-only read.
        refuse(
            &doc,
            &[
                (PaperRole::Heading1, body_id, "본문"),
                (PaperRole::Body, body_id, "본문"),
            ],
            &["heading1", "body"],
        );
    }

    #[test]
    fn reference_heading_sharing_the_body_style_is_refused() {
        let (doc, _heading_id, body_id) = doc_with_distinct_styles();
        refuse(
            &doc,
            &[
                (PaperRole::ReferenceHeading, body_id, "본문"),
                (PaperRole::Body, body_id, "본문"),
            ],
            &["reference_heading", "body"],
        );
    }

    #[test]
    fn sharing_among_unread_roles_is_accepted() {
        let (doc, _heading_id, body_id) = doc_with_distinct_styles();
        // CaptionFigure and TableText are never read by the lint; sharing
        // their style with each other or with the body must not be refused.
        let map = role_map(&[
            (PaperRole::CaptionFigure, body_id, "본문"),
            (PaperRole::TableText, body_id, "본문"),
            (PaperRole::Body, body_id, "본문"),
        ]);
        reject_shared_distinguishing_roles(&doc, &map, std::path::Path::new("map.json"))
            .expect("sharing among roles the lint does not read must be accepted");
    }

    #[test]
    fn identifying_role_sharing_with_non_identifying_role_is_refused() {
        let (doc, _heading_id, body_id) = doc_with_distinct_styles();
        // Affiliation on the body style: under the blind-review rule every
        // body paragraph would count as identifying.
        let map = role_map(&[
            (PaperRole::Affiliation, body_id, "본문"),
            (PaperRole::Body, body_id, "본문"),
        ]);
        let err = reject_shared_identifying_roles(&doc, &map, std::path::Path::new("map.json"))
            .expect_err("affiliation sharing the body style must be refused");
        let message = err.to_string();
        assert!(
            message.contains("affiliation") && message.contains("body"),
            "refusal must name both roles: {message}"
        );
        assert!(
            message.contains("map.json"),
            "refusal must name the map path: {message}"
        );
        assert!(
            message.contains("blind-review"),
            "refusal must name the blind-review rule as the cause: {message}"
        );
        assert!(
            message.contains("paper anonymize -o"),
            "refusal must name `paper anonymize -o` as the next step: {message}"
        );
        // The steps come in order: fix the corrected map, rebuild, lint the new
        // output, and only then anonymize with the corrected map on the rebuilt
        // file. Offering `paper anonymize -o` on the refused map first would
        // delete every paragraph of the shared style, body text included.
        let fix = message
            .find("각 역할에 다른 문단 스타일")
            .expect("refusal must name giving each role its own paragraph style");
        let rebuild = message
            .find("`paper build`로 다시 빌드")
            .expect("refusal must name rebuilding with `paper build`");
        let relint = message
            .find("새 출력으로 린트를 다시 실행")
            .expect("refusal must name linting the new output again");
        let anonymize = message
            .find("`paper anonymize -o`")
            .expect("refusal must name `paper anonymize -o`");
        let corrected = message[anonymize..]
            .find("수정된 맵")
            .expect("refusal must name the corrected map for the anonymize step");
        assert!(
            fix < rebuild && rebuild < relint && relint < anonymize,
            "steps must run in order: fix map, rebuild, lint, anonymize: {message}"
        );
        assert!(
            message[anonymize + corrected..].contains("새로 빌드한 파일"),
            "anonymize must run on the rebuilt file: {message}"
        );
    }

    #[test]
    fn identifying_roles_sharing_among_themselves_are_accepted() {
        let (doc, _heading_id, body_id) = doc_with_distinct_styles();
        // Affiliation and affiliation_en are both identifying; sharing
        // between them does not implicate any non-identifying paragraph.
        let map = role_map(&[
            (PaperRole::Affiliation, body_id, "본문"),
            (PaperRole::AffiliationEn, body_id, "본문"),
        ]);
        reject_shared_identifying_roles(&doc, &map, std::path::Path::new("map.json"))
            .expect("sharing among identifying roles must be accepted");
    }

    #[test]
    fn trailing_bracket_group_requires_balanced_suffix() {
        assert_eq!(
            trailing_bracket_group("Caption [Korean [English]]"),
            Some(("Caption", "Korean [English]"))
        );
        assert_eq!(
            trailing_bracket_group("[Korean [English]]"),
            Some(("", "Korean [English]"))
        );
        assert_eq!(trailing_bracket_group("Caption [English"), None);
        assert_eq!(trailing_bracket_group("Caption English]"), None);
        assert_eq!(trailing_bracket_group("Caption [English]]"), None);
    }

    #[test]
    fn reference_role_entries_are_scoped_to_the_mapped_bibliography() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/samples/journal-template.hwp");
        let mut doc = crate::commands::cat::load_document(&path).unwrap();
        let map = hwp_cli::paper_map::inspect(&doc, String::new());
        let style =
            |role: PaperRole| hwp_model::StyleId(u16::try_from(map.roles[&role].style.id).unwrap());
        let paragraphs = &doc.sections[0].paragraphs;
        let in_list = paragraphs
            .iter()
            .filter(|paragraph| paragraph.style == style(PaperRole::Reference))
            .count();
        assert!(in_list > 0, "the sample template has a reference list");
        let before = material_from_document(&doc, &map, None, &mut Lookup::default());

        // Add an authored References section in the sample body. Both this
        // paragraph and the mapped Reference-role list must be inspected.
        let body_start = map.sample_body.as_ref().unwrap().start;
        let mut authored_heading = paragraphs[body_start].clone();
        authored_heading.style = style(PaperRole::Heading1);
        set_text(&mut authored_heading, "References");
        let mut authored_entry = paragraphs[body_start].clone();
        authored_entry.style = style(PaperRole::Body);
        set_text(
            &mut authored_entry,
            "[1] Authored source (Kim, Data research), 2025. 10.1234/authored",
        );
        doc.sections[0]
            .paragraphs
            .splice(body_start..body_start, [authored_heading, authored_entry]);

        // A Reference-styled paragraph in the body, away from the bibliography.
        let mut stray = doc.sections[0].paragraphs[body_start + 2].clone();
        stray.style = style(PaperRole::Reference);
        set_text(&mut stray, "A stray paragraph in the reference style.");
        let at = body_start + 3;
        doc.sections[0].paragraphs.insert(at, stray);

        let material = material_from_document(&doc, &map, None, &mut Lookup::default());
        assert!(
            material.references.len() > before.references.len(),
            "the authored entry and Reference-role list both count"
        );
        assert!(
            material
                .references
                .iter()
                .any(|entry| entry.text.contains("Authored source"))
        );
        assert!(
            material
                .references
                .iter()
                .all(|entry| !entry.text.contains("stray paragraph"))
        );
    }

    #[test]
    fn blank_paragraph_closes_the_reference_role_range() {
        let mut doc = hwp_convert::from_markdown(
            "References\n\nFirst reference\n\nStray reference after blank\n",
        );
        let mut blank = doc.sections[0].paragraphs[1].clone();
        set_text(&mut blank, "");
        doc.sections[0].paragraphs.insert(2, blank);

        let references = reference_entries_from_document(
            &doc,
            |paragraph| match paragraph.own_text().trim() {
                "References" => Some(PaperRole::ReferenceHeading),
                "First reference" | "Stray reference after blank" => Some(PaperRole::Reference),
                _ => None,
            },
            |_, _| None,
            |_, _| false,
            |_, role| role == Some(PaperRole::Reference),
        );

        assert_eq!(
            references
                .iter()
                .map(|reference| reference.text.as_str())
                .collect::<Vec<_>>(),
            ["First reference"],
            "a blank paragraph must close the mapped Reference-role range"
        );
    }

    fn doc_with_two_sections() -> hwp_model::Document {
        let mut first = hwp_convert::from_markdown("References\n\nFirst reference\n");
        first.sections.truncate(1);
        let mut second =
            hwp_convert::from_markdown("Second section body one\n\nSecond section body two\n");
        let mut doc = first;
        doc.sections.push(hwp_model::Section {
            paragraphs: std::mem::take(&mut second.sections[0].paragraphs),
            extras: Vec::new(),
        });
        doc
    }

    fn role_by_text(paragraph: &hwp_model::Paragraph) -> Option<PaperRole> {
        match paragraph.own_text().trim() {
            "References" => Some(PaperRole::ReferenceHeading),
            "First reference" => Some(PaperRole::Reference),
            "Second section body one" | "Second section body two" => Some(PaperRole::Body),
            _ => None,
        }
    }

    fn walk_references(doc: &hwp_model::Document) -> Vec<PaperReference> {
        reference_entries_from_document(
            doc,
            role_by_text,
            |paragraph, _| {
                if paragraph.own_text().trim() == "References" {
                    Some(1)
                } else {
                    None
                }
            },
            |_, role| role == Some(PaperRole::Body),
            |_, role| role == Some(PaperRole::Reference),
        )
    }

    #[test]
    fn a_section_boundary_resets_the_reference_walk() {
        let doc = doc_with_two_sections();
        let references = walk_references(&doc);
        assert_eq!(
            references
                .iter()
                .map(|reference| reference.text.as_str())
                .collect::<Vec<_>>(),
            ["First reference"],
            "Body-role paragraphs in a later section must not count as references"
        );
    }

    #[test]
    fn a_section_boundary_resets_the_bibliography_range() {
        // Section one ends inside a ReferenceHeading/Reference range (no
        // closing heading or blank). Section two opens with a Reference-role
        // paragraph; with `in_bibliography` reset per section it must not be
        // counted, even though nothing in section one closed the range.
        let mut first = hwp_convert::from_markdown("References\n\nFirst reference\n");
        first.sections.truncate(1);
        let mut second = hwp_convert::from_markdown("Second section reference\n\nBody\n");
        let mut doc = first;
        doc.sections.push(hwp_model::Section {
            paragraphs: std::mem::take(&mut second.sections[0].paragraphs),
            extras: Vec::new(),
        });
        let references = reference_entries_from_document(
            &doc,
            |paragraph| match paragraph.own_text().trim() {
                "References" => Some(PaperRole::ReferenceHeading),
                "First reference" | "Second section reference" => Some(PaperRole::Reference),
                _ => None,
            },
            |_, _| None,
            |_, _| false,
            |_, role| role == Some(PaperRole::Reference),
        );
        assert_eq!(
            references
                .iter()
                .map(|reference| reference.text.as_str())
                .collect::<Vec<_>>(),
            ["First reference"],
            "a Reference-role paragraph opening a later section must not inherit the bibliography range"
        );
    }

    #[test]
    fn a_bibliography_inside_one_section_keeps_its_entries() {
        let doc = hwp_convert::from_markdown("References\n\nFirst reference\n");
        let references = walk_references(&doc);
        assert_eq!(references.len(), 1, "one entry in the only section");
        assert_eq!(references[0].text, "First reference");
    }
}
