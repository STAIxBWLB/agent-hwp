//! #831 AC4: the genuine cross-reference samples (local only, see fixtures/README.md) convert in
//! both directions with no `control_removed` warning, and every cross-reference in the output
//! still names an object of the output.

use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "common/fixture_skip.rs"]
mod fixture_skip;

#[path = "common/temp_path.rs"]
mod temp_path;

fn fixture(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(relative)
}

/// Converts `input` to `output` and returns stderr.
fn convert(input: &Path, output: &Path) -> String {
    let result = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["convert", "--lang", "en"])
        .arg(input)
        .arg("-o")
        .arg(output)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr).into_owned();
    assert!(result.status.success(), "{stderr}");
    stderr
}

/// Instance ids of every table, picture and equation, and every cross-reference target.
fn ids_and_targets(doc: &hwp_model::Document) -> (Vec<u32>, Vec<u32>) {
    fn walk(paragraphs: &[hwp_model::Paragraph], ids: &mut Vec<u32>, targets: &mut Vec<u32>) {
        for para in paragraphs {
            for control in &para.controls {
                if let Some(id) = hwp_model::object_instance_id(control) {
                    ids.push(id);
                }
                if let hwp_model::Control::Generic(g) = control
                    && g.ctrl_id == *b"%xrf"
                    && let Some(command) = hwp_convert::field::field_meta(control).1
                    && let Some(reference) = hwp_convert::field::CrossRef::parse(&command)
                {
                    targets.push(reference.object_id);
                }
                for list in hwp_model::memo::nested_paragraph_lists(control) {
                    walk(list, ids, targets);
                }
            }
        }
    }
    let (mut ids, mut targets) = (Vec::new(), Vec::new());
    for section in &doc.sections {
        walk(&section.paragraphs, &mut ids, &mut targets);
    }
    (ids, targets)
}

#[test]
fn genuine_cross_reference_samples_convert_both_ways() {
    let hwp = fixture("hwp5/600-crossref.hwp");
    let hwpx = fixture("hwpx/600-crossref.hwpx");
    if fixture_skip::fixture_missing(&hwp) || fixture_skip::fixture_missing(&hwpx) {
        return;
    }
    for (input, name) in [(&hwp, "from-hwp.hwpx"), (&hwpx, "from-hwpx.hwp")] {
        let output = temp_path::TempPath::new("cross-reference-fixtures", name);
        let stderr = convert(input, &output);
        assert!(!stderr.contains("control_removed"), "{name}: {stderr}");
        let doc = if name.ends_with(".hwpx") {
            hwpx::read_document(&output).unwrap().document
        } else {
            hwp5::read_document(&output).unwrap().document
        };
        let (ids, targets) = ids_and_targets(&doc);
        assert_eq!(targets.len(), 8, "{name}: eight references");
        for target in targets {
            assert_eq!(
                ids.iter().filter(|&&id| id == target).count(),
                1,
                "{name}: reference to {target} names exactly one object of {ids:?}"
            );
        }
    }
}
