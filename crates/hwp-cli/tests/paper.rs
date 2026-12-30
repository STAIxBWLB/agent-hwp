#[path = "common/temp_path.rs"]
mod temp_path;

#[allow(dead_code)]
#[path = "../../hwp5/tests/support/hwp3.rs"]
mod hwp3_support;

use std::path::Path;
use std::process::Command;

use hwp_cli::paper_map::{self, Confidence, NameEvidence, PaperMap, PaperRole};
use hwp_cli::template_spec::sha256_hex;
use hwp_model::{
    Caption, ColumnDef, Control, Document, GenericControl, HwpChar, Paragraph, ParagraphList,
};
use serde_json::Value;

fn add_control(para: &mut Paragraph, code: u16, control: GenericControl) {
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

fn test_generic_control(
    ctrl_id: [u8; 4],
    data: Vec<u8>,
    paragraph_lists: Vec<ParagraphList>,
) -> GenericControl {
    GenericControl {
        ctrl_id,
        data,
        paragraph_lists,
        extras: Vec::new(),
        raw_children: Vec::new(),
        gso_shapes: Vec::new(),
        equation: None,
        column_def: None,
        caption: None,
        hwpx_raw_xml: None,
        chart: None,
        container_box: None,
    }
}

fn test_number_control(ctrl_id: [u8; 4], kind: u32, number: u16) -> GenericControl {
    let mut data = Vec::with_capacity(if ctrl_id == *b"atno" { 12 } else { 6 });
    data.extend_from_slice(&kind.to_le_bytes());
    data.extend_from_slice(&number.to_le_bytes());
    if ctrl_id == *b"atno" {
        data.extend_from_slice(&[0; 6]);
    }
    test_generic_control(ctrl_id, data, Vec::new())
}

fn append_control_with_char(paragraph: &mut Paragraph, mut character: HwpChar, control: Control) {
    let control_index = paragraph.controls.len() as u32;
    if let HwpChar::ExtCtrl { ctrl_index, .. } = &mut character {
        *ctrl_index = Some(control_index);
    }
    let insert_at = paragraph
        .chars
        .iter()
        .rposition(|character| matches!(character, HwpChar::CharCtrl(13)))
        .unwrap_or(paragraph.chars.len());
    paragraph.chars.insert(insert_at, character);
    paragraph.controls.push(control);
    paragraph.line_segs.clear();
}

fn append_control(paragraph: &mut Paragraph, code: u16, control: Control) {
    let mut payload = vec![0; 12];
    let mut reversed_ctrl_id = control.ctrl_id();
    reversed_ctrl_id.reverse();
    payload[..4].copy_from_slice(&reversed_ctrl_id);
    append_control_with_char(
        paragraph,
        HwpChar::ExtCtrl {
            code,
            ctrl_id: control.ctrl_id(),
            payload,
            ctrl_index: None,
        },
        control,
    );
}

fn add_carried_layout_number(
    document: &mut Document,
    body: &hwp_cli::paper_map::BodyRange,
    layout_ctrl_id: [u8; 4],
    kind: u32,
    number: u16,
) {
    let mut layout_text = Paragraph {
        chars: "Carried layout number".chars().map(HwpChar::Text).collect(),
        ..Default::default()
    };
    append_control(
        &mut layout_text,
        hwp_model::ctrl_char::AUTO_NUMBER,
        Control::Generic(test_number_control(*b"atno", kind, number)),
    );
    let layout = test_generic_control(
        layout_ctrl_id,
        vec![0; 8],
        vec![ParagraphList {
            header_data: Vec::new(),
            paragraphs: vec![layout_text],
        }],
    );
    append_control(
        &mut document.sections[body.section].paragraphs[body.start],
        hwp_model::ctrl_char::HEADER_FOOTER,
        Control::Generic(layout),
    );
}

fn paper_build_native_caption_template(
    prefix: &str,
    edit: impl FnOnce(&mut Document, &hwp_cli::paper_map::BodyRange),
) -> (temp_path::TempPath, temp_path::TempPath) {
    let source_template =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/samples/journal-template.hwp");
    let (_, initial_map) = parse_map(run_inspect(&source_template, None));
    let body = initial_map.sample_body.expect("mapped sample body");
    let mut template_document = hwp5::read_document(&source_template).unwrap().document;
    edit(&mut template_document, &body);

    let template = temp_path::TempPath::new(prefix, "template.hwp");
    hwp5::write::write_document(&template_document, &template, &Default::default()).unwrap();
    let map_path = temp_path::TempPath::new(prefix, "map.json");
    let (_, mut map) = parse_map(run_inspect(&template, Some(&map_path)));
    map.native_caption_numbers = true;
    map.caption_label.insert(
        hwp_cli::paper_map::PaperCaptionRole::Figure,
        "<Fig. {n}>".into(),
    );
    map.caption_label.insert(
        hwp_cli::paper_map::PaperCaptionRole::Table,
        "<Table {n}>".into(),
    );
    std::fs::write(&map_path, serde_json::to_vec(&map).unwrap()).unwrap();
    (template, map_path)
}

fn paper_build_native_caption_hwpx_template(
    prefix: &str,
    section_start_attribute: &str,
    start: u16,
) -> (temp_path::TempPath, temp_path::TempPath) {
    let source_template =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/samples/journal-template.hwp");
    let template_document = hwp5::read_document(&source_template).unwrap().document;
    let intermediate = temp_path::TempPath::new(prefix, "intermediate.hwpx");
    hwpx::write_document(&template_document, &intermediate).unwrap();
    let mut hwpx_document = hwpx::read_document(&intermediate).unwrap().document;
    let section_def = hwpx_document
        .sections
        .iter_mut()
        .flat_map(|section| &mut section.paragraphs)
        .flat_map(|paragraph| &mut paragraph.controls)
        .find_map(|control| match control {
            Control::SectionDef(def) => Some(def),
            _ => None,
        })
        .expect("section definition");
    let start_num = section_def
        .secpr_raw_children
        .iter_mut()
        .find(|child| child.contains("<hp:startNum"))
        .expect("raw HWPX startNum element");
    let attribute = format!("{section_start_attribute}=\"");
    let value_start = start_num
        .find(&attribute)
        .map(|position| position + attribute.len())
        .expect("startNum attribute");
    let value_end = start_num[value_start..]
        .find('"')
        .map(|position| value_start + position)
        .expect("quoted startNum value");
    start_num.replace_range(value_start..value_end, &start.to_string());

    let template = temp_path::TempPath::new(prefix, "template.hwpx");
    hwpx::write_document(&hwpx_document, &template).unwrap();
    let map_path = temp_path::TempPath::new(prefix, "map.json");
    let (_, mut map) = parse_map(run_inspect(&template, Some(&map_path)));
    map.native_caption_numbers = true;
    map.caption_label.insert(
        hwp_cli::paper_map::PaperCaptionRole::Figure,
        "<Fig. {n}>".into(),
    );
    map.caption_label.insert(
        hwp_cli::paper_map::PaperCaptionRole::Table,
        "<Table {n}>".into(),
    );
    std::fs::write(&map_path, serde_json::to_vec(&map).unwrap()).unwrap();
    (template, map_path)
}

fn set_hwp_section_caption_start(document: &mut Document, offset: usize, start: u16) {
    let section_def = document
        .sections
        .iter_mut()
        .flat_map(|section| &mut section.paragraphs)
        .flat_map(|paragraph| &mut paragraph.controls)
        .find_map(|control| match control {
            Control::SectionDef(def) => Some(def),
            _ => None,
        })
        .expect("section definition");
    let end = offset + std::mem::size_of::<u16>();
    assert!(
        section_def.data.len() >= end,
        "section definition data too short"
    );
    section_def.data[offset..end].copy_from_slice(&start.to_le_bytes());
}

fn run_native_caption_test_build(
    prefix: &str,
    template: &Path,
    map_path: &Path,
) -> (String, Document) {
    let assets = temp_path::TempPath::new(prefix, "assets");
    std::fs::create_dir(&*assets).unwrap();
    image::RgbaImage::from_pixel(1, 1, image::Rgba([10, 20, 30, 255]))
        .save(assets.join("figure.png"))
        .unwrap();
    let manuscript = assets.join("manuscript.md");
    std::fs::write(
        &manuscript,
        "---\ntitle: Carried layout fallback\nauthors:\n  - name: Test Author\n---\n\n![New figure](figure.png){#fig:new}\n\n| Item | Value |\n| --- | --- |\n| A | 1 |\nTable: New table {#tbl:new}\n",
    )
    .unwrap();
    let output = temp_path::TempPath::new(prefix, "built.hwp");
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .env("HWP_LANG", "en")
        .args(["paper", "build", "--template"])
        .arg(template)
        .arg("--map")
        .arg(map_path)
        .arg("--from")
        .arg(&manuscript)
        .args(["--variant", "final", "-o"])
        .arg(&*output)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
    assert!(run.status.success(), "{stderr}");
    (stderr, hwp5::read_document(&output).unwrap().document)
}

fn assert_typed_figure_fallback(stderr: &str, built: &Document) {
    assert!(
        stderr.contains("set native_caption_numbers to false"),
        "expected actionable native-number fallback notice: {stderr}"
    );
    let caption = built
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .flat_map(|paragraph| &paragraph.controls)
        .find_map(|control| match control {
            Control::Picture(picture)
                if picture.caption.as_ref().is_some_and(|caption| {
                    caption.paragraphs[0].own_text().contains("New figure")
                }) =>
            {
                picture.caption.as_ref()
            }
            _ => None,
        })
        .expect("new figure caption");
    assert!(
        caption.paragraphs[0]
            .own_text()
            .contains("<Fig. 1> New figure")
    );
    assert_eq!(native_caption_number(caption), None);
    let table_caption = new_table_caption(built).expect("new table caption");
    assert!(
        table_caption.paragraphs[0]
            .own_text()
            .contains("<Table 1> New table")
    );
    assert_eq!(native_caption_number(table_caption), None);
}

fn generic_number(generic: &GenericControl) -> Option<(u32, u16)> {
    Some((
        u32::from_le_bytes(generic.data.get(..4)?.try_into().ok()?),
        u16::from_le_bytes(generic.data.get(4..6)?.try_into().ok()?),
    ))
}

fn new_figure_caption(document: &Document) -> Option<&Caption> {
    document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .flat_map(|paragraph| &paragraph.controls)
        .find_map(|control| match control {
            Control::Picture(picture)
                if picture.caption.as_ref().is_some_and(|caption| {
                    caption.paragraphs[0].own_text().contains("New figure")
                }) =>
            {
                picture.caption.as_ref()
            }
            _ => None,
        })
}

fn new_table_caption(document: &Document) -> Option<&Caption> {
    document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .flat_map(|paragraph| &paragraph.controls)
        .find_map(|control| match control {
            Control::Table(table)
                if table.caption.as_ref().is_some_and(|caption| {
                    caption.paragraphs[0].own_text().contains("New table")
                }) =>
            {
                table.caption.as_ref()
            }
            _ => None,
        })
}

fn number_in_carried_layout(document: &Document, layout_ctrl_id: [u8; 4]) -> Option<(u32, u16)> {
    document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .flat_map(|paragraph| &paragraph.controls)
        .find_map(|control| match control {
            Control::Generic(layout) if layout.ctrl_id == layout_ctrl_id => layout
                .paragraph_lists
                .iter()
                .flat_map(|list| &list.paragraphs)
                .flat_map(|paragraph| &paragraph.controls)
                .find_map(|control| match control {
                    Control::Generic(generic) if generic.ctrl_id == *b"atno" => {
                        generic_number(generic)
                    }
                    _ => None,
                }),
            _ => None,
        })
}

fn native_caption_fragment(prefix: &str) -> Document {
    use hwp_convert::from_markdown::{CaptionEnglishLayout, PaperMarkupOptions};

    let assets = temp_path::TempPath::new(prefix, "sample-assets");
    std::fs::create_dir(&*assets).unwrap();
    image::RgbaImage::from_pixel(1, 1, image::Rgba([10, 20, 30, 255]))
        .save(assets.join("sample.png"))
        .unwrap();
    let labels = std::collections::HashMap::from([
        ("figure".to_owned(), "<Fig. {n}>".to_owned()),
        ("table".to_owned(), "<Table {n}>".to_owned()),
    ]);
    let placements = std::collections::HashMap::new();
    let (fragment, warnings, equation_numbers) =
        hwp_convert::from_markdown::from_paper_manuscript_blocks_report(
            "![Sample caption](sample.png){#fig:sample}\n",
            &hwp_convert::MarkdownImportOptions {
                base_dir: Some(&assets),
                ..Default::default()
            },
            &PaperMarkupOptions {
                caption_labels: &labels,
                caption_placements: &placements,
                caption_en_layout: CaptionEnglishLayout::NextLine,
                number_by_section: false,
                native_caption_numbers: true,
                section_numbering: None,
                source_line_offset: 0,
            },
        )
        .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(equation_numbers.is_empty());
    fragment
}

fn add_sample_native_figure(
    document: &mut Document,
    body: &hwp_cli::paper_map::BodyRange,
    fragment: Document,
) {
    let source_paragraph = fragment
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .find(|paragraph| {
            paragraph
                .controls
                .iter()
                .any(|control| matches!(control, Control::Picture(_)))
        })
        .expect("sample figure paragraph");
    let picture = source_paragraph
        .controls
        .iter()
        .find_map(|control| match control {
            Control::Picture(picture) => Some(picture.clone()),
            _ => None,
        })
        .expect("sample picture");
    let character = source_paragraph
        .chars
        .iter()
        .find(
            |character| matches!(character, HwpChar::ExtCtrl { ctrl_id, .. } if ctrl_id == b"gso "),
        )
        .expect("sample picture character")
        .clone();
    append_control_with_char(
        &mut document.sections[body.section].paragraphs[body.start],
        character,
        Control::Picture(picture),
    );
    document.bin_streams.extend(fragment.bin_streams);
}

fn sample_template() -> Document {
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

fn run_inspect(input: &Path, output: Option<&Path>) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ahwp"));
    command.args(["paper", "inspect"]).arg(input).arg("--json");
    if let Some(output) = output {
        command.arg("-o").arg(output);
    }
    command.output().unwrap()
}

fn parse_map(output: std::process::Output) -> (Value, PaperMap) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value = serde_json::from_slice(&output.stdout).unwrap();
    let schema: Value =
        serde_json::from_str(include_str!("../../../schemas/paper-map-v1.schema.json")).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    assert!(
        validator.is_valid(&value),
        "{:?}",
        validator.iter_errors(&value).collect::<Vec<_>>()
    );
    let map = serde_json::from_value(value.clone()).unwrap();
    (value, map)
}

fn native_caption_number(caption: &hwp_model::Caption) -> Option<(u32, u16)> {
    caption
        .paragraphs
        .first()?
        .controls
        .iter()
        .find_map(|control| {
            let Control::Generic(generic) = control else {
                return None;
            };
            if generic.ctrl_id != *b"atno" || generic.data.len() < 6 {
                return None;
            }
            Some((
                u32::from_le_bytes(generic.data[0..4].try_into().ok()?),
                u16::from_le_bytes(generic.data[4..6].try_into().ok()?),
            ))
        })
}

fn set_caption_atno_flags(caption: &mut hwp_model::Caption, expected_kind: u32, flags: u32) {
    let atno = caption
        .paragraphs
        .iter_mut()
        .flat_map(|paragraph| &mut paragraph.controls)
        .find_map(|control| match control {
            Control::Generic(generic) if generic.ctrl_id == *b"atno" => Some(generic),
            _ => None,
        })
        .expect("caption atno");
    let props = u32::from_le_bytes(atno.data[..4].try_into().unwrap());
    assert_eq!(props & 0x0f, expected_kind);
    atno.data[..4].copy_from_slice(&(props | flags).to_le_bytes());
}

fn paper_build_template_and_map(prefix: &str) -> (temp_path::TempPath, temp_path::TempPath) {
    let template = temp_path::TempPath::new(prefix, "template.hwp");
    let mut template_document = sample_template();
    let title_sample = &mut template_document.sections[0].paragraphs[0];
    let mut layout_sample = title_sample.clone();
    let layout_style_id = u16::try_from(template_document.header.styles.len()).unwrap();
    let layout_char_shape = title_sample
        .char_shape_runs
        .first()
        .map(|(_, shape)| *shape)
        .unwrap_or_default();
    template_document.header.styles.push(hwp_model::Style {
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
    template_document.sections[0]
        .paragraphs
        .insert(0, layout_sample);
    hwp5::write::write_document(&template_document, &template, &Default::default()).unwrap();
    let map_path = temp_path::TempPath::new(prefix, "map.json");
    let (_, mut map) = parse_map(run_inspect(&template, Some(&map_path)));
    map.caption_label
        .insert(paper_map::PaperCaptionRole::Figure, "[Figure {n}]".into());
    std::fs::write(&map_path, serde_json::to_vec(&map).unwrap()).unwrap();
    (template, map_path)
}

fn set_paper_test_paragraph_text(paragraph: &mut Paragraph, text: &str) {
    paragraph.chars = text
        .chars()
        .map(HwpChar::Text)
        .chain(std::iter::once(HwpChar::CharCtrl(13)))
        .collect();
    paragraph.line_segs.clear();
}

fn paper_build_bibliography_template(
    prefix: &str,
    exemplar_count: usize,
    outside_reference_style: bool,
) -> (temp_path::TempPath, temp_path::TempPath) {
    paper_build_reference_template(prefix, exemplar_count, outside_reference_style, |_| {})
}

/// The bibliography template, with `edit` applied to the document before the
/// layout paragraph is inserted (indices are those of `sample_template`).
fn paper_build_reference_template(
    prefix: &str,
    exemplar_count: usize,
    outside_reference_style: bool,
    edit: impl FnOnce(&mut Document),
) -> (temp_path::TempPath, temp_path::TempPath) {
    let template = temp_path::TempPath::new(prefix, "template.hwp");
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

    hwp5::write::write_document(&document, &template, &Default::default()).unwrap();
    let map_path = temp_path::TempPath::new(prefix, "map.json");
    let (_, map) = parse_map(run_inspect(&template, Some(&map_path)));
    assert!(map.roles.contains_key(&PaperRole::ReferenceHeading));
    assert!(map.roles.contains_key(&PaperRole::Reference));
    (template, map_path)
}

fn run_paper_build_with_bibliography(
    template: &Path,
    map: &Path,
    manuscript: &Path,
    bibliography: &Path,
    output: &Path,
) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["paper", "build", "--template"])
        .arg(template)
        .arg("--map")
        .arg(map)
        .arg("--from")
        .arg(manuscript)
        .arg("--bib")
        .arg(bibliography)
        .arg("-o")
        .arg(output)
        .output()
        .unwrap()
}

fn run_paper_build_bibliography_case(
    prefix: &str,
    exemplar_count: usize,
    outside_reference_style: bool,
    manuscript_source: &str,
    bibliography_name: &str,
    bibliography_source: &str,
) -> (std::process::Output, temp_path::TempPath) {
    let (template, map) =
        paper_build_bibliography_template(prefix, exemplar_count, outside_reference_style);
    let manuscript = temp_path::TempPath::new(prefix, "manuscript.md");
    std::fs::write(&manuscript, manuscript_source).unwrap();
    let bibliography = temp_path::TempPath::new(prefix, bibliography_name);
    std::fs::write(&bibliography, bibliography_source).unwrap();
    let output = temp_path::TempPath::new(prefix, "built.hwp");
    let run =
        run_paper_build_with_bibliography(&template, &map, &manuscript, &bibliography, &output);
    (run, output)
}

fn built_paragraph_texts(path: &Path) -> Vec<String> {
    hwp5::read_document(path)
        .unwrap()
        .document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .map(Paragraph::own_text)
        .collect()
}

fn paper_figure_caption_text(path: &Path) -> String {
    let document = hwp5::read_document(path).unwrap().document;
    document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .flat_map(|paragraph| &paragraph.controls)
        .find_map(|control| match control {
            Control::Picture(picture) => picture.caption.as_ref().map(|caption| {
                caption
                    .paragraphs
                    .iter()
                    .map(|paragraph| paragraph.own_text())
                    .collect::<Vec<_>>()
                    .join("")
            }),
            _ => None,
        })
        .expect("figure caption")
}

fn write_paper_build_figure(directory: &Path) -> std::path::PathBuf {
    std::fs::create_dir(directory).unwrap();
    image::RgbaImage::from_pixel(1, 1, image::Rgba([240, 30, 30, 255]))
        .save(directory.join("figure.png"))
        .unwrap();
    directory.join("manuscript.md")
}

#[test]
fn paper_build_preserves_math_source_in_figure_caption_with_and_without_math() {
    let prefix = "ahwp-paper-caption-math";
    let (template, map) = paper_build_template_and_map(prefix);
    let directory = temp_path::TempPath::new(prefix, "assets");
    let manuscript = write_paper_build_figure(&directory);
    std::fs::write(
        &manuscript,
        "---\ntitle: Caption test\nauthors:\n  - name: Test Author\n---\n![Distribution of $x$ values](figure.png){#fig:distribution}\n",
    )
    .unwrap();

    let captions = [
        ("without --math", false, "literal.hwp"),
        ("with --math latex", true, "latex.hwp"),
    ]
    .into_iter()
    .map(|(mode, enable_latex, output_name)| {
        let output = temp_path::TempPath::new(prefix, output_name);
        let math_mode = enable_latex.then_some("latex");
        let run = build_paper_with_math(&template, &map, &manuscript, &output, math_mode, false);
        assert!(
            run.status.success(),
            "{mode}: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        let caption = paper_figure_caption_text(&output);
        (mode, output, caption)
    })
    .collect::<Vec<_>>();

    for (mode, _output, caption) in captions {
        assert!(
            caption.contains("Distribution of $x$ values"),
            "{mode}: {caption}"
        );
    }
}

#[test]
fn paper_build_keeps_heading_and_body_roles_for_display_math() {
    let prefix = "ahwp-paper-math-roles";
    let (template, map_path) = paper_build_template_and_map(prefix);
    let (_, mut map) = parse_map(run_inspect(&template, None));
    map.roles.remove(&PaperRole::Equation);
    std::fs::write(&map_path, serde_json::to_vec(&map).unwrap()).unwrap();

    let manuscript = temp_path::TempPath::new(prefix, "manuscript.md");
    std::fs::write(
        &manuscript,
        "---\ntitle: Equation roles\nauthors:\n  - name: Test Author\n---\n## Energy $$E=mc^2$$\n\nOrdinary body text.\n\n1. Solve $$y=2$$ for y\n\n$$z=3$$\n",
    )
    .unwrap();
    let output = temp_path::TempPath::new(prefix, "built.hwp");
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["paper", "build", "--template"])
        .arg(&*template)
        .arg("--map")
        .arg(&*map_path)
        .arg("--from")
        .arg(&*manuscript)
        .args(["--math", "latex", "--report", "--variant", "final", "-o"])
        .arg(&*output)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{stderr}");

    let report: Value = serde_json::from_slice(&run.stdout).unwrap();
    let roles_used = report["roles_used"].as_object().unwrap();
    assert_eq!(roles_used["heading2"], 1);
    assert!(roles_used["body"].as_u64().unwrap() >= 2, "{roles_used:?}");
    assert!(
        !roles_used.contains_key("equation"),
        "unmapped block equations and display math within headings or list items use body roles: {roles_used:?}"
    );
}

#[test]
fn paper_build_resolves_cross_reference_inside_math_source_without_math() {
    let prefix = "ahwp-paper-reference-math";
    let (template, map) = paper_build_template_and_map(prefix);
    let directory = temp_path::TempPath::new(prefix, "assets");
    let manuscript = write_paper_build_figure(&directory);
    std::fs::write(
        &manuscript,
        "---\ntitle: Reference test\nauthors:\n  - name: Test Author\n---\n![Distribution](figure.png){#fig:distribution}\n\nSee $@fig:distribution$.\n",
    )
    .unwrap();
    let output = temp_path::TempPath::new(prefix, "built.hwp");
    let run = build_paper_with_math(&template, &map, &manuscript, &output, None, false);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );

    let text = hwp5::read_document(&output).unwrap().document.plain_text();
    assert!(text.contains("See $[Figure 1]$."), "{text}");
}

#[test]
fn paper_inspect_maps_journal_styles_and_binds_both_outputs() {
    let input = temp_path::TempPath::new("ahwp-paper", "journal.hwp");
    let output = temp_path::TempPath::new("ahwp-paper", "map.json");
    hwp5::write::write_document(&sample_template(), &input, &Default::default()).unwrap();
    let original = std::fs::read(&input).unwrap();
    let (value, map) = parse_map(run_inspect(&input, Some(&output)));
    assert_eq!(
        value,
        serde_json::from_slice::<Value>(&std::fs::read(&output).unwrap()).unwrap()
    );
    assert_eq!(std::fs::read(&input).unwrap(), original);
    assert_eq!(map.roles.len(), PaperRole::ALL.len());
    assert!(map.missing.is_empty());
    assert!(
        map.roles
            .values()
            .all(|proposal| proposal.confidence == Confidence::High)
    );
    assert_eq!(map.roles[&PaperRole::Title].style.name, "국문 제목");
    assert_eq!(map.template_sha256, sha256_hex(&original));
    assert_eq!(map.summary.author.as_deref(), Some("Template Sample"));
    assert!(map.sections[0].page.is_some());
    assert_eq!(map.sections[0].columns[0].definition.count, 2);
    assert_eq!(
        map.sample_body,
        Some(paper_map::BodyRange {
            section: 0,
            start: 11,
            end_exclusive: 22
        })
    );
    let slots: Vec<_> = map
        .header_footer_slots
        .iter()
        .map(|slot| slot.name.as_str())
        .collect();
    assert_eq!(slots, ["DOI", "journal", "volume"]);
    map.verify_template(&original).unwrap();
    let other = b"different template";
    let error = map.verify_template(other).unwrap_err().to_string();
    assert!(error.contains(&map.template_sha256));
    assert!(error.contains(&sha256_hex(other)));

    let mut invalid = value;
    invalid["roles"]["made_up_role"] = invalid["roles"]["title"].clone();
    let schema: Value =
        serde_json::from_str(include_str!("../../../schemas/paper-map-v1.schema.json")).unwrap();
    assert!(
        !jsonschema::validator_for(&schema)
            .unwrap()
            .is_valid(&invalid)
    );
}

#[test]
fn paper_map_reviewed_evidence_is_validated_without_changing_inspect_output() {
    let template =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/samples/journal-template.hwp");
    let inspected = run_inspect(&template, None);
    assert!(
        inspected.status.success(),
        "{}",
        String::from_utf8_lossy(&inspected.stderr)
    );
    let inspected_json: Value = serde_json::from_slice(&inspected.stdout).unwrap();
    let inspected_map: PaperMap = serde_json::from_value(inspected_json.clone()).unwrap();
    assert!(
        inspected_map
            .roles
            .values()
            .all(|role| role.evidence != NameEvidence::Reviewed)
    );
    assert!(!inspected_json.to_string().contains("reviewed"));

    let mut reviewed_value = inspected_json.clone();
    reviewed_value["roles"]["body"]["evidence"] = Value::String("reviewed".to_owned());
    let schema: Value =
        serde_json::from_str(include_str!("../../../schemas/paper-map-v1.schema.json")).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    assert!(
        validator.is_valid(&reviewed_value),
        "{:?}",
        validator.iter_errors(&reviewed_value).collect::<Vec<_>>()
    );
    let reviewed_map: PaperMap = serde_json::from_value(reviewed_value.clone()).unwrap();
    assert_eq!(
        reviewed_map.roles[&PaperRole::Body].confidence,
        Confidence::High
    );
    assert_eq!(
        reviewed_map.roles[&PaperRole::Body].evidence,
        NameEvidence::Reviewed
    );

    let mut unknown_value = reviewed_value;
    unknown_value["roles"]["body"]["evidence"] = Value::String("made_up".to_owned());
    assert!(!validator.is_valid(&unknown_value));
    assert!(serde_json::from_value::<PaperMap>(unknown_value).is_err());
}

#[test]
fn paper_inspect_takes_caption_labels_and_sides_from_template_samples() {
    let mut document = sample_template();
    let initial = paper_map::inspect(&document, "0".repeat(64));
    let figure_style = initial.roles[&PaperRole::CaptionFigure].style.id as u16;
    let table_style = initial.roles[&PaperRole::CaptionTable].style.id as u16;
    document.sections[0].paragraphs[figure_style as usize]
        .chars
        .clear();
    document.sections[0].paragraphs[table_style as usize]
        .chars
        .clear();
    let caption_paragraph = |text: &str, style| Paragraph {
        chars: text
            .chars()
            .map(HwpChar::Text)
            .chain(std::iter::once(HwpChar::CharCtrl(13)))
            .collect(),
        style,
        char_shape_runs: vec![(0, hwp_model::CharShapeId(0))],
        ..Paragraph::default()
    };
    let figure_caption = hwp_model::Caption {
        side: hwp_model::CaptionSide::Top,
        direction: hwp_model::CaptionDirection::Horizontal,
        gap: 0,
        width: None,
        last_width: 0,
        paragraphs: vec![caption_paragraph(
            "<Figure 7> sample caption",
            hwp_model::StyleId(figure_style),
        )],
    };
    let table_caption = hwp_model::Caption {
        side: hwp_model::CaptionSide::Bottom,
        direction: hwp_model::CaptionDirection::Horizontal,
        gap: 0,
        width: None,
        last_width: 0,
        paragraphs: vec![caption_paragraph(
            "<Table 4> sample caption",
            hwp_model::StyleId(table_style),
        )],
    };
    let table_document = hwp_convert::from_markdown("| A | B |\n| --- | --- |\n| 1 | 2 |\n");
    let mut table = table_document.sections[0]
        .paragraphs
        .iter()
        .flat_map(|paragraph| &paragraph.controls)
        .find_map(|control| match control {
            Control::Table(table) => Some(table.clone()),
            _ => None,
        })
        .expect("synthetic markdown table");
    table.caption = Some(table_caption);

    let mut sample = Paragraph::default();
    sample.controls.push(Control::Generic(GenericControl {
        ctrl_id: *b"gso ",
        data: Vec::new(),
        paragraph_lists: Vec::new(),
        extras: Vec::new(),
        raw_children: Vec::new(),
        gso_shapes: Vec::new(),
        equation: None,
        column_def: None,
        caption: Some(figure_caption),
        hwpx_raw_xml: None,
        chart: None,
        container_box: None,
    }));
    sample.controls.push(Control::Table(table));
    document.sections[0].paragraphs.push(sample);

    let map = paper_map::inspect(&document, "0".repeat(64));
    assert_eq!(
        map.caption_label[&paper_map::PaperCaptionRole::Figure],
        "<Figure {n}>"
    );
    assert_eq!(
        map.caption_label[&paper_map::PaperCaptionRole::Table],
        "<Table {n}>"
    );
    assert_eq!(
        map.caption_placement[&paper_map::PaperCaptionPlacementRole::Figure],
        paper_map::PaperCaptionSide::Top
    );
    assert_eq!(
        map.caption_placement[&paper_map::PaperCaptionPlacementRole::Table],
        paper_map::PaperCaptionSide::Bottom
    );
}

#[test]
fn paper_inspect_maps_the_hancom_saved_journal_sample() {
    let input =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/samples/journal-template.hwp");
    let (_, map) = parse_map(run_inspect(&input, None));
    assert_eq!(
        map.roles.len(),
        PaperRole::ALL.len(),
        "missing: {:?}",
        map.missing
    );
    let unused: Vec<_> = map
        .roles
        .iter()
        .filter(|(_, proposal)| proposal.style.body_paragraphs == 0)
        .map(|(&role, _)| role)
        .collect();
    assert_eq!(
        unused,
        [
            PaperRole::Heading4,
            PaperRole::CaptionEquation,
            PaperRole::AppendixHeading
        ]
    );
    assert_eq!(
        map.roles[&PaperRole::AppendixHeading].style.name,
        "부록제목"
    );
    for (role, proposal) in &map.roles {
        assert_eq!(proposal.confidence, Confidence::High, "{role:?}");
    }
    let body = map.sample_body.as_ref().expect("contiguous sample body");
    let section = &map.sections[body.section];
    assert!(section.page.is_some());
    assert!(
        section
            .columns
            .iter()
            .any(|column| { column.paragraph == body.start && column.definition.count == 2 })
    );
    for field in ["DOI", "issn", "number", "pages", "volume"] {
        assert!(
            map.header_footer_slots
                .iter()
                .any(|slot| slot.name == field)
        );
    }
    map.verify_template(&std::fs::read(&input).unwrap())
        .unwrap();
}

/// GG-17 (#777): the two-column section of the Hancom-saved sample draws a column divider
/// (구분선 넣기), and paper inspect publishes it with the column definition.
#[test]
fn paper_inspect_reports_the_hwp5_column_divider() {
    let input =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/samples/journal-template.hwp");
    let (_, map) = parse_map(run_inspect(&input, None));
    let two_column: Vec<_> = map
        .sections
        .iter()
        .flat_map(|section| &section.columns)
        .filter(|column| column.definition.count == 2)
        .collect();
    assert!(!two_column.is_empty(), "no two-column definition");
    for column in two_column {
        assert_eq!(
            column.definition.divider,
            Some(hwp_model::BorderLine {
                line_type: 1,
                width: 1,
                color: 0,
            }),
            "two-column divider at paragraph {}",
            column.paragraph
        );
    }
}

#[test]
fn paper_inspect_leaves_unknown_styles_unmapped_and_refuses_same_file_output() {
    let mut doc = hwp_convert::from_markdown("Sample");
    for style in &mut doc.header.styles {
        style.name = "Venue-specific style".into();
        style.english_name.clear();
    }
    let input = temp_path::TempPath::new("ahwp-paper", "unknown.hwpx");
    hwpx::write::write_document(&doc, &input).unwrap();
    let original = std::fs::read(&input).unwrap();
    let (_, map) = parse_map(run_inspect(&input, None));
    assert!(map.roles.is_empty());
    assert_eq!(map.missing, PaperRole::ALL);
    assert_eq!(map.unmapped.len(), doc.header.styles.len());
    assert!(map.sample_body.is_none());
    let aliased = run_inspect(&input, Some(&input));
    let stderr = String::from_utf8_lossy(&aliased.stderr);
    assert!(!aliased.status.success());
    assert!(
        stderr.contains("출력이 immutable 입력과 같은 파일이어서 게시할 수 없습니다")
            && stderr.contains("다른 출력 경로를 지정하세요"),
        "the same-file refusal names its cause and next step: {stderr}"
    );
    assert_eq!(std::fs::read(&input).unwrap(), original);
}

#[test]
fn paper_inspect_leaves_conflicts_unmapped_and_marks_numbered_labels_low() {
    let mut doc = hwp_convert::from_markdown("Text");
    for (name, english_name) in [
        ("제목", ""),
        ("제목", ""),
        ("초록", "English abstract"),
        ("04. References", ""),
        ("1.", ""),
        ("1.1", ""),
        ("1.1.1", ""),
        ("1)", ""),
        ("ITS-참고문헌내용", ""),
    ] {
        doc.header.styles.push(hwp_model::Style {
            name: name.into(),
            english_name: english_name.into(),
            ..Default::default()
        });
    }
    let map = paper_map::inspect(&doc, "0".repeat(64));
    assert!(!map.roles.contains_key(&PaperRole::Title));
    assert!(!map.roles.contains_key(&PaperRole::Abstract));
    assert!(!map.roles.contains_key(&PaperRole::AbstractEn));
    for role in [
        PaperRole::Heading1,
        PaperRole::Heading2,
        PaperRole::Heading3,
        PaperRole::Heading4,
    ] {
        assert!(!map.roles.contains_key(&role), "{role:?}");
    }
    assert_eq!(map.roles[&PaperRole::Reference].confidence, Confidence::Low);
    assert_eq!(
        map.roles[&PaperRole::Reference].evidence,
        paper_map::NameEvidence::NumberedName
    );
}

#[test]
fn paper_inspect_prefers_used_journal_body_style_to_unused_builtin() {
    let mut doc = sample_template();
    let venue = doc
        .header
        .styles
        .iter()
        .position(|style| style.name == "body")
        .unwrap();
    doc.header.styles[venue].name = "본문/".into();
    let builtin = doc.header.styles.len();
    doc.header.styles.push(hwp_model::Style {
        name: "본문".into(),
        ..Default::default()
    });

    let map = paper_map::inspect(&doc, "0".repeat(64));
    let body = &map.roles[&PaperRole::Body];
    assert_eq!(body.style.id, venue);
    assert_eq!(body.confidence, Confidence::High);
    assert!(map.unmapped.iter().any(|style| style.id == builtin));

    doc.header.styles[venue].name = "Unrecognized venue style".into();
    let map = paper_map::inspect(&doc, "0".repeat(64));
    let body = &map.roles[&PaperRole::Body];
    assert_eq!(body.style.id, builtin);
    assert_eq!(body.style.body_paragraphs, 0);
    assert_eq!(body.confidence, Confidence::Low);
}

#[test]
fn paper_inspect_keeps_an_unused_exact_venue_style_high() {
    let mut doc = Document::default();
    for (name, english_name) in [("부록제목", ""), ("Untitled style", "Footnote")] {
        doc.header.styles.push(hwp_model::Style {
            name: name.into(),
            english_name: english_name.into(),
            ..Default::default()
        });
    }
    let map = paper_map::inspect(&doc, "0".repeat(64));
    let appendix = &map.roles[&PaperRole::AppendixHeading];
    assert_eq!(appendix.style.body_paragraphs, 0);
    assert_eq!(appendix.confidence, Confidence::High);
    assert_eq!(map.roles[&PaperRole::Footnote].confidence, Confidence::Low);
}

#[test]
fn paper_inspect_breaks_an_exact_name_tie_only_with_a_single_used_style() {
    let mut doc = sample_template();
    let title = doc.sections[0].paragraphs[0].style;
    let alternative = hwp_model::StyleId(doc.header.styles.len() as u16);
    doc.header.styles.push(hwp_model::Style {
        name: "한글제목".into(),
        ..Default::default()
    });

    // Establish that the alternative is independently High even when unused,
    // so the first tie below really competes with the used original.
    let original_name = std::mem::take(&mut doc.header.styles[title.0 as usize].name);
    let map = paper_map::inspect(&doc, "0".repeat(64));
    assert_eq!(
        map.roles
            .get(&PaperRole::Title)
            .map(|proposal| (proposal.style.id, proposal.confidence)),
        Some((alternative.0 as usize, Confidence::High))
    );
    doc.header.styles[title.0 as usize].name = original_name;

    let map = paper_map::inspect(&doc, "0".repeat(64));
    assert_eq!(
        map.roles
            .get(&PaperRole::Title)
            .map(|proposal| (proposal.style.id, proposal.confidence)),
        Some((title.0 as usize, Confidence::High))
    );

    doc.sections[0].paragraphs[1].style = alternative;
    let map = paper_map::inspect(&doc, "0".repeat(64));
    assert!(map.missing.contains(&PaperRole::Title));
}

#[test]
fn paper_inspect_missing_template_names_the_path_and_next_step() {
    let input = temp_path::TempPath::new("ahwp-paper", "missing.hwp");
    let output = run_inspect(&input, None);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains(&format!("파일을 열 수 없습니다: {}", input.display())),
        "{stderr}"
    );
    assert!(stderr.contains("양식 경로와 읽기 권한을 확인"), "{stderr}");
}

#[test]
fn paper_inspect_keeps_blank_and_layout_only_paragraphs_in_the_body_range() {
    let mut original = sample_template();
    let cold = original.sections[0].paragraphs[0]
        .controls
        .iter()
        .find(|control| matches!(control, Control::Generic(generic) if &generic.ctrl_id == b"cold"))
        .expect("column definition")
        .clone();
    let secd = Control::SectionDef(hwp_model::SectionDef {
        data: Vec::new(),
        page: None,
        extras: Vec::new(),
        secpr_raw_children: Vec::new(),
        secpr_xmlns: Vec::new(),
        footnote_shape_raw: None,
        endnote_shape_raw: None,
        page_border_fills_raw: Vec::new(),
    });

    for controls in [vec![], vec![cold.clone()], vec![secd.clone()]] {
        let mut doc = original.clone();
        doc.sections[0].paragraphs.insert(
            12,
            Paragraph {
                controls,
                ..Default::default()
            },
        );
        let map = paper_map::inspect(&doc, "0".repeat(64));
        assert_eq!(
            map.sample_body,
            Some(paper_map::BodyRange {
                section: 0,
                start: 11,
                end_exclusive: 23
            })
        );

        doc.sections[0].paragraphs[12]
            .chars
            .push(HwpChar::Text('X'));
        assert!(
            paper_map::inspect(&doc, "0".repeat(64))
                .sample_body
                .is_none()
        );
    }
    let another_body_para = original.sections[0].paragraphs[11].clone();
    original.sections.push(hwp_model::Section {
        paragraphs: vec![another_body_para],
        ..Default::default()
    });
    assert!(
        paper_map::inspect(&original, "0".repeat(64))
            .sample_body
            .is_none()
    );
}

#[test]
fn paper_inspect_wrong_format_names_the_template_instead_of_its_snapshot() {
    let input = temp_path::TempPath::new("ahwp-paper", "wrong-format.hwp");
    std::fs::write(&input, b"not a journal template").unwrap();
    let output = run_inspect(&input, None);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(stderr.contains(&*input.to_string_lossy()), "{stderr}");
    assert!(
        stderr.contains("HWP 5.0(.hwp) 또는 HWPX(.hwpx)"),
        "{stderr}"
    );
    assert!(!stderr.contains("input.snapshot"), "{stderr}");
}

/// A password-protected template is already HWP, so the refusal names the protection and a step
/// that works (`paper inspect` takes no password), never the format hint or `--password-stdin`.
#[test]
fn paper_inspect_encrypted_template_names_the_protection_and_a_working_step() {
    use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
    let input = temp_path::TempPath::new("ahwp-paper", "protected.hwp");
    let created = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .arg("new")
        .arg("-o")
        .arg(&*input)
        .output()
        .unwrap();
    assert!(created.status.success(), "base template creation failed");
    // Mark the HWP 5.0 FileHeader as password-encrypted (attribute bit 1, EncryptVersion 4).
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&*input)
        .unwrap();
    let mut cfb = cfb::CompoundFile::open(file).unwrap();
    let mut header = Vec::new();
    cfb.open_stream("/FileHeader")
        .unwrap()
        .read_to_end(&mut header)
        .unwrap();
    let attributes = u32::from_le_bytes(header[36..40].try_into().unwrap()) | (1 << 1);
    header[36..40].copy_from_slice(&attributes.to_le_bytes());
    header[44..48].copy_from_slice(&4u32.to_le_bytes());
    let mut stream = cfb.open_stream("/FileHeader").unwrap();
    stream.seek(SeekFrom::Start(0)).unwrap();
    stream.write_all(&header).unwrap();
    drop(stream);
    cfb.flush().unwrap();
    drop(cfb);

    let output = run_inspect(&input, None);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(stderr.contains(&*input.to_string_lossy()), "{stderr}");
    assert!(
        stderr.contains("암호로 보호되어"),
        "names the cause: {stderr}"
    );
    assert!(
        stderr.contains("암호를 해제해 저장한 뒤 다시 실행하세요"),
        "gives a working next step: {stderr}"
    );
    assert!(!stderr.contains("--password-stdin"), "{stderr}");
    assert!(
        !stderr.contains("HWP 5.0(.hwp) 또는 HWPX(.hwpx)"),
        "{stderr}"
    );
}

/// Runs `paper inspect -o map.json` on a legacy template and asserts the refusal: a failure that
/// names the supported formats and the conversion step, with no map written (#768).
fn assert_legacy_refused(name: &str, bytes: &[u8], label: &str) {
    let input = temp_path::TempPath::new("ahwp-paper-legacy", name);
    std::fs::write(&input, bytes).unwrap();
    let map = temp_path::TempPath::new("ahwp-paper-legacy", &format!("{name}.map.json"));
    let output = run_inspect(&input, Some(&map));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "{label}: a legacy template must be refused"
    );
    assert!(
        stderr.contains("HWP 5.0(.hwp) 또는 HWPX(.hwpx)여야 합니다")
            && stderr.contains(label)
            && stderr.contains("ahwp convert"),
        "{label}: {stderr}"
    );
    assert!(output.stdout.is_empty(), "{label}: no map on stdout");
    assert!(!map.exists(), "{label}: no map file is written");
}

#[test]
fn paper_inspect_refuses_an_hml_template_before_publishing_a_map() {
    let hml = r#"<?xml version="1.0" encoding="UTF-8" standalone="no"?>
<HWPML Version="2.8" SubVersion="8.0.0.0" Style2="embed">
<HEAD SecCnt="1"></HEAD>
<BODY><SECTION Id="0"><P><TEXT CharShape="0"><CHAR>본문</CHAR></TEXT></P></SECTION></BODY>
</HWPML>"#;
    assert_legacy_refused("template.hml", hml.as_bytes(), "HWPML(.hml)");
}

#[test]
fn paper_inspect_refuses_an_hwp3_template_before_publishing_a_map() {
    let mut bytes = hwp3_support::prefix(false);
    hwp3_support::shapes(&mut bytes);
    hwp3_support::text_list(&mut bytes, &[0xd065, 0x8b69]);
    assert_legacy_refused("template.hwp", &bytes, "HWP 3.x");
}

/// #603: a synthetic manuscript on the sample template with a populated summary, an author
/// block, an affiliation, an acknowledgement and an author email in an unmapped body paragraph.
fn anonymize_manuscript() -> Document {
    let mut doc = sample_template();
    doc.metadata.author = Some("홍길동".into());
    doc.metadata.title = Some("홍길동의 도시 바람 연구".into());
    doc.metadata.description = Some("심사 전 초안".into());
    let set = |doc: &mut Document, role: PaperRole, text: &str| {
        let index = PaperRole::ALL.iter().position(|&r| r == role).unwrap();
        doc.sections[0].paragraphs[index].chars = text.chars().map(HwpChar::Text).collect();
    };
    set(&mut doc, PaperRole::Author, "홍길동 · 김철수");
    set(&mut doc, PaperRole::AuthorEn, "Gildong Hong, Cheolsu Kim");
    set(&mut doc, PaperRole::Affiliation, "모형대학교 환경자료학과");
    set(
        &mut doc,
        PaperRole::Acknowledgement,
        "이 연구는 홍길동이 받은 연구비로 수행했다.",
    );
    set(
        &mut doc,
        PaperRole::Body,
        "문의: hong@example.com, 결과는 표와 같다.",
    );
    doc
}

const ANON_NAMES: &str = "홍길동,김철수,Gildong Hong,hong@example.com";

fn run_anonymize(args: &[&std::ffi::OsStr]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["paper", "anonymize"])
        .args(args)
        .output()
        .unwrap()
}

fn anonymize_inputs(tag: &str) -> (temp_path::TempPath, temp_path::TempPath) {
    let input = temp_path::TempPath::new("ahwp-anon", &format!("{tag}-manuscript.hwp"));
    let map = temp_path::TempPath::new("ahwp-anon", &format!("{tag}-map.json"));
    hwp5::write::write_document(&anonymize_manuscript(), &input, &Default::default()).unwrap();
    let inspected = run_inspect(&input, Some(&map));
    assert!(
        inspected.status.success(),
        "{}",
        String::from_utf8_lossy(&inspected.stderr)
    );
    (input, map)
}

#[test]
fn paper_anonymize_accepts_a_person_reviewed_map_role() {
    let (input, map) = anonymize_inputs("reviewed-evidence");
    let mut map_json: Value = serde_json::from_slice(&std::fs::read(&map).unwrap()).unwrap();
    map_json["roles"]["author"]["confidence"] = Value::String("high".to_owned());
    map_json["roles"]["author"]["evidence"] = Value::String("reviewed".to_owned());
    std::fs::write(&map, serde_json::to_vec_pretty(&map_json).unwrap()).unwrap();

    let output = run_anonymize(&[
        input.as_os_str(),
        "--map".as_ref(),
        map.as_os_str(),
        "--names".as_ref(),
        ANON_NAMES.as_ref(),
        "--json".as_ref(),
    ]);
    let report = report_of(&output);
    assert_report_schema(&report);
    assert_eq!(output.status.code(), Some(1), "{report:#}");
    assert_eq!(report["unresolved_roles"], serde_json::json!([]));
    assert!(
        kinds(&report)
            .iter()
            .any(|kind| kind == "role_paragraph:author")
    );
}

fn report_of(output: &std::process::Output) -> Value {
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("no report: {}", String::from_utf8_lossy(&output.stderr)))
}

fn kinds(report: &Value) -> Vec<String> {
    report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let detail = f["field"]
                .as_str()
                .or(f["role"].as_str())
                .map(|d| format!(":{d}"))
                .unwrap_or_default();
            format!("{}{detail}", f["kind"].as_str().unwrap())
        })
        .collect()
}

fn assert_report_schema(report: &Value) {
    let schema: Value = serde_json::from_str(include_str!(
        "../../../schemas/anonymize-report-v1.schema.json"
    ))
    .unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    assert!(
        validator.is_valid(report),
        "{:?}",
        validator.iter_errors(report).collect::<Vec<_>>()
    );
}

/// AC2: without -o the command writes nothing, exits 1 and lists every finding.
#[test]
fn paper_anonymize_without_output_lists_every_finding_and_writes_nothing() {
    let (source, map) = anonymize_inputs("t1");
    // A private directory, so the "writes nothing" check sees no other test's files.
    let dir = std::env::temp_dir().join(format!("ahwp-anon-scan-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("manuscript.hwp");
    std::fs::copy(&source, &input).unwrap();
    let before = std::fs::read(&input).unwrap();
    let out = run_anonymize(&[
        input.as_os_str(),
        "--map".as_ref(),
        map.as_os_str(),
        "--names".as_ref(),
        ANON_NAMES.as_ref(),
        "--json".as_ref(),
    ]);
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report = report_of(&out);
    assert_report_schema(&report);
    let found = kinds(&report);
    for expected in [
        "summary:author",
        "summary:title",
        "summary:description",
        "role_paragraph:author",
        "role_paragraph:author_en",
        "role_paragraph:affiliation",
        "role_paragraph:acknowledgement",
        "literal",
    ] {
        assert!(
            found.iter().any(|k| k == expected),
            "{expected} in {found:?}"
        );
    }
    // The unmapped body email is a literal finding at the body paragraph's address.
    let body = PaperRole::ALL
        .iter()
        .position(|&r| r == PaperRole::Body)
        .unwrap();
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["kind"] == "literal"
                && f["needle"] == 3
                && f["address"] == format!("0.{body}"))
    );
    assert_eq!(report["output"], Value::Null);
    assert_eq!(std::fs::read(&input).unwrap(), before);
    let entries = std::fs::read_dir(&dir).unwrap().count();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(entries, 1, "a scan writes no file");
}

/// AC1: -o writes a scrubbed copy: empty author fields, none of the supplied names, valid
/// structure, the input unchanged, and exit 0 because nothing remains.
#[test]
fn paper_anonymize_writes_a_scrubbed_copy_without_the_supplied_names() {
    let (input, map) = anonymize_inputs("t2");
    let before = std::fs::read(&input).unwrap();
    let output = temp_path::TempPath::new("ahwp-anon", "review.hwp");
    let out = run_anonymize(&[
        input.as_os_str(),
        "--map".as_ref(),
        map.as_os_str(),
        "--names".as_ref(),
        ANON_NAMES.as_ref(),
        "-o".as_ref(),
        output.as_os_str(),
        "--json".as_ref(),
    ]);
    let report = report_of(&out);
    assert_report_schema(&report);
    assert_eq!(out.status.code(), Some(0), "{report:#}");
    assert_eq!(report["clean"], true);
    assert_eq!(
        std::fs::read(&input).unwrap(),
        before,
        "the input is never changed"
    );

    let ahwp = |args: &[&std::ffi::OsStr]| {
        Command::new(env!("CARGO_BIN_EXE_ahwp"))
            .args(args)
            .output()
            .unwrap()
    };
    let info = ahwp(&["info".as_ref(), "--json".as_ref(), output.as_os_str()]);
    assert!(info.status.success());
    let info: Value = serde_json::from_slice(&info.stdout).unwrap();
    let text = info.to_string();
    for name in ANON_NAMES.split(',') {
        assert!(!text.contains(name), "info still holds {name}: {text}");
        let grep = ahwp(&["grep".as_ref(), name.as_ref(), output.as_os_str()]);
        assert_eq!(grep.status.code(), Some(1), "grep finds {name}");
    }
    let validate = ahwp(&["validate".as_ref(), output.as_os_str()]);
    assert!(
        validate.status.success(),
        "{}",
        String::from_utf8_lossy(&validate.stdout)
    );
    // The body sentence around the removed email stays.
    let cat = ahwp(&["cat".as_ref(), output.as_os_str()]);
    assert!(String::from_utf8_lossy(&cat.stdout).contains("결과는 표와 같다"));
}

/// Document history is reported, and -o refuses rather than leave a name in it.
#[test]
fn paper_anonymize_reports_history_and_refuses_to_write_past_it() {
    let (input, _map) = anonymize_inputs("t3");
    {
        let mut file = cfb::open_rw(&input).unwrap();
        file.create_storage("/DocHistory").unwrap();
        let mut stream = file.create_stream("/DocHistory/HistoryLastDoc").unwrap();
        std::io::Write::write_all(&mut stream, b"synthetic history").unwrap();
    }
    let scan = run_anonymize(&[input.as_os_str(), "--json".as_ref()]);
    assert_eq!(scan.status.code(), Some(1));
    assert!(
        kinds(&report_of(&scan))
            .iter()
            .any(|k| k == "document_history")
    );
    let output = temp_path::TempPath::new("ahwp-anon", "history-review.hwp");
    // An existing destination survives a refused run byte for byte.
    std::fs::write(&output, b"previous review copy").unwrap();
    let out = run_anonymize(&[
        input.as_os_str(),
        "--names".as_ref(),
        ANON_NAMES.as_ref(),
        "-o".as_ref(),
        output.as_os_str(),
        "--json".as_ref(),
    ]);
    assert_eq!(out.status.code(), Some(1));
    let report = report_of(&out);
    assert!(report["output"].is_null());
    assert!(kinds(&report).iter().any(|kind| kind == "document_history"));
    assert!(String::from_utf8_lossy(&out.stderr).contains("document_history"));
    assert_eq!(
        std::fs::read(&output).unwrap(),
        b"previous review copy",
        "a refused run leaves the destination as it was"
    );
}

/// The file name finding, and --from reading names from front matter.
#[test]
fn paper_anonymize_flags_a_name_in_the_file_name_and_reads_front_matter() {
    let input = temp_path::TempPath::new("ahwp-anon", "홍길동_manuscript.hwp");
    hwp5::write::write_document(&anonymize_manuscript(), &input, &Default::default()).unwrap();
    let front = temp_path::TempPath::new("ahwp-anon", "paper.md");
    std::fs::write(
        &front,
        "---\nauthors:\n  - {name: 홍길동, email: hong@example.com}\n---\n# 본문\n",
    )
    .unwrap();
    let out = run_anonymize(&[
        input.as_os_str(),
        "--from".as_ref(),
        front.as_os_str(),
        "--json".as_ref(),
    ]);
    assert_eq!(out.status.code(), Some(1));
    let report = report_of(&out);
    assert_eq!(report["needles"], 2);
    assert!(kinds(&report).iter().any(|k| k == "file_name"));
}

/// A map role whose style is not in the manuscript under the same id and name could hide an
/// author block, so it fails the gate even with no other finding.
#[test]
fn paper_anonymize_fails_the_gate_on_an_unresolved_role() {
    let (_input, map) = anonymize_inputs("t5");
    let mut doc = sample_template();
    doc.metadata = Default::default();
    let author = PaperRole::ALL
        .iter()
        .position(|&r| r == PaperRole::Author)
        .unwrap();
    doc.header.styles[author].name = "renamed style".into();
    let input = temp_path::TempPath::new("ahwp-anon", "t5-renamed.hwp");
    hwp5::write::write_document(&doc, &input, &Default::default()).unwrap();
    let out = run_anonymize(&[
        input.as_os_str(),
        "--map".as_ref(),
        map.as_os_str(),
        "--json".as_ref(),
    ]);
    let report = report_of(&out);
    assert_report_schema(&report);
    assert_eq!(report["unresolved_roles"], serde_json::json!(["author"]));
    assert_eq!(report["clean"], false, "{report:#}");
    assert_eq!(out.status.code(), Some(1), "{report:#}");
}

/// Reads one HWP5 stream of `path`, or `None` when it is absent.
fn hwp5_stream(path: &Path, name: &str) -> Option<Vec<u8>> {
    let mut file = cfb::open(path).ok()?;
    let mut stream = file.open_stream(name).ok()?;
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut stream, &mut bytes).ok()?;
    Some(bytes)
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn holds(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// Blocker 1: the preview text is regenerated from the scrubbed model, so no supplied name
/// survives in PrvText, and the scan reports a name in an input's preview.
#[test]
fn paper_anonymize_regenerates_the_preview_without_the_names() {
    let (input, map) = anonymize_inputs("t6");
    let preview = hwp5_stream(&input, "/PrvText").expect("the writer stores a preview");
    assert!(
        holds(&preview, &utf16("홍길동")),
        "setup: the input preview names the author"
    );
    let scan = run_anonymize(&[
        input.as_os_str(),
        "--names".as_ref(),
        "홍길동".as_ref(),
        "--json".as_ref(),
    ]);
    assert!(kinds(&report_of(&scan)).iter().any(|k| k == "preview_text"));

    let output = temp_path::TempPath::new("ahwp-anon", "t6-review.hwp");
    let out = run_anonymize(&[
        input.as_os_str(),
        "--map".as_ref(),
        map.as_os_str(),
        "--names".as_ref(),
        ANON_NAMES.as_ref(),
        "-o".as_ref(),
        output.as_os_str(),
        "--json".as_ref(),
    ]);
    assert_eq!(out.status.code(), Some(0), "{:#}", report_of(&out));
    let preview = hwp5_stream(&output, "/PrvText").unwrap_or_default();
    for name in ANON_NAMES.split(',') {
        assert!(!holds(&preview, &utf16(name)), "PrvText still holds {name}");
    }
}

/// Blocker 2: an HWPX scrub edits text through the model, never the raw XML, so a string that
/// is both text and markup is removed from the text and leaves the markup intact.
#[test]
fn paper_anonymize_hwpx_touches_only_text() {
    let mut doc = anonymize_manuscript();
    // "PrIDRef" is both body text and part of section0.xml's paraPrIDRef/charPrIDRef names.
    let body = PaperRole::ALL
        .iter()
        .position(|&r| r == PaperRole::Body)
        .unwrap();
    doc.sections[0].paragraphs[body].chars = "결과는 PrIDRef 표와 같다."
        .chars()
        .map(HwpChar::Text)
        .collect();
    let input = temp_path::TempPath::new("ahwp-anon", "t7-manuscript.hwpx");
    hwpx::write_document(&doc, &input).unwrap();
    let output = temp_path::TempPath::new("ahwp-anon", "t7-review.hwpx");
    let out = run_anonymize(&[
        input.as_os_str(),
        "--names".as_ref(),
        "홍길동,PrIDRef".as_ref(),
        "-o".as_ref(),
        output.as_os_str(),
        "--json".as_ref(),
    ]);
    let report = report_of(&out);
    assert_eq!(out.status.code(), Some(0), "{report:#}");
    assert_eq!(report["scrubbed"]["removed_strings"], 2, "{report:#}");
    let validate = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["validate".as_ref(), output.as_os_str()])
        .output()
        .unwrap();
    assert!(
        validate.status.success(),
        "{}",
        String::from_utf8_lossy(&validate.stdout)
    );
    let cat = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["cat".as_ref(), output.as_os_str()])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&cat.stdout);
    assert!(
        !text.contains("홍길동") && !text.contains("PrIDRef") && text.contains("결과는  표와"),
        "{text}"
    );
    let mut package = hwpx::HwpxPackage::open(&output).unwrap();
    let section = package
        .read_entry_bounded("Contents/section0.xml", 1 << 24)
        .unwrap();
    let section = String::from_utf8(section).unwrap();
    assert!(
        section.contains("paraPrIDRef") && section.contains("charPrIDRef"),
        "the markup keeps its attribute names"
    );
}

/// Blocker 3: the command cleans up only the private directory it created; a look-alike entry
/// beside the destination survives.
#[test]
fn paper_anonymize_never_removes_files_it_did_not_create() {
    let (input, map) = anonymize_inputs("t8");
    let dir = std::env::temp_dir().join(format!("ahwp-anon-own-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let decoy = dir.join(".ahwp-anonymize-decoy.hwp");
    std::fs::write(&decoy, b"not ours").unwrap();
    let out = run_anonymize(&[
        input.as_os_str(),
        "--map".as_ref(),
        map.as_os_str(),
        "--names".as_ref(),
        ANON_NAMES.as_ref(),
        "-o".as_ref(),
        dir.join("review.hwp").as_os_str(),
    ]);
    let mut left: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    let decoy_kept = std::fs::read(&decoy).ok();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(decoy_kept.as_deref(), Some(&b"not ours"[..]));
    assert_eq!(left, [".ahwp-anonymize-decoy.hwp", "review.hwp"]);
}

/// Blockers 4 and 6: a name in a caption has no edit address, so the scan reports it as an
/// unsupported location, and a candidate the rescan rejects is never published nor replaces an
/// existing destination.
#[test]
fn paper_anonymize_reports_a_caption_and_keeps_the_destination() {
    let mut doc = anonymize_manuscript();
    let body = PaperRole::ALL
        .iter()
        .position(|&r| r == PaperRole::Body)
        .unwrap();
    let para = &mut doc.sections[0].paragraphs[body];
    para.chars.push(HwpChar::ExtCtrl {
        code: 11,
        ctrl_id: *b"gso ",
        payload: Vec::new(),
        ctrl_index: Some(para.controls.len() as u32),
    });
    para.controls.push(Control::Generic(GenericControl {
        ctrl_id: *b"gso ",
        data: Vec::new(),
        paragraph_lists: Vec::new(),
        extras: Vec::new(),
        raw_children: Vec::new(),
        gso_shapes: vec![hwp_model::ShapeGeom {
            placement: None,
            kind: hwp_model::ShapeKind::Rect,
            x: 0,
            y: 0,
            w: 3000,
            h: 1500,
            points: Vec::new(),
            fill: 0xFFFF_FFFF,
            fill_gradient: None,
            border_color: 0,
            border_width: 10,
            round_ratio: 0,
            border_style: 0,
            arrow_start: 0,
            arrow_end: 0,
            anchored: true,
            description: None,
            image_fill_dropped: false,
            text_margins: None,
            text_vert_align: None,
        }],
        equation: None,
        column_def: None,
        caption: Some(hwp_model::Caption {
            side: hwp_model::CaptionSide::Bottom,
            direction: hwp_model::CaptionDirection::Horizontal,
            gap: 200,
            width: None,
            last_width: 3000,
            paragraphs: vec![Paragraph {
                chars: "사진: 김철수".chars().map(HwpChar::Text).collect(),
                ..Paragraph::default()
            }],
        }),
        hwpx_raw_xml: None,
        chart: None,
        container_box: None,
    }));
    let input = temp_path::TempPath::new("ahwp-anon", "t9-manuscript.hwpx");
    hwpx::write_document(&doc, &input).unwrap();
    let scan = run_anonymize(&[
        input.as_os_str(),
        "--names".as_ref(),
        "김철수".as_ref(),
        "--json".as_ref(),
    ]);
    let report = report_of(&scan);
    assert_report_schema(&report);
    assert!(
        report["findings"].as_array().unwrap().iter().any(|f| {
            f["kind"] == "unsupported_location"
                && f["location"] == "caption"
                && f["address"] == format!("0.{body}")
                && f["needle"] == 0
        }),
        "{report:#}"
    );

    // The scrub cannot address a caption, so the copy would still name the author: -o refuses
    // and publishes nothing.
    let output = temp_path::TempPath::new("ahwp-anon", "t9-review.hwpx");
    let out = run_anonymize(&[
        input.as_os_str(),
        "--names".as_ref(),
        "김철수".as_ref(),
        "-o".as_ref(),
        output.as_os_str(),
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert!(!output.exists(), "nothing is published");

    // A candidate the rescan rejects (here: the destination's own name) is never published.
    let named = temp_path::TempPath::new("ahwp-anon", "t9-김철수-review.hwpx");
    std::fs::write(&named, b"previous review copy").unwrap();
    let out = run_anonymize(&[
        input.as_os_str(),
        "--names".as_ref(),
        "김철수".as_ref(),
        "-o".as_ref(),
        named.as_os_str(),
    ]);
    assert!(!out.status.success());
    assert_eq!(
        std::fs::read(&named).unwrap(),
        b"previous review copy",
        "a copy that still names someone is not published"
    );
}

/// Blocker 5: the description is cleared by policy, even with no names supplied.
#[test]
fn paper_anonymize_always_clears_the_description() {
    let mut doc = sample_template();
    doc.metadata = Default::default();
    doc.metadata.description = Some("심사 전 초안".into());
    let input = temp_path::TempPath::new("ahwp-anon", "t10-manuscript.hwp");
    hwp5::write::write_document(&doc, &input, &Default::default()).unwrap();
    let output = temp_path::TempPath::new("ahwp-anon", "t10-review.hwp");
    let out = run_anonymize(&[
        input.as_os_str(),
        "-o".as_ref(),
        output.as_os_str(),
        "--json".as_ref(),
    ]);
    let report = report_of(&out);
    assert!(
        !kinds(&report).iter().any(|k| k == "summary:description"),
        "{report:#}"
    );
    assert_eq!(out.status.code(), Some(0), "{report:#}");
}

/// Blocker 7: a shorter string inside a longer one is satisfied once the longer one removed it.
#[test]
fn paper_anonymize_accepts_overlapping_names() {
    let (input, map) = anonymize_inputs("t11");
    let output = temp_path::TempPath::new("ahwp-anon", "t11-review.hwp");
    let out = run_anonymize(&[
        input.as_os_str(),
        "--map".as_ref(),
        map.as_os_str(),
        "--names".as_ref(),
        "홍길동,길동,hong@example.com".as_ref(),
        "-o".as_ref(),
        output.as_os_str(),
        "--json".as_ref(),
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(report_of(&out)["clean"], true);
}

/// The human output names a supplied string by its index, never its value.
#[test]
fn paper_anonymize_human_output_carries_no_identifier() {
    let (input, _map) = anonymize_inputs("t12");
    let out = run_anonymize(&[input.as_os_str(), "--names".as_ref(), "김철수".as_ref()]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("식별자 #0"), "{stdout}");
    assert!(!stdout.contains("김철수"), "{stdout}");
}

/// A role paragraph that also carries the section definition cannot be deleted; it stays and is
/// reported, so -o refuses to publish (fails closed).
#[test]
fn paper_anonymize_keeps_and_reports_a_role_paragraph_holding_the_section_definition() {
    let (_source, map) = anonymize_inputs("t13");
    let mut doc = anonymize_manuscript();
    let author = PaperRole::ALL
        .iter()
        .position(|&r| r == PaperRole::Author)
        .unwrap();
    let author_style = doc.sections[0].paragraphs[author].style;
    let first = &mut doc.sections[0].paragraphs[0];
    assert!(
        first
            .controls
            .iter()
            .any(|c| matches!(c, Control::SectionDef(_))),
        "setup: paragraph 0 holds the section definition"
    );
    first.style = author_style;
    first.chars.retain(|c| !matches!(c, HwpChar::Text(_)));
    first.chars.extend("저자 블록".chars().map(HwpChar::Text));
    let input = temp_path::TempPath::new("ahwp-anon", "t13-manuscript.hwp");
    hwp5::write::write_document(&doc, &input, &Default::default()).unwrap();
    let output = temp_path::TempPath::new("ahwp-anon", "t13-review.hwp");
    let out = run_anonymize(&[
        input.as_os_str(),
        "--map".as_ref(),
        map.as_os_str(),
        "-o".as_ref(),
        output.as_os_str(),
        "--json".as_ref(),
    ]);
    let report = report_of(&out);
    assert_eq!(out.status.code(), Some(1), "{report:#}");
    assert!(
        report["findings"].as_array().unwrap().iter().any(|f| {
            f["kind"] == "role_paragraph" && f["role"] == "author" && f["address"] == "0.0"
        }),
        "{report:#}"
    );
    assert!(!output.exists(), "nothing is published");
}

/// A stored preview image cannot be read, so a scan reports it for HWP and HWPX alike.
#[test]
fn paper_anonymize_reports_an_unverified_preview_image() {
    let doc = anonymize_manuscript();
    let hwp = temp_path::TempPath::new("ahwp-anon", "t14-manuscript.hwp");
    hwp5::write::write_document(&doc, &hwp, &Default::default()).unwrap();
    {
        let mut file = cfb::open_rw(&hwp).unwrap();
        if !file.is_stream("/PrvImage") {
            let mut stream = file.create_stream("/PrvImage").unwrap();
            std::io::Write::write_all(&mut stream, b"\x89PNG synthetic").unwrap();
        }
    }
    let hwpx_plain = temp_path::TempPath::new("ahwp-anon", "t14-plain.hwpx");
    hwpx::write_document(&doc, &hwpx_plain).unwrap();
    let hwpx_path = temp_path::TempPath::new("ahwp-anon", "t14-manuscript.hwpx");
    {
        let mut source = zip::ZipArchive::new(std::fs::File::open(&hwpx_plain).unwrap()).unwrap();
        let mut out = zip::ZipWriter::new(std::fs::File::create(&hwpx_path).unwrap());
        let mut has_image = false;
        for i in 0..source.len() {
            let entry = source.by_index_raw(i).unwrap();
            has_image |= entry.name().unwrap().starts_with("Preview/PrvImage");
            out.raw_copy_file(entry).unwrap();
        }
        if !has_image {
            out.start_file(
                "Preview/PrvImage.png",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            std::io::Write::write_all(&mut out, b"\x89PNG synthetic").unwrap();
        }
        out.finish().unwrap();
    }
    for input in [&hwp, &hwpx_path] {
        let out = run_anonymize(&[input.as_os_str(), "--json".as_ref()]);
        let report = report_of(&out);
        assert_report_schema(&report);
        assert_eq!(out.status.code(), Some(1));
        assert!(
            kinds(&report).iter().any(|k| k == "preview_image"),
            "{report:#}"
        );
    }
}

#[test]
fn paper_anonymize_replaces_the_image_on_a_summary_only_hwp() {
    let mut doc = sample_template();
    doc.metadata.author = Some("Fictional Saver".into());
    let input = temp_path::TempPath::new("ahwp-anon", "summary-only.hwp");
    hwp5::write::write_document(&doc, &input, &Default::default()).unwrap();
    let previous = b"synthetic stale preview";
    hwp5::container::replace_stream(&input, "/PrvImage", previous).unwrap();
    let output = temp_path::TempPath::new("ahwp-anon", "summary-only-review.hwp");
    let run = run_anonymize(&[
        input.as_os_str(),
        "--names".as_ref(),
        "Fictional Saver".as_ref(),
        "-o".as_ref(),
        output.as_os_str(),
        "--json".as_ref(),
    ]);
    assert_eq!(
        run.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(report_of(&run)["clean"], true);
    assert_ne!(hwp5_stream(&output, "/PrvImage").unwrap(), previous);
    assert!(!holds(&std::fs::read(&output).unwrap(), previous));
    assert_eq!(hwp5_stream(&input, "/PrvImage").unwrap(), previous);
}

#[test]
fn paper_anonymize_finds_encoded_and_cdata_identifiers_in_package_xml() {
    let source = temp_path::TempPath::new("ahwp-anon", "ancillary-source.hwpx");
    hwpx::write_document(&sample_template(), &source).unwrap();
    let input = temp_path::TempPath::new("ahwp-anon", "ancillary-input.hwpx");
    let mut base = zip::ZipArchive::new(std::fs::File::open(&source).unwrap()).unwrap();
    let mut writer = zip::ZipWriter::new(std::fs::File::create(&input).unwrap());
    for index in 0..base.len() {
        writer
            .raw_copy_file(base.by_index_raw(index).unwrap())
            .unwrap();
    }
    writer
        .start_file(
            "Contents/ancillary.xml",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
    std::io::Write::write_all(
        &mut writer,
        b"<entry><name>&#70;ictional Saver</name><name><![CDATA[Private Author]]></name></entry>",
    )
    .unwrap();
    writer.finish().unwrap();
    let run = run_anonymize(&[
        input.as_os_str(),
        "--names".as_ref(),
        "Fictional Saver,Private Author".as_ref(),
        "--json".as_ref(),
    ]);
    assert_eq!(run.status.code(), Some(1));
    let report = report_of(&run);
    let findings = report["findings"].as_array().unwrap();
    for needle in [0, 1] {
        assert!(
            findings
                .iter()
                .any(|finding| finding["kind"] == "stored_bytes" && finding["needle"] == needle),
            "{report}"
        );
    }
}

#[test]
fn paper_anonymize_reports_a_destination_identifier_without_echoing_it() {
    let input = temp_path::TempPath::new("ahwp-anon", "destination-input.hwp");
    hwp5::write::write_document(&sample_template(), &input, &Default::default()).unwrap();
    let output = temp_path::TempPath::new("ahwp-anon", "Fictional Saver.hwp");
    let run = run_anonymize(&[
        input.as_os_str(),
        "--names".as_ref(),
        "Fictional Saver".as_ref(),
        "-o".as_ref(),
        output.as_os_str(),
        "--json".as_ref(),
    ]);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(1), "{stderr}");
    assert!(!stderr.contains("Fictional Saver"), "{stderr}");
    assert!(stderr.contains("다른 -o"), "{stderr}");
    let report = report_of(&run);
    assert!(report["output"].is_null());
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["kind"] == "file_name" && f["needle"] == 0)
    );
    assert!(!output.exists());
}

fn hwpx_with_extra_entry(tag: &str, entry: &str, bytes: &[u8]) -> temp_path::TempPath {
    let source = temp_path::TempPath::new("ahwp-anon", &format!("{tag}-source.hwpx"));
    hwpx::write_document(&sample_template(), &source).unwrap();
    let input = temp_path::TempPath::new("ahwp-anon", &format!("{tag}-input.hwpx"));
    let mut base = zip::ZipArchive::new(std::fs::File::open(&source).unwrap()).unwrap();
    let mut writer = zip::ZipWriter::new(std::fs::File::create(&input).unwrap());
    for index in 0..base.len() {
        writer
            .raw_copy_file(base.by_index_raw(index).unwrap())
            .unwrap();
    }
    writer
        .start_file(entry, zip::write::SimpleFileOptions::default())
        .unwrap();
    std::io::Write::write_all(&mut writer, bytes).unwrap();
    writer.finish().unwrap();
    input
}

#[test]
fn paper_anonymize_does_not_publish_an_unverified_extra_preview() {
    let input = hwpx_with_extra_entry("extra-preview", "Preview/PrvImage.bmp", b"BM synthetic");
    let output = temp_path::TempPath::new("ahwp-anon", "extra-preview-review.hwpx");
    std::fs::write(&output, b"previous review").unwrap();
    let run = run_anonymize(&[
        input.as_os_str(),
        "-o".as_ref(),
        output.as_os_str(),
        "--json".as_ref(),
    ]);
    let report = report_of(&run);
    assert_eq!(run.status.code(), Some(1), "{report}");
    assert!(
        kinds(&report).iter().any(|kind| kind == "preview_image"),
        "{report}"
    );
    assert!(report["output"].is_null());
    assert_eq!(std::fs::read(&output).unwrap(), b"previous review");
}

#[test]
fn paper_anonymize_finds_a_decoded_bookmark_name_attribute() {
    let input = hwpx_with_extra_entry(
        "bookmark-name",
        "Contents/ancillary.xml",
        br#"<hp:bookmark xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph" name="Fictional &#83;aver"/>"#,
    );
    let run = run_anonymize(&[
        input.as_os_str(),
        "--names".as_ref(),
        "Fictional Saver".as_ref(),
        "--json".as_ref(),
    ]);
    let report = report_of(&run);
    assert_eq!(run.status.code(), Some(1), "{report}");
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| finding["kind"] == "stored_bytes" && finding["needle"] == 0),
        "{report}"
    );
}

#[test]
fn paper_anonymize_never_overwrites_the_map_or_front_matter() {
    let input = temp_path::TempPath::new("ahwp-anon", "alias-manuscript.hwp");
    let doc = hwp_convert::from_markdown("Ordinary manuscript text.");
    hwp5::write::write_document(&doc, &input, &Default::default()).unwrap();
    let map = temp_path::TempPath::new("ahwp-anon", "alias-map.json");
    assert!(run_inspect(&input, Some(&map)).status.success());
    let front = temp_path::TempPath::new("ahwp-anon", "alias-front.md");
    std::fs::write(&front, "---\nauthors: [{name: Fictional Saver}]\n---\n").unwrap();
    for (option, auxiliary) in [("--map", &map), ("--from", &front)] {
        let original = std::fs::read(auxiliary).unwrap();
        let run = run_anonymize(&[
            input.as_os_str(),
            option.as_ref(),
            auxiliary.as_os_str(),
            "-o".as_ref(),
            auxiliary.as_os_str(),
        ]);
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert_eq!(run.status.code(), Some(1), "{option}: {stderr}");
        assert!(
            stderr.contains("같은 파일") && stderr.contains("다른 출력 경로"),
            "{option}: {stderr}"
        );
        assert_eq!(std::fs::read(auxiliary).unwrap(), original);
    }
}

#[test]
fn paper_anonymize_refuses_deep_rdf_before_parsing() {
    let xml = format!("{}text{}", "<a>".repeat(140), "</a>".repeat(140));
    let input = hwpx_with_extra_entry("deep-rdf", "Contents/ancillary.rdf", xml.as_bytes());
    let run = run_anonymize(&[input.as_os_str(), "--json".as_ref()]);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(1), "{stderr}");
    assert!(run.stdout.is_empty());
    assert!(
        stderr.contains("저장된 스트림을 끝까지 읽지 못해"),
        "{stderr}"
    );
}

#[test]
fn paper_anonymize_finds_identifiers_in_package_entry_names() {
    let input = hwpx_with_extra_entry(
        "entry-name",
        "BinData/FictionalSaver.dat",
        b"ordinary payload",
    );
    let run = run_anonymize(&[
        input.as_os_str(),
        "--names".as_ref(),
        "FictionalSaver".as_ref(),
        "--json".as_ref(),
    ]);
    let report = report_of(&run);
    assert_eq!(run.status.code(), Some(1), "{report}");
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| finding["kind"] == "stored_bytes" && finding["needle"] == 0),
        "{report}"
    );
}

#[test]
fn paper_build_publishes_both_variants_on_the_journal_template() {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/samples");
    let template = samples.join("journal-template.hwp");
    let manuscript = samples.join("journal-manuscript.md");
    let map_path = temp_path::TempPath::new("ahwp-paper-build", "map.json");
    let (_, map) = parse_map(run_inspect(&template, Some(&map_path)));
    let schema: Value = serde_json::from_str(include_str!(
        "../../../schemas/paper-build-report-v1.schema.json"
    ))
    .unwrap();
    let schema = jsonschema::validator_for(&schema).unwrap();
    for variant in ["final", "review"] {
        let output = temp_path::TempPath::new("ahwp-paper-build", &format!("{variant}.hwp"));
        let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
            .args(["paper", "build", "--template"])
            .arg(&template)
            .arg("--map")
            .arg(&*map_path)
            .arg("--from")
            .arg(&manuscript)
            .args(["--variant", variant, "--report", "-o"])
            .arg(&*output)
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        let report: Value = serde_json::from_slice(&run.stdout).unwrap();
        assert!(schema.is_valid(&report), "{report}");
        assert_eq!(report["variant"], variant);
        for role in [
            "heading1",
            "heading2",
            "heading3",
            "heading4",
            "body",
            "table_text",
            "footnote",
        ] {
            assert!(report["roles_used"][role].as_u64().is_some(), "{report}");
        }
        let (_, built) = parse_map(run_inspect(&output, None));
        assert_eq!(built.sections.len(), map.sections.len());
        for (actual, expected) in built.sections.iter().zip(&map.sections) {
            assert_eq!(actual.page, expected.page);
            assert!(
                actual
                    .columns
                    .iter()
                    .map(|column| &column.definition)
                    .eq(expected.columns.iter().map(|column| &column.definition))
            );
        }

        let styles = Command::new(env!("CARGO_BIN_EXE_ahwp"))
            .arg("styles")
            .arg(&*output)
            .arg("--json")
            .output()
            .unwrap();
        assert!(
            styles.status.success(),
            "{}",
            String::from_utf8_lossy(&styles.stderr)
        );
        let styles: Value = serde_json::from_slice(&styles.stdout).unwrap();
        let heading = map.roles[&PaperRole::Heading1].style.id;
        assert!(
            !styles["styles"][heading]["used_by"]
                .as_array()
                .unwrap()
                .is_empty()
        );

        for text in [
            "가상저자 윤새벽",
            "Fictional Author Dawn Yun",
            "모형과학원",
            "dawn@example.invalid",
            "0000-0002-1825-0097",
            "합성 연구 기금의 가상 지원을 받았다.",
            "가상저자는 모형 자료를 연구한다.",
        ] {
            let grep = Command::new(env!("CARGO_BIN_EXE_ahwp"))
                .args(["grep", text])
                .arg(&*output)
                .output()
                .unwrap();
            assert_eq!(
                grep.status.code(),
                Some(i32::from(variant == "review")),
                "{variant} {text}: {}",
                String::from_utf8_lossy(&grep.stderr)
            );
        }
    }
}

#[test]
fn paper_build_reports_undefined_reference_line_in_the_original_manuscript() {
    let template = temp_path::TempPath::new("ahwp-paper-captions", "template.hwp");
    hwp5::write::write_document(&sample_template(), &template, &Default::default()).unwrap();
    let map_path = temp_path::TempPath::new("ahwp-paper-captions", "map.json");
    assert!(run_inspect(&template, Some(&map_path)).status.success());
    let manuscript = temp_path::TempPath::new("ahwp-paper-captions", "missing-ref.md");
    std::fs::write(
        &manuscript,
        "---\ntitle: Caption test\nauthors:\n  - name: Test Author\n---\nParagraph one.\n\n@fig:missing.\n",
    )
    .unwrap();
    let output = temp_path::TempPath::new("ahwp-paper-captions", "missing-ref.hwp");
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["paper", "build", "--template"])
        .arg(&*template)
        .arg("--map")
        .arg(&*map_path)
        .arg("--from")
        .arg(&*manuscript)
        .arg("-o")
        .arg(&*output)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("fig:missing"), "{stderr}");
    assert!(stderr.contains("source line 8"), "{stderr}");
    assert!(
        stderr.contains("define it with {#fig:missing} on a figure, table, equation or heading"),
        "{stderr}"
    );
    assert!(stderr.contains("correct the reference"), "{stderr}");
    assert!(
        !output.exists(),
        "undefined references must stop publication"
    );
}

#[test]
fn paper_build_bibliography_is_written_at_the_mapped_reference_position() {
    let (run, output) = run_paper_build_bibliography_case(
        "ahwp-paper-bib-position",
        1,
        false,
        "---\ntitle: Bibliography Position\nacknowledgement: ACKNOWLEDGEMENT_POSITION\n---\n\nA body citation [@alpha].\n",
        "references.json",
        r#"[
            {"id":"alpha","type":"article-journal","author":[{"family":"Smith","given":"Alice"}],"title":"Alpha Published Reference","container-title":"Example Journal","issued":{"date-parts":[[2024]]}},
            {"id":"unused","type":"article-journal","title":"Unused Reference"}
        ]"#,
    );
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{stderr}");

    let paragraphs = built_paragraph_texts(&output);
    let acknowledgement = paragraphs
        .iter()
        .position(|text| text == "ACKNOWLEDGEMENT_POSITION")
        .expect("acknowledgement exemplar should be filled");
    let heading = paragraphs
        .iter()
        .position(|text| text == "REFERENCE_LIST_HEADING")
        .expect("mapped reference heading should remain");
    let reference = paragraphs
        .iter()
        .position(|text| text.contains("Alpha Published Reference"))
        .expect("generated bibliography entry should be present");
    let appendix = paragraphs
        .iter()
        .position(|text| text == "APPENDIX_AFTER_REFERENCE_LIST")
        .expect("template back matter should remain");
    assert!(
        acknowledgement < heading && heading < reference && reference < appendix,
        "expected acknowledgement < mapped reference heading < generated list < appendix, got {paragraphs:?}"
    );
    assert!(
        stderr.contains("unused"),
        "uncited keys should be reported: {stderr}"
    );
    assert!(
        !paragraphs
            .iter()
            .any(|text| text.contains("Unused Reference")),
        "uncited entries should not be written: {paragraphs:?}"
    );
}

#[test]
fn paper_build_bibliography_removes_all_reference_exemplars() {
    let (run, output) = run_paper_build_bibliography_case(
        "ahwp-paper-bib-exemplars",
        2,
        false,
        "---\ntitle: Bibliography Exemplars\n---\n\nA body citation [@alpha].\n",
        "references.bib",
        "@article{alpha, author={Smith, Alice}, title={Alpha Published Reference}, journal={Example Journal}, year={2024}}",
    );
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );

    let text = built_paragraph_texts(&output).join("\n");
    assert!(!text.contains("TEMPLATE_REFERENCE_EXEMPLAR_1"), "{text}");
    assert!(!text.contains("TEMPLATE_REFERENCE_EXEMPLAR_2"), "{text}");
    assert!(text.contains("Alpha Published Reference"), "{text}");
}

#[test]
fn paper_build_bibliography_preserves_shared_reference_style_outside_the_exemplar_range() {
    let (run, output) = run_paper_build_bibliography_case(
        "ahwp-paper-bib-shared-style",
        1,
        true,
        "---\ntitle: Shared Reference Style\n---\n\nA body citation [@alpha].\n",
        "references.bib",
        "@article{alpha, author={Smith, Alice}, title={Alpha Published Reference}, journal={Example Journal}, year={2024}}",
    );
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );

    let paragraphs = built_paragraph_texts(&output);
    let appendix = paragraphs
        .iter()
        .position(|text| text == "APPENDIX_AFTER_REFERENCE_LIST")
        .expect("appendix should remain");
    let shared_style = paragraphs
        .iter()
        .position(|text| text == "SHARED_REFERENCE_STYLE_OUTSIDE_RANGE")
        .expect("same-style paragraph outside the mapped range should survive");
    assert!(appendix < shared_style, "{paragraphs:?}");
    assert!(
        !paragraphs
            .iter()
            .any(|text| text == "TEMPLATE_REFERENCE_EXEMPLAR_1"),
        "mapped exemplar should be replaced: {paragraphs:?}"
    );
}

#[test]
fn paper_build_bibliography_refuses_empty_formatted_references() {
    let (run, output) = run_paper_build_bibliography_case(
        "ahwp-paper-bib-empty",
        1,
        false,
        "---\ntitle: Empty Reference\n---\n\nA body citation [@empty].\n",
        "references.bib",
        "@misc{empty,}",
    );
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("empty"), "{stderr}");
    assert!(stderr.contains("no renderable reference text"), "{stderr}");
    assert!(!output.exists(), "empty references must stop publication");
}

#[test]
fn paper_build_bibliography_reports_undefined_key_and_source_line() {
    let (run, output) = run_paper_build_bibliography_case(
        "ahwp-paper-bib-undefined",
        1,
        false,
        "---\ntitle: Undefined Citation\n---\n\nCiting [@missing-key].\n",
        "references.bib",
        "@article{alpha, author={Smith, Alice}, title={Alpha}, year={2024}}",
    );
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("missing-key"), "{stderr}");
    assert!(stderr.contains("source line 5"), "{stderr}");
    assert!(
        !output.exists(),
        "undefined citations must stop publication"
    );
}

#[test]
fn paper_build_bibliography_renumbers_markers_after_section_reordering() {
    let (template, map) = paper_build_bibliography_template("ahwp-paper-bib-reordering", 1, false);
    let bibliography = temp_path::TempPath::new("ahwp-paper-bib-reordering", "references.bib");
    std::fs::write(
        &bibliography,
        "@article{alpha, author={Adams, Alice}, title={Alpha Reference}, journal={Example Journal}, year={2024}}\n@article{zeta, author={Zimmer, Zoe}, title={Zeta Reference}, journal={Example Journal}, year={2025}}",
    )
    .unwrap();
    let manuscripts = [
        (
            "first-order",
            "---\ntitle: Citation Order\n---\n\n# First section\nFirst cites [@alpha].\n\n# Second section\nSecond cites [@zeta].\n",
            ["First cites [1].", "Second cites [2]."],
            ["Alpha Reference", "Zeta Reference"],
        ),
        (
            "reordered",
            "---\ntitle: Citation Order\n---\n\n# Second section\nSecond cites [@zeta].\n\n# First section\nFirst cites [@alpha].\n",
            ["Second cites [1].", "First cites [2]."],
            ["Zeta Reference", "Alpha Reference"],
        ),
    ];

    for (name, source, expected_markers, expected_references) in manuscripts {
        let manuscript =
            temp_path::TempPath::new("ahwp-paper-bib-reordering", &format!("{name}.md"));
        std::fs::write(&manuscript, source).unwrap();
        let output = temp_path::TempPath::new("ahwp-paper-bib-reordering", &format!("{name}.hwp"));
        let run =
            run_paper_build_with_bibliography(&template, &map, &manuscript, &bibliography, &output);
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        let paragraphs = built_paragraph_texts(&output);
        let text = paragraphs.join("\n");
        for marker in expected_markers {
            assert!(text.contains(marker), "expected {marker:?} in {text:?}");
        }
        let references = paragraphs
            .iter()
            .filter(|paragraph| paragraph.contains(" Reference"))
            .collect::<Vec<_>>();
        assert_eq!(
            references.len(),
            expected_references.len(),
            "{references:?}"
        );
        for (reference, expected) in references.iter().zip(expected_references) {
            assert!(
                reference.contains(expected),
                "{reference:?} should contain {expected:?}"
            );
        }
        for (number, reference) in references.iter().enumerate() {
            assert!(
                reference.starts_with(&format!("[{}]", number + 1)),
                "{reference:?}"
            );
        }
    }
}

#[test]
fn paper_build_keeps_tab_indented_code_in_the_body_role() {
    let template =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/samples/journal-template.hwp");
    let map_path = temp_path::TempPath::new("ahwp-paper-captions", "tab-code-map.json");
    let (_, mut map) = parse_map(run_inspect(&template, Some(&map_path)));
    map.roles.remove(&PaperRole::Equation);
    std::fs::write(&map_path, serde_json::to_vec(&map).unwrap()).unwrap();

    let manuscript = temp_path::TempPath::new("ahwp-paper-captions", "tab-code.md");
    std::fs::write(
        &manuscript,
        "---\ntitle: Tab code\nauthors:\n  - name: Test Author\n---\n```make\n\tbuild:\n\t\techo ok\n```\n",
    )
    .unwrap();
    let output = temp_path::TempPath::new("ahwp-paper-captions", "tab-code.hwp");
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["paper", "build", "--template"])
        .arg(&*template)
        .arg("--map")
        .arg(&*map_path)
        .arg("--from")
        .arg(&*manuscript)
        .args(["--variant", "final", "-o"])
        .arg(&*output)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{stderr}");
    let document = hwp5::read_document(&output).unwrap().document;
    assert!(document.plain_text().contains("build:"));
}

#[test]
fn native_captions_survive_hwp_hwpx_hwp_conversion() {
    let directory = temp_path::TempPath::new("ahwp-paper-captions", "roundtrip-assets");
    std::fs::create_dir(&*directory).unwrap();
    image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 128, 255, 255]))
        .save(directory.join("figure.png"))
        .unwrap();
    let markdown = "![See @tbl:one](figure.png){#fig:one}\n\n| Item | Value |\n| --- | --- |\n| A | 1 |\nTable: Table caption {#tbl:one}\n";
    let labels = std::collections::HashMap::from([
        ("figure".to_owned(), "<Fig. {n}>".to_owned()),
        ("table".to_owned(), "<Table {n}>".to_owned()),
    ]);
    let placements = std::collections::HashMap::new();
    let (document, warnings, equation_numbers) =
        hwp_convert::from_markdown::from_paper_manuscript_blocks_report(
            markdown,
            &hwp_convert::MarkdownImportOptions {
                base_dir: Some(&directory),
                ..Default::default()
            },
            &hwp_convert::from_markdown::PaperMarkupOptions {
                caption_labels: &labels,
                caption_placements: &placements,
                caption_en_layout: hwp_convert::from_markdown::CaptionEnglishLayout::NextLine,
                number_by_section: false,
                native_caption_numbers: true,
                section_numbering: None,
                source_line_offset: 0,
            },
        )
        .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(equation_numbers.is_empty());

    let hwp = temp_path::TempPath::new("ahwp-paper-captions", "caption-source.hwp");
    hwp5::write::write_document(&document, &hwp, &Default::default()).unwrap();
    let read_hwp = hwp5::read_document(&hwp).unwrap().document;
    let hwpx = temp_path::TempPath::new("ahwp-paper-captions", "caption-roundtrip.hwpx");
    hwpx::write_document(&read_hwp, &hwpx).unwrap();
    let read_hwpx = hwpx::read_document(&hwpx).unwrap().document;
    let final_hwp = temp_path::TempPath::new("ahwp-paper-captions", "caption-final.hwp");
    hwp5::write::write_document(&read_hwpx, &final_hwp, &Default::default()).unwrap();
    let final_document = hwp5::read_document(&final_hwp).unwrap().document;

    let mut picture_caption = None;
    let mut table_caption = None;
    for control in final_document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .flat_map(|paragraph| &paragraph.controls)
    {
        match control {
            Control::Picture(picture) => picture_caption = picture.caption.as_ref(),
            Control::Table(table) => table_caption = table.caption.as_ref(),
            _ => {}
        }
    }
    let picture_caption = picture_caption.expect("figure caption survives");
    assert_eq!(picture_caption.side, hwp_model::CaptionSide::Bottom);
    assert_eq!(native_caption_number(picture_caption), Some((3, 1)));
    assert!(
        picture_caption.paragraphs[0]
            .plain_text()
            .contains("<Fig. 1> See <Table 1>")
    );
    let table_caption = table_caption.expect("table caption survives");
    assert_eq!(table_caption.side, hwp_model::CaptionSide::Top);
    assert_eq!(native_caption_number(table_caption), Some((4, 1)));
    assert!(
        table_caption.paragraphs[0]
            .plain_text()
            .contains("<Table 1> Table caption")
    );
}

#[test]
fn paper_build_without_native_caption_numbers_keeps_typed_captions_and_matches_false_setting() {
    let template =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/samples/journal-template.hwp");
    let map_path = temp_path::TempPath::new("ahwp-native-caption-baseline", "map.json");
    let (_, mut map) = parse_map(run_inspect(&template, Some(&map_path)));
    assert!(!map.native_caption_numbers);
    map.caption_label.insert(
        hwp_cli::paper_map::PaperCaptionRole::Figure,
        "<Fig. {n}>".to_owned(),
    );
    map.caption_label.insert(
        hwp_cli::paper_map::PaperCaptionRole::Table,
        "<Table {n}>".to_owned(),
    );
    let mut map_without_setting = serde_json::to_value(&map).unwrap();
    map_without_setting
        .as_object_mut()
        .unwrap()
        .remove("native_caption_numbers");
    let legacy_map: PaperMap = serde_json::from_value(map_without_setting.clone()).unwrap();
    assert!(!legacy_map.native_caption_numbers);
    let mut map_with_false = map_without_setting.clone();
    map_with_false
        .as_object_mut()
        .unwrap()
        .insert("native_caption_numbers".to_owned(), Value::Bool(false));

    let assets = temp_path::TempPath::new("ahwp-native-caption-baseline", "assets");
    std::fs::create_dir(&*assets).unwrap();
    image::RgbaImage::from_pixel(1, 1, image::Rgba([10, 20, 30, 255]))
        .save(assets.join("figure.png"))
        .unwrap();
    let manuscript = assets.join("manuscript.md");
    std::fs::write(
        &manuscript,
        "---\ntitle: Native caption baseline\nauthors:\n  - name: Test Author\n---\n\n![Figure one](figure.png){#fig:one}\n\n| Item | Value |\n| --- | --- |\n| A | 1 |\nTable: Table one {#tbl:one}\n",
    )
    .unwrap();
    let build = |map_value: &Value, output: &Path| {
        std::fs::write(&map_path, serde_json::to_vec(map_value).unwrap()).unwrap();
        Command::new(env!("CARGO_BIN_EXE_ahwp"))
            .args(["paper", "build", "--template"])
            .arg(&template)
            .arg("--map")
            .arg(&*map_path)
            .arg("--from")
            .arg(&manuscript)
            .args(["--variant", "final", "-o"])
            .arg(output)
            .output()
            .unwrap()
    };
    let absent_output = temp_path::TempPath::new("ahwp-native-caption-baseline", "absent.hwp");
    let run = build(&map_without_setting, &absent_output);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let absent_bytes = std::fs::read(&absent_output).unwrap();
    let absent_document = hwp5::read_document(&absent_output).unwrap().document;
    let mut figure_caption = None;
    let mut table_caption = None;
    for control in absent_document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .flat_map(|paragraph| &paragraph.controls)
    {
        match control {
            Control::Picture(picture)
                if picture.caption.as_ref().is_some_and(|caption| {
                    caption.paragraphs[0].own_text().contains("Figure one")
                }) =>
            {
                figure_caption = picture.caption.as_ref();
            }
            Control::Table(table)
                if table.caption.as_ref().is_some_and(|caption| {
                    caption.paragraphs[0].own_text().contains("Table one")
                }) =>
            {
                table_caption = table.caption.as_ref();
            }
            _ => {}
        }
    }
    let figure_caption = figure_caption.expect("typed figure caption");
    assert!(
        figure_caption.paragraphs[0]
            .own_text()
            .contains("<Fig. 1> Figure one")
    );
    assert_eq!(native_caption_number(figure_caption), None);
    let table_caption = table_caption.expect("typed table caption");
    assert!(
        table_caption.paragraphs[0]
            .own_text()
            .contains("<Table 1> Table one")
    );
    assert_eq!(native_caption_number(table_caption), None);

    let false_output = temp_path::TempPath::new("ahwp-native-caption-baseline", "false.hwp");
    let run = build(&map_with_false, &false_output);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let false_bytes = std::fs::read(&false_output).unwrap();
    assert_eq!(absent_bytes, false_bytes);
}

#[test]
fn paper_manuscript_block_report_keeps_math_disabled_by_default() {
    let markdown = "Dollar $x^2$ stays literal.\n\n$$y^2$$\n";
    let labels = std::collections::HashMap::new();
    let placements = std::collections::HashMap::new();
    let (document, warnings, equation_numbers) =
        hwp_convert::from_markdown::from_paper_manuscript_blocks_report(
            markdown,
            &hwp_convert::MarkdownImportOptions::default(),
            &hwp_convert::from_markdown::PaperMarkupOptions {
                caption_labels: &labels,
                caption_placements: &placements,
                caption_en_layout: hwp_convert::from_markdown::CaptionEnglishLayout::NextLine,
                number_by_section: false,
                native_caption_numbers: false,
                section_numbering: None,
                source_line_offset: 0,
            },
        )
        .unwrap();

    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(equation_numbers.is_empty());
    assert!(
        document
            .plain_text()
            .contains("Dollar $x^2$ stays literal.")
    );
    assert!(document.plain_text().contains("$$y^2$$"));
    assert!(
        !document
            .sections
            .iter()
            .flat_map(|section| &section.paragraphs)
            .flat_map(|paragraph| &paragraph.controls)
            .any(
                |control| matches!(control, Control::Generic(generic) if generic.equation.is_some())
            ),
        "math-off block reports must not emit equations"
    );
}

#[test]
fn paper_build_applies_caption_map_and_right_aligns_equation_numbers() {
    use hwp_cli::paper_map::{
        CaptionEnglishLayout, PaperCaptionPlacementRole, PaperCaptionRole, PaperCaptionSide,
    };

    let template = temp_path::TempPath::new("ahwp-paper-captions", "mapped-template.hwp");
    let mut template_document = sample_template();
    let title_sample = &mut template_document.sections[0].paragraphs[0];
    let mut layout_sample = title_sample.clone();
    let layout_style_id = u16::try_from(template_document.header.styles.len()).unwrap();
    let layout_char_shape = title_sample
        .char_shape_runs
        .first()
        .map(|(_, shape)| *shape)
        .unwrap_or_default();
    template_document.header.styles.push(hwp_model::Style {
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
    template_document.sections[0]
        .paragraphs
        .insert(0, layout_sample);
    hwp5::write::write_document(&template_document, &template, &Default::default()).unwrap();
    let map_path = temp_path::TempPath::new("ahwp-paper-captions", "mapped-map.json");
    let (_, mut map) = parse_map(run_inspect(&template, Some(&map_path)));
    map.native_caption_numbers = true;
    map.caption_label
        .insert(PaperCaptionRole::Figure, "[Figure {n}]".into());
    map.caption_label
        .insert(PaperCaptionRole::Table, "<Data {n}>".into());
    map.caption_placement
        .insert(PaperCaptionPlacementRole::Figure, PaperCaptionSide::Top);
    map.caption_placement
        .insert(PaperCaptionPlacementRole::Table, PaperCaptionSide::Bottom);
    map.caption_en_layout = CaptionEnglishLayout::SameLineBrackets;
    std::fs::write(&map_path, serde_json::to_vec(&map).unwrap()).unwrap();

    let directory = temp_path::TempPath::new("ahwp-paper-captions", "mapped-assets");
    std::fs::create_dir(&*directory).unwrap();
    image::RgbaImage::from_pixel(1, 1, image::Rgba([240, 30, 30, 255]))
        .save(directory.join("figure.png"))
        .unwrap();
    let manuscript = directory.join("manuscript.md");
    std::fs::write(
        &manuscript,
        "---\ntitle: Caption test\nauthors:\n  - name: Test Author\n---\n# Methods {#sec:methods}\n\n![Map figure](figure.png){#fig:map caption_en=\"Mapped figure\"}\n\n| Item | Value |\n| --- | --- |\n| A | 1 |\nTable: Map table {#tbl:map caption_en=\"Mapped table\"}\n\n$$x = 1$$ {#eq:energy}\n",
    )
    .unwrap();
    let output = temp_path::TempPath::new("ahwp-paper-captions", "mapped-built.hwp");
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["paper", "build", "--template"])
        .arg(&*template)
        .arg("--map")
        .arg(&*map_path)
        .arg("--from")
        .arg(&manuscript)
        .args(["--math", "latex"])
        .arg("-o")
        .arg(&*output)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );

    let document = hwp5::read_document(&output).unwrap().document;
    let mut figure_caption = None;
    let mut table_caption = None;
    for control in document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .flat_map(|paragraph| &paragraph.controls)
    {
        match control {
            Control::Picture(picture) => figure_caption = picture.caption.as_ref(),
            Control::Table(table) => table_caption = table.caption.as_ref(),
            _ => {}
        }
    }
    let figure_caption = figure_caption.expect("figure caption");
    assert_eq!(figure_caption.side, hwp_model::CaptionSide::Top);
    assert_eq!(native_caption_number(figure_caption), Some((3, 1)));
    assert!(
        figure_caption.paragraphs[0]
            .plain_text()
            .contains("[Figure 1] Map figure [Mapped figure]")
    );
    let table_caption = table_caption.expect("table caption");
    assert_eq!(table_caption.side, hwp_model::CaptionSide::Bottom);
    assert_eq!(native_caption_number(table_caption), Some((4, 1)));
    assert!(
        table_caption.paragraphs[0]
            .plain_text()
            .contains("<Data 1> Map table [Mapped table]")
    );

    let (equation_index, equation) = document.sections[0]
        .paragraphs
        .iter()
        .enumerate()
        .find(|(_, paragraph)| {
            paragraph.own_text().contains("(1)")
                && paragraph.controls.iter().any(|control| {
                    matches!(control, Control::Generic(generic)
                    if generic.equation.as_ref().is_some_and(|equation| {
                        equation.script == "x = 1"
                            && equation
                                .placement
                                .as_ref()
                                .is_some_and(|placement| placement.treat_as_char)
                    }))
                })
        })
        .expect("numbered equation paragraph");
    let paragraph_shape = &document.header.para_shapes[equation.para_shape.0 as usize];
    let tab_definition = &document.header.tab_stops[paragraph_shape.tab_def_id as usize];
    assert!(
        tab_definition
            .items
            .iter()
            .any(|item| item.kind == 1 && item.pos > 0),
        "{tab_definition:?}"
    );

    let layout_path = temp_path::TempPath::new("ahwp-paper-captions", "equation-layout.json");
    let raster = temp_path::TempPath::new("ahwp-paper-captions", "equation-render.png");
    let rendered = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["render"])
        .arg(&*output)
        .arg("-o")
        .arg(&*raster)
        .arg("--layout-json")
        .arg(&*layout_path)
        .output()
        .unwrap();
    assert!(
        rendered.status.success(),
        "{}",
        String::from_utf8_lossy(&rendered.stderr)
    );
    let layout: Value = serde_json::from_slice(&std::fs::read(&layout_path).unwrap()).unwrap();
    let id = hwp_convert::paragraph_id(
        &hwp_convert::SegmentPath {
            section: 0,
            indices: vec![equation_index],
        },
        equation,
    );
    let pages = layout["pages"].as_array().unwrap();
    let equation_row = pages
        .iter()
        .flat_map(|page| page["rows"].as_array().unwrap())
        .find(|row| row["id"] == id)
        .expect("equation paragraph layout row");
    let box_x1 = equation_row["box"]["x1"].as_f64().expect("equation box");
    let section = map
        .sections
        .iter()
        .find(|section| section.section == 0)
        .unwrap();
    let page = section.page.unwrap();
    let body_width = page.width.0 - page.margin_left.0 - page.margin_right.0 - page.gutter.0;
    let column = section
        .columns
        .iter()
        .rfind(|column| column.paragraph <= equation_index);
    let expected_column_width = column.map_or(body_width, |column| {
        let definition = &column.definition;
        let count = i32::from(definition.count).max(1);
        if definition.same_width {
            (body_width - definition.gap * (count - 1)) / count
        } else {
            let columns = definition.placed_columns(body_width).unwrap();
            columns.iter().map(|(_, width)| *width).min().unwrap()
        }
    });
    let expected_right_edge = (page.margin_left.0 + expected_column_width) as f64 / 100.0;
    assert!(
        (box_x1 - expected_right_edge).abs() < 1.0,
        "equation number should land at the mapped column's right edge: x1={box_x1}, expected={expected_right_edge}, row={equation_row}"
    );
}

#[test]
fn paper_build_falls_back_when_carried_header_and_footer_have_native_numbers() {
    let (template, map_path) =
        paper_build_native_caption_template("ahwp-carried-native-caption", |document, body| {
            add_carried_layout_number(document, body, *b"head", 3, 7);
            add_carried_layout_number(document, body, *b"foot", 4, 9);
        });
    let (stderr, built) =
        run_native_caption_test_build("ahwp-carried-native-caption", &template, &map_path);
    assert_typed_figure_fallback(&stderr, &built);
    assert_eq!(
        number_in_carried_layout(&built, *b"head"),
        Some((3, 7)),
        "the header figure number must remain carried"
    );
    assert_eq!(
        number_in_carried_layout(&built, *b"foot"),
        Some((4, 9)),
        "the footer table number must remain carried"
    );
}

fn assert_carried_nwno_falls_back(kind: u32, number: u16, prefix: &str) {
    let (template, map_path) = paper_build_native_caption_template(prefix, |document, body| {
        append_control(
            &mut document.sections[body.section].paragraphs[body.start],
            hwp_model::ctrl_char::PAGE_CONTROL,
            Control::Generic(test_number_control(*b"nwno", kind, number)),
        );
    });
    let (stderr, built) = run_native_caption_test_build(prefix, &template, &map_path);
    assert_typed_figure_fallback(&stderr, &built);
    let carried_reset = built
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .flat_map(|paragraph| &paragraph.controls)
        .any(|control| match control {
            Control::Generic(generic) if generic.ctrl_id == *b"nwno" => {
                generic_number(generic) == Some((kind, number))
            }
            _ => false,
        });
    assert!(carried_reset, "the carried nwno must remain in the output");
}

#[test]
fn paper_build_falls_back_for_a_carried_figure_number_reset() {
    assert_carried_nwno_falls_back(3, 7, "ahwp-carried-figure-nwno");
}

#[test]
fn paper_build_falls_back_for_a_carried_table_number_reset() {
    assert_carried_nwno_falls_back(4, 9, "ahwp-carried-table-nwno");
}

#[test]
fn paper_build_falls_back_for_a_retained_table_number_reset() {
    let prefix = "ahwp-retained-table-nwno";
    let (template, map_path) = paper_build_native_caption_template(prefix, |document, body| {
        let retained_index = document.sections[body.section]
            .paragraphs
            .iter()
            .enumerate()
            .find(|(index, _)| !(body.start..body.end_exclusive).contains(index))
            .map(|(index, _)| index)
            .expect("a retained template paragraph");
        append_control(
            &mut document.sections[body.section].paragraphs[retained_index],
            hwp_model::ctrl_char::PAGE_CONTROL,
            Control::Generic(test_number_control(*b"nwno", 4, 9)),
        );
    });
    let (stderr, built) = run_native_caption_test_build(prefix, &template, &map_path);
    assert_typed_figure_fallback(&stderr, &built);
    let retained_reset = built
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .flat_map(|paragraph| &paragraph.controls)
        .any(|control| match control {
            Control::Generic(generic) if generic.ctrl_id == *b"nwno" => {
                generic_number(generic) == Some((4, 9))
            }
            _ => false,
        });
    assert!(
        retained_reset,
        "the retained nwno must remain in the output"
    );
}

#[test]
fn paper_build_ignores_a_replaced_caption_and_page_number_reset() {
    let prefix = "ahwp-replaced-caption-page-nwno";
    let fragment = native_caption_fragment(prefix);
    let (template, map_path) =
        paper_build_native_caption_template(prefix, move |document, body| {
            append_control(
                &mut document.sections[body.section].paragraphs[body.start],
                hwp_model::ctrl_char::PAGE_CONTROL,
                Control::Generic(test_number_control(*b"nwno", 0, 7)),
            );
            add_sample_native_figure(document, body, fragment);
        });
    let (stderr, built) = run_native_caption_test_build(prefix, &template, &map_path);
    assert!(
        !stderr.contains("set native_caption_numbers to false"),
        "a replaced sample caption and PAGE reset must not trigger fallback: {stderr}"
    );
    let new_caption = new_figure_caption(&built).expect("new figure caption");
    let new_caption_text = new_caption.paragraphs[0].plain_text();
    assert!(
        new_caption_text.contains("<Fig. 1> New figure"),
        "unexpected new caption text: {new_caption_text:?}"
    );
    assert_eq!(native_caption_number(new_caption), Some((3, 1)));
    let new_table = new_table_caption(&built).expect("new table caption");
    assert_eq!(native_caption_number(new_table), Some((4, 1)));
    assert!(
        !built
            .sections
            .iter()
            .flat_map(|section| &section.paragraphs)
            .flat_map(|paragraph| &paragraph.controls)
            .any(|control| match control {
                Control::Picture(picture) => picture.caption.as_ref().is_some_and(|caption| {
                    caption.paragraphs[0].own_text().contains("Sample caption")
                }),
                _ => false,
            }),
        "the sample caption should have been removed with the body range"
    );
    let page_reset = built
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .flat_map(|paragraph| &paragraph.controls)
        .find_map(|control| match control {
            Control::Generic(generic) if generic.ctrl_id == *b"nwno" => generic_number(generic),
            _ => None,
        });
    assert_eq!(page_reset.map(|(kind, _)| kind), Some(0));
}

#[test]
fn paper_build_falls_back_for_a_document_figure_start_number() {
    let (template, map_path) =
        paper_build_native_caption_template("ahwp-document-figure-start-number", |document, _| {
            document.header.properties.start_numbers[3] = 2
        });
    let (stderr, built) =
        run_native_caption_test_build("ahwp-document-figure-start-number", &template, &map_path);
    assert_typed_figure_fallback(&stderr, &built);
}

#[test]
fn paper_build_falls_back_for_a_document_table_start_number() {
    let (template, map_path) =
        paper_build_native_caption_template("ahwp-document-table-start-number", |document, _| {
            document.header.properties.start_numbers[4] = 2
        });
    let (stderr, built) =
        run_native_caption_test_build("ahwp-document-table-start-number", &template, &map_path);
    assert_typed_figure_fallback(&stderr, &built);
}

#[test]
fn paper_build_falls_back_for_an_hwp_figure_section_start_number() {
    let (template, map_path) =
        paper_build_native_caption_template("ahwp-section-figure-start-number", |document, _| {
            set_hwp_section_caption_start(document, 18, 2)
        });
    let (stderr, built) =
        run_native_caption_test_build("ahwp-section-figure-start-number", &template, &map_path);
    assert_typed_figure_fallback(&stderr, &built);
}

#[test]
fn paper_build_falls_back_for_an_hwp_table_section_start_number() {
    let (template, map_path) =
        paper_build_native_caption_template("ahwp-section-table-start-number", |document, _| {
            set_hwp_section_caption_start(document, 20, 2)
        });
    let (stderr, built) =
        run_native_caption_test_build("ahwp-section-table-start-number", &template, &map_path);
    assert_typed_figure_fallback(&stderr, &built);
}

#[test]
fn paper_build_falls_back_for_an_hwpx_figure_section_start_number() {
    let (template, map_path) =
        paper_build_native_caption_hwpx_template("ahwp-hwpx-figure-section-start-number", "pic", 2);
    let (stderr, built) = run_native_caption_test_build(
        "ahwp-hwpx-figure-section-start-number",
        &template,
        &map_path,
    );
    assert_typed_figure_fallback(&stderr, &built);
}

#[test]
fn paper_build_falls_back_for_an_hwpx_table_section_start_number() {
    let (template, map_path) =
        paper_build_native_caption_hwpx_template("ahwp-hwpx-table-section-start-number", "tbl", 2);
    let (stderr, built) =
        run_native_caption_test_build("ahwp-hwpx-table-section-start-number", &template, &map_path);
    assert_typed_figure_fallback(&stderr, &built);
}

#[test]
fn paper_build_keeps_native_numbers_for_default_document_start_numbers() {
    let (template, map_path) = paper_build_native_caption_template(
        "ahwp-default-document-start-numbers",
        |document, _| {
            document.header.properties.start_numbers[3] = 0;
            document.header.properties.start_numbers[4] = 1;
        },
    );
    let (stderr, built) =
        run_native_caption_test_build("ahwp-default-document-start-numbers", &template, &map_path);
    assert!(
        !stderr.contains("set native_caption_numbers to false"),
        "default start values must not trigger fallback: {stderr}"
    );
    let caption = new_figure_caption(&built).expect("native figure caption");
    assert_eq!(native_caption_number(caption), Some((3, 1)));
    let table_caption = new_table_caption(&built).expect("native table caption");
    assert_eq!(native_caption_number(table_caption), Some((4, 1)));
}

#[test]
fn paper_build_falls_back_when_a_retained_template_has_a_native_caption_number() {
    use hwp_convert::from_markdown::{CaptionEnglishLayout, PaperMarkupOptions};

    let source_template =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/samples/journal-template.hwp");
    let mut template_document = hwp5::read_document(&source_template).unwrap().document;
    let labels = std::collections::HashMap::from([
        ("figure".to_owned(), "<Fig. {n}>".to_owned()),
        ("table".to_owned(), "<Table {n}>".to_owned()),
    ]);
    let placements = std::collections::HashMap::new();
    let assets = temp_path::TempPath::new("ahwp-native-caption-template", "assets");
    std::fs::create_dir(&*assets).unwrap();
    image::RgbaImage::from_pixel(1, 1, image::Rgba([10, 20, 30, 255]))
        .save(assets.join("figure.png"))
        .unwrap();
    let markdown = "![Retained figure](figure.png){#fig:retained}\n\n| Item | Value |\n| --- | --- |\n| A | 1 |\nTable: Existing {#tbl:existing}\n";
    let import_options = hwp_convert::MarkdownImportOptions {
        base_dir: Some(&assets),
        ..Default::default()
    };
    let (fragment, warnings, equation_numbers) =
        hwp_convert::from_markdown::from_paper_manuscript_blocks_report(
            markdown,
            &import_options,
            &PaperMarkupOptions {
                caption_labels: &labels,
                caption_placements: &placements,
                caption_en_layout: CaptionEnglishLayout::NextLine,
                number_by_section: false,
                native_caption_numbers: true,
                section_numbering: None,
                source_line_offset: 0,
            },
        )
        .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(equation_numbers.is_empty());
    let mut retained_figure = fragment.sections[0]
        .paragraphs
        .iter()
        .find(|paragraph| {
            paragraph
                .controls
                .iter()
                .any(|control| matches!(control, Control::Picture(_)))
        })
        .expect("synthetic picture paragraph")
        .clone();
    let mut retained_caption = fragment.sections[0]
        .paragraphs
        .iter()
        .find(|paragraph| {
            paragraph
                .controls
                .iter()
                .any(|control| matches!(control, Control::Table(_)))
        })
        .expect("synthetic table paragraph")
        .clone();
    let (para_shape, char_shape) = {
        let exemplar = &template_document.sections[0].paragraphs[0];
        (
            exemplar.para_shape,
            exemplar
                .char_shape_runs
                .first()
                .map(|(_, shape)| *shape)
                .unwrap_or_default(),
        )
    };
    let style_id = u16::try_from(template_document.header.styles.len()).unwrap();
    template_document.header.styles.push(hwp_model::Style {
        name: "Retained caption object".into(),
        para_shape,
        char_shape,
        ..Default::default()
    });
    for paragraph in [&mut retained_figure, &mut retained_caption] {
        paragraph.style = hwp_model::StyleId(style_id);
        paragraph.para_shape = para_shape;
        for (_, shape) in &mut paragraph.char_shape_runs {
            *shape = char_shape;
        }
    }
    let retained_picture = retained_figure
        .controls
        .iter_mut()
        .find_map(|control| match control {
            Control::Picture(picture) => Some(picture),
            _ => None,
        })
        .expect("retained picture control");
    set_caption_atno_flags(
        retained_picture
            .caption
            .as_mut()
            .expect("retained figure caption"),
        3,
        2 << 4,
    );
    let retained_table = retained_caption
        .controls
        .iter_mut()
        .find_map(|control| match control {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("retained table control");
    set_caption_atno_flags(
        retained_table
            .caption
            .as_mut()
            .expect("retained table caption"),
        4,
        1 << 12,
    );
    template_document.sections[0]
        .paragraphs
        .insert(0, retained_figure);
    template_document.sections[0]
        .paragraphs
        .insert(1, retained_caption);
    template_document.bin_streams.extend(fragment.bin_streams);

    let template = temp_path::TempPath::new("ahwp-native-caption-template", "retained.hwp");
    hwp5::write::write_document(&template_document, &template, &Default::default()).unwrap();
    let map_path = temp_path::TempPath::new("ahwp-native-caption-template", "map.json");
    let (_, mut map) = parse_map(run_inspect(&template, Some(&map_path)));
    map.native_caption_numbers = true;
    map.caption_label.insert(
        hwp_cli::paper_map::PaperCaptionRole::Figure,
        "<Fig. {n}>".into(),
    );
    std::fs::write(&map_path, serde_json::to_vec(&map).unwrap()).unwrap();

    let manuscript = assets.join("manuscript.md");
    std::fs::write(
        &manuscript,
        "---\ntitle: Native caption fallback\nauthors:\n  - name: Test Author\n---\n\n![New figure](figure.png){#fig:new}\n",
    )
    .unwrap();
    for (language, warning_fragment) in [
        (
            "en",
            "Remove or replace the template's native number or counter start, or set native_caption_numbers to false.",
        ),
        (
            "ko",
            "양식의 네이티브 번호나 번호 시작 설정을 제거하거나 교체하세요. 또는 native_caption_numbers를 false로 설정하세요.",
        ),
    ] {
        let output = temp_path::TempPath::new("ahwp-native-caption-template", "built.hwp");
        let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
            .env("HWP_LANG", language)
            .args(["paper", "build", "--template"])
            .arg(&*template)
            .arg("--map")
            .arg(&*map_path)
            .arg("--from")
            .arg(&manuscript)
            .args(["--variant", "final", "-o"])
            .arg(&*output)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(run.status.success(), "{stderr}");
        assert!(
            stderr.contains(warning_fragment),
            "expected actionable fallback notice: {stderr}"
        );

        let built = hwp5::read_document(&output).unwrap().document;
        let mut new_figure_caption = None;
        let mut retained_figure_number = false;
        let mut retained_figure_candidates = Vec::new();
        let mut retained_table_number = false;
        for control in built
            .sections
            .iter()
            .flat_map(|section| &section.paragraphs)
            .flat_map(|paragraph| &paragraph.controls)
        {
            match control {
                Control::Picture(picture)
                    if picture.caption.as_ref().is_some_and(|caption| {
                        caption.paragraphs[0].own_text().contains("New figure")
                    }) =>
                {
                    new_figure_caption = picture.caption.as_ref();
                }
                Control::Picture(picture) => {
                    if let Some(caption) = &picture.caption {
                        let text = caption
                            .paragraphs
                            .first()
                            .map(hwp_model::Paragraph::own_text)
                            .unwrap_or_default();
                        if text.contains("Retained figure") {
                            let number = native_caption_number(caption);
                            retained_figure_candidates.push((text, number));
                            retained_figure_number |= number == Some((0x23, 1));
                        }
                    }
                }
                Control::Table(table)
                    if table.caption.as_ref().is_some_and(|caption| {
                        native_caption_number(caption) == Some((0x1004, 1))
                    }) =>
                {
                    retained_table_number = true;
                }
                _ => {}
            }
        }
        let caption = new_figure_caption.expect("new figure caption");
        assert!(
            caption.paragraphs[0]
                .own_text()
                .contains("<Fig. 1> New figure")
        );
        assert_eq!(native_caption_number(caption), None);
        assert!(
            retained_table_number,
            "template's native table caption remains"
        );
        assert!(
            retained_figure_number,
            "template's formatted native figure caption remains; found {retained_figure_candidates:?}"
        );
    }
}

#[test]
fn paper_build_reports_typed_number_fallbacks_for_unsafe_caption_labels() {
    use hwp_cli::paper_map::PaperCaptionRole;

    let template =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/samples/journal-template.hwp");
    let map_path = temp_path::TempPath::new("ahwp-native-caption-fallbacks", "map.json");
    let (_, base_map) = parse_map(run_inspect(&template, Some(&map_path)));
    let assets = temp_path::TempPath::new("ahwp-native-caption-fallbacks", "assets");
    std::fs::create_dir(&*assets).unwrap();
    image::RgbaImage::from_pixel(1, 1, image::Rgba([50, 70, 90, 255]))
        .save(assets.join("figure.png"))
        .unwrap();
    let manuscript = assets.join("manuscript.md");
    std::fs::write(
        &manuscript,
        "---\ntitle: Native caption fallback\nauthors:\n  - name: Test Author\n---\n\n![New figure](figure.png){#fig:new}\n",
    )
    .unwrap();

    for (number_by_section, label, language, warning_fragment, remedy_fragment, expected) in [
        (
            true,
            "<Fig. {n}>",
            "en",
            "number_by_section",
            "Turn off number_by_section",
            "<Fig. 1>",
        ),
        (
            false,
            "Figure",
            "en",
            "exactly one {n}",
            "Use exactly one {n} in caption_label",
            "Figure",
        ),
        (
            false,
            "Figure {n}/{n}",
            "en",
            "exactly one {n}",
            "Use exactly one {n} in caption_label",
            "Figure 1/1",
        ),
        (
            true,
            "<Fig. {n}>",
            "ko",
            "섹션마다 번호를 다시 매깁니다",
            "number_by_section을 끄거나 native_caption_numbers를 false로 설정하세요",
            "<Fig. 1>",
        ),
    ] {
        let mut map = base_map.clone();
        map.native_caption_numbers = true;
        map.number_by_section = number_by_section;
        map.caption_label
            .insert(PaperCaptionRole::Figure, label.to_owned());
        std::fs::write(&map_path, serde_json::to_vec(&map).unwrap()).unwrap();
        let output = temp_path::TempPath::new("ahwp-native-caption-fallbacks", "built.hwp");
        let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
            .env("HWP_LANG", language)
            .args(["paper", "build", "--template"])
            .arg(&template)
            .arg("--map")
            .arg(&*map_path)
            .arg("--from")
            .arg(&manuscript)
            .args(["--variant", "final", "-o"])
            .arg(&*output)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(run.status.success(), "{stderr}");
        assert!(
            stderr.contains(warning_fragment),
            "expected fallback warning {warning_fragment:?}: {stderr}"
        );
        assert!(
            stderr.contains(remedy_fragment),
            "expected actionable fallback remedy {remedy_fragment:?}: {stderr}"
        );
        let built = hwp5::read_document(&output).unwrap().document;
        let caption = built
            .sections
            .iter()
            .flat_map(|section| &section.paragraphs)
            .flat_map(|paragraph| &paragraph.controls)
            .find_map(|control| match control {
                Control::Picture(picture) => picture
                    .caption
                    .as_ref()
                    .filter(|caption| caption.paragraphs[0].own_text().contains("New figure")),
                _ => None,
            })
            .expect("new figure caption");
        assert!(caption.paragraphs[0].own_text().contains(expected));
        assert_eq!(native_caption_number(caption), None);
    }
}

#[test]
fn paper_build_section_references_match_template_heading_numbers() {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/samples");
    let template = samples.join("journal-template.hwp");
    let source = samples.join("journal-manuscript.md");
    let mut markdown = std::fs::read_to_string(source).unwrap();
    markdown = markdown
        .replace("# 관측 개요", "# 관측 개요 {#sec:introduction}")
        .replace("## 관측 방법", "## 관측 방법 {#sec:method}");
    markdown.push_str("\nSee @sec:introduction and @sec:method.\n");

    let manuscript = temp_path::TempPath::new("ahwp-paper-build", "section-refs.md");
    std::fs::write(&manuscript, markdown).unwrap();
    let map_path = temp_path::TempPath::new("ahwp-paper-build", "section-refs-map.json");
    let (_, map) = parse_map(run_inspect(&template, Some(&map_path)));
    let output = temp_path::TempPath::new("ahwp-paper-build", "section-refs.hwp");
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["paper", "build", "--template"])
        .arg(&template)
        .arg("--map")
        .arg(&*map_path)
        .arg("--from")
        .arg(&*manuscript)
        .arg("-o")
        .arg(&*output)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );

    let document = hwp5::read_document(&output).unwrap().document;
    let paragraphs = document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .collect::<Vec<_>>();
    let heading_text = |role, title: &str| {
        paragraphs
            .iter()
            .find(|paragraph| {
                paragraph.style.0 == map.roles[&role].style.id as u16
                    && paragraph.own_text().contains(title)
            })
            .unwrap()
            .own_text()
    };
    let reference_value = |heading: &str, title: &str| {
        let first = heading.split_whitespace().next().unwrap_or_default();
        if first.bytes().any(|byte| byte.is_ascii_digit()) {
            first.to_owned()
        } else {
            title.to_owned()
        }
    };
    let introduction = heading_text(PaperRole::Heading1, "관측 개요");
    let method = heading_text(PaperRole::Heading2, "관측 방법");
    let expected = format!(
        "See {} and {}.",
        reference_value(&introduction, "관측 개요"),
        reference_value(&method, "관측 방법")
    );
    assert!(
        paragraphs
            .iter()
            .any(|paragraph| paragraph.own_text().contains(&expected)),
        "expected {expected:?} in {:?}",
        paragraphs
            .iter()
            .map(|paragraph| paragraph.own_text())
            .collect::<Vec<_>>()
    );
}

#[test]
fn paper_build_keeps_tabbed_code_in_the_body_role() {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/samples");
    let template = samples.join("journal-template.hwp");
    let map_path = temp_path::TempPath::new("ahwp-paper-build", "tabbed-code-map.json");
    let (_, map) = parse_map(run_inspect(&template, Some(&map_path)));
    let manuscript = temp_path::TempPath::new("ahwp-paper-build", "tabbed-code.md");
    std::fs::write(
        &manuscript,
        "---\ntitle: Tabbed code\n---\n\n```makefile\n\tcompile:\n\t\tcc file.c\n```\n",
    )
    .unwrap();
    let output = temp_path::TempPath::new("ahwp-paper-build", "tabbed-code.hwp");
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["paper", "build", "--template"])
        .arg(&template)
        .arg("--map")
        .arg(&*map_path)
        .arg("--from")
        .arg(&*manuscript)
        .arg("-o")
        .arg(&*output)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );

    let document = hwp5::read_document(&output).unwrap().document;
    let code = document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .find(|paragraph| {
            paragraph.own_text().contains("compile:") && paragraph.own_text().contains("cc file.c")
        })
        .expect("tabbed code paragraph");
    assert_eq!(
        code.style.0,
        map.roles[&PaperRole::Body].style.id as u16,
        "a TAB control from code must not select the equation role"
    );
}

#[test]
fn paper_build_refuses_full_width_images_without_publishing() {
    let template =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/samples/journal-template.hwp");
    let map = temp_path::TempPath::new("ahwp-paper-build", "full-width-map.json");
    parse_map(run_inspect(&template, Some(&map)));
    let manuscript = temp_path::TempPath::new("ahwp-paper-build", "full-width.md");
    std::fs::write(
        &manuscript,
        "---\ntitle: Sample\n---\n![Illustration](figure.png){width=full}\n",
    )
    .unwrap();
    let output = temp_path::TempPath::new("ahwp-paper-build", "full-width.hwp");
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["paper", "build", "--template"])
        .arg(&template)
        .arg("--map")
        .arg(&*map)
        .arg("--from")
        .arg(&*manuscript)
        .arg("-o")
        .arg(&*output)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("STAIxBWLB/agent-hwp#789") && stderr.contains("속성을 빼고"),
        "{stderr}"
    );
    assert!(!output.exists());
}

#[test]
fn paper_build_binds_image_references_to_roots_and_reports_the_canonical_roots() {
    let prefix = "ahwp-paper-image-roots";
    let (template, map) = paper_build_template_and_map(prefix);
    let workspace = temp_path::TempPath::new(prefix, "workspace");
    let allowed = workspace.join("allowed");
    std::fs::create_dir_all(&allowed).unwrap();
    let inside_image = allowed.join("inside.png");
    image::RgbaImage::from_pixel(1, 1, image::Rgba([80, 140, 220, 255]))
        .save(&inside_image)
        .unwrap();
    let outside_image = workspace.join("outside.png");
    image::RgbaImage::from_pixel(1, 1, image::Rgba([220, 140, 80, 255]))
        .save(&outside_image)
        .unwrap();
    let manuscript = allowed.join("manuscript.md");
    std::fs::write(
        &manuscript,
        "---\ntitle: Image roots\n---\n![Inside](inside.png)\n",
    )
    .unwrap();
    let output = workspace.join("inside.hwp");
    let run = build_paper_with_roots(&template, &map, &manuscript, &output, &[&allowed], true);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let report: Value = serde_json::from_slice(&run.stdout).unwrap();
    let canonical_root = std::fs::canonicalize(&allowed).unwrap();
    assert_eq!(
        report["image_roots"],
        serde_json::json!([canonical_root.to_string_lossy()])
    );
    let built = hwp5::read_document(&output).unwrap().document;
    assert_eq!(built.bin_streams.len(), 1, "the in-root image is embedded");

    let outside_ref = outside_image.display().to_string().replace('\\', "/");
    std::fs::write(
        &manuscript,
        format!("---\ntitle: Image roots\n---\n![Outside]({outside_ref})\n"),
    )
    .unwrap();
    let unrestricted_output = workspace.join("unrestricted.hwp");
    let run = build_paper_with_roots(
        &template,
        &map,
        &manuscript,
        &unrestricted_output,
        &[],
        true,
    );
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let report: Value = serde_json::from_slice(&run.stdout).unwrap();
    assert!(
        !report.as_object().unwrap().contains_key("image_roots"),
        "the optional field is absent without --root: {report}"
    );
    let built = hwp5::read_document(&unrestricted_output).unwrap().document;
    assert_eq!(
        built.bin_streams.len(),
        1,
        "no --root keeps existing behavior"
    );

    for (name, image_markup, expected_ref, expected_line) in [
        (
            "relative-escape",
            "![Outside](../outside.png)".to_owned(),
            "../outside.png".to_owned(),
            "원본 줄 4",
        ),
        (
            "absolute-escape",
            format!("![Outside]({outside_ref})"),
            outside_ref.clone(),
            "원본 줄 4",
        ),
        (
            "html-img-escape",
            format!("<p><img src=\"{outside_ref}\"/></p>"),
            outside_ref.clone(),
            "HTML 블록 시작 줄 4",
        ),
        (
            "namespaced-img-escape",
            format!("<p><x:img src=\"{outside_ref}\"/></p>"),
            outside_ref.clone(),
            "HTML 블록 시작 줄 4",
        ),
    ] {
        std::fs::write(
            &manuscript,
            format!("---\ntitle: Image roots\n---\n{image_markup}\n"),
        )
        .unwrap();
        let rejected_output = workspace.join(format!("{name}.hwp"));
        let run = build_paper_with_roots(
            &template,
            &map,
            &manuscript,
            &rejected_output,
            &[&allowed],
            false,
        );
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert_eq!(run.status.code(), Some(1), "{name}: {stderr}");
        assert!(!rejected_output.exists(), "{name} must not publish output");
        assert!(stderr.contains("샌드박스"), "{name}: {stderr}");
        assert!(stderr.contains("--root"), "{name}: {stderr}");
        assert!(stderr.contains(&expected_ref), "{name}: {stderr}");
        assert!(stderr.contains(expected_line), "{name}: {stderr}");
    }

    let missing_root = workspace.join("missing-root");
    let missing_output = workspace.join("missing-root.hwp");
    let run = build_paper_with_roots(
        &template,
        &map,
        &manuscript,
        &missing_output,
        &[&missing_root],
        false,
    );
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains(&missing_root.display().to_string()),
        "{stderr}"
    );
    assert!(stderr.contains("존재하는 디렉터리"), "{stderr}");
    assert!(!missing_output.exists());

    let file_root = workspace.join("not-a-directory");
    std::fs::write(&file_root, "file").unwrap();
    let file_root_output = workspace.join("file-root.hwp");
    let run = build_paper_with_roots(
        &template,
        &map,
        &manuscript,
        &file_root_output,
        &[&file_root],
        false,
    );
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains(&file_root.display().to_string()),
        "{stderr}"
    );
    assert!(stderr.contains("존재하는 디렉터리"), "{stderr}");
    assert!(!file_root_output.exists());
}

#[cfg(unix)]
#[test]
fn paper_build_refuses_an_in_root_symlink_to_an_outside_image() {
    let prefix = "ahwp-paper-image-root-symlink";
    let (template, map) = paper_build_template_and_map(prefix);
    let workspace = temp_path::TempPath::new(prefix, "workspace");
    let allowed = workspace.join("allowed");
    std::fs::create_dir_all(&allowed).unwrap();
    let outside_image = workspace.join("outside.png");
    image::RgbaImage::from_pixel(1, 1, image::Rgba([220, 140, 80, 255]))
        .save(&outside_image)
        .unwrap();
    std::os::unix::fs::symlink(&outside_image, allowed.join("escape.png")).unwrap();
    let manuscript = allowed.join("manuscript.md");
    std::fs::write(
        &manuscript,
        "---\ntitle: Image roots\n---\n![Escape](escape.png)\n",
    )
    .unwrap();
    let output = workspace.join("escape.hwp");
    let run = build_paper_with_roots(&template, &map, &manuscript, &output, &[&allowed], false);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("escape.png"), "{stderr}");
    assert!(stderr.contains("원본 줄 4"), "{stderr}");
    assert!(!output.exists());
}

#[test]
fn paper_build_binds_footnote_image_references_to_roots() {
    let prefix = "ahwp-paper-footnote-image-root";
    let (template, map) = paper_build_template_and_map(prefix);
    let workspace = temp_path::TempPath::new(prefix, "workspace");
    let allowed = workspace.join("allowed");
    std::fs::create_dir_all(&allowed).unwrap();
    let outside_image = workspace.join("outside.png");
    image::RgbaImage::from_pixel(1, 1, image::Rgba([220, 140, 80, 255]))
        .save(&outside_image)
        .unwrap();
    let manuscript = allowed.join("manuscript.md");
    std::fs::write(
        &manuscript,
        "---\ntitle: Image roots\n---\nBody[^note].\n\n[^note]: ![Escape](../outside.png)\n",
    )
    .unwrap();
    let output = workspace.join("footnote-escape.hwp");
    let run = build_paper_with_roots(&template, &map, &manuscript, &output, &[&allowed], false);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("../outside.png"), "{stderr}");
    assert!(stderr.contains("원본 줄 6"), "{stderr}");
    assert!(stderr.contains("--root"), "{stderr}");
    assert!(!output.exists());
}

#[test]
fn paper_build_keeps_body_and_footnote_images_on_distinct_bin_streams() {
    let prefix = "ahwp-paper-footnote-image-streams";
    let (template, map) = paper_build_template_and_map(prefix);
    let workspace = temp_path::TempPath::new(prefix, "workspace");
    let allowed = workspace.join("allowed");
    std::fs::create_dir_all(&allowed).unwrap();
    let body_image = allowed.join("body.png");
    image::RgbaImage::from_pixel(2, 2, image::Rgba([20, 80, 140, 255]))
        .save(&body_image)
        .unwrap();
    let note_image = allowed.join("note.png");
    image::RgbaImage::from_pixel(3, 2, image::Rgba([160, 100, 40, 255]))
        .save(&note_image)
        .unwrap();
    let body_bytes = std::fs::read(&body_image).unwrap();
    let note_bytes = std::fs::read(&note_image).unwrap();
    let manuscript = allowed.join("manuscript.md");
    std::fs::write(
        &manuscript,
        "---\ntitle: Footnote image streams\n---\nBody ![Body](body.png)[^note].\n\n[^note]: Note ![Note](note.png)\n",
    )
    .unwrap();
    let output = workspace.join("footnote-images.hwp");
    let run = build_paper_with_roots(&template, &map, &manuscript, &output, &[&allowed], true);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );

    let built = hwp5::read_document(&output).unwrap().document;
    assert_eq!(
        built.bin_streams.len(),
        2,
        "both image streams survive paper build"
    );
    let body_picture = built.sections[0]
        .paragraphs
        .iter()
        .flat_map(|paragraph| &paragraph.controls)
        .find_map(|control| match control {
            Control::Picture(picture) => Some(picture),
            _ => None,
        })
        .expect("body image picture");
    let note_picture = built.sections[0]
        .paragraphs
        .iter()
        .flat_map(|paragraph| &paragraph.controls)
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
        .expect("footnote image picture");

    assert_eq!(
        built.resolve_bin(&body_picture.bin_ref),
        Some(body_bytes.as_slice())
    );
    assert_eq!(
        built.resolve_bin(&note_picture.bin_ref),
        Some(note_bytes.as_slice())
    );
    assert_ne!(
        built.resolve_bin(&body_picture.bin_ref),
        built.resolve_bin(&note_picture.bin_ref),
        "footnote gso resolves to its own image stream"
    );
}

fn paper_build_template_with_separate_layout() -> Document {
    let mut doc = sample_template();
    let layout_style = hwp_model::StyleId(doc.header.styles.len() as u16);
    let mut title = doc.sections[0].paragraphs[1].clone();
    title.style = hwp_model::StyleId(0);
    doc.header.styles.push(hwp_model::Style {
        name: "Layout setup".into(),
        ..doc.header.styles[0].clone()
    });
    doc.sections[0].paragraphs[0].style = layout_style;
    doc.sections[0].paragraphs.insert(1, title);
    doc
}

#[test]
fn paper_build_refuses_writer_preservation_loss_before_publication() {
    let mut doc = paper_build_template_with_separate_layout();
    doc.header.fonts[0][0].type_info = Some(" extension=\"retained\"".into());
    let template = temp_path::TempPath::new("ahwp-paper-build", "loss-template.hwpx");
    hwpx::write_document(&doc, &template).unwrap();
    let map = temp_path::TempPath::new("ahwp-paper-build", "loss-map.json");
    parse_map(run_inspect(&template, Some(&map)));
    let manuscript = temp_path::TempPath::new("ahwp-paper-build", "loss.md");
    std::fs::write(&manuscript, "---\ntitle: Sample\n---\nManuscript body.\n").unwrap();
    let output = temp_path::TempPath::new("ahwp-paper-build", "loss.hwp");
    let existing = b"existing destination";
    std::fs::write(&output, existing).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["paper", "build", "--template"])
        .arg(&*template)
        .arg("--map")
        .arg(&*map)
        .arg("--from")
        .arg(&*manuscript)
        .arg("-o")
        .arg(&*output)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        stderr.contains("font_type_info_unrepresentable"),
        "{stderr}"
    );
    assert_eq!(run.status.code(), Some(1));
    assert_eq!(std::fs::read(&output).unwrap(), existing);
}

#[test]
fn paper_build_refuses_a_mapped_style_with_a_missing_paragraph_shape() {
    let doc = paper_build_template_with_separate_layout();
    let body = PaperRole::ALL
        .iter()
        .position(|role| *role == PaperRole::Body)
        .unwrap();
    let template = temp_path::TempPath::new("ahwp-paper-build", "invalid-shape.hwpx");
    hwpx::write_document(&doc, &template).unwrap();
    let mut package = hwpx::HwpxPackage::open(&template).unwrap();
    let bytes = package
        .read_entry_bounded("Contents/header.xml", 1 << 24)
        .unwrap();
    drop(package);
    let mut header = String::from_utf8(bytes).unwrap();
    let style = header.find(&format!("<hh:style id=\"{body}\"")).unwrap();
    let shape_ref = "paraPrIDRef=\"";
    let start = style + header[style..].find(shape_ref).unwrap() + shape_ref.len();
    let end = start + header[start..].find('"').unwrap();
    let missing_shape = doc.header.para_shapes.len() + 100;
    header.replace_range(start..end, &missing_shape.to_string());
    hwpx::patch::replace_entry(&template, "Contents/header.xml", header.as_bytes()).unwrap();
    let reopened = hwpx::read_document(&template).unwrap().document;
    assert_eq!(
        usize::from(reopened.header.styles[body].para_shape.0),
        missing_shape
    );
    let map_path = temp_path::TempPath::new("ahwp-paper-build", "invalid-shape-map.json");
    let (_, map) = parse_map(run_inspect(&template, Some(&map_path)));
    assert_eq!(map.roles[&PaperRole::Body].style.id, body);

    let manuscript = temp_path::TempPath::new("ahwp-paper-build", "shape-list.md");
    std::fs::write(
        &manuscript,
        "---\ntitle: Sample\n---\n- A manuscript list item.\n",
    )
    .unwrap();
    let output = temp_path::TempPath::new("ahwp-paper-build", "shape-list.hwp");
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["paper", "build", "--template"])
        .arg(&*template)
        .arg("--map")
        .arg(&*map_path)
        .arg("--from")
        .arg(&*manuscript)
        .arg("-o")
        .arg(&*output)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        stderr.contains("body 역할") && stderr.contains("invalid-shape-map.json"),
        "{stderr}"
    );
    assert_eq!(run.status.code(), Some(1));
    assert!(!output.exists());
}

fn journal_build_fixture(
    tag: &str,
    text: &str,
) -> (
    std::path::PathBuf,
    temp_path::TempPath,
    temp_path::TempPath,
    temp_path::TempPath,
    PaperMap,
) {
    let template =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/samples/journal-template.hwp");
    let map = temp_path::TempPath::new("ahwp-paper-followups", &format!("{tag}.json"));
    let (_, reviewed) = parse_map(run_inspect(&template, Some(&map)));
    let manuscript = temp_path::TempPath::new("ahwp-paper-followups", &format!("{tag}.md"));
    std::fs::write(&manuscript, text).unwrap();
    let output = temp_path::TempPath::new("ahwp-paper-followups", &format!("{tag}.hwp"));
    (template, map, manuscript, output, reviewed)
}

fn build_final_paper(
    template: &Path,
    map: &Path,
    manuscript: &Path,
    output: &Path,
) -> std::process::Output {
    build_paper_with_math(template, map, manuscript, output, None, true)
}

fn build_paper_with_math(
    template: &Path,
    map: &Path,
    manuscript: &Path,
    output: &Path,
    math_mode: Option<&str>,
    final_variant: bool,
) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ahwp"));
    command
        .args(["paper", "build", "--template"])
        .arg(template)
        .arg("--map")
        .arg(map)
        .arg("--from")
        .arg(manuscript);
    if let Some(math_mode) = math_mode {
        command.args(["--math", math_mode]);
    }
    if final_variant {
        command.args(["--variant", "final"]);
    }
    command.arg("-o").arg(output).output().unwrap()
}

fn build_paper_with_roots(
    template: &Path,
    map: &Path,
    manuscript: &Path,
    output: &Path,
    roots: &[&Path],
    final_variant: bool,
) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ahwp"));
    command
        .args(["paper", "build", "--template"])
        .arg(template)
        .arg("--map")
        .arg(map)
        .arg("--from")
        .arg(manuscript);
    for root in roots {
        command.arg("--root").arg(root);
    }
    if final_variant {
        command.args(["--variant", "final"]);
    }
    command
        .arg("--report")
        .arg("-o")
        .arg(output)
        .output()
        .unwrap()
}

#[test]
fn paper_build_treats_reviewed_evidence_like_name_evidence() {
    let (template, map_path, manuscript, name_output, mut name_map) = journal_build_fixture(
        "reviewed-evidence",
        "---\ntitle: Paper\n---\nA reviewed role map should build this text.\n",
    );
    name_map.roles.get_mut(&PaperRole::Body).unwrap().evidence = NameEvidence::Name;
    std::fs::write(&map_path, serde_json::to_vec_pretty(&name_map).unwrap()).unwrap();
    let name_run = build_final_paper(&template, &map_path, &manuscript, &name_output);
    assert!(
        name_run.status.success(),
        "{}",
        String::from_utf8_lossy(&name_run.stderr)
    );

    let mut reviewed_map = name_map;
    reviewed_map
        .roles
        .get_mut(&PaperRole::Body)
        .unwrap()
        .evidence = NameEvidence::Reviewed;
    let reviewed_path = temp_path::TempPath::new("ahwp-paper-followups", "reviewed-map.json");
    std::fs::write(
        &reviewed_path,
        serde_json::to_vec_pretty(&reviewed_map).unwrap(),
    )
    .unwrap();
    let reviewed_output = temp_path::TempPath::new("ahwp-paper-followups", "reviewed.hwp");
    let reviewed_run = build_final_paper(&template, &reviewed_path, &manuscript, &reviewed_output);
    assert!(
        reviewed_run.status.success(),
        "{}",
        String::from_utf8_lossy(&reviewed_run.stderr)
    );
    assert_eq!(
        std::fs::read(&reviewed_output).unwrap(),
        std::fs::read(&name_output).unwrap(),
        "reviewed evidence must leave the generated document unchanged"
    );
}

#[test]
fn paper_build_refuses_shared_roles_at_map_validation() {
    let (template, map, manuscript, output, mut reviewed) = journal_build_fixture(
        "shared-roles",
        "---\ntitle: 논문\ntitle_en: Paper\n---\nManuscript body.\n",
    );
    reviewed.roles.insert(
        PaperRole::TitleEn,
        reviewed.roles[&PaperRole::Title].clone(),
    );
    std::fs::write(&map, serde_json::to_vec(&reviewed).unwrap()).unwrap();
    let run = build_final_paper(&template, &map, &manuscript, &output);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        stderr.contains("title 역할과 title_en 역할이 같은 스타일")
            && stderr.contains("shared-roles.json")
            && stderr.contains("각 역할에 다른 문단 스타일"),
        "{stderr}"
    );
    assert_eq!(run.status.code(), Some(1));
    assert!(!output.exists());
}

#[test]
fn paper_build_keeps_inline_attributes_on_the_mapped_base_shape() {
    let (template, map, manuscript, output, reviewed) = journal_build_fixture(
        "inline-attributes",
        "---\ntitle: Paper\n---\nP<sup>S</sup><sub>Q</sub><u>U</u> plain.\n",
    );
    let run = build_final_paper(&template, &map, &manuscript, &output);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let built = hwp5::read_document(&output).unwrap().document;
    let paragraph = built
        .sections
        .iter()
        .flat_map(|s| &s.paragraphs)
        .find(|para| para.own_text().contains("PSQU plain."))
        .unwrap();
    let role = reviewed.roles[&PaperRole::Body].style.id;
    assert_eq!(usize::from(paragraph.style.0), role);
    let base = &built.header.char_shapes[usize::from(built.header.styles[role].char_shape.0)];
    let mut offset = 0;
    for ch in &paragraph.chars {
        if let HwpChar::Text(c @ ('S' | 'Q' | 'U')) = ch {
            let (_, id) = paragraph
                .char_shape_runs
                .iter()
                .rev()
                .find(|(start, _)| *start <= offset)
                .unwrap();
            let shape = &built.header.char_shapes[usize::from(id.0)];
            assert!(
                match c {
                    'S' => shape.is_superscript(),
                    'Q' => shape.is_subscript(),
                    'U' => shape.has_underline(),
                    _ => unreachable!(),
                },
                "attribute was lost on {c}"
            );
            assert_eq!(shape.face_ids, base.face_ids);
            assert_eq!(shape.base_size, base.base_size);
        }
        offset += ch.wchar_width();
    }
}

#[test]
fn paper_build_final_without_bio_clears_the_bio_heading() {
    let (template, map, manuscript, output, reviewed) =
        journal_build_fixture("no-bio", "---\ntitle: Paper\n---\nManuscript body.\n");
    let run = build_final_paper(&template, &map, &manuscript, &output);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let built = hwp5::read_document(&output).unwrap().document;
    let bio_heading = reviewed.roles[&PaperRole::BioHeading].style.id;
    assert!(
        !built
            .sections
            .iter()
            .flat_map(|s| &s.paragraphs)
            .any(|para| usize::from(para.style.0) == bio_heading),
        "the final output keeps an empty biography section"
    );
}

#[test]
fn paper_build_accepts_shared_styles_for_body_roles() {
    let (template, map, manuscript, output, mut reviewed) = journal_build_fixture(
        "shared-captions",
        "---\ntitle: Paper\n---\nManuscript body.\n",
    );
    reviewed.roles.insert(
        PaperRole::CaptionTable,
        reviewed.roles[&PaperRole::CaptionFigure].clone(),
    );
    std::fs::write(&map, serde_json::to_vec(&reviewed).unwrap()).unwrap();
    let run = build_final_paper(&template, &map, &manuscript, &output);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(output.exists());
}

#[test]
fn paper_build_refuses_shared_heading_numbering_exemplars() {
    let (template, map, manuscript, output, mut reviewed) = journal_build_fixture(
        "shared-headings",
        "---\ntitle: Paper\n---\n# Section\n\n## Subsection\n\nManuscript body.\n",
    );
    reviewed.roles.insert(
        PaperRole::Heading2,
        reviewed.roles[&PaperRole::Heading1].clone(),
    );
    std::fs::write(&map, serde_json::to_vec(&reviewed).unwrap()).unwrap();
    let run = build_final_paper(&template, &map, &manuscript, &output);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        stderr.contains("heading1 역할과 heading2 역할이 같은 스타일")
            && stderr.contains("shared-headings.json")
            && stderr.contains("각 역할에 다른 문단 스타일"),
        "{stderr}"
    );
    assert_eq!(run.status.code(), Some(1));
    assert!(!output.exists());
}

#[test]
fn paper_build_keeps_link_color_without_recoloring_plain_text() {
    let (template, map, manuscript, output, reviewed) = journal_build_fixture(
        "link-color",
        "---\ntitle: Paper\n---\nX[Link](https://example.invalid/)Y\n",
    );
    let run = build_final_paper(&template, &map, &manuscript, &output);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let built = hwp5::read_document(&output).unwrap().document;
    let paragraph = built
        .sections
        .iter()
        .flat_map(|s| &s.paragraphs)
        .find(|para| para.own_text() == "XLinkY")
        .unwrap();
    let source = hwp5::read_document(&template).unwrap().document;
    let style = &source.header.styles[reviewed.roles[&PaperRole::Body].style.id];
    let base = &source.header.char_shapes[usize::from(style.char_shape.0)];
    let link_blue = 0x00ff0000;
    assert_ne!(base.text_color, link_blue);

    let mut offset = 0;
    for ch in &paragraph.chars {
        if let HwpChar::Text(c) = ch {
            let (_, id) = paragraph
                .char_shape_runs
                .iter()
                .rev()
                .find(|(start, _)| *start <= offset)
                .unwrap();
            let shape = &built.header.char_shapes[usize::from(id.0)];
            if matches!(c, 'X' | 'Y') {
                assert_eq!(shape.text_color, base.text_color, "plain {c}");
            } else {
                assert_eq!(shape.text_color, link_blue, "link {c}");
                assert!(shape.has_underline(), "link {c}");
            }
            assert_eq!(shape.face_ids, base.face_ids);
            assert_eq!(shape.base_size, base.base_size);
        }
        offset += ch.wchar_width();
    }
}

// ---------------------------------------------------------------------------
// #826: without --bib, `paper build` removes the template's sample reference list
// (its heading and entries) when the mapped range resolves safely, and keeps it
// with a warning otherwise.

fn role_index(role: PaperRole) -> usize {
    PaperRole::ALL
        .iter()
        .position(|candidate| *candidate == role)
        .unwrap()
}

/// Moves the reference heading and its entries in front of the first body heading.
fn move_references_before_body(document: &mut Document, entries: usize) {
    let start = role_index(PaperRole::ReferenceHeading);
    let moved: Vec<_> = document.sections[0]
        .paragraphs
        .drain(start..start + 1 + entries)
        .collect();
    let at = role_index(PaperRole::Heading1);
    document.sections[0].paragraphs.splice(at..at, moved);
}

/// Copies the template to `.hwpx` when asked, so both template formats are built.
fn reference_template_as(template: &Path, extension: &str, prefix: &str) -> std::path::PathBuf {
    if extension == "hwp" {
        return template.to_path_buf();
    }
    let document = hwp5::read_document(template).unwrap().document;
    let path = std::env::temp_dir().join(format!("{prefix}-{}-template.hwpx", std::process::id()));
    hwpx::write_document(&document, &path).unwrap();
    path
}

/// A file written by these tests, removed on drop; a leftover is harmless.
struct ScratchFile(std::path::PathBuf);

impl Drop for ScratchFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn map_for(template: &Path, prefix: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!("{prefix}-{}-map.json", std::process::id()));
    parse_map(run_inspect(template, Some(&path)));
    path
}

struct SampleBuild {
    stderr: String,
    paragraphs: Vec<String>,
}

fn sample_build(
    template: &Path,
    map: &Path,
    manuscript_source: &str,
    variant: &str,
    prefix: &str,
    bibliography: Option<&str>,
) -> SampleBuild {
    let extension = template.extension().unwrap().to_str().unwrap().to_owned();
    let dir = std::env::temp_dir().join(format!("{prefix}-{}-{variant}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let manuscript = dir.join("manuscript.md");
    std::fs::write(&manuscript, manuscript_source).unwrap();
    let output = dir.join(format!("built.{extension}"));
    let mut command = Command::new(env!("CARGO_BIN_EXE_ahwp"));
    command
        .args(["--lang", "en", "paper", "build", "--template"])
        .arg(template)
        .arg("--map")
        .arg(map)
        .arg("--from")
        .arg(&manuscript)
        .args(["--variant", variant]);
    if let Some(source) = bibliography {
        let path = dir.join("references.bib");
        std::fs::write(&path, source).unwrap();
        command.arg("--bib").arg(path);
    }
    let run = command.arg("-o").arg(&output).output().unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
    assert!(run.status.success(), "{stderr}");
    // `paper build` picks the written format itself; read whichever it wrote.
    let document = if std::fs::read(&output).unwrap().starts_with(b"PK") {
        hwpx::read_document(&output).unwrap().document
    } else {
        hwp5::read_document(&output).unwrap().document
    };
    let paragraphs = document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .map(Paragraph::own_text)
        .collect();
    let _ = std::fs::remove_dir_all(&dir);
    SampleBuild { stderr, paragraphs }
}

const SAMPLE_WARNING: &str = "sample references remain";

fn assert_sample_list_removed(build: &SampleBuild, case: &str) {
    let texts = &build.paragraphs;
    assert!(
        !texts
            .iter()
            .any(|text| text.starts_with("TEMPLATE_REFERENCE_EXEMPLAR")
                || text == "REFERENCE_LIST_HEADING"),
        "{case}: sample list left: {texts:?}"
    );
    assert!(
        !build.stderr.contains(SAMPLE_WARNING),
        "{case}: {}",
        build.stderr
    );
    let position = |marker: &str| {
        texts
            .iter()
            .position(|text| text == marker)
            .unwrap_or_else(|| panic!("{case}: {marker} missing: {texts:?}"))
    };
    // Paragraphs around the range, including those after the list, survive in order.
    let footnote = position("FOOTNOTE_POSITION");
    let appendix = position("APPENDIX_AFTER_REFERENCE_LIST");
    let body = position("BODY_SENTINEL");
    assert!(footnote < appendix, "{case}: {texts:?}");
    assert_ne!(body, footnote, "{case}");
}

fn assert_sample_list_kept_with_warning(build: &SampleBuild, case: &str) {
    assert!(
        build
            .paragraphs
            .iter()
            .any(|text| text.starts_with("TEMPLATE_REFERENCE_EXEMPLAR")),
        "{case}: the unsafe sample list is kept: {:?}",
        build.paragraphs
    );
    assert!(
        build.stderr.contains(SAMPLE_WARNING),
        "{case}: {}",
        build.stderr
    );
}

const NO_REFERENCES: &str = "---\ntitle: Sample References\n---\n\nBODY_SENTINEL\n";
const AUTHORED_REFERENCES: &str = "---\ntitle: Sample References\n---\n\nBODY_SENTINEL\n\n# References\n\nAUTHORED_REFERENCE_ENTRY\n";

#[test]
fn paper_build_without_bib_removes_the_sample_reference_list() {
    for before_body in [false, true] {
        let prefix = if before_body {
            "ahwp-826-before"
        } else {
            "ahwp-826-after"
        };
        let (template, _) = paper_build_reference_template(prefix, 2, false, |document| {
            if before_body {
                move_references_before_body(document, 2);
            }
        });
        for extension in ["hwp", "hwpx"] {
            let template = reference_template_as(&template, extension, prefix);
            let map = map_for(&template, &format!("{prefix}-{extension}"));
            let _map_file = ScratchFile(map.clone());
            let _template_file = (extension == "hwpx").then(|| ScratchFile(template.clone()));
            for variant in ["review", "final"] {
                for (name, manuscript) in [
                    ("no references", NO_REFERENCES),
                    ("authored", AUTHORED_REFERENCES),
                ] {
                    let case = format!("{prefix} {extension} {variant} {name}");
                    let build = sample_build(&template, &map, manuscript, variant, prefix, None);
                    assert_sample_list_removed(&build, &case);
                    if manuscript == AUTHORED_REFERENCES {
                        assert!(
                            build
                                .paragraphs
                                .iter()
                                .any(|text| text == "AUTHORED_REFERENCE_ENTRY"),
                            "{case}: {:?}",
                            build.paragraphs
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn paper_build_without_bib_keeps_an_unsafe_sample_range_with_a_warning() {
    type Edit = fn(&mut Document);
    let template_cases: [(&str, Edit); 5] = [
        ("unmapped paragraph right after the heading", |document| {
            let at = role_index(PaperRole::Reference);
            insert_unmapped_paragraph(document, at);
        }),
        ("unmapped paragraph between entries", |document| {
            let at = role_index(PaperRole::Reference) + 1;
            insert_unmapped_paragraph(document, at);
        }),
        ("ambiguous heading", |document| {
            let mut extra =
                document.sections[0].paragraphs[role_index(PaperRole::ReferenceHeading)].clone();
            set_paper_test_paragraph_text(&mut extra, "SECOND_REFERENCE_HEADING");
            let at = role_index(PaperRole::AppendixHeading) + 2;
            document.sections[0].paragraphs.insert(at, extra);
        }),
        ("control in an entry", |document| {
            add_column_control(document, role_index(PaperRole::Reference));
        }),
        ("control in the heading", |document| {
            add_column_control(document, role_index(PaperRole::ReferenceHeading));
        }),
    ];
    for (name, edit) in template_cases {
        let prefix = format!("ahwp-826-unsafe-{}", name.replace(' ', "-"));
        let (template, map) = paper_build_reference_template(&prefix, 2, false, edit);
        let build = sample_build(&template, &map, NO_REFERENCES, "review", &prefix, None);
        assert_sample_list_kept_with_warning(&build, name);
    }

    // A paragraph in the reference style outside the mapped range.
    let prefix = "ahwp-826-unsafe-outside";
    let (template, map) = paper_build_reference_template(prefix, 2, true, |_| {});
    let build = sample_build(&template, &map, NO_REFERENCES, "review", prefix, None);
    assert_sample_list_kept_with_warning(&build, "reference style outside the range");

    // Map-level cases: a style shared with another role, and a range overlapping the body.
    let prefix = "ahwp-826-unsafe-map";
    let (template, map_path) = paper_build_reference_template(prefix, 2, false, |_| {});
    let map: Value = serde_json::from_slice(&std::fs::read(&map_path).unwrap()).unwrap();
    type MapEdit = fn(&mut Value);
    let map_cases: [(&str, MapEdit); 2] = [
        ("shared style", |map| {
            let style = map["roles"]["reference"]["style"].clone();
            map["roles"]["appendix_heading"]["style"] = style;
        }),
        ("overlap with the body", |map| {
            map["sample_body"]["end_exclusive"] =
                serde_json::json!(map["sample_body"]["end_exclusive"].as_u64().unwrap() + 4);
        }),
    ];
    for (name, edit) in map_cases {
        let mut edited = map.clone();
        edit(&mut edited);
        let path = temp_path::TempPath::new(prefix, &format!("{}.json", name.replace(' ', "-")));
        std::fs::write(&path, serde_json::to_vec(&edited).unwrap()).unwrap();
        let build = sample_build(&template, &path, NO_REFERENCES, "review", prefix, None);
        assert_sample_list_kept_with_warning(&build, name);
    }
}

#[test]
fn paper_build_without_reference_roles_changes_nothing_and_does_not_warn() {
    let prefix = "ahwp-826-no-roles";
    let (template, map_path) = paper_build_reference_template(prefix, 2, true, |_| {});
    let mut map: Value = serde_json::from_slice(&std::fs::read(&map_path).unwrap()).unwrap();
    for role in ["reference_heading", "reference"] {
        map["roles"].as_object_mut().unwrap().remove(role);
    }
    std::fs::write(&map_path, serde_json::to_vec(&map).unwrap()).unwrap();
    let build = sample_build(&template, &map_path, NO_REFERENCES, "review", prefix, None);
    assert!(!build.stderr.contains(SAMPLE_WARNING), "{}", build.stderr);
    assert!(
        build
            .paragraphs
            .iter()
            .any(|text| text == "TEMPLATE_REFERENCE_EXEMPLAR_1")
            && build
                .paragraphs
                .iter()
                .any(|text| text == "REFERENCE_LIST_HEADING"),
        "{:?}",
        build.paragraphs
    );
}

#[test]
fn paper_build_with_bib_still_replaces_only_the_entries() {
    let prefix = "ahwp-826-bib";
    let (template, map) = paper_build_reference_template(prefix, 2, true, |_| {});
    let build = sample_build(
        &template,
        &map,
        "---\ntitle: Sample References\n---\n\nBODY_SENTINEL [@alpha].\n",
        "review",
        prefix,
        Some(
            "@article{alpha, author={Smith, Alice}, title={Alpha Published Reference}, journal={Example Journal}, year={2024}}",
        ),
    );
    let texts = &build.paragraphs;
    let heading = texts
        .iter()
        .position(|text| text == "REFERENCE_LIST_HEADING");
    assert!(heading.is_some(), "--bib keeps the heading: {texts:?}");
    assert!(
        texts[heading.unwrap() + 1].contains("Alpha Published Reference"),
        "{texts:?}"
    );
    assert!(
        !texts
            .iter()
            .any(|text| text.starts_with("TEMPLATE_REFERENCE_EXEMPLAR"))
    );
    assert!(!build.stderr.contains(SAMPLE_WARNING), "{}", build.stderr);
}

/// Copies the template's column definition onto `index`, the kind of control a
/// removed paragraph must not take with it.
fn add_column_control(document: &mut Document, index: usize) {
    let column = document.sections[0].paragraphs[0]
        .controls
        .iter()
        .find_map(|control| match control {
            Control::Generic(generic) if generic.ctrl_id == *b"cold" => Some(generic.clone()),
            _ => None,
        })
        .expect("the sample template has a column definition");
    add_control(
        &mut document.sections[0].paragraphs[index],
        hwp_model::ctrl_char::SECTION_COLUMN_DEF,
        column,
    );
}

#[test]
fn paper_build_without_bib_keeps_the_sample_list_when_its_section_would_empty() {
    // A second section holding only the acknowledgement and the sample list: a
    // review build drops the acknowledgement, so removing the list would leave the
    // section empty, a build that succeeded before #826. The list stays with a warning.
    let prefix = "ahwp-826-own-section";
    let (template, map) = paper_build_reference_template(prefix, 2, false, |document| {
        let start = role_index(PaperRole::Acknowledgement);
        let moved: Vec<_> = document.sections[0]
            .paragraphs
            .drain(start..start + 4)
            .collect();
        let mut section = document.sections[0].clone();
        section.paragraphs = moved;
        document.sections.push(section);
    });
    let build = sample_build(&template, &map, NO_REFERENCES, "review", prefix, None);
    assert_sample_list_kept_with_warning(&build, "own section");

    // A final build with an acknowledgement keeps that paragraph, so the section
    // stays non-empty and the sample list is removed.
    let manuscript = "---\ntitle: Sample References\nacknowledgement: ACKNOWLEDGED_SUPPORT\n---\n\nBODY_SENTINEL\n";
    let build = sample_build(&template, &map, manuscript, "final", prefix, None);
    assert!(
        !build
            .paragraphs
            .iter()
            .any(|text| text.starts_with("TEMPLATE_REFERENCE_EXEMPLAR")
                || text == "REFERENCE_LIST_HEADING"),
        "final own section: {:?}\n{}",
        build.paragraphs,
        build.stderr
    );
    assert!(
        build
            .paragraphs
            .iter()
            .any(|text| text == "ACKNOWLEDGED_SUPPORT")
    );
    assert!(!build.stderr.contains(SAMPLE_WARNING), "{}", build.stderr);
}

/// Inserts a paragraph in a style no map role uses before `index`.
fn insert_unmapped_paragraph(document: &mut Document, index: usize) {
    let mut paragraph = document.sections[0].paragraphs[index].clone();
    let style = u16::try_from(document.header.styles.len()).unwrap();
    let mut unmapped = document.header.styles[usize::from(paragraph.style.0)].clone();
    unmapped.name = "Unmapped note".into();
    unmapped.english_name = String::new();
    document.header.styles.push(unmapped);
    paragraph.style = hwp_model::StyleId(style);
    set_paper_test_paragraph_text(&mut paragraph, "UNMAPPED_NOTE");
    document.sections[0].paragraphs.insert(index, paragraph);
}

#[test]
fn paper_build_without_bib_and_one_reference_role_warns_without_naming_bib() {
    let prefix = "ahwp-826-one-role";
    let (template, map_path) = paper_build_reference_template(prefix, 2, false, |_| {});
    let mut map: Value = serde_json::from_slice(&std::fs::read(&map_path).unwrap()).unwrap();
    map["roles"].as_object_mut().unwrap().remove("reference");
    std::fs::write(&map_path, serde_json::to_vec(&map).unwrap()).unwrap();
    let build = sample_build(&template, &map_path, NO_REFERENCES, "review", prefix, None);
    assert_sample_list_kept_with_warning(&build, "one reference role");
    let warning = build
        .stderr
        .lines()
        .find(|line| line.contains(SAMPLE_WARNING))
        .unwrap();
    assert!(!warning.contains("--bib"), "{warning}");
}
