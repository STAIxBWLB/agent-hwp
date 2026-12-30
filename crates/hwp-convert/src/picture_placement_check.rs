//! The value check for a floating picture's placement in JSON IR (rule B20, #633).
//!
//! Every wrap, relation and alignment in a floating picture's `placement` must be written as
//! given, reported as a loss, or refused here. The writers handle the first two; this check
//! refuses the values no reader produces, so they never reach a writer that would mask them.
//! `new` runs it before writing either format. `from_json` does not, so commands that only
//! read JSON IR (`cat`, `render`, ...) still load it, as on main:
//! - relations and alignments outside [`hwp_model::control::picture_relations_named`];
//! - `Hwp5Code(n)` unless it is a code kept as read: n is 4-7, the picture still has its native
//!   HWP records (`extras`) and bits 21-23 of its own `common_data` word are n.
//!
//! Inline pictures (`treat_as_char`) are skipped: no writer reads their placement. Tables and
//! charts are not checked; they behave as on main.

use hwp_model::{Control, Document, Paragraph, Picture, TextWrap};

/// Checks every picture in the document: body, table cells, captions, text boxes, headers,
/// footers and notes. The error names the cause and a next step, never document text.
pub fn check_document(doc: &Document) -> Result<(), String> {
    for section in &doc.sections {
        check_paragraphs(&section.paragraphs)?;
    }
    Ok(())
}

fn check_paragraphs(paragraphs: &[Paragraph]) -> Result<(), String> {
    for control in paragraphs.iter().flat_map(|p| &p.controls) {
        match control {
            Control::Picture(p) => {
                check_picture(p)?;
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

fn check_picture(picture: &Picture) -> Result<(), String> {
    let Some(placement) = &picture.placement else {
        return Ok(());
    };
    if placement.picture_settings.is_some()
        && (picture.treat_as_char || !placement.supports_picture_settings())
    {
        return Err("JSON IR의 picture_settings는 문단 기준(vert_rel_to 2, horz_rel_to 3)의 SQUARE·TOP_AND_BOTTOM 부유 그림과 종이(0, 0)·쪽(1, 1) 기준의 BEHIND_TEXT·IN_FRONT_OF_TEXT 부유 그림에만 쓸 수 있습니다. 해결: 그 그림의 placement에서 picture_settings를 지우세요".to_string());
    }
    if picture.treat_as_char {
        return Ok(());
    }
    if !hwp_model::control::picture_relations_named(placement) {
        return Err(format!(
            "JSON IR의 떠 있는 그림 위치 기준 또는 정렬 값을 쓸 수 없습니다 (vert_rel_to {}, horz_rel_to {}, vert_align {}, horz_align {}). \
             해결: vert_rel_to는 0-2(PAPER, PAGE, PARA), horz_rel_to는 0-3(PAPER, PAGE, COLUMN, PARA), \
             vert_align과 horz_align은 0-2(TOP/LEFT, CENTER, BOTTOM/RIGHT)로 고치거나 placement를 지우세요",
            placement.vert_rel_to,
            placement.horz_rel_to,
            placement.vert_align,
            placement.horz_align
        ));
    }
    if let TextWrap::Hwp5Code(code) = placement.text_wrap {
        let stored = picture
            .common_data
            .get(..4)
            .map(|b| (u32::from_le_bytes([b[0], b[1], b[2], b[3]]) >> 21) & 0x7);
        let kept_as_read = (4..=7).contains(&code)
            && !picture.extras.is_empty()
            && stored == Some(u32::from(code));
        if !kept_as_read {
            return Err(format!(
                "JSON IR의 떠 있는 그림 배치 방식 {{\"Hwp5Code\": {code}}}를 쓸 수 없습니다. \
                 Hwp5Code는 .hwp에서 읽은 그림(extras가 있는 그림)의 원래 코드 4-7만 유지합니다. \
                 해결: \"text_wrap\"을 \"Square\", \"TopAndBottom\", \"BehindText\", \"InFrontOfText\", \"Tight\", \"Through\" 중 하나로 바꾸세요"
            ));
        }
    }
    Ok(())
}
