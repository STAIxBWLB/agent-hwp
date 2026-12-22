//! An omitted HWPX tab table still reserves the ids its paragraph shapes use (#896).

#[path = "common/temp_path.rs"]
mod temp_path;

use hwp_model::{Document, TabDef, TabItem};
use temp_path::TempPath;

fn unconfigured(id: u16) -> Document {
    let mut doc = hwp_convert::from_markdown("Default");
    doc.meta.source_format = "hwpx".into();
    doc.header.tab_defs.clear();
    doc.header.tab_stops.clear();
    let shape = doc.sections[0].paragraphs[0].para_shape;
    doc.header.para_shapes[usize::from(shape.0)].tab_def_id = id;
    doc
}

fn resolved(doc: &Document, section: usize) -> &TabDef {
    let p = &doc.sections[section].paragraphs[0];
    let shape = &doc.header.para_shapes[usize::from(p.para_shape.0)];
    &doc.header.tab_stops[usize::from(shape.tab_def_id)]
}

#[test]
fn merging_custom_tabs_cannot_rebind_an_unconfigured_paragraph() {
    let dir = TempPath::new("ahwp-tabs", "omitted");
    std::fs::create_dir(&dir).unwrap();
    let mut custom = unconfigured(0);
    let stop = TabDef {
        attr: 0,
        items: vec![TabItem {
            pos: 30_000,
            kind: 1,
            fill: 2,
        }],
    };
    custom.header.tab_stops.push(stop.clone());
    for (index, (first, second, default_section)) in [
        (unconfigured(0), custom.clone(), 0),
        (unconfigured(5), custom.clone(), 0),
        (custom, unconfigured(0), 1),
    ]
    .into_iter()
    .enumerate()
    {
        let doc = hwp_convert::document_merge::merge_documents(&[first, second])
            .unwrap()
            .document;
        let xml = dir.join(format!("case-{index}.hwpx"));
        let bin = dir.join(format!("case-{index}.hwp"));
        hwpx::write_document(&doc, &xml).unwrap();
        hwp5::write_document(&doc, &bin, &Default::default()).unwrap();
        let x = hwpx::read_document(&xml).unwrap().document;
        let b = hwp5::read_document(&bin).unwrap().document;
        let empty = TabDef::default();
        assert_eq!(
            (resolved(&x, default_section), resolved(&b, default_section)),
            (&empty, &empty),
            "case {index}: the unconfigured paragraph acquired a custom stop (HWPX, HWP5)"
        );
        assert_eq!(
            (
                resolved(&x, 1 - default_section),
                resolved(&b, 1 - default_section)
            ),
            (&stop, &stop),
            "case {index}: preserve the custom paragraph's own stop"
        );
    }
}
