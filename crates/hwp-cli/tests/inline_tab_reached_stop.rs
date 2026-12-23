//! #908: HWPX inline attributes follow the stop reached after shaping the run.
#[path = "../../hwp-render/tests/support/font.rs"]
mod font;
#[path = "common/temp_path.rs"]
mod temp_path;

use serde_json::json;
use std::{fs, process::Command};
use temp_path::TempPath;

fn compose_tabs(name: &str, middle: f32, in_cell: bool) -> String {
    let dir = TempPath::new("t908", name);
    fs::create_dir_all(&*dir).unwrap();
    // The synthetic face covers A. The test needs no installed fonts.
    let family = "HWP Layout Fixture";
    fs::write(dir.join("fixture.ttf"), font::weight_font(family, 400)).unwrap();
    let row = json!({"type":"paragraph","style":"Row",
        "runs":[{"type":"text","text":"\tAAAA\tA"}]});
    let block = if in_cell {
        json!({"type":"table","columns":[{"width_mm":140}],
            "rows":[{"cells":[{"blocks":[row]}]}]})
    } else {
        row
    };
    let spec = json!({
        "version":"1.0",
        "styles":{"Row":{"font_family":family,"tab_stops":[
            {"position_mm":10},
            {"position_mm":middle,"align":"center","leader":"solid"},
            {"position_mm":110,"align":"right","leader":"dot"}
        ]}},
        "sections":[{"blocks":[block]}]
    });
    fs::write(dir.join("in.json"), spec.to_string()).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["compose", "in.json", "-o", "out.hwpx"])
        .env("HWP_FONT_DIR", &*dir)
        .current_dir(&*dir)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    hwpx::HwpxPackage::open(&dir.join("out.hwpx"))
        .unwrap()
        .read_entry_string("Contents/section0.xml")
        .unwrap()
}

const LEFT: &str = r#"<hp:tab width="4000" leader="0" type="1"/>"#;
const CENTER: &str = r#"<hp:tab width="4000" leader="1" type="3"/>"#;
const RIGHT: &str = r#"<hp:tab width="4000" leader="3" type="2"/>"#;

#[test]
fn overrun_skips_the_middle_stop() {
    // The middle stop is just 0.1 mm beyond the first. No exact glyph metrics required.
    let xml = compose_tabs("skip", 10.1, false);
    assert!(xml.contains(&format!("{LEFT}AAAA{RIGHT}A")), "{xml}");
}

#[test]
fn cell_tabs_use_layout_without_publishing_new_line_caches() {
    let xml = compose_tabs("cell", 10.1, true);
    assert!(xml.contains(&format!("{LEFT}AAAA{RIGHT}A")), "{xml}");
    assert!(!xml.contains("<hp:linesegarray>"), "{xml}");
}

#[test]
fn ordered_stops_keep_their_inline_bytes() {
    let xml = compose_tabs("ordered", 55., false);
    assert!(xml.contains(&format!("{LEFT}AAAA{CENTER}A")), "{xml}");
}

#[test]
fn no_layout_uses_the_ordinal_or_default_without_a_definition() {
    let mut doc = hwp_convert::from_markdown("A");
    doc.header.tab_stops.clear();
    doc.header.tab_defs.clear();
    doc.sections[0].paragraphs[0].chars.insert(
        0,
        hwp_model::HwpChar::InlineCtrl {
            code: 9,
            payload: vec![0; 12],
        },
    );
    let file = TempPath::new("t908", "fallback.hwpx");
    hwpx::write_document(&doc, &file).unwrap();
    let xml = hwpx::HwpxPackage::open(&file)
        .unwrap()
        .read_entry_string("Contents/section0.xml")
        .unwrap();
    assert!(xml.contains(LEFT), "{xml}");

    doc.header.tab_stops.push(hwp_model::TabDef {
        attr: 0,
        items: vec![hwp_model::TabItem {
            pos: 3000,
            kind: 1,
            fill: 3,
        }],
    });
    let defined = TempPath::new("t908", "ordinal.hwpx");
    hwpx::write_document(&doc, &defined).unwrap();
    let xml = hwpx::HwpxPackage::open(&defined)
        .unwrap()
        .read_entry_string("Contents/section0.xml")
        .unwrap();
    assert!(xml.contains(RIGHT), "{xml}");
}
