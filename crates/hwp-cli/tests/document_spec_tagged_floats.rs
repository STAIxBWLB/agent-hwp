//! A YAML tag does not change how DocumentSpec v1 reads an integer field (#942).
//! serde_yaml resolves the core tags (`!!float`, `!!map`) itself and keeps a local tag
//! (`!pct`) as `Value::Tagged`; both spellings are covered.
use hwp_cli::document_spec::{ComposeError, DocumentSpec, SpecInputFormat, parse_spec};
use hwp_cli::document_spec_v2::parse_spec_v2;

const SPEC: &str = "version: '1.0'
styles:
  Body: {line_height_percent: 60}
lists:
  L: {kind: ordered, levels: [{marker: '{n}.', start: 3}]}
sections:
  - blocks: []
";

fn parse(from: &str, to: &str) -> Result<DocumentSpec, ComposeError> {
    let input = SPEC.replace(from, to);
    assert_ne!(input, SPEC, "{from} is not in the template");
    parse_spec(&input, SpecInputFormat::Yaml)
}

fn assert_height(to: &str) {
    let parsed = parse("{line_height_percent: 60}", to);
    let spec = parsed.unwrap_or_else(|e| panic!("{to} was refused: {:?}", e.issues()));
    assert_eq!(spec.styles["Body"].line_height_percent, Some(50), "{to}");
}

#[test]
fn core_tagged_integral_floats_are_accepted() {
    assert_height("{line_height_percent: !!float 50.0}");
    assert_height("!!map {line_height_percent: !!float 50.0}");
}

#[test]
fn local_tagged_integral_float_is_accepted() {
    assert_height("{line_height_percent: !pct 50.0}");
}

#[test]
fn integral_float_inside_a_tagged_mapping_is_accepted() {
    assert_height("!style {line_height_percent: 50.0}");
    assert_height("!style {line_height_percent: !pct 50.0}");
}

#[test]
fn integral_float_inside_a_tagged_sequence_is_accepted() {
    for levels in [
        "!levels [{marker: '{n}.', start: 4.0}]",
        "!levels [!level {marker: '{n}.', start: !n 4.0}]",
    ] {
        let parsed = parse("[{marker: '{n}.', start: 3}]", levels);
        let spec = parsed.unwrap_or_else(|e| panic!("{levels} was refused: {:?}", e.issues()));
        let spec = serde_json::to_value(spec).unwrap();
        assert_eq!(spec["lists"]["L"]["levels"][0]["start"], 4, "{levels}");
    }
}

/// Blocks and runs are internally tagged enums, which serde refuses to read from
/// `Value::Tagged` even when they hold no float.
#[test]
fn integral_float_inside_a_tagged_block_run_or_cell_is_accepted() {
    let blocks = |block: &str, run: &str, percent: &str| {
        format!(
            "blocks:
      - {block}{{type: paragraph, runs: [{run}{{type: text, text: a, char_width_percent: {percent}}}]}}
      - {block}{{type: table, columns: [{{width_mm: 40}}], rows: [{{cells: [{{blocks: [{block}{{type: paragraph, runs: [{run}{{type: text, text: b, char_width_percent: {percent}}}]}}]}}]}}]}}"
        )
    };
    let plain = parse("blocks: []", &blocks("", "", "95")).expect("untagged blocks");
    let plain = serde_json::to_value(plain).unwrap();
    let wrong: Vec<_> = [
        ("!b ", "", "95.0"),
        ("", "!r ", "95.0"),
        ("!b ", "!r ", "!pct 95.0"),
        ("!b ", "!r ", "95"),
    ]
    .into_iter()
    .filter_map(
        |(block, run, percent)| match parse("blocks: []", &blocks(block, run, percent)) {
            Ok(spec) if serde_json::to_value(&spec).unwrap() == plain => None,
            other => Some((block, run, percent, other.err())),
        },
    )
    .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn integral_float_inside_a_tagged_v2_document_is_accepted() {
    let body = SPEC.replace("60", "50.0").replace('\n', "\n  ");
    for (root, tag) in [("", ""), ("", " !body"), ("--- !spec\n", " !body")] {
        let input = format!(
            "{root}version: '2.0'\ndocument:{tag}\n  {}\n",
            body.trim_end()
        );
        let parsed = parse_spec_v2(&input, SpecInputFormat::Yaml);
        let spec =
            parsed.unwrap_or_else(|e| panic!("{root:?} {tag:?} was refused: {:?}", e.issues()));
        let spec = serde_json::to_value(spec).unwrap();
        assert_eq!(
            spec["document"]["styles"]["Body"]["line_height_percent"], 50,
            "{tag:?}"
        );
    }
}

#[test]
fn tagged_fraction_and_null_are_refused_at_their_path() {
    for value in [
        "!!float 50.5",
        "!pct 50.5",
        "!pct 50.000000000000001",
        "!pct null",
        "!!null null",
    ] {
        for body in [
            format!("{{line_height_percent: {value}}}"),
            format!("!style {{line_height_percent: {value}}}"),
        ] {
            let error = parse("{line_height_percent: 60}", &body).expect_err(&body);
            assert_eq!(
                error.issues()[0].path,
                "$.styles.Body.line_height_percent",
                "{body}"
            );
        }
    }
}
