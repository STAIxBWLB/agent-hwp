//! A native chart read from disk must report omitted labels on ordinary render.
#[path = "common/temp_path.rs"]
mod temp_path;

use serde_json::{Value, json};
use std::{fs, process::Command};
use temp_path::TempPath;

#[test]
fn crowded_native_labels_warn_only_when_requested() {
    let schema: Value = serde_json::from_str(include_str!(
        "../../../schemas/render-report-v1.schema.json"
    ))
    .unwrap();
    let validator = jsonschema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .build(&schema)
        .unwrap();
    for show in [false, true] {
        let dir = TempPath::new("chart-label-fit", if show { "visible" } else { "hidden" });
        fs::create_dir_all(&*dir).unwrap();
        // Equal horizontal extents put all label centers on one vertical line.
        // Thirty-two 10 pt label boxes cannot fit in a 28 mm tall chart.
        let spec = json!({"version":"1.0","sections":[{"blocks":[{
            "type":"chart","width_mm":100,"height_mm":28,
            "data":{"kind":"bar","legend":"none","series":[{"name":"A","values":vec![50;32]}],
                    "data_labels":{"show":show,"position":"center"}}
        }]}]});
        fs::write(dir.join("chart.json"), spec.to_string()).unwrap();
        for args in [
            &["compose", "chart.json", "-o", "chart.hwpx"][..],
            &[
                "render",
                "chart.hwpx",
                "--report",
                "report.json",
                "-o",
                "chart.png",
            ],
        ] {
            let out = Command::new(env!("CARGO_BIN_EXE_ahwp"))
                .current_dir(&*dir)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        let report: Value =
            serde_json::from_slice(&fs::read(dir.join("report.json")).unwrap()).unwrap();
        let issues = report["issues"].as_array().unwrap();
        let warning = issues
            .iter()
            .find(|issue| issue["code"] == "chart_label_fit");
        assert_eq!(
            warning.is_some(),
            show,
            "chart_label_fit for show={show}: {issues:?}"
        );
        if let Some(issue) = warning {
            assert_eq!(issue["severity"], "warning");
            assert_eq!(issue["stage"], "layout");
            // Count omitted labels, not charts. At most four 10 pt labels
            // fit the 40 pt plot. The actual font can reduce that count.
            assert!(
                (28..=32).contains(&issue["count"].as_u64().unwrap()),
                "{issue}"
            );
        }
        assert!(validator.is_valid(&report), "{report}");
    }
}
