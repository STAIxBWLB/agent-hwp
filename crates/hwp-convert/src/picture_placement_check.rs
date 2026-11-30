//! The read-time check for a floating picture's placement in JSON IR (rule B20, #633).
//!
//! Every wrap, relation and alignment in a floating picture's `placement` must be written as
//! given, reported as a loss, or refused here. The writers handle the first two; this check
//! refuses the values no reader produces, so they never reach a writer that would mask them:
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
    if picture.treat_as_char {
        return Ok(());
    }
    let Some(placement) = &picture.placement else {
        return Ok(());
    };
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

/// The `.hwp`-only check (rule B20, #633). A container read from `.hwp` (a header, footer,
/// footnote or endnote, or any other control kept as records) keeps its original records (`raw_children`), and the HWP5 writer
/// emits those records unchanged, so a picture placement edited inside one cannot reach the
/// file. A picture at any depth inside such a container, tables within it included, is
/// refused when its `placement` is `Some` and differs from what the HWP5 reader derives from
/// its own `common_data` (or the reader derives none: a new picture the records do not hold).
/// A missing `placement` means "use the raw word" and is never refused, so JSON exported by
/// earlier versions publishes as on main. Only wrap, relations and alignment are compared;
/// offsets and size live on the picture.
pub fn check_document_for_hwp(doc: &Document) -> Result<(), String> {
    for section in &doc.sections {
        check_raw_paragraphs(&section.paragraphs, false)?;
    }
    Ok(())
}

fn check_raw_paragraphs(paragraphs: &[Paragraph], in_raw: bool) -> Result<(), String> {
    for control in paragraphs.iter().flat_map(|p| &p.controls) {
        match control {
            Control::Picture(p) => {
                if in_raw {
                    check_raw_picture(p)?;
                }
                if let Some(caption) = &p.caption {
                    check_raw_paragraphs(&caption.paragraphs, in_raw)?;
                }
            }
            Control::Table(t) => {
                for cell in &t.cells {
                    check_raw_paragraphs(&cell.paragraphs, in_raw)?;
                }
                if let Some(caption) = &t.caption {
                    check_raw_paragraphs(&caption.paragraphs, in_raw)?;
                }
            }
            Control::Generic(g) => {
                let in_raw = in_raw || !g.raw_children.is_empty();
                for list in &g.paragraph_lists {
                    check_raw_paragraphs(&list.paragraphs, in_raw)?;
                }
                if let Some(caption) = &g.caption {
                    check_raw_paragraphs(&caption.paragraphs, in_raw)?;
                }
            }
            Control::SectionDef(_) => {}
        }
    }
    Ok(())
}

fn check_raw_picture(picture: &Picture) -> Result<(), String> {
    // No writer reads an inline picture's placement.
    if picture.treat_as_char {
        return Ok(());
    }
    let Some(placement) = &picture.placement else {
        return Ok(());
    };
    let key = |p: &hwp_model::GsoPlacement| {
        (
            p.vert_rel_to,
            p.horz_rel_to,
            p.vert_align,
            p.horz_align,
            p.text_wrap,
        )
    };
    let stored = hwp_model::control::picture_placement_from_common_data(&picture.common_data);
    if stored.as_ref().map(key) == Some(key(placement)) {
        return Ok(());
    }
    Err(
        ".hwp 출력은 .hwp에서 읽은 머리말, 꼬리말, 각주, 미주의 원래 레코드를 그대로 쓰므로, \
         그 안에 있는 그림의 바뀐 배치(placement)를 저장할 수 없습니다. \
         해결: 그 그림의 placement를 원래 값으로 되돌리거나, 같은 JSON을 .hwpx로 출력하세요"
            .to_string(),
    )
}
