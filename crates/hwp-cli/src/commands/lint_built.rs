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

use anyhow::Context as _;
use hwp_cli::paper_map::{
    CaptionEnglishLayout, PaperCaptionRole, PaperMap, PaperRole, RoleProposal,
};
use hwp_convert::lint::{
    PaperCaption, PaperLintMaterial, PaperReference, VenueProfile, VenueVariant,
};
use hwp_model::text::{caption_number_text, char_text};
use hwp_model::{Caption, CaptionSide, Control, Document, HwpChar, Paragraph};
use regex::Regex;

pub(crate) fn material_from_built(
    path: &Path,
    map_path: &Path,
    venue: &VenueProfile,
    variant: VenueVariant,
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
    let mut material = material_from_document(&doc, &map, venue.caption_language.as_deref());
    if venue.page_limit.is_some() {
        material.page_count = Some(hwp_render::count_pages(&doc, &Default::default()));
    }
    if venue.blind_review.as_ref().is_some_and(|rule| {
        variant == VenueVariant::Review && rule.required_on.contains(&VenueVariant::Review)
    }) {
        material.blind_review_issue =
            crate::commands::paper_anonymize::lint_blind_review_built(path, &map)?;
    }
    Ok(material)
}

fn material_from_document(
    doc: &Document,
    map: &PaperMap,
    caption_language: Option<&str>,
) -> PaperLintMaterial {
    let roles = resolved_roles(doc, map);
    let roles_of = |paragraph: &Paragraph| -> Vec<PaperRole> {
        roles.get(&paragraph.style.0).cloned().unwrap_or_default()
    };
    let role_of = |paragraph: &Paragraph| roles_of(paragraph).first().copied();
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
        for role in roles_of(paragraph) {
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
            roles_of(paragraph)
                .into_iter()
                .find(|role| {
                    heading_level(*role).is_some()
                        || matches!(role, PaperRole::Reference | PaperRole::ReferenceHeading)
                })
                .or_else(|| role_of(paragraph))
        },
        |_, role| role.and_then(heading_level),
        |paragraph, role| {
            role.is_some_and(|role| matches!(role, PaperRole::Body | PaperRole::BodyFirst))
                || roles_of(paragraph)
                    .iter()
                    .any(|role| matches!(role, PaperRole::Body | PaperRole::BodyFirst))
        },
        |paragraph, role| {
            role == Some(PaperRole::Reference)
                || roles_of(paragraph).contains(&PaperRole::Reference)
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
    let mut reference_level: Option<u8> = None;
    let mut in_bibliography = false;

    for paragraph in doc.sections.iter().flat_map(|section| &section.paragraphs) {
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
    entries
}

/// Map roles whose style is present in this document under the same name.
/// Several roles may share one style id; keep every one so a check is never
/// dropped because a later role overwrote an earlier one.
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
) {
    for control in &paragraph.controls {
        let (kind, caption) = match control {
            Control::Table(table) => {
                for cell in &table.cells {
                    for nested in &cell.paragraphs {
                        collect_captions(nested, layout, labels, language, captions);
                    }
                }
                ("table", table.caption.as_ref())
            }
            Control::Picture(picture) => ("figure", picture.caption.as_ref()),
            _ => continue,
        };
        if let Some(caption) = caption {
            let label = if kind == "table" {
                &labels.table
            } else {
                &labels.figure
            };
            captions.push(PaperCaption {
                text: caption_text(caption, layout, label, language),
                kind: Some(kind),
                placement: Some(side_name(caption.side)),
            });
        }
    }
}

/// The text the caption-language rule judges, matching the Markdown rule: the
/// English caption alone when the profile asks for English and one was written
/// (the next caption line, or the final balanced `[...]` group of a same-line layout);
/// otherwise the caption text without its label.
fn caption_text(
    caption: &Caption,
    layout: CaptionEnglishLayout,
    label: &Regex,
    language: Option<&str>,
) -> String {
    let mut lines = caption.paragraphs.iter().map(caption_paragraph_text);
    let first = lines.next().unwrap_or_default();
    let first = label.replace(first.trim(), "").into_owned();
    let (main, english) = match layout {
        CaptionEnglishLayout::NextLine => {
            let rest = lines
                .map(|line| line.trim().to_owned())
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            (first, (!rest.is_empty()).then_some(rest))
        }
        CaptionEnglishLayout::SameLineBrackets => match trailing_bracket_group(&first) {
            Some((main, english)) => (main.to_owned(), Some(english.to_owned())),
            None => (first, None),
        },
    };
    match english.filter(|english| !english.trim().is_empty()) {
        Some(english) if language == Some("english") => english.trim().to_owned(),
        _ => main.trim().to_owned(),
    }
}

/// Caption text includes an atno number at the character that owns it, while
/// other extended controls keep the same text-only projection as `own_text`.
fn caption_paragraph_text(paragraph: &Paragraph) -> String {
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

    fn shared_style_map(
        doc: &Document,
        heading_id: usize,
        body_id: usize,
        reference_id: usize,
        shared: bool,
    ) -> hwp_cli::paper_map::PaperMap {
        let proposal = |name: &str, id: usize| hwp_cli::paper_map::RoleProposal {
            style: hwp_cli::paper_map::PaperStyle {
                id,
                name: name.to_owned(),
                english_name: name.to_owned(),
                kind: hwp_cli::paper_map::StyleKind::Paragraph,
                body_paragraphs: 1,
            },
            confidence: hwp_cli::paper_map::Confidence::High,
            evidence: hwp_cli::paper_map::NameEvidence::Reviewed,
        };
        let mut roles = BTreeMap::new();
        roles.insert(
            PaperRole::ReferenceHeading,
            proposal(&doc.header.styles[heading_id].name.clone(), heading_id),
        );
        roles.insert(PaperRole::Body, proposal("본문", body_id));
        roles.insert(
            PaperRole::Reference,
            proposal(
                if shared { "본문" } else { "참고문헌" },
                if shared { body_id } else { reference_id },
            ),
        );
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

    /// A map where Reference and Body share one style: the same paragraph
    /// under that style must count as a reference entry in a bibliography and
    /// as a body entry under a References heading, not only as one role.
    #[test]
    fn shared_style_checks_every_role() {
        let mut doc = hwp_convert::from_markdown("References\n\nShared source (Kim, 2025).\n");
        let body_id = usize::from(doc.sections[0].paragraphs[1].style.0);
        let heading_id = 1;
        doc.header.styles[body_id].name = "본문".to_owned();
        doc.sections[0].paragraphs[0].style = hwp_model::StyleId(heading_id as u16);
        let map = shared_style_map(&doc, heading_id, body_id, body_id, true);
        let material = material_from_document(&doc, &map, None);
        assert!(
            material
                .references
                .iter()
                .any(|entry| entry.text.contains("Shared source")),
            "reference role sharing the body style must be checked too"
        );
    }

    #[test]
    fn distinct_styles_still_check_each_role() {
        let mut doc = hwp_convert::from_markdown("References\n\nDistinct source (Kim, 2025).\n");
        let body_id = usize::from(doc.sections[0].paragraphs[1].style.0);
        doc.header.styles[body_id].name = "본문".to_owned();
        let reference_id = doc.header.styles.len();
        let mut reference = doc.sections[0].paragraphs[1].clone();
        reference.style = hwp_model::StyleId(reference_id as u16);
        doc.header.styles.push(hwp_model::Style {
            name: "참고문헌".to_owned(),
            ..Default::default()
        });
        doc.sections[0].paragraphs[1] = reference;
        let heading_id = 1;
        doc.sections[0].paragraphs[0].style = hwp_model::StyleId(heading_id as u16);
        let map = shared_style_map(&doc, heading_id, body_id, reference_id, false);
        let material = material_from_document(&doc, &map, None);
        assert!(
            material
                .references
                .iter()
                .any(|entry| entry.text.contains("Distinct source")),
            "control without a shared style must still find the entry"
        );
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
        let before = material_from_document(&doc, &map, None);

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

        let material = material_from_document(&doc, &map, None);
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
}
