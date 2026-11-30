//! The `.hwp`-only check for picture placements inside controls kept as raw records (rule
//! B20, #633).
//!
//! A header, footer, footnote or endnote read from `.hwp` keeps its original records
//! (`GenericControl::raw_children`), and the HWP5 writer emits those records unchanged. Its
//! children in the JSON (`paragraph_lists`) are a projection the writer does not read, so a
//! picture placement edited there cannot reach the file. This check compares each such
//! picture with what the records themselves hold: the records are parsed with the HWP5 reader
//! (`hwp5::body_text::parse_generic_from_raw`), which is exactly what a `.hwp` output gives
//! back. Comparing with the picture's own `common_data` would not do: that is a second editable
//! JSON field the writer does not read here either.
//!
//! A picture whose `placement` is missing is never refused (a missing placement means "use the
//! raw word", as in JSON exported by 2.1.1). Only wrap, relations and alignment are compared;
//! offsets and size live on the picture.

use hwp_model::{Control, Document, GenericControl, GsoPlacement, Paragraph, TextWrap};

type PlacementKey = (u8, u8, u8, u8, TextWrap);

fn key(p: &GsoPlacement) -> PlacementKey {
    (
        p.vert_rel_to,
        p.horz_rel_to,
        p.vert_align,
        p.horz_align,
        p.text_wrap,
    )
}

const REFUSAL: &str = ".hwp 출력은 .hwp에서 읽은 머리말, 꼬리말, 각주, 미주의 원래 레코드를 그대로 쓰므로, \
     그 안에 있는 그림의 바뀐 배치(placement)를 저장할 수 없습니다. \
     해결: 그 그림의 placement를 원래 값으로 되돌리거나, 같은 JSON을 .hwpx로 출력하세요";

/// Refuses a document whose floating picture inside a raw-kept control has a `placement`
/// the control's records do not hold.
pub fn check_document(doc: &Document) -> Result<(), String> {
    for section in &doc.sections {
        check_paragraphs(&section.paragraphs)?;
    }
    Ok(())
}

/// Walks to the outermost raw-kept controls; everything inside one is checked against its
/// records as a whole.
fn check_paragraphs(paragraphs: &[Paragraph]) -> Result<(), String> {
    for control in paragraphs.iter().flat_map(|p| &p.controls) {
        match control {
            Control::Picture(p) => {
                if let Some(caption) = &p.caption {
                    check_paragraphs(&caption.paragraphs)?;
                }
            }
            Control::Table(t) => {
                for cell in &t.cells {
                    check_paragraphs(&cell.paragraphs)?;
                }
                if let Some(caption) = &t.caption {
                    check_paragraphs(&caption.paragraphs)?;
                }
            }
            Control::Generic(g) if !g.raw_children.is_empty() => check_raw_control(g)?,
            Control::Generic(g) => {
                for list in &g.paragraph_lists {
                    check_paragraphs(&list.paragraphs)?;
                }
                if let Some(caption) = &g.caption {
                    check_paragraphs(&caption.paragraphs)?;
                }
            }
            Control::SectionDef(_) => {}
        }
    }
    Ok(())
}

fn check_raw_control(g: &GenericControl) -> Result<(), String> {
    let written = hwp5::body_text::parse_generic_from_raw(g.ctrl_id, &g.data, &g.raw_children);
    let mut in_json = Vec::new();
    collect_generic(g, &mut in_json);
    let mut in_records = Vec::new();
    collect_generic(&written, &mut in_records);
    let edited = in_json.iter().enumerate().any(|(i, placement)| {
        placement
            .as_ref()
            .is_some_and(|p| in_records.get(i).and_then(|r| r.as_ref()).map(key) != Some(key(p)))
    });
    // A picture the JSON adds or removes shifts the pairing; with a placement on any picture
    // the records cannot be matched, so that is refused too.
    let reshaped = in_json.len() != in_records.len() && in_json.iter().any(|p| p.is_some());
    if edited || reshaped {
        return Err(REFUSAL.to_string());
    }
    Ok(())
}

/// Floating pictures' placements in document order, at any depth (tables included).
fn collect_generic(g: &GenericControl, out: &mut Vec<Option<GsoPlacement>>) {
    for list in &g.paragraph_lists {
        collect(&list.paragraphs, out);
    }
    if let Some(caption) = &g.caption {
        collect(&caption.paragraphs, out);
    }
}

fn collect(paragraphs: &[Paragraph], out: &mut Vec<Option<GsoPlacement>>) {
    for control in paragraphs.iter().flat_map(|p| &p.controls) {
        match control {
            Control::Picture(p) => {
                if !p.treat_as_char {
                    out.push(p.placement.clone());
                }
                if let Some(caption) = &p.caption {
                    collect(&caption.paragraphs, out);
                }
            }
            Control::Table(t) => {
                for cell in &t.cells {
                    collect(&cell.paragraphs, out);
                }
                if let Some(caption) = &t.caption {
                    collect(&caption.paragraphs, out);
                }
            }
            Control::Generic(g) => collect_generic(g, out),
            Control::SectionDef(_) => {}
        }
    }
}
