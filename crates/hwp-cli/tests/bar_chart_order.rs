//! Horizontal bar charts follow the category axis orientation the way Hangul draws them (#938).
#[path = "common/temp_path.rs"]
mod temp_path;

use base64::Engine;
use regex::Regex;
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    process::Command,
};
use temp_path::TempPath;

const BEFORE: &str = "#112233";
const AFTER: &str = "#445566";
const MIN_MAX: &str = r#"<c:orientation val="minMax"/>"#;
const MAX_MIN: &str = r#"<c:orientation val="maxMin"/>"#;

fn workspace(name: &str) -> TempPath {
    let dir = TempPath::new("bar-chart-order", name);
    fs::create_dir_all(&*dir).unwrap();
    dir
}

#[track_caller]
fn ahwp(dir: &Path, args: &[&str]) {
    let out = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Two categories and two series whose four values all differ, so a bar's length names it.
fn chart(kind: &str, stacking: &str) -> Value {
    json!({"kind":kind,"stacking":stacking,"categories":["North","South"],"series":[
        {"name":"Before","values":[1,2],"color":BEFORE},
        {"name":"After","values":[3,4],"color":AFTER}]})
}

/// Compose the chart as `stem.hwpx`; `reversed` says which axes get `maxMin`, category axis first.
fn compose(dir: &Path, stem: &str, data: &Value, reversed: [bool; 2]) {
    compose_at(dir, stem, data, 50, reversed);
}

fn compose_at(dir: &Path, stem: &str, data: &Value, height_mm: u32, reversed: [bool; 2]) {
    let spec = json!({"version":"1.0","sections":[{"blocks":[
        {"type":"chart","width_mm":110,"height_mm":height_mm,"data":data}]}]});
    fs::write(dir.join("spec.json"), spec.to_string()).unwrap();
    ahwp(dir, &["compose", "spec.json", "-o", "plain.hwpx"]);
    let mut source = zip::ZipArchive::new(fs::File::open(dir.join("plain.hwpx")).unwrap()).unwrap();
    let mut target =
        zip::ZipWriter::new(fs::File::create(dir.join(format!("{stem}.hwpx"))).unwrap());
    for index in 0..source.len() {
        let mut entry = source.by_index(index).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        if name == "Chart/chart1.xml" {
            let xml = String::from_utf8(bytes).unwrap();
            let parts: Vec<_> = xml.split(MIN_MAX).collect();
            let [head, middle, tail] = parts[..] else {
                panic!("expected one orientation on each of two axes: {xml}")
            };
            assert!(!reversed[0] || head.contains("<c:catAx>"), "{xml}");
            let [category, value] = reversed.map(|on| if on { MAX_MIN } else { MIN_MAX });
            bytes = [head, category, middle, value, tail].concat().into_bytes();
        }
        let options =
            zip::write::SimpleFileOptions::default().compression_method(entry.compression());
        target.start_file(name, options).unwrap();
        target.write_all(&bytes).unwrap();
    }
    target.finish().unwrap();
    fs::remove_file(dir.join("plain.hwpx")).unwrap();
}

fn svg(dir: &Path, input: &str) -> String {
    ahwp(dir, &["render", input, "-o", "page.svg"]);
    fs::read_to_string(dir.join("page.svg")).unwrap()
}

fn render(dir: &Path, data: &Value, category_reversed: bool) -> String {
    compose(dir, "chart", data, [category_reversed, false]);
    svg(dir, "chart.hwpx")
}

#[derive(Debug)]
struct Mark {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    series: &'static str,
}

/// Rectangles in a series colour: (bars from top to bottom then along the axis, legend swatches).
fn marks(svg: &str) -> (Vec<Mark>, Vec<Mark>) {
    let rect = Regex::new(
        r##"<rect x="([\d.]+)" y="([\d.]+)" width="([\d.]+)" height="([\d.]+)" fill="(#\w+)""##,
    )
    .unwrap();
    let mut all: Vec<_> = rect
        .captures_iter(svg)
        .filter_map(|c| {
            let [x, y, w, h] = [1, 2, 3, 4].map(|i| c[i].parse().unwrap());
            let series = [BEFORE, AFTER].into_iter().find(|s| *s == &c[5])?;
            Some(Mark { x, y, w, h, series })
        })
        .collect();
    all.sort_by(|a, b| (a.y, a.x).partial_cmp(&(b.y, b.x)).unwrap());
    all.into_iter().partition(|m| (m.w, m.h) != (6., 6.))
}

/// The value each bar stands for, given the length of the whole axis in value units.
fn values(bars: &[Mark], longest: f64) -> Vec<(&'static str, f64)> {
    let unit = bars.iter().map(|b| b.w).fold(0., f64::max) / longest;
    bars.iter()
        .map(|b| (b.series, (b.w / unit * 100.).round() / 100.))
        .collect()
}

/// Glyph positions need a host font, so REVIEW.md keeps their assertions out of CI.
fn golden() -> bool {
    let on = std::env::var_os("HWP_GOLDEN").is_some();
    if !on {
        eprintln!("SKIP: HWP_GOLDEN is unset; this test asserts glyph positions");
    }
    on
}

/// Baseline origins of the drawn glyphs.
fn glyphs(svg: &str) -> Vec<(f64, f64)> {
    let glyph = Regex::new(
        r#"<path transform="matrix\([\d.-]+ [\d.-]+ [\d.-]+ [\d.-]+ ([\d.-]+) ([\d.-]+)\)""#,
    )
    .unwrap();
    let found: Vec<_> = glyph
        .captures_iter(svg)
        .map(|c| (c[1].parse().unwrap(), c[2].parse().unwrap()))
        .collect();
    assert!(
        !found.is_empty(),
        "no text drawn: install a system font covering ASCII or set HWP_FONT_DIR"
    );
    found
}

fn names(legend: &[Mark]) -> Vec<&'static str> {
    let mut legend: Vec<_> = legend.iter().collect();
    legend.sort_by(|a, b| (a.x, a.y).partial_cmp(&(b.x, b.y)).unwrap());
    legend.iter().map(|m| m.series).collect()
}

#[test]
fn clustered_bars_start_at_the_axis_origin() {
    let dir = workspace("clustered");
    let (bars, legend) = marks(&render(&dir, &chart("bar", "none"), false));
    assert_eq!(
        values(&bars, 4.),
        [(AFTER, 4.), (BEFORE, 2.), (AFTER, 3.), (BEFORE, 1.)],
        "South/After, South/Before, North/After, North/Before from the top"
    );
    assert_eq!(names(&legend), [AFTER, BEFORE]);
}

#[test]
fn reversed_category_axis_reads_from_the_top() {
    let dir = workspace("reversed");
    let data = chart("bar", "none");
    let (plain, _) = marks(&render(&dir, &data, false));
    let (bars, legend) = marks(&render(&dir, &data, true));
    assert_eq!(
        values(&bars, 4.),
        [(BEFORE, 1.), (AFTER, 3.), (BEFORE, 2.), (AFTER, 4.)]
    );
    assert_eq!(names(&legend), [BEFORE, AFTER]);
    // The value axis moves to the top edge, so the plot makes room for it there.
    assert!(
        bars[0].y > plain[0].y + 5.,
        "no room for the value axis above {bars:?}, minMax {plain:?}"
    );
}

#[test]
fn a_low_chart_keeps_its_bars_when_reversed() {
    let dir = workspace("low");
    let mut data = chart("bar", "none");
    data["legend"] = json!("none");
    // 54 pt: the plot is 15 pt high, and the value labels need 11 pt.
    let [plain, reversed] = [false, true].map(|reversed| {
        compose_at(&dir, "chart", &data, 19, [reversed, false]);
        marks(&svg(&dir, "chart.hwpx")).0
    });
    assert_eq!(plain.len(), 4);
    assert_eq!(reversed.len(), 4, "the reversed chart lost its bars");
    for (a, b) in plain.iter().zip(&reversed) {
        assert!((a.h - b.h).abs() < 0.02, "{plain:?} {reversed:?}");
    }
}

#[test]
fn stacked_segments_keep_their_order_along_the_axis() {
    let dir = workspace("stacked");
    for (stacking, longest, north, south) in [
        ("stacked", 4., [1., 3.], [2., 4.]),
        ("percent", 0.75, [0.25, 0.75], [0.33, 0.67]),
    ] {
        let row = |v: [f64; 2]| [(BEFORE, v[0]), (AFTER, v[1])];
        for (reversed, expected) in [
            (false, [row(south), row(north)].concat()),
            (true, [row(north), row(south)].concat()),
        ] {
            let (bars, legend) = marks(&render(&dir, &chart("bar", stacking), reversed));
            assert_eq!(
                values(&bars, longest),
                expected,
                "{stacking}, reversed {reversed}"
            );
            assert_eq!(names(&legend), [BEFORE, AFTER], "{stacking}");
        }
    }
}

#[test]
fn golden_value_axis_labels_sit_at_the_first_category() {
    if !golden() {
        return;
    }
    let dir = workspace("value-labels");
    let mut data = chart("bar", "none");
    data["legend"] = json!("none");
    data["categories"] = json!(["", ""]);
    for reversed in [false, true] {
        let svg = render(&dir, &data, reversed);
        let (bars, _) = marks(&svg);
        let top = bars[0].y;
        let bottom = bars[3].y + bars[3].h;
        for (_, y) in glyphs(&svg) {
            assert!(
                if reversed { y < top } else { y > bottom },
                "value label at {y}, bars {top}..{bottom}, reversed {reversed}"
            );
        }
    }
}

#[test]
fn golden_category_and_data_labels_stay_with_their_bars() {
    if !golden() {
        return;
    }
    let dir = workspace("labels");
    let mut data = chart("bar", "none");
    data["legend"] = json!("none");
    data["categories"] = json!(["North", ""]);
    data["axes"] = json!({"y":{"visible":false}});
    data["series"][0]["point_labels"] = json!({"0":true});
    for (reversed, first_row) in [(false, 2), (true, 0)] {
        let svg = render(&dir, &data, reversed);
        let (bars, _) = marks(&svg);
        let north = &bars[first_row..first_row + 2];
        let bar = north.iter().find(|b| b.series == BEFORE).unwrap();
        assert!(bars.iter().all(|b| b.w >= bar.w), "{bars:?}");
        let (category, label): (Vec<_>, Vec<_>) =
            glyphs(&svg).into_iter().partition(|(x, _)| *x < bar.x);
        assert!(!category.is_empty() && !label.is_empty());
        let within = |y: f64, from: &Mark, to: &Mark| y > from.y && y < to.y + to.h;
        assert!(
            category.iter().all(|g| within(g.1, &north[0], &north[1])),
            "category at {category:?}, bars {north:?}, reversed {reversed}"
        );
        assert!(
            label.iter().all(|g| within(g.1, bar, bar)),
            "data label at {label:?}, bar {bar:?}, reversed {reversed}"
        );
    }
}

#[test]
fn hwp_chart_picture_uses_the_same_order() {
    let dir = workspace("picture");
    let mut data = chart("bar", "none");
    // Equal bars: one pixel column crosses all four.
    data["series"][0]["values"] = json!([4, 4]);
    data["series"][1]["values"] = json!([4, 4]);
    let spec = json!({"version":"2.1",
        "document":{"version":"1.0","sections":[{"blocks":[
            {"type":"paragraph","runs":[{"type":"text","text":""}]}]}]},
        "visuals":[{"id":"bars","location":{"section":0,"paragraph":0},"alt":"Bars",
            "policy":{"hwp":"prefer_native","hwpx":"required_native"},
            "width_mm":110,"height_mm":50,"content":{"type":"chart","data":data}}]});
    fs::write(dir.join("spec.json"), spec.to_string()).unwrap();
    ahwp(&dir, &["compose", "spec.json", "-o", "chart.hwp"]);
    let svg = svg(&dir, "chart.hwp");
    let (_, encoded) = svg.split_once("data:image/png;base64,").unwrap();
    let png = base64::engine::general_purpose::STANDARD
        .decode(encoded.split('"').next().unwrap())
        .unwrap();
    let image = image::load_from_memory(&png).unwrap().to_rgb8();
    let mut order: Vec<&str> = Vec::new();
    for y in 0..image.height() {
        let series = match image.get_pixel(image.width() / 2, y).0 {
            [0x11, 0x22, 0x33] => BEFORE,
            [0x44, 0x55, 0x66] => AFTER,
            _ => continue,
        };
        if order.last() != Some(&series) {
            order.push(series);
        }
    }
    assert_eq!(order, [AFTER, BEFORE, AFTER, BEFORE]);
}

#[test]
fn orientation_survives_the_json_document_model() {
    let dir = workspace("json");
    compose(&dir, "chart", &chart("bar", "none"), [true, false]);
    let direct = svg(&dir, "chart.hwpx");
    ahwp(&dir, &["convert", "chart.hwpx", "-o", "chart.json"]);
    assert_eq!(svg(&dir, "chart.json"), direct);
}

#[test]
fn other_kinds_and_a_reversed_value_axis_are_unchanged() {
    let dir = workspace("other");
    for kind in ["column", "line", "area", "scatter"] {
        let mut data = chart(kind, "none");
        if kind == "scatter" {
            data["categories"] = json!([]);
        }
        let plain = render(&dir, &data, false);
        if kind != "scatter" {
            assert_eq!(render(&dir, &data, true), plain, "{kind}");
        }
        let (_, legend) = marks(&plain);
        assert_eq!(names(&legend), [BEFORE, AFTER], "{kind}");
    }
    let data = chart("bar", "none");
    let plain = render(&dir, &data, false);
    compose(&dir, "chart", &data, [false, true]);
    assert_eq!(svg(&dir, "chart.hwpx"), plain);
}
