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

/// Behind an `.hwp`, the paragraphs of an `.hwpx` are still written as those of a converted document:
/// a blank one in a table cell has a character shape (rule A7), and the plain text in the caption of
/// a group without drawings moves into the text, in both orders (#995).
#[test]
fn a_merge_writes_blank_cells_and_plain_captions_in_both_orders() {
    use std::io::{Read as _, Write as _};

    let dir = temp_path::TempPath::new("ahwp-merge-cell", "dir");
    std::fs::create_dir(&*dir).unwrap();
    let table = json!({"type": "table", "columns": [{"width_mm": 40}],
        "rows": [{"height_mm": 10, "cells": [{"blocks": [paragraph("CELL")]}]},
            {"height_mm": 10, "cells": [{"blocks": [paragraph("REMOVED")]}]}]});
    for (name, blocks) in [
        ("cover.hwp", json!([paragraph("cover")])),
        ("full.hwpx", json!([paragraph("form"), table])),
    ] {
        let spec = json!({"version": "1.0", "sections": [{"blocks": blocks}]});
        std::fs::write(dir.join("spec.json"), spec.to_string()).unwrap();
        ahwp(&dir, &["compose", "spec.json", "-o", name]);
    }
    let mut full =
        zip::ZipArchive::new(std::fs::File::open(dir.join("full.hwpx")).unwrap()).unwrap();
    let mut form = zip::ZipWriter::new(std::fs::File::create(dir.join("form.hwpx")).unwrap());
    for index in 0..full.len() {
        let mut entry = full.by_index(index).unwrap();
        let name = entry.name().unwrap().into_owned();
        let options =
            zip::write::SimpleFileOptions::default().compression_method(entry.compression());
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        if name == "Contents/section0.xml" {
            let xml = String::from_utf8(bytes).unwrap();
            let text = xml.find("CELL").unwrap();
            let start = xml[..text].rfind("<hp:p ").unwrap();
            let end = text + xml[text..].find("</hp:p>").unwrap() + "</hp:p>".len();
            let group = r#"<hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0"><hp:container id="1"><hp:sz width="6000" height="2400"/><hp:pos treatAsChar="1" vertOffset="0" horzOffset="0"/><hp:caption side="BOTTOM" gap="240" lastWidth="3200"><hp:subList><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0"><hp:t>group caption</hp:t></hp:run></hp:p></hp:subList></hp:caption></hp:container></hp:run></hp:p>"#;
            // The list of the other cell has one tag and no paragraph.
            let none = xml.find("REMOVED").unwrap();
            let open = xml[..none].rfind("<hp:subList").unwrap();
            let shut = none + xml[none..].find("</hp:subList>").unwrap() + "</hp:subList>".len();
            assert!(end < open, "setup: {xml}");
            let xml = format!("{}<hp:subList/>{}", &xml[..open], &xml[shut..]);
            let close = xml.rfind("</hs:sec>").unwrap();
            bytes = format!(
                "{}<hp:p paraPrIDRef=\"0\" styleIDRef=\"0\"/>{}{group}{}",
                &xml[..start],
                &xml[end..close],
                &xml[close..]
            )
            .into_bytes();
        }
        form.start_file(name, options).unwrap();
        form.write_all(&bytes).unwrap();
    }
    form.finish().unwrap();
    for (order, output) in [
        (["cover.hwp", "form.hwpx"], "hwp-first.hwp"),
        (["form.hwpx", "cover.hwp"], "hwpx-first.hwp"),
    ] {
        ahwp(&dir, &["merge", order[0], order[1], "-o", output]);
        let document = hwp5::read_document(&dir.join(output)).unwrap().document;
        let cells: Vec<_> = (document.sections.iter().flat_map(|s| &s.paragraphs))
            .flat_map(|para| &para.controls)
            .filter_map(|control| match control {
                Control::Table(table) => Some(&table.cells),
                _ => None,
            })
            .flatten()
            .collect();
        assert_eq!(cells.len(), 2, "{output}");
        for cell in cells {
            assert_eq!(cell.paragraphs.len(), 1, "{output}");
            let para = &cell.paragraphs[0];
            assert_eq!(para.plain_text().trim(), "", "setup: {output}");
            assert_eq!(para.char_shape_runs.len(), 1, "{output}");
        }
        assert!(document.plain_text().contains("group caption"), "{output}");
    }
}

/// The text of a box that the `.hwp` cannot hold moves below its paragraph, and its lines with it: they
/// do not start again at the top, which reads as a page break (#995).
#[test]
fn a_moved_text_box_has_the_lines_of_its_new_place() {
    let dir = temp_path::TempPath::new("ahwp-moved-box", "dir");
    std::fs::create_dir(&*dir).unwrap();
    let spec = json!({"version": "2.0",
        "document": {"version": "1.0", "sections": [{"blocks":
            [paragraph("first"), paragraph("second"), paragraph("third")]}]},
        "visuals": [{"id": "box", "location": {"section": 0, "paragraph": 2},
            "policy": {"hwpx": "required_native"}, "alt": "A box.", "width_mm": 60, "height_mm": 24,
            "content": {"type": "text_box", "text": "one\ntwo", "fill": "#F2F4F7", "border": "#344054"}}]});
    std::fs::write(dir.join("spec.json"), spec.to_string()).unwrap();
    ahwp(&dir, &["compose", "spec.json", "-o", "box.hwpx"]);
    ahwp(&dir, &["convert", "box.hwpx", "-o", "box.hwp"]);
    let document = hwp5::read_document(&dir.join("box.hwp")).unwrap().document;
    let text = document.plain_text();
    let at = |word: &str| text.find(word).unwrap_or_else(|| panic!("{word}: {text}"));
    assert!(
        at("second") < at("one") && at("two") < at("third"),
        "{text}"
    );
    let tops: Vec<i32> = (document.sections[0].paragraphs.iter())
        .flat_map(|para| &para.line_segs)
        .map(|line| line.v_pos)
        .collect();
    let lined = |para: &hwp_model::Paragraph| !para.line_segs.is_empty();
    assert!(document.sections[0].paragraphs.iter().all(lined));
    assert!(tops.is_sorted_by(|a, b| a < b), "{tops:?}");
}

/// A header, footer or note whose list is empty in the `.hwpx`, or in the JSON of one, has a
/// paragraph with a line in the `.hwp`, as every list of Hangul has (#995).
#[test]
fn an_empty_list_has_a_paragraph_with_a_line() {
    let dir = temp_path::TempPath::new("ahwp-empty-list", "dir");
    std::fs::create_dir(&*dir).unwrap();
    let note = "A note[^1].\n\n| a | b |\n|---|---|\n| c | d |\n\n[^1]: text\n";
    std::fs::write(dir.join("note.md"), note).unwrap();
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
            for control in (document.sections[0].paragraphs.iter()).flat_map(|p| &p.controls) {
                let Control::Table(table) = control else {
                    continue;
                };
                assert_eq!(table.cells.len(), 4, "{output}");
                for cell in &table.cells {
                    assert_eq!(cell.paragraphs.len(), 1, "{output}");
                    let para = &cell.paragraphs[0];
                    assert_eq!(para.line_segs.len(), 1, "{output}");
                    assert_eq!(para.char_shape_runs.len(), 1, "{output}");
                    assert_eq!(para.plain_text().is_empty(), output == "json.hwp");
                }
            }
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
            for cell in (fields.get_mut("cells"))
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                cell["paragraphs"] = json!([]);
            }
            fields.values_mut().for_each(empty_lists);
        }
        Value::Array(items) => items.iter_mut().for_each(empty_lists),
        _ => {}
    }
}
