//! Native shapes and shape groups through the real `compose` command (#879).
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
    let report = report(compose(&dir, &spec, "out.hwpx", false));
    assert!(
        warnings(&report)
            .iter()
            .all(|w| !w.contains("shape_text_fit:")),
        "{report}"
    );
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
            json!({"type": "group", "children": []}),
            "$.visuals[0].content.children",
        ),
        (
            json!({"type": "group", "children": [
            {"x_mm": 30, "y_mm": 0, "width_mm": 11, "height_mm": 5,
             "shape": {"kind": "rect", "fill": "#112233"}}]}),
            "$.visuals[0].content.children[0]",
        ),
        (
            json!({"type": "group", "children": [
            {"x_mm": 0, "y_mm": 0, "width_mm": 11, "height_mm": 5,
             "shape": {"kind": "rect", "fill": "blue"}}]}),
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
        ];
        assert_eq!(
            schema_accepts("document-spec-v2.schema.json", &spec),
            runtime_only.contains(&reason),
            "{spec}"
        );
    }
}

#[test]
fn only_the_child_whose_label_overflows_is_reported() {
    let dir = workspace("fit");
    let child = |x: i32, text: &str| {
        json!({"x_mm": x, "y_mm": 0, "width_mm": 18, "height_mm": 12,
            "shape": {"kind": "rect", "fill": "#DDEEFF", "text": label(text)}})
    };
    let long = "A label that cannot fit in a small box, however it wraps. ".repeat(8);
    let spec = single(json!({"type": "group", "children": [child(0, "ok"), child(20, &long)]}));
    for (target, dry) in [("dry.hwpx", true), ("out.hwpx", false)] {
        let fit: Vec<_> = warnings(&report(compose(&dir, &spec, target, dry)))
            .into_iter()
            .filter(|w| w.contains("shape_text_fit"))
            .collect();
        assert_eq!(fit.len(), 1, "{fit:?}");
        assert!(
            fit[0].contains("$.visuals[0].content.children[1]"),
            "{fit:?}"
        );
    }
    assert_eq!(
        texts(&drawings(&dir.join("out.hwpx"))[0]),
        ["ok", long.as_str()]
    );

    let clean = report(compose(&dir, &example(), "clean.hwpx", false));
    assert!(
        warnings(&clean)
            .iter()
            .all(|w| !w.contains("shape_text_fit")),
        "{clean}"
    );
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
    let out = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .current_dir(&*dir)
        .args(["render", "out.hwpx", "-o", "page.png", "--dpi", "254"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let page = fs::read_dir(&*dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "png"))
        .unwrap();
    let image = image::open(page).unwrap().to_rgba8();
    // 254 dpi is ten pixels a millimetre.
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
