//! Lists the document bookmarks.

use std::path::Path;

use hwp_cli::i18n::ReportLabel as Label;
use hwp_cli::terminal_output::OutputPolicy;

use crate::commands::cat::load_document;

pub fn run(file: &Path, as_json: bool, output: &OutputPolicy) -> anyhow::Result<()> {
    let doc = load_document(file)?;
    let bookmarks = hwp_convert::list_bookmarks(&doc);

    if as_json {
        let arr: Vec<_> = bookmarks
            .iter()
            .map(|b| serde_json::json!({ "name": b.name }))
            .collect();
        println!("{}", serde_json::to_string_pretty(&arr)?);
        return Ok(());
    }

    let rows = bookmarks
        .into_iter()
        .enumerate()
        .map(|(id, bookmark)| [id.to_string(), bookmark.name])
        .collect();
    output.report_table(Label::Bookmarks, [Label::Id, Label::Name], 1, rows)?;
    Ok(())
}
