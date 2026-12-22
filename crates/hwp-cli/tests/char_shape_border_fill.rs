//! HWPX-to-HWP5 conversion keeps the real first character border-fill reference.

use std::process::Command;

use hwp_model::{BorderFill, BorderLine};

#[path = "common/temp_path.rs"]
mod temp_path;

fn tmp(name: &str) -> temp_path::TempPath {
    temp_path::TempPath::new("hwp-cli-char-shape-border-fill", name)
}

fn ahwp() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
}

fn run(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn visible_border_fill() -> BorderFill {
    BorderFill {
        sides: [BorderLine {
            line_type: 1,
            width: 0,
            color: 0,
        }; 4],
        ..BorderFill::default()
    }
}

#[test]
fn converts_border_fill_reference_one_and_edits_the_result() {
    let mut source = hwp_convert::from_markdown("Text before edit");
    source.header.border_fills = vec![BorderFill::default(), visible_border_fill()];
    source.header.char_shapes[0].border_fill_id = 1;

    let input = tmp("source.hwpx");
    hwpx::write_document(&source, &input).unwrap();
    let source_read = hwpx::read_document(&input).unwrap().document;
    assert_eq!(source_read.header.char_shapes[0].border_fill_id, 1);
    assert_eq!(source_read.header.border_fills.len(), 2);
    assert!(
        source_read.header.border_fills[0]
            .sides
            .iter()
            .all(|line| !line.is_visible())
    );
    assert!(
        source_read.header.border_fills[1]
            .sides
            .iter()
            .all(BorderLine::is_visible)
    );

    let converted = tmp("converted.hwp");
    run(ahwp()
        .arg("convert")
        .arg(&*input)
        .arg("-o")
        .arg(&*converted));
    let converted_read = hwp5::read_document(&converted).unwrap().document;
    assert_eq!(converted_read.header.char_shapes[0].border_fill_id, 1);

    let edited = tmp("edited.hwp");
    run(ahwp()
        .arg("edit")
        .arg(&*converted)
        .arg("-o")
        .arg(&*edited)
        .args(["--replace", "Text before=>Text after", "--verify"]));
    let edited_read = hwp5::read_document(&edited).unwrap().document;
    assert_eq!(edited_read.header.char_shapes[0].border_fill_id, 1);
    let paragraph_text = edited_read.sections[0].paragraphs[0].own_text();
    assert!(paragraph_text.contains("Text after"), "{paragraph_text:?}");
}
