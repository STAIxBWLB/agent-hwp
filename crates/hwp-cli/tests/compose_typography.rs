//! #882: DocumentSpec v1 typography — character width, letter spacing, first-line indent and tab
//! stops, from the JSON contract through both native formats to the drawn line.

#[path = "common/temp_path.rs"]
mod temp_path;

use hwp_render::display::{DisplayList, Item, PathCmd};
use hwp_render::{FontStore, RenderIssueAccumulator};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::Path, process::Command};
use temp_path::TempPath;

/// Neutral character shape: seven languages at 100 % width and 0 % letter spacing.
const WIDTH_100: [u8; 7] = [100; 7];
const SPACING_0: [i8; 7] = [0; 7];

/// `examples/document-spec-v1/basic.json` composed at this change's base (79cfb1f1). A spec that
/// names no typography field must keep producing the same document, so the pins cover what the
/// document is rather than the container that carries it: the HWP 5.0 streams
/// (`hwp_stream_digest`) and the HWPX entries (`package_digest`). Each container also holds a byte
/// the composing host decides (a font-rendered preview PNG in the HWP, the zip `version made by`
/// system byte in the HWPX package), so neither whole-file digest is portable. The HWPX pin hashes
/// `version.xml` with `appVersion` blank, so it holds across releases (`without_app_version`).
const BASIC_HWP_STREAMS_SHA256: &str =
    "9eb81826043a6fd7a2c3c74c4c62303ddce9bc5f2eca1c439347150e1ba5b0c1";
const BASIC_HWPX_ENTRIES_SHA256: &str =
    "1c3957af2b616160effb9465f412196e277fba34153816af42cac592307be9ed";

fn workspace(name: &str) -> TempPath {
    let dir = TempPath::new("t882", name);
    fs::create_dir_all(&*dir).unwrap();
    dir
}

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
}

fn run(dir: &Path, args: &[&str]) -> Vec<u8> {
    let out = bin().args(args).current_dir(dir).output().unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {} {}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    out.stdout
}

fn read(dir: &Path, file: &str) -> Value {
    serde_json::from_slice(&run(dir, &["cat", file, "--format", "json"])).unwrap()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Digest of the HWP 5.0 streams a composed document carries, minus `/PrvImage`.
///
/// `PrvImage` is a PNG preview rendered with the fonts installed on the composing host, so it is
/// the one stream whose bytes are not a property of the input spec. Every other stream is.
fn hwp_stream_digest(file: &Path) -> String {
    let mut container = hwp5::Hwp5Container::open(file).unwrap();
    let streams = container.list_streams();
    let mut hasher = Sha256::new();
    let mut hashed = 0;
    for stream in &streams {
        if stream.path == "/PrvImage" {
            continue;
        }
        let bytes = container.read_stream_raw(&stream.path).unwrap();
        hasher.update(stream.path.as_bytes());
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes);
        hashed += 1;
    }
    assert!(hashed > 0, "{} listed no streams to hash", file.display());
    hex(&hasher.finalize())
}

/// Digest of the entries an HWPX package holds, keyed by entry name.
///
/// The package around them is not portable: `zip` stamps the system half of `version made by` from
/// `cfg!(windows)`, so the same document saved on Windows and on Linux differs in that one byte.
/// One entry value is not the document either: `version.xml` records the writing release in
/// `appVersion`, which every version bump moves, so the digest hashes that attribute blank.
fn package_digest(file: &Path) -> String {
    let mut archive = zip::ZipArchive::new(fs::File::open(file).unwrap()).unwrap();
    let count = archive.len();
    let mut names: Vec<String> = (0..count)
        .map(|index| {
            archive
                .by_index_raw(index)
                .unwrap()
                .name()
                .unwrap()
                .into_owned()
        })
        .collect();
    names.sort();
    let mut hasher = Sha256::new();
    for name in &names {
        let mut entry = archive.by_name(name).unwrap();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        if name == "version.xml" {
            bytes = without_app_version(bytes);
        }
        hasher.update(name.as_bytes());
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes);
    }
    assert!(count > 0, "{} holds no entries to hash", file.display());
    hex(&hasher.finalize())
}

/// `version.xml` with its `appVersion` value emptied. The stamp has to be the running release's,
/// exactly once, so a writer that stops stamping or stamps something else still fails the pin.
fn without_app_version(bytes: Vec<u8>) -> Vec<u8> {
    let text = String::from_utf8(bytes).unwrap();
    let stamp = format!(r#"appVersion="{}""#, env!("CARGO_PKG_VERSION"));
    assert_eq!(
        text.matches(&stamp).count(),
        1,
        "version.xml must carry {stamp} exactly once; check VERSION_XML in \
         crates/hwpx/src/write/templates.rs and the workspace version in Cargo.toml: {text}"
    );
    text.replace(&stamp, r#"appVersion="""#).into_bytes()
}

fn compose_spec(dir: &Path, spec: &Value, file: &str) {
    fs::write(dir.join("in.json"), spec.to_string()).unwrap();
    run(dir, &["compose", "in.json", "-o", file]);
}

fn compose(dir: &Path, spec: &Value, file: &str) -> Value {
    compose_spec(dir, spec, file);
    read(dir, file)
}

fn refused(dir: &Path, spec: &Value, file: &str) -> String {
    fs::write(dir.join("refused.json"), spec.to_string()).unwrap();
    let _ = fs::remove_file(dir.join(file));
    let out = bin()
        .args(["compose", "refused.json", "-o", file])
        .current_dir(dir)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(!dir.join(file).exists(), "refused spec still wrote {file}");
    stderr
}

/// (character shape id, paragraph shape id) of a compiled style.
fn style_ids(doc: &Value, name: &str) -> (u64, u64) {
    let style = doc["header"]["styles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == name)
        .unwrap_or_else(|| panic!("style {name} was not compiled"));
    (
        style["char_shape"].as_u64().unwrap(),
        style["para_shape"].as_u64().unwrap(),
    )
}

fn char_shape(doc: &Value, id: u64) -> &Value {
    &doc["header"]["char_shapes"][id as usize]
}

fn para_shape(doc: &Value, id: u64) -> &Value {
    &doc["header"]["para_shapes"][id as usize]
}

/// The paragraph that holds text, skipping the empty section anchor compose starts with.
fn text_paragraph(doc: &Value) -> &Value {
    doc["sections"][0]["paragraphs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|para| {
            para["chars"]
                .as_array()
                .unwrap()
                .iter()
                .any(|ch| ch["Text"].is_string())
        })
        .expect("no paragraph with text")
}

fn mm_to_hwp(mm: f32) -> i64 {
    (f64::from(mm) / 25.4 * 7200.0).round() as i64
}

fn mm_to_pt(mm: f32) -> f32 {
    mm / 25.4 * 72.0
}

#[derive(Clone, Debug)]
struct Drawn {
    left: f32,
    right: f32,
    text: String,
    advances: Vec<f32>,
}

#[derive(Debug)]
struct Line {
    baseline: f32,
    runs: Vec<Drawn>,
}

impl Line {
    fn run(&self, text: &str) -> &Drawn {
        self.runs
            .iter()
            .find(|run| run.text == text)
            .unwrap_or_else(|| panic!("run {text:?} is not on this line: {self:?}"))
    }

    /// Width of the run's glyphs before its end, e.g. the offset of the first `.` in `"12.5"`.
    fn offset_of(run: &Drawn, needle: char) -> f32 {
        run.text
            .chars()
            .position(|ch| ch == needle)
            .map(|index| run.advances[..index].iter().sum())
            .unwrap_or_else(|| panic!("{needle:?} is not in {:?}", run.text))
    }
}

fn lines(list: &DisplayList) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    for item in list.pages.iter().flat_map(|page| &page.items) {
        if let Item::Glyphs { x, y, run } = item {
            let drawn = Drawn {
                left: *x,
                right: x + run.width_pt,
                text: run.text.clone(),
                advances: run.glyphs.iter().map(|glyph| glyph.x_advance).collect(),
            };
            match lines
                .iter_mut()
                .find(|line| (line.baseline - y).abs() < 0.5)
            {
                Some(line) => line.runs.push(drawn),
                None => lines.push(Line {
                    baseline: *y,
                    runs: vec![drawn],
                }),
            }
        }
    }
    lines.sort_by(|a, b| a.baseline.partial_cmp(&b.baseline).unwrap());
    for line in &mut lines {
        line.runs
            .sort_by(|a, b| a.left.partial_cmp(&b.left).unwrap());
    }
    lines
}

/// (first x, last x, dash pattern) of every stroked path whose endpoints sit on `baseline`.
fn strokes_at(list: &DisplayList, baseline: f32) -> Vec<(f32, f32, Vec<f32>)> {
    list.pages
        .iter()
        .flat_map(|page| &page.items)
        .filter_map(|item| match item {
            Item::Path {
                commands, stroke, ..
            } if stroke.is_some() => {
                let points: Vec<(f32, f32)> = commands
                    .iter()
                    .map(|command| match command {
                        PathCmd::MoveTo(x, y) | PathCmd::LineTo(x, y) => (*x, *y),
                        PathCmd::CubicTo(_, _, _, _, x, y) => (*x, *y),
                        PathCmd::Close => (f32::NAN, f32::NAN),
                    })
                    .collect();
                let on_line = points
                    .iter()
                    .all(|(_, y)| y.is_nan() || (y - baseline).abs() < 1.0);
                if !on_line {
                    return None;
                }
                let xs: Vec<f32> = points
                    .iter()
                    .map(|(x, _)| *x)
                    .filter(|x| !x.is_nan())
                    .collect();
                let dash = stroke.as_ref().unwrap().dash.clone();
                Some((
                    xs.iter().cloned().fold(f32::INFINITY, f32::min),
                    xs.iter().cloned().fold(f32::NEG_INFINITY, f32::max),
                    dash,
                ))
            }
            _ => None,
        })
        .collect()
}

fn render(dir: &Path, spec: &Value, file: &str) -> DisplayList {
    let path = dir.join(file);
    compose_spec(dir, spec, file);
    let doc = hwpx::read_document(&path).unwrap().document;
    hwp_render::layout::layout_document(
        &doc,
        &mut FontStore::new(),
        &mut RenderIssueAccumulator::new(),
    )
}

fn paragraph(style: &str, runs: Vec<Value>) -> Value {
    json!({"type": "paragraph", "style": style, "runs": runs})
}

fn text(body: &str) -> Value {
    json!({"type": "text", "text": body})
}

fn spec_with(styles: Value, blocks: Vec<Value>) -> Value {
    json!({"version": "1.0", "styles": styles, "sections": [{"blocks": blocks}]})
}

#[test]
fn style_typography_reads_back_from_both_formats() {
    let dir = workspace("read-back");
    let spec = spec_with(
        json!({
            "Ledger": {
                "char_width_percent": 90,
                "letter_spacing_percent": -5,
                "indent_first_line_mm": -10,
                "tab_stops": [{"position_mm": 40, "align": "right", "leader": "dot"}]
            },
            "Plain": {"bold": true}
        }),
        vec![
            paragraph("Ledger", vec![text("Item\t12.50")]),
            paragraph("Plain", vec![text("plain")]),
        ],
    );

    let indent = mm_to_hwp(-10.0) * 2;
    let stop = mm_to_hwp(40.0);
    for file in ["typography.hwpx", "typography.hwp"] {
        let doc = compose(&dir, &spec, file);

        let (ledger_char, ledger_para) = style_ids(&doc, "Ledger");
        assert_eq!(
            char_shape(&doc, ledger_char)["ratios"],
            json!([90, 90, 90, 90, 90, 90, 90]),
            "{file}"
        );
        assert_eq!(
            char_shape(&doc, ledger_char)["spacings"],
            json!([-5, -5, -5, -5, -5, -5, -5]),
            "{file}"
        );
        // Paragraph geometry is twice HWPUNIT, so the stored value is twice the millimetres.
        assert_eq!(
            para_shape(&doc, ledger_para)["indent"],
            json!(indent),
            "{file}"
        );

        let tab_def_id = para_shape(&doc, ledger_para)["tab_def_id"]
            .as_u64()
            .unwrap();
        assert_eq!(
            doc["header"]["tab_stops"][tab_def_id as usize]["items"],
            json!([{"pos": stop, "kind": 1, "fill": 3}]),
            "{file}: the paragraph must point at its own tab definition"
        );

        // The documented tab character reaches the output as the inline control code 9.
        let para = text_paragraph(&doc);
        assert_eq!(para["char_shape_runs"], json!([[0, ledger_char]]), "{file}");
        assert!(
            para["chars"].as_array().unwrap().iter().any(|ch| {
                ch["InlineCtrl"]["code"] == json!(9) && ch["InlineCtrl"]["payload"].is_string()
            }),
            "{file}: tab character missing from the paragraph"
        );

        // A style that names none of the new fields keeps the defaults.
        let (plain_char, plain_para) = style_ids(&doc, "Plain");
        assert_eq!(
            char_shape(&doc, plain_char)["ratios"],
            json!(WIDTH_100),
            "{file}"
        );
        assert_eq!(
            char_shape(&doc, plain_char)["spacings"],
            json!(SPACING_0),
            "{file}"
        );
        assert_eq!(para_shape(&doc, plain_para)["indent"], json!(0), "{file}");
        assert_eq!(
            para_shape(&doc, plain_para)["tab_def_id"],
            json!(0),
            "{file}"
        );
    }
}

#[test]
fn based_on_inherits_typography_and_an_empty_array_clears_the_stops() {
    let dir = workspace("inherit");
    let spec = spec_with(
        json!({
            "Ledger": {
                "char_width_percent": 80,
                "letter_spacing_percent": -4,
                "indent_first_line_mm": -8,
                "tab_stops": [{"position_mm": 30, "align": "right", "leader": "dot"}]
            },
            // Names none of the typography fields: every one comes through `based_on`.
            "LedgerInherit": {"based_on": "Ledger"},
            // Overrides width and spacing, keeps the indent, and drops the inherited stops.
            "LedgerCleared": {
                "based_on": "Ledger",
                "char_width_percent": 120,
                "letter_spacing_percent": 6,
                "tab_stops": []
            }
        }),
        vec![
            paragraph("Ledger", vec![text("a")]),
            paragraph("LedgerInherit", vec![text("b")]),
            paragraph("LedgerCleared", vec![text("c")]),
        ],
    );

    let indent = mm_to_hwp(-8.0) * 2;
    let stop = mm_to_hwp(30.0);
    for file in ["inherit.hwpx", "inherit.hwp"] {
        let doc = compose(&dir, &spec, file);
        let (ledger_char, ledger_para) = style_ids(&doc, "Ledger");
        let (inherit_char, inherit_para) = style_ids(&doc, "LedgerInherit");
        let (cleared_char, cleared_para) = style_ids(&doc, "LedgerCleared");

        // A style that only names `based_on` reads back exactly like its base.
        assert_eq!(
            char_shape(&doc, inherit_char)["ratios"],
            json!([80, 80, 80, 80, 80, 80, 80]),
            "{file}: char_width_percent did not inherit"
        );
        assert_eq!(
            char_shape(&doc, inherit_char)["spacings"],
            json!([-4, -4, -4, -4, -4, -4, -4]),
            "{file}: letter_spacing_percent did not inherit"
        );
        assert_eq!(
            para_shape(&doc, inherit_para)["indent"],
            json!(indent),
            "{file}: indent_first_line_mm did not inherit"
        );
        let inherited_tab = para_shape(&doc, inherit_para)["tab_def_id"]
            .as_u64()
            .unwrap();
        assert_eq!(
            doc["header"]["tab_stops"][inherited_tab as usize]["items"],
            json!([{"pos": stop, "kind": 1, "fill": 3}]),
            "{file}: tab_stops did not inherit"
        );

        // Own values override the base, the unnamed field still inherits.
        assert_eq!(
            char_shape(&doc, cleared_char)["ratios"],
            json!([120, 120, 120, 120, 120, 120, 120]),
            "{file}"
        );
        assert_eq!(
            char_shape(&doc, cleared_char)["spacings"],
            json!([6, 6, 6, 6, 6, 6, 6]),
            "{file}"
        );
        assert_eq!(
            para_shape(&doc, cleared_para)["indent"],
            json!(indent),
            "{file}: the indent is still inherited"
        );

        // The documented empty array clears the stops instead of inheriting them.
        let cleared_tab = para_shape(&doc, cleared_para)["tab_def_id"]
            .as_u64()
            .unwrap();
        assert_ne!(
            cleared_tab, inherited_tab,
            "{file}: the cleared style must not point at the base's stops"
        );
        // The model elides an empty item list, so a cleared definition serialises without `items`.
        let cleared_def = &doc["header"]["tab_stops"][cleared_tab as usize];
        let cleared_items = cleared_def.get("items").and_then(Value::as_array);
        assert!(
            cleared_items.is_none_or(|items| items.is_empty()),
            "{file}: an empty array must clear the inherited stop, got {cleared_def}"
        );
        // Each style gets its own definition, so the base is compared by content, not by id.
        let base_tab = para_shape(&doc, ledger_para)["tab_def_id"]
            .as_u64()
            .unwrap();
        assert_eq!(
            doc["header"]["tab_stops"][base_tab as usize],
            doc["header"]["tab_stops"][inherited_tab as usize],
            "{file}: the inheriting style must carry the base's stop unchanged"
        );
        assert_ne!(
            base_tab, cleared_tab,
            "{file}: clearing the stops must not reach the base"
        );
        assert_eq!(
            para_shape(&doc, ledger_para)["indent"],
            json!(indent),
            "{file}: the base keeps its indent"
        );
        assert_eq!(
            char_shape(&doc, ledger_char)["ratios"],
            json!([80, 80, 80, 80, 80, 80, 80]),
            "{file}: the base keeps its width"
        );
    }
}

#[test]
fn run_level_width_and_spacing_get_their_own_shape() {
    let dir = workspace("runs");
    let spec = spec_with(
        json!({"Title": {"bold": true, "char_width_percent": 90, "letter_spacing_percent": -5}}),
        vec![paragraph(
            "Title",
            vec![
                text("예산 "),
                json!({"type": "text", "text": "BUDGET",
                       "char_width_percent": 150, "letter_spacing_percent": 10}),
                // An explicit 100 / 0 pair resets the inherited 90 / -5 on this run alone.
                json!({"type": "text", "text": " RESET",
                       "char_width_percent": 100, "letter_spacing_percent": 0}),
                text(" 끝"),
            ],
        )],
    );

    for file in ["runs.hwpx", "runs.hwp"] {
        let doc = compose(&dir, &spec, file);
        let (style_char, _) = style_ids(&doc, "Title");
        let para = text_paragraph(&doc);
        let runs = para["char_shape_runs"].as_array().unwrap();
        assert_eq!(
            runs.len(),
            4,
            "{file}: each run format change must open its own span: {runs:?}"
        );
        let shape_at = |index: usize| runs[index][1].as_u64().unwrap();
        let offsets: Vec<u64> = runs.iter().map(|run| run[0].as_u64().unwrap()).collect();
        assert_eq!(offsets, [0, 3, 9, 15], "{file}");
        assert_eq!(shape_at(0), style_char);
        assert_ne!(shape_at(1), style_char);
        assert_ne!(shape_at(2), style_char);
        assert_ne!(shape_at(2), shape_at(1));
        assert_eq!(shape_at(3), style_char);
        assert_eq!(
            char_shape(&doc, shape_at(1))["ratios"],
            json!([150, 150, 150, 150, 150, 150, 150])
        );
        assert_eq!(
            char_shape(&doc, shape_at(1))["spacings"],
            json!([10, 10, 10, 10, 10, 10, 10])
        );
        assert_eq!(
            char_shape(&doc, shape_at(2))["ratios"],
            json!(WIDTH_100),
            "{file}"
        );
        assert_eq!(
            char_shape(&doc, shape_at(2))["spacings"],
            json!(SPACING_0),
            "{file}"
        );
        assert_eq!(
            char_shape(&doc, style_char)["ratios"],
            json!([90, 90, 90, 90, 90, 90, 90])
        );
        assert_eq!(
            char_shape(&doc, style_char)["spacings"],
            json!([-5, -5, -5, -5, -5, -5, -5]),
            "{file}"
        );
    }
}

#[test]
fn out_of_range_typography_is_refused_with_its_json_path() {
    let dir = workspace("refusals");
    let cases = [
        (
            json!({"char_width_percent": 49}),
            "$.styles.Ledger.char_width_percent",
        ),
        (
            json!({"char_width_percent": 201}),
            "$.styles.Ledger.char_width_percent",
        ),
        (
            json!({"letter_spacing_percent": -51}),
            "$.styles.Ledger.letter_spacing_percent",
        ),
        (
            json!({"letter_spacing_percent": 51}),
            "$.styles.Ledger.letter_spacing_percent",
        ),
        // Wider than `i16`: a narrower deserialized type would fail in serde at `$` and never
        // name the field the user wrote.
        (
            json!({"char_width_percent": 32768}),
            "$.styles.Ledger.char_width_percent",
        ),
        (
            json!({"letter_spacing_percent": 32768}),
            "$.styles.Ledger.letter_spacing_percent",
        ),
        (
            json!({"letter_spacing_percent": -32769}),
            "$.styles.Ledger.letter_spacing_percent",
        ),
        (
            json!({"indent_first_line_mm": 1001}),
            "$.styles.Ledger.indent_first_line_mm",
        ),
        (
            json!({"indent_first_line_mm": -1001}),
            "$.styles.Ledger.indent_first_line_mm",
        ),
        (
            json!({"tab_stops": [{"position_mm": 0}]}),
            "$.styles.Ledger.tab_stops[0].position_mm",
        ),
        (
            json!({"tab_stops": [{"position_mm": -5}]}),
            "$.styles.Ledger.tab_stops[0].position_mm",
        ),
        (
            json!({"tab_stops": [{"position_mm": 1001}]}),
            "$.styles.Ledger.tab_stops[0].position_mm",
        ),
        (
            json!({"tab_stops": [{"position_mm": 20}, {"position_mm": 0.001}]}),
            "$.styles.Ledger.tab_stops[1].position_mm",
        ),
    ];
    for (fields, path) in cases {
        let spec = spec_with(
            json!({"Ledger": fields}),
            vec![paragraph("Ledger", vec![text("x")])],
        );
        let stderr = refused(&dir, &spec, "refused.hwpx");
        assert!(stderr.contains(path), "{path} missing from {stderr}");
        assert!(stderr.contains("invalid_value"), "{path}: {stderr}");
    }

    // A TAB_DEF names its items with a u16 count, so a 65536th stop has no representation and is
    // refused at the list path instead of being written short. Positions stay in range so the count
    // is the only issue the run reports.
    let too_many: Vec<Value> = (0..65536)
        .map(|index| json!({"position_mm": f64::from(index % 1000) + 0.01}))
        .collect();
    let spec = spec_with(
        json!({"Ledger": {"tab_stops": too_many}}),
        vec![paragraph("Ledger", vec![text("x")])],
    );
    let stderr = refused(&dir, &spec, "refused.hwpx");
    assert!(
        stderr.contains("$.styles.Ledger.tab_stops"),
        "the stop count must be refused at its list path: {stderr}"
    );
    assert!(
        stderr.contains("invalid_value"),
        "the count is a range refusal, not a compile failure: {stderr}"
    );

    let run_cases = [
        (
            json!({"char_width_percent": 300}),
            "$.sections[0].blocks[0].runs[1].char_width_percent",
        ),
        (
            json!({"letter_spacing_percent": -60}),
            "$.sections[0].blocks[0].runs[1].letter_spacing_percent",
        ),
        (
            json!({"char_width_percent": 32768}),
            "$.sections[0].blocks[0].runs[1].char_width_percent",
        ),
    ];
    for (fields, path) in run_cases {
        let mut run = text("y");
        for (key, value) in fields.as_object().unwrap() {
            run[key] = value.clone();
        }
        let spec = spec_with(
            json!({}),
            vec![json!({"type": "paragraph", "runs": [text("x"), run]})],
        );
        let stderr = refused(&dir, &spec, "refused.hwpx");
        assert!(stderr.contains(path), "{path} missing from {stderr}");
    }
}

#[test]
fn tab_stop_align_and_leader_names_are_the_contract_names() {
    let dir = workspace("enums");
    for (fields, expected) in [
        (
            json!({"tab_stops": [{"position_mm": 20, "align": "middle"}]}),
            "unknown variant `middle`",
        ),
        (
            json!({"tab_stops": [{"position_mm": 20, "leader": "stars"}]}),
            "unknown variant `stars`",
        ),
        (
            json!({"tab_stops": [{"position_mm": 20, "align": "justify"}]}),
            "unknown variant `justify`",
        ),
    ] {
        let spec = spec_with(
            json!({"Ledger": fields}),
            vec![paragraph("Ledger", vec![text("x")])],
        );
        let stderr = refused(&dir, &spec, "refused.hwpx");
        assert!(
            stderr.contains(expected),
            "{expected} missing from {stderr}"
        );
    }
}

#[test]
fn every_boundary_value_composes_and_reads_back() {
    let dir = workspace("boundaries");
    let spec = spec_with(
        json!({
            "Narrow": {"char_width_percent": 50, "letter_spacing_percent": -50},
            "Wide": {"char_width_percent": 200, "letter_spacing_percent": 50},
            "Flat": {"indent_first_line_mm": 0},
            "Deep": {"indent_first_line_mm": -1000},
            "Tall": {"indent_first_line_mm": 1000},
            "First": {"tab_stops": [{"position_mm": 0.01, "align": "left"}]},
            "Last": {"tab_stops": [{"position_mm": 1000, "align": "center", "leader": "solid"}]},
            "Order": {
                "tab_stops": [
                    {"position_mm": 60, "align": "right"},
                    {"position_mm": 20, "align": "left", "leader": "dash"}
                ]
            }
        }),
        vec![
            paragraph("Narrow", vec![text("narrow")]),
            paragraph("Wide", vec![text("wide")]),
            paragraph("Flat", vec![text("flat")]),
            paragraph("Deep", vec![text("deep")]),
            paragraph("Tall", vec![text("tall")]),
            paragraph("First", vec![text("first")]),
            paragraph("Last", vec![text("last")]),
            paragraph("Order", vec![text("a\tb\tc")]),
        ],
    );

    for file in ["boundaries.hwpx", "boundaries.hwp"] {
        let doc = compose(&dir, &spec, file);
        let expect = |style: &str, ratios: [u8; 7], spacings: [i8; 7], indent: i64| {
            let (char_id, para_id) = style_ids(&doc, style);
            assert_eq!(
                char_shape(&doc, char_id)["ratios"],
                json!(ratios),
                "{file} {style}"
            );
            assert_eq!(
                char_shape(&doc, char_id)["spacings"],
                json!(spacings),
                "{file} {style}"
            );
            assert_eq!(
                para_shape(&doc, para_id)["indent"],
                json!(indent),
                "{file} {style}"
            );
        };
        expect(
            "Narrow",
            [50, 50, 50, 50, 50, 50, 50],
            [-50, -50, -50, -50, -50, -50, -50],
            0,
        );
        expect(
            "Wide",
            [200, 200, 200, 200, 200, 200, 200],
            [50, 50, 50, 50, 50, 50, 50],
            0,
        );
        expect("Flat", WIDTH_100, SPACING_0, 0);
        expect("Deep", WIDTH_100, SPACING_0, mm_to_hwp(-1000.0) * 2);
        expect("Tall", WIDTH_100, SPACING_0, mm_to_hwp(1000.0) * 2);

        let stop_of = |style: &str| {
            let (_, para_id) = style_ids(&doc, style);
            let id = para_shape(&doc, para_id)["tab_def_id"].as_u64().unwrap();
            doc["header"]["tab_stops"][id as usize]["items"].clone()
        };
        assert_eq!(
            stop_of("First"),
            json!([{"pos": mm_to_hwp(0.01), "kind": 0, "fill": 0}]),
            "{file}"
        );
        assert_eq!(
            stop_of("Last"),
            json!([{"pos": mm_to_hwp(1000.0), "kind": 2, "fill": 1}]),
            "{file}"
        );
        // Stops are stored in position order whatever order the spec lists them in.
        assert_eq!(
            stop_of("Order"),
            json!([
                {"pos": mm_to_hwp(20.0), "kind": 0, "fill": 2},
                {"pos": mm_to_hwp(60.0), "kind": 1, "fill": 0}
            ]),
            "{file}"
        );
    }
}

#[test]
fn specs_without_typography_keep_the_base_bytes() {
    let dir = workspace("stability");
    let example = include_str!("../../../examples/document-spec-v1/basic.json");
    fs::write(dir.join("basic.json"), example).unwrap();
    let sources: [(&str, &str); 2] = [
        ("basic.hwp", BASIC_HWP_STREAMS_SHA256),
        ("basic.hwpx", BASIC_HWPX_ENTRIES_SHA256),
    ];
    for (file, expected) in sources {
        run(&dir, &["compose", "basic.json", "-o", file]);
        let actual = if file.ends_with(".hwp") {
            hwp_stream_digest(&dir.join(file))
        } else {
            package_digest(&dir.join(file))
        };
        assert_eq!(actual, expected, "{file} changed bytes");

        let doc = read(&dir, file);
        let (char_id, para_id) = style_ids(&doc, "title");
        assert_eq!(
            char_shape(&doc, char_id)["ratios"],
            json!(WIDTH_100),
            "{file}"
        );
        assert_eq!(
            char_shape(&doc, char_id)["spacings"],
            json!(SPACING_0),
            "{file}"
        );
        assert_eq!(para_shape(&doc, para_id)["indent"], json!(0), "{file}");
        assert_eq!(para_shape(&doc, para_id)["tab_def_id"], json!(0), "{file}");
    }
}

#[test]
fn measured_width_and_spacing_follow_the_percentages() {
    let dir = workspace("measure");
    // Same text and font in every paragraph: the widths are compared to each other, never to an
    // absolute glyph metric, so a substituted system font cannot change the verdict.
    let body = "Budget2026";
    let spec = spec_with(
        json!({
            "Half": {"char_width_percent": 50},
            "Normal": {},
            "Double": {"char_width_percent": 200},
            "WideSpacing": {"letter_spacing_percent": 50},
            "TightSpacing": {"letter_spacing_percent": -50}
        }),
        vec![
            paragraph("Half", vec![text(body)]),
            paragraph("Normal", vec![text(body)]),
            paragraph("Double", vec![text(body)]),
            paragraph("WideSpacing", vec![text(body)]),
            paragraph("TightSpacing", vec![text(body)]),
        ],
    );

    let list = render(&dir, &spec, "measure.hwpx");
    let lines = lines(&list);
    let width = |index: usize| {
        let run = &lines[index].runs[0];
        assert_eq!(run.text, body, "line {index}");
        run.right - run.left
    };
    let normal = width(1);
    assert!(normal > 0.0, "no glyph width measured");
    let ratio = |index: usize| width(index) / normal;
    assert!(
        (ratio(0) - 0.5).abs() < 0.01,
        "50 % width measured {:.3} of the baseline",
        ratio(0)
    );
    assert!(
        (ratio(2) - 2.0).abs() < 0.04,
        "200 % width measured {:.3} of the baseline",
        ratio(2)
    );
    assert!(
        (ratio(3) - 1.5).abs() < 0.05,
        "50 % letter spacing measured {:.3} of the baseline",
        ratio(3)
    );
    assert!(
        (ratio(4) - 0.5).abs() < 0.05,
        "-50 % letter spacing measured {:.3} of the baseline",
        ratio(4)
    );
}

#[test]
fn half_width_fits_twice_as_many_characters_per_line() {
    let dir = workspace("wrap");
    let body = "가나다라마바사아자차카타파하".repeat(111);
    // One paragraph per document: the page count is irrelevant to the comparison.
    let drawn = |style: Value, file: &str| {
        let spec = spec_with(style, vec![paragraph("Body", vec![text(&body)])]);
        let list = render(&dir, &spec, file);
        lines(&list)
    };
    let wide = drawn(json!({"Body": {}}), "wide.hwpx");
    let narrow = drawn(json!({"Body": {"char_width_percent": 50}}), "narrow.hwpx");
    // How much text one line holds is a host font metric, so the wrap is guarded by comparing the
    // sample with the capacity the drawn first line reports, never by pinning a line count.
    let capacity: usize = wide[0]
        .runs
        .iter()
        .map(|run| run.text.chars().count())
        .sum();
    assert!(
        body.chars().count() > capacity * 2,
        "the sample spans {} characters, only {capacity} fit one measured line",
        body.chars().count()
    );
    assert!(
        wide.len() > narrow.len(),
        "halving the character width must draw fewer lines: {} at 100 % against {} at 50 %",
        wide.len(),
        narrow.len()
    );
    assert!(
        (wide.len() as f32 - narrow.len() as f32 * 2.0).abs() <= 2.0,
        "{} lines at 50 % against {} at 100 %",
        narrow.len(),
        wide.len()
    );
}

#[test]
fn right_tab_stop_ends_the_segment_and_draws_its_leader() {
    let dir = workspace("tabs");
    let spec = spec_with(
        json!({"Ledger": {"tab_stops": [{"position_mm": 40, "align": "right", "leader": "dot"}]}}),
        vec![paragraph("Ledger", vec![text("항목\t"), text("12.50")])],
    );

    let list = render(&dir, &spec, "tabs.hwpx");
    let lines = lines(&list);
    let line = &lines[0];
    assert_eq!(line.runs.len(), 2, "{line:?}");
    let label = line.run("항목");
    let amount = line.run("12.50");
    let stop = mm_to_pt(40.0);
    let segment_right = amount.right - label.left;
    assert!(
        (segment_right - stop).abs() < 0.5,
        "the right-aligned segment ends at {segment_right:.2} pt, not at the {stop:.2} pt stop"
    );

    let strokes = strokes_at(&list, line.baseline);
    let leader = strokes
        .iter()
        .find(|(start, end, _)| {
            (*start - label.right).abs() < 1.0 && (*end - amount.left).abs() < 1.0
        })
        .unwrap_or_else(|| {
            panic!(
                "no leader between {:.2} and {:.2} pt on the text line: {strokes:?}",
                label.right, amount.left
            )
        });
    let (start, end, dash) = leader;
    assert!(
        *start < *end && end - start > 10.0,
        "the leader must reach across the gap: {start:.2}..{end:.2}"
    );
    assert!(!dash.is_empty(), "a dot leader must carry a dash pattern");
}

/// The display list above says where the leader goes; this reads the rasterized page that `ahwp
/// render` actually writes.
///
/// The tab is the paragraph's first character, so the leader starts at the text area's left edge
/// and runs to the stop: its length depends on the text width alone, and the stop sits far enough
/// right that any substituted font still leaves a long gap. Rendering the same document with
/// `leader: "none"` therefore differs by the leader's paint, and the two pixel counts compare
/// without a recorded font set, which this repository keeps local-only and out of CI assertions.
#[test]
fn rendered_page_paints_the_dot_leader_up_to_the_stop() {
    let dir = workspace("render-crop");
    let spec = |leader: &str| {
        spec_with(
            json!({"Lead": {
                "tab_stops": [{"position_mm": 100, "align": "right", "leader": leader}]
            }}),
            vec![paragraph("Lead", vec![text("\t12.50")])],
        )
    };
    let ink = |file: &str, leader: &str| {
        compose_spec(&dir, &spec(leader), file);
        let png = format!("{file}.png");
        run(
            &dir,
            &[
                "render",
                file,
                "--pages",
                "1",
                "--dpi",
                "144",
                "-o",
                png.as_str(),
            ],
        );
        let page = image::open(dir.join(&png)).unwrap().into_rgb8();
        // The leader is a 0.5 pt stroke, one device pixel at 144 dpi, so its row alignment decides
        // whether one row is covered or two share the coverage; half a mark must count as paint.
        let painted = page
            .pixels()
            .filter(|pixel| pixel.0.iter().all(|&channel| channel < 0xa0))
            .count();
        (page.dimensions(), painted)
    };

    let (dot_size, dot_ink) = ink("leader-dot.hwpx", "dot");
    let (none_size, none_ink) = ink("leader-none.hwpx", "none");
    assert_eq!(dot_size, none_size, "both renders paint one page");
    assert!(none_ink > 0, "the text itself must reach the page");
    assert!(
        dot_ink >= none_ink + 20,
        "a dot leader across 100 mm at 144 dpi must add paint to the page: \
         {dot_ink} painted pixels against {none_ink} without a leader"
    );
}

#[test]
fn decimal_tab_stop_lines_up_the_points_inside_a_cell() {
    let dir = workspace("decimal");
    let table = json!({
        "type": "table",
        "columns": [{"width_mm": 60}],
        "rows": [
            {"height_mm": 10, "cells": [{"blocks": [
                paragraph("Money", vec![text("합계\t"), text("12.5")])]}]},
            {"height_mm": 10, "cells": [{"blocks": [
                paragraph("Money", vec![text("합계\t"), text("3.25")])]}]}
        ]
    });
    let spec = spec_with(
        json!({"Money": {"tab_stops": [{"position_mm": 30, "align": "decimal", "leader": "dot"}]}}),
        vec![table],
    );

    let list = render(&dir, &spec, "decimal.hwpx");
    let lines = lines(&list);
    let dots: Vec<f32> = ["12.5", "3.25"]
        .iter()
        .map(|amount| {
            let line = lines
                .iter()
                .find(|line| line.runs.iter().any(|run| run.text == *amount))
                .unwrap_or_else(|| panic!("{amount} was not drawn: {lines:?}"));
            let run = line.run(amount);
            run.left + Line::offset_of(run, '.')
        })
        .collect();
    assert!(
        (dots[0] - dots[1]).abs() < 0.05,
        "decimal points at {:.2} and {:.2} pt do not line up",
        dots[0],
        dots[1]
    );
    // The stop is measured from the cell edge, so the point sits one stop from the label start.
    let line = lines
        .iter()
        .find(|line| line.runs.iter().any(|run| run.text == "합계"))
        .unwrap();
    let cell_left = line.run("합계").left;
    let stop = mm_to_pt(30.0);
    assert!(
        (dots[0] - cell_left - stop).abs() < 0.5,
        "the decimal point is {:.2} pt from the cell edge, not {stop:.2}",
        dots[0] - cell_left
    );
    // The amount must stay inside the 60 mm cell.
    let amount = line.run("12.5");
    assert!(
        amount.right <= cell_left + mm_to_pt(60.0),
        "the amount crosses the cell edge: {:.2} pt",
        amount.right - cell_left
    );
}

#[test]
fn hanging_indent_keeps_the_continuation_indent() {
    let dir = workspace("hanging");
    let body = "가나다라마바사아자차카타파하".repeat(10);
    let spec = spec_with(
        json!({
            "Hanging": {"indent_first_line_mm": -8, "margin_left_mm": 8},
            "Flush": {"margin_left_mm": 8}
        }),
        vec![
            paragraph("Hanging", vec![text(&body)]),
            paragraph("Flush", vec![text("짧은 줄")]),
        ],
    );

    let list = render(&dir, &spec, "hanging.hwpx");
    let lines = lines(&list);
    // The hanging paragraph comes first; the flush one marks where it ends.
    let end = lines
        .iter()
        .position(|line| line.runs.iter().any(|run| run.text.contains("짧은")))
        .expect("the flush paragraph must be drawn");
    let hanging = &lines[..end];
    // The sample has to wrap for a continuation line to exist. One line's capacity is a host font
    // metric, so it is measured here rather than assumed from a fixed line count.
    let capacity: usize = hanging[0]
        .runs
        .iter()
        .map(|run| run.text.chars().count())
        .sum();
    assert!(
        body.chars().count() > capacity,
        "the sample spans {} characters, only {capacity} fit one measured line: {lines:?}",
        body.chars().count()
    );
    let first = hanging[0].runs[0].left;
    let continuation = hanging[1].runs[0].left;
    assert!(
        (continuation - first - mm_to_pt(8.0)).abs() < 0.5,
        "the first line starts {:.2} pt left of the continuation, not {:.2}",
        continuation - first,
        mm_to_pt(8.0)
    );
    for line in &hanging[1..] {
        assert!(
            (line.runs[0].left - continuation).abs() < 0.5,
            "continuation lines drift apart: {lines:?}"
        );
    }
}

#[test]
fn schema_accepts_the_example_and_rejects_bad_stops() {
    let schema: Value = serde_json::from_str(include_str!(
        "../../../schemas/document-spec-v1.schema.json"
    ))
    .unwrap();
    let validator = jsonschema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .build(&schema)
        .unwrap();
    let example: Value = serde_json::from_str(include_str!(
        "../../../examples/document-spec-v1/typography.json"
    ))
    .unwrap();
    assert!(
        validator.is_valid(&example),
        "the typography example failed the v1 schema"
    );
    for invalid in [
        json!({"version": "1.0", "styles": {"a": {"char_width_percent": 49}}}),
        json!({"version": "1.0", "styles": {"a": {"letter_spacing_percent": 51}}}),
        json!({"version": "1.0", "styles": {"a": {"tab_stops": [{"position_mm": 0}]}}}),
        json!({"version": "1.0", "styles": {"a": {"tab_stops": [{"align": "right"}]}}}),
        json!({"version": "1.0", "styles": {"a": {"tab_stops": [{"position_mm": 10, "align": "middle"}]}}}),
        json!({"version": "1.0", "styles": {"a": {"tab_stops": [{"position_mm": 10, "leader": "stars"}]}}}),
        json!({"version": "1.0", "sections": [{"blocks": [{"type": "paragraph", "runs": [
            {"type": "text", "text": "x", "char_width_percent": 201}]}]}]}),
    ] {
        assert!(
            !validator.is_valid(&invalid),
            "the schema accepted {invalid}"
        );
    }
}

/// The manual says the budget rows end their amounts on the 110 mm right stop with a dot leader and
/// their period labels on the 150 mm stop, and that the example's table lines its decimal points up
/// on a 30 mm decimal stop inside the cell. This measures the shipped example itself, so a change to
/// its styles or runs that breaks what the manual describes fails here rather than only in a
/// reader's eyes.
#[test]
fn the_shipped_example_lands_its_amounts_on_the_stops_the_manual_describes() {
    let dir = workspace("example-geometry");
    let example: Value = serde_json::from_str(include_str!(
        "../../../examples/document-spec-v1/typography.json"
    ))
    .unwrap();
    let list = render(&dir, &example, "example.hwpx");
    let lines = lines(&list);

    for (row_text, amount_text, period_text) in [
        ("인건비", "1025000.00", "상반기"),
        ("장비비", "7250.50", "하반기"),
    ] {
        let line = lines
            .iter()
            .find(|line| line.runs.iter().any(|run| run.text == amount_text))
            .unwrap_or_else(|| panic!("the {period_text} row was not drawn: {lines:?}"));
        // The stop positions are measured from the paragraph's start, which is the row label's
        // left edge; `Budget` sets neither a margin nor an indent.
        let row = line.run(row_text);
        let amount = line.run(amount_text);
        let period = line.run(period_text);
        assert!(
            ((amount.right - row.left) - mm_to_pt(110.0)).abs() < 0.5,
            "{row_text}: the amount ends {:.2} pt from the row start, not on the 110 mm stop",
            amount.right - row.left
        );
        assert!(
            ((period.right - row.left) - mm_to_pt(150.0)).abs() < 0.5,
            "{row_text}: the period label ends {:.2} pt from the row start, not on the 150 mm stop",
            period.right - row.left
        );
        let strokes = strokes_at(&list, line.baseline);
        let leader = strokes
            .iter()
            .find(|(start, end, _)| {
                (*start - row.right).abs() < 1.0 && (*end - amount.left).abs() < 1.0
            })
            .unwrap_or_else(|| {
                panic!(
                    "{row_text}: no leader between {:.2} and {:.2} pt: {strokes:?}",
                    row.right, amount.left
                )
            });
        assert!(
            !leader.2.is_empty(),
            "{row_text}: the 110 mm stop's leader must carry a dot pattern"
        );
    }

    for amount_text in ["18.75", "3.5"] {
        let line = lines
            .iter()
            .find(|line| line.runs.iter().any(|run| run.text == amount_text))
            .unwrap_or_else(|| panic!("{amount_text} was not drawn: {lines:?}"));
        let run = line.run(amount_text);
        let point = run.left + Line::offset_of(run, '.') - line.run("합계").left;
        assert!(
            (point - mm_to_pt(30.0)).abs() < 0.5,
            "the {amount_text} decimal point sits {point:.2} pt from the cell edge, \
             not on the 30 mm stop"
        );
    }
}

#[test]
fn insert_blocks_reserves_implicit_and_sparse_tab_references() {
    let dir = workspace("reserved-ids");
    let source = dir.join("source.hwpx");
    let entry = "Contents/header.xml";
    hwpx::write_document(&hwp_convert::from_markdown("Existing"), &source).unwrap();
    let mut header = hwpx::HwpxPackage::open(&source)
        .unwrap()
        .read_entry_string(entry)
        .unwrap();
    let start = header.find("<hh:tabProperties ").unwrap();
    let end = header.find("</hh:tabProperties>").unwrap() + "</hh:tabProperties>".len();
    header.replace_range(start..end, "");
    let ops = json!([{
        "op": "insert_blocks", "address": {"at":{"section":0,"paragraph":0}},
        "position": "after", "missing_style": "create",
        "styles": {"NewTabs": {"tab_stops": [{"position_mm":30}]}},
        "blocks": [paragraph("NewTabs", vec![text("Added")])]
    }]);
    fs::write(dir.join("ops.json"), ops.to_string()).unwrap();
    for old in [0, 5] {
        let xml = header.replace("tabPrIDRef=\"0\"", &format!("tabPrIDRef=\"{old}\""));
        hwpx::patch::replace_entry(&source, entry, xml.as_bytes()).unwrap();
        let input = hwpx::read_document(&source).unwrap().document;
        assert!(input.header.tab_stops.is_empty() && input.header.tab_defs.is_empty());
        let original = usize::from(input.sections[0].paragraphs[0].para_shape.0);
        assert_eq!(input.header.para_shapes[original].tab_def_id, old);
        for ext in ["hwpx", "hwp"] {
            let file = format!("insert-{old}.{ext}");
            run(
                &dir,
                &["edit", "source.hwpx", "--ops", "ops.json", "-o", &file],
            );
            let output = read(&dir, &file);
            let original = text_paragraph(&output)["para_shape"].as_u64().unwrap();
            let old_id = para_shape(&output, original)["tab_def_id"]
                .as_u64()
                .unwrap();
            let (_, added) = style_ids(&output, "NewTabs");
            let new_id = para_shape(&output, added)["tab_def_id"].as_u64().unwrap();
            assert_eq!(old_id, u64::from(old), "{file}: existing reference moved");
            assert!(
                new_id > old_id,
                "{file}: new stops rebound existing tab id {old_id}"
            );
            let defs = &output["header"]["tab_stops"];
            assert!(
                defs[old_id as usize]["items"]
                    .as_array()
                    .is_none_or(Vec::is_empty)
            );
            assert_eq!(defs[new_id as usize]["items"][0]["pos"], mm_to_hwp(30.0));
        }
    }
}

#[test]
fn inherited_stop_lists_share_one_native_definition() {
    let dir = workspace("shared-stops");
    // More than a native list's capacity if every inheritor copied the base.
    let stops: Vec<_> = (1..=1024)
        .map(|i| json!({"position_mm":f64::from(i)/4.0}))
        .collect();
    let mut styles = json!({"Root": {"tab_stops": stops}});
    for i in 0..64 {
        styles[format!("Child{i}")] = json!({"based_on":"Root","bold":true});
    }
    let spec = spec_with(styles, vec![paragraph("Child0", vec![text("Probe")])]);
    for file in ["shared.hwpx", "shared.hwp"] {
        let doc = compose(&dir, &spec, file);
        let (_, root) = style_ids(&doc, "Root");
        let expected = &para_shape(&doc, root)["tab_def_id"];
        for i in 0..64 {
            let (_, shape) = style_ids(&doc, &format!("Child{i}"));
            assert_eq!(
                &para_shape(&doc, shape)["tab_def_id"],
                expected,
                "{file}: inherited list duplicated for child {i}"
            );
        }
        assert_eq!(
            doc["header"]["tab_stops"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|def| def["items"].as_array())
                .map(Vec::len)
                .sum::<usize>(),
            1024
        );
    }
}

#[test]
fn percentages_beyond_signed_integer_limits_name_the_style_or_run() {
    let dir = workspace("integer-paths");
    for field in ["char_width_percent", "letter_spacing_percent"] {
        for style in [true, false] {
            let mut spec = spec_with(
                json!({"Probe": {}}),
                vec![paragraph("Probe", vec![text("Probe")])],
            );
            let path = if style {
                spec["styles"]["Probe"][field] = json!("NUMBER");
                format!("$.styles.Probe.{field}")
            } else {
                spec["sections"][0]["blocks"][0]["runs"][0][field] = json!("NUMBER");
                format!("$.sections[0].blocks[0].runs[0].{field}")
            };
            for file in ["large.json", "large.yaml"] {
                for number in [
                    "9223372036854775808",
                    "-9223372036854775809",
                    "18446744073709551616",
                    &"9".repeat(350), // overflows even a JSON float
                    "49.5",
                ] {
                    // Preserve the exact token instead of rounding it through a JSON float.
                    fs::write(
                        dir.join(file),
                        spec.to_string().replace("\"NUMBER\"", number),
                    )
                    .unwrap();
                    let out = bin()
                        .args(["compose", file, "-o", "large.hwpx"])
                        .current_dir(&*dir)
                        .output()
                        .unwrap();
                    let error = String::from_utf8_lossy(&out.stderr);
                    assert_eq!(out.status.code(), Some(1), "{file} {number}: {error}");
                    assert!(
                        error.contains(&path),
                        "{file} {number} missing {path}: {error}"
                    );
                    assert!(!dir.join("large.hwpx").exists());
                }
            }
        }
    }
}

#[test]
fn overflowing_indent_and_tab_position_name_their_json_paths() {
    let dir = workspace("overflow-paths");
    let mut missing = Vec::new();
    for (style, field) in [
        (
            json!({"indent_first_line_mm": "VALUE"}),
            "indent_first_line_mm",
        ),
        (
            json!({"tab_stops": [{"position_mm": 12}, {"position_mm": "VALUE"}]}),
            "tab_stops[1].position_mm",
        ),
    ] {
        let spec = spec_with(
            json!({"Probe": style}),
            vec![paragraph("Probe", vec![text("Probe")])],
        );
        let expected = format!("$.styles.Probe.{field}");
        // Produce a valid JSON number outside f64 without converting it through a float.
        for token in ["1e400", "-1e400"] {
            let input = spec.to_string().replace("\"VALUE\"", token);
            fs::write(dir.join("overflow.json"), input).unwrap();
            let out = bin()
                .args(["compose", "overflow.json", "-o", "overflow.hwp"])
                .current_dir(&*dir)
                .output()
                .unwrap();
            let error = String::from_utf8_lossy(&out.stderr);
            assert_eq!(out.status.code(), Some(1), "{token}: {error}");
            assert!(!dir.join("overflow.hwp").exists());
            if !error.contains(&expected) {
                missing.push(format!("{token} missing {expected}: {error}"));
            }
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}

#[test]
fn example_reference_starts_at_the_text_edge_and_hangs_eight_mm() {
    let dir = workspace("reference-indent");
    let spec: Value = serde_json::from_str(include_str!(
        "../../../examples/document-spec-v1/typography.json"
    ))
    .unwrap();
    // Isolate the example paragraph from the title and the two budget rows.
    let mut reference = spec.clone();
    reference["sections"][0]["blocks"] = json!([spec["sections"][0]["blocks"][1]]);
    // Keep the example text and its natural wraps. A final explicit break gives
    // even a font that fits the whole text on one line a continuation to check.
    let runs = reference["sections"][0]["blocks"][0]["runs"]
        .as_array_mut()
        .unwrap();
    runs.push(json!({"type": "line_break"}));
    runs.push(text("X"));
    let drawn = lines(&render(&dir, &reference, "reference.hwpx"));
    let marker = drawn.last().expect("missing reference paragraph").run("X");
    assert!(
        (marker.left - mm_to_pt(28.0)).abs() < 0.1,
        "the continuation after the explicit break starts at {} pt, expected 28 mm",
        marker.left
    );
    for (i, line) in drawn.iter().enumerate() {
        let expected = mm_to_pt(if i == 0 { 20.0 } else { 28.0 });
        assert!(
            (line.runs[0].left - expected).abs() < 0.1,
            "line {i} starts at {} pt, expected {expected} pt",
            line.runs[0].left
        );
    }
}

fn single_cell_table() -> Value {
    json!({"type":"table","columns":[{"width_mm":40}],"rows":[{"cells":[{}]}]})
}

#[test]
fn v1_schema_requires_a_cell_in_every_authored_row() {
    let schema: Value = serde_json::from_str(include_str!(
        "../../../schemas/document-spec-v1.schema.json"
    ))
    .unwrap();
    let validator = jsonschema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .build(&schema)
        .unwrap();
    let mut spec = spec_with(json!({}), vec![single_cell_table()]);
    assert!(validator.is_valid(&spec));
    spec["sections"][0]["blocks"][0]["rows"][0]["cells"] = json!([]);
    assert!(
        !validator.is_valid(&spec),
        "the schema accepted an empty cell list"
    );
}

#[test]
fn refused_border_width_lists_every_native_choice() {
    let dir = workspace("widths");
    let mut table = single_cell_table();
    table["cell_defaults"] = json!({"borders":{"bottom":{"style":"solid","width_mm":0.11}}});
    let error = refused(&dir, &spec_with(json!({}), vec![table]), "width.hwpx");
    assert!(error.contains("$.sections[0].blocks[0].cell_defaults.borders.bottom.width_mm"));
    assert!(
        error
            .contains("0.1, 0.12, 0.15, 0.2, 0.25, 0.3, 0.4, 0.5, 0.6, 0.7, 1, 1.5, 2, 3, 4, 5 mm"),
        "{error}"
    );
}

#[test]
fn invalid_padding_is_diagnosed_once_before_width_arithmetic() {
    let dir = workspace("negative-padding");
    for level in ["cell", "row", "table"] {
        let mut table = single_cell_table();
        let target = match level {
            "cell" => &mut table["rows"][0]["cells"][0],
            "row" => &mut table["rows"][0]["cell_defaults"],
            _ => &mut table["cell_defaults"],
        };
        target["padding_mm"] = json!([-1, 2, 0, 0]);
        let error = refused(&dir, &spec_with(json!({}), vec![table]), "padding.hwpx");
        assert!(error.contains("padding_mm[0]"), "{level}: {error}");
        assert_eq!(
            error.matches("invalid_dimension").count(),
            1,
            "{level}: {error}"
        );
    }
}
