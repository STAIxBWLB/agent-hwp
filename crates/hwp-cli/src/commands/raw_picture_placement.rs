//! Output checks for picture records, floating picture placements and table wraps in JSON IR.
//!
//! `new --from <JSON IR>` runs [`check_document`] once, before anything is written, for the
//! output format it writes. It first refuses placement values no reader produces
//! ([`hwp_convert::picture_placement_check`]: relations and alignments outside the named
//! ranges, and an `{"Hwp5Code": n}` that is not the picture's own stored code). It then
//! applies one rule to every floating picture with `placement: Some`: what the output will
//! hold for that picture must read back as that placement.
//!
//! - **Inside a control the writer copies as is** (`.hwp`: `GenericControl::raw_children`, a
//!   header, footer, footnote, endnote, shape, text box or other object read from `.hwp`;
//!   `.hwpx`: `hwpx_raw_xml` where the HWPX writer copies it, see
//!   `hwpx::write::section::writes_hwpx_raw_xml`): the copied source is read back by the
//!   format's normal reader (`hwp5::body_text::read_raw_control`,
//!   `hwpx::read::section::read_raw_run_object`), its pictures are listed with the same
//!   visitor and compared by position. A picture with a `placement` is refused when its
//!   position holds no matching picture, which a placement edit or an added, removed or
//!   reordered picture can cause; a picture without one never is (an added picture is not
//!   written, as on main). The picture's JSON `common_data` is not consulted there.
//!   Table wraps inside such a control follow the same rule (#802): `placement.text_wrap` is
//!   the one table placement field the writers take from the JSON, so it alone is compared.
//!   One case only warns: `.hwpx` output of a table that says TOP_AND_BOTTOM over another
//!   wrap in the copied XML. JSON exported by 2.8.0 never carried an HWPX table's wrap and
//!   reads back as TOP_AND_BOTTOM, so an unedited export looks the same as an edit.
//! - **`.hwp`, read from `.hwp`, outside such a control** (`extras` non-empty): the writer emits
//!   the stored header with the JSON offsets and placement applied
//!   (`hwp_model::control::hwp5_picture_header`, which the writer calls too). A header that is
//!   empty, shorter than its fixed part or marked inline holds no placement and is refused.
//!   TIGHT/THROUGH reach the writer, which stores SQUARE and reports it. An edit must not make
//!   a header that is not ahwp's default identical to it, which would hide its wrap code from
//!   a later conversion.
//! - **Otherwise** the writer builds the placement from the JSON, so nothing is refused here.
//!
//! No refusal suggests another output format: another picture in the document can make that
//! format refuse too, so each refusal gives only the fix for this picture.
//!
//! A native HWP5 picture outside a copied control must still read back as a picture (#703).
//! Missing placement does not disable this record check. For placement checks, a missing
//! `placement` means "use the raw word", as in JSON exported by
//! 2.1.1. Only wrap, relations and alignment are compared; offsets and size live on the
//! picture.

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

fn settings_match(expected: &GsoPlacement, written: Option<&GsoPlacement>) -> bool {
    expected.picture_settings.is_none_or(|settings| {
        written.and_then(|placement| placement.picture_settings) == Some(settings)
    })
}

const RAW_HWP_REFUSAL: &str = ".hwp 출력은 .hwp에서 읽은 머리말, 꼬리말, 각주, 미주, 도형, 글상자 등 개체의 원래 레코드를 그대로 쓰므로, \
     그 안에서 바뀐 그림 배치(placement)나 그림의 추가, 삭제, 순서 변경을 저장할 수 없습니다. \
     해결: 그 개체에서 추가, 삭제, 순서 변경한 그림을 되돌리고 그림의 placement를 원래 값으로 되돌리세요";

const NO_HEADER_REFUSAL: &str = "JSON IR의 떠 있는 그림을 .hwp에 그 배치(placement)로 쓸 수 없습니다: \
     그림의 원래 개체 공통 헤더(common_data)가 글자처럼 취급한 그림의 것이거나, 비어 있거나 배치를 담기에 짧습니다. \
     해결: 그 그림의 treat_as_char, common_data, placement를 원래 값으로 되돌리세요";

const RAW_HWPX_REFUSAL: &str = ".hwpx 출력은 그 개체의 원래 HWPX XML을 그대로 쓰므로, \
     그 안에서 바뀐 그림 배치(placement)나 그림의 추가, 삭제, 순서 변경을 저장할 수 없습니다. \
     해결: 그 개체에서 추가, 삭제, 순서 변경한 그림을 되돌리고 그림의 placement를 원래 값으로 되돌리세요";

const RAW_HWP_TABLE_REFUSAL: &str = ".hwp 출력은 .hwp에서 읽은 머리말, 꼬리말, 각주, 미주, 도형, 글상자 등 개체의 원래 레코드를 그대로 쓰므로, \
     그 안에서 바뀐 표 배치 방식(placement.text_wrap)이나 표의 추가, 삭제, 순서 변경을 저장할 수 없습니다. \
     해결: 그 개체에서 추가, 삭제, 순서 변경한 표를 되돌리고 표의 text_wrap을 원래 값으로 되돌리세요";

const RAW_HWPX_TABLE_REFUSAL: &str = ".hwpx 출력은 그 개체의 원래 HWPX XML을 그대로 쓰므로, \
     그 안에서 바뀐 표 배치 방식(placement.text_wrap)이나 표의 추가, 삭제, 순서 변경을 저장할 수 없습니다. \
     해결: 그 개체에서 추가, 삭제, 순서 변경한 표를 되돌리고 표의 text_wrap을 원래 값으로 되돌리세요";

const RAW_HWPX_TABLE_WARNING: &str = "JSON IR의 묶음 개체 등 원래 HWPX XML을 그대로 쓰는 개체 안에 있는 표의 배치 방식(placement.text_wrap)이 \
     원래 XML과 달라, 출력에는 원래 XML의 배치 방식을 유지했습니다. \
     2.8.0 이하에서 내보낸 JSON이면 정상이며, 직접 바꾼 값이면 반영되지 않았습니다";

const DEFAULT_HEADER_REFUSAL: &str = "JSON IR의 떠 있는 그림 배치(placement) 편집이 그림의 개체 공통 헤더를 ahwp의 기본 헤더와 똑같게 만들어, \
     이후 변환에서 그 배치 코드를 보고할 수 없게 됩니다. \
     해결: 그 그림의 placement를 원래 값으로 되돌리거나, \"text_wrap\"을 \"InFrontOfText\" 같은 이름 있는 배치 방식으로 바꾸세요";

/// The output format `new` writes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Output {
    Hwp,
    Hwpx,
}

/// Checks that the output preserves JSON picture placements and table wraps and recognizes
/// native HWP5 pictures. Returns the warnings for wraps it cannot tell from a 2.8.0 export.
pub fn check_document(doc: &Document, output: Output) -> Result<Vec<String>, String> {
    hwp_convert::picture_placement_check::check_document(doc)?;
    let mut warnings = Vec::new();
    for section in &doc.sections {
        check_paragraphs(&section.paragraphs, output, &mut warnings)?;
    }
    warnings.dedup();
    Ok(warnings)
}

/// Walks the document outside copied controls; each outermost copied control is checked
/// against what the output will hold for it, as a whole.
fn check_paragraphs(
    paragraphs: &[Paragraph],
    output: Output,
    warnings: &mut Vec<String>,
) -> Result<(), String> {
    for control in paragraphs.iter().flat_map(|p| &p.controls) {
        match control {
            Control::Picture(p) => {
                if output == Output::Hwp {
                    check_picture(p)?;
                    check_native_picture_records(p)?;
                }
                if let Some(caption) = &p.caption {
                    check_paragraphs(&caption.paragraphs, output, warnings)?;
                }
            }
            Control::Table(t) => {
                for cell in &t.cells {
                    check_paragraphs(&cell.paragraphs, output, warnings)?;
                }
                if let Some(caption) = &t.caption {
                    check_paragraphs(&caption.paragraphs, output, warnings)?;
                }
            }
            Control::Generic(g) => {
                if let Some(written) = written_objects(g, output) {
                    let mut in_json = Listing::default();
                    list_generic(g, &mut in_json);
                    compare_pictures(&in_json.pictures, &written.pictures, output)?;
                    compare_table_wraps(&in_json.tables, &written.tables, output, warnings)?;
                    continue;
                }
                for list in &g.paragraph_lists {
                    check_paragraphs(&list.paragraphs, output, warnings)?;
                }
                if let Some(caption) = &g.caption {
                    check_paragraphs(&caption.paragraphs, output, warnings)?;
                }
            }
            Control::SectionDef(_) => {}
        }
    }
    Ok(())
}

/// The pictures and tables the output will hold for a control it copies as is, listed in
/// document order, or `None` when the writer builds the control from the IR. Unreadable
/// sources list none.
fn written_objects(g: &GenericControl, output: Output) -> Option<Listing> {
    let controls = match output {
        Output::Hwp if !g.raw_children.is_empty() => vec![hwp5::body_text::read_raw_control(
            g.ctrl_id,
            &g.data,
            &g.raw_children,
        )],
        Output::Hwpx => {
            let in_ctrl = hwpx::write::section::writes_hwpx_raw_xml(g)?;
            let raw = g.hwpx_raw_xml.as_deref()?;
            hwpx::read::section::read_raw_run_object(raw, in_ctrl)
        }
        Output::Hwp => return None,
    };
    let mut out = Listing::default();
    for control in &controls {
        list_control(control, &mut out);
    }
    Some(out)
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
        return Err(NO_HEADER_REFUSAL.to_string());
    }
    if !settings_match(placement, read_back.as_ref()) {
        return Err("JSON IR의 떠 있는 그림의 개체 공통 헤더(common_data)에 picture_settings를 쓸 수 없습니다. 해결: 그 그림의 common_data와 placement를 원래 값으로 되돌리세요".to_string());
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

/// The HWP5 reader must recognize the saved native records as a picture.
fn check_native_picture_records(picture: &Picture) -> Result<(), String> {
    if picture.extras.is_empty() {
        return Ok(());
    }

    // The writer supplies a complete common header when common_data is empty.
    // Header values do not affect recognition. Direct caption records are also
    // ignored when the reader decides whether the drawing object is a picture.
    let common = if picture.common_data.is_empty() {
        &[0; 24]
    } else {
        picture.common_data.as_slice()
    };
    let reads_as_picture = |header| {
        matches!(
            hwp5::body_text::read_raw_control(*b"gso ", header, &picture.extras),
            Control::Picture(_)
        )
    };
    if reads_as_picture(common) {
        return Ok(());
    }
    if !picture.common_data.is_empty() && reads_as_picture(&[0; 24]) {
        return Err("JSON IR 그림의 원래 개체 공통 헤더가 불완전해 .hwp에 저장할 수 없습니다. 해당 그림의 common_data를 원래 값으로 되돌린 뒤 다시 실행하세요".into());
    }
    Err("JSON IR 그림의 원래 레코드가 불완전해 .hwp에 저장할 수 없습니다. 해당 그림의 extras를 원래 값으로 되돌린 뒤 다시 실행하세요".into())
}

/// One picture in document order: inline or not, and its placement.
struct Listed {
    treat_as_char: bool,
    placement: Option<GsoPlacement>,
}

/// The pictures and the table wraps of one copied control, each in document order. A table
/// without a placement is listed as `None`.
#[derive(Default)]
struct Listing {
    pictures: Vec<Listed>,
    tables: Vec<Option<TextWrap>>,
}

/// One comparison for both formats: each table wrap in the JSON must be the wrap of the table
/// at its position in the copied source. A table without a placement asks for nothing.
fn compare_table_wraps(
    in_json: &[Option<TextWrap>],
    written: &[Option<TextWrap>],
    output: Output,
    warnings: &mut Vec<String>,
) -> Result<(), String> {
    for (i, wrap) in in_json.iter().enumerate() {
        let Some(wrap) = wrap else { continue };
        let source = written.get(i).copied().flatten();
        if source == Some(*wrap) {
            continue;
        }
        match output {
            Output::Hwp => return Err(RAW_HWP_TABLE_REFUSAL.to_string()),
            Output::Hwpx if source.is_some() && *wrap == TextWrap::TopAndBottom => {
                warnings.push(RAW_HWPX_TABLE_WARNING.to_string());
            }
            Output::Hwpx => return Err(RAW_HWPX_TABLE_REFUSAL.to_string()),
        }
    }
    Ok(())
}

/// One comparison for both formats: each placed floating JSON picture must find a floating
/// picture with the same placement at its position in `written`.
fn compare_pictures(in_json: &[Listed], written: &[Listed], output: Output) -> Result<(), String> {
    for (i, picture) in in_json.iter().enumerate() {
        let Some(placement) = picture
            .placement
            .as_ref()
            .filter(|_| !picture.treat_as_char)
        else {
            continue;
        };
        // Compared by position only: a picture added or removed without a placement changes
        // nothing here (the source is written as it is, as on main), and a placed picture is
        // refused only when its position no longer holds a matching picture. The copied
        // source holds exactly what it holds, so the comparison is exact.
        let kept = written.get(i).is_some_and(|r| {
            !r.treat_as_char
                && r.placement.as_ref().map(key) == Some(key(placement))
                && settings_match(placement, r.placement.as_ref())
        });
        if kept {
            continue;
        }
        return Err(match output {
            Output::Hwpx => RAW_HWPX_REFUSAL,
            Output::Hwp => RAW_HWP_REFUSAL,
        }
        .to_string());
    }
    Ok(())
}

fn list_generic(g: &GenericControl, out: &mut Listing) {
    for list in &g.paragraph_lists {
        list_paragraphs(&list.paragraphs, out);
    }
    if let Some(caption) = &g.caption {
        list_paragraphs(&caption.paragraphs, out);
    }
}

fn list_paragraphs(paragraphs: &[Paragraph], out: &mut Listing) {
    for control in paragraphs.iter().flat_map(|p| &p.controls) {
        list_control(control, out);
    }
}

/// Lists one control's pictures and tables in document order: a picture or table first, then
/// its cells, then its caption; a Generic's lists, then its caption.
fn list_control(control: &Control, out: &mut Listing) {
    match control {
        Control::Picture(p) => {
            out.pictures.push(Listed {
                treat_as_char: p.treat_as_char,
                placement: p.placement.clone(),
            });
            if let Some(caption) = &p.caption {
                list_paragraphs(&caption.paragraphs, out);
            }
        }
        Control::Table(t) => {
            out.tables.push(t.placement.as_ref().map(|p| p.text_wrap));
            for cell in &t.cells {
                list_paragraphs(&cell.paragraphs, out);
            }
            if let Some(caption) = &t.caption {
                list_paragraphs(&caption.paragraphs, out);
            }
        }
        Control::Generic(inner) => {
            list_generic(inner, out);
        }
        Control::SectionDef(_) => {}
    }
}
