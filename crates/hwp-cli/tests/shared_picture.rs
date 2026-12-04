use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

use hwp_model::{BinDataId, BinRef, Control};
use serde_json::{Value, json};

#[path = "common/temp_path.rs"]
mod temp_path;

fn ahwp() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
}

fn assert_picture_images(path: &Path, image: &[u8]) {
    let saved = hwp5::read_document(path).unwrap().document;
    let pictures = saved.sections[0]
        .paragraphs
        .iter()
        .flat_map(|paragraph| &paragraph.controls)
        .filter_map(|control| match control {
            Control::Picture(picture) => Some(saved.resolve_bin(&picture.bin_ref)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(pictures, vec![Some(image), Some(image)]);
}

#[test]
fn new_from_json_keeps_native_and_synthesized_picture_images() {
    let dir = temp_path::TempPath::new("hwp702", "shared-picture");
    std::fs::create_dir_all(&*dir).unwrap();
    let image_path = dir.join("asset.gif");
    let image = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff\x2c\0\0\0\0\x01\0\x01\0\0\x02\x02\x44\x01\0\x3b";
    std::fs::write(&image_path, image).unwrap();

    let mut seed = hwp_convert::from_markdown("image anchor");
    hwp_convert::insert_image(
        &mut seed,
        "anchor",
        &image_path,
        hwp_convert::ImageSize::Mm(20.0, 10.0),
    )
    .unwrap();
    let source = dir.join("source.hwp");
    hwp5::write_document(&seed, &source, &hwp5::WriteOptions::default()).unwrap();
    let mut doc = hwp5::read_document(&source).unwrap().document;
    let paragraphs = &mut doc.sections[0].paragraphs;
    let mut added = paragraphs
        .iter()
        .find(|paragraph| {
            paragraph
                .controls
                .iter()
                .any(|c| matches!(c, Control::Picture(_)))
        })
        .unwrap()
        .clone();
    for control in &mut added.controls {
        if let Control::Picture(picture) = control {
            picture.common_data.clear();
            picture.extras.clear();
            picture.bin_ref = BinRef::Id(BinDataId(1));
        }
    }
    paragraphs.push(added);
    let json = hwp_convert::to_json(&doc, false, true).unwrap();
    let ir = dir.join("edited.json");
    std::fs::write(&ir, &json).unwrap();

    let cli = dir.join("cli.hwp");
    let out = ahwp()
        .arg("new")
        .arg("--from")
        .arg(&ir)
        .arg("-o")
        .arg(&cli)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_picture_images(&cli, image);

    let mcp = dir.join("mcp.hwp");
    let mut child = ahwp()
        .args(["mcp", "--root"])
        .arg(&*dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for request in [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{
            "name":"hwp_new","arguments":{"output":mcp,"json":json}}}),
    ] {
        writeln!(stdin, "{request}").unwrap();
    }
    drop(stdin);
    let reply = child.wait_with_output().unwrap();
    assert!(
        reply.status.success(),
        "{}",
        String::from_utf8_lossy(&reply.stderr)
    );
    let reply = String::from_utf8(reply.stdout).unwrap();
    let result = reply
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|value| value["id"] == 2)
        .expect("hwp_new response");
    assert_eq!(result["result"]["isError"], false, "{result}");
    assert_picture_images(&mcp, image);
}
