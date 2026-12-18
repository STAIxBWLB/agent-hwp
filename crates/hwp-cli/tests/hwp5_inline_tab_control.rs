//! Inline tab bytes on the native conversion and verified edit paths (#902).
#[path = "common/fixture_skip.rs"]
mod fixture_skip;
#[path = "common/temp_path.rs"]
mod temp_path;

use hwp_model::{Document, HwpChar, TabDef, TabItem};
use std::{path::Path, process::Command};
use temp_path::TempPath;

fn tabs(doc: &Document) -> Vec<&[u8]> {
    doc.sections
        .iter()
        .flat_map(|s| &s.paragraphs)
        .flat_map(|p| &p.chars)
        .filter_map(|ch| match ch {
            HwpChar::InlineCtrl { code: 9, payload } => Some(payload.as_slice()),
            _ => None,
        })
        .collect()
}

fn source(path: &Path) {
    let mut doc = hwp_convert::from_markdown("BeforeAfter");
    doc.header.tab_defs.clear();
    doc.header.tab_stops = vec![TabDef {
        attr: 0,
        items: vec![TabItem {
            pos: 30_000,
            kind: 1,
            fill: 2,
        }],
    }];
    let p = &mut doc.sections[0].paragraphs[0];
    let i = p
        .chars
        .iter()
        .position(|ch| *ch == HwpChar::Text('A'))
        .unwrap();
    p.chars.insert(
        i,
        HwpChar::InlineCtrl {
            code: 9,
            payload: vec![0; 12],
        },
    );
    hwpx::write_document(&doc, path).unwrap();
}

fn run(command: &str, input: &Path, output: &Path, extra: &[&str]) {
    let result = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .arg(command)
        .arg(input)
        .args(extra)
        .arg("-o")
        .arg(output)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{command}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
}

const ENTRY: &str = "Contents/section0.xml";
const TAB: &str = r#"<hp:tab width="4000" leader="2" type="2"/>"#;
fn section(path: &Path) -> String {
    hwpx::HwpxPackage::open(path)
        .unwrap()
        .read_entry_string(ENTRY)
        .unwrap()
}

fn read_tab(bare: bool) {
    let prefix = if bare { "run-tab" } else { "mixed-tab" };
    let input = TempPath::new(prefix, "read.hwpx");
    let copy = TempPath::new(prefix, "copy.hwpx");
    source(&input);
    let xml = section(&input);
    assert!(xml.contains(TAB));
    let measured = r#"<hp:tab width="21948" leader="3" type="4"/>"#;
    let replacement = if bare {
        format!("</hp:t>{measured}<hp:t>")
    } else {
        measured.into()
    };
    hwpx::patch::replace_entry(&input, ENTRY, xml.replace(TAB, &replacement).as_bytes()).unwrap();
    let doc = hwpx::read_document(&input).unwrap().document;
    assert_eq!(
        tabs(&doc),
        [[188, 85, 0, 0, 3, 4, 32, 0, 32, 0, 32, 0]],
        "retain hp:tab attributes"
    );
    hwpx::write_document(&doc, &copy).unwrap();
    assert!(
        section(&copy).contains(TAB),
        "keep the existing HWPX output form"
    );
    // A text-only patch retains the original XML. A rewritten section uses
    // the writer's placeholder and ordinal stop even when the import differs.
    let patched = TempPath::new(prefix, "patched.hwpx");
    run(
        "edit",
        &input,
        &patched,
        &["--replace", "Before=>B", "--verify"],
    );
    assert!(
        section(&patched).contains(measured),
        "preserve the source tab"
    );
    let edited = TempPath::new(prefix, "edited.hwpx");
    run(
        "edit",
        &input,
        &edited,
        &["--set-meta", "title=Probe", "--verify"],
    );
    assert!(section(&edited).contains(TAB), "verify the HWPX projection");
}

#[test]
fn mixed_text_tab_survives_import() {
    read_tab(false);
}
#[test]
fn run_level_tab_survives_import() {
    read_tab(true);
}

#[test]
fn convert_and_verified_edits_keep_tab_data_in_sync_with_the_cache() {
    let input = TempPath::new("inline-tab", "input.hwpx");
    let output = TempPath::new("inline-tab", "out.hwp");
    source(&input);
    run("convert", &input, &output, &[]);
    let doc = hwp5::read_document(&output).unwrap().document;
    assert!(!doc.sections[0].paragraphs[0].line_segs.is_empty());
    let entries = tabs(&doc);
    assert_eq!(
        &entries[0][4..],
        &[2, 2, 32, 0, 32, 0, 32, 0],
        "write an aligned tab with its leader"
    );
    let width = |bytes: &[u8]| u32::from_le_bytes(bytes[..4].try_into().unwrap());
    assert!(width(entries[0]) > 0);
    let saved = TempPath::new("inline-tab", "metadata.hwp");
    run(
        "edit",
        &output,
        &saved,
        &["--set-meta", "title=Probe", "--verify"],
    );
    assert_eq!(
        tabs(&hwp5::read_document(&saved).unwrap().document),
        entries
    );
    let edited = TempPath::new("inline-tab", "edited.hwp");
    run(
        "edit",
        &output,
        &edited,
        &["--replace", "Before=>B", "--verify"],
    );
    let changed = hwp5::read_document(&edited).unwrap().document;
    let tab = tabs(&changed)[0];
    assert_eq!(&tab[4..], &entries[0][4..]);
    assert!(
        width(tab) > width(entries[0]),
        "shorter prefix must leave a larger gap"
    );
    let xml = TempPath::new("inline-tab", "out.hwpx");
    run(
        "edit",
        &input,
        &xml,
        &["--replace", "Before=>B", "--verify"],
    );
    assert!(section(&xml).contains(TAB));
    let binary = TempPath::new("inline-tab", "verified.hwp");
    run(
        "edit",
        &input,
        &binary,
        &["--set-meta", "title=Probe", "--verify"],
    );
    assert_eq!(
        tabs(&hwp5::read_document(&binary).unwrap().document),
        entries
    );
}

#[test]
fn hangul_saved_package_keeps_all_ten_inline_records() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let package = root.join("hwpx/gt882-tab-kinds-hangul-saveas.hwpx");
    let binary = root.join("hwp5/gt882-tab-kinds-hangul-saveas.hwp");
    if fixture_skip::fixture_missing(&package) || fixture_skip::fixture_missing(&binary) {
        return;
    }
    let dest = TempPath::new("inline-tab", "hangul.hwp");
    let input = hwpx::read_document(&package).unwrap().document;
    hwp5::write_document(&input, &dest, &Default::default()).unwrap();
    let reference = hwp5::read_document(&binary).unwrap().document;
    let actual = hwp5::read_document(&dest).unwrap().document;
    assert_eq!(tabs(&reference).len(), 10);
    assert_eq!(
        tabs(&actual),
        tabs(&reference),
        "native PARA_TEXT tab payloads"
    );
}
