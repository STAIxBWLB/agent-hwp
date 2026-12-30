//! Native shapes and shape groups through the real `compose` command (#879).
#[path = "../../hwp-render/tests/support/font.rs"]
mod font;
#[path = "common/temp_path.rs"]
mod temp_path;

use hwp_model::{Control, GenericControl, HwpChar, ShapeKind};
use serde_json::{Value, json};
use std::{
    fs,
    io::Read,
    path::Path,
    process::{Command, Output},
};
use temp_path::TempPath;

const MM: f32 = 7200.0 / 25.4;

fn hu(mm: f32) -> i32 {
    (mm * MM).round() as i32
}

fn example() -> Value {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/document-spec-v2/shapes.json");
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

/// One paragraph and one 40 x 20 mm visual with `content`, native in both formats by default.
fn single(content: Value) -> Value {
    json!({
        "version": "2.1",
        "document": {"version": "1.0", "sections": [{"blocks": [
            {"type": "paragraph", "runs": [{"type": "text", "text": "x"}]}
        ]}]},
        "visuals": [{
            "id": "v", "location": {"section": 0, "paragraph": 0}, "alt": "shape",
            "width_mm": 40, "height_mm": 20, "content": content
        }]
    })
}

fn label(text: &str) -> Value {
    json!({"blocks": [{"type": "paragraph", "runs": [{"type": "text", "text": text}]}]})
}

fn workspace(name: &str) -> TempPath {
    let dir = TempPath::new("compose-shapes", name);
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

/// The v2.0 text box states no alignment, and the output check re-reads the centering the
/// writer adds.
#[test]
fn the_native_text_box_example_still_composes() {
    let dir = workspace("text-box");
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/document-spec-v2/native-text-box.json");
    let spec = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let output = compose(&dir, &spec, "box.hwpx", false);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The five diagrams of the example keep every child, its order and its label.
#[test]
fn the_diagram_example_keeps_every_child_in_order() {
    let dir = workspace("diagrams");
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/document-spec-v2/shape-diagrams.json");
    let spec: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert!(schema_accepts("document-spec-v2.schema.json", &spec));
    report(compose(&dir, &spec, "out.hwpx", false));
    let groups = drawings(&dir.join("out.hwpx"));
    let visuals = spec["visuals"].as_array().unwrap();
    assert_eq!(groups.len(), visuals.len());
    for (group, visual) in groups.iter().zip(visuals) {
        let children = visual["content"]["children"].as_array().unwrap();
        assert_eq!(group.gso_shapes.len(), children.len(), "{}", visual["id"]);
        for (shape, child) in group.gso_shapes.iter().zip(children) {
            for (actual, field) in [
                (shape.x, "x_mm"),
                (shape.y, "y_mm"),
                (shape.w, "width_mm"),
                (shape.h, "height_mm"),
            ] {
                let wanted = hu(child[field].as_f64().unwrap() as f32);
                assert!((actual - wanted).abs() <= 2, "{} {field}", visual["id"]);
            }
        }
        let labels: Vec<_> = children
            .iter()
            .filter_map(|c| c["shape"]["text"]["blocks"][0]["runs"][0]["text"].as_str())
            .collect();
        assert_eq!(texts(group), labels, "{}", visual["id"]);
    }
}

/// Every child of a group wraps its text in its own width between its own margins.
#[test]
fn group_children_cache_lines_at_their_own_width() {
    let dir = workspace("line-width");
    let child = |x: i32, width: i32, padding: i32| {
        let mut text = label("값");
        text["padding_mm"] = json!(padding);
        json!({"x_mm": x, "y_mm": 0, "width_mm": width, "height_mm": 20,
            "shape": {"kind": "rect", "fill": "#DDEEFF", "text": text}})
    };
    let spec = single(json!({"type": "group", "children": [child(0, 30, 1), child(20, 20, 3)]}));
    report(compose(&dir, &spec, "out.hwpx", false));
    let mut doc = hwpx::read_document(&dir.join("out.hwpx")).unwrap().document;
    hwp_render::lineseg::synthesize_linesegs(
        &mut doc,
        &mut hwp_render::FontStore::new_isolated(),
        &mut hwp_render::RenderIssueAccumulator::new(),
    );
    let widths: Vec<_> = doc.sections[0]
        .paragraphs
        .iter()
        .flat_map(|p| &p.controls)
        .filter_map(|c| match c {
            Control::Generic(g) if g.container_box.is_some() => Some(&g.paragraph_lists),
            _ => None,
        })
        .flatten()
        .map(|list| list.paragraphs[0].line_segs[0].seg_width)
        .collect();
    assert_eq!(widths.len(), 2);
    assert!((widths[0] - hu(28.0)).abs() <= 2, "{widths:?}");
    assert!((widths[1] - hu(14.0)).abs() <= 2, "{widths:?}");
}

/// Whether the published `schemas/<name>` accepts `value`.
fn schema_accepts(name: &str, value: &Value) -> bool {
    let load = |name: &str| -> Value {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../schemas")
            .join(name);
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    };
    let v1 = "document-spec-v1.schema.json";
    let registry = jsonschema::Registry::new()
        .add(
            format!("https://hwp-cli.staix.net/schemas/{v1}"),
            jsonschema::Resource::from_contents(load(v1)),
        )
        .unwrap()
        .prepare()
        .unwrap();
    jsonschema::options()
        .with_registry(&registry)
        .build(&load(name))
        .unwrap()
        .is_valid(value)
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
            out.status.code() == Some(1) && error.contains(reason),
            "expected {reason} (dry={dry}), got {:?} {error}",
            out.status.code()
        );
        assert_eq!(fs::read(&path).unwrap(), b"prior output");
    }
}

/// Every drawing object of the first section in document order.
fn drawings(path: &Path) -> Vec<GenericControl> {
    hwpx::read_document(path).unwrap().document.sections[0]
        .paragraphs
        .iter()
        .flat_map(|p| &p.controls)
        .filter_map(|c| match c {
            Control::Generic(g) if !g.gso_shapes.is_empty() => Some(g.clone()),
            _ => None,
        })
        .collect()
}

fn texts(control: &GenericControl) -> Vec<String> {
    control
        .paragraph_lists
        .iter()
        .map(|list| {
            list.paragraphs
                .iter()
                .flat_map(|p| &p.chars)
                .filter_map(|c| match c {
                    HwpChar::Text(c) => Some(*c),
                    _ => None,
                })
                .collect()
        })
        .collect()
}

fn section_xml(path: &Path) -> String {
    let mut zip = zip::ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
    let mut xml = String::new();
    zip.by_name("Contents/section0.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    xml
}

fn warnings(report: &Value) -> Vec<String> {
    report["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn shapes_and_a_group_read_back_as_authored() {
    let dir = workspace("read-back");
    let report = report(compose(&dir, &example(), "out.hwpx", false));
    let kinds: Vec<_> = report["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            assert_eq!(v["resolved_representation"], "native");
            v["kind"].as_str().unwrap().to_string()
        })
        .collect();
    assert_eq!(kinds, ["shape", "shape", "shape", "shape", "group"]);

    let drawn = drawings(&dir.join("out.hwpx"));
    assert_eq!(drawn.len(), 5);

    let rect = &drawn[0].gso_shapes[0];
    assert_eq!(rect.kind, ShapeKind::Rect);
    assert_eq!((rect.w, rect.h), (hu(50.0), hu(20.0)));
    assert_eq!(rect.round_ratio, 20);
    assert_eq!((rect.fill, rect.border_color), (0xFEF0E8, 0xDB561A));
    assert_eq!((rect.border_width, rect.border_style), (hu(0.4), 0));
    assert_eq!(rect.text_margins, Some([hu(2.0) as u16; 4]));
    assert_eq!(
        rect.description.as_deref(),
        Some("Rounded box labelled Goal.")
    );
    assert!(rect.anchored);
    assert_eq!(texts(&drawn[0]), ["Goal"]);

    let ellipse = &drawn[1].gso_shapes[0];
    assert_eq!(ellipse.kind, ShapeKind::Ellipse);
    assert_eq!(ellipse.border_style, 1);
    let gradient = ellipse.fill_gradient.as_ref().expect("gradient");
    assert_eq!(gradient.angle_deg, 90.0);
    assert_eq!(
        gradient.stops.iter().map(|s| s.1).collect::<Vec<_>>(),
        [0xE5FAD1, 0x699605]
    );

    let line = &drawn[2].gso_shapes[0];
    assert_eq!(line.kind, ShapeKind::Line);
    assert_eq!(line.points, [(0, hu(5.0)), (hu(40.0), hu(5.0))]);
    assert_eq!((line.arrow_start, line.arrow_end != 0), (0, true));

    let chevron = &drawn[3].gso_shapes[0];
    assert_eq!(chevron.kind, ShapeKind::Polygon);
    assert_eq!((chevron.w, chevron.h), (hu(40.0), hu(15.0)));
    assert_eq!(chevron.border_width, 0);

    let group = &drawn[4];
    let container = group.container_box.as_ref().expect("container");
    assert!(container.anchored);
    assert_eq!((container.w, container.h), (hu(60.0), hu(50.0)));
    assert_eq!(container.skipped_objects, 0);
    let boxes: Vec<_> = group
        .gso_shapes
        .iter()
        .map(|s| (s.kind, s.x, s.y, s.w, s.h, s.fill))
        .collect();
    let side = hu(30.0);
    assert_eq!(
        boxes,
        [
            (ShapeKind::Ellipse, 0, 0, side, side, 0x0000FF),
            (ShapeKind::Ellipse, hu(20.0), 0, side, side, 0x00FF00),
            (ShapeKind::Ellipse, hu(10.0), hu(18.0), side, side, 0xFF0000),
        ]
    );
    assert_eq!(texts(group), ["A", "B", "C"]);

    let cat = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .current_dir(&*dir)
        .args(["cat", "--format", "json", "out.hwpx"])
        .output()
        .unwrap();
    let json = report_text(cat);
    for needle in [
        "\"Rect\"",
        "\"Ellipse\"",
        "\"Line\"",
        "\"Polygon\"",
        "container_box",
    ] {
        assert!(json.contains(needle), "{needle} missing");
    }
}

#[track_caller]
fn report_text(output: Output) -> String {
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn polygons_and_group_children_use_the_form_hangul_saves() {
    let dir = workspace("xml");
    report(compose(&dir, &example(), "out.hwpx", false));
    let xml = section_xml(&dir.join("out.hwpx"));

    let polygon = xml.split("<hp:polygon ").nth(1).unwrap();
    let polygon = polygon.split("</hp:polygon>").next().unwrap();
    let points: Vec<_> = polygon
        .split("<hc:pt ")
        .skip(1)
        .map(|p| p.split("/>").next().unwrap())
        .collect();
    assert_eq!(
        points.len(),
        7,
        "six corners and the repeated first: {polygon}"
    );
    assert_eq!(points.first(), points.last());

    let group = xml.split("<hp:container ").nth(1).unwrap();
    let group = group.split("</hp:container>").next().unwrap();
    assert_eq!(group.matches("<hp:ellipse ").count(), 3);
    let ids: std::collections::BTreeSet<_> = group
        .match_indices(" instid=\"")
        .map(|(at, _)| group[at + 9..].split('"').next().unwrap())
        .collect();
    assert_eq!(
        ids.len(),
        4,
        "the group and each child have their own instance id"
    );
    for child in group.split("<hp:ellipse ").skip(1) {
        let child = child.split("</hp:ellipse>").next().unwrap();
        assert!(child.contains(r#"groupLevel="1""#), "{child}");
        for own in ["<hp:sz ", "<hp:pos ", "<hp:outMargin ", "<hp:shapeComment"] {
            assert!(!child.contains(own), "{own} on a group child: {child}");
        }
    }
}

#[test]
fn every_preset_becomes_a_polygon_inside_its_box() {
    let dir = workspace("presets");
    for (kind, corners) in [
        ("chevron", 6),
        ("pentagon_arrow", 5),
        ("hexagon", 6),
        ("triangle", 3),
        ("speech_bubble", 7),
        ("ribbon", 6),
    ] {
        let spec = single(json!({"type": "shape", "kind": kind, "fill": "#112233"}));
        report(compose(&dir, &spec, &format!("{kind}.hwpx"), false));
        let drawn = drawings(&dir.join(format!("{kind}.hwpx")));
        let shape = &drawn[0].gso_shapes[0];
        assert_eq!(shape.kind, ShapeKind::Polygon, "{kind}");
        let mut points = shape.points.clone();
        if points.first() == points.last() {
            points.pop();
        }
        assert_eq!(points.len(), corners, "{kind}");
        let (xs, ys): (Vec<_>, Vec<_>) = points.into_iter().unzip();
        assert_eq!(
            (xs.iter().min(), xs.iter().max()),
            (Some(&0), Some(&hu(40.0))),
            "{kind}"
        );
        assert_eq!(
            (ys.iter().min(), ys.iter().max()),
            (Some(&0), Some(&hu(20.0))),
            "{kind}"
        );
    }
}

#[test]
fn hwp_gets_a_picture_or_a_refusal_and_never_a_flattened_group() {
    let dir = workspace("hwp");
    let mut spec = example();
    let report = report(compose(&dir, &spec, "out.hwp", false));
    for visual in report["visuals"].as_array().unwrap() {
        assert_eq!(visual["resolved_representation"], "visual_fallback");
        let reason = visual["capability_reason"].as_str().unwrap();
        assert!(
            reason.contains("native_shape_unavailable_for_hwp") && reason.contains("shape_picture"),
            "{reason}"
        );
        assert_eq!(visual["media_type"], "image/png");
    }
    let document = hwp5::read_document(&dir.join("out.hwp")).unwrap().document;
    let pictures = document.sections[0]
        .paragraphs
        .iter()
        .flat_map(|p| &p.controls)
        .filter(|c| matches!(c, Control::Picture(_)))
        .count();
    assert_eq!(pictures, 5);
    // The reported pixels are those of the picture, which includes the outer half of a border.
    let sizes: Vec<_> = document
        .bin_streams
        .iter()
        .map(|stream| {
            let image = image::load_from_memory(&stream.data).unwrap();
            json!([image.width(), image.height()])
        })
        .collect();
    let reported: Vec<_> = report["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| json!([v["dimensions"]["width_px"], v["dimensions"]["height_px"]]))
        .collect();
    assert_eq!(sizes, reported);

    for index in [0, 4] {
        spec["visuals"][index]["policy"]["hwp"] = json!("required_native");
        refused(&dir, &spec, "refused.hwp", "native_unavailable");
        spec["visuals"][index]["policy"]["hwp"] = json!("prefer_native");
    }
}

#[test]
fn version_2_0_refuses_shapes_by_name() {
    let dir = workspace("version");
    for content in [
        json!({"type": "shape", "kind": "rect", "fill": "#112233"}),
        json!({"type": "group", "children": [
            {"x_mm": 0, "y_mm": 0, "width_mm": 5, "height_mm": 5,
             "shape": {"kind": "rect", "fill": "#112233"}}
        ]}),
    ] {
        let mut spec = single(content);
        spec["version"] = json!("2.0");
        refused(&dir, &spec, "out.hwpx", "shape_requires_v2_1");
        assert!(!schema_accepts("document-spec-v2.schema.json", &spec));
    }
}

#[test]
fn invalid_shapes_are_refused_at_their_path() {
    let dir = workspace("invalid");
    let table = json!({"blocks": [{"type": "table", "columns": [{"width_mm": 10}],
        "rows": [{"cells": [{"blocks": []}]}]}]});
    for (content, reason) in [
        (
            json!({"type": "shape", "kind": "curve", "fill": "#112233"}),
            "curve",
        ),
        (
            json!({"type": "shape", "kind": "rect", "fill": "#112233", "opacity": 0.5}),
            "opacity",
        ),
        (
            json!({"type": "shape", "kind": "rect", "fill": "#112233", "rotation": 90}),
            "rotation",
        ),
        (
            json!({"type": "shape", "kind": "rect", "fill": "red"}),
            "$.visuals[0].content.fill",
        ),
        (
            json!({"type": "shape", "kind": "rect"}),
            "$.visuals[0].content",
        ),
        (
            json!({"type": "shape", "kind": "ellipse", "fill": "#112233", "corner_radius_percent": 5}),
            "$.visuals[0].content.corner_radius_percent",
        ),
        (
            json!({"type": "shape", "kind": "rect", "fill": "#112233", "corner_radius_percent": 51}),
            "$.visuals[0].content.corner_radius_percent",
        ),
        (
            json!({"type": "shape", "kind": "rect", "fill": "#112233", "arrow_end": "arrow"}),
            "$.visuals[0].content.arrow_end",
        ),
        (
            json!({"type": "shape", "kind": "rect", "fill": "#112233",
            "gradient": {"stops": ["#112233", "#445566"], "angle_deg": 0}}),
            "$.visuals[0].content.gradient",
        ),
        (
            json!({"type": "shape", "kind": "polygon", "fill": "#112233"}),
            "$.visuals[0].content.points_mm",
        ),
        (
            json!({"type": "shape", "kind": "polygon", "fill": "#112233",
            "points_mm": [[0, 0], [41, 0], [0, 5]]}),
            "$.visuals[0].content.points_mm[1]",
        ),
        (
            json!({"type": "shape", "kind": "line", "points_mm": [[0, 0], [5, 5]]}),
            "$.visuals[0].content.border",
        ),
        (
            json!({"type": "shape", "kind": "chevron", "fill": "#112233",
            "points_mm": [[0, 0], [5, 0], [0, 5]]}),
            "$.visuals[0].content.points_mm",
        ),
        (
            json!({"type": "shape", "kind": "rect", "fill": "#112233", "text": {"blocks": [
                {"type": "paragraph", "runs": [{"type": "hyperlink", "text": "x",
                    "url": "https://example.com/"}]}]}}),
            "unsupported_shape_run",
        ),
        (
            json!({"type": "shape", "kind": "rect", "fill": "#112233", "text": table}),
            "$.visuals[0].content.text.blocks[0]",
        ),
        (
            json!({"type": "shape", "kind": "rect", "fill": "#112233", "text":
            {"blocks": label("a")["blocks"], "padding_mm": 10}}),
            "$.visuals[0].content.text.padding_mm",
        ),
        (
            json!({"type": "shape", "kind": "rect",
            "gradient": {"stops": ["#112233", "#445566"], "angle_deg": 30.5}}),
            "$.visuals[0].content.gradient.angle_deg",
        ),
        (
            json!({"type": "group", "children": [
            {"x_mm": 0, "y_mm": 0, "width_mm": 0.001, "height_mm": 5,
             "shape": {"kind": "rect", "fill": "#112233"}},
            {"x_mm": 20, "y_mm": 0, "width_mm": 5, "height_mm": 5,
             "shape": {"kind": "rect", "fill": "#112233"}}]}),
            "$.visuals[0].content.children[0].shape",
        ),
        (
            json!({"type": "group", "children": []}),
            "$.visuals[0].content.children",
        ),
        // Hangul 12.30 does not draw the label of a group of one.
        (
            json!({"type": "group", "children": [
            {"x_mm": 0, "y_mm": 0, "width_mm": 11, "height_mm": 5,
             "shape": {"kind": "rect", "fill": "#112233"}}]}),
            "$.visuals[0].content.children",
        ),
        (
            json!({"type": "group", "children": [
            {"x_mm": 30, "y_mm": 0, "width_mm": 11, "height_mm": 5,
             "shape": {"kind": "rect", "fill": "#112233"}},
            {"x_mm": 20, "y_mm": 0, "width_mm": 5, "height_mm": 5,
             "shape": {"kind": "rect", "fill": "#112233"}}]}),
            "$.visuals[0].content.children[0]",
        ),
        (
            json!({"type": "group", "children": [
            {"x_mm": 0, "y_mm": 0, "width_mm": 11, "height_mm": 5,
             "shape": {"kind": "rect", "fill": "blue"}},
            {"x_mm": 20, "y_mm": 0, "width_mm": 5, "height_mm": 5,
             "shape": {"kind": "rect", "fill": "#112233"}}]}),
            "$.visuals[0].content.children[0].shape.fill",
        ),
    ] {
        let spec = single(content);
        refused(&dir, &spec, "out.hwpx", reason);
        // JSON Schema cannot compare a point, a padding or a child box with the box around it.
        let runtime_only = [
            "$.visuals[0].content.points_mm[1]",
            "$.visuals[0].content.text.padding_mm",
            "$.visuals[0].content.children[0]",
            "$.visuals[0].content.children[0].shape",
        ];
        assert_eq!(
            schema_accepts("document-spec-v2.schema.json", &spec),
            runtime_only.contains(&reason),
            "{spec}"
        );
    }
}

const FAMILY: &str = "HWP Layout Fixture";

/// `single` with its text in a synthetic face that covers only `A`, written to `dir`, so the
/// result does not depend on the fonts of this machine. One child gets a small white neighbour,
/// because a group needs two.
fn in_fixture_font(dir: &Path, mut children: Value) -> Value {
    if let [_] = children.as_array().unwrap()[..] {
        children.as_array_mut().unwrap().push(json!(
            {"x_mm": 39, "y_mm": 0, "width_mm": 1, "height_mm": 1,
             "shape": {"kind": "rect", "fill": "#FFFFFF"}}));
    }
    fs::write(dir.join("fixture.ttf"), font::weight_font(FAMILY, 400)).unwrap();
    let mut spec = single(json!({"type": "group", "children": children}));
    spec["document"]["styles"] = json!({"Label": {"font_family": FAMILY}});
    spec["document"]["sections"][0]["blocks"][0]["style"] = json!("Label");
    spec["document"]["sections"][0]["blocks"][0]["runs"][0]["text"] = json!("A");
    spec
}

/// A label of `lines` lines in the fixture face.
fn fixture_label(lines: usize) -> Value {
    let mut runs = vec![json!({"type": "text", "text": "A"})];
    for _ in 1..lines {
        runs.push(json!({"type": "line_break"}));
        runs.push(json!({"type": "text", "text": "A"}));
    }
    json!({"blocks": [{"type": "paragraph", "style": "Label", "runs": runs}]})
}

#[test]
fn only_the_child_whose_label_overflows_is_reported() {
    let dir = workspace("fit");
    let child = |x: i32, lines: usize| {
        json!({"x_mm": x, "y_mm": 0, "width_mm": 18, "height_mm": 12,
            "shape": {"kind": "rect", "fill": "#DDEEFF", "text": fixture_label(lines)}})
    };
    let fit = |spec: &Value, target: &str, dry: bool| -> Vec<String> {
        fs::write(dir.join("input.json"), spec.to_string()).unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ahwp"));
        cmd.current_dir(&*dir).env("HWP_FONT_DIR", &*dir).args([
            "compose",
            "input.json",
            "--report",
            "-o",
            target,
        ]);
        if dry {
            cmd.arg("--dry-run");
        }
        warnings(&report(cmd.output().unwrap()))
            .into_iter()
            .filter(|w| w.contains("shape_text_fit"))
            .collect()
    };
    // Twenty lines cannot fit in 12 mm, whatever the face.
    let spec = in_fixture_font(&dir, json!([child(0, 1), child(20, 20)]));
    for (target, dry) in [("dry.hwpx", true), ("out.hwpx", false)] {
        let found = fit(&spec, target, dry);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].starts_with("shape_text_fit: $.visuals[0].content.children[1]"),
            "{found:?}"
        );
    }
    let kept = texts(&drawings(&dir.join("out.hwpx"))[0]);
    assert_eq!(kept.concat().matches('A').count(), 21, "{kept:?}");

    let clean = in_fixture_font(&dir, json!([child(0, 1), child(20, 1)]));
    assert_eq!(fit(&clean, "clean.hwpx", false), Vec::<String>::new());
}

/// The picture for `.hwp` keeps no text to recover, so the warning cannot wait for `--report`.
#[test]
fn a_label_that_overflows_is_reported_without_a_report() {
    let dir = workspace("fit-plain");
    let child = |x: i32, lines: usize| {
        json!({"x_mm": x, "y_mm": 0, "width_mm": 18, "height_mm": 12,
            "shape": {"kind": "rect", "fill": "#DDEEFF", "text": fixture_label(lines)}})
    };
    let run = |second: usize, target: &str, report: bool| -> (String, String) {
        let mut spec = in_fixture_font(&dir, json!([child(0, 1), child(20, second)]));
        spec["visuals"][0]["policy"] = json!({"hwp": "prefer_native"});
        fs::write(dir.join("input.json"), spec.to_string()).unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ahwp"));
        cmd.current_dir(&*dir).env("HWP_FONT_DIR", &*dir);
        cmd.args(["compose", "input.json", "-o", target]);
        if report {
            cmd.arg("--report");
        }
        let out = cmd.output().unwrap();
        let text = |bytes| String::from_utf8(bytes).unwrap();
        let (stdout, stderr) = (text(out.stdout), text(out.stderr));
        assert!(out.status.success(), "{stderr}");
        (stdout, stderr)
    };
    for extension in ["hwpx", "hwp"] {
        let (stdout, stderr) = run(20, &format!("plain.{extension}"), false);
        let found = stderr
            .lines()
            .filter(|line| line.contains("shape_text_fit: $.visuals[0].content.children[1]"))
            .count();
        assert_eq!(found, 1, "{extension}: {stderr}");
        assert!(!stdout.contains("shape_text_fit"), "{stdout}");
        // The report already carries the warning.
        let (stdout, stderr) = run(20, &format!("report.{extension}"), true);
        let report: Value = serde_json::from_str(&stdout).unwrap();
        assert!(
            warnings(&report)
                .iter()
                .any(|w| w.contains("shape_text_fit"))
        );
        assert!(!stderr.contains("shape_text_fit"), "{stderr}");
        let (_, stderr) = run(1, &format!("clean.{extension}"), false);
        assert!(!stderr.contains("shape_text_fit"), "{extension}: {stderr}");
    }
}

#[test]
fn text_that_no_font_can_measure_is_reported_as_unchecked() {
    let dir = workspace("unchecked");
    let spec = in_fixture_font(
        &dir,
        json!([{"x_mm": 0, "y_mm": 0, "width_mm": 18, "height_mm": 12,
            "shape": {"kind": "rect", "fill": "#DDEEFF", "text": fixture_label(20)}}]),
    );
    let spec = serde_json::from_value(spec).unwrap();
    let fonts = [dir.join("fixture.ttf")];
    for (files, code) in [
        (&fonts[..], "shape_text_fit: "),
        (&[], "shape_text_fit_unchecked: "),
    ] {
        let compiled = hwp_cli::document_spec_v2::compile_spec_v2_with_fonts(
            &spec,
            &dir,
            &dir.join("out.hwpx"),
            true,
            &[],
            Some(files),
        )
        .unwrap();
        let fit: Vec<_> = compiled
            .report
            .warnings
            .iter()
            .filter(|w| w.contains("shape_text_fit"))
            .collect();
        assert!(fit.len() == 1 && fit[0].starts_with(code), "{fit:?}");
    }
}

/// The stored text margin has 16 bits. A larger padding was cut to 65535 HWPUNIT without a word.
#[test]
fn padding_beyond_the_stored_range_is_refused() {
    let dir = workspace("padding");
    let spec = |padding: f64| {
        let mut spec = single(json!({"type": "shape", "kind": "rect", "fill": "#112233",
            "text": {"blocks": label("a")["blocks"], "padding_mm": padding}}));
        spec["visuals"][0]["width_mm"] = json!(500);
        spec["visuals"][0]["height_mm"] = json!(500);
        spec
    };
    let (largest, beyond) = (spec(231.19), spec(232.0));
    refused(
        &dir,
        &beyond,
        "out.hwpx",
        "$.visuals[0].content.text.padding_mm",
    );
    assert!(!schema_accepts("document-spec-v2.schema.json", &beyond));
    assert!(schema_accepts("document-spec-v2.schema.json", &largest));
    report(compose(&dir, &largest, "largest.hwpx", false));
    assert_eq!(
        drawings(&dir.join("largest.hwpx"))[0].gso_shapes[0].text_margins,
        Some([65534; 4])
    );
}

/// Hangul paints each object with its text, so an opaque later child hides an earlier label.
#[test]
fn a_later_child_covers_an_earlier_label() {
    let dir = workspace("cover");
    let square = |x: i32, fill: &str| {
        json!({"x_mm": x, "y_mm": 0, "width_mm": 18, "height_mm": 18,
            "shape": {"kind": "rect", "fill": fill, "text": fixture_label(1)}})
    };
    let mut cover = square(0, "#00FF00");
    cover["shape"].as_object_mut().unwrap().remove("text");
    let spec = in_fixture_font(
        &dir,
        json!([square(0, "#FF0000"), cover, square(20, "#0000FF")]),
    );
    report(compose(&dir, &spec, "out.hwpx", false));
    let image = render_page(&dir);
    let foreign = |fill: [u8; 3]| {
        let (x0, y0, x1, y1) = paint_box(&image, fill);
        (y0 + 3..y1 - 3)
            .flat_map(|y| (x0 + 3..x1 - 3).map(move |x| (x, y)))
            .filter(|&(x, y)| image.get_pixel(x, y).0[..3] != fill)
            .count()
    };
    assert!(foreign([0, 0, 255]) > 0, "an uncovered label is drawn");
    assert_eq!(foreign([0, 255, 0]), 0, "the covered label shows through");
}

/// What the first page of `doc` paints, in order: the fill of each path that has one, and `A`
/// for each run of text.
fn paint_order(doc: &mut hwp_model::Document, fonts: &Path) -> Vec<String> {
    use hwp_render::display::{Fill, Item};
    let mut store = hwp_render::FontStore::new_isolated();
    store.load_dir(fonts);
    let mut issues = hwp_render::RenderIssueAccumulator::new();
    hwp_render::lineseg::synthesize_linesegs(doc, &mut store, &mut issues);
    let list = hwp_render::layout::layout_document(doc, &mut store, &mut issues);
    list.pages[0]
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Path {
                fill: Some(Fill::Solid(bgr)),
                ..
            } => Some(format!("{bgr:06X}")),
            Item::Glyphs { .. } => Some("A".to_string()),
            _ => None,
        })
        .collect()
}

/// A child need not state `hp:textMargin`; its label still belongs to it, and to no other child.
#[test]
fn a_label_without_margins_stays_with_its_own_child() {
    let dir = workspace("marginless");
    let square = |x: i32, fill: &str| {
        json!({"x_mm": x, "y_mm": 0, "width_mm": 18, "height_mm": 18,
            "shape": {"kind": "rect", "fill": fill}})
    };
    let mut labelled = square(0, "#FF0000");
    labelled["shape"]["text"] = fixture_label(1);
    let spec = in_fixture_font(&dir, json!([labelled, square(0, "#00FF00")]));
    report(compose(&dir, &spec, "out.hwpx", false));
    let path = dir.join("out.hwpx");
    let mut xml = section_xml(&path);
    let start = xml.rfind("<hp:textMargin").unwrap();
    let end = start + xml[start..].find("/>").unwrap() + 2;
    xml.replace_range(start..end, "");
    let mut doc = hwpx::read_document(&path).unwrap().document;
    doc.sections[0] = hwpx::read::section::parse_section(&xml).unwrap().0;
    let object = drawing(&doc);
    assert_eq!(object.gso_shapes[0].text_margins, None);
    assert_eq!(
        paint_order(&mut doc, &dir),
        ["0000FF", "A", "00FF00", "A"],
        "the green square covers the label; the last text is the body's"
    );
}

/// The first drawing object of the body.
fn drawing(doc: &hwp_model::Document) -> &GenericControl {
    let mut controls = doc.sections[0].paragraphs.iter().flat_map(|p| &p.controls);
    controls
        .find_map(|c| match c {
            Control::Generic(g) if !g.gso_shapes.is_empty() => Some(g),
            _ => None,
        })
        .unwrap()
}

fn drawing_mut(doc: &mut hwp_model::Document) -> &mut GenericControl {
    let paragraphs = doc.sections[0].paragraphs.iter_mut();
    paragraphs
        .flat_map(|p| &mut p.controls)
        .find_map(|c| match c {
            Control::Generic(g) if !g.gso_shapes.is_empty() => Some(g),
            _ => None,
        })
        .unwrap()
}

/// Makes the HWPX writer write `object` from the model and not from the XML it was read from.
fn write_from_model(object: &mut GenericControl) {
    object.hwpx_raw_xml = None;
    if let Some(group) = &mut object.container_box {
        group.authored = true;
    }
}

/// JSON IR and HWPX can state any `i32`, so no arithmetic on a stored size may overflow.
#[test]
fn extreme_stored_geometry_keeps_lines_and_the_written_file_valid() {
    let dir = workspace("extreme");
    let text = |text: &str| label(text);
    let shape = json!({"type": "shape", "kind": "rect", "fill": "#DDEEFF", "text": text("값")});
    let polygon = json!({"type": "shape", "kind": "triangle", "fill": "#DDEEFF",
        "border": {"style": "solid", "width_mm": 1, "color": "#112233"}, "text": text("값")});
    let child = |x: i32| {
        json!({"x_mm": x, "y_mm": 0, "width_mm": 20, "height_mm": 20,
            "shape": {"kind": "rect", "fill": "#DDEEFF", "text": text("값")}})
    };
    let group = json!({"type": "group", "children": [child(0), child(20)]});
    type Set = fn(&mut hwp_model::ShapeGeom, i32);
    let fields: [(&str, Set); 6] = [
        ("x", |s, v| s.x = v),
        ("y", |s, v| s.y = v),
        ("w", |s, v| s.w = v),
        ("h", |s, v| s.h = v),
        ("points", |s, v| s.points = vec![(v, v), (0, v), (v, 0)]),
        ("margins", |s, v| {
            (s.w, s.text_margins) = (v, Some([u16::MAX; 4]));
        }),
    ];
    for content in [shape, polygon, group] {
        report(compose(&dir, &single(content), "out.hwpx", false));
        let source = hwpx::read_document(&dir.join("out.hwpx")).unwrap().document;
        for (name, set) in fields {
            for value in [i32::MIN, -1, 0, i32::MAX] {
                let mut doc = source.clone();
                for shape in &mut drawing_mut(&mut doc).gso_shapes {
                    set(shape, value);
                }
                let shapes = drawing(&doc).gso_shapes.len();
                paint_order(&mut doc, &dir);
                for list in &drawing(&doc).paragraph_lists {
                    let width = list.paragraphs[0].line_segs[0].seg_width;
                    assert!(width > 0, "{name}={value}: line width {width}");
                }
                write_from_model(drawing_mut(&mut doc));
                let written = dir.join("extreme.hwpx");
                hwpx::write_document(&doc, &written).unwrap();
                let read = hwpx::read_document(&written).unwrap().document;
                assert_eq!(drawing(&read).gso_shapes.len(), shapes, "{name}={value}");
            }
        }
    }
}

/// A stored owner is input: one that names no child, or goes back to an earlier child, is no
/// owner, and the writer reports text it has no child for.
#[test]
fn an_invalid_text_owner_is_no_owner() {
    let dir = workspace("owners");
    let child = |x: i32| {
        json!({"x_mm": x, "y_mm": 0, "width_mm": 20, "height_mm": 20,
            "shape": {"kind": "rect", "fill": "#DDEEFF", "text": fixture_label(1)}})
    };
    let spec = in_fixture_font(&dir, json!([child(0), child(20)]));
    report(compose(&dir, &spec, "out.hwpx", false));
    let source = hwpx::read_document(&dir.join("out.hwpx")).unwrap().document;
    for (stored, owners, lost) in [
        (vec![Some(0), Some(1)], vec![Some(0), Some(1)], 0),
        (vec![Some(usize::MAX), Some(1)], vec![None, Some(1)], 1),
        (vec![Some(1), Some(0)], vec![Some(1), None], 1),
        (vec![Some(1), Some(1)], vec![Some(1), Some(1)], 1),
        (vec![Some(0)], vec![Some(0), None], 1),
        (vec![None, None], vec![None, None], 2),
    ] {
        let mut doc = source.clone();
        let object = drawing_mut(&mut doc);
        write_from_model(object);
        object.container_box.as_mut().unwrap().text_owners = stored.clone();
        assert_eq!(object.text_owners(), owners, "{stored:?}");
        let labels = paint_order(&mut doc, &dir)
            .iter()
            .filter(|item| *item == "A")
            .count();
        assert_eq!(labels, 3, "{stored:?}: every label is still drawn");
        let report = hwpx::write_document_with_report(&doc, &dir.join("owners.hwpx")).unwrap();
        let count: usize = report
            .preservation
            .events
            .iter()
            .filter(|e| e.code == hwp_model::PreservationCode::GsoShapeUnrepresentable)
            .map(|e| e.count)
            .sum();
        assert_eq!(count, lost, "{stored:?}");
    }
}

/// The `.hwp` picture shows a shape at the size the native one has in `.hwpx`, with all of its
/// border and arrowheads.
#[test]
fn the_hwp_picture_shows_a_shape_at_its_native_size() {
    let blue = [0x11, 0x22, 0xEE];
    let border = |width: f32| json!({"style": "solid", "width_mm": width, "color": "#1122EE"});
    for (name, content) in [
        (
            "square",
            json!({"type": "shape", "kind": "rect", "border": border(4.0)}),
        ),
        (
            "triangle",
            json!({"type": "shape", "kind": "triangle", "border": border(3.0)}),
        ),
        (
            "arrow",
            json!({"type": "shape", "kind": "line", "border": border(2.0), "arrow_end": "arrow",
                "points_mm": [[0, 0], [40, 0]]}),
        ),
    ] {
        let sizes = ["out.hwpx", "out.hwp"].map(|target| {
            let dir = workspace(&format!("true-size-{name}-{target}"));
            let mut spec = single(content.clone());
            spec["visuals"][0]["policy"] = json!({"hwp": "prefer_native"});
            let report = report(compose(&dir, &spec, target, false));
            if target == "out.hwp" {
                let doc = hwp5::read_document(&dir.join(target)).unwrap().document;
                let picture = image::load_from_memory(&doc.bin_streams[0].data).unwrap();
                let dimensions = &report["visuals"][0]["dimensions"];
                assert_eq!(dimensions["width_px"], picture.width(), "{name}");
                assert_eq!(dimensions["height_px"], picture.height(), "{name}");
                let mm = dimensions["width_mm"].as_f64().unwrap();
                let pixels = mm * 96.0 / 25.4;
                assert!((pixels - f64::from(picture.width())).abs() < 0.01, "{name}");
            }
            // Resampling the picture blends its edge pixels, so compare what is mostly blue.
            let image = render_file(&dir, target);
            let hits = image
                .enumerate_pixels()
                .filter(|(_, _, p)| (0..3).all(|i| p.0[i].abs_diff(blue[i]) < 100));
            let (x0, y0, x1, y1) = hits.fold((u32::MAX, u32::MAX, 0, 0), |b, (x, y, _)| {
                (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y))
            });
            [x1 - x0, y1 - y0]
        });
        for side in 0..2 {
            let (native, picture) = (sizes[0][side], sizes[1][side]);
            // 254 dpi against the picture's 96: one of its pixels is under three here.
            assert!(native.abs_diff(picture) <= 4, "{name}: {sizes:?}");
        }
    }
}

/// An arc is the quarter ellipse from its start to its end around its centre, natively and in the
/// `.hwp` picture (#879).
#[test]
fn an_arc_keeps_its_centre_ends_and_quadrant() {
    let mut spec = single(json!({"type": "shape", "kind": "arc",
        "border": {"style": "solid", "width_mm": 1.0, "color": "#1122EE"},
        "points_mm": [[5, 15], [5, 3], [35, 15]]}));
    spec["visuals"][0]["policy"] = json!({"hwp": "prefer_native"});
    for target in ["out.hwpx", "out.hwp"] {
        let dir = workspace(&format!("arc-{target}"));
        report(compose(&dir, &spec, target, false));
        if target == "out.hwpx" {
            let arc = &drawings(&dir.join(target))[0].gso_shapes[0];
            assert_eq!(arc.kind, ShapeKind::Arc);
            let stored = [(5.0, 15.0), (5.0, 3.0), (35.0, 15.0)].map(|(x, y)| (hu(x), hu(y)));
            assert_eq!(arc.points, stored);
        }
        let image = render_file(&dir, target);
        let blue = |x: u32, y: u32| {
            let p = image.get_pixel(x, y).0;
            p[2] > 150 && p[0] < 150
        };
        let hits = image.enumerate_pixels().map(|(x, y, _)| (x, y));
        let (x0, y0, x1, y1) = hits
            .filter(|&(x, y)| blue(x, y))
            .fold((u32::MAX, u32::MAX, 0, 0), |b, (x, y)| {
                (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y))
            });
        // 10 pixels are 1 mm: 30 by 12 mm, and half of the 1 mm line at either end.
        assert!((x1 - x0).abs_diff(305) <= 8, "{target}: {x0}..{x1}");
        assert!((y1 - y0).abs_diff(125) <= 8, "{target}: {y0}..{y1}");
        // The curve bulges away from the centre, which is at the bottom left.
        let near = |x: u32, y: u32| (x - 8..=x + 8).any(|x| (y - 8..=y + 8).any(|y| blue(x, y)));
        assert!(near(x0 + 212, y0 + 40), "{target}: no curve at 45 degrees");
        assert!(
            !near(x0 + 90, y0 + 90),
            "{target}: painted towards the centre"
        );
    }
}

/// Twenty 480 mm squares fit the picture budget; with what 10 mm borders add, they do not.
#[test]
fn borders_count_towards_the_picture_budget() {
    let dir = workspace("budget");
    let square = |border: Value| {
        let mut spec = single(json!({"type": "shape", "kind": "rect", "border": border}));
        let mut visual = spec["visuals"][0].take();
        (visual["width_mm"], visual["height_mm"]) = (json!(480), json!(480));
        let visuals = (0..20).map(|i| {
            let mut visual = visual.clone();
            visual["id"] = json!(format!("v{i}"));
            visual["policy"] = json!({"hwp": "prefer_native"});
            visual
        });
        spec["visuals"] = visuals.collect();
        spec
    };
    let border = |width: f32| json!({"style": "solid", "width_mm": width, "color": "#112233"});
    report(compose(&dir, &square(border(0.1)), "fits.hwp", true));
    refused(&dir, &square(border(10.0)), "out.hwp", "limit_exceeded");
}

/// A floating shape, group or chart becomes a picture on both targets, and the report says why.
#[test]
fn the_report_schema_accepts_a_floating_object_that_became_a_picture() {
    let dir = workspace("floating-report");
    let shape = json!({"kind": "rect", "fill": "#112233"});
    for (content, kind) in [
        (
            json!({"type": "shape", "kind": "rect", "fill": "#112233"}),
            "shape",
        ),
        (
            json!({"type": "group", "children": [
                {"x_mm": 0, "y_mm": 0, "width_mm": 20, "height_mm": 20, "shape": shape},
                {"x_mm": 30, "y_mm": 0, "width_mm": 20, "height_mm": 20, "shape": shape}
            ]}),
            "shape",
        ),
        (
            json!({"type": "chart", "data": {"kind": "bar", "categories": ["A"],
                "series": [{"name": "S", "values": [1]}]}}),
            "chart",
        ),
    ] {
        for (policy, reason) in [
            ("prefer_native", "native_floating_object_unmeasured"),
            ("force_visual_fallback", "forced_by_policy"),
        ] {
            for target in ["hwp", "hwpx"] {
                let mut spec = single(content.clone());
                spec["version"] = json!("2.1");
                let visual = &mut spec["visuals"][0];
                (visual["width_mm"], visual["height_mm"]) = (json!(100), json!(80));
                visual["policy"] = json!({target: policy});
                visual["placement"] = json!({"mode": "floating", "anchor": "paper",
                    "wrap": "behind_text", "horizontal": {"offset_mm": 10},
                    "vertical": {"offset_mm": 10}});
                let mut report = report(compose(&dir, &spec, &format!("out.{target}"), true));
                assert_eq!(
                    report["visuals"][0]["capability_reason"],
                    json!(format!("{reason}; {kind}_picture"))
                );
                let accepts =
                    |report: &Value| schema_accepts("document-report-v2.schema.json", report);
                assert!(accepts(&report), "{report}");
                let other = if kind == "shape" { "chart" } else { "shape" };
                report["visuals"][0]["capability_reason"] =
                    json!(format!("{reason}; {other}_picture"));
                assert!(!accepts(&report), "{report}");
            }
        }
    }
}

/// The picture of the largest box is wider than the box, and the report schema allows that for
/// this picture only.
#[test]
fn the_report_schema_accepts_the_picture_of_the_largest_box() {
    let dir = workspace("largest-picture");
    let accepts = |report: &Value| schema_accepts("document-report-v2.schema.json", report);
    for border in [
        json!(null),
        json!({"style": "solid", "width_mm": 10.0, "color": "#112233"}),
    ] {
        let mut content = json!({"type": "shape", "kind": "rect", "fill": "#112233"});
        if !border.is_null() {
            content["border"] = border;
        }
        let mut spec = single(content);
        let visual = &mut spec["visuals"][0];
        (visual["width_mm"], visual["height_mm"]) = (json!(500), json!(500));
        visual["policy"] = json!({"hwp": "prefer_native"});
        let mut report = report(compose(&dir, &spec, "out.hwp", true));
        let width = report["visuals"][0]["dimensions"]["width_mm"].as_f64();
        assert!(width.unwrap() > 500.0, "{report}");
        assert!(accepts(&report), "{report}");

        report["visuals"][0]["dimensions"]["width_mm"] = json!(1100);
        assert!(!accepts(&report), "{report}");
    }
    let mut native = report(compose(&dir, &example(), "out.hwpx", true));
    assert!(accepts(&native), "{native}");
    let mut old = native.clone();
    old["schema_version"] = json!("2.0");
    assert!(!accepts(&old), "shapes need 2.1");
    native["visuals"][0]["dimensions"]["width_mm"] = json!(500.1);
    assert!(!accepts(&native), "{native}");
}

/// The rasterizer draws no outline of over a million dashes, so such a picture is refused and
/// not written blank. The limit holds for the whole picture: a group cannot multiply the work.
#[test]
fn an_outline_the_picture_cannot_show_is_refused() {
    let dir = workspace("dashes");
    let zigzag = |style: &str, count: i32| {
        let points = (0..count).map(|i| {
            let step = f64::from(i) / 100.0;
            if i % 2 == 0 {
                [0.0, step]
            } else {
                [500.0, 480.0 + step]
            }
        });
        let mut spec = single(json!({"type": "shape", "kind": "polygon",
            "points_mm": points.collect::<Vec<_>>(),
            "border": {"style": style, "width_mm": 0.1, "color": "#112233"}}));
        let visual = &mut spec["visuals"][0];
        (visual["width_mm"], visual["height_mm"]) = (json!(500), json!(500));
        visual["policy"] = json!({"hwp": "prefer_native"});
        spec
    };
    report(compose(&dir, &zigzag("solid", 1000), "solid.hwp", false));
    refused(&dir, &zigzag("dot", 1000), "dot.hwp", "too many dashes");
    let group = |children: usize| {
        let mut spec = zigzag("dot", 150);
        let mut shape = spec["visuals"][0]["content"].take();
        shape.as_object_mut().unwrap().remove("type");
        let child = json!({"x_mm": 0, "y_mm": 0, "width_mm": 500, "height_mm": 500,
            "shape": shape});
        spec["visuals"][0]["content"] = json!({"type": "group", "children": vec![child; children]});
        spec
    };
    report(compose(&dir, &group(2), "few.hwp", false));
    refused(&dir, &group(20), "many.hwp", "too many dashes");
    // 999,998 dashes by the exact length. The rasterizer adds the length up in `f32`, gets over a
    // million and draws nothing.
    let mut near = zigzag("dot", 774);
    let mut points = [[1.0, 1.0], [477.25, 491.50928]].repeat(387);
    points[773][0] = 477.35;
    near["visuals"][0]["content"]["points_mm"] = json!(points);
    refused(&dir, &near, "near.hwp", "too many dashes");
}

/// The first page of `out.hwpx` at 254 dpi, ten pixels a millimetre.
fn render_page(dir: &Path) -> image::RgbaImage {
    render_file(dir, "out.hwpx")
}

fn render_file(dir: &Path, file: &str) -> image::RgbaImage {
    let out = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .current_dir(dir)
        .args(["render", file, "-o", "page.png", "--dpi", "254"])
        .arg("--font-dir")
        .arg(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let page = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "png"))
        .unwrap();
    image::open(page).unwrap().to_rgba8()
}

/// The bounding box of every pixel of exactly `rgb`, as (x0, y0, x1, y1).
fn paint_box(image: &image::RgbaImage, rgb: [u8; 3]) -> (u32, u32, u32, u32) {
    let hits = image
        .enumerate_pixels()
        .filter(|(_, _, p)| p.0[..3] == rgb)
        .map(|(x, y, _)| (x, y));
    hits.fold((u32::MAX, u32::MAX, 0, 0), |b, (x, y)| {
        (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y))
    })
}

#[test]
fn render_paints_children_in_place_and_in_order() {
    let dir = workspace("render");
    let square = |x: i32, y: i32, fill: &str| {
        json!({"x_mm": x, "y_mm": y, "width_mm": 10, "height_mm": 10,
            "shape": {"kind": "rect", "fill": fill}})
    };
    let spec = single(json!({"type": "group", "children": [
        square(0, 0, "#FF0000"), square(5, 5, "#00FF00"), square(30, 10, "#0000FF")
    ]}));
    report(compose(&dir, &spec, "out.hwpx", false));
    let image = render_page(&dir);
    let near = |a: u32, b: u32| a.abs_diff(b) <= 2;
    let (red, green, blue) = (
        paint_box(&image, [255, 0, 0]),
        paint_box(&image, [0, 255, 0]),
        paint_box(&image, [0, 0, 255]),
    );
    assert!(
        near(red.2 - red.0, 100) && near(green.2 - green.0, 100),
        "{red:?} {green:?}"
    );
    assert!(
        near(green.0 - red.0, 50) && near(green.1 - red.1, 50),
        "{red:?} {green:?}"
    );
    assert!(
        near(blue.0 - red.0, 300) && near(blue.1 - red.1, 100),
        "{red:?} {blue:?}"
    );
    // The overlap belongs to the later child.
    let overlap = image.get_pixel(green.0 + 20, green.1 + 20).0;
    assert_eq!(overlap[..3], [0, 255, 0]);
}

#[test]
fn the_published_schemas_accept_the_example_and_its_reports() {
    let dir = workspace("schema");
    let mut spec = example();
    assert!(schema_accepts("document-spec-v2.schema.json", &spec));
    for policy in ["prefer_native", "force_visual_fallback"] {
        for visual in spec["visuals"].as_array_mut().unwrap() {
            visual["policy"] = json!({"hwp": policy, "hwpx": policy});
        }
        for target in ["hwp", "hwpx"] {
            let report = report(compose(&dir, &spec, &format!("{policy}.{target}"), false));
            assert!(
                schema_accepts("document-report-v2.schema.json", &report),
                "{policy} {target}: {report}"
            );
        }
    }
    for kind in [
        "chevron",
        "pentagon_arrow",
        "hexagon",
        "triangle",
        "speech_bubble",
        "ribbon",
    ] {
        let spec = single(json!({"type": "shape", "kind": kind, "fill": "#112233"}));
        assert!(
            schema_accepts("document-spec-v2.schema.json", &spec),
            "{kind}"
        );
    }
}

/// A child of a group, at the top left of the visual or beside it.
fn child(x: f64, shape: Value) -> Value {
    json!({"x_mm": x, "y_mm": 0, "width_mm": 10, "height_mm": 10, "shape": shape})
}

/// Points are compared as they are stored: in HWPUNIT and inside the box.
#[test]
fn points_that_meet_when_stored_are_refused() {
    let dir = workspace("collapsed");
    let border = json!({"color": "#112233", "width_mm": 0.5, "style": "solid"});
    let drawn = |kind: &str, points: Value| json!({"type": "shape", "kind": kind, "points_mm": points, "border": border});
    for (kind, points) in [
        ("line", json!([[0, 0], [0.001, 0]])),
        // Both ends are held to the right edge of the box.
        ("line", json!([[10, 5], [10.0005, 5]])),
        ("arc", json!([[0, 0], [0.001, 0], [0, 5]])),
        ("arc", json!([[0, 0], [5, 0], [5, 0.001]])),
        ("polygon", json!([[0, 0], [5, 5], [0, 0.001]])),
        // Distinct points on one line enclose nothing, and give an arc one axis.
        ("polygon", json!([[0, 0], [1, 1], [2, 2]])),
        ("polygon", json!([[0, 0], [4, 0], [2, 0], [0, 0]])),
        ("arc", json!([[0, 0], [5, 5], [2, 2]])),
    ] {
        let mut alone = single(drawn(kind, points.clone()));
        alone["visuals"][0]["width_mm"] = json!(10);
        let mut shape = drawn(kind, points);
        shape.as_object_mut().unwrap().remove("type");
        let square = json!({"kind": "rect", "fill": "#112233"});
        let group = single(json!({"type": "group",
            "children": [child(0.0, shape), child(20.0, square)]}));
        for target in ["out.hwpx", "out.hwp"] {
            let at = "$.visuals[0].content.points_mm";
            refused(&dir, &alone, target, at);
            let at = "$.visuals[0].content.children[0].shape.points_mm";
            refused(&dir, &group, target, at);
        }
    }
    // A polygon may state its first corner again at the end.
    let closed = single(drawn("polygon", json!([[0, 0], [5, 0], [0, 5], [0, 0]])));
    assert!(compose(&dir, &closed, "closed.hwpx", true).status.success());
}

/// A point far outside the box is reported like any other, not a crash in the checks after it.
#[test]
fn a_point_beyond_the_hwpunit_range_is_refused() {
    let dir = workspace("far-point");
    for kind in ["polygon", "arc"] {
        for far in [-1e7, 1e7, -3e38, 3e38] {
            for points in [
                json!([[1, 0], [far, 0], [0, 1]]),
                json!([[1, 0], [0, 1], [far, far]]),
            ] {
                let index = if points[1][0] == json!(far) { 1 } else { 2 };
                let mut shape = json!({"kind": kind, "points_mm": points,
                    "border": {"color": "#112233", "width_mm": 0.5, "style": "solid"}});
                let square = json!({"kind": "rect", "fill": "#112233"});
                let group = single(json!({"type": "group",
                    "children": [child(0.0, shape.clone()), child(20.0, square)]}));
                shape["type"] = json!("shape");
                let at = format!("$.visuals[0].content.points_mm[{index}]");
                refused(&dir, &single(shape), "out.hwpx", &at);
                let at = format!("$.visuals[0].content.children[0].shape.points_mm[{index}]");
                refused(&dir, &group, "out.hwpx", &at);
            }
        }
    }
}

/// XML cannot hold these characters, so the label would lose them.
#[test]
fn a_label_character_xml_cannot_hold_is_refused() {
    let dir = workspace("noncharacter");
    for bad in ["\u{FFFE}", "\u{FFFF}"] {
        let mut text = label("a");
        let run = json!({"type": "text", "text": format!("b{bad}")});
        text["blocks"][0]["runs"].as_array_mut().unwrap().push(run);
        let rect = json!({"kind": "rect", "fill": "#112233", "text": text});
        let mut alone = rect.clone();
        alone["type"] = json!("shape");
        let group = json!({"type": "group",
            "children": [child(0.0, rect.clone()), child(20.0, rect)]});
        for target in ["out.hwpx", "out.hwp"] {
            let at = "$.visuals[0].content.text.blocks[0].runs[1].text";
            refused(&dir, &single(alone.clone()), target, at);
            let at = "$.visuals[0].content.children[1].shape.text.blocks[0].runs[1].text";
            refused(&dir, &single(group.clone()), target, at);
        }
    }
}

/// Each break costs a line of layout, so a visual may hold far fewer breaks than characters.
#[test]
fn a_drawing_holds_at_most_1000_line_breaks() {
    let dir = workspace("breaks");
    let text = |breaks: usize| {
        let mut runs = vec![json!({"type": "line_break"}); breaks];
        runs.push(json!({"type": "text", "text": "a"}));
        json!({"blocks": [{"type": "paragraph", "runs": runs}]})
    };
    let alone = |breaks| {
        single(json!({"type": "shape", "kind": "rect", "fill": "#112233", "text": text(breaks)}))
    };
    // The limit is for the visual, not for each child.
    let group = |breaks: usize| {
        let labelled = |breaks| json!({"kind": "rect", "fill": "#112233", "text": text(breaks)});
        single(json!({"type": "group",
            "children": [child(0.0, labelled(500)), child(20.0, labelled(breaks - 500))]}))
    };
    for spec in [alone(1001), group(1001)] {
        refused(&dir, &spec, "out.hwpx", "limit_exceeded");
    }
    for spec in [alone(1000), group(1000)] {
        report(compose(&dir, &spec, "most.hwpx", true));
    }
}

/// The renderer drops the side margins of a box that leaves under 8 pt between them, so a label
/// there would start at the edge of the shape.
#[test]
fn a_label_narrower_than_8_pt_is_refused() {
    let dir = workspace("narrow-text");
    let spec = |width: f64, padding: f64| {
        let rect = json!({"kind": "rect", "fill": "#112233",
            "text": {"blocks": label("a")["blocks"], "padding_mm": padding}});
        let mut alone = rect.clone();
        alone["type"] = json!("shape");
        let mut alone = single(alone);
        alone["visuals"][0]["width_mm"] = json!(width);
        alone["visuals"][0]["height_mm"] = json!(40);
        let mut narrow = child(0.0, rect.clone());
        narrow["width_mm"] = json!(width);
        narrow["height_mm"] = json!(40);
        let mut group = single(json!({"type": "group",
            "children": [narrow, child(25.0, json!({"kind": "rect", "fill": "#112233"}))]}));
        group["visuals"][0]["height_mm"] = json!(40);
        [alone, group]
    };
    // 2.819 mm is 799 HWPUNIT.
    for (width, padding) in [(22.0, 10.0), (2.8, 0.0), (2.819, 0.0)] {
        let [alone, group] = spec(width, padding);
        let at = "$.visuals[0].content.text.padding_mm";
        refused(&dir, &alone, "out.hwpx", at);
        let at = "$.visuals[0].content.children[0].shape.text.padding_mm";
        refused(&dir, &group, "out.hwpx", at);
    }
    // 2.823 mm is 800 HWPUNIT, exactly 8 pt, and so is what 2 x 10 mm leaves of 22.824 mm.
    for (width, padding) in [(2.823, 0.0), (2.826, 0.0), (22.824, 10.0), (12.83, 5.0)] {
        for spec in spec(width, padding) {
            report(compose(&dir, &spec, "fits.hwpx", true));
        }
    }
}

/// Lines closer than their own height overlap, and then the last line need not be the lowest.
#[test]
fn a_label_with_overlapping_lines_is_refused() {
    let dir = workspace("overlap");
    let spec = |percent: i32| {
        let text = json!({"blocks": [label("a")["blocks"][0].clone(),
            {"type": "paragraph", "style": "Derived", "runs": [{"type": "text", "text": "b"}]}]});
        let mut spec =
            single(json!({"type": "shape", "kind": "rect", "fill": "#112233", "text": text}));
        spec["document"]["styles"] = json!({
            "Base": {"line_height_percent": percent},
            "Derived": {"based_on": "Base", "bold": true},
        });
        spec["visuals"][0]["policy"] = json!({"hwp": "prefer_native"});
        spec
    };
    for percent in [50, 99] {
        for target in ["out.hwpx", "out.hwp"] {
            let at = "$.visuals[0].content.text.blocks[1]";
            refused(&dir, &spec(percent), target, at);
        }
    }
    report(compose(&dir, &spec(100), "touching.hwpx", true));
}

/// An indent takes its width from the first line, a hanging one from the others. Without room next
/// to it the text is drawn outside the shape, where no width check sees it.
#[test]
fn a_label_whose_indent_leaves_under_8_pt_is_refused() {
    let dir = workspace("indent");
    let spec = |indent: f64, padding: f64| {
        let text = json!({"padding_mm": padding, "blocks": [label("a")["blocks"][0].clone(),
            {"type": "paragraph", "style": "Derived", "runs": [{"type": "text", "text": "i"}]}]});
        let rect = json!({"kind": "rect", "fill": "#112233", "text": text});
        let mut alone = rect.clone();
        alone["type"] = json!("shape");
        let mut alone = single(alone);
        alone["visuals"][0]["width_mm"] = json!(10);
        let group = json!({"type": "group",
            "children": [child(0.0, rect), child(20.0, json!({"kind": "rect", "fill": "#112233"}))]});
        [alone, single(group)].map(|mut spec| {
            spec["document"]["styles"] = json!({
                "Base": {"font_size_pt": 1, "indent_first_line_mm": indent},
                "Derived": {"based_on": "Base", "bold": true},
            });
            spec["visuals"][0]["policy"] = json!({"hwp": "prefer_native"});
            spec
        })
    };
    // The box is 2835 HWPUNIT wide: 7.18 mm leaves 800 of it, 7.19 mm leaves 797.
    for (indent, padding) in [
        (20.0, 0.0),
        (-20.0, 0.0),
        (7.19, 0.0),
        (-7.19, 0.0),
        (5.2, 1.0),
    ] {
        let [alone, group] = spec(indent, padding);
        for target in ["out.hwpx", "out.hwp"] {
            let at = "$.visuals[0].content.text.blocks[1]";
            refused(&dir, &alone, target, at);
            let at = "$.visuals[0].content.children[0].shape.text.blocks[1]";
            refused(&dir, &group, target, at);
        }
    }
    for (indent, padding) in [(7.18, 0.0), (-7.18, 0.0), (5.1, 1.0)] {
        for spec in spec(indent, padding) {
            report(compose(&dir, &spec, "fits.hwpx", true));
        }
    }
}

/// The renderer leaves out the empty line after a break that ends a paragraph.
#[test]
fn a_label_paragraph_ending_in_a_break_is_refused() {
    let dir = workspace("last-break");
    let br = || json!({"type": "line_break"});
    let a = || json!({"type": "text", "text": "a"});
    let spec = |runs: Value| {
        single(json!({"type": "shape", "kind": "rect", "fill": "#112233",
            "text": {"blocks": [{"type": "paragraph", "runs": runs},
                {"type": "paragraph", "runs": [a()]}]}}))
    };
    let empty = json!({"type": "text", "text": ""});
    for (runs, last) in [
        (json!([br()]), 0),
        (json!([a(), br()]), 1),
        (json!([a(), br(), br()]), 2),
        (json!([a(), br(), empty]), 1),
    ] {
        let at = format!("$.visuals[0].content.text.blocks[0].runs[{last}]");
        refused(&dir, &spec(runs), "out.hwpx", &at);
    }
    report(compose(&dir, &spec(json!([br(), a()])), "first.hwpx", true));
}

/// Text that no child is known to own says nothing about its place among the children, so a group
/// that holds some is painted as before: all shapes, then all text.
#[test]
fn a_group_with_unowned_text_paints_its_shapes_first() {
    let dir = workspace("unowned");
    let square = |x: i32, fill: &str| {
        json!({"x_mm": x, "y_mm": 0, "width_mm": 18, "height_mm": 18,
            "shape": {"kind": "rect", "fill": fill, "text": fixture_label(1)}})
    };
    let spec = in_fixture_font(&dir, json!([square(0, "#FF0000"), square(0, "#00FF00")]));
    report(compose(&dir, &spec, "out.hwpx", false));
    let source = hwpx::read_document(&dir.join("out.hwpx")).unwrap().document;
    for (owners, order) in [
        (vec![Some(0), Some(1)], ["0000FF", "A", "00FF00", "A", "A"]),
        (vec![Some(0), None], ["0000FF", "00FF00", "A", "A", "A"]),
        (vec![None, Some(0)], ["0000FF", "00FF00", "A", "A", "A"]),
        (vec![None, None], ["0000FF", "00FF00", "A", "A", "A"]),
    ] {
        let mut doc = source.clone();
        let group = drawing_mut(&mut doc).container_box.as_mut().unwrap();
        group.text_owners = owners.clone();
        assert_eq!(paint_order(&mut doc, &dir), order, "{owners:?}");
    }
}

/// `spec` compiled for `target` with the fixture face as the only font, as pictures in HWP.
fn compile(dir: &Path, mut spec: Value, target: &str) -> hwp_cli::document_spec_v2::CompiledSpecV2 {
    for visual in spec["visuals"].as_array_mut().unwrap() {
        visual["policy"] = json!({"hwp": "prefer_native"});
    }
    hwp_cli::document_spec_v2::compile_spec_v2_with_fonts(
        &serde_json::from_value(spec).unwrap(),
        dir,
        &dir.join(target),
        true,
        &[],
        Some(&[dir.join("fixture.ttf")]),
    )
    .unwrap()
}

/// The line positions of a label this tall reach the end of the stored range.
#[test]
fn a_label_taller_than_the_stored_range_is_reported() {
    let dir = workspace("huge");
    let mut spec = in_fixture_font(
        &dir,
        json!([{"x_mm": 0, "y_mm": 0, "width_mm": 40, "height_mm": 20,
            "shape": {"kind": "rect", "fill": "#DDEEFF", "text": fixture_label(1)}}]),
    );
    let blocks = &mut spec["visuals"][0]["content"]["children"][0]["shape"]["text"]["blocks"];
    *blocks = json!(vec![blocks[0].clone(); 2200]);
    spec["document"]["styles"]["Label"]["font_size_pt"] = json!(1000);
    spec["document"]["styles"]["Label"]["line_height_percent"] = json!(1000);
    for target in ["out.hwpx", "out.hwp"] {
        let warnings = compile(&dir, spec.clone(), target).report.warnings;
        assert!(
            warnings.iter().any(|w| w.starts_with("shape_text_fit: ")),
            "{target}: {warnings:?}"
        );
    }
}

/// One visual per label, each a rectangle without padding. `height` is in HWPUNIT.
fn boxed_labels(dir: &Path, labels: impl IntoIterator<Item = (Value, f64, i32)>) -> Value {
    let mut spec = in_fixture_font(dir, json!([]));
    let blank = spec["visuals"][0].take();
    let visuals = labels
        .into_iter()
        .enumerate()
        .map(|(i, (blocks, width_mm, height))| {
            let mut visual = blank.clone();
            visual["id"] = json!(format!("v{i}"));
            visual["width_mm"] = json!(width_mm);
            visual["height_mm"] = json!(f64::from(height) * 25.4 / 7200.0);
            visual["content"] = json!({"type": "shape", "kind": "rect", "fill": "#FFFFFF",
                "text": {"blocks": blocks, "padding_mm": 0, "vertical_align": "top"}});
            visual
        });
    spec["visuals"] = visuals.collect();
    let style = |size: i32, more: Value| {
        let mut style = json!({"font_family": FAMILY, "font_size_pt": size,
            "line_height_percent": 160, "spacing_before_pt": 0, "spacing_after_pt": 0});
        style
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        style
    };
    spec["document"]["styles"] = json!({
        "Label": style(10, json!({})),
        "Small": style(10, json!({})),
        "Mid": style(20, json!({})),
        "Big": style(48, json!({})),
        "Tight": style(10, json!({"line_height_percent": 100})),
        "Before": style(10, json!({"spacing_before_pt": 24})),
        "After": style(10, json!({"spacing_after_pt": 12})),
        "Both": style(10, json!({"spacing_before_pt": 6, "spacing_after_pt": 9})),
        "Margins": style(10, json!({"margin_left_mm": 5, "margin_right_mm": 10})),
    });
    spec
}

/// Which visuals the fit check reports.
fn reported(dir: &Path, spec: &Value, target: &str) -> Vec<bool> {
    let warnings = compile(dir, spec.clone(), target).report.warnings;
    assert!(
        !warnings.iter().any(|w| w.contains("unchecked")),
        "{warnings:?}"
    );
    (0..spec["visuals"].as_array().unwrap().len())
        .map(|i| {
            let start = format!("shape_text_fit: $.visuals[{i}].content ");
            warnings.iter().any(|w| w.starts_with(&start))
        })
        .collect()
}

/// Each label ends where Hangul 12.30 saved the end of its last line, in HWPUNIT, for the same
/// text sizes, breaks and paragraph spacing in a text box without padding (#879). A box that high
/// is clean and a slightly lower one is reported.
#[test]
fn the_fit_check_ends_a_label_where_hangul_does() {
    let dir = workspace("measured");
    let run = |style: &str, text: &str| json!({"type": "text", "text": text, "style": style});
    let (small, mid, big) = (run("Small", "A"), run("Mid", "A"), run("Big", "A"));
    let br = json!({"type": "line_break"});
    let para =
        |style: &str, runs: &[&Value]| json!({"type": "paragraph", "style": style, "runs": runs});
    let cases = [
        (json!([para("Small", &[&small, &big])]), 4800),
        (json!([para("Small", &[&big, &small])]), 4800),
        (json!([para("Tight", &[&small, &big])]), 4800),
        (json!([para("Small", &[&small, &run("Big", "  ")])]), 4800),
        (json!([para("Big", &[&small])]), 1000),
        (json!([para("Before", &[&small])]), 3400),
        (json!([para("After", &[&small])]), 1000),
        (
            json!([
                para("After", &[&small]),
                para("Before", &[&small]),
                para("Both", &[&small]),
                para("Both", &[&small]),
            ]),
            // The last line at 10800 less the 300 the measured second paragraph had below it.
            11500,
        ),
        (json!([para("Small", &[&small, &mid, &br, &small])]), 4200),
        (
            json!([para("Small", &[&small, &br, &big, &br, &small])]),
            10280,
        ),
        (json!([para("Mid", &[&br, &br, &small])]), 7400),
    ];
    let spec = |change: i32| {
        let labels = cases.iter().map(|(b, end)| (b.clone(), 60.0, end + change));
        boxed_labels(&dir, labels)
    };
    for target in ["out.hwpx", "out.hwp"] {
        assert_eq!(reported(&dir, &spec(2), target), [false; 11], "{target}");
        assert_eq!(reported(&dir, &spec(-4), target), [true; 11], "{target}");
    }
}

/// Paragraph margins narrow the lines of a label, so it takes as many as in a box that much
/// narrower.
#[test]
fn paragraph_margins_narrow_a_label() {
    let dir = workspace("margins");
    let lines = |style: &str, width: f64| {
        let text = "A".repeat(60);
        let blocks = json!([{"type": "paragraph", "style": style,
            "runs": [{"type": "text", "text": text}]}]);
        let boxes = (0..40).map(|n| (blocks.clone(), width, n * 1600 + 1002));
        let reported = reported(&dir, &boxed_labels(&dir, boxes), "out.hwpx");
        reported.iter().filter(|short| **short).count() + 1
    };
    let (margins, narrow, wide) = (
        lines("Margins", 60.0),
        lines("Small", 45.0),
        lines("Small", 60.0),
    );
    assert_eq!(margins, narrow);
    assert!(narrow > wide, "{narrow} {wide}");
}

/// Hangul breaks the lines of a very narrow box as if it were wider, so its text can leave the box
/// at the side while its lines still fit in height.
#[test]
fn a_label_wider_than_its_box_is_reported() {
    let dir = workspace("narrow");
    let text = |text: &str| {
        json!([{"type": "paragraph", "style": "Small",
            "runs": [{"type": "text", "text": text}]}])
    };
    // 10 pt letters in boxes of 3 mm and 60 mm, both high enough for the lines Hangul writes.
    let cases = [("A", 3.0), ("AA", 3.0), ("AAAA", 3.0), ("AA", 60.0)];
    let spec = boxed_labels(&dir, cases.map(|(t, width)| (text(t), width, 8000)));
    for target in ["out.hwpx", "out.hwp"] {
        assert_eq!(
            reported(&dir, &spec, target),
            [false, true, true, false],
            "{target}"
        );
    }
}

/// The labels of the example fit their shapes, measured in the fixture face, which has only `A`.
#[test]
fn the_diagram_example_leaves_room_for_its_labels() {
    let dir = workspace("diagram-fit");
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/document-spec-v2/shape-diagrams.json");
    let mut spec: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    in_fixture_font(&dir, json!([]));
    for style in spec["document"]["styles"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        style["font_family"] = json!(FAMILY);
    }
    use_fixture_letters(&mut spec);
    let warnings = compile(&dir, spec, "out.hwpx").report.warnings;
    assert!(
        warnings.iter().all(|w| !w.contains("shape_text_fit")),
        "{warnings:?}"
    );
}

/// Turns every letter of the text in `value` into `A`.
fn use_fixture_letters(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                if key == "text"
                    && let Some(text) = value.as_str()
                {
                    let letter = |c: char| if c.is_whitespace() { c } else { 'A' };
                    *value = json!(text.chars().map(letter).collect::<String>());
                } else {
                    use_fixture_letters(value);
                }
            }
        }
        Value::Array(values) => values.iter_mut().for_each(use_fixture_letters),
        _ => {}
    }
}

/// The picture shows a larger second run whole, where the same run alone is drawn.
#[test]
fn a_larger_later_run_is_drawn_whole() {
    let dir = workspace("mixed");
    let ink = |texts: &[&str]| {
        let runs: Vec<_> = texts
            .iter()
            .map(|style| {
                json!({"type": "text", "text": "A", "style": style,
                    "color": if *style == "Big" { "#FF0000" } else { "#0000FF" }})
            })
            .collect();
        let blocks = json!([{"type": "paragraph", "style": "Small", "runs": runs}]);
        let compiled = compile(&dir, boxed_labels(&dir, [(blocks, 60.0, 4802)]), "out.hwp");
        let picture = &compiled.document.bin_streams[0].data;
        let image = image::load_from_memory(picture).unwrap().to_rgba8();
        paint_box(&image, [255, 0, 0])
    };
    let (alone, mixed) = (ink(&["Big"]), ink(&["Small", "Big"]));
    assert_eq!(
        (alone.1, alone.3),
        (mixed.1, mixed.3),
        "{alone:?} {mixed:?}"
    );
}

/// The line after a manual break is drawn where the fit check measured it: one line further
/// down, not two. An 11 mm box holds two 10 pt lines at 160 %, which end at 26 of its 31 pt.
#[test]
fn a_line_break_advances_a_label_by_one_line() {
    let dir = workspace("break");
    let label = |lines: usize| {
        let mut text = fixture_label(lines);
        text["padding_mm"] = json!(0);
        text["vertical_align"] = json!("top");
        json!({"kind": "rect", "fill": "#FFFFFF", "text": text})
    };
    let ink = |spec: Value| {
        let compiled = compile(&dir, spec, "out.hwp");
        let clipped = compiled
            .report
            .warnings
            .iter()
            .any(|w| w.contains("shape_text_fit"));
        assert!(!clipped, "{:?}", compiled.report.warnings);
        let picture = &compiled.document.bin_streams[0].data;
        let mut image = image::load_from_memory(picture).unwrap().to_rgba8();
        // The glyphs are a few pixels high, so count the pixels an edge only half covers.
        for pixel in image.pixels_mut().filter(|p| p.0[1] < 160) {
            pixel.0 = [255, 0, 0, 255];
        }
        paint_box(&image, [255, 0, 0])
    };
    let sized = |mut spec: Value| {
        spec["document"]["styles"]["Label"]["color"] = json!("#FF0000");
        spec["document"]["styles"]["Label"]["line_height_percent"] = json!(160);
        spec["visuals"][0]["height_mm"] = json!(11);
        spec
    };
    let child = |lines| {
        sized(in_fixture_font(
            &dir,
            json!([{"x_mm": 0, "y_mm": 0, "width_mm": 40, "height_mm": 11,
                "shape": label(lines)}]),
        ))
    };
    let alone = |lines| {
        let mut spec = child(lines);
        spec["visuals"][0]["content"] = label(lines);
        spec["visuals"][0]["content"]["type"] = json!("shape");
        spec
    };
    for (one, two) in [(child(1), child(2)), (alone(1), alone(2))] {
        let (one, two) = (ink(one), ink(two));
        assert_eq!(one.1, two.1, "{one:?} {two:?}");
        // 16 pt at 96 dpi.
        assert!(two.3.abs_diff(one.3 + 21) <= 1, "{one:?} {two:?}");
    }
}

/// The template has a style of this name, and the one the spec defines comes after it.
#[test]
fn a_label_uses_the_style_the_spec_defines() {
    let dir = workspace("style");
    let mut spec = in_fixture_font(
        &dir,
        json!([{"x_mm": 0, "y_mm": 0, "width_mm": 18, "height_mm": 12,
        "shape": {"kind": "rect", "fill": "#DDEEFF", "text": {"blocks": [
            {"type": "paragraph", "style": "바탕글", "runs": [{"type": "text", "text": "A"}]}
        ]}}}]),
    );
    spec["document"]["styles"] =
        json!({"바탕글": {"font_family": FAMILY, "font_size_pt": 20, "color": "#FF0000"}});
    spec["document"]["sections"][0]["blocks"][0]["style"] = json!("바탕글");
    let document = compile(&dir, spec, "out.hwpx").document;
    let body = document.sections[0]
        .paragraphs
        .iter()
        .find(|p| p.chars.iter().any(|c| matches!(c, HwpChar::Text('A'))))
        .unwrap();
    let Some(Control::Generic(group)) = document.sections[0]
        .paragraphs
        .iter()
        .flat_map(|p| &p.controls)
        .find(|c| matches!(c, Control::Generic(g) if g.container_box.is_some()))
    else {
        panic!("the group is missing");
    };
    let label = &group.paragraph_lists[0].paragraphs[0];
    assert_eq!(label.style, body.style);
    assert_eq!(label.para_shape, body.para_shape);
    assert_eq!(label.char_shape_runs, body.char_shape_runs);
}

/// Every picture reports the substitutions of its own text, the ones already seen included.
#[test]
fn font_warnings_belong_to_the_picture_that_uses_the_font() {
    let dir = workspace("fonts");
    let mut spec = in_fixture_font(&dir, json!([]));
    let styled = |name: &str| {
        let mut text = fixture_label(1);
        text["blocks"][0]["style"] = json!(name);
        json!({"type": "shape", "kind": "rect", "fill": "#DDEEFF", "text": text})
    };
    let chart = json!({"type": "chart", "data": {"kind": "column", "categories": ["A"],
        "series": [{"name": "A", "values": [1.0]}]}});
    spec["document"]["styles"] =
        json!({"Label": {"font_family": "Absent One"}, "Other": {"font_family": "Absent Two"}});
    let contents = [styled("Label"), styled("Other"), chart, styled("Label")];
    let visual = spec["visuals"][0].clone();
    spec["visuals"] = contents
        .into_iter()
        .enumerate()
        .map(|(index, content)| {
            let mut visual = visual.clone();
            visual["id"] = json!(format!("v{index}"));
            visual["content"] = content;
            (visual["width_mm"], visual["height_mm"]) = (json!(120), json!(80));
            visual
        })
        .collect();
    let warnings = compile(&dir, spec, "out.hwp").report.warnings;
    let names = |index: usize, family: &str| {
        warnings
            .iter()
            .any(|w| w.starts_with(&format!("v{index}: ")) && w.contains(family))
    };
    let seen: Vec<_> = (0..4)
        .map(|index| (names(index, "Absent One"), names(index, "Absent Two")))
        .collect();
    assert_eq!(
        seen,
        [(true, false), (false, true), (false, false), (true, false)],
        "{warnings:#?}"
    );
}
