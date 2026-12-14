//! #836: `ahwp compose` writes `.hwpx` for captioned tables and images. The HWPX writer stores a
//! generated (zero) caption `lastWidth` as the object width; the read-back comparison treats that
//! stored width as the same generated default.

#[path = "common/temp_path.rs"]
mod temp_path;

use std::process::Command;

// 2x1 transparent GIF89a.
const GIF: [u8; 43] = [
    0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x02, 0x00, 0x01, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xff, 0xff, 0xff, 0x21, 0xf9, 0x04, 0x01, 0x00, 0x00, 0x00, 0x00, 0x2c, 0x00, 0x00, 0x00, 0x00,
    0x02, 0x00, 0x01, 0x00, 0x00, 0x02, 0x02, 0x44, 0x01, 0x00, 0x3b,
];

fn compose_hwpx(prefix: &str, block: &str) {
    let dir = temp_path::TempPath::new(prefix, "dir");
    std::fs::create_dir_all(&*dir).unwrap();
    std::fs::write(dir.join("pixel.gif"), GIF).unwrap();
    let spec = dir.join("spec.yaml");
    std::fs::write(
        &spec,
        format!("version: \"1.0\"\nsections:\n  - blocks:\n{block}"),
    )
    .unwrap();
    let output = dir.join("out.hwpx");
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .arg("compose")
        .arg(&spec)
        .arg("-o")
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{prefix}: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let document = hwpx::read_document(&output).unwrap().document;
    let captions = document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .flat_map(|paragraph| &paragraph.controls)
        .filter(|control| match control {
            hwp_model::Control::Table(table) => table.caption.is_some(),
            hwp_model::Control::Picture(picture) => picture.caption.is_some(),
            _ => false,
        })
        .count();
    assert_eq!(captions, 1, "{prefix}: the caption is written");
}

#[test]
fn compose_writes_hwpx_for_a_captioned_table() {
    compose_hwpx(
        "ahwp-836-table",
        "      - type: table\n        caption:\n          text: Table caption\n        columns: [{width_mm: 50}]\n        rows:\n          - cells:\n              - blocks: [{type: paragraph, runs: [{type: text, text: x}]}]\n",
    );
}

#[test]
fn compose_writes_hwpx_for_a_captioned_inline_image() {
    compose_hwpx(
        "ahwp-836-inline",
        "      - type: image\n        path: pixel.gif\n        width_mm: 20\n        placement: inline\n        caption:\n          text: Image caption\n",
    );
}

#[test]
fn compose_writes_hwpx_for_a_captioned_floating_image() {
    compose_hwpx(
        "ahwp-836-floating",
        "      - type: image\n        path: pixel.gif\n        width_mm: 20\n        placement: floating\n        caption:\n          text: Image caption\n",
    );
}
