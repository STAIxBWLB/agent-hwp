//! `merge` states the size of a header or footer list when the lists come from both formats (#995).
//! A text-only merge takes no picture path, so it reaches the size only through the list fill.

#[path = "common/temp_path.rs"]
mod temp_path;

use std::path::Path;
use std::process::Command;

use hwp_model::Control;
use serde_json::{Value, json};

fn ahwp(dir: &Path, args: &[&str]) {
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&run.stderr)
    );
}

fn paragraph(text: &str) -> Value {
    json!({"type": "paragraph", "runs": [{"type": "text", "text": text}]})
}

#[test]
fn a_merge_of_both_formats_sizes_every_header_and_footer_list() {
    let dir = temp_path::TempPath::new("ahwp-merge-head-foot", "dir");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, text) in [("a.hwp", "first"), ("b.hwpx", "second")] {
        let spec = json!({"version": "1.0", "sections": [{
            "header": {"default": [paragraph(&format!("{text} header"))]},
            "footer": {"default": [paragraph(&format!("{text} footer"))]},
            "blocks": [paragraph(text)]
        }]});
        std::fs::write(dir.join("spec.json"), spec.to_string()).unwrap();
        ahwp(&dir, &["compose", "spec.json", "-o", name]);
    }
    for (order, output) in [
        (["a.hwp", "b.hwpx"], "ab.hwp"),
        (["b.hwpx", "a.hwp"], "ba.hwp"),
    ] {
        ahwp(&dir, &["merge", order[0], order[1], "-o", output]);
        let document = hwp5::read_document(&dir.join(output)).unwrap().document;
        let mut lists = 0;
        for section in &document.sections {
            let controls = || section.paragraphs.iter().flat_map(|p| &p.controls);
            let page = controls()
                .find_map(|control| match control {
                    Control::SectionDef(def) => def.page.as_ref(),
                    _ => None,
                })
                .unwrap();
            for control in controls() {
                let Control::Generic(generic) = control else {
                    continue;
                };
                let height = match &generic.ctrl_id {
                    b"head" => page.margin_header.0,
                    b"foot" => page.margin_footer.0,
                    _ => continue,
                };
                let data = &generic.paragraph_lists[0].header_data;
                let field = |at: usize| i32::from_le_bytes(data[at..at + 4].try_into().unwrap());
                assert_eq!(
                    (field(8), field(12)),
                    (page.body_width(), height),
                    "{output}: {}",
                    String::from_utf8_lossy(&generic.ctrl_id)
                );
                lists += 1;
            }
        }
        assert_eq!(lists, 4, "{output}: a header and a footer from each input");
    }
}
