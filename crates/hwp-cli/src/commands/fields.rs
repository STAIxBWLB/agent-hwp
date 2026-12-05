//! Lists native fields, their kinds, values and instructions.

use std::path::Path;

use hwp_cli::i18n::{Lang, ReportLabel as Label};
use hwp_cli::terminal_output::OutputPolicy;

use crate::commands::cat::load_document;

pub fn run(file: &Path, as_json: bool, output: &OutputPolicy) -> anyhow::Result<()> {
    let doc = load_document(file)?;
    let fields = hwp_convert::list_fields(&doc);

    if as_json {
        let arr: Vec<_> = fields
            .iter()
            .map(|f| {
                serde_json::json!({
                    "kind": f.kind,
                    "ctrl_id": f.ctrl_id,
                    "name": f.name,
                    "command": f.command,
                    "value": f.value,
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&arr)?);
        return Ok(());
    }

    let rows = fields
        .into_iter()
        .enumerate()
        .map(|(id, field)| {
            let kind = if output.language() == Lang::Ko {
                field.kind
            } else {
                match field.ctrl_id.as_str() {
                    "%clk" => "Placeholder",
                    "%fmu" => "Formula",
                    "%hlk" => "Hyperlink",
                    "%mmg" => "Mail merge",
                    "%dte" => "Date",
                    "%ddt" => "Document date",
                    "%xrf" => "Cross-reference",
                    "%bmk" => "Bookmark",
                    "%pat" => "File path",
                    "%smr" => "Document summary",
                    "%usr" => "User information",
                    "%cpr" => "Privacy",
                    "%toc" => "Table of contents",
                    "%unk" => "Unknown",
                    _ => "Field",
                }
                .to_owned()
            };
            [
                id.to_string(),
                field.ctrl_id,
                kind,
                field.name.unwrap_or_else(|| "-".to_owned()),
                field.command.unwrap_or_default(),
                field.value,
            ]
        })
        .collect();
    output.report_table(
        Label::Fields,
        [
            Label::Id,
            Label::Control,
            Label::Kind,
            Label::Name,
            Label::Instruction,
            Label::Value,
        ],
        5,
        rows,
    )?;
    Ok(())
}
