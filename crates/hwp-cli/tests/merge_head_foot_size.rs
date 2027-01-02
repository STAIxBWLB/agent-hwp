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
    std::fs::create_dir(&*dir).unwrap();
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

/// A header, footer or note whose list is empty in the `.hwpx`, or in the JSON of one, has a paragraph with a line in the
/// `.hwp`, as every list of Hangul has (#995).
#[test]
fn an_empty_list_has_a_paragraph_with_a_line() {
    let dir = temp_path::TempPath::new("ahwp-empty-list", "dir");
    std::fs::create_dir(&*dir).unwrap();
    std::fs::write(dir.join("note.md"), "A note[^1].\n\n[^1]: text\n").unwrap();
    ahwp(&dir, &["new", "--from", "note.md", "-o", "note.hwpx"]);
    let spec = json!({"version": "1.0", "sections": [{
        "header": {"default": [paragraph("header")]},
        "footer": {"default": [paragraph("footer")]},
        "blocks": [paragraph("text")]
    }]});
    std::fs::write(dir.join("spec.json"), spec.to_string()).unwrap();
    ahwp(&dir, &["compose", "spec.json", "-o", "head.hwpx"]);
    for (input, count) in [("note.hwpx", 1), ("head.hwpx", 2)] {
        let mut document = hwpx::read_document(&dir.join(input)).unwrap().document;
        let mut emptied = 0;
        let controls = document.sections[0].paragraphs.iter_mut();
        for control in controls.flat_map(|p| &mut p.controls) {
            if let Control::Generic(generic) = control {
                for list in &mut generic.paragraph_lists {
                    list.paragraphs.clear();
                    emptied += 1;
                }
            }
        }
        assert_eq!(emptied, count, "{input}");
        hwpx::write_document(&document, &dir.join("empty.hwpx")).unwrap();
        ahwp(&dir, &["convert", "empty.hwpx", "-o", "empty.hwp"]);
        // A document model from elsewhere can hold an empty list too, whatever the reader does.
        ahwp(&dir, &["convert", input, "-o", "full.json"]);
        let full = std::fs::read_to_string(dir.join("full.json")).unwrap();
        let mut model = serde_json::from_str(&full).unwrap();
        empty_lists(&mut model);
        std::fs::write(dir.join("empty.json"), model.to_string()).unwrap();
        ahwp(&dir, &["new", "--from", "empty.json", "-o", "json.hwp"]);
        for output in ["empty.hwp", "json.hwp"] {
            let document = hwp5::read_document(&dir.join(output)).unwrap().document;
            let lists: Vec<_> = (document.sections[0].paragraphs.iter())
                .flat_map(|para| &para.controls)
                .filter_map(|control| match control {
                    Control::Generic(generic) => generic.paragraph_lists.first(),
                    _ => None,
                })
                .collect();
            assert_eq!(lists.len(), count, "{input} {output}");
            for list in lists {
                let made = list.paragraphs.iter();
                let made: Vec<_> = made
                    .map(|p| (p.line_segs.len(), p.char_shape_runs.len()))
                    .collect();
                assert_eq!(made, [(1, 1)], "{input} {output}");
            }
        }
    }
}

/// Takes the paragraphs out of every list of a control in a document model.
fn empty_lists(model: &mut Value) {
    match model {
        Value::Object(fields) => {
            for list in (fields.get_mut("paragraph_lists"))
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                list["paragraphs"] = json!([]);
            }
            fields.values_mut().for_each(empty_lists);
        }
        Value::Array(items) => items.iter_mut().for_each(empty_lists),
        _ => {}
    }
}
