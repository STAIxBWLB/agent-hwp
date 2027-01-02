//! HWPX reader tests: whole fixtures, and synthetic XML for single elements.

use std::path::PathBuf;

use hwp_model::{Control, HwpChar, Paragraph};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/hwpx")
        .join(name)
}

fn public_parity_fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/pdf-parity/public/source")
        .join(name)
}

#[path = "../../hwp-cli/tests/common/fixture_skip.rs"]
mod fixture_skip;

/// Fixture binaries are not in the repository (local only). `true` means skip, and the skip is
/// counted (#275).
#[track_caller]
fn skip_if_no_fixtures() -> bool {
    fixture_skip::fixture_missing(&fixture("minimal.hwpx"))
}

#[test]
fn minimal_추출() {
    if skip_if_no_fixtures() {
        return;
    }
    let result = hwpx::read_document(&fixture("minimal.hwpx")).unwrap();
    assert!(result.warnings.is_empty(), "{:?}", result.warnings);
    let doc = &result.document;

    assert_eq!(doc.meta.source_format, "hwpx");
    assert_eq!(doc.sections.len(), 1);
    let text = doc.plain_text();
    assert!(text.contains("hwp-cli 테스트 픽스처입니다."));
    assert!(text.contains("첫 번째 문단: 한글 텍스트와 English text 혼합."));

    // First paragraph: secd + cold controls (same IR meaning as hwp5).
    let first = &doc.sections[0].paragraphs[0];
    assert_eq!(first.controls.len(), 2);
    assert_eq!(first.controls[0].ctrl_id(), *b"secd");
    assert_eq!(first.controls[1].ctrl_id(), *b"cold");

    // PageDef: A4
    let page = doc.sections[0].section_def().unwrap().page.unwrap();
    assert_eq!(page.width.0, 59528);
    assert_eq!(page.height.0, 84186);

    // The line segments were read.
    assert!(!first.line_segs.is_empty());

    // Header tables.
    assert_eq!(doc.header.char_shapes.len(), 7);
    assert_eq!(doc.header.fonts[0].len(), 2);
    assert_eq!(doc.header.fonts[0][0].name, "함초롬돋움");
    assert!(doc.header.styles.iter().any(|s| s.name == "바탕글"));
}

#[test]
fn 정품_shapecomment_설명_승격() {
    fn collect(paragraph: &Paragraph, descriptions: &mut Vec<String>) {
        for control in &paragraph.controls {
            match control {
                Control::Picture(picture) => {
                    if let Some(value) = &picture.description {
                        descriptions.push(value.clone());
                    }
                }
                Control::Table(table) => {
                    for cell in &table.cells {
                        for nested in &cell.paragraphs {
                            collect(nested, descriptions);
                        }
                    }
                }
                Control::Generic(generic) => {
                    descriptions.extend(
                        generic
                            .gso_shapes
                            .iter()
                            .filter_map(|shape| shape.description.clone()),
                    );
                    for list in &generic.paragraph_lists {
                        for nested in &list.paragraphs {
                            collect(nested, descriptions);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/samples/report-tables.hwpx");
    let doc = hwpx::read_document(&path).unwrap().document;
    let mut descriptions = Vec::new();
    for section in &doc.sections {
        for paragraph in &section.paragraphs {
            collect(paragraph, &mut descriptions);
        }
    }
    assert!(
        descriptions.iter().any(|value| value == "사각형입니다."),
        "정품 fixture shapeComment: {descriptions:?}"
    );
}

#[test]
fn committed_hancom_numbering_fixture_exposes_level8_circled_hangul() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/samples/report-tables.hwpx");
    let doc = hwpx::read_document(&path).unwrap().document;

    let level8 = doc
        .header
        .numbering_levels
        .iter()
        .flat_map(|levels| levels.iter())
        .find(|level| level.template == "^8")
        .expect("committed Hancom fixture must expose a level-8 definition");
    assert_eq!(format!("{:?}", level8.fmt), "CircledHangulSyllable");
}

#[test]
fn 합성_헤더_굵게_기울임() {
    let xml = r##"<?xml version="1.0"?>
<hh:head xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head">
  <hh:refList>
    <hh:charProperties itemCnt="2">
      <hh:charPr id="0" height="1000" textColor="#FF0000">
        <hh:fontRef hangul="1" latin="2" hanja="0" japanese="0" other="0" symbol="0" user="0"/>
        <hh:bold/>
      </hh:charPr>
      <hh:charPr id="1" height="1200">
        <hh:italic/>
        <hh:underline type="BOTTOM" shape="SOLID" color="#0000FF"/>
        <hh:strikeout shape="SOLID" color="#000000"/>
      </hh:charPr>
    </hh:charProperties>
    <hh:styles>
      <hh:style id="0" type="PARA" name="개요 1" engName="Outline 1" paraPrIDRef="0" charPrIDRef="0"/>
    </hh:styles>
  </hh:refList>
</hh:head>"##;
    let (header, warnings) = hwpx::read::header::parse_header(xml).unwrap();
    assert!(warnings.is_empty());

    assert_eq!(header.char_shapes.len(), 2);
    let cs0 = &header.char_shapes[0];
    assert!(cs0.is_bold() && !cs0.is_italic());
    assert_eq!(cs0.base_size, 1000);
    assert_eq!(cs0.text_color, 0x0000_00FF); // #FF0000 → BGR
    assert_eq!(cs0.face_ids[0], 1);
    assert_eq!(cs0.face_ids[1], 2);
    let cs1 = &header.char_shapes[1];
    assert!(cs1.is_italic() && !cs1.is_bold());
    assert!(cs1.has_underline() && cs1.has_strike());
    assert_eq!(cs1.underline_color, 0x00FF_0000); // #0000FF → BGR

    assert_eq!(header.styles[0].name, "개요 1");
}

/// `hh:style@type` is the style kind, carried into the IR the way HWP5 stores it (low bits of
/// `STYLE.attr`: 0 paragraph, 1 character). The reader used to drop it, so every HWPX style read
/// as a paragraph style (GE-13). `쪽 번호` is the `CHAR` style genuine Hangul files carry.
#[test]
fn style_type_char_reads_as_a_character_style() {
    let xml = r##"<?xml version="1.0" encoding="UTF-8"?>
<hh:head xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head" version="1.4">
  <hh:refList>
    <hh:styles itemCnt="4">
      <hh:style id="0" type="PARA" name="바탕글" engName="Normal" paraPrIDRef="0" charPrIDRef="0"/>
      <hh:style id="1" type="CHAR" name="쪽 번호" engName="Page Number" paraPrIDRef="0" charPrIDRef="1"/>
      <hh:style id="2" name="type 없음" engName="" paraPrIDRef="0" charPrIDRef="0"/>
      <hh:style id="3" type="SOMETHING_NEW" name="미지" engName="" paraPrIDRef="0" charPrIDRef="0"/>
    </hh:styles>
  </hh:refList>
</hh:head>"##;
    let (header, _) = hwpx::read::header::parse_header(xml).unwrap();
    let attrs: Vec<u8> = header.styles.iter().map(|s| s.attr).collect();
    // An absent or unknown type keeps attr 0: a reserved value must never reach an HWP5 STYLE
    // record. The kind is flagged unknown instead, so 0 is not mistaken for "paragraph".
    assert_eq!(attrs, [0, 1, 0, 0]);
    let unknown: Vec<bool> = header.styles.iter().map(|s| s.kind_unknown).collect();
    assert_eq!(unknown, [false, false, true, true]);
}

/// Strikeout shape mapping: SOLID is a strikeout, NONE and 3D are not.
/// Hangul draws a "3D" strikeout invisibly (measured in a genuine file, confirmed by the user).
/// Mapping it to bit 18 (solid) drew a line across inline tables and struck out the contents page.
#[test]
fn 취소선_3d_shape는_비취소선() {
    let xml = r##"<?xml version="1.0"?>
<hh:head xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head">
  <hh:refList>
    <hh:charProperties itemCnt="3">
      <hh:charPr id="0" height="1000"><hh:strikeout shape="SOLID" color="#000000"/></hh:charPr>
      <hh:charPr id="1" height="1000"><hh:strikeout shape="NONE" color="#000000"/></hh:charPr>
      <hh:charPr id="2" height="1000"><hh:strikeout shape="3D" color="#000000"/></hh:charPr>
    </hh:charProperties>
  </hh:refList>
</hh:head>"##;
    let (header, _) = hwpx::read::header::parse_header(xml).unwrap();
    assert!(header.char_shapes[0].has_strike(), "SOLID은 취소선");
    assert!(!header.char_shapes[1].has_strike(), "NONE은 비취소선");
    assert!(
        !header.char_shapes[2].has_strike(),
        "3D는 비취소선(한글 비가시 렌더 — 가로선 합성 방지)"
    );
}

/// Reads `symMark` into attribute bits 21..=24 using hwpxlib ordering.
#[test]
fn reads_symmark_emphasis_bits() {
    let xml = r##"<?xml version="1.0"?>
<hh:head xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head">
  <hh:refList>
    <hh:charProperties itemCnt="3">
      <hh:charPr id="0" height="1000" symMark="DOT_ABOVE"/>
      <hh:charPr id="1" height="1000" symMark="RING_ABOVE"/>
      <hh:charPr id="2" height="1000" symMark="NONE"/>
    </hh:charProperties>
  </hh:refList>
</hh:head>"##;
    let (header, _) = hwpx::read::header::parse_header(xml).unwrap();
    assert_eq!(header.char_shapes[0].emphasis_kind(), 1, "DOT_ABOVE");
    assert_eq!(header.char_shapes[1].emphasis_kind(), 2, "RING_ABOVE");
    assert_eq!(header.char_shapes[2].emphasis_kind(), 0, "NONE");
}

/// Normalizes underline and strike shapes into zero-based decoration codes.
/// Core HWPX line types also retain their one-based legacy underline code.
#[test]
fn normalizes_underline_and_strike_shape_codes() {
    let xml = r##"<?xml version="1.0"?>
<hh:head xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head">
  <hh:refList>
    <hh:charProperties itemCnt="3">
      <hh:charPr id="0" height="1000">
        <hh:underline type="BOTTOM" shape="DASH" color="#000000"/>
        <hh:strikeout shape="DASH_DOT" color="#000000"/>
      </hh:charPr>
      <hh:charPr id="1" height="1000">
        <hh:underline type="BOTTOM" shape="WAVE" color="#000000"/>
      </hh:charPr>
      <hh:charPr id="2" height="1000">
        <hh:underline type="NONE" shape="DASH" color="#000000"/>
      </hh:charPr>
    </hh:charProperties>
  </hh:refList>
</hh:head>"##;
    let (header, _) = hwpx::read::header::parse_header(xml).unwrap();
    let cs0 = &header.char_shapes[0];
    assert_eq!(
        cs0.underline_shape_code(),
        1,
        "DASH maps to zero-based code 1"
    );
    assert_eq!(cs0.underline_shape, 2, "legacy one-based HWPX code");
    assert!(cs0.has_strike());
    assert_eq!(cs0.strike_shape_code(), 3, "DASH_DOT maps to code 3");
    // WAVE is absent from the general border table and maps explicitly to 11.
    assert_eq!(
        header.char_shapes[1].underline_shape_code(),
        11,
        "WAVE → 11"
    );
    // An inactive underline does not set decoration bits.
    assert_eq!(header.char_shapes[2].underline_shape_code(), 0);
}

#[test]
fn 합성_섹션_표와_컨트롤문자() {
    let xml = r##"<?xml version="1.0"?>
<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">
  <hp:p paraPrIDRef="3" styleIDRef="1">
    <hp:run charPrIDRef="0"><hp:t>앞</hp:t><hp:tab/><hp:t>뒤</hp:t><hp:lineBreak/><hp:t>둘째 줄 &amp; 이스케이프</hp:t></hp:run>
    <hp:run charPrIDRef="1">
      <hp:tbl rowCnt="2" colCnt="2" borderFillIDRef="3">
        <hp:tr>
          <hp:tc><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="2" rowSpan="1"/><hp:cellSz width="100" height="50"/><hp:subList><hp:p><hp:run charPrIDRef="0"><hp:t>병합 셀</hp:t></hp:run></hp:p></hp:subList></hp:tc>
        </hp:tr>
        <hp:tr>
          <hp:tc><hp:cellAddr colAddr="0" rowAddr="1"/><hp:subList><hp:p><hp:run charPrIDRef="0"><hp:t>가</hp:t></hp:run></hp:p></hp:subList></hp:tc>
          <hp:tc><hp:cellAddr colAddr="1" rowAddr="1"/><hp:subList><hp:p><hp:run charPrIDRef="0"><hp:t>나</hp:t></hp:run></hp:p></hp:subList></hp:tc>
        </hp:tr>
      </hp:tbl>
    </hp:run>
  </hp:p>
</hs:sec>"##;
    let (section, warnings) = hwpx::read::section::parse_section(xml).unwrap();
    assert!(warnings.is_empty());
    assert_eq!(section.paragraphs.len(), 1);
    let para = &section.paragraphs[0];

    // Tab (8 WCHAR), line break (1) and escapes, plus the position arithmetic.
    assert_eq!(
        para.plain_text().trim_end(),
        "앞\t뒤\n둘째 줄 & 이스케이프\n병합 셀\n가\t나"
    );
    assert!(para.chars.contains(&HwpChar::CharCtrl(10)));
    // Run boundary: charPrIDRef 0 → 1.
    assert_eq!(para.char_shape_runs.len(), 2);
    assert_eq!(para.char_shape_runs[0].0, 0);

    // Table structure.
    let Some(Control::Table(table)) = para.controls.first() else {
        panic!("표 컨트롤이 있어야 한다");
    };
    assert_eq!((table.rows, table.cols), (2, 2));
    assert_eq!(table.cells.len(), 3);
    assert_eq!(table.cells[0].col_span, 2);
    assert_eq!(table.row_cell_counts, vec![1, 2]);
}

/// Unknown/generic HWPX shape containers can carry the same caption subtree as
/// primitive shapes. The caption must remain semantic data on GenericControl,
/// rather than being flattened into the object's ordinary paragraph lists.
#[test]
fn generic_shape_caption_is_parsed() {
    let xml = r##"<?xml version="1.0"?>
<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">
  <hp:p paraPrIDRef="0" styleIDRef="0">
    <hp:run charPrIDRef="0">
      <hp:container id="1">
        <hp:sz width="6000" height="2400"/>
        <hp:pos treatAsChar="1" vertOffset="0" horzOffset="0"/>
        <hp:caption side="RIGHT" fullSz="0" width="1800" gap="240" lastWidth="3200">
          <hp:subList textDirection="VERTICAL">
            <hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0"><hp:t>Generic caption</hp:t></hp:run></hp:p>
          </hp:subList>
        </hp:caption>
      </hp:container>
    </hp:run>
  </hp:p>
</hs:sec>"##;
    let (section, warnings) = hwpx::read::section::parse_section(xml).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let Some(Control::Generic(generic)) = section.paragraphs[0].controls.first() else {
        panic!("generic shape control");
    };
    let caption = generic.caption.as_ref().expect("generic shape caption");
    assert_eq!(caption.side, hwp_model::CaptionSide::Right);
    assert_eq!(caption.direction, hwp_model::CaptionDirection::Vertical);
    assert_eq!(caption.gap, 240);
    assert_eq!(caption.width, Some(1800));
    assert_eq!(caption.last_width, 3200);
    assert_eq!(caption.paragraphs[0].plain_text(), "Generic caption");
    assert!(
        generic.paragraph_lists.is_empty(),
        "caption paragraphs must not be flattened into object text lists"
    );
    // A list without a paragraph keeps its direction too.
    let (start, end) = (
        xml.find("<hp:subList").unwrap(),
        xml.find("</hp:subList>").unwrap(),
    );
    let empty = format!(
        "{}<hp:subList textDirection=\"HORIZONTAL\"/>{}",
        &xml[..start],
        &xml[end + "</hp:subList>".len()..]
    );
    let (section, _) = hwpx::read::section::parse_section(&empty).unwrap();
    let Some(Control::Generic(generic)) = section.paragraphs[0].controls.first() else {
        panic!("generic shape control");
    };
    let caption = generic.caption.as_ref().expect("empty caption");
    assert_eq!(caption.direction, hwp_model::CaptionDirection::Horizontal);
}

/// The children of a group that Hangul saved have no `hp:pos` or `hp:sz` (#879): `hp:orgSz` is the
/// unscaled size, and the first `transMatrix` and the last `scaMatrix`/`rotMatrix` pair of
/// `hp:renderingInfo` map it, and its points, into the group. The group keeps its own description
/// and never takes a child's.
#[test]
fn scaled_group_children_are_read_in_group_coordinates() {
    let info = |x: u32, y: u32, sx: &str, sy: &str| {
        format!(
            r#"<hp:renderingInfo><hc:transMatrix e1="1" e2="0" e3="{x}" e4="0" e5="1" e6="{y}"/><hc:scaMatrix e1="9" e2="0" e3="0" e4="0" e5="9" e6="0"/><hc:rotMatrix e1="1" e2="0" e3="0" e4="0" e5="1" e6="0"/><hc:scaMatrix e1="{sx}" e2="0" e3="0" e4="0" e5="{sy}" e6="0"/><hc:rotMatrix e1="1" e2="0" e3="0" e4="0" e5="1" e6="0"/></hp:renderingInfo>"#
        )
    };
    let xml = format!(
        r##"<?xml version="1.0"?>
<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core">
  <hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">
    <hp:container id="1">
      <hp:rect id="2"><hp:orgSz width="2000" height="1000"/>{rect}
        <hp:drawText lastWidth="2000"><hp:subList vertAlign="CENTER"><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0"><hp:t>a</hp:t></hp:run></hp:p></hp:subList></hp:drawText>
        <hp:shapeComment>child</hp:shapeComment></hp:rect>
      <hp:polygon id="3"><hp:orgSz width="300" height="200"/>{polygon}
        <hc:pt x="0" y="0"/><hc:pt x="300" y="200"/><hc:pt x="0" y="200"/></hp:polygon>
      <hp:line id="4"><hp:orgSz width="400" height="100"/>{line}
        <hc:startPt x="0" y="0"/><hc:endPt x="400" y="100"/></hp:line>
      <hp:sz width="6000" height="2400"/><hp:pos treatAsChar="1" vertOffset="0" horzOffset="0"/>
      <hp:shapeComment>group</hp:shapeComment>
    </hp:container>
  </hp:run></hp:p>
</hs:sec>"##,
        rect = info(100, 200, "0.5", "2"),
        polygon = info(300, 400, "2", "0.5"),
        line = info(10, 20, "1", "3"),
    );
    let (section, warnings) = hwpx::read::section::parse_section(&xml).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let Some(Control::Generic(group)) = section.paragraphs[0].controls.first() else {
        panic!("group control");
    };
    let boxes: Vec<_> = group
        .gso_shapes
        .iter()
        .map(|s| (s.x, s.y, s.w, s.h))
        .collect();
    assert_eq!(
        boxes,
        [
            (100, 200, 1000, 2000),
            (300, 400, 600, 100),
            (10, 20, 400, 300)
        ]
    );
    assert_eq!(
        group.gso_shapes[1].points,
        [(0, 0), (600, 100), (0, 100)],
        "polygon points follow the scale"
    );
    assert_eq!(group.gso_shapes[2].points, [(0, 0), (400, 300)]);
    assert_eq!(group.gso_shapes[0].text_vert_align, Some(1));
    let container = group.container_box.as_ref().expect("container box");
    assert_eq!(container.description.as_deref(), Some("group"));
}

/// A matrix entry is an unbounded decimal. One that is no finite number or leaves the HWPUNIT range
/// is reported and its transform not applied, and offsets that add up past the range stop at its end (#879).
#[test]
fn group_transforms_out_of_range_are_not_applied() {
    let rect = |e3: &str, scale: &str, offset: &str| {
        format!(
            r#"<hp:rect id="2"><hp:orgSz width="2000" height="1000"/><hp:renderingInfo><hc:transMatrix e1="1" e2="0" e3="{e3}" e4="0" e5="1" e6="0"/><hc:scaMatrix e1="{scale}" e2="0" e3="0" e4="0" e5="1" e6="0"/><hc:rotMatrix e1="1" e2="0" e3="0" e4="0" e5="1" e6="0"/></hp:renderingInfo>{offset}</hp:rect>"#
        )
    };
    let far = r#"<hp:pos treatAsChar="0" vertOffset="2147483647" horzOffset="2147483647"/>"#;
    let xml = format!(
        r##"<?xml version="1.0"?>
<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core">
  <hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">
    <hp:container id="1"><hp:sz width="6000" height="2400"/><hp:pos treatAsChar="1" vertOffset="0" horzOffset="0"/>
      {}{}{}{}{}<hp:container id="5">{far}{}</hp:container>
    </hp:container>
  </hp:run></hp:p>
</hs:sec>"##,
        rect("1e12", "1", ""),
        rect("7", "1e9", ""),
        rect("7", "1e400", ""),
        rect("1e400", "2", ""),
        rect("7", "x", ""),
        rect("7", "1", far),
    );
    let (section, warnings) = hwpx::read::section::parse_section(&xml).unwrap();
    let reported = warnings
        .iter()
        .filter(|w| w.contains("transform is out of range"))
        .count();
    assert_eq!(reported, 5, "{warnings:?}");
    let Some(Control::Generic(group)) = section.paragraphs[0].controls.first() else {
        panic!("group control");
    };
    let boxes: Vec<_> = group
        .gso_shapes
        .iter()
        .map(|s| (s.x, s.y, s.w, s.h))
        .collect();
    assert_eq!(
        boxes,
        [
            (0, 0, 2000, 1000),
            (0, 0, 2000, 1000),
            (0, 0, 2000, 1000),
            (0, 0, 2000, 1000),
            (0, 0, 2000, 1000),
            (i32::MAX, i32::MAX, 2000, 1000)
        ]
    );
}

/// hp:container parses its child shapes into gso_shapes: the outermost box (pos/sz/
/// treatAsChar) goes to container_box, child shapes are relative to the container's origin, and a
/// nested container adds its own pos to the offset. The source XML stays in hwpx_raw_xml
/// unchanged, as the source for writing it back.
#[test]
fn container_children_are_parsed_into_gso_shapes() {
    let xml = r##"<?xml version="1.0"?>
<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core">
  <hp:p paraPrIDRef="0" styleIDRef="0">
    <hp:run charPrIDRef="0">
      <hp:container id="1">
        <hp:sz width="6000" height="2400"/>
        <hp:pos treatAsChar="1" vertOffset="1500" horzOffset="1000"/>
        <hp:rect id="2" ratio="10">
          <hp:sz width="2000" height="1000"/>
          <hp:pos treatAsChar="0" vertOffset="200" horzOffset="100"/>
          <hp:lineShape color="#FF0000" width="40" style="SOLID"/>
          <hc:fillBrush><hc:winBrush faceColor="#00FF00" hatchColor="#000000" alpha="0"/></hc:fillBrush>
          <hp:subList>
            <hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0"><hp:t>도형 텍스트</hp:t></hp:run></hp:p>
          </hp:subList>
        </hp:rect>
        <hp:polygon id="3">
          <hp:sz width="300" height="200"/>
          <hp:pos treatAsChar="0" vertOffset="400" horzOffset="300"/>
          <hp:pt0 x="0" y="0"/><hp:pt1 x="150" y="100"/><hp:pt2 x="300" y="0"/>
        </hp:polygon>
        <hp:container id="4">
          <hp:pos treatAsChar="0" vertOffset="50" horzOffset="60"/>
          <hp:ellipse id="5">
            <hp:sz width="500" height="400"/>
            <hp:pos treatAsChar="0" vertOffset="70" horzOffset="80"/>
          </hp:ellipse>
        </hp:container>
        <hp:pic id="6">
          <hp:sz width="100" height="100"/>
          <hp:pos treatAsChar="0" vertOffset="0" horzOffset="0"/>
        </hp:pic>
        <hp:subList>
          <hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0"><hp:t>컨테이너 텍스트</hp:t></hp:run></hp:p>
        </hp:subList>
      </hp:container>
    </hp:run>
  </hp:p>
</hs:sec>"##;
    let (section, warnings) = hwpx::read::section::parse_section(xml).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let Some(Control::Generic(generic)) = section.paragraphs[0].controls.first() else {
        panic!("container control");
    };
    assert_eq!(
        generic.container_box,
        Some(hwp_model::ContainerBox {
            x: 1000,
            y: 1500,
            w: 6000,
            h: 2400,
            anchored: true,
            // A direct hp:pic child is an unsupported visible object: skipped and counted as 1.
            skipped_objects: 1,
            // One subList owned by the rect (shape box) and one directly in the container (None).
            text_boxes: vec![Some([100, 200, 2000, 1000]), None],
            text_owners: vec![Some(0), None],
            authored: false,
            description: None,
        })
    );
    assert_eq!(generic.gso_shapes.len(), 3);
    // Direct children of the outermost container keep their coordinates (the renderer adds the origin).
    let rect = &generic.gso_shapes[0];
    assert_eq!(rect.kind, hwp_model::ShapeKind::Rect);
    assert_eq!((rect.x, rect.y, rect.w, rect.h), (100, 200, 2000, 1000));
    assert_eq!(rect.round_ratio, 10);
    assert_eq!(rect.border_width, 40);
    let polygon = &generic.gso_shapes[1];
    assert_eq!(polygon.kind, hwp_model::ShapeKind::Polygon);
    assert_eq!((polygon.x, polygon.y), (300, 400));
    assert_eq!(polygon.points, vec![(0, 0), (150, 100), (300, 0)]);
    // Children of a nested container: their coordinates plus the nested container's pos.
    let ellipse = &generic.gso_shapes[2];
    assert_eq!(ellipse.kind, hwp_model::ShapeKind::Ellipse);
    assert_eq!((ellipse.x, ellipse.y), (80 + 60, 70 + 50));
    assert!(generic.hwpx_raw_xml.is_some());
    assert_eq!(generic.paragraph_lists.len(), 2);
    assert_eq!(
        generic.paragraph_lists[0].paragraphs[0].plain_text(),
        "도형 텍스트"
    );
    assert_eq!(
        generic.paragraph_lists[1].paragraphs[0].plain_text(),
        "컨테이너 텍스트"
    );
}

/// HWPX page properties are the source of truth for the public parity fixture.
/// Keep all page margins (including header/footer) and the orientation flag in
/// the parser regression gate so layout changes cannot silently mask a read gap.
#[test]
fn public_parity_fixture_page_properties_are_preserved() {
    let path = public_parity_fixture("public-safety-rfp-p1.hwpx");
    assert!(
        path.exists(),
        "public parity fixture missing: {}",
        path.display()
    );
    let document = hwpx::read_document(&path).unwrap().document;
    let page = document.sections[0]
        .section_def()
        .and_then(|def| def.page)
        .expect("public fixture page properties");
    assert_eq!(page.width.0, 59528);
    assert_eq!(page.height.0, 84189);
    assert_eq!(page.margin_left.0, 5669);
    assert_eq!(page.margin_right.0, 5669);
    assert_eq!(page.margin_top.0, 5102);
    assert_eq!(page.margin_bottom.0, 5102);
    assert_eq!(page.margin_header.0, 2835);
    assert_eq!(page.margin_footer.0, 2835);
    assert_eq!(page.gutter.0, 0);
    assert_eq!(page.attr, 0);
}

/// HWPX uses UINT32_MAX as the explicit "inherit table margin" sentinel;
/// parse it into the IR sentinel instead of silently falling back to zero.
#[test]
fn margin_sentinel_is_preserved_on_read() {
    let xml = r##"<?xml version="1.0"?>
<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">
  <hp:p paraPrIDRef="0" styleIDRef="0">
    <hp:run charPrIDRef="0">
      <hp:tbl rowCnt="1" colCnt="1">
        <hp:inMargin left="4294967295" right="510" top="4294967295" bottom="141"/>
        <hp:tr><hp:tc>
          <hp:subList><hp:p><hp:run><hp:t>x</hp:t></hp:run></hp:p></hp:subList>
          <hp:cellAddr colAddr="0" rowAddr="0"/>
          <hp:cellMargin left="4294967295" right="510" top="4294967295" bottom="141"/>
        </hp:tc></hp:tr>
      </hp:tbl>
    </hp:run>
  </hp:p>
</hs:sec>"##;
    let (section, warnings) = hwpx::read::section::parse_section(xml).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let Some(Control::Table(table)) = section.paragraphs[0].controls.first() else {
        panic!("table control");
    };
    assert_eq!(table.inner_margins, [u16::MAX, 510, u16::MAX, 141]);
    assert_eq!(table.cells[0].margins, [u16::MAX, 510, u16::MAX, 141]);
}

/// The table and cell margins read from a one-cell table whose own margin elements are given as XML.
/// They must not depend on whether `hp:inMargin` comes before or after the rows.
fn margins_read(in_margin: &str, tc_attrs: &str, cell_margin: &str) -> ([u16; 4], [u16; 4]) {
    let before = margins_read_at(in_margin, "", tc_attrs, cell_margin);
    let after = margins_read_at("", in_margin, tc_attrs, cell_margin);
    assert_eq!(before, after, "{in_margin}");
    after
}

fn margins_read_at(
    before: &str,
    after: &str,
    tc_attrs: &str,
    cell_margin: &str,
) -> ([u16; 4], [u16; 4]) {
    let xml = format!(
        r##"<?xml version="1.0"?>
<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">
  <hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0"><hp:tbl rowCnt="1" colCnt="1">
    {before}<hp:tr><hp:tc {tc_attrs}>
      <hp:subList><hp:p><hp:run><hp:t>x</hp:t></hp:run></hp:p></hp:subList>
      <hp:cellAddr colAddr="0" rowAddr="0"/>{cell_margin}
    </hp:tc></hp:tr>{after}
  </hp:tbl></hp:run></hp:p>
</hs:sec>"##
    );
    let (section, warnings) = hwpx::read::section::parse_section(&xml).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let Some(Control::Table(table)) = section.paragraphs[0].controls.first() else {
        panic!("table control");
    };
    assert_eq!(table.cells.len(), 1, "{before}{after}");
    (table.inner_margins, table.cells[0].margins)
}

/// Hangul 12.30.0 reads an absent hp:inMargin as 510/510/141/141, whatever the cells store, and a
/// stated zero as zero (rule 07, #914).
#[test]
fn an_absent_table_margin_reads_as_the_hangul_default() {
    let own = r#"<hp:cellMargin left="1200" right="800" top="300" bottom="400"/>"#;
    let cell = [1200, 800, 300, 400];
    assert_eq!(margins_read("", "", own), ([510, 510, 141, 141], cell));
    // The same element as one tag and as a start and end tag.
    for zero in [
        r#"<hp:inMargin left="0" right="0" top="0" bottom="0"/>"#,
        r#"<hp:inMargin left="0" right="0" top="0" bottom="0"></hp:inMargin>"#,
    ] {
        assert_eq!(margins_read(zero, "", own), ([0; 4], cell), "{zero}");
        assert_eq!(margins_read(zero, "", ""), ([0; 4], [0; 4]), "{zero}");
    }
}

#[test]
fn a_missing_or_unusable_table_margin_side_keeps_its_default() {
    for (stated, expected) in [
        ("<hp:inMargin/>", [510, 510, 141, 141]),
        (r#"<hp:inMargin left="0" bottom="7"/>"#, [0, 510, 141, 7]),
        (
            r#"<hp:inMargin left="x" right="65536" top="-1" bottom="4294967295"/>"#,
            [510, 510, 141, u16::MAX],
        ),
    ] {
        let (table, cell) = margins_read(stated, "", "");
        assert_eq!(table, expected, "{stated}");
        // The table keeps a 0xffff side as stored; a cell that takes it stores the resolved value.
        let resolved = expected.map(|side| if side == u16::MAX { 141 } else { side });
        assert_eq!(cell, resolved, "{stated}");
    }
    // The default a cell takes for a 0xffff side is the one of that side.
    let unset = r#"<hp:inMargin left="4294967295" right="4294967295" top="4294967295" bottom="4294967295"/>"#;
    assert_eq!(
        margins_read(unset, "", ""),
        ([u16::MAX; 4], [510, 510, 141, 141])
    );
}

/// hp:inMargin has no content. Elements nested in one are not the table's own size and rows.
#[test]
fn elements_inside_a_table_margin_pair_are_skipped() {
    let table = |inside: &str| {
        let xml = format!(
            r##"<?xml version="1.0"?>
<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">
  <hp:p><hp:run><hp:tbl rowCnt="1" colCnt="1">
    <hp:sz width="5000" height="1000"/>
    <hp:inMargin left="100" right="200" top="30" bottom="40">{inside}</hp:inMargin>
    <hp:tr><hp:tc><hp:subList><hp:p></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/>
      <hp:cellSz width="5000" height="1000"/></hp:tc></hp:tr>
  </hp:tbl></hp:run></hp:p>
</hs:sec>"##
        );
        let (mut section, warnings) = hwpx::read::section::parse_section(&xml).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        let Control::Table(table) = section.paragraphs[0].controls.remove(0) else {
            panic!("table control");
        };
        table
    };
    let plain = table("");
    assert_eq!(plain.cells.len(), 1);
    let nested = table(
        r#"<hp:sz width="9" height="9"/><hp:inMargin left="9"/><hp:tr><hp:tc><hp:subList/></hp:tc></hp:tr>"#,
    );
    assert_eq!(nested, plain);
}

/// A self-closing hp:p in a cell is an empty paragraph, the same as a start and end tag, and takes
/// nothing of what follows it.
#[test]
fn a_self_closing_cell_paragraph_is_an_empty_paragraph() {
    let table = |paragraph: &str| {
        let xml = format!(
            r##"<?xml version="1.0"?>
<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">
  <hp:p><hp:run><hp:tbl rowCnt="1" colCnt="2"><hp:tr>
    <hp:tc><hp:subList>{paragraph}</hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/>
      <hp:cellMargin left="1" right="2" top="3" bottom="4"/></hp:tc>
    <hp:tc><hp:subList><hp:p><hp:run><hp:t>x</hp:t></hp:run></hp:p></hp:subList>
      <hp:cellAddr colAddr="1" rowAddr="0"/></hp:tc>
  </hp:tr></hp:tbl></hp:run></hp:p>
</hs:sec>"##
        );
        let (mut section, warnings) = hwpx::read::section::parse_section(&xml).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(section.paragraphs.len(), 1);
        let Control::Table(table) = section.paragraphs[0].controls.remove(0) else {
            panic!("table control");
        };
        table
    };
    let attributes = r#"paraPrIDRef="7" styleIDRef="3" pageBreak="1" columnBreak="1""#;
    let single = table(&format!("<hp:p {attributes}/>"));
    assert_eq!(single.cells.len(), 2);
    assert_eq!(single.cells[0].margins, [1, 2, 3, 4]);
    assert_eq!(single.cells[0].paragraphs.len(), 1);
    assert_eq!(single.cells[0].paragraphs[0].para_shape.0, 7);
    assert_eq!(single, table(&format!("<hp:p {attributes}></hp:p>")));
}

/// A cell without hp:cellMargin takes the table's margins, also when hp:inMargin follows it. An
/// own-margin flag keeps the cell's numbers.
#[test]
fn a_cell_without_margins_takes_the_table_margins() {
    let stated = r#"<hp:inMargin left="100" right="200" top="30" bottom="40"/>"#;
    let unflagged = r#"hasMargin="0""#;
    assert_eq!(margins_read(stated, unflagged, "").1, [100, 200, 30, 40]);
    assert_eq!(margins_read("", unflagged, "").1, [510, 510, 141, 141]);
    assert_eq!(margins_read(stated, r#"hasMargin="1""#, "").1, [0; 4]);
    let zero = r#"<hp:cellMargin left="0" right="0" top="0" bottom="0"/>"#;
    assert_eq!(margins_read(stated, unflagged, zero).1, [0; 4]);
}

/// Genuine form: an `<hp:tab width leader type/>` nested **inside** `<hp:t>` (mixed content) reads
/// as InlineCtrl(9) and keeps its WCHAR order with the text around it. Hangul saves contents-page
/// paragraphs in this form (`<hp:t>. 개요<hp:tab width leader type/> 1</hp:t>`).
#[test]
fn 정품_중첩탭_hp_t안_인라인컨트롤9() {
    let xml = r##"<?xml version="1.0"?>
<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">
  <hp:p paraPrIDRef="0" styleIDRef="0">
    <hp:run charPrIDRef="0"><hp:t>. 개요<hp:tab width="33718" leader="3" type="2"/> 1</hp:t></hp:run>
  </hp:p>
</hs:sec>"##;
    let (section, warnings) = hwpx::read::section::parse_section(xml).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let para = &section.paragraphs[0];
    // Text order is kept (a tab is '\t' in plain text).
    assert_eq!(para.plain_text().trim_end(), ". 개요\t 1");
    // Exactly one tab, read as InlineCtrl(9).
    let tabs = para
        .chars
        .iter()
        .filter(|c| matches!(c, HwpChar::InlineCtrl { code: 9, .. }))
        .count();
    assert_eq!(
        tabs, 1,
        "중첩 탭이 InlineCtrl(9) 1개로 읽혀야: {:?}",
        para.chars
    );
    // A text character comes before the tab, and text after it.
    let tab_at = para
        .chars
        .iter()
        .position(|c| matches!(c, HwpChar::InlineCtrl { code: 9, .. }))
        .unwrap();
    assert!(
        matches!(para.chars[tab_at - 1], HwpChar::Text('요')),
        "탭 직전은 '요': {:?}",
        para.chars
    );
}

/// A table's common object attributes (<hp:pos>/<hp:sz>/<hp:outMargin>/zOrder) land in GsoPlacement.
/// Without treatAsChar an inline table becomes a floating object, leaves the body flow, and Hangul
/// lays the page out again (overlaps, blank pages). Measured in a genuine file.
#[test]
fn 표_배치정보_보존() {
    let xml = r##"<?xml version="1.0"?>
<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">
  <hp:p paraPrIDRef="0" styleIDRef="0">
    <hp:run charPrIDRef="0">
      <hp:tbl rowCnt="1" colCnt="1" borderFillIDRef="1" zOrder="8">
        <hp:sz width="18279" widthRelTo="ABSOLUTE" height="3931" heightRelTo="ABSOLUTE"/>
        <hp:pos treatAsChar="1" flowWithText="1" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/>
        <hp:outMargin left="283" right="283" top="283" bottom="283"/>
        <hp:tr><hp:tc><hp:cellAddr colAddr="0" rowAddr="0"/><hp:subList><hp:p><hp:run charPrIDRef="0"><hp:t>x</hp:t></hp:run></hp:p></hp:subList></hp:tc></hp:tr>
      </hp:tbl>
    </hp:run>
  </hp:p>
</hs:sec>"##;
    let (section, _) = hwpx::read::section::parse_section(xml).unwrap();
    let Some(Control::Table(table)) = section.paragraphs[0].controls.first() else {
        panic!("표 컨트롤이 있어야 한다");
    };
    let pl = table
        .placement
        .as_ref()
        .expect("표 배치정보가 보존돼야 한다");
    assert!(pl.treat_as_char, "글자처럼 취급(인라인) 보존");
    assert!(pl.flow_with_text);
    assert_eq!(pl.vert_rel_to, 2); // PARA
    assert_eq!(pl.horz_rel_to, 3); // PARA
    assert_eq!(pl.z_order, 8);
    assert_eq!(pl.width, 18279); // <hp:sz>, not the sum of merged cells
    assert_eq!(pl.height, 3931);
    assert_eq!(pl.out_margins, [283, 283, 283, 283]);
    // Synthesized attr equals the genuine inline-table value (TOP_AND_BOTTOM, bits 21-23 = 1)
    assert_eq!(pl.synth_attr(), 0x082a_2311);
}

/// A picture's z-order (<hp:pic zOrder>) is kept. Without it the header and body logos overlap in
/// the wrong order (genuine header logo z=4, body logo z=7).
#[test]
fn 그림_zorder_보존() {
    let xml = r##"<?xml version="1.0"?>
<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core">
  <hp:p paraPrIDRef="0" styleIDRef="0">
    <hp:run charPrIDRef="0">
      <hp:pic zOrder="7" reverse="0">
        <hp:sz width="12299" height="5074"/>
        <hp:pos treatAsChar="1" vertRelTo="PAGE" horzRelTo="PAPER" vertOffset="68401" horzOffset="25510"/>
        <hc:img binaryItemIDRef="image1"/>
      </hp:pic>
    </hp:run>
  </hp:p>
</hs:sec>"##;
    let (section, _) = hwpx::read::section::parse_section(xml).unwrap();
    let Some(Control::Picture(pic)) = section.paragraphs[0].controls.first() else {
        panic!("그림 컨트롤이 있어야 한다");
    };
    assert_eq!(pic.z_order, 7);
    assert!(pic.treat_as_char);
    // The offset is kept even for an inline picture (genuine body logo voff=68401).
    assert_eq!(pic.vert_offset, 68401);
    assert_eq!(pic.horz_offset, 25510);
}

/// Hancom stores a negative `<hp:pos>` offset as its unsigned 32-bit two's complement:
/// an owner-authored Hancom 12.30.0 (6446) file set to -2.81 mm stored
/// `vertOffset="4294966499"` (= -797). The reader must map it back to -797.
#[test]
fn pos_reads_hancom_unsigned_negative_offset() {
    let xml = r##"<?xml version="1.0"?>
<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core">
  <hp:p paraPrIDRef="0" styleIDRef="0">
    <hp:run charPrIDRef="0">
      <hp:pic zOrder="1" reverse="0">
        <hp:sz width="5102" height="5102"/>
        <hp:pos treatAsChar="0" vertRelTo="PARA" horzRelTo="PAPER" vertOffset="4294966499" horzOffset="11739"/>
        <hc:img binaryItemIDRef="image1"/>
      </hp:pic>
    </hp:run>
  </hp:p>
</hs:sec>"##;
    let (section, _) = hwpx::read::section::parse_section(xml).unwrap();
    let Some(Control::Picture(pic)) = section.paragraphs[0].controls.first() else {
        panic!("picture control expected");
    };
    assert_eq!(pic.vert_offset, -797);
    assert_eq!(pic.horz_offset, 11739);
}

/// HWPX paragraph margins (HWPUNIT) are stored in the hwp5 PARA_SHAPE unit (doubled).
/// Measured in a genuine file: hwpx left=1500 → hwp5 ml=3000. Line spacing is not doubled.
#[test]
fn 문단_여백_2배_단위() {
    let xml = r##"<?xml version="1.0"?>
<hh:head xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core">
  <hh:refList>
    <hh:paraProperties>
      <hh:paraPr id="0">
        <hh:align horizontal="LEFT"/>
        <hh:margin>
          <hc:intent value="-2248" unit="HWPUNIT"/>
          <hc:left value="1500" unit="HWPUNIT"/>
          <hc:right value="0" unit="HWPUNIT"/>
          <hc:prev value="1416" unit="HWPUNIT"/>
          <hc:next value="0" unit="HWPUNIT"/>
        </hh:margin>
        <hh:lineSpacing type="PERCENT" value="160" unit="HWPUNIT"/>
      </hh:paraPr>
    </hh:paraProperties>
  </hh:refList>
</hh:head>"##;
    let (header, _) = hwpx::read::header::parse_header(xml).unwrap();
    let ps = &header.para_shapes[0];
    assert_eq!(ps.margin_left, 3000, "left 1500 → ×2");
    assert_eq!(ps.indent, -4496, "intent -2248 → ×2");
    assert_eq!(ps.spacing_top, 1416 * 2, "prev → ×2");
    assert_eq!(ps.line_spacing, 160, "줄간격은 2배 아님");
}

#[test]
fn 목록_정의_idref를_0기반_ir로_정규화() {
    let xml = r#"<hh:head><hh:refList>
      <hh:numberings itemCnt="2">
        <hh:numbering id="7"><hh:paraHead level="1" numFormat="ROMAN_CAPITAL">^1.</hh:paraHead></hh:numbering>
        <hh:numbering id="42"><hh:paraHead level="1" numFormat="HANGUL_SYLLABLE">^1.</hh:paraHead></hh:numbering>
      </hh:numberings>
      <hh:bullets itemCnt="2"><hh:bullet id="9" char="•"/><hh:bullet id="31" char="■"/></hh:bullets>
      <hh:paraProperties itemCnt="4">
        <hh:paraPr id="0"><hh:heading type="NUMBER" idRef="7" level="0"/></hh:paraPr>
        <hh:paraPr id="1"><hh:heading type="NUMBER" idRef="42" level="0"/></hh:paraPr>
        <hh:paraPr id="2"><hh:heading type="BULLET" idRef="9" level="0"/></hh:paraPr>
        <hh:paraPr id="3"><hh:heading type="BULLET" idRef="31" level="0"/></hh:paraPr>
      </hh:paraProperties>
    </hh:refList></hh:head>"#;
    let (header, _) = hwpx::read::header::parse_header(xml).unwrap();
    assert_eq!(header.para_shapes[0].numbering_id, 0);
    assert_eq!(header.para_shapes[1].numbering_id, 1);
    assert_eq!(header.para_shapes[2].numbering_id, 0);
    assert_eq!(header.para_shapes[3].numbering_id, 1);
    assert_eq!(
        header.numbering_levels[0][0].fmt,
        hwp_model::NumFmt::RomanUpper
    );
    assert_eq!(
        header.numbering_levels[1][0].fmt,
        hwp_model::NumFmt::HangulSyllable
    );
    assert_eq!(header.bullet_chars, vec!['•', '■']);
}

/// An undefined idRef occurs in real files: reading goes on with a warning and the first definition.
#[test]
fn 정의되지_않은_목록_idref는_경고_후_폴백() {
    let xml = r#"<hh:head><hh:refList><hh:numberings><hh:numbering id="7"/></hh:numberings><hh:paraProperties><hh:paraPr id="0"><hh:heading type="NUMBER" idRef="42" level="0"/></hh:paraPr></hh:paraProperties></hh:refList></hh:head>"#;
    let (header, warnings) = hwpx::read::header::parse_header(xml).unwrap();
    assert_eq!(header.para_shapes[0].numbering_id, 0, "기본 정의로 폴백");
    assert!(
        warnings.iter().any(|w| w.contains("idRef: 42")),
        "{warnings:?}"
    );
}

/// An OUTLINE heading keeps its raw idRef through a round trip (genuine samples have idRef=0).
#[test]
fn 개요_heading_idref_왕복_보존() {
    let xml = r#"<hh:head><hh:refList><hh:paraProperties itemCnt="1"><hh:paraPr id="0"><hh:heading type="OUTLINE" idRef="0" level="0"/></hh:paraPr></hh:paraProperties></hh:refList></hh:head>"#;
    let (h1, _) = hwpx::read::header::parse_header(xml).unwrap();
    assert_eq!(h1.para_shapes[0].head_type(), 1, "개요형 머리");
    assert_eq!(h1.para_shapes[0].numbering_id, 0, "원시 idRef 유지");

    let out = hwpx::write::header::write_header(&h1, 1, &mut hwp_model::WriteReport::new());
    assert!(
        out.contains(r#"<hh:heading type="OUTLINE" idRef="0" level="0"/>"#),
        "개요 idRef 원시값 재방출: {out}"
    );
    let (h2, _) = hwpx::read::header::parse_header(&out).unwrap();
    assert_eq!(
        h2.para_shapes[0].numbering_id, 0,
        "재읽기에도 드리프트 없음"
    );
}

/// Nested `hh:substFont` must populate FaceName::alt_name and survive HWPX
/// header serialization, rather than being dropped by the flat ref-list parser.
#[test]
fn subst_font_alt_name_round_trip() {
    let xml = r##"<hh:head xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head">
  <hh:refList>
    <hh:fontfaces itemCnt="7">
      <hh:fontface lang="HANGUL" fontCnt="1">
        <hh:font id="0" face="Primary" type="TTF" isEmbedded="0">
          <hh:substFont face="Fallback" type="TTF" isEmbedded="0"/>
        </hh:font>
      </hh:fontface>
    </hh:fontfaces>
  </hh:refList>
</hh:head>"##;
    let (header, warnings) = hwpx::read::header::parse_header(xml).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(header.fonts[0][0].name, "Primary");
    assert_eq!(header.fonts[0][0].alt_name.as_deref(), Some("Fallback"));

    let written = hwpx::write::header::write_header(&header, 1, &mut hwp_model::WriteReport::new());
    assert!(
        written.contains(r#"<hh:substFont face="Fallback"/>"#),
        "{written}"
    );
    let (reread, warnings) = hwpx::read::header::parse_header(&written).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(
        reread.fonts[0][0].alt_name.as_deref(),
        Some("Fallback"),
        "fallback face survives write/read"
    );
}

/// Page-number, hide and new-number controls map to the right ctrl_id and are not dropped.
#[test]
fn 쪽번호_감추기_컨트롤_매핑() {
    let xml = r##"<?xml version="1.0"?>
<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">
  <hp:p paraPrIDRef="0">
    <hp:run charPrIDRef="0"><hp:ctrl>
      <hp:pageNum pos="BOTTOM_CENTER" formatType="DIGIT" sideChar="-"/>
      <hp:newNum num="1" numType="PAGE"/>
    </hp:ctrl></hp:run>
  </hp:p>
  <hp:p paraPrIDRef="0">
    <hp:run charPrIDRef="0"><hp:ctrl>
      <hp:pageHiding hideHeader="1" hideFooter="0" hideMasterPage="0" hideBorder="0" hideFill="0" hidePageNum="1"/>
    </hp:ctrl></hp:run>
  </hp:p>
</hs:sec>"##;
    let (section, _) = hwpx::read::section::parse_section(xml).unwrap();
    let ids0: Vec<[u8; 4]> = section.paragraphs[0]
        .controls
        .iter()
        .map(|c| c.ctrl_id())
        .collect();
    assert!(ids0.contains(b"pgnp"), "pageNum → pgnp: {ids0:?}");
    assert!(ids0.contains(b"nwno"), "newNum → nwno: {ids0:?}");
    let ids1: Vec<[u8; 4]> = section.paragraphs[1]
        .controls
        .iter()
        .map(|c| c.ctrl_id())
        .collect();
    assert!(ids1.contains(b"pghd"), "pageHiding → pghd: {ids1:?}");
    // The writer drops a control without data, so the data must not be empty.
    for p in &section.paragraphs {
        for c in &p.controls {
            if let Control::Generic(g) = c
                && matches!(&g.ctrl_id, b"pgnp" | b"nwno" | b"pghd")
            {
                assert!(!g.data.is_empty(), "{:?} data 비어있음", g.ctrl_id);
            }
        }
    }
}

/// A borderFill `<hh:slash>`/`<hh:backSlash>` whose type is not NONE sets the diagonal direction
/// bits in attr (renderer diagonal_dirs: slash=bit2, backSlash=bit5).
#[test]
fn 테두리채움_대각선_방향_파싱() {
    let xml = r##"<?xml version="1.0"?>
<hh:head xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head">
  <hh:refList>
    <hh:borderFills itemCnt="3">
      <hh:borderFill id="1" threeD="0" shadow="0">
        <hh:slash type="NONE"/><hh:backSlash type="NONE"/>
        <hh:diagonal type="SOLID" width="0.1 mm" color="#000000"/>
      </hh:borderFill>
      <hh:borderFill id="2" threeD="0" shadow="0">
        <hh:slash type="NONE"/><hh:backSlash type="SOLID"/>
        <hh:diagonal type="SOLID" width="0.1 mm" color="#FF0000"/>
      </hh:borderFill>
      <hh:borderFill id="3" threeD="0" shadow="0">
        <hh:slash type="SOLID"/><hh:backSlash type="SOLID"/>
        <hh:diagonal type="SOLID" width="0.1 mm" color="#0000FF"/>
      </hh:borderFill>
    </hh:borderFills>
  </hh:refList>
</hh:head>"##;
    let (header, _) = hwpx::read::header::parse_header(xml).unwrap();
    let bfs = &header.border_fills;
    assert_eq!(bfs.len(), 3);
    // id=1: a diagonal line with direction NONE → no direction bits, not drawn.
    assert_eq!(bfs[0].attr & 0x4, 0, "slash off");
    assert_eq!(bfs[0].attr & 0x20, 0, "backSlash off");
    assert!(bfs[0].diagonal.is_visible(), "대각선 스타일은 SOLID");
    // id=2: backSlash only.
    assert_eq!(bfs[1].attr & 0x4, 0);
    assert_ne!(bfs[1].attr & 0x20, 0, "backSlash on");
    // id=3: both (X).
    assert_ne!(bfs[2].attr & 0x4, 0, "slash on");
    assert_ne!(bfs[2].attr & 0x20, 0, "backSlash on");
}

/// FIDL-01: a `<hc:gradation>` inside a `<hh:borderFill>` with explicit
/// centerX/centerY/step attributes parses into a `BorderFill` whose
/// `gradient` carries those three values; a gradation with no such
/// attributes falls back to the documented default (0, 0, 255).
#[test]
fn border_fill_gradation_center_and_step() {
    let xml = r##"<?xml version="1.0"?>
<hh:head xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core">
  <hh:refList>
    <hh:borderFills itemCnt="2">
      <hh:borderFill id="1" threeD="0" shadow="0">
        <hc:fillBrush><hc:gradation type="LINEAR" angle="90" centerX="30" centerY="70" step="120" colorNum="2" stepCenter="50" alpha="0">
          <hc:color value="#FF0000"/><hc:color value="#0000FF"/>
        </hc:gradation></hc:fillBrush>
      </hh:borderFill>
      <hh:borderFill id="2" threeD="0" shadow="0">
        <hc:fillBrush><hc:gradation type="LINEAR" angle="0" colorNum="2" stepCenter="50" alpha="0">
          <hc:color value="#FF0000"/><hc:color value="#0000FF"/>
        </hc:gradation></hc:fillBrush>
      </hh:borderFill>
    </hh:borderFills>
  </hh:refList>
</hh:head>"##;
    let (header, _) = hwpx::read::header::parse_header(xml).unwrap();
    let bfs = &header.border_fills;
    assert_eq!(bfs.len(), 2);
    let g1 = bfs[0].gradient.as_ref().expect("id=1 has a gradient");
    assert_eq!(g1.center_x, 30);
    assert_eq!(g1.center_y, 70);
    assert_eq!(g1.step, 120);
    let g2 = bfs[1].gradient.as_ref().expect("id=2 has a gradient");
    assert_eq!(g2.center_x, 0);
    assert_eq!(g2.center_y, 0);
    assert_eq!(g2.step, 255);
}

/// GG-17 parses a `<hp:colLine>` child into `ColumnDef.divider`.
#[test]
fn parses_colpr_divider() {
    let xml = r##"<?xml version="1.0"?>
<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">
  <hp:p>
    <hp:run charPrIDRef="0">
      <hp:ctrl><hp:colPr id="" type="BALANCED" layout="LEFT" colCount="2" sameSz="1" sameGap="1417"><hp:colLine type="DOT" width="0.4 mm" color="#FF0000"/></hp:colPr></hp:ctrl>
      <hp:t>본문</hp:t>
    </hp:run>
  </hp:p>
</hs:sec>"##;
    let (section, warnings) = hwpx::read::section::parse_section(xml).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let para = &section.paragraphs[0];
    let Some(Control::Generic(g)) = para.controls.iter().find(|c| c.ctrl_id() == *b"cold") else {
        panic!("expected a cold control");
    };
    let col = g.column_def.as_ref().expect("ColumnDef");
    assert_eq!(col.count, 2);
    assert_eq!(col.kind, 1); // BALANCED
    assert_eq!(col.gap, 1417);
    let d = col.divider.expect("divider");
    assert_eq!(d.line_type, 2, "DOT");
    assert_eq!(d.width, 6, "0.4 mm maps to width index 6");
    assert_eq!(d.color, 0x0000_00FF, "#FF0000 converts to BGR");

    // Every line name, as the COLDEF divider byte Hangul saves for it (#876).
    for (code, name) in [
        "NONE",
        "SOLID",
        "DOT",
        "DASH",
        "DASH_DOT",
        "DASH_DOT_DOT",
        "LONG_DASH",
        "CIRCLE",
        "DOUBLE_SLIM",
        "SLIM_THICK",
        "THICK_SLIM",
        "SLIM_THICK_SLIM",
    ]
    .into_iter()
    .enumerate()
    {
        let named = xml.replace("type=\"DOT\"", &format!("type=\"{name}\""));
        let (section, _) = hwpx::read::section::parse_section(&named).unwrap();
        let read = section.paragraphs[0].controls.iter().find_map(|c| match c {
            Control::Generic(g) => g.column_def.as_ref()?.divider,
            _ => None,
        });
        assert_eq!(
            read.map(|line| usize::from(line.line_type)),
            Some(code),
            "{name}"
        );
    }

    // An empty colPr has no divider and preserves the default document behavior.
    let xml_plain = r##"<?xml version="1.0"?>
<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">
  <hp:p>
    <hp:run charPrIDRef="0">
      <hp:ctrl><hp:colPr id="" type="NEWSPAPER" layout="LEFT" colCount="1" sameSz="1" sameGap="0"/></hp:ctrl>
      <hp:t>본문</hp:t>
    </hp:run>
  </hp:p>
</hs:sec>"##;
    let (section, _) = hwpx::read::section::parse_section(xml_plain).unwrap();
    let Some(Control::Generic(g)) = section.paragraphs[0]
        .controls
        .iter()
        .find(|c| c.ctrl_id() == *b"cold")
    else {
        panic!("expected a cold control");
    };
    assert!(g.column_def.as_ref().unwrap().divider.is_none());
}
