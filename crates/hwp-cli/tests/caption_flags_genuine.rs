//! The caption flag check (#830) must stay silent on genuine HWP 5.0 files (#842).

use std::path::{Path, PathBuf};

#[path = "common/fixture_skip.rs"]
mod fixture_skip;

use hwp_model::{Control, Paragraph};

fn captions(paragraphs: &[Paragraph]) -> usize {
    paragraphs
        .iter()
        .flat_map(|paragraph| &paragraph.controls)
        .map(|control| match control {
            Control::Table(table) => {
                usize::from(table.caption.is_some())
                    + table
                        .cells
                        .iter()
                        .map(|cell| captions(&cell.paragraphs))
                        .sum::<usize>()
            }
            Control::Picture(picture) => usize::from(picture.caption.is_some()),
            Control::Generic(generic) => {
                usize::from(generic.caption.is_some())
                    + generic
                        .paragraph_lists
                        .iter()
                        .map(|list| captions(&list.paragraphs))
                        .sum::<usize>()
            }
            _ => 0,
        })
        .sum()
}

#[test]
fn genuine_hwp5_fixtures_have_no_caption_flag_error() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hwp5");
    // An absent directory has no files to check; the guard below records that skip.
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "hwp"))
        .collect();
    files.sort();

    let mut captioned_objects = 0;
    for path in &files {
        let document = hwp5::read_document(path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
            .document;
        let errors = hwp5::structure_check::caption_flag_errors(&document);
        assert!(errors.is_empty(), "{}: {errors:?}", path.display());
        captioned_objects += document
            .sections
            .iter()
            .map(|section| captions(&section.paragraphs))
            .sum::<usize>();
    }
    // Holds a captioned picture, table and equation, so the check had something to look at.
    if fixture_skip::fixture_missing(&dir.join("600-crossref.hwp")) {
        return;
    }
    assert!(captioned_objects > 0, "no captioned object was checked");
}
