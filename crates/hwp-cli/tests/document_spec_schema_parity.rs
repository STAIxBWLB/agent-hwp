//! Derive the scalar matrix from the wire contract so new style and run fields join it.
use hwp_cli::document_spec::{SpecInputFormat, parse_spec};
use serde_json::{Value, json};

#[test]
fn styles_and_runs_match_the_schema_for_null_and_integer_inputs() {
    let schema: Value = serde_json::from_str(include_str!(
        "../../../schemas/document-spec-v1.schema.json"
    ))
    .unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let defs = &schema["$defs"];
    let mut cases = vec![(&defs["style"], json!({}), "$.styles.Body")];
    for variant in defs["run"]["oneOf"].as_array().unwrap() {
        let run = variant["$ref"]
            .as_str()
            .map_or(variant, |r| schema.pointer(&r[1..]).unwrap());
        let mut seed = json!({"type":run["properties"]["type"]["const"]});
        for required in run["required"].as_array().unwrap() {
            let key = required.as_str().unwrap();
            if key != "type" {
                seed[key] = if key == "width_mm" {
                    json!(15)
                } else if key == "url" {
                    json!("https://example.org")
                } else {
                    json!("x")
                };
            }
        }
        cases.push((run, seed, "$.sections[0].blocks[0].runs[0]"));
    }
    let mut discrepancies = vec![];
    for (definition, seed, prefix) in cases {
        for (field, property) in definition["properties"].as_object().unwrap() {
            let rule = property["$ref"]
                .as_str()
                .map_or(property, |r| schema.pointer(&r[1..]).unwrap());
            let mut probes = vec![Value::Null];
            if rule["type"] == "integer" {
                let minimum = rule["minimum"].as_f64().unwrap_or(0.);
                probes.extend([json!(minimum), json!(minimum + 0.5)]);
            }
            for probe in probes {
                let mut spec = json!({"version":"1.0","styles":{"Body":{}},"sections":[{"blocks":[{"type":"paragraph","runs":[{"type":"text","text":"x"}]}]}]});
                let node = if prefix == "$.styles.Body" {
                    &mut spec["styles"]["Body"]
                } else {
                    &mut spec["sections"][0]["blocks"][0]["runs"][0]
                };
                *node = seed.clone();
                assert!(validator.is_valid(&spec), "invalid seed: {spec}");
                if prefix == "$.styles.Body" {
                    spec["styles"]["Body"][field] = probe.clone();
                } else {
                    spec["sections"][0]["blocks"][0]["runs"][0][field] = probe.clone();
                }
                let expected = validator.is_valid(&spec);
                for (format, input) in [
                    (SpecInputFormat::Json, spec.to_string()),
                    (SpecInputFormat::Yaml, serde_yaml::to_string(&spec).unwrap()),
                ] {
                    let result = parse_spec(&input, format);
                    let path = format!("{prefix}.{field}");
                    let actual = result.err().map(|e| e.issues()[0].path.clone());
                    if actual != (!expected).then_some(path.clone()) {
                        discrepancies.push(format!("{format:?} {path}={probe}: schema accepts={expected}, parser error path={actual:?}"));
                    }
                }
            }
        }
    }
    assert!(discrepancies.is_empty(), "{}", discrepancies.join("\n"));
}

#[test]
fn nested_document_normalizes_only_v1_integers_and_preserves_nullable_color() {
    use hwp_cli::document_spec_v2::parse_spec_v2;
    let mut spec = json!({"version":"2.0","document":{"version":"1.0","sections":[{"page_number":{"position":"top_left","start":4.0},"blocks":[{"type":"chart","width_mm":60,"height_mm":40,"data":{"kind":"bar","series":[{"name":"A","values":[1.5],"color":null}]}}]}]}});
    for format in [SpecInputFormat::Json, SpecInputFormat::Yaml] {
        let parsed = parse_spec_v2(&spec.to_string(), format);
        assert!(parsed.is_ok(), "{format:?}: {parsed:?}");
        let out = serde_json::to_value(parsed.unwrap()).unwrap();
        let section = &out["document"]["sections"][0];
        assert_eq!(section["page_number"]["start"], 4);
        assert_eq!(section["blocks"][0]["data"]["series"][0]["values"][0], 1.5);
    }
    for bad in [Value::Null, json!(2.5), json!(4294967296.0)] {
        spec["document"]["sections"][0]["page_number"]["start"] = bad;
        for format in [SpecInputFormat::Json, SpecInputFormat::Yaml] {
            let error = parse_spec_v2(&spec.to_string(), format).unwrap_err();
            assert_eq!(
                error.issues()[0].path,
                "$.document.sections[0].page_number.start"
            );
        }
    }
}

#[test]
fn duplicate_keys_still_fail_before_normalization() {
    let input =
        r#"{"version":"1.0","styles":{"a":{"bold":true,"bold":false}},"sections":[{"blocks":[]}]}"#;
    for format in [SpecInputFormat::Json, SpecInputFormat::Yaml] {
        assert!(parse_spec(input, format).is_err());
    }
}

#[test]
fn decimal_tokens_must_be_mathematically_integral_before_rounding() {
    for (format, template) in [
        (
            SpecInputFormat::Json,
            r#"{"version":"1.0","styles":{"Body":{"line_height_percent":HEIGHT}},"sections":[{"page_number":{"position":"top_left","start":START},"blocks":[]}]}"#,
        ),
        (
            SpecInputFormat::Yaml,
            "version: '1.0'\nstyles:\n  Body:\n    line_height_percent: HEIGHT\nsections:\n  - page_number: {position: top_left, start: START}\n    blocks: []\n",
        ),
    ] {
        for (height, start, path) in [
            (
                "50.000000000000001",
                "1",
                "$.styles.Body.line_height_percent",
            ),
            (
                "50",
                "4294967295.0000001",
                "$.sections[0].page_number.start",
            ),
            (
                "4.999999999999999999e1",
                "1",
                "$.styles.Body.line_height_percent",
            ),
            (
                "5.0000000000000001e1",
                "1",
                "$.styles.Body.line_height_percent",
            ),
        ] {
            let input = template.replace("HEIGHT", height).replace("START", start);
            let result = parse_spec(&input, format);
            assert!(result.is_err(), "{format:?} rounded {height} or {start}");
            assert_eq!(result.unwrap_err().issues()[0].path, path);
        }
        let good = template
            .replace("HEIGHT", "500000000000000000000000000e-25")
            .replace("START", "4294967295.00000000");
        let parsed = parse_spec(&good, format).unwrap();
        assert_eq!(parsed.styles["Body"].line_height_percent, Some(50));
    }
}

#[test]
fn forbidden_null_explains_how_to_correct_the_field() {
    let input = r#"{"version":"1.0","styles":{"Body":{"bold":null}},"sections":[{"blocks":[]}]}"#;
    for format in [SpecInputFormat::Json, SpecInputFormat::Yaml] {
        let issue = parse_spec(input, format).unwrap_err().issues().remove(0);
        assert_eq!(issue.path, "$.styles.Body.bold");
        assert!(
            issue.message.contains("omit") && issue.message.contains("declared type"),
            "{}",
            issue.message
        );
    }
}

/// A location index is an integer as JSON Schema counts them: `0.0` and `1e0` are whole. Anything
/// else is refused at the field, also behind a YAML tag.
#[test]
fn location_indices_take_whole_numbers_in_any_notation() {
    use hwp_cli::document_spec_v2::parse_spec_v2;
    let body = r#"{"section":SECTION,"paragraph":PARAGRAPH}"#;
    let cell = r#"{"section":SECTION,"cell":{"table":"t","row":ROW,"column":COLUMN,"paragraph":PARAGRAPH}}"#;
    let header = r#"{"section":SECTION,"header":{"paragraph":PARAGRAPH}}"#;
    let footer = r#"{"section":SECTION,"footer":{"paragraph":PARAGRAPH}}"#;
    let build = |location: &str, fields: &[(&str, &str)], at: &str, value: &str| {
        let mut location = location.to_string();
        for (name, _) in fields {
            location = location.replace(name, if *name == at { value } else { "1" });
        }
        format!(
            r#"{{"version":"2.1","document":{{"version":"1.0","sections":[{{"blocks":[]}}]}},"visuals":[{{"id":"v","alt":"a","width_mm":9,"height_mm":9,"location":{location},"content":{{"type":"image","path":"a.png"}}}}]}}"#
        )
    };
    for (location, fields) in [
        (
            body,
            &[("SECTION", "section"), ("PARAGRAPH", "paragraph")][..],
        ),
        (
            cell,
            &[
                ("SECTION", "section"),
                ("ROW", "cell.row"),
                ("COLUMN", "cell.column"),
                ("PARAGRAPH", "cell.paragraph"),
            ],
        ),
        (
            header,
            &[("SECTION", "section"), ("PARAGRAPH", "header.paragraph")],
        ),
        (
            footer,
            &[("SECTION", "section"), ("PARAGRAPH", "footer.paragraph")],
        ),
    ] {
        for (at, field) in fields {
            for format in [SpecInputFormat::Json, SpecInputFormat::Yaml] {
                for (value, whole) in [("0.0", 0), ("1e0", 1), ("2", 2)] {
                    let spec = parse_spec_v2(&build(location, fields, at, value), format)
                        .unwrap_or_else(|error| panic!("{format:?} {field} {value}: {error}"));
                    let read = serde_json::to_value(&spec.visuals[0].location).unwrap();
                    assert_eq!(
                        read.pointer(&format!("/{}", field.replace('.', "/"))),
                        Some(&json!(whole)),
                        "{format:?} {field} {value}"
                    );
                }
                for value in [
                    "-1",
                    "0.5",
                    "0.00000000000000000001",
                    "null",
                    "\"0\"",
                    "true",
                    "[0]",
                    "{}",
                ] {
                    let error = parse_spec_v2(&build(location, fields, at, value), format)
                        .expect_err(&format!("{format:?} {field} {value}"));
                    let issue = &error.issues()[0];
                    assert_eq!(
                        (issue.code.as_str(), issue.path.as_str()),
                        (
                            "invalid_value",
                            format!("$.visuals[0].location.{field}").as_str()
                        ),
                        "{format:?} {field} {value}"
                    );
                }
            }
            let tagged = build(&format!("!at {location}"), fields, at, "0.5");
            let error = parse_spec_v2(&tagged, SpecInputFormat::Yaml).unwrap_err();
            assert_eq!(
                error.issues()[0].path,
                format!("$.visuals[0].location.{field}")
            );
        }
    }
}
