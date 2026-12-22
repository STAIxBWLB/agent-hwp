//! Synthetic coverage for character-shape border-fill IDs materialized by the HWP5 writer.

use hwp_model::CharShape;

#[path = "../../hwp-cli/tests/common/temp_path.rs"]
mod temp_path;

fn tmp(name: &str) -> temp_path::TempPath {
    temp_path::TempPath::new("hwp5-char-shape-border-fill", name)
}

#[test]
fn generated_character_shape_keeps_nonzero_border_fill_references() {
    let source_ids = [0, 1, 2, 7];
    let mut document = hwp_convert::from_markdown("Character shape border-fill test");
    document.header.char_shapes = source_ids
        .iter()
        .map(|&border_fill_id| CharShape {
            border_fill_id,
            tail: Vec::new(),
            ..CharShape::default()
        })
        .collect();

    let output = tmp("generated-references.hwp");
    hwp5::write_document(&document, &output, &hwp5::WriteOptions::default()).unwrap();
    let written = hwp5::read_document(&output).unwrap().document;
    let written_ids: Vec<_> = written
        .header
        .char_shapes
        .iter()
        .map(|shape| shape.border_fill_id)
        .collect();

    assert_eq!(written_ids, [2, 1, 2, 7]);
}

#[test]
fn generated_character_shape_tail_accepts_border_fill_reference_one() {
    let shape = CharShape {
        border_fill_id: 1,
        tail: vec![1, 0, 0, 0, 0, 0],
        ..CharShape::default()
    };
    assert!(hwp5::write::is_materialized_generated_char_shape_tail(
        &shape
    ));
}
