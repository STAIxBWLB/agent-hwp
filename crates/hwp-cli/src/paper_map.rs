//! Reviewable role proposals tied to one exact paper template.

use std::collections::{BTreeMap, BTreeSet};

use crate::template_spec::sha256_hex;
use hwp_model::{
    Caption, CaptionSide as ModelCaptionSide, ColumnDef, Control, Document, HwpChar, Metadata,
    PageDef, Paragraph, Style,
};
use serde::{Deserialize, Serialize};

macro_rules! paper_roles {
    ($($role:ident => [$($alias:literal),+]),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum PaperRole { $($role),+ }

        impl PaperRole {
            pub const ALL: &'static [Self] = &[$(Self::$role),+];

            fn from_name(name: &str) -> Option<Self> {
                match name {
                    $($($alias)|+ => Some(Self::$role),)+
                    _ => None,
                }
            }

            fn in_body(self) -> bool {
                matches!(
                    self,
                    Self::Heading1 | Self::Heading2 | Self::Heading3 | Self::Heading4
                        | Self::Body | Self::BodyFirst | Self::CaptionFigure | Self::CaptionTable
                        | Self::CaptionEquation | Self::TableText | Self::Equation
                )
            }
        }
    };
}

// Match complete normalized labels. Generic styles such as Normal or 바탕글 carry
// no journal role by themselves, even when used throughout the sample.
paper_roles! {
    Title => ["title", "koreantitle", "제목", "논문제목", "국문제목", "한글제목", "국문논제"],
    TitleEn => ["titleen", "englishtitle", "영문제목", "영어제목", "영문논제"],
    Author => ["author", "authors", "저자", "저자명", "국문저자", "국문저자명"],
    AuthorEn => ["authoren", "englishauthor", "englishauthors", "영문저자", "영문저자명"],
    Affiliation => ["affiliation", "affiliations", "소속", "저자소속", "국문소속"],
    AffiliationEn => ["affiliationen", "englishaffiliation", "영문소속"],
    AbstractHeading => ["abstractheading", "abstracttitle", "초록제목", "요약제목"],
    Abstract => ["abstract", "koreanabstract", "초록", "국문초록", "요약", "국문요약", "요약본문"],
    AbstractEn => ["abstracten", "englishabstract", "영문초록", "영문요약"],
    Keywords => ["keywords", "koreankeywords", "키워드", "주제어", "국문주제어", "핵심어"],
    KeywordsEn => ["keywordsen", "englishkeywords", "영문키워드", "영문주제어", "영문핵심어"],
    Heading1 => ["heading1", "sectionheading", "제목1", "대제목"],
    Heading2 => ["heading2", "subsectionheading", "제목2", "중제목"],
    Heading3 => ["heading3", "제목3", "소제목"],
    Heading4 => ["heading4", "제목4"],
    Body => ["body", "bodytext", "본문"],
    BodyFirst => ["bodyfirst", "firstbodyparagraph", "본문첫문단", "첫문단"],
    CaptionFigure => ["captionfigure", "figurecaption", "그림설명", "그림캡션", "그림제목"],
    CaptionTable => ["captiontable", "tablecaption", "표설명", "표캡션", "표제목"],
    CaptionEquation => ["captionequation", "equationcaption", "수식설명", "수식캡션", "수식제목"],
    TableText => ["tabletext", "tableinner", "tableinnertext", "표내용", "표본문", "표안"],
    Equation => ["equation", "수식"],
    Footnote => ["footnote", "각주"],
    Acknowledgement => ["acknowledgement", "acknowledgment", "acknowledgements", "acknowledgments", "감사의글", "사사"],
    ReferenceHeading => ["referenceheading", "referencesheading", "참고문헌제목"],
    Reference => ["reference", "references", "bibliography", "참고문헌", "참고문헌항목", "참고문헌내용"],
    AppendixHeading => ["appendixheading", "appendixtitle", "부록제목"],
    BioHeading => ["bioheading", "biographyheading", "저자소개제목", "저자약력제목"],
    Bio => ["bio", "authorbio", "biography", "저자소개", "저자약력", "약력본문"],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    High,
    Low,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NameEvidence {
    Name,
    EnglishName,
    NumberedName,
    NumberedEnglishName,
    Reviewed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StyleKind {
    Paragraph,
    Character,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaperStyle {
    /// Zero-based DocInfo style index.
    pub id: usize,
    pub name: String,
    pub english_name: String,
    pub kind: StyleKind,
    /// Sample occurrences in top-level and nested paragraphs.
    pub body_paragraphs: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleProposal {
    pub style: PaperStyle,
    pub confidence: Confidence,
    pub evidence: NameEvidence,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BodyRange {
    pub section: usize,
    pub start: usize,
    pub end_exclusive: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaperColumns {
    pub paragraph: usize,
    pub control: usize,
    pub definition: ColumnDef,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaperSection {
    pub section: usize,
    pub page: Option<PageDef>,
    pub columns: Vec<PaperColumns>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FurnitureKind {
    Header,
    Footer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FurnitureSlot {
    pub section: usize,
    pub paragraph: usize,
    pub control: usize,
    pub kind: FurnitureKind,
    pub name: String,
    pub occurrences: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaperMapContract {
    #[serde(rename = "paper-map-v1")]
    V1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaperCaptionRole {
    Figure,
    Table,
    Equation,
    Section,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaperCaptionPlacementRole {
    Figure,
    Table,
}

impl PaperCaptionRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Figure => "figure",
            Self::Table => "table",
            Self::Equation => "equation",
            Self::Section => "section",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptionEnglishLayout {
    SameLineBrackets,
    #[default]
    NextLine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaperCaptionSide {
    Left,
    Right,
    Top,
    Bottom,
}

impl PaperCaptionSide {
    pub const fn from_model(side: ModelCaptionSide) -> Self {
        match side {
            ModelCaptionSide::Left => Self::Left,
            ModelCaptionSide::Right => Self::Right,
            ModelCaptionSide::Top => Self::Top,
            ModelCaptionSide::Bottom => Self::Bottom,
        }
    }

    pub const fn model(self) -> ModelCaptionSide {
        match self {
            Self::Left => ModelCaptionSide::Left,
            Self::Right => ModelCaptionSide::Right,
            Self::Top => ModelCaptionSide::Top,
            Self::Bottom => ModelCaptionSide::Bottom,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaperMap {
    pub contract: PaperMapContract,
    pub template_sha256: String,
    pub roles: BTreeMap<PaperRole, RoleProposal>,
    pub missing: Vec<PaperRole>,
    pub unmapped: Vec<PaperStyle>,
    pub sections: Vec<PaperSection>,
    pub sample_body: Option<BodyRange>,
    pub header_footer_slots: Vec<FurnitureSlot>,
    pub summary: Metadata,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub caption_label: BTreeMap<PaperCaptionRole, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub caption_placement: BTreeMap<PaperCaptionPlacementRole, PaperCaptionSide>,
    #[serde(default)]
    pub caption_en_layout: CaptionEnglishLayout,
    #[serde(default)]
    pub number_by_section: bool,
    #[serde(default)]
    pub native_caption_numbers: bool,
}

impl PaperMap {
    /// P2 must call this before applying a reviewed map to a template snapshot.
    pub fn verify_template(&self, template: &[u8]) -> anyhow::Result<()> {
        let actual = sha256_hex(template);
        if actual != self.template_sha256 {
            anyhow::bail!(
                "논문 양식의 SHA-256이 맵과 다릅니다 (맵: {}, 양식: {}). 현재 양식으로 ahwp paper inspect를 다시 실행하세요",
                self.template_sha256,
                actual
            );
        }
        Ok(())
    }
}

fn count_sample_styles(paragraphs: &[Paragraph], usage: &mut [usize]) {
    for para in paragraphs {
        if let Some(count) = usage.get_mut(para.style.0 as usize) {
            *count += 1;
        }
        for control in &para.controls {
            let caption = match control {
                Control::Table(table) => {
                    for cell in &table.cells {
                        count_sample_styles(&cell.paragraphs, usage);
                    }
                    table.caption.as_ref()
                }
                Control::Picture(picture) => picture.caption.as_ref(),
                Control::Generic(generic) => {
                    for list in &generic.paragraph_lists {
                        count_sample_styles(&list.paragraphs, usage);
                    }
                    generic.caption.as_ref()
                }
                _ => None,
            };
            if let Some(caption) = caption {
                count_sample_styles(&caption.paragraphs, usage);
            }
        }
    }
}

pub fn inspect(doc: &Document, template_sha256: String) -> PaperMap {
    let mut usage = vec![0usize; doc.header.styles.len()];
    for section in &doc.sections {
        count_sample_styles(&section.paragraphs, &mut usage);
    }
    let mut candidates: BTreeMap<PaperRole, Vec<RoleProposal>> = BTreeMap::new();
    let styles: Vec<_> = doc
        .header
        .styles
        .iter()
        .enumerate()
        .map(|(id, style)| {
            let kind = match (style.kind_unknown, style.attr & 7) {
                (false, 0) => StyleKind::Paragraph,
                (false, 1) => StyleKind::Character,
                _ => StyleKind::Unknown,
            };
            let info = PaperStyle {
                id,
                name: style.name.clone(),
                english_name: style.english_name.clone(),
                kind,
                body_paragraphs: usage[id],
            };
            if kind == StyleKind::Paragraph
                && let Some((role, confidence, evidence)) = identify(style)
            {
                let builtin = match evidence {
                    NameEvidence::Name => {
                        matches!(style.name.trim(), "본문" | "각주" | "Body" | "Footnote")
                    }
                    NameEvidence::EnglishName => {
                        matches!(style.english_name.trim(), "Body" | "Footnote")
                    }
                    NameEvidence::NumberedName
                    | NameEvidence::NumberedEnglishName
                    | NameEvidence::Reviewed => false,
                };
                candidates.entry(role).or_default().push(RoleProposal {
                    style: info.clone(),
                    confidence: if info.body_paragraphs == 0 && builtin {
                        Confidence::Low
                    } else {
                        confidence
                    },
                    evidence,
                });
            }
            info
        })
        .collect();
    let roles: BTreeMap<_, _> = candidates
        .into_iter()
        .filter_map(|(role, mut matches)| {
            // Prefer exact labels to weaker matches. Sample usage only
            // breaks a High-confidence tie when exactly one is used.
            if matches
                .iter()
                .any(|candidate| candidate.confidence == Confidence::High)
            {
                matches.retain(|candidate| candidate.confidence == Confidence::High);
                if matches.len() > 1 {
                    matches.retain(|candidate| candidate.style.body_paragraphs > 0);
                }
            }
            (matches.len() == 1).then(|| (role, matches.remove(0)))
        })
        .collect();
    let mapped: BTreeSet<_> = roles.values().map(|proposal| proposal.style.id).collect();
    let missing = PaperRole::ALL
        .iter()
        .copied()
        .filter(|role| !roles.contains_key(role))
        .collect();
    let unmapped = styles
        .into_iter()
        .filter(|style| !mapped.contains(&style.id))
        .collect();
    let sample_body = find_body(doc, &roles);
    let (sections, header_footer_slots) = inspect_sections(doc);
    let caption_label = default_caption_labels(doc, &roles);
    let caption_placement = default_caption_placements(doc, &roles);
    PaperMap {
        contract: PaperMapContract::V1,
        template_sha256,
        roles,
        missing,
        unmapped,
        sections,
        sample_body,
        header_footer_slots,
        summary: doc.metadata.clone(),
        caption_label,
        caption_placement,
        caption_en_layout: CaptionEnglishLayout::NextLine,
        number_by_section: false,
        native_caption_numbers: false,
    }
}

fn default_caption_labels(
    document: &Document,
    roles: &BTreeMap<PaperRole, RoleProposal>,
) -> BTreeMap<PaperCaptionRole, String> {
    let mut labels = BTreeMap::new();
    for (caption_role, paper_role, fallback) in [
        (
            PaperCaptionRole::Figure,
            PaperRole::CaptionFigure,
            "<Fig. {n}>",
        ),
        (
            PaperCaptionRole::Table,
            PaperRole::CaptionTable,
            "<Table {n}>",
        ),
        (
            PaperCaptionRole::Equation,
            PaperRole::CaptionEquation,
            "({n})",
        ),
    ] {
        let sample = roles
            .get(&paper_role)
            .and_then(|proposal| sample_text_for_style(document, proposal.style.id));
        let label = sample
            .as_deref()
            .and_then(label_template_from_sample)
            .unwrap_or_else(|| fallback.to_owned());
        labels.insert(caption_role, label);
    }
    labels.insert(PaperCaptionRole::Section, "{n}".to_owned());
    labels
}

fn default_caption_placements(
    document: &Document,
    roles: &BTreeMap<PaperRole, RoleProposal>,
) -> BTreeMap<PaperCaptionPlacementRole, PaperCaptionSide> {
    let figure = roles
        .get(&PaperRole::CaptionFigure)
        .and_then(|proposal| caption_side_for_style(document, proposal.style.id))
        .map(PaperCaptionSide::from_model)
        .unwrap_or(PaperCaptionSide::Bottom);
    let table = roles
        .get(&PaperRole::CaptionTable)
        .and_then(|proposal| caption_side_for_style(document, proposal.style.id))
        .map(PaperCaptionSide::from_model)
        .unwrap_or(PaperCaptionSide::Top);
    BTreeMap::from([
        (PaperCaptionPlacementRole::Figure, figure),
        (PaperCaptionPlacementRole::Table, table),
    ])
}

fn caption_side_for_style(document: &Document, style_id: usize) -> Option<ModelCaptionSide> {
    fn matching_caption_side(
        caption: Option<&Caption>,
        style_id: usize,
    ) -> Option<ModelCaptionSide> {
        caption
            .filter(|caption| {
                caption
                    .paragraphs
                    .iter()
                    .any(|paragraph| paragraph.style.0 as usize == style_id)
            })
            .map(|caption| caption.side)
    }

    fn paragraph_side(paragraph: &Paragraph, style_id: usize) -> Option<ModelCaptionSide> {
        for control in &paragraph.controls {
            let side = match control {
                Control::Table(table) => matching_caption_side(table.caption.as_ref(), style_id)
                    .or_else(|| {
                        table
                            .cells
                            .iter()
                            .flat_map(|cell| &cell.paragraphs)
                            .find_map(|child| paragraph_side(child, style_id))
                    }),
                Control::Picture(picture) => {
                    matching_caption_side(picture.caption.as_ref(), style_id)
                }
                Control::Generic(generic) => {
                    matching_caption_side(generic.caption.as_ref(), style_id).or_else(|| {
                        generic
                            .paragraph_lists
                            .iter()
                            .flat_map(|list| &list.paragraphs)
                            .find_map(|child| paragraph_side(child, style_id))
                    })
                }
                _ => None,
            };
            if side.is_some() {
                return side;
            }
        }
        None
    }

    document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .find_map(|paragraph| paragraph_side(paragraph, style_id))
}

fn label_template_from_sample(sample: &str) -> Option<String> {
    let start = sample.find(|c: char| c.is_ascii_digit())?;
    let end = sample[start..]
        .find(|c: char| !c.is_ascii_digit())
        .map(|offset| start + offset)
        .unwrap_or(sample.len());
    let prefix = &sample[..start];
    if prefix.trim().is_empty() {
        return None;
    }
    let suffix = sample[end..]
        .chars()
        .take_while(|c| matches!(c, '>' | ')' | ']' | '.' | ':' | '、'))
        .collect::<String>();
    Some(format!("{prefix}{{n}}{suffix}"))
}

fn sample_text_for_style(document: &Document, style_id: usize) -> Option<String> {
    fn paragraph_sample(paragraph: &Paragraph, style_id: usize) -> Option<String> {
        if paragraph.style.0 as usize == style_id {
            let text = paragraph
                .chars
                .iter()
                .filter_map(|character| match character {
                    HwpChar::Text(c) => Some(*c),
                    _ => None,
                })
                .collect::<String>();
            if !text.trim().is_empty() {
                return Some(text);
            }
        }
        for control in &paragraph.controls {
            let captions: &[Caption] = match control {
                Control::Table(table) => table.caption.as_slice(),
                Control::Picture(picture) => picture.caption.as_slice(),
                Control::Generic(generic) => generic.caption.as_slice(),
                _ => &[],
            };
            for caption in captions {
                for child in &caption.paragraphs {
                    if let Some(text) = paragraph_sample(child, style_id) {
                        return Some(text);
                    }
                }
            }
            match control {
                Control::Table(table) => {
                    for child in table.cells.iter().flat_map(|cell| &cell.paragraphs) {
                        if let Some(text) = paragraph_sample(child, style_id) {
                            return Some(text);
                        }
                    }
                }
                Control::Generic(generic) => {
                    for child in generic
                        .paragraph_lists
                        .iter()
                        .flat_map(|list| &list.paragraphs)
                    {
                        if let Some(text) = paragraph_sample(child, style_id) {
                            return Some(text);
                        }
                    }
                }
                _ => {}
            }
        }
        None
    }
    document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .find_map(|paragraph| paragraph_sample(paragraph, style_id))
}

fn identify(style: &Style) -> Option<(PaperRole, Confidence, NameEvidence)> {
    let native = classify_label(&style.name);
    let english = classify_label(&style.english_name);
    if let (Some((left, _)), Some((right, _))) = (native, english)
        && left != right
    {
        return None;
    }
    match (native, english) {
        (Some((role, Confidence::High)), _) => Some((role, Confidence::High, NameEvidence::Name)),
        (_, Some((role, Confidence::High))) => {
            Some((role, Confidence::High, NameEvidence::EnglishName))
        }
        (Some((role, Confidence::Low)), _) => {
            Some((role, Confidence::Low, NameEvidence::NumberedName))
        }
        (_, Some((role, Confidence::Low))) => {
            Some((role, Confidence::Low, NameEvidence::NumberedEnglishName))
        }
        (None, None) => None,
    }
}

fn classify_label(label: &str) -> Option<(PaperRole, Confidence)> {
    fn normalized(label: &str) -> String {
        label
            .chars()
            .filter(|ch| ch.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    }

    if let Some(role) = PaperRole::from_name(&normalized(label)) {
        return Some((role, Confidence::High));
    }
    let label = label.trim_start();
    let after_number = label.trim_start_matches(|ch: char| ch.is_ascii_digit());
    // Only remove an explicit numeric prefix separator, such as "02. Title";
    // suffixes and arbitrary qualifiers do not describe a known role.
    if label.len() == after_number.len() || !after_number.starts_with(['.', ')', ':', ' ', '-']) {
        return None;
    }
    PaperRole::from_name(&normalized(after_number)).map(|role| (role, Confidence::Low))
}

fn find_body(doc: &Document, roles: &BTreeMap<PaperRole, RoleProposal>) -> Option<BodyRange> {
    let body_styles: BTreeSet<_> = roles
        .iter()
        .filter(|(role, _)| role.in_body())
        .map(|(_, proposal)| proposal.style.id)
        .collect();
    let has_body_style =
        |para: &hwp_model::Paragraph| body_styles.contains(&(para.style.0 as usize));
    let mut range = None;
    for (section, contents) in doc.sections.iter().enumerate() {
        let paras = &contents.paragraphs;
        let Some(start) = paras.iter().position(has_body_style) else {
            continue;
        };
        let end_exclusive = paras
            .iter()
            .rposition(has_body_style)
            .expect("start exists")
            + 1;
        if range.is_some()
            || paras[start..end_exclusive].iter().any(|para| {
                // Spacers and layout-only anchors may use the generic style.
                // Unknown text still makes the replacement range ambiguous.
                !has_body_style(para)
                    && !(para.own_text().trim().is_empty()
                        && para.controls.iter().all(|control| {
                            matches!(
                                control,
                                Control::Table(_) | Control::Picture(_) | Control::SectionDef(_)
                            ) || matches!(control, Control::Generic(generic)
                                if matches!(&generic.ctrl_id, b"eqed" | b"cold" | b"secd"))
                        }))
            })
        {
            return None;
        }
        range = Some(BodyRange {
            section,
            start,
            end_exclusive,
        });
    }
    range
}

fn inspect_sections(doc: &Document) -> (Vec<PaperSection>, Vec<FurnitureSlot>) {
    let mut sections = Vec::with_capacity(doc.sections.len());
    let mut slots = Vec::new();
    for (section, contents) in doc.sections.iter().enumerate() {
        let mut columns = Vec::new();
        for (paragraph, para) in contents.paragraphs.iter().enumerate() {
            for (control, value) in para.controls.iter().enumerate() {
                let Control::Generic(generic) = value else {
                    continue;
                };
                if let Some(definition) = &generic.column_def {
                    columns.push(PaperColumns {
                        paragraph,
                        control,
                        definition: definition.clone(),
                    });
                }
                let kind = match &generic.ctrl_id {
                    b"head" => FurnitureKind::Header,
                    b"foot" => FurnitureKind::Footer,
                    _ => continue,
                };
                let mut found = hwp_convert::field::scan_placeholders_in(
                    generic
                        .paragraph_lists
                        .iter()
                        .flat_map(|list| &list.paragraphs),
                );
                found.sort_by(|left, right| left.name.cmp(&right.name));
                slots.extend(found.into_iter().map(|slot| FurnitureSlot {
                    section,
                    paragraph,
                    control,
                    kind,
                    name: slot.name,
                    occurrences: slot.occurrences,
                }));
            }
        }
        sections.push(PaperSection {
            section,
            page: contents
                .section_def()
                .and_then(|definition| definition.page),
            columns,
        });
    }
    (sections, slots)
}

#[cfg(test)]
mod caption_label_template_tests {
    use super::label_template_from_sample;

    #[test]
    fn label_template_preserves_the_sample_separator() {
        assert_eq!(label_template_from_sample("(1)"), Some("({n})".to_owned()));
        assert_eq!(
            label_template_from_sample("Fig. 1"),
            Some("Fig. {n}".to_owned())
        );
        assert_eq!(
            label_template_from_sample("<Figure 7>"),
            Some("<Figure {n}>".to_owned())
        );
    }
}
