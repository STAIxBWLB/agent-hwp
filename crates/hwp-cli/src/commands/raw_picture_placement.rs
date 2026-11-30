//! The `.hwp` check for floating picture placements in JSON IR (rule B20, #633).
//!
//! `new` runs it before writing `.hwp`. For every floating picture with `placement: Some` it
//! works out the header `.hwp` will hold for that picture, then applies one rule: the header
//! must read back as that placement. Where the header comes from depends on the picture:
//!
//! - **Inside a control kept as raw records** (`GenericControl::raw_children`: a header,
//!   footer, footnote, endnote, shape, text box or other object read from `.hwp`): the writer
//!   emits those records unchanged and does not read the JSON children. The records are parsed
//!   the way `.hwp` writes them, read by the normal HWP5 reader (`hwp5::body_text::read_raw_control`, which may return a Picture or Table) and the pictures are
//!   compared by position: a picture with a `placement` is refused when its position holds no
//!   matching picture, which a placement edit or an added, removed or reordered picture can
//!   cause; pictures without a placement never are (added ones are not written, as on main).
//!   The picture's JSON `common_data` is not consulted, since the writer
//!   does not read it there.
//! - **Native, outside one** (`extras` non-empty): the writer emits the stored header with the
//!   offsets patched and the placement applied (`hwp_model::control::hwp5_picture_header`, the
//!   function the writer calls). A header that is empty, shorter than its fixed part or marked
//!   inline reads back with no placement and is refused. TIGHT/THROUGH reach the writer, which
//!   stores SQUARE and reports it. An edit must not make a header that is not ahwp's default
//!   identical to it, which would hide its wrap code from a later conversion.
//! - **Synthesized** (`extras` empty, outside a raw container): the writer builds the whole
//!   header from the placement, so nothing is refused here.
//!
//! A picture whose `placement` is missing is never refused: a missing placement means "use the
//! raw word", as in JSON exported by 2.1.1. Only wrap, relations and alignment are compared;
//! offsets and size live on the picture.

use hwp_model::{Control, Document, GenericControl, GsoPlacement, Paragraph, Picture, TextWrap};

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

/// What `.hwp` keeps of a placement: TIGHT/THROUGH are stored as SQUARE (and reported).
fn written_key(p: &GsoPlacement) -> PlacementKey {
    let wrap = match p.text_wrap {
        TextWrap::Tight | TextWrap::Through => TextWrap::Square,
        other => other,
    };
    (
        p.vert_rel_to,
        p.horz_rel_to,
        p.vert_align,
        p.horz_align,
        wrap,
    )
}

/// The note-like containers `.hwpx` output keeps a picture edit in (tested).
const NOTE_LIKE: [[u8; 4]; 4] = [*b"head", *b"foot", *b"fn  ", *b"en  "];

const RAW_NOTE_REFUSAL: &str = ".hwp 출력은 .hwp에서 읽은 머리말, 꼬리말, 각주, 미주의 원래 레코드를 그대로 쓰므로, \
     그 안에서 바뀐 그림 배치(placement)나 그림의 추가, 삭제, 순서 변경을 저장할 수 없습니다. \
     해결: 그 개체에서 추가, 삭제, 순서 변경한 그림을 되돌리고 그림의 placement를 원래 값으로 되돌리세요";

const RAW_OBJECT_REFUSAL: &str = ".hwp 출력은 .hwp에서 읽은 도형, 글상자 등 개체의 원래 레코드를 그대로 쓰므로, \
     그 안에서 바뀐 그림 배치(placement)나 그림의 추가, 삭제, 순서 변경을 저장할 수 없습니다. \
     해결: 그 개체에서 추가, 삭제, 순서 변경한 그림을 되돌리고 그림의 placement를 원래 값으로 되돌리세요";

const NO_HEADER_REFUSAL: &str = "JSON IR의 떠 있는 그림을 .hwp에 그 배치(placement)로 쓸 수 없습니다: \
     그림의 원래 개체 공통 헤더(common_data)가 글자처럼 취급한 그림의 것이거나, 비어 있거나 배치를 담기에 짧습니다. \
     해결: 그 그림의 treat_as_char, common_data, placement를 원래 값으로 되돌리세요";

/// Adds the `.hwpx` next step to a refusal, but only when `.hwpx` output keeps this picture's
/// wrap: an `{"Hwp5Code": n}` wrap is refused there too (`text_wrap_unrepresentable`), so it
/// gets the restore step alone. Used by the note and no-header refusals only.
fn with_hwpx_step(refusal: &str, wrap: TextWrap) -> String {
    match wrap {
        TextWrap::Hwp5Code(_) => refusal.to_string(),
        _ => format!("{refusal}. 또는 같은 JSON을 .hwpx로 출력하세요"),
    }
}

const DEFAULT_HEADER_REFUSAL: &str = "JSON IR의 떠 있는 그림 배치(placement) 편집이 그림의 개체 공통 헤더를 ahwp의 기본 헤더와 똑같게 만들어, \
     이후 변환에서 그 배치 코드를 보고할 수 없게 됩니다. \
     해결: 그 그림의 placement를 원래 값으로 되돌리거나, \"text_wrap\"을 \"InFrontOfText\" 같은 이름 있는 배치 방식으로 바꾸세요";

/// Refuses a document with a floating picture whose `placement` `.hwp` output cannot hold.
pub fn check_document(doc: &Document) -> Result<(), String> {
    for section in &doc.sections {
        check_paragraphs(&section.paragraphs)?;
    }
    Ok(())
}

/// Walks the document outside raw-kept controls; each outermost raw-kept control is checked
/// against its records as a whole.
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

/// A picture outside raw-kept controls. Inline pictures are skipped (no writer reads their
/// placement), and synthesized ones (no `extras`) get a header built from their placement.
fn check_picture(picture: &Picture) -> Result<(), String> {
    let Some(placement) = &picture.placement else {
        return Ok(());
    };
    if picture.treat_as_char || picture.extras.is_empty() {
        return Ok(());
    }
    let after = hwp_model::control::hwp5_picture_header(picture, true);
    let read_back = hwp_model::control::picture_placement_from_common_data(&after);
    if read_back.as_ref().map(written_key) != Some(written_key(placement)) {
        return Err(with_hwpx_step(NO_HEADER_REFUSAL, placement.text_wrap));
    }
    let before = hwp_model::control::hwp5_picture_header(picture, false);
    let is_default = |common: Vec<u8>| {
        let mut p = picture.clone();
        p.common_data = common;
        hwp_model::is_hwp5_generated_floating_picture_header(&p)
    };
    if !is_default(before) && is_default(after) {
        return Err(DEFAULT_HEADER_REFUSAL.to_string());
    }
    Ok(())
}

/// One picture in document order: inline or not, its placement, and the controls around it
/// (outermost first) within the raw-kept control.
struct Listed {
    treat_as_char: bool,
    placement: Option<GsoPlacement>,
    containers: Vec<[u8; 4]>,
}

fn check_raw_control(g: &GenericControl) -> Result<(), String> {
    // The outermost control is read back the normal way (`parse_control`), so it may come back
    // as a Picture or Table; its pictures are then listed with the same visitor. A SectionDef
    // (or anything unreadable) lists none, so only placed pictures are refused.
    let written = hwp5::body_text::read_raw_control(g.ctrl_id, &g.data, &g.raw_children);
    let mut in_json = Vec::new();
    list_generic(g, &mut vec![g.ctrl_id], &mut in_json);
    // The outermost control's own ID counts for both lists' advice; JSON is listed as a Generic.
    let mut in_records = Vec::new();
    list_control(&written, &mut Vec::new(), &mut in_records);
    for (i, picture) in in_json.iter().enumerate() {
        let Some(placement) = picture
            .placement
            .as_ref()
            .filter(|_| !picture.treat_as_char)
        else {
            continue;
        };
        // Compared by position only: a picture added or removed without a placement changes
        // nothing here (the records are written as they are, as on main), and a placed picture
        // is refused only when its position no longer holds a matching picture.
        let kept = in_records.get(i).is_some_and(|r| {
            // Raw records hold exactly what they hold: a TIGHT/THROUGH edit cannot reach
            // them either, so the comparison is exact.
            !r.treat_as_char && r.placement.as_ref().map(key) == Some(key(placement))
        });
        if !kept {
            let note_like = picture.containers.iter().all(|id| NOTE_LIKE.contains(id));
            return Err(if note_like {
                with_hwpx_step(RAW_NOTE_REFUSAL, placement.text_wrap)
            } else {
                RAW_OBJECT_REFUSAL.to_string()
            });
        }
    }
    Ok(())
}

fn list_generic(g: &GenericControl, containers: &mut Vec<[u8; 4]>, out: &mut Vec<Listed>) {
    for list in &g.paragraph_lists {
        list_paragraphs(&list.paragraphs, containers, out);
    }
    if let Some(caption) = &g.caption {
        list_paragraphs(&caption.paragraphs, containers, out);
    }
}

fn list_paragraphs(paragraphs: &[Paragraph], containers: &mut Vec<[u8; 4]>, out: &mut Vec<Listed>) {
    for control in paragraphs.iter().flat_map(|p| &p.controls) {
        list_control(control, containers, out);
    }
}

/// Lists one control's pictures in document order: a picture first, then its caption; table
/// cells, then the table caption; a Generic's lists, then its caption.
fn list_control(control: &Control, containers: &mut Vec<[u8; 4]>, out: &mut Vec<Listed>) {
    match control {
        Control::Picture(p) => {
            out.push(Listed {
                treat_as_char: p.treat_as_char,
                placement: p.placement.clone(),
                containers: containers.clone(),
            });
            if let Some(caption) = &p.caption {
                list_paragraphs(&caption.paragraphs, containers, out);
            }
        }
        Control::Table(t) => {
            for cell in &t.cells {
                list_paragraphs(&cell.paragraphs, containers, out);
            }
            if let Some(caption) = &t.caption {
                list_paragraphs(&caption.paragraphs, containers, out);
            }
        }
        Control::Generic(inner) => {
            containers.push(inner.ctrl_id);
            list_generic(inner, containers, out);
            containers.pop();
        }
        Control::SectionDef(_) => {}
    }
}
