#[path = "common/temp_path.rs"]
mod temp_path;

#[allow(dead_code)]
#[path = "../../hwp5/tests/support/hwp3.rs"]
mod hwp3_support;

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
