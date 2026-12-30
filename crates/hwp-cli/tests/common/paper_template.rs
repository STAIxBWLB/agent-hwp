//! Synthetic journal template and paper map for `paper build` tests outside `paper.rs`.
//! A copy of the `paper.rs` helpers of the same names (synthetic data, no journal content).
#![allow(dead_code)]

use std::path::Path;
use std::process::Command;

use hwp_cli::paper_map::{PaperMap, PaperRole};
use hwp_model::{ColumnDef, Control, Document, GenericControl, HwpChar, Paragraph, ParagraphList};

use super::temp_path;

pub fn add_control(para: &mut Paragraph, code: u16, control: GenericControl) {
    para.chars.insert(
        0,
        HwpChar::ExtCtrl {
            code,
            ctrl_id: control.ctrl_id,
            payload: vec![0; 12],
            ctrl_index: Some(para.controls.len() as u32),
        },
    );
    para.controls.push(Control::Generic(control));
}

pub fn sample_template() -> Document {
    // Synthetic data: this contains no styles or text copied from a journal.
    let mut doc = hwp_convert::from_markdown("A synthetic manuscript");
    doc.metadata.author = Some("Template Sample".into());
    let mut first = doc.sections[0].paragraphs.remove(0);
    let mut sample = first.clone();
    sample.controls.clear();
    sample.line_segs.clear();
    let mut column_def = GenericControl {
        ctrl_id: *b"cold",
        // HWP5 column attributes: two equal-width columns, 2268 HU gap.
        // The native writer preserves this payload rather than encoding ColumnDef.
        data: vec![0x08, 0x10, 0xdc, 0x08, 0, 0, 0, 0, 0, 0, 0, 0],
        paragraph_lists: Vec::new(),
        extras: Vec::new(),
        raw_children: Vec::new(),
        gso_shapes: Vec::new(),
        equation: None,
        column_def: Some(ColumnDef {
            count: 2,
            kind: 0,
            direction: 0,
            same_width: true,
            gap: 2268,
            widths: Vec::new(),
            gaps: Vec::new(),
            divider: None,
        }),
        caption: None,
        hwpx_raw_xml: None,
        chart: None,
        container_box: None,
    };
    let mut header = column_def.clone();
    header.ctrl_id = *b"head";
    header.column_def = None;
    header.data = vec![0; 8];
    let mut header_text = sample.clone();
    header_text.chars = "{{journal}} {{DOI}} {{volume}}"
        .chars()
        .map(HwpChar::Text)
        .collect();
    header.paragraph_lists.push(ParagraphList {
        header_data: Vec::new(),
        paragraphs: vec![header_text],
    });
    add_control(&mut first, hwp_model::ctrl_char::HEADER_FOOTER, header);
    // Preserve the writer's normal section and replace its initial column definition.
    if let Some(Control::Generic(generic)) = first
        .controls
        .iter_mut()
        .find(|control| matches!(control, Control::Generic(g) if g.ctrl_id == *b"cold"))
    {
        generic.data = column_def.data;
        generic.column_def = column_def.column_def.take();
    } else {
        add_control(
            &mut first,
            hwp_model::ctrl_char::SECTION_COLUMN_DEF,
            column_def,
        );
    }

    doc.header.styles.clear();
    for (id, &role) in PaperRole::ALL.iter().enumerate() {
        let role_name = serde_json::to_value(role).unwrap();
        let name = match role {
            PaperRole::Title => "국문 제목",
            PaperRole::TitleEn => "English title",
            PaperRole::AuthorEn => "영문 저자명",
            _ => role_name.as_str().unwrap(),
        };
        let mut para = if id == 0 {
            first.clone()
        } else {
            sample.clone()
        };
        para.style = hwp_model::StyleId(id as u16);
        doc.header.styles.push(hwp_model::Style {
            name: name.into(),
            para_shape: para.para_shape,
            char_shape: para.char_shape_runs[0].1,
            ..Default::default()
        });
        doc.sections[0].paragraphs.push(para);
    }
    doc
}

pub fn run_inspect(input: &Path, output: Option<&Path>) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ahwp"));
    command.args(["paper", "inspect"]).arg(input).arg("--json");
    if let Some(output) = output {
        command.arg("-o").arg(output);
    }
    command.output().unwrap()
}

pub fn parse_map(output: std::process::Output) -> PaperMap {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

pub fn set_paper_test_paragraph_text(paragraph: &mut Paragraph, text: &str) {
    paragraph.chars = text
        .chars()
        .map(HwpChar::Text)
        .chain(std::iter::once(HwpChar::CharCtrl(13)))
        .collect();
    paragraph.line_segs.clear();
}

pub fn paper_build_reference_template(
    prefix: &str,
    exemplar_count: usize,
    outside_reference_style: bool,
    hwpx_template: bool,
    edit: impl FnOnce(&mut Document),
) -> (temp_path::TempPath, temp_path::TempPath) {
    let name = if hwpx_template {
        "template.hwpx"
    } else {
        "template.hwp"
    };
    let template = temp_path::TempPath::new(prefix, name);
    let mut document = sample_template();
    let paragraph_index = |role| {
        PaperRole::ALL
            .iter()
            .position(|candidate| *candidate == role)
            .unwrap()
    };
    let acknowledgement = paragraph_index(PaperRole::Acknowledgement);
    let reference_heading = paragraph_index(PaperRole::ReferenceHeading);
    let reference = paragraph_index(PaperRole::Reference);
    let appendix = paragraph_index(PaperRole::AppendixHeading);

    set_paper_test_paragraph_text(
        &mut document.sections[0].paragraphs[acknowledgement],
        "ACKNOWLEDGEMENT_POSITION",
    );
    set_paper_test_paragraph_text(
        &mut document.sections[0].paragraphs[reference_heading],
        "REFERENCE_LIST_HEADING",
    );
    set_paper_test_paragraph_text(
        &mut document.sections[0].paragraphs[reference],
        "TEMPLATE_REFERENCE_EXEMPLAR_1",
    );
    set_paper_test_paragraph_text(
        &mut document.sections[0].paragraphs[appendix],
        "APPENDIX_AFTER_REFERENCE_LIST",
    );

    let mut exemplar = document.sections[0].paragraphs[reference].clone();
    for number in 2..=exemplar_count {
        set_paper_test_paragraph_text(
            &mut exemplar,
            &format!("TEMPLATE_REFERENCE_EXEMPLAR_{number}"),
        );
        document.sections[0]
            .paragraphs
            .insert(reference + number - 1, exemplar.clone());
    }
    if outside_reference_style {
        set_paper_test_paragraph_text(&mut exemplar, "SHARED_REFERENCE_STYLE_OUTSIDE_RANGE");
        document.sections[0]
            .paragraphs
            .insert(appendix + exemplar_count, exemplar);
    }
    set_paper_test_paragraph_text(
        &mut document.sections[0].paragraphs[paragraph_index(PaperRole::Footnote)],
        "FOOTNOTE_POSITION",
    );
    edit(&mut document);

    let title_sample = &mut document.sections[0].paragraphs[0];
    let mut layout_sample = title_sample.clone();
    let layout_style_id = u16::try_from(document.header.styles.len()).unwrap();
    let layout_char_shape = title_sample
        .char_shape_runs
        .first()
        .map(|(_, shape)| *shape)
        .unwrap_or_default();
    document.header.styles.push(hwp_model::Style {
        name: "Template layout".into(),
        para_shape: title_sample.para_shape,
        char_shape: layout_char_shape,
        ..Default::default()
    });
    layout_sample.style = hwp_model::StyleId(layout_style_id);
    layout_sample.controls = std::mem::take(&mut title_sample.controls);
    layout_sample.chars = title_sample
        .chars
        .iter()
        .filter(|character| matches!(character, HwpChar::ExtCtrl { .. }))
        .cloned()
        .chain(std::iter::once(HwpChar::CharCtrl(13)))
        .collect();
    layout_sample.char_shape_runs = vec![(0, layout_char_shape)];
    layout_sample.line_segs.clear();
    title_sample
        .chars
        .retain(|character| !matches!(character, HwpChar::ExtCtrl { .. }));
    title_sample.line_segs.clear();
    document.sections[0].paragraphs.insert(0, layout_sample);

    if hwpx_template {
        hwpx::write::write_document(&document, &template).unwrap();
    } else {
        hwp5::write::write_document(&document, &template, &Default::default()).unwrap();
    }
    let map_path = temp_path::TempPath::new(prefix, "map.json");
    let map = parse_map(run_inspect(&template, Some(&map_path)));
    assert!(map.roles.contains_key(&PaperRole::ReferenceHeading));
    assert!(map.roles.contains_key(&PaperRole::Reference));
    (template, map_path)
}
