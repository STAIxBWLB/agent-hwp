//! Native hyperlink runs are positional, including when labels repeat.
#[path = "common/temp_path.rs"]
mod temp_path;

use hwp_model::{Control, Document, HwpChar, Paragraph, ctrl_char};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use temp_path::TempPath;

fn workspace(name: &str) -> TempPath {
    let dir = TempPath::new("compose-links", name);
    fs::create_dir_all(&*dir).unwrap();
    dir
}

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

#[track_caller]
fn success(dir: &Path, args: &[&str]) -> Vec<u8> {
    let out = run(dir, args);
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn link(text: &str, url: &str) -> Value {
    json!({"type":"hyperlink","text":text,"url":url})
}

fn paragraph(runs: Value) -> Value {
    json!({"type":"paragraph","runs":runs})
}

fn table(paras: Vec<Value>) -> Value {
    let rows: Vec<_> = paras
        .into_iter()
        .map(|p| json!({"cells":[{"blocks":[p]}]}))
        .collect();
    json!({"type":"table","columns":[{"width_mm":120}],"rows":rows})
}

fn spec(blocks: Value) -> Value {
    json!({"version":"1.0","sections":[{"blocks":blocks}]})
}

#[track_caller]
fn compose(dir: &Path, input: &Value, file: &str) -> Document {
    fs::write(dir.join("in.json"), input.to_string()).unwrap();
    success(dir, &["compose", "in.json", "-o", file, "--report"]);
    let bytes = success(dir, &["cat", file, "--format", "json"]);
    serde_json::from_slice(&bytes).unwrap()
}

fn paragraphs(doc: &Document) -> Vec<&Paragraph> {
    let mut out = Vec::new();
    for p in &doc.sections[0].paragraphs {
        if !p.own_text().is_empty() {
            out.push(p);
        }
        for c in &p.controls {
            if let Control::Table(t) = c {
                for cell in &t.cells {
                    out.extend(&cell.paragraphs);
                }
            }
        }
    }
    out
}

#[test]
fn repeated_labels_keep_distinct_targets_in_body_and_cells() {
    let dir = workspace("pairs");
    let urls = [
        "HTTPS://example.org/a;b?x=1&y=2#top",
        "https://example.org/둘",
        "https://[::1]:8443/c",
    ];
    let body = paragraph(
        json!([{"type":"text","text":"앞 https://example.org/ "},link("안내",urls[0]),{"type":"text","text":" 뒤"}]),
    );
    let input = spec(json!([
        body,
        table(
            urls[1..]
                .iter()
                .map(|url| paragraph(json!([link("안내", url)])))
                .collect()
        )
    ]));
    for file in ["links.hwpx", "links.hwp"] {
        let doc = compose(&dir, &input, file);
        let paras = paragraphs(&doc);
        assert_eq!(paras[0].own_text(), "앞 https://example.org/ 안내 뒤");
        let targets: Vec<_> = paras
            .iter()
            .flat_map(|p| &p.controls)
            .filter_map(hwp_convert::hyperlink_url)
            .collect();
        assert_eq!(targets, urls);
        let fields = hwp_convert::list_fields(&doc);
        assert_eq!(fields.len(), 3);
        assert!(
            fields
                .iter()
                .all(|f| f.ctrl_id == "%hlk" && f.value == "안내")
        );
        success(&dir, &["validate", file]);
        success(&dir, &["lint", file]);
        success(
            &dir,
            &[
                "render",
                file,
                "--pages",
                "1",
                "--dpi",
                "72",
                "-o",
                &format!("{file}.png"),
            ],
        );
    }
}

#[test]
fn scalar_bounds_round_trip() {
    let dir = workspace("bounds");
    let url = format!("https://a/{}", "가".repeat(4086));
    let long = "나".repeat(4096);
    let p = paragraph(json!([link("가", "https://a"), link(&long, &url)]));
    let input = spec(json!([p, table(vec![p.clone()])]));
    for file in ["bounds.hwpx", "bounds.hwp"] {
        let doc = compose(&dir, &input, file);
        let ps = paragraphs(&doc);
        let urls: Vec<_> = ps
            .iter()
            .flat_map(|p| &p.controls)
            .filter_map(hwp_convert::hyperlink_url)
            .collect();
        assert_eq!(urls, ["https://a", &url, "https://a", &url]);
        let fields = hwp_convert::list_fields(&doc);
        let labels: Vec<_> = fields.iter().map(|f| f.value.as_str()).collect();
        assert_eq!(labels, ["가", &long, "가", &long]);
    }
}

#[test]
fn invalid_links_are_atomic_path_specific_and_private() {
    let dir = workspace("invalid");
    let mut missed = Vec::new();
    for (field, values) in [
        (
            "url",
            vec![
                "",
                "x",
                "/relative",
                "http://example.org",
                "mailto:a@example.org",
                "https:///x",
                "https://",
                "https://:80",
                "https://user:secret@example.org/",
                "https://@example.org",
                "https://a/b c",
                "https://a/b\t",
                "https://a/b\n",
                "https://a:99999",
                "https://[bad]",
                "https://a/b￾c",
                "https://a/b￿c",
                &format!("https://a/{}", "a".repeat(4087)),
            ],
        ),
        (
            "text",
            vec![
                "",
                " ",
                "\t",
                "a\rb",
                "a\nb",
                "a\0b",
                "a￾b",
                "a￿b",
                &"가".repeat(4097),
            ],
        ),
    ] {
        let code = if field == "text" {
            "invalid_text"
        } else {
            "invalid_value"
        };
        for (case, bad) in values.into_iter().enumerate() {
            let mut l = link("안내", "https://example.org");
            l[field] = json!(bad);
            let p = paragraph(json!([l]));
            for (block, suffix) in [
                (p.clone(), ""),
                (table(vec![p]), ".rows[0].cells[0].blocks[0]"),
            ] {
                let path = format!("$.sections[0].blocks[0]{suffix}.runs[0].{field}");
                fs::write(dir.join("in.json"), spec(json!([block])).to_string()).unwrap();
                for file in ["out.hwp", "out.hwpx"] {
                    let target = dir.join(file);
                    fs::write(&target, b"unchanged").unwrap();
                    for dry in [true, false] {
                        let mut args = vec!["compose", "in.json", "--report", "-o", file];
                        if dry {
                            args.push("--dry-run");
                        }
                        let result = run(&dir, &args);
                        let msg = format!(
                            "{}{}",
                            String::from_utf8_lossy(&result.stderr),
                            String::from_utf8_lossy(&result.stdout)
                        );
                        assert!(!msg.contains("secret") && !msg.contains("user:"));
                        if result.status.code() != Some(1)
                            || !msg.contains(&path)
                            || !msg.contains(code)
                        {
                            missed.push(format!("{path} case {case}, {file}, dry={dry}"));
                        }
                        if fs::read(&target).unwrap() != b"unchanged" {
                            missed.push(format!("{path} case {case} overwrote {file}"));
                            fs::write(&target, b"unchanged").unwrap();
                        }
                        assert_eq!(fs::read_dir(&*dir).unwrap().count(), 2);
                    }
                    fs::remove_file(target).unwrap();
                }
            }
        }
    }
    assert!(missed.is_empty(), "{}", missed.join("\n"));
}

#[test]
fn exhaustive_style_and_link_boundaries() {
    let dir = workspace("positions");
    let mut blocks = Vec::new();
    // Four runs over ordinary, bold, and link states include a shared span of
    // three runs, adjacent links, and either side of a whitespace boundary.
    for n in 0..81 {
        let runs: Vec<_> = (0..4)
            .map(|i| {
                let text = ["가 ", "😀", " 나", "끝"][i];
                match n / 3usize.pow(i as u32) % 3 {
                    2 => link(text, &format!("https://example.org/{i}")),
                    b => json!({"type":"text","text":text,"bold":b==1}),
                }
            })
            .collect();
        blocks.push(paragraph(json!(runs)));
    }
    let input = spec(json!(blocks));
    for file in ["positions.hwpx", "positions.hwp"] {
        let doc = compose(&dir, &input, file);
        let ps = paragraphs(&doc);
        assert_eq!(ps.len(), 81);
        for (n, p) in ps.iter().enumerate() {
            assert_eq!(p.own_text(), "가 😀 나끝");
            assert!(
                p.char_shape_runs
                    .windows(2)
                    .all(|pair| pair[0].0 < pair[1].0)
            );
            let mut chars = p.chars.iter();
            let (mut scalar, mut wchar, mut links) = (0, 0, 0);
            let mut ranges = Vec::new();
            for (i, text) in ["가 ", "😀", " 나", "끝"].iter().enumerate() {
                let mode = n / 3usize.pow(i as u32) % 3;
                let start = (scalar, wchar);
                if mode == 2 {
                    let Some(HwpChar::ExtCtrl {
                        code: ctrl_char::FIELD_START,
                        ctrl_index: Some(idx),
                        ctrl_id,
                        ..
                    }) = chars.next()
                    else {
                        panic!("missing start {file} {n} {i}")
                    };
                    assert_eq!(ctrl_id, b"%hlk");
                    assert_eq!(
                        hwp_convert::hyperlink_url(&p.controls[*idx as usize]).unwrap(),
                        format!("https://example.org/{i}")
                    );
                    links += 1;
                    wchar += 8;
                }
                for ch in text.chars() {
                    assert_eq!(chars.next(), Some(&HwpChar::Text(ch)), "{file} {n} {i}");
                    let id = p
                        .char_shape_runs
                        .iter()
                        .rfind(|(at, _)| *at <= wchar)
                        .unwrap()
                        .1;
                    let shape = &doc.header.char_shapes[id.0 as usize];
                    assert_eq!(shape.is_bold(), mode == 1, "{file} {n} {i}");
                    assert_eq!(
                        shape.underline_kind() == 1 && shape.text_color == 0x00ff0000,
                        mode == 2,
                        "{file} {n} {i}"
                    );
                    scalar += 1;
                    wchar += ch.len_utf16() as u32;
                }
                if mode == 2 {
                    assert!(matches!(
                        chars.next(),
                        Some(HwpChar::InlineCtrl {
                            code: ctrl_char::FIELD_END,
                            ..
                        })
                    ));
                    wchar += 8;
                    ranges.push((start, (scalar, wchar)));
                }
            }
            assert!(
                ranges
                    .windows(2)
                    .all(|pair| pair[0].1.0 <= pair[1].0.0 && pair[0].1.1 <= pair[1].0.1)
            );
            assert_eq!(p.controls.len(), links);
            assert_eq!(p.own_text().chars().count(), scalar);
            assert!(chars.all(|ch| matches!(ch, HwpChar::CharCtrl(13))));
            assert_eq!(p.wchar_len(), wchar + u32::from(file.ends_with(".hwp")));
        }
    }
}
