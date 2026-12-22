//! #876: a column definition without a native COLDEF payload (an HWPX `hp:colPr`, an authored
//! document) is written from `column_def`, not as the one-column default.

use hwp_model::{ColumnDef, Control, Document, GenericControl};

#[path = "../../hwp-cli/tests/common/temp_path.rs"]
mod temp_path;

/// The Hancom-saved two-column template (a COLDEF with a divider), committed under
/// `fixtures/samples/`.
fn journal() -> Document {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/samples/journal-template.hwp"
    );
    hwp5::read_document(std::path::Path::new(path))
        .unwrap()
        .document
}

fn colds(doc: &mut Document) -> Vec<&mut GenericControl> {
    doc.sections
        .iter_mut()
        .flat_map(|section| section.paragraphs.iter_mut())
        .flat_map(|para| para.controls.iter_mut())
        .filter_map(|control| match control {
            Control::Generic(g) if g.ctrl_id == *b"cold" => Some(g),
            _ => None,
        })
        .collect()
}

fn write_read(doc: &Document, name: &str) -> (Document, hwp_model::WriteReport) {
    let dir = temp_path::TempPath::new("hwp5-876", name);
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("out.hwp");
    let report =
        hwp5::write_document_with_report(doc, &path, &hwp5::WriteOptions::default()).unwrap();
    (hwp5::read_document(&path).unwrap().document, report)
}

/// The native two-column payload and its parsed definition, from the genuine file.
fn two_column_native() -> (Vec<u8>, ColumnDef) {
    let mut doc = journal();
    let cold = colds(&mut doc)
        .into_iter()
        .find(|g| g.column_def.as_ref().is_some_and(|def| def.count == 2))
        .expect("journal-template.hwp holds a two-column COLDEF");
    (cold.data.clone(), cold.column_def.clone().unwrap())
}

/// AC2: with the native payload removed, the payload built from the parsed definition is the
/// genuine COLDEF record, byte for byte.
#[test]
fn built_coldef_matches_the_hancom_saved_record() {
    let (native, _) = two_column_native();
    let mut doc = journal();
    for cold in colds(&mut doc) {
        if cold.column_def.as_ref().is_some_and(|def| def.count == 2) {
            cold.data.clear();
        }
    }
    let (mut read, report) = write_read(&doc, "built");
    let written: Vec<Vec<u8>> = colds(&mut read)
        .into_iter()
        .map(|g| g.data.clone())
        .collect();
    assert!(
        written.contains(&native),
        "the built COLDEF equals the genuine one {native:02x?}: {written:02x?} {:?}",
        report.warnings
    );
}

/// AC1: count, gap, kind and direction read back from a definition with no native payload.
#[test]
fn column_settings_read_back_without_a_native_payload() {
    let (_, native_def) = two_column_native();
    let mut doc = journal();
    for cold in colds(&mut doc) {
        if cold.column_def.as_ref().is_some_and(|def| def.count == 2) {
            cold.data.clear();
            cold.column_def = Some(ColumnDef {
                count: 3,
                kind: 1,
                direction: 1,
                gap: 1134,
                divider: None,
                ..native_def.clone()
            });
        }
    }
    let (mut read, _) = write_read(&doc, "settings");
    let defs: Vec<(u16, i32, u8, u8, bool)> = colds(&mut read)
        .into_iter()
        .filter_map(|g| g.column_def.clone())
        .map(|def| (def.count, def.gap, def.kind, def.direction, def.same_width))
        .collect();
    assert!(
        defs.contains(&(3, 1134, 1, 1, true)),
        "count, gap, kind and direction read back: {defs:?}"
    );
}

/// AC3: unequal widths cannot be written yet; the columns are kept as equal columns and a warning
/// names the loss.
#[test]
fn unequal_widths_keep_their_columns_and_warn() {
    let (_, native_def) = two_column_native();
    let mut doc = journal();
    for cold in colds(&mut doc) {
        if cold.column_def.as_ref().is_some_and(|def| def.count == 2) {
            cold.data.clear();
            cold.column_def = Some(ColumnDef {
                same_width: false,
                widths: vec![20000, 22000],
                ..native_def.clone()
            });
        }
    }
    let (mut read, report) = write_read(&doc, "unequal");
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.contains("너비가 다른 단") && warning.contains(".hwpx로 저장")),
        "the unequal widths are reported with the .hwpx route: {:?}",
        report.warnings
    );
    assert!(
        colds(&mut read)
            .into_iter()
            .any(|g| g.column_def.as_ref().is_some_and(|def| def.count == 2)),
        "the two columns are kept"
    );
}

/// AC4: a native multi-column payload is written unchanged. The payload here differs from what
/// `column_def` would build (a nonzero second attribute and a different definition), so a writer
/// that bypasses the native branch cannot produce the same bytes.
#[test]
fn native_multi_column_payload_is_written_unchanged() {
    let (mut native, native_def) = two_column_native();
    native[4..6].copy_from_slice(&[0x34, 0x12]);
    let mut doc = journal();
    let before: Vec<Vec<u8>> = colds(&mut doc)
        .into_iter()
        .map(|cold| {
            if cold.column_def.as_ref().is_some_and(|def| def.count == 2) {
                cold.data = native.clone();
                cold.column_def = Some(ColumnDef {
                    count: 3,
                    gap: 1134,
                    divider: None,
                    ..native_def.clone()
                });
            }
            cold.data.clone()
        })
        .collect();
    assert!(before.contains(&native), "a native payload is under test");
    let (mut read, _) = write_read(&doc, "native");
    let after: Vec<Vec<u8>> = colds(&mut read)
        .into_iter()
        .map(|cold| cold.data.clone())
        .collect();
    assert_eq!(after, before, "native COLDEF payloads come out unchanged");
}

/// AC5: a one-column definition without a payload writes the same default bytes as before.
#[test]
fn one_column_definition_writes_the_default_payload() {
    let mut doc = journal();
    for cold in colds(&mut doc) {
        cold.data.clear();
        cold.column_def = Some(ColumnDef {
            count: 1,
            kind: 0,
            direction: 0,
            same_width: true,
            gap: 0,
            widths: Vec::new(),
            divider: None,
        });
    }
    let (mut read, _) = write_read(&doc, "one");
    for cold in colds(&mut read) {
        assert_eq!(
            cold.data,
            [0x04, 0x10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            "the one-column default payload"
        );
    }
}
