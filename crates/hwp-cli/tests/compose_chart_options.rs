//! Native DrawingML, visual policy and atomic refusal for chart options.
#[path = "common/temp_path.rs"]
mod temp_path;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::Path,
    process::{Command, Output},
};
use temp_path::TempPath;

fn example(version: u8) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../examples/document-spec-v{version}/chart-options.json"
    ));
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn workspace(name: &str) -> TempPath {
    let dir = TempPath::new("compose-charts", name);
    fs::create_dir_all(&*dir).unwrap();
    dir
}

fn compose(dir: &Path, spec: &Value, target: &str, dry: bool) -> Output {
    fs::write(dir.join("input.json"), spec.to_string()).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ahwp"));
    cmd.current_dir(dir)
        .args(["compose", "input.json", "--report", "-o", target]);
    if dry {
        cmd.arg("--dry-run");
    }
    cmd.output().unwrap()
}

#[track_caller]
fn report(output: Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[track_caller]
fn refused(dir: &Path, spec: &Value, target: &str, reason: &str) {
    let path = dir.join(target);
    fs::write(&path, b"prior output").unwrap();
    for dry in [true, false] {
        let out = compose(dir, spec, target, dry);
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && error.contains(reason),
            "expected {reason} (dry={dry}), got {error}"
        );
        assert_eq!(fs::read(&path).unwrap(), b"prior output");
    }
}

fn part(path: &Path, index: usize) -> String {
    let mut zip = zip::ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
    let mut xml = String::new();
    zip.by_name(&format!("Chart/chart{index}.xml"))
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    xml
}

#[test]
fn native_options_preserve_the_source_values_and_point_order() {
    let dir = workspace("native");
    let spec = example(1);
    report(compose(&dir, &spec, "native.hwpx", false));
    let path = dir.join("native.hwpx");
    let bars = part(&path, 1);
    for expected in [
        r#"<c:barDir val="bar""#,
        r#"<c:dLblPos val="outEnd""#,
        r#"<c:dLblPos val="inEnd""#,
        r#"formatCode="0.0""#,
        r#"<c:gapWidth val="65""#,
        "<c:majorGridlines",
        "<c:min ",
        "<c:max ",
    ] {
        assert!(bars.contains(expected), "{expected} missing in {bars}");
    }
    let stacked = part(&path, 2);
    assert!(stacked.contains(r#"<c:grouping val="percentStacked""#));
    assert!(stacked.contains("<c:dLbl>"));
    assert_eq!(stacked.matches("<c:ser>").count(), 3);
    for (idx, colors) in [
        (3, &["17568C", "F27935", "329170"][..]),
        (4, &["17568C", "329170", "F27935", "993366"][..]),
    ] {
        let xml = part(&path, idx);
        let points: Vec<_> = xml
            .split("<c:dPt>")
            .skip(1)
            .map(|s| s.split("</c:dPt>").next().unwrap())
            .collect();
        assert_eq!(points.len(), colors.len());
        for (point, color) in points.iter().zip(colors) {
            assert!(point.contains(color));
        }
    }
    let line = part(&path, 5);
    assert!(line.contains("<c:marker>") && line.contains("<c:dLbls>"));
    let doc = hwpx::read_document(&path).unwrap().document;
    let charts: Vec<_> = doc.sections[0]
        .paragraphs
        .iter()
        .flat_map(|p| &p.controls)
        .filter_map(|c| match c {
            hwp_model::Control::Generic(g) => {
                Some(serde_json::to_value(g.chart.as_deref()?.data.as_deref()?).unwrap())
            }
            _ => None,
        })
        .collect();
    assert_eq!(charts.len(), 5);
    assert_eq!(charts[0]["series"][0]["values"][0], 35.125);
    assert_eq!(charts[0]["gap_width_percent"], 65);
    assert_eq!(charts[0]["axes"]["y"]["max"], 100.0);
    assert_eq!(
        charts[0]["series"][1]["data_labels"]["position"],
        "inside_end"
    );
    assert_eq!(charts[1]["stacking"], "percent");
    assert_eq!(charts[1]["series"][2]["point_labels"]["0"], false);
    assert_eq!(charts[1]["series"][2]["values"][0], 0.001);
    assert_eq!(
        charts[2]["series"][0]["point_colors"],
        json!(["#17568C", "#F27935", "#329170"])
    );
    assert_eq!(charts[4]["data_labels"]["show"], true);
}

#[test]
fn policy_selects_the_reported_representation_before_writing() {
    let dir = workspace("policy");
    let spec = example(2);
    for (target, representation) in [("out.hwp", "visual_fallback"), ("out.hwpx", "native")] {
        let dry = report(compose(&dir, &spec, target, true));
        assert!(!dir.join(target).exists());
        let written = report(compose(&dir, &spec, target, false));
        assert_eq!(dry["visuals"], written["visuals"]);
        let visuals = written["visuals"].as_array().unwrap();
        assert_eq!(visuals.len(), 5);
        for (i, visual) in visuals.iter().enumerate() {
            assert_eq!(visual["id"], spec["visuals"][i]["id"]);
            assert_eq!(visual["resolved_representation"], representation);
            if target == "out.hwp" {
                assert!(
                    visual["capability_reason"]
                        .as_str()
                        .unwrap()
                        .contains("chart_picture")
                );
                assert_eq!(visual["media_type"], "image/png");
            } else {
                assert!(part(&dir.join(target), i + 1).contains("<c:chart>"));
            }
        }
    }
    let native = hwpx::read_document(&dir.join("out.hwpx")).unwrap().document;
    let descriptions: Vec<_> = native.sections[0]
        .paragraphs
        .iter()
        .flat_map(|p| &p.controls)
        .filter_map(|c| match c {
            hwp_model::Control::Generic(g) => {
                serde_json::to_value(g.chart.as_ref()?).ok()?["description"]
                    .as_str()
                    .map(str::to_owned)
            }
            _ => None,
        })
        .collect();
    assert_eq!(descriptions.len(), 5);
    for (i, description) in descriptions.iter().enumerate() {
        assert!(description.contains(spec["visuals"][i]["alt"].as_str().unwrap()));
    }
    let doc = hwp5::read_document(&dir.join("out.hwp")).unwrap().document;
    assert_eq!(doc.bin_streams.len(), 5);
    assert!(
        doc.bin_streams
            .iter()
            .all(|stream| stream.data.starts_with(&[137, 80, 78, 71]))
    );
    assert_eq!(
        doc.sections[0]
            .paragraphs
            .iter()
            .flat_map(|p| &p.controls)
            .filter(|c| matches!(c, hwp_model::Control::Picture(_)))
            .count(),
        5
    );
}

#[test]
fn legacy_chart_bytes_and_hwp_preflight() {
    let dir = workspace("legacy");
    let spec = json!({"version":"1.0","sections":[{"blocks":[{"type":"chart","width_mm":100,"height_mm":48,"data":{"kind":"bar","categories":["A","B"],"series":[{"name":"Sales","values":[40,60]}]}}]}]});
    report(compose(&dir, &spec, "legacy.hwpx", false));
    // Digest of the original uncompressed part, independent of ZIP timestamps.
    assert_eq!(
        Sha256::digest(part(&dir.join("legacy.hwpx"), 1).as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>(),
        "e983bf16178005b1ddac01fe88b1c4f290bafda102af8241a47586485293779a"
    );
    for input in [spec.clone(), json!({"version":"2.0","document":spec})] {
        refused(&dir, &input, "legacy.hwp", "chart_control_unrepresentable");
    }
}

#[test]
fn omitted_or_required_native_policy_never_rasterizes() {
    let dir = workspace("refused");
    let mut spec = example(2);
    for policy in [json!({}), json!({"hwp":"required_native"})] {
        spec["visuals"][0]["policy"] = policy;
        refused(&dir, &spec, "prior.hwp", "chart_control_unrepresentable");
        for dry in [true, false] {
            let output = compose(&dir, &spec, "prior.hwp", dry);
            let message = String::from_utf8_lossy(&output.stderr);
            assert!(
                !output.status.success()
                    && ["policy.hwp", "prefer_native", "force_visual_fallback"]
                        .iter()
                        .all(|term| message.contains(term)),
                "{message}"
            );
        }
    }
}

#[test]
fn invalid_data_never_replaces_output() {
    let dir = workspace("invalid");
    let mut spec = example(1);
    // Start with a supported control so an unrelated parse error cannot pass.
    report(compose(&dir, &spec, "valid.hwpx", true));
    for (pointer, value, reason) in [
        ("/0/data/series/0/values", json!([1]), "values"),
        (
            "/2/data/series/0/point_colors",
            json!(["#123456"]),
            "point_colors",
        ),
        ("/1/data/series/0/values", json!([-1]), "values"),
        (
            "/1/data/series/2/point_labels",
            json!({"1":false}),
            "point_labels",
        ),
    ] {
        let mut invalid = spec.clone();
        *invalid["sections"][0]["blocks"]
            .pointer_mut(pointer)
            .unwrap_or_else(|| panic!("{pointer}")) = value;
        refused(&dir, &invalid, "prior.hwpx", reason);
    }
    for series in spec["sections"][0]["blocks"][1]["data"]["series"]
        .as_array_mut()
        .unwrap()
    {
        series["values"] = json!([0]);
    }
    refused(&dir, &spec, "prior.hwpx", "positive total");
}

#[test]
fn visual_chart_requires_minor_version_and_honors_forced_picture() {
    let dir = workspace("version");
    let mut spec = example(2);
    spec["version"] = json!("2.0");
    refused(&dir, &spec, "prior.hwpx", "chart_requires_v2_1");
    spec["version"] = json!("2.1");
    spec["visuals"][0]["policy"]["hwpx"] = json!("force_visual_fallback");
    let written = report(compose(&dir, &spec, "forced.hwpx", false));
    assert_eq!(
        written["visuals"][0]["capability_reason"],
        "forced_by_policy; chart_picture"
    );
    assert_eq!(written["visuals"][0]["media_type"], "image/png");
}

#[test]
fn series_label_positions_follow_the_chart_group() {
    let dir = workspace("positions");
    for (kind, stacking, requested, expected) in [
        ("column", "stacked", "outside_end", Some("ctr")),
        ("bar", "percent", "outside_end", Some("ctr")),
        ("line", "none", "outside_end", Some("t")),
        ("scatter", "none", "inside_end", Some("b")),
        ("doughnut", "none", "outside_end", None),
        ("area", "none", "center", None),
        ("pie", "none", "outside_end", Some("outEnd")),
    ] {
        let data = json!({"kind":kind,"stacking":stacking,"series":[{"name":"A","values":[1,2],"data_labels":{"show":true,"position":requested}}]});
        let spec = json!({"version":"1.0","sections":[{"blocks":[{"type":"chart","width_mm":110,"height_mm":50,"data":data}]}]});
        report(compose(&dir, &spec, "positions.hwpx", false));
        let xml = part(&dir.join("positions.hwpx"), 1);
        let series = xml
            .split_once("<c:ser>")
            .unwrap()
            .1
            .split_once("</c:ser>")
            .unwrap()
            .0;
        let position = series
            .split_once(r#"<c:dLblPos val=""#)
            .map(|(_, tail)| tail.split('"').next().unwrap());
        assert_eq!(position, expected, "{kind}, {stacking}");
    }
}

#[test]
fn point_labels_alone_use_an_explicit_shared_position() {
    let dir = workspace("points");
    let spec = json!({"version":"1.0","sections":[{"blocks":[{"type":"chart","width_mm":100,"height_mm":45,"data":{"kind":"line","series":[{"name":"A","values":[1,2],"point_labels":{"1":true}}]}}]}]});
    report(compose(&dir, &spec, "point.hwpx", false));
    let xml = part(&dir.join("point.hwpx"), 1);
    assert!(xml.contains(r#"<c:dLblPos val="t""#), "{xml}");
}

#[test]
fn chart_example_keeps_each_caption_after_its_own_visual() {
    let dir = workspace("chart-captions");
    let spec = example(2);
    for target in ["charts.hwpx", "charts.hwp"] {
        report(compose(&dir, &spec, target, false));
        let path = dir.join(target);
        let doc = if target.ends_with(".hwpx") {
            hwpx::read_document(&path).unwrap().document
        } else {
            hwp5::read_document(&path).unwrap().document
        };
        let paragraphs = &doc.sections[0].paragraphs;
        for (i, visual) in spec["visuals"].as_array().unwrap().iter().enumerate() {
            let p = &paragraphs[i * 2];
            assert!(
                p.controls
                    .iter()
                    .any(|c| matches!(c, hwp_model::Control::Picture(_))
                        || matches!(c,hwp_model::Control::Generic(g) if g.chart.is_some())),
                "{target} visual {i}"
            );
            assert!(p.own_text().trim().is_empty());
            assert_eq!(
                paragraphs[i * 2 + 1].own_text().trim(),
                visual["content"]["data"]["title"].as_str().unwrap()
            );
        }
    }
}

#[test]
fn mapped_label_position_is_reported_for_blocks_and_visuals() {
    let dir = workspace("mapped-position");
    for version in [1, 2] {
        let mut spec = example(version);
        let data = if version == 1 {
            &mut spec["sections"][0]["blocks"][0]["data"]
        } else {
            &mut spec["visuals"][0]["content"]["data"]
        };
        data["stacking"] = json!("stacked");
        data["series"][0]["data_labels"] = json!({"show":true,"position":"outside_end"});
        for dry in [true, false] {
            let result = report(compose(&dir, &spec, "mapped.hwpx", dry));
            let path = if version == 1 {
                "$.sections[0].blocks[0].data"
            } else {
                "$.visuals[0].content.data"
            };
            let prefix = format!("chart_label_position: {path}.series[0].data_labels.position ");
            assert_eq!(
                result["warnings"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|w| {
                        let s = w.as_str().unwrap();
                        s.starts_with(&prefix) && s.contains("center")
                    })
                    .count(),
                1,
                "{result}"
            );
        }
    }
}

fn imported_chart(kind: &str, edit: impl FnOnce(String) -> String) -> hwp_model::ChartData {
    let dir = workspace(&format!("{kind}-{:?}", std::thread::current().id()));
    let mut data = json!({"kind":kind,"title":"Keep","legend":"top","categories":["A","B"],
        "series":[{"name":"Series","values":[1,2],"color":"#ABCDEF"}]});
    if kind == "column" {
        data["x_label"] = json!("Horizontal");
        data["y_label"] = json!("Vertical");
    }
    let spec = json!({"version":"1.0","sections":[{"blocks":[
        {"type":"chart","width_mm":90,"height_mm":45,"data":data}]}]});
    report(compose(&dir, &spec, "import.hwpx", false));
    let file = dir.join("import.hwpx");
    let xml = part(&file, 1);
    let changed = edit(xml.clone());
    assert_ne!(changed, xml);
    hwpx::patch::replace_entry(&file, "Chart/chart1.xml", changed.as_bytes()).unwrap();
    let doc = hwpx::read_document(&file).unwrap().document;
    let chart = doc.sections[0]
        .paragraphs
        .iter()
        .flat_map(|p| &p.controls)
        .find_map(|c| match c {
            hwp_model::Control::Generic(g) => g.chart.as_deref()?.data.as_deref(),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{kind} lost its data"));
    assert_eq!(chart.series[0].name, "Series");
    assert_eq!(chart.series[0].values, [1.0, 2.0]);
    assert_eq!(chart.legend, hwp_model::ChartLegend::Top);
    chart.clone()
}

#[test]
fn circular_charts_ignore_titled_axes() {
    for kind in ["pie", "doughnut"] {
        let data = imported_chart(kind, |xml| {
            xml.replace("</c:plotArea>",
            "<c:catAx><c:title><a:t>X</a:t></c:title></c:catAx><c:valAx><c:title><a:t>Y</a:t></c:title></c:valAx></c:plotArea>")
        });
        assert_eq!(data.title, "Keep");
        assert!(data.x_label.is_empty() && data.y_label.is_empty() && data.axes.is_none());
    }
}

#[test]
fn import_omits_only_overlong_titles() {
    let limit = "가".repeat(hwp_model::ChartData::MAX_LABEL_CHARS);
    let data = imported_chart("column", |xml| {
        xml.replace("Keep", &format!("{limit}a"))
            .replace("Horizontal", &limit)
            .replace("Vertical", &format!("{limit}b"))
    });
    assert!(data.title.is_empty() && data.y_label.is_empty());
    assert_eq!(data.x_label, limit);
}

#[test]
fn import_omits_invalid_series_color() {
    let data = imported_chart("column", |xml| xml.replace("ABCDEF", "ZZZZZZ"));
    assert!(data.series[0].color.is_none());
    assert_eq!(data.y_label, "Vertical");
}

#[test]
fn mapped_positions_warn_once_at_each_block_path() {
    let dir = workspace("nested-position");
    let chart = json!({"type":"chart","width_mm":90,"height_mm":45,"data":{
        "kind":"column","stacking":"stacked","categories":["A"],"series":[{"name":"S","values":[1]}],
        "data_labels":{"show":true,"position":"outside_end"}}});
    let spec = json!({"version":"1.0","sections":[{"header":{"default":[chart]},"blocks":[chart,
        {"type":"table","columns":[{"width_mm":125}],"rows":[{"cells":[{"blocks":[chart]}]}]},
        {"type":"break","kind":"section"},{"type":"paragraph","runs":[{"type":"text","text":"Next"}]}]}]});
    // The body of a 2.x spec is under `document` (#1039).
    let v2 = json!({"version":"2.0","document":spec,"visuals":[]});
    for (spec, root) in [(&spec, "$"), (&v2, "$.document")] {
        for dry in [true, false] {
            let result = report(compose(&dir, spec, "nested.hwpx", dry));
            let warnings: Vec<&str> = result["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .map(|w| w.as_str().unwrap())
                .filter(|w| w.starts_with("chart_label_position: "))
                .collect();
            assert_eq!(warnings.len(), 3, "{result}");
            for location in [
                "blocks[0]",
                "blocks[1].rows[0].cells[0].blocks[0]",
                "header.default[0]",
            ] {
                let prefix = format!(
                    "chart_label_position: {root}.sections[0].{location}.data.data_labels.position "
                );
                assert_eq!(
                    warnings.iter().filter(|w| w.starts_with(&prefix)).count(),
                    1,
                    "{prefix} in {result}"
                );
            }
        }
    }
}
