//! #876: a two-column `.hwpx` written as `.hwp` keeps its columns, through `convert` and through
//! `paper build` with an `.hwpx` template.

use std::path::{Path, PathBuf};
use std::process::Command;

use hwp_model::{ColumnDef, Control, Document};

#[path = "common/temp_path.rs"]
mod temp_path;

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

fn samples(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/samples")
        .join(name)
}

/// Every column definition of a document, in reading order.
fn column_defs(doc: &Document) -> Vec<ColumnDef> {
    doc.sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .flat_map(|para| &para.controls)
        .filter_map(|control| match control {
            Control::Generic(g) if g.ctrl_id == *b"cold" => g.column_def.clone(),
            _ => None,
        })
        .collect()
}

fn hwpx_template(dir: &Path) -> PathBuf {
    let template = dir.join("tpl.hwpx");
    run(ahwp()
        .arg("convert")
        .arg(samples("journal-template.hwp"))
        .arg("-o")
        .arg(&template));
    template
}

fn two_column(defs: &[ColumnDef]) -> Option<(u16, i32, u8, u8)> {
    defs.iter()
        .find(|def| def.count > 1)
        .map(|def| (def.count, def.gap, def.kind, def.direction))
}

/// AC1: `.hwpx` -> `.hwp` keeps count, gap, kind and direction (read back from the `.hwp`).
#[test]
fn hwpx_to_hwp_keeps_two_columns() {
    let scratch = temp_path::TempPath::new("hwp5-columns", "convert");
    std::fs::create_dir(&scratch).unwrap();
    let dir: &Path = &scratch;
    let template = hwpx_template(dir);
    let source = two_column(&column_defs(
        &hwpx::read_structure(&template).unwrap().document,
    ));
    assert_eq!(source.map(|(count, gap, ..)| (count, gap)), Some((2, 2268)));
    let plain = dir.join("plain.hwp");
    run(ahwp().arg("convert").arg(&template).arg("-o").arg(&plain));
    let written = two_column(&column_defs(&hwp5::read_document(&plain).unwrap().document));
    assert_eq!(written, source, "the .hwp keeps the .hwpx columns");
}

/// AC6: `paper build` from the `.hwpx` template to `.hwp` gives a two-column paper.
#[test]
fn paper_build_from_an_hwpx_template_to_hwp_keeps_two_columns() {
    let scratch = temp_path::TempPath::new("hwp5-columns", "paper");
    std::fs::create_dir(&scratch).unwrap();
    let dir: &Path = &scratch;
    let template = hwpx_template(dir);
    let map = dir.join("map.json");
    run(ahwp()
        .args(["paper", "inspect"])
        .arg(&template)
        .arg("--json")
        .arg("-o")
        .arg(&map));
    let paper = dir.join("paper.hwp");
    run(ahwp()
        .args(["paper", "build", "--template"])
        .arg(&template)
        .arg("--map")
        .arg(&map)
        .arg("--from")
        .arg(samples("journal-manuscript.md"))
        .arg("-o")
        .arg(&paper));
    let written = two_column(&column_defs(&hwp5::read_document(&paper).unwrap().document));
    assert_eq!(
        written.map(|(count, gap, ..)| (count, gap)),
        Some((2, 2268)),
        "the built paper has two columns"
    );
}

/// A fresh `.hwpx` whose one column definition is replaced by `col_pr`.
fn hwpx_with_columns(dir: &Path, name: &str, col_pr: &str) -> PathBuf {
    use std::io::{Read as _, Write as _};
    let source = dir.join("s.md");
    std::fs::write(&source, "alpha\n\nbeta\n").unwrap();
    let fresh = dir.join(format!("fresh-{name}.hwpx"));
    run(ahwp()
        .args(["new", "--from"])
        .arg(&source)
        .arg("-o")
        .arg(&fresh));
    let out = dir.join(format!("{name}.hwpx"));
    let mut archive = zip::ZipArchive::new(std::fs::File::open(&fresh).unwrap()).unwrap();
    let mut writer = zip::ZipWriter::new(std::fs::File::create(&out).unwrap());
    let mut replaced = 0;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap();
        let entry_name = entry.name().unwrap().into_owned();
        let options =
            zip::write::SimpleFileOptions::default().compression_method(entry.compression());
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        if entry_name == "Contents/section0.xml" {
            let xml = String::from_utf8(bytes).unwrap();
            let start = xml.find("<hp:colPr").expect("a column definition");
            let end = start + xml[start..].find("/>").expect("an empty colPr") + 2;
            bytes = format!("{}{col_pr}{}", &xml[..start], &xml[end..]).into_bytes();
            replaced += 1;
        }
        writer.start_file(entry_name, options).unwrap();
        writer.write_all(&bytes).unwrap();
    }
    writer.finish().unwrap();
    assert_eq!(replaced, 1, "the section holds the column definition");
    out
}

fn edit_to_hwp_with_verify(input: &Path, out: &Path) -> std::process::Output {
    ahwp()
        .arg("edit")
        .arg(input)
        .arg("-o")
        .arg(out)
        .args(["--replace", "beta=>BETA", "--verify"])
        .output()
        .unwrap()
}

/// `edit --verify` accepts the column payload the HWP5 writer builds from the definition, with
/// and without a divider, and the `.hwp` keeps the two columns.
#[test]
fn two_column_hwpx_edit_to_hwp_passes_verify() {
    let scratch = temp_path::TempPath::new("hwp5-columns", "verify");
    std::fs::create_dir(&scratch).unwrap();
    let dir: &Path = &scratch;
    let open =
        r#"<hp:colPr id="" type="NEWSPAPER" layout="LEFT" colCount="2" sameSz="1" sameGap="2268""#;
    for (name, col_pr) in [
        ("plain", format!("{open}/>")),
        (
            "solid",
            format!(
                r##"{open}><hp:colLine type="SOLID" width="0.12 mm" color="#000000"/></hp:colPr>"##
            ),
        ),
        (
            "none",
            format!(
                r##"{open}><hp:colLine type="NONE" width="0.12 mm" color="#000000"/></hp:colPr>"##
            ),
        ),
    ] {
        let input = hwpx_with_columns(dir, name, &col_pr);
        let out = dir.join(format!("{name}.hwp"));
        let result = edit_to_hwp_with_verify(&input, &out);
        assert!(
            result.status.success(),
            "{name}: a kept two-column definition passes --verify: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let written = two_column(&column_defs(&hwp5::read_document(&out).unwrap().document));
        assert_eq!(written, Some((2, 2268, 0, 0)), "{name}");
    }
}

/// The first cold payload of a `.hwp`.
fn first_cold_payload(path: &Path) -> Vec<u8> {
    let doc = hwp5::read_document(path).unwrap().document;
    doc.sections[0]
        .paragraphs
        .iter()
        .flat_map(|para| &para.controls)
        .find_map(|control| match control {
            Control::Generic(g) if g.ctrl_id == *b"cold" => Some(g.data.clone()),
            _ => None,
        })
        .unwrap()
}

/// The first `hp:colPr` element, with its children, of a `.hwpx`.
fn first_col_pr(path: &Path) -> String {
    let xml = section0(path);
    let start = xml.find("<hp:colPr").unwrap();
    let end = xml[start..].find("</hp:colPr>").expect("colPr children") + "</hp:colPr>".len();
    xml[start..start + end].to_string()
}

/// #935: columns of unequal width keep every stored width and gap and the divider in every
/// direction, `.hwp` output is the payload Hangul saves for the same definition, and `--verify`
/// accepts it.
#[test]
fn unequal_columns_survive_every_conversion() {
    let scratch = temp_path::TempPath::new("hwp5-columns", "unequal");
    std::fs::create_dir(&scratch).unwrap();
    let dir: &Path = &scratch;
    let open =
        r#"<hp:colPr id="" type="NEWSPAPER" layout="LEFT" colCount="2" sameSz="0" sameGap="0">"#;
    let line =
        |name: &str| format!(r##"<hp:colLine type="{name}" width="0.4 mm" color="#112233"/>"##);
    let halves =
        r#"<hp:colSz width="14000" gap="2268"/><hp:colSz width="26252" gap="0"/></hp:colPr>"#;
    let cases: [(&str, String, [u8; 18]); 3] = [
        (
            "solid",
            format!("{open}{}{halves}", line("SOLID")),
            [
                0x08, 0, 0, 0, 0xb0, 0x36, 0xdc, 0x08, 0x8c, 0x66, 0, 0, 1, 6, 0x11, 0x22, 0x33, 0,
            ],
        ),
        (
            "none",
            format!("{open}{}{halves}", line("NONE")),
            [
                0x08, 0, 0, 0, 0xb0, 0x36, 0xdc, 0x08, 0x8c, 0x66, 0, 0, 0, 6, 0x11, 0x22, 0x33, 0,
            ],
        ),
        (
            "left",
            format!(
                r#"{open}<hp:colSz width="10339" gap="1747"/><hp:colSz width="20682" gap="0"/></hp:colPr>"#
            ),
            [
                0x08, 0, 0, 0, 0x63, 0x28, 0xd3, 0x06, 0xca, 0x50, 0, 0, 0, 0, 0, 0, 0, 0,
            ],
        ),
    ];
    for (name, col_pr, payload) in cases {
        let input = hwpx_with_columns(dir, name, &col_pr);
        let convert = |from: &Path, to: &Path| {
            let result = ahwp()
                .arg("convert")
                .arg(from)
                .arg("-o")
                .arg(to)
                .output()
                .unwrap();
            let stderr = String::from_utf8_lossy(&result.stderr).into_owned();
            assert!(result.status.success(), "{name}: {stderr}");
            assert!(!stderr.contains("단 정의"), "{name}: {stderr}");
        };

        let again = dir.join(format!("{name}-again.hwpx"));
        convert(&input, &again);
        assert_eq!(first_col_pr(&again), col_pr, "{name}: .hwpx to .hwpx");

        let hwp = dir.join(format!("{name}.hwp"));
        convert(&input, &hwp);
        assert_eq!(first_cold_payload(&hwp), payload, "{name}: .hwpx to .hwp");

        let back = dir.join(format!("{name}-back.hwpx"));
        convert(&hwp, &back);
        let written = first_col_pr(&back);
        if name == "left" {
            // The payload always holds divider bytes; all zero is the divider type "none".
            assert_eq!(
                column_defs(&hwpx::read_document(&back).unwrap().document)[0].widths,
                [10339, 20682],
                "{written}"
            );
        } else {
            assert_eq!(written, col_pr, "{name}: .hwp to .hwpx");
        }

        let edited = dir.join(format!("{name}-edited.hwp"));
        let result = edit_to_hwp_with_verify(&input, &edited);
        assert!(
            result.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(first_cold_payload(&edited), payload, "{name}: edit");
    }
}

/// A `colSz` list that does not describe the columns cannot be written to `.hwp`: `--verify`
/// refuses it, and a plain convert writes equal columns and says so.
#[test]
fn a_width_list_of_the_wrong_length_fails_verify_and_warns() {
    let scratch = temp_path::TempPath::new("hwp5-columns", "short-list");
    std::fs::create_dir(&scratch).unwrap();
    let dir: &Path = &scratch;
    let input = hwpx_with_columns(
        dir,
        "short",
        r#"<hp:colPr id="" type="NEWSPAPER" layout="LEFT" colCount="2" sameSz="0" sameGap="0"><hp:colSz width="12000" gap="2268"/></hp:colPr>"#,
    );
    let out = dir.join("short.hwp");
    let result = edit_to_hwp_with_verify(&input, &out);
    assert!(!result.status.success(), "a lost width fails --verify");
    assert!(!out.exists(), "nothing is written");
    let result = ahwp()
        .arg("convert")
        .arg(&input)
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(result.status.success(), "{stderr}");
    assert!(
        stderr.contains("너비가 같은 단 2개") && stderr.contains("원본 파일"),
        "the warning states what is written and the next step: {stderr}"
    );
    let written: Vec<(u16, i32, bool)> = column_defs(&hwp5::read_document(&out).unwrap().document)
        .iter()
        .map(|def| (def.count, def.gap, def.same_width))
        .collect();
    assert_eq!(written, [(2, 0, true)]);
}

/// The first section's XML of a `.hwpx`.
fn section0(path: &Path) -> String {
    use std::io::Read as _;
    let mut archive = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut xml = String::new();
    archive
        .by_name("Contents/section0.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    xml
}

/// The `hp:colLine` type names of a `.hwpx`, in document order.
fn col_line_types(path: &Path) -> Vec<String> {
    section0(path)
        .split("<hp:colLine type=\"")
        .skip(1)
        .map(|rest| rest[..rest.find('"').unwrap()].to_string())
        .collect()
}

/// Hangul pairs the divider name `DOT` with COLDEF code 2 and `DASH` with 3, as on border edges
/// (#892) and tab leaders (#896). Each direction is checked against the native code, so a swap in
/// both the reader and the writer cannot cancel out.
#[test]
fn dash_and_dot_dividers_use_the_codes_hangul_saves() {
    let scratch = temp_path::TempPath::new("hwp5-columns", "divider-codes");
    std::fs::create_dir(&scratch).unwrap();
    let dir: &Path = &scratch;
    let mut failures = Vec::new();
    for (name, code) in [("SOLID", 1_u8), ("DOT", 2), ("DASH", 3)] {
        // .hwpx -> .hwp: the whole payload Hangul saves for this definition.
        let input = hwpx_with_columns(
            dir,
            name,
            &format!(
                r##"<hp:colPr id="" type="NEWSPAPER" layout="LEFT" colCount="2" sameSz="1" sameGap="1002"><hp:colLine type="{name}" width="0.4 mm" color="#112233"/></hp:colPr>"##
            ),
        );
        let hwp = dir.join(format!("{name}.hwp"));
        run(ahwp().arg("convert").arg(&input).arg("-o").arg(&hwp));
        let doc = hwp5::read_document(&hwp).unwrap().document;
        let payload = doc.sections[0]
            .paragraphs
            .iter()
            .flat_map(|para| &para.controls)
            .find_map(|control| match control {
                Control::Generic(g) if g.ctrl_id == *b"cold" => Some(g.data.clone()),
                _ => None,
            })
            .unwrap();
        let hangul = [
            0x08, 0x10, 0xea, 0x03, 0, 0, code, 0x06, 0x11, 0x22, 0x33, 0,
        ];
        if payload != hangul {
            failures.push(format!("{name} to .hwp: {payload:02x?}"));
        }

        // .hwp -> .hwpx: from a native payload that holds the code.
        let mut doc = hwp5::read_document(&samples("journal-template.hwp"))
            .unwrap()
            .document;
        for control in doc.sections[0]
            .paragraphs
            .iter_mut()
            .flat_map(|para| &mut para.controls)
        {
            if let Control::Generic(g) = control
                && g.column_def.as_ref().is_some_and(|def| def.count == 2)
            {
                g.data[6] = code;
            }
        }
        let native = dir.join(format!("native-{name}.hwp"));
        hwp5::write_document_with_report(&doc, &native, &hwp5::WriteOptions::default()).unwrap();
        let out = dir.join(format!("native-{name}.hwpx"));
        run(ahwp().arg("convert").arg(&native).arg("-o").arg(&out));
        let types = col_line_types(&out);
        if types != [name] {
            failures.push(format!("code {code} to .hwpx: {types:?}"));
        }

        // .hwpx -> .hwpx keeps the name.
        let again = dir.join(format!("{name}-again.hwpx"));
        run(ahwp().arg("convert").arg(&input).arg("-o").arg(&again));
        assert_eq!(col_line_types(&again), [name]);
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
