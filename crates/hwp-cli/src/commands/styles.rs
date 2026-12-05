//! `hwp styles` — named-style listing with resolved attributes and the paragraphs that use each.

use std::path::Path;

use hwp_cli::cli::StylesFormat;
use hwp_cli::i18n::{Lang, ReportLabel as Label};
use hwp_cli::styles_report::{list, styles_json};
use hwp_cli::terminal_output::OutputPolicy;

use crate::commands::cat::load_document;

pub fn run(file: &Path, format: StylesFormat, output: &OutputPolicy) -> anyhow::Result<()> {
    let doc = load_document(file)?;
    let styles = list(&doc)?;
    match format {
        StylesFormat::Text => {
            let rows = styles
                .into_iter()
                .map(|style| {
                    let kind = match (output.language(), style.kind) {
                        (Lang::En, Some(hwp_convert::StyleKind::Paragraph)) => "Paragraph",
                        (Lang::En, Some(hwp_convert::StyleKind::Character)) => "Character",
                        (Lang::Ko, Some(hwp_convert::StyleKind::Paragraph)) => "문단",
                        (Lang::Ko, Some(hwp_convert::StyleKind::Character)) => "글자",
                        (_, None) => "?",
                    };
                    let size = style.attrs.char.as_ref().map_or_else(
                        || "-".to_owned(),
                        |character| format!("{} pt", character.size_pt),
                    );
                    [
                        style.id.to_string(),
                        style.name,
                        style.english_name,
                        kind.to_owned(),
                        size,
                        style.used_by.len().to_string(),
                    ]
                })
                .collect();
            output.report_table(
                Label::Styles,
                [
                    Label::Id,
                    Label::Name,
                    Label::EnglishName,
                    Label::Kind,
                    Label::Size,
                    Label::Uses,
                ],
                1,
                rows,
            )?;
        }
        StylesFormat::Json => println!("{}", serde_json::to_string_pretty(&styles_json(&styles))?),
    }
    Ok(())
}
