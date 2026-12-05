#[path = "common/temp_path.rs"]
mod temp_path;

use std::path::Path;
use std::process::Command;

use hwp_cli::paper_map::{self, Confidence, PaperMap, PaperRole};
use hwp_cli::template_spec::sha256_hex;
use hwp_model::{ColumnDef, Control, Document, GenericControl, HwpChar, Paragraph, ParagraphList};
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
    assert!(
        map.roles
            .values()
            .all(|proposal| proposal.confidence == Confidence::High)
    );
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
    assert!(!run_inspect(&input, Some(&input)).status.success());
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
    assert_eq!(map.roles[&PaperRole::Reference].confidence, Confidence::Low);
    assert_eq!(
        map.roles[&PaperRole::Reference].evidence,
        paper_map::NameEvidence::NumberedName
    );
}
