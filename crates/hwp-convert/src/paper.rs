//! Parse the front matter of a Markdown manuscript independently of its template.

use std::collections::BTreeMap;

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaperFrontMatter {
    pub title: String,
    pub title_en: Option<String>,
    #[serde(default)]
    pub authors: Vec<PaperAuthor>,
    pub r#abstract: Option<String>,
    pub abstract_en: Option<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub keywords_en: Vec<String>,
    pub acknowledgement: Option<String>,
    #[serde(default)]
    pub bio: BTreeMap<String, String>,
    /// Structured references are preserved for consumers that lint or format
    /// bibliography data; the body importer does not render them by itself.
    pub references: Option<serde_yaml::Value>,
    pub header: Option<PaperHeader>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaperAuthor {
    pub name: String,
    pub name_en: Option<String>,
    pub affiliation: Option<String>,
    pub affiliation_en: Option<String>,
    pub email: Option<String>,
    pub orcid: Option<String>,
    #[serde(default)]
    pub corresponding: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaperHeader {
    pub volume: Option<String>,
    pub number: Option<String>,
    pub pages: Option<String>,
    pub doi: Option<String>,
}

#[derive(Debug)]
pub enum PaperFrontMatterError {
    MissingDelimiters,
    InvalidYaml(serde_yaml::Error),
    EmptyTitle,
    EmptyAuthorName,
}

impl std::fmt::Display for PaperFrontMatterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingDelimiters => f.write_str("Expected YAML front matter between --- lines"),
            Self::InvalidYaml(error) => write!(f, "{error}"),
            Self::EmptyTitle => f.write_str("title must not be blank"),
            Self::EmptyAuthorName => f.write_str("authors entries must have a nonblank name"),
        }
    }
}

impl std::error::Error for PaperFrontMatterError {}

/// Return the YAML front matter and the unmodified Markdown after its closing delimiter.
pub fn split_front_matter(markdown: &str) -> Option<(&str, &str)> {
    let body = markdown.strip_prefix('\u{feff}').unwrap_or(markdown);
    let rest = body
        .strip_prefix("---\n")
        .or_else(|| body.strip_prefix("---\r\n"))?;
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed == "---" || trimmed == "..." {
            return Some((&rest[..offset], &rest[offset + line.len()..]));
        }
        offset += line.len();
    }
    None
}

/// Parse the front matter and return the unmodified Markdown following its closing delimiter.
pub fn parse_manuscript(markdown: &str) -> Result<(PaperFrontMatter, &str), PaperFrontMatterError> {
    let (yaml, body) =
        split_front_matter(markdown).ok_or(PaperFrontMatterError::MissingDelimiters)?;
    let front: PaperFrontMatter =
        serde_yaml::from_str(yaml).map_err(PaperFrontMatterError::InvalidYaml)?;
    if front.title.trim().is_empty() {
        return Err(PaperFrontMatterError::EmptyTitle);
    }
    if front
        .authors
        .iter()
        .any(|author| author.name.trim().is_empty())
    {
        return Err(PaperFrontMatterError::EmptyAuthorName);
    }
    Ok((front, body))
}

/// Whether a Markdown image has the paper builder's full-width suffix.
pub fn requests_full_width_image(markdown: &str) -> bool {
    use pulldown_cmark::{Event, Options, Parser, TagEnd};

    Parser::new_ext(markdown, Options::ENABLE_FOOTNOTES)
        .into_offset_iter()
        .any(|(event, span)| {
            matches!(event, Event::End(TagEnd::Image))
                && markdown[span.end..].starts_with("{width=full}")
        })
}

/// A grafted manuscript and the importer palette entry used for its hyperlink text.
pub struct ImportedPaperBody {
    pub document: hwp_model::Document,
    pub paragraph_count: usize,
    pub hyperlink: Option<ImportedHyperlink>,
}

pub struct ImportedHyperlink {
    pub shape: hwp_model::CharShapeId,
    pub text_color: u32,
}

/// Replace the sample body with a Markdown importer fragment while preserving the template's
/// section, document metadata and layout setup at the opening paragraph.
pub fn replace_imported_body(
    template: &hwp_model::Document,
    section: usize,
    range: std::ops::Range<usize>,
    body: hwp_model::Document,
) -> Result<ImportedPaperBody, String> {
    use crate::document_merge::{MergeLoss, merge_documents};

    let samples = template
        .sections
        .get(section)
        .and_then(|section| section.paragraphs.get(range.clone()))
        .filter(|samples| !samples.is_empty())
        .ok_or_else(|| {
            "교체할 본문 범위가 올바르지 않습니다. 양식으로 ahwp paper inspect를 다시 실행하세요"
                .to_owned()
        })?;
    if samples[1..]
        .iter()
        .any(|p| p.controls.iter().any(is_layout_control))
    {
        return Err("예시 본문 중간에 구역 또는 단 설정이 있습니다. 배치 설정을 본문 시작으로 옮긴 양식을 저장하고 맵을 다시 만드세요".to_owned());
    }

    let hyperlink_index = usize::from(crate::from_markdown::shapes::HYPERLINK);
    let hyperlink_color = body
        .header
        .char_shapes
        .get(hyperlink_index)
        .map(|shape| shape.text_color);
    let merged = merge_documents(&[template.clone(), body])?;
    // The general graft appends all source shapes; the palette path keeps palette IDs.
    let hyperlink = hyperlink_color.map(|text_color| {
        let index = if merged.general_path_used {
            template.header.char_shapes.len() + hyperlink_index
        } else {
            hyperlink_index
        };
        u16::try_from(index)
            .map(|id| ImportedHyperlink { shape: hwp_model::CharShapeId(id), text_color })
            .map_err(|_| "글자 모양 ID가 한도를 넘었습니다. 양식의 사용하지 않는 스타일을 정리한 뒤 다시 실행하세요".to_owned())
    }).transpose()?;
    if merged.losses.iter().any(|loss| {
        !matches!(
            loss,
            MergeLoss::GsoObjectIdRenumbered { .. } | MergeLoss::MetadataSuperseded { .. }
        )
    }) {
        return Err(
            "본문 리소스를 양식에 복사할 수 없습니다. 원고의 표와 그림을 확인한 뒤 다시 실행하세요"
                .to_owned(),
        );
    }
    let mut output = merged.document;
    let mut blocks: Vec<_> = output
        .sections
        .split_off(template.sections.len())
        .into_iter()
        .flat_map(|section| section.paragraphs)
        .collect();
    let first = blocks.first_mut().ok_or_else(|| {
        "교체할 본문 문단이 없습니다. 원고에 본문을 추가한 뒤 다시 실행하세요".to_owned()
    })?;
    carry_layout_controls(&samples[0], first)?;
    let count = blocks.len();
    let paragraphs = &mut output.sections[section].paragraphs;
    crate::structure::splice_compiled_paragraphs(paragraphs, range, blocks);
    Ok(ImportedPaperBody {
        document: output,
        paragraph_count: count,
        hyperlink,
    })
}

fn is_layout_control(control: &hwp_model::Control) -> bool {
    use hwp_model::Control;
    match control {
        Control::SectionDef(_) => true,
        Control::Generic(g) => matches!(
            &g.ctrl_id,
            b"cold" | b"pgnp" | b"head" | b"foot" | b"pghd" | b"pgct" | b"nwno"
        ),
        _ => false,
    }
}

fn carry_layout_controls(
    anchor: &hwp_model::Paragraph,
    first: &mut hwp_model::Paragraph,
) -> Result<(), String> {
    use hwp_model::HwpChar;
    let (chars, controls): (Vec<_>, Vec<_>) = anchor
        .chars
        .iter()
        .filter_map(|ch| match ch {
            HwpChar::ExtCtrl {
                ctrl_index: Some(i),
                ..
            } => anchor
                .controls
                .get(*i as usize)
                .filter(|control| is_layout_control(control))
                .map(|control| (ch.clone(), control.clone())),
            _ => None,
        })
        .unzip();
    if controls.len()
        != anchor
            .controls
            .iter()
            .filter(|c| is_layout_control(c))
            .count()
    {
        return Err("본문 시작의 구역 및 단 설정을 읽을 수 없습니다. 한컴에서 양식을 다시 저장하고 맵을 다시 만드세요".to_owned());
    }
    let added_width = chars.iter().map(HwpChar::wchar_width).sum::<u32>();
    for (position, _) in &mut first.char_shape_runs {
        if *position != 0 {
            *position += added_width;
        }
    }
    first.chars.splice(0..0, chars);
    first.controls.splice(0..0, controls);
    crate::field::relink_ctrl_index(first);
    first.header.break_type |= anchor.header.break_type;
    first.header.ctrl_mask = 0;
    first.line_segs.clear();
    Ok(())
}

/// Attach a corresponding-author note to the mapped author paragraph.
pub fn append_correspondence_note(paragraph: &mut hwp_model::Paragraph, text: &str) {
    use hwp_model::{HwpChar, Paragraph};
    let mut note = Paragraph {
        chars: text
            .chars()
            .map(HwpChar::Text)
            .chain(std::iter::once(HwpChar::CharCtrl(13)))
            .collect(),
        ..Default::default()
    };
    note.header.chars_flags |= 0x80;
    let (anchor, control) = crate::from_markdown::footnote_anchor(
        "correspondence",
        vec![note],
        paragraph.controls.len() as u32,
    );
    let end = paragraph.chars.len().saturating_sub(usize::from(matches!(
        paragraph.chars.last(),
        Some(HwpChar::CharCtrl(13))
    )));
    paragraph.chars.insert(end, anchor);
    paragraph.controls.push(control);
    crate::field::relink_ctrl_index(paragraph);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_markdown_after_the_front_matter() {
        let (front, body) = parse_manuscript(
            "---\r\ntitle: 논문\r\nauthors: [{name: 저자, corresponding: true}]\r\n---\r\n# 본문\r\n",
        )
        .unwrap();
        assert_eq!(front.title, "논문");
        assert!(front.authors[0].corresponding);
        assert_eq!(body, "# 본문\r\n");
    }

    #[test]
    fn accepts_structured_references_in_manuscript_front_matter() {
        let (front, _) = parse_manuscript(
            "---\ntitle: Paper\nreferences:\n  - language: ko\n    title: 제목\n    title_en: Title\n---\n",
        )
        .unwrap();
        assert!(front.references.is_some());
    }

    #[test]
    fn replaces_the_sample_body_and_retains_the_section_setup() {
        let template = crate::from_markdown("Old heading.\n\nOld body.\n\nKeep this.");
        let setup = template.sections[0].paragraphs[0].controls.clone();
        let fragment = crate::from_markdown::from_markdown_blocks(
            "New heading.\n\nNew body.",
            &Default::default(),
        );
        let imported = replace_imported_body(&template, 0, 0..2, fragment).unwrap();
        assert_eq!(imported.paragraph_count, 2);
        let output = imported.document;
        assert_eq!(output.sections.len(), 1);
        let paragraphs = &output.sections[0].paragraphs;
        assert_eq!(paragraphs[0].controls, setup);
        assert_eq!(paragraphs[0].own_text(), "New heading.");
        assert_eq!(paragraphs[1].own_text(), "New body.");
        assert_eq!(paragraphs[2].own_text(), "Keep this.");
    }

    #[test]
    fn palette_compatible_body_keeps_the_hyperlink_shape_id() {
        let template = crate::from_markdown("Old body.");
        let fragment = crate::from_markdown::from_markdown_blocks(
            "[New link](https://example.invalid/)",
            &Default::default(),
        );
        assert!(crate::merge::palette_compatible(
            &template.header,
            &fragment.header
        ));
        let expected_color = fragment.header.char_shapes[10].text_color;
        let imported = replace_imported_body(&template, 0, 0..1, fragment).unwrap();
        let hyperlink = imported
            .hyperlink
            .expect("the importer has a hyperlink shape");
        assert_eq!(hyperlink.shape, hwp_model::CharShapeId(10));
        assert_eq!(hyperlink.text_color, expected_color);
        assert_eq!(
            imported.document.header.char_shapes[10].text_color,
            expected_color
        );
        assert!(
            imported.document.sections[0].paragraphs[0]
                .char_shape_runs
                .iter()
                .any(|(_, shape)| *shape == hyperlink.shape)
        );
    }

    #[test]
    fn rejects_unknown_and_missing_keys() {
        for yaml in [
            "title_en: Only English",
            "title: Paper\ntitel: Typo",
            "title: Paper\nauthors: [{name: Author, instution: Typo}]",
            "title: Paper\nheader: {issue: Typo}",
            "title: Paper\nauthors: [{email: mail@example.invalid}]",
        ] {
            let error = parse_manuscript(&format!("---\n{yaml}\n---\n")).unwrap_err();
            assert!(
                matches!(error, PaperFrontMatterError::InvalidYaml(_)),
                "{error}"
            );
        }
    }
}
