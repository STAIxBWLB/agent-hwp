//! `ahwp validate` rejects captioned HWP5 objects missing either Hancom-required flag.

use std::path::Path;
use std::process::{Command, Output};

use hwp_model::{
    Caption, CaptionDirection, CaptionSide, Control, Equation, GenericControl, HwpChar, Paragraph,
};
use hwp5::record::{RecordNode, ScanMode, scan_stream, tag};

#[path = "common/temp_path.rs"]
mod temp_path;

const CAPTION_OBJECT_BIT: u32 = 0x2000_0000;
const CAPTION_FLAG_REMEDY: &str = "수정된 ahwp로 다시 빌드하거나";
/// What the HWPX round trip can cost an equation or a drawing object (#842).
const ROUTE_LOSS: &str = "캡션이 본문으로 옮겨";

fn captioned_table() -> hwp_model::Document {
    let mut doc = hwp_convert::from_markdown("| Field | Value |\n| --- | --- |\n| alpha | one |\n");
    let table = doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|paragraph| &mut paragraph.controls)
        .find_map(|control| match control {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("markdown table");
    table.caption = Some(Caption {
        side: CaptionSide::Bottom,
        direction: CaptionDirection::Horizontal,
        gap: 0,
        width: None,
        last_width: 0,
        paragraphs: vec![Paragraph {
            chars: "Table caption".chars().map(HwpChar::Text).collect(),
            ..Paragraph::default()
        }],
    });
    doc
}

fn captioned_equation() -> hwp_model::Document {
    let mut doc = hwp_convert::from_markdown("Equation anchor.\n");
    let anchor = doc.sections[0]
        .paragraphs
        .last_mut()
        .expect("equation anchor paragraph");
    let ctrl_index = anchor.controls.len() as u32;
    let mut payload = vec![0; 12];
    payload[..4].copy_from_slice(b"deqe");
    anchor.chars.push(HwpChar::ExtCtrl {
        code: 11,
        ctrl_id: *b"eqed",
        payload,
        ctrl_index: Some(ctrl_index),
    });
    anchor.controls.push(Control::Generic(GenericControl {
        ctrl_id: *b"eqed",
        data: Vec::new(),
        paragraph_lists: Vec::new(),
        extras: Vec::new(),
        raw_children: Vec::new(),
        gso_shapes: Vec::new(),
        equation: Some(Box::new(Equation {
            script: "x".to_string(),
            width: 1000,
            height: 500,
            ..Equation::authored()
        })),
        column_def: None,
        caption: Some(Caption {
            side: CaptionSide::Bottom,
            direction: CaptionDirection::Horizontal,
            gap: 0,
            width: None,
            last_width: 0,
            paragraphs: vec![Paragraph {
                chars: "Equation caption".chars().map(HwpChar::Text).collect(),
                ..Paragraph::default()
            }],
        }),
        hwpx_raw_xml: None,
        chart: None,
        container_box: None,
    }));
    doc
}

fn control_mut(nodes: &mut [RecordNode], ctrl_id: [u8; 4]) -> Option<&mut RecordNode> {
    for node in nodes {
        if node.tag == tag::CTRL_HEADER && node.data.starts_with(&ctrl_id) {
            return Some(node);
        }
        if let Some(control) = control_mut(&mut node.children, ctrl_id) {
            return Some(control);
        }
    }
    None
}

fn write_fixture(
    document: &hwp_model::Document,
    label: &str,
    missing: Option<(&str, [u8; 4])>,
) -> temp_path::TempPath {
    let path = temp_path::TempPath::new("ahwp-validate-caption-flags", label);
    hwp5::write_document(document, &path, &hwp5::WriteOptions::default()).unwrap();
    if let Some((missing, ctrl_id)) = missing {
        let mut container = hwp5::Hwp5Container::open(&path).unwrap();
        let bytes = container.read_record_stream("/BodyText/Section0").unwrap();
        let mut roots = scan_stream(&bytes, ScanMode::Strict).unwrap().roots;
        let control = control_mut(&mut roots, ctrl_id).expect("serialized captioned control");
        match missing {
            "bit 29" => {
                let attr = u32::from_le_bytes(control.data[4..8].try_into().unwrap());
                control.data[4..8].copy_from_slice(&(attr & !CAPTION_OBJECT_BIT).to_le_bytes());
            }
            // A caption list header that is too short to parse: the paragraphs stay a plain list.
            "caption header" => {
                let attr = u32::from_le_bytes(control.data[4..8].try_into().unwrap());
                control.data[4..8].copy_from_slice(&(attr & !CAPTION_OBJECT_BIT).to_le_bytes());
                control
                    .children
                    .iter_mut()
                    .find(|node| node.tag == tag::LIST_HEADER)
                    .expect("caption list header")
                    .data
                    .truncate(8);
            }
            "bit 31" => {
                let caption_index = control
                    .children
                    .iter()
                    .position(|node| node.tag == tag::LIST_HEADER)
                    .expect("caption list header");
                let paragraph = control.children[caption_index + 1..]
                    .iter_mut()
                    .find(|node| node.tag == tag::PARA_HEADER)
                    .expect("caption paragraph header");
                let nchars = u32::from_le_bytes(paragraph.data[0..4].try_into().unwrap());
                paragraph.data[0..4].copy_from_slice(&(nchars & 0x7fff_ffff).to_le_bytes());
            }
            _ => unreachable!("test only mutates a required caption flag"),
        }
        let serialized = RecordNode::serialize_forest(&roots);
        hwp5::container::replace_stream(
            &path,
            "/BodyText/Section0",
            &hwp5::codec::compress(&serialized),
        )
        .unwrap();
    }
    path
}

fn validate(path: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .arg("validate")
        .arg(path)
        .output()
        .unwrap()
}

fn convert(input: &Path, output: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .arg("convert")
        .arg(input)
        .arg("-o")
        .arg(output)
        .output()
        .unwrap()
}

fn assert_hwpx_roundtrip_clears_caption_flag_error(path: &Path, name: &str) {
    let hwpx = temp_path::TempPath::new("ahwp-caption-flag-recovery", &format!("{name}.hwpx"));
    let recovered =
        temp_path::TempPath::new("ahwp-caption-flag-recovery", &format!("{name}-back.hwp"));
    let to_hwpx = convert(path, &hwpx);
    assert!(
        to_hwpx.status.success(),
        "{}{}",
        String::from_utf8_lossy(&to_hwpx.stdout),
        String::from_utf8_lossy(&to_hwpx.stderr)
    );
    let to_hwp = convert(&hwpx, &recovered);
    assert!(
        to_hwp.status.success(),
        "{}{}",
        String::from_utf8_lossy(&to_hwp.stdout),
        String::from_utf8_lossy(&to_hwp.stderr)
    );
    let output = validate(&recovered);
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn validate_reports_missing_caption_object_bit_29() {
    let path = write_fixture(
        &captioned_table(),
        "missing-object-bit",
        Some(("bit 29", *b" lbt")),
    );
    let output = validate(&path);
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!output.status.success(), "{report}");
    assert!(report.contains("bit 29"), "{report}");
    assert!(
        report.contains(CAPTION_FLAG_REMEDY) && report.contains(".hwpx"),
        "{report}"
    );
    assert_hwpx_roundtrip_clears_caption_flag_error(&path, "object-bit-29");
}

#[test]
fn validate_reports_missing_final_caption_paragraph_bit_31() {
    let path = write_fixture(
        &captioned_table(),
        "missing-caption-paragraph-bit",
        Some(("bit 31", *b" lbt")),
    );
    let output = validate(&path);
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!output.status.success(), "{report}");
    assert!(report.contains("bit 31"), "{report}");
    assert!(
        report.contains(CAPTION_FLAG_REMEDY) && report.contains(".hwpx"),
        "{report}"
    );
    assert_hwpx_roundtrip_clears_caption_flag_error(&path, "paragraph-bit-31");
}

#[test]
fn validate_accepts_captioned_hwp5_written_by_the_current_writer() {
    let path = write_fixture(&captioned_table(), "valid-caption-flags", None);
    let output = validate(&path);
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn validate_reports_missing_equation_caption_object_bit_29() {
    let path = write_fixture(
        &captioned_equation(),
        "missing-equation-object-bit",
        Some(("bit 29", *b"deqe")),
    );
    let output = validate(&path);
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!output.status.success(), "{report}");
    assert!(
        report.contains("수식") && report.contains("bit 29"),
        "{report}"
    );
    assert_equation_advice(&report);
    assert_hwpx_roundtrip_clears_caption_flag_error(&path, "equation-object-bit-29");
}

#[test]
fn validate_reports_missing_equation_caption_paragraph_bit_31() {
    let path = write_fixture(
        &captioned_equation(),
        "missing-equation-caption-paragraph-bit",
        Some(("bit 31", *b"deqe")),
    );
    let output = validate(&path);
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!output.status.success(), "{report}");
    assert!(
        report.contains("수식") && report.contains("bit 31"),
        "{report}"
    );
    assert_equation_advice(&report);
    assert_hwpx_roundtrip_clears_caption_flag_error(&path, "equation-paragraph-bit-31");
}

/// The route keeps an inline equation, but a floating one is dropped and its caption hoisted, so
/// the advice may name the route only together with that loss.
fn assert_equation_advice(report: &str) {
    assert!(!report.contains(CAPTION_FLAG_REMEDY), "{report}");
    assert!(
        report.contains("다시 빌드하세요") && report.contains(ROUTE_LOSS),
        "{report}"
    );
    // The drawing-object advice says the object is always lost, which is wrong for an equation.
    assert!(
        report.contains("배치에 따라 수식이 사라지고") && !report.contains("개체가 사라지고"),
        "{report}"
    );
    assert!(report.contains("함께 사라질 수 있습니다"), "{report}");
}

/// The HWPX writer emits only a parsed caption, so the route drops this one even though the
/// equation is inline. The advice has to say so.
#[test]
fn equation_advice_covers_a_caption_the_hwpx_route_drops() {
    let path = write_fixture(
        &captioned_equation(),
        "short-equation-caption-header",
        Some(("caption header", *b"deqe")),
    );
    let output = validate(&path);
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!output.status.success(), "{report}");
    assert!(
        report.contains("수식") && report.contains("bit 29"),
        "{report}"
    );
    assert_equation_advice(&report);

    let hwpx = temp_path::TempPath::new("ahwp-caption-flag-recovery", "short-header.hwpx");
    let to_hwpx = convert(&path, &hwpx);
    assert!(
        to_hwpx.status.success(),
        "{}",
        String::from_utf8_lossy(&to_hwpx.stderr)
    );
    let ir = |path: &Path| {
        let output = Command::new(env!("CARGO_BIN_EXE_ahwp"))
            .args(["cat", "--format", "json"])
            .arg(path)
            .output()
            .unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap()
    };
    let caption_chars = |json: &str| {
        serde_json::from_str::<hwp_model::Document>(json)
            .unwrap()
            .sections
            .iter()
            .flat_map(|section| &section.paragraphs)
            .flat_map(|paragraph| &paragraph.controls)
            .filter_map(|control| match control {
                Control::Generic(generic) if generic.equation.is_some() => Some(
                    generic
                        .caption
                        .iter()
                        .flat_map(|caption| &caption.paragraphs)
                        .chain(
                            generic
                                .paragraph_lists
                                .iter()
                                .flat_map(|list| &list.paragraphs),
                        )
                        .map(Paragraph::plain_text)
                        .collect::<String>(),
                ),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(caption_chars(&ir(&path)), ["Equation caption"]);
    assert_eq!(caption_chars(&ir(&hwpx)), [""]);
}

/// The writer cannot synthesize a captioned drawing object, so this checks the IR the reader
/// builds for one: common data without bit 29 and a caption whose last paragraph lacks bit 31.
#[test]
fn drawing_object_advice_names_what_the_hwpx_route_loses() {
    let mut doc = captioned_equation();
    let generic = doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|paragraph| &mut paragraph.controls)
        .find_map(|control| match control {
            Control::Generic(generic) if generic.caption.is_some() => Some(generic),
            _ => None,
        })
        .expect("captioned control");
    generic.ctrl_id = *b"gso ";
    generic.equation = None;
    generic.data = vec![0; 40];

    let errors = hwp5::structure_check::caption_flag_errors(&doc);
    assert_eq!(errors.len(), 2, "{errors:?}");
    for error in &errors {
        assert!(!error.contains(CAPTION_FLAG_REMEDY), "{error}");
        assert!(
            error.contains("개체가 사라지고")
                && error.contains(ROUTE_LOSS)
                && error.contains("함께 사라집니다"),
            "{error}"
        );
    }
}
