//! 확장 컨트롤(CTRL_HEADER) 모델.
//!
//! M1에서는 표(`tbl `)와 구역 정의(`secd`)를 의미 파싱하고, 나머지는
//! [`GenericControl`]로 보존한다 — 문단 리스트는 텍스트 추출을 위해
//! 종류와 무관하게 재귀 수집한다(셀/글상자/머리말/각주 모두 같은 구조).

use serde::{Deserialize, Serialize};

use crate::ids::BorderFillId;
use crate::opaque::{OpaqueRecord, hex_bytes};
use crate::paragraph::Paragraph;
use crate::units::HwpUnit;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Control {
    /// `secd` — 구역 정의 (PAGE_DEF 등을 자식으로 가짐)
    SectionDef(SectionDef),
    /// `tbl ` — 표
    Table(Table),
    /// `gso `(그림) / `hp:pic` — 이미지 개체
    Picture(Picture),
    /// 그 외 — ctrl_id와 원본을 보존, 문단 리스트는 수집
    Generic(GenericControl),
}

impl Control {
    /// 정방향 ctrl_id (예: b"secd", b"tbl ").
    pub fn ctrl_id(&self) -> [u8; 4] {
        match self {
            Control::SectionDef(_) => *b"secd",
            Control::Table(_) => *b"tbl ",
            Control::Picture(_) => *b"gso ",
            Control::Generic(g) => g.ctrl_id,
        }
    }
}

/// 이미지 개체.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Picture {
    /// 개체 공통 속성 원본 (hwp5: CTRL_HEADER 페이로드, hwpx: 비어 있음)
    #[serde(with = "hex_bytes")]
    pub common_data: Vec<u8>,
    /// The object's instance id when the source keeps it outside `common_data`: the HWPX object
    /// `id` (#831). `None` when `common_data` carries the id (bytes 32..36, HWP 5.0) or the
    /// source has none. Read it through [`crate::object_instance_id`], never directly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<u32>,
    pub width: HwpUnit,
    pub height: HwpUnit,
    /// 글자처럼 취급 여부 (배치 힌트). false면 떠 있는(floating) 개체.
    pub treat_as_char: bool,
    /// z-순서(겹침). hwpx `<hp:pic zOrder>`.
    #[serde(default)]
    pub z_order: u32,
    /// 떠 있는 개체의 세로/가로 오프셋(HWPUNIT). hwpx `<hp:pos vertOffset/horzOffset>`.
    #[serde(default)]
    pub vert_offset: i32,
    #[serde(default)]
    pub horz_offset: i32,
    /// Accessible object description. HWP5 stores this in the GSO common
    /// header description BSTR; HWPX stores it as `hp:shapeComment`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Crop rectangle (left, top, right, bottom) in source-image HWPUNIT
    /// coordinates under the 96 dpi convention. Stored at HWP5 picture byte
    /// 44 and in HWPX `hp:imgClip`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<[f32; 4]>,
    /// Flip mode from HWPX `hp:flip`: 0=none, 1=horizontal, 2=vertical, 3=both.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub flip: u8,
    /// Clockwise-positive rotation in degrees in a y-down coordinate system.
    /// HWP5 derives it from the GSO matrix; HWPX uses `hp:rotationInfo@angle`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f32>,
    /// Brightness (-100..100, 0=unchanged), from HWP5 byte 68 or HWPX `hc:img@bright`.
    #[serde(default, skip_serializing_if = "is_zero_i8")]
    pub brightness: i8,
    /// Contrast (-100..100, 0=unchanged), from HWP5 byte 69 or HWPX `hc:img@contrast`.
    #[serde(default, skip_serializing_if = "is_zero_i8")]
    pub contrast: i8,
    /// Raw HWP5 picture-effect flags (`UINT32` at byte 78). Zero means no
    /// effect. Effects such as shadow and glow (tables 108-116) are parsed
    /// and reported but are not rendered.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub effect_flags: u32,
    /// Raw picture-effect stream from byte 78 through the record end,
    /// including flags and payload. Preserved for reporting and future work.
    #[serde(default, skip_serializing_if = "Vec::is_empty", with = "hex_bytes")]
    pub effects_raw: Vec<u8>,
    /// Floating placement (relations, alignment) of a picture that is not treated as a
    /// character: HWP5 object-common attribute (§4.3.9.1), HWPX `hp:pos`. `None` when the
    /// source carried none (an inline or a synthesized picture, or an HWPX `hp:pos` or
    /// `textWrap` name that is missing or unknown); the offsets stay in
    /// `vert_offset`/`horz_offset` either way. The render layout places a floating picture by
    /// it only where rule B20 admits it (`hwp-render` `gso::b20_plan`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<GsoPlacement>,
    /// Caption (HWP5: LIST_HEADER after common object properties; HWPX: `<hp:caption>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<Caption>,
    /// 바이너리 데이터 참조
    pub bin_ref: BinRef,
    pub extras: Vec<OpaqueRecord>,
}

/// Caption side (HWP section 4.3.9 table 73 bits 0-1 / HWPX `hp:caption@side`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptionSide {
    Left,
    Right,
    Top,
    Bottom,
}

/// Caption text direction (HWP5 LIST_HEADER listflags bits 0-2, table 65 /
/// HWPX `hp:subList@textDirection`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptionDirection {
    Horizontal,
    Vertical,
}

/// Caption for a table, picture, or shape (HWP section 4.3.9 tables 71-73 /
/// HWPX `<hp:caption>`).
///
/// HWP5 stores it as a LIST_HEADER plus paragraphs after common object
/// properties and before the object record (for example TABLE), matching
/// pyhwp `TableCaption`/`GShapeObjectCaption`. HWPX stores it as a
/// `<hp:caption>` child of `<hp:tbl>`, `<hp:pic>`, or a shape element.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Caption {
    pub side: CaptionSide,
    pub direction: CaptionDirection,
    /// Gap between the caption and object frame (HWPUNIT; HWP5 uses HWPUNIT16).
    pub gap: i32,
    /// Caption width in HWPUNIT. `None` means full-size through the outer
    /// margins (HWP5 property bit 2 / HWPX `fullSz="1"`). It is meaningful
    /// only for vertical Left/Right captions (table 72).
    pub width: Option<u32>,
    /// Maximum text extent (object width in table 72), corresponding to HWPX
    /// `hp:caption@lastWidth`. Zero means unknown and writers fall back to the
    /// object width.
    #[serde(default)]
    pub last_width: u32,
    pub paragraphs: Vec<Paragraph>,
}

/// BinData 참조 방식.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum BinRef {
    /// hwp5: BIN_DATA 테이블 ID (1-기반)
    Id(crate::ids::BinDataId),
    /// hwpx: manifest 항목 ID (binaryItemIDRef)
    ItemRef(String),
}

/// hwpx `<hp:secPr>`의 미해석 자식이 저장될 [`SectionDef::secpr_raw_children`]에서
/// `<hp:pagePr>`(의미 파싱되어 페이지 정의로 재방출됨)가 자식 순서상 놓일 자리를
/// 표시하는 센티넬. 실제 XML엔 나타날 수 없는 제어문자 조합이라 원문과 충돌하지 않는다.
/// reader가 이 마커를 삽입하고, writer가 이 자리에서 페이지 정의로부터 생성한 pagePr을
/// 방출한다(원본 자식 순서 보존).
pub const SECPR_PAGEPR_SLOT: &str = "\u{0}pagePr\u{0}";

/// 구역 정의 컨트롤.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SectionDef {
    /// CTRL_HEADER 페이로드 (ctrl_id 이후) — 미해석 보존
    #[serde(with = "hex_bytes")]
    pub data: Vec<u8>,
    /// PAGE_DEF — 용지 크기/여백
    pub page: Option<PageDef>,
    /// FOOTNOTE_SHAPE, PAGE_BORDER_FILL 등 미해석 자식
    pub extras: Vec<OpaqueRecord>,
    /// hwpx `<hp:secPr>`의 미해석 자식(grid/startNum/visibility/lineNumberShape/
    /// footNotePr/endNotePr/pageBorderFill 등)의 원문 XML을 등장 순서대로 보존한다.
    /// pagePr 자리는 [`SECPR_PAGEPR_SLOT`] 마커로 표시된다(페이지 정의에서 재생성).
    /// 비어 있으면(hwp5 출신·구형 IR) writer가 기존 상수 템플릿을 방출한다.
    #[serde(default)]
    pub secpr_raw_children: Vec<String>,
    /// The namespace declarations in scope at an hwpx `<hp:secPr>`, as raw `xmlns:p="uri"`
    /// attributes: the section root's, overridden by the secPr element's own. The children in
    /// [`SectionDef::secpr_raw_children`] are captured without their ancestors, so this keeps
    /// what their prefixes mean in this section (#206). Empty for other origins.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secpr_xmlns: Vec<String>,
    /// hwp5 출신 구역의 각주 모양(FOOTNOTE_SHAPE, 28B) 원본 바이트 — 교차 변환(→hwpx)
    /// 시 상수 대신 실측 footNotePr을 재구성하는 데 쓰는 **병행 사본**이다.
    /// 무손실 identity 게이트의 정본은 여전히 [`SectionDef::extras`]의 Opaque이며,
    /// 이 필드는 그 사본일 뿐 hwp5 재직렬화 경로엔 관여하지 않는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footnote_shape_raw: Option<Vec<u8>>,
    /// hwp5 출신 구역의 미주 모양(FOOTNOTE_SHAPE 태그 공유, 28B) 원본 바이트.
    /// secd 자식 중 **둘째** FOOTNOTE_SHAPE가 미주다(정품 실측 순서: 각주→미주).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endnote_shape_raw: Option<Vec<u8>>,
    /// hwp5 출신 구역의 쪽 테두리/배경(PAGE_BORDER_FILL, 14B) 원본 바이트.
    /// 등장 순서가 곧 BOTH/EVEN/ODD다(구역당 최대 3개, 정품 실측).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub page_border_fills_raw: Vec<Vec<u8>>,
}

/// PAGE_DEF (40바이트) — 용지 정의.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageDef {
    pub width: HwpUnit,
    pub height: HwpUnit,
    pub margin_left: HwpUnit,
    pub margin_right: HwpUnit,
    pub margin_top: HwpUnit,
    pub margin_bottom: HwpUnit,
    pub margin_header: HwpUnit,
    pub margin_footer: HwpUnit,
    pub gutter: HwpUnit,
    /// bit0: 용지 방향(가로), bit1~2: 제책 방법
    pub attr: u32,
}

/// The drawn page. Files store the portrait extent of a landscape page and set attr bit 0: every
/// landscape section Hangul saved in the local corpus does, and Hangul 12.30.0 draws a page whose
/// extent was stored already swapped as a portrait page (#881, rule 07 "Page body: orientation and gutter").
impl PageDef {
    /// Paper width and height as drawn.
    pub fn paper(&self) -> (i32, i32) {
        if self.attr & 1 != 0 {
            (self.height.0, self.width.0)
        } else {
            (self.width.0, self.height.0)
        }
    }

    /// Distance from the left paper edge to the body. Hangul 12.30.0 puts the gutter of a page
    /// bound on the left there, for portrait and landscape paper alike.
    pub fn body_left(&self) -> i32 {
        self.margin_left.0.saturating_add(self.left_gutter())
    }

    /// Width between the side margins of the drawn page, without the left gutter: 42521 for A4
    /// with 5669 margins and a 5669 gutter, 67182 for the same page in landscape. Hangul writes
    /// this value to a header or footer list, and rounds it down to a multiple of 4 for a line.
    pub fn body_width(&self) -> i32 {
        self.paper()
            .0
            .saturating_sub(self.body_left())
            .saturating_sub(self.margin_right.0)
    }

    // ponytail: facing pages and top binding (attr bits 1-2) were not measured, so their gutter
    // takes no room yet. Measure them in Hangul before extending this.
    fn left_gutter(&self) -> i32 {
        if self.attr & 6 == 0 {
            self.gutter.0.max(0)
        } else {
            0
        }
    }
}

/// 개체 공통 속성(gso common)의 배치 정보 — hwpx `<hp:pos>`/`<hp:sz>`/`<hp:outMargin>`/
/// `zOrder`에서 읽어 hwp5 CTRL_HEADER 40바이트 공통 속성으로 합성한다. hwpx 출신 표가
/// 이 정보를 잃으면 writer가 떠 있는(floating) 상수로 덮어써 본문 흐름에서 빠진다.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GsoPlacement {
    /// Treated as a character (attr bit 0). Most genuine tables are true (inline).
    pub treat_as_char: bool,
    /// Affects line spacing (attr bit 2).
    pub affect_line_spacing: bool,
    /// Kept inside the body area, `flowWithText` (attr bit 13).
    pub flow_with_text: bool,
    /// Anchor and object held together, `holdAnchorAndSO` (object-common byte +36).
    pub hold_anchor: bool,
    /// Vertical reference: 0=PAPER, 1=PAGE, 2=PARA (attr bits3-4).
    pub vert_rel_to: u8,
    /// Horizontal reference: 0=PAPER, 1=PAGE, 2=COLUMN, 3=PARA (attr bits8-9).
    pub horz_rel_to: u8,
    /// Vertical alignment (attr bits 5-7).
    pub vert_align: u8,
    /// Horizontal alignment (attr bits 10-12).
    pub horz_align: u8,
    pub vert_offset: i32,
    pub horz_offset: i32,
    pub z_order: i32,
    /// Outer width and height of the object in HWPUNIT (HWPX `<hp:sz>`), more exact than summing
    /// merged cells.
    pub width: i32,
    pub height: i32,
    /// Outer margins: left, right, top, bottom.
    pub out_margins: [u16; 4],
    /// How body text wraps around the object, by name; each format maps its own encoding.
    ///
    /// The HWPX picture reader uses the named `textWrap` attribute. The HWPX chart reader
    /// records the measured floating IN_FRONT_OF_TEXT case for layout. The HWP5 picture reader
    /// uses object-common attribute bits 21-23. Picture writers and the semantic signature
    /// use this value, as does the render layout's B20 eligibility (`gso::b20_plan`, #633).
    /// The default is omitted in JSON IR.
    #[serde(default, skip_serializing_if = "TextWrap::is_default")]
    pub text_wrap: TextWrap,
    /// Explicit settings of the placements [`GsoPlacement::supports_picture_settings`] names.
    /// Missing settings leave native bytes and historical writer defaults in place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture_settings: Option<PicturePositionSettings>,
}

/// The complete settings group, independent of other objects' GSO placement fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PicturePositionSettings {
    pub affect_line_spacing: bool,
    pub flow_with_text: bool,
    pub allow_overlap: bool,
    pub hold_anchor: bool,
    /// Left, right, top and bottom in HWPUNIT.
    pub out_margins: [u16; 4],
}

impl Default for PicturePositionSettings {
    fn default() -> Self {
        Self {
            affect_line_spacing: false,
            flow_with_text: false,
            allow_overlap: true,
            hold_anchor: false,
            out_margins: [0; 4],
        }
    }
}

impl GsoPlacement {
    /// Only the placements measured in genuine HWP/HWPX picture pairs (#705, #880).
    pub fn supports_picture_settings(&self) -> bool {
        !self.treat_as_char
            && matches!(
                (self.vert_rel_to, self.horz_rel_to, self.text_wrap),
                (2, 3, TextWrap::Square | TextWrap::TopAndBottom)
                    | (0, 0, TextWrap::BehindText | TextWrap::InFrontOfText)
                    | (1, 1, TextWrap::BehindText | TextWrap::InFrontOfText)
            )
    }
}

/// The exact HWP5 object-common attribute word the HWP5 writer synthesizes for a floating
/// picture without a placement: PARA/PARA, TOP/LEFT, wrap code 3, Hancom's IN_FRONT_OF_TEXT
/// (#696: a Hancom HWPX resave keeps the picture in front of the text; GM-7). Captioned
/// pictures set bit 29 on this word. Recognizers compare against this constant and
/// [`HWP5_LEGACY_GENERATED_FLOATING_PICTURE_ATTR`] and never rebuild either from a placement,
/// because a re-read derives the placement from the same word. Older captioned files may lack
/// bit 29; the recognizer accepts that form while new writes set it.
pub const HWP5_GENERATED_FLOATING_PICTURE_ATTR: u32 = 0x046a_4310;

/// Object-common attribute bit set when an HWP5 object has a caption.
const HWP5_CAPTION_OBJECT_ATTR_BIT: u32 = 1 << 29;

/// The word the HWP5 writer used before #696 (wrap code 5, which Hancom draws in front of the
/// text in the `.hwp` but saves to HWPX as TOP_AND_BOTTOM). Files written with it stay
/// byte-identical on re-serialization and are still recognized as the writer's own default.
pub const HWP5_LEGACY_GENERATED_FLOATING_PICTURE_ATTR: u32 = 0x04aa_4310;

/// Instance IDs the HWP5 writer assigns to pictures it synthesizes (its allocator's range; the
/// picture record IDs are these with bit 20 set).
pub const HWP5_GENERATED_PICTURE_INSTANCE_IDS: core::ops::Range<u32> = 0x3000_0000..0x3010_0000;

/// True when `picture.common_data` is byte for byte the object-common header the HWP5 writer
/// synthesized for a floating picture without a placement **before #696**: the attribute word
/// is [`HWP5_LEGACY_GENERATED_FLOATING_PICTURE_ATTR`] (wrap code 5, compared with the constant,
/// never rebuilt from a placement), with or without bit 29 when a caption is present, followed by
/// the picture's own offsets, size and z-order, zero margins, an instance ID in
/// [`HWP5_GENERATED_PICTURE_INSTANCE_IDS`], a zero field and the description BSTR, with no
/// trailing bytes, and any `placement` writes back to that same word, so an edited relation,
/// alignment or wrap does not pass (rule B20, #633).
///
/// Legacy-only by design: this is the B20 HWPX-exemption check, which lets the HWPX writer
/// stamp the legacy code 5 as IN_FRONT_OF_TEXT without a loss. The current default word
/// [`HWP5_GENERATED_FLOATING_PICTURE_ATTR`] is a named wrap (code 3) that needs no exemption,
/// so it does not pass here. Callers that must recognize the writer's default under either
/// word use [`is_hwp5_writer_floating_picture_header`].
///
/// This checks the header only. The HWP5 writer's full proof
/// (`hwp5::write::is_materialized_generated_picture`) also rebuilds the picture extras from
/// the media bytes, which a crate without hwp5 cannot do. The extras do not carry the wrap
/// mode, so the HWPX writer uses this header check alone.
pub fn is_hwp5_generated_floating_picture_header(picture: &Picture) -> bool {
    generated_floating_picture_header_with(picture, HWP5_LEGACY_GENERATED_FLOATING_PICTURE_ATTR)
}

/// True when `picture.common_data` is the HWP5 writer's generated floating header with either
/// default word, the current [`HWP5_GENERATED_FLOATING_PICTURE_ATTR`] or the pre-#696
/// [`HWP5_LEGACY_GENERATED_FLOATING_PICTURE_ATTR`], under the same exact-bytes conditions as
/// [`is_hwp5_generated_floating_picture_header`]. A captioned picture may have bit 29 set, as
/// current writes do, or clear, as older writes did; an uncaptioned picture must have it clear.
/// HWP output uses it to treat either as the writer's own placement-less default;
/// HWPX loss exemption needs only the legacy word, since the current one is a named wrap.
pub fn is_hwp5_writer_floating_picture_header(picture: &Picture) -> bool {
    generated_floating_picture_header_with(picture, HWP5_GENERATED_FLOATING_PICTURE_ATTR)
        || generated_floating_picture_header_with(
            picture,
            HWP5_LEGACY_GENERATED_FLOATING_PICTURE_ATTR,
        )
}

fn generated_floating_picture_header_with(picture: &Picture, word: u32) -> bool {
    if picture.treat_as_char {
        return false;
    }
    let common = &picture.common_data;
    let description: Vec<u16> = picture
        .description
        .as_deref()
        .map(|d| d.encode_utf16().collect())
        .unwrap_or_default();
    let Ok(description_len) = u16::try_from(description.len()) else {
        return false;
    };
    if common.len() != 42 + description.len() * 2 {
        return false;
    }
    let instance_id = u32::from_le_bytes([common[32], common[33], common[34], common[35]]);
    if !HWP5_GENERATED_PICTURE_INSTANCE_IDS.contains(&instance_id) {
        return false;
    }
    let actual_word = u32::from_le_bytes(common[..4].try_into().unwrap());
    let captioned_word =
        picture.caption.is_some() && actual_word == (word | HWP5_CAPTION_OBJECT_ATTR_BIT);
    if actual_word != word && !captioned_word {
        return false;
    }
    let mut expected = Vec::with_capacity(common.len());
    expected.extend_from_slice(&actual_word.to_le_bytes());
    expected.extend_from_slice(&picture.vert_offset.to_le_bytes());
    expected.extend_from_slice(&picture.horz_offset.to_le_bytes());
    expected.extend_from_slice(&picture.width.0.to_le_bytes());
    expected.extend_from_slice(&picture.height.0.to_le_bytes());
    expected.extend_from_slice(&picture.z_order.to_le_bytes());
    expected.extend_from_slice(&[0u8; 8]);
    expected.extend_from_slice(&instance_id.to_le_bytes());
    expected.extend_from_slice(&0u32.to_le_bytes());
    expected.extend_from_slice(&description_len.to_le_bytes());
    for unit in description {
        expected.extend_from_slice(&unit.to_le_bytes());
    }
    // A placement, when present, must also be the default: the HWPX writer writes the JSON
    // placement, so an edited relation, alignment or wrap is not our default even though the
    // stored header still is. A missing placement passes.
    *common == expected
        && picture.placement.as_ref().is_none_or(|p| {
            apply_picture_placement(actual_word, p) == actual_word
                && p.picture_settings
                    .is_none_or(|settings| settings == PicturePositionSettings::default())
        })
}

/// Text wrap mode of a floating object (rule B20, #633).
///
/// The four named modes are established by Hancom-saved files. Each HWP5 code comes from
/// object-common attribute bits 21-23 paired with the HWPX `textWrap` of the same object:
/// SQUARE 0, TOP_AND_BOTTOM 1, BEHIND_TEXT 2, IN_FRONT_OF_TEXT 3. TOP_AND_BOTTOM is also in a
/// genuine HWP/HWPX pair; the other three come from Hancom resaves of our probes. TIGHT and
/// THROUGH are OWPML names with no measured HWP5 code (Hancom stored both as SQUARE), and HWP5
/// codes 4-7 have no measured meaning: those are kept as read and never treated as a named mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TextWrap {
    #[default]
    Square,
    TopAndBottom,
    BehindText,
    InFrontOfText,
    /// OWPML `TIGHT`: no measured HWP5 code.
    Tight,
    /// OWPML `THROUGH`: no measured HWP5 code.
    Through,
    /// An HWP5 code 4-7 with no measured meaning, kept as read.
    Hwp5Code(u8),
}

impl TextWrap {
    /// The serde skip predicate: true for the default (SQUARE).
    pub fn is_default(&self) -> bool {
        *self == TextWrap::default()
    }
}

/// The relation and alignment codes a floating picture's placement may hold (rule B20, #633):
/// exactly the ones both readers produce. The HWPX reader names vertical PAPER/PAGE/PARA (0-2),
/// horizontal PAPER/PAGE/COLUMN/PARA (0-3) and alignment TOP/LEFT, CENTER, BOTTOM/RIGHT (0-2);
/// the HWP5 reader keeps a placement only within the same ranges and drops it otherwise. JSON
/// IR is checked against this by `new` before it writes either format, so the writers never
/// see another value.
pub fn picture_relations_named(p: &GsoPlacement) -> bool {
    p.vert_rel_to <= 2 && p.horz_rel_to <= 3 && p.vert_align <= 2 && p.horz_align <= 2
}

/// Object-common attribute bits (§4.3.9.1 table 70) a floating picture's placement owns:
/// vertical relation 3-4, vertical alignment 5-7, horizontal relation 8-9, horizontal
/// alignment 10-12 and text wrap 21-23.
pub const PICTURE_PLACEMENT_ATTR_BITS: u32 = 0x1ff8 | (0x7 << 21);

/// The HWP5 wrap code a text wrap is stored as, or None for a mode with no measured HWP5 code
/// (TIGHT, THROUGH) or a `Hwp5Code(n)` outside the 4-7 range no reader produces. Codes 0-3 are
/// the ones Hancom writes (rule B20, #633); `Hwp5Code(n)` is a code kept as read and is stored
/// as is, but never masked into a different code.
pub fn hwp5_wrap_code(wrap: TextWrap) -> Option<u32> {
    match wrap {
        TextWrap::Square => Some(0),
        TextWrap::TopAndBottom => Some(1),
        TextWrap::BehindText => Some(2),
        TextWrap::InFrontOfText => Some(3),
        TextWrap::Hwp5Code(code) if (4..=7).contains(&code) => Some(u32::from(code)),
        TextWrap::Hwp5Code(_) | TextWrap::Tight | TextWrap::Through => None,
    }
}

/// The text wrap stored in attribute bits 21-23 (the inverse of [`hwp5_wrap_code`]).
pub fn hwp5_wrap_from_attr(attr: u32) -> TextWrap {
    match (attr >> 21) & 0x7 {
        0 => TextWrap::Square,
        1 => TextWrap::TopAndBottom,
        2 => TextWrap::BehindText,
        3 => TextWrap::InFrontOfText,
        code => TextWrap::Hwp5Code(code as u8),
    }
}

/// The placement the HWP5 reader derives for a picture from its object-common bytes (rule
/// B20, #633): none for an inline picture (bit 0), a header shorter than the 24-byte fixed part,
/// or a relation or alignment code with no name. The reader and the `.hwp` check for pictures
/// kept as raw records both call this, so they cannot drift apart.
pub fn picture_placement_from_common_data(common: &[u8]) -> Option<GsoPlacement> {
    if common.len() < 24 {
        return None;
    }
    let attr = u32::from_le_bytes([common[0], common[1], common[2], common[3]]);
    if attr & 1 != 0 {
        return None;
    }
    let mut placement = picture_placement_from_attr(attr)?;
    if placement.supports_picture_settings() && has_measured_picture_header(common) {
        placement.picture_settings = Some(PicturePositionSettings {
            affect_line_spacing: attr & (1 << 2) != 0,
            flow_with_text: attr & (1 << 13) != 0,
            allow_overlap: attr & (1 << 14) != 0,
            hold_anchor: common[36] != 0,
            out_margins: std::array::from_fn(|index| {
                let start = 24 + index * 2;
                u16::from_le_bytes([common[start], common[start + 1]])
            }),
        });
    }
    Some(placement)
}

fn has_measured_picture_header(common: &[u8]) -> bool {
    common.len() >= 42 && common[36] <= 1
}

/// Apply measured picture settings to a full common header, preserving other bits and bytes.
pub fn apply_picture_settings(common: &mut [u8], placement: &GsoPlacement) {
    let Some(settings) = placement.picture_settings else {
        return;
    };
    if !placement.supports_picture_settings()
        || !has_measured_picture_header(common)
        || common[0] & 1 != 0
    {
        return;
    }
    const MASK: u32 = (1 << 2) | (1 << 13) | (1 << 14);
    let attr = u32::from_le_bytes(common[..4].try_into().expect("full common header"));
    let attr = (attr & !MASK)
        | (u32::from(settings.affect_line_spacing) << 2)
        | (u32::from(settings.flow_with_text) << 13)
        | (u32::from(settings.allow_overlap) << 14);
    common[..4].copy_from_slice(&attr.to_le_bytes());
    for (slot, margin) in common[24..32]
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(settings.out_margins)
    {
        *slot = margin.to_le_bytes();
    }
    common[36] = u8::from(settings.hold_anchor);
}

/// The object-common bytes the HWP5 writer emits for a picture that has its own header
/// (`common_data` non-empty), rule B20 (#633). Only a floating picture with a `placement`
/// takes its position from the JSON: its offsets are written (@4 vertical, @8 horizontal; a
/// missing JSON offset is 0, its JSON default) and, when `with_placement` is set, its
/// placement is applied to the attribute word. Any other picture (inline, or floating without
/// a `placement`) keeps `common_data` unchanged, as on main. The writer and the `.hwp` check in
/// `new` both call this; the check passes `with_placement: false` for the header before the
/// edit, so both sides carry the same offsets. An empty `common_data` gives an empty result:
/// the writer then builds a minimal header of its own.
pub fn hwp5_picture_header(picture: &Picture, with_placement: bool) -> Vec<u8> {
    let mut common = picture.common_data.clone();
    let Some(placement) = picture
        .placement
        .as_ref()
        .filter(|_| !picture.treat_as_char)
    else {
        return common;
    };
    if common.len() >= 12 {
        common[4..8].copy_from_slice(&picture.vert_offset.to_le_bytes());
        common[8..12].copy_from_slice(&picture.horz_offset.to_le_bytes());
    }
    if with_placement && common.len() >= 4 {
        let word = u32::from_le_bytes([common[0], common[1], common[2], common[3]]);
        let applied = apply_picture_placement(word, placement);
        common[..4].copy_from_slice(&applied.to_le_bytes());
        apply_picture_settings(&mut common, placement);
    }
    common
}

/// The placement the HWP5 reader derives from a floating picture's attribute word: its
/// relations, alignment and wrap, or None when a relation or alignment code is outside
/// [`picture_relations_named`] (rule B20, #633).
pub fn picture_placement_from_attr(attr: u32) -> Option<GsoPlacement> {
    let p = GsoPlacement {
        vert_rel_to: ((attr >> 3) & 0x3) as u8,
        horz_rel_to: ((attr >> 8) & 0x3) as u8,
        vert_align: ((attr >> 5) & 0x7) as u8,
        horz_align: ((attr >> 10) & 0x7) as u8,
        text_wrap: hwp5_wrap_from_attr(attr),
        ..Default::default()
    };
    picture_relations_named(&p).then_some(p)
}

/// Writes a floating picture's relations, alignment and wrap into an attribute word and leaves
/// every other bit as it was (rule B20, #633). TIGHT and THROUGH have no HWP5 code and are
/// stored as SQUARE (what Hancom stored for both); the caller reports that. For a word the
/// reader derived `p` from, the result is the same word.
pub fn apply_picture_placement(attr: u32, p: &GsoPlacement) -> u32 {
    let wrap = hwp5_wrap_code(p.text_wrap).unwrap_or(0);
    (attr & !PICTURE_PLACEMENT_ATTR_BITS)
        | ((wrap & 0x7) << 21)
        | (u32::from(p.vert_rel_to & 0x3) << 3)
        | (u32::from(p.vert_align & 0x7) << 5)
        | (u32::from(p.horz_rel_to & 0x3) << 8)
        | (u32::from(p.horz_align & 0x7) << 10)
}

impl GsoPlacement {
    /// Synthesizes the HWP5 object-common attr word. The high half keeps the observed
    /// constants (0x080a: widthRelTo/heightRelTo=ABSOLUTE) and encodes the placement's
    /// text wrap in bits 21-23 via [`hwp5_wrap_code`] (#802, rule B20). A wrap with no
    /// measured HWP5 code (TIGHT, THROUGH) is stored as SQUARE, as Hancom stored them.
    pub fn synth_attr(&self) -> u32 {
        let mut low: u32 = 0;
        low |= u32::from(self.treat_as_char); // bit0
        low |= u32::from(self.affect_line_spacing) << 2; // bit2
        low |= (u32::from(self.vert_rel_to) & 0x3) << 3; // bits3-4
        low |= (u32::from(self.vert_align) & 0x7) << 5; // bits5-7
        low |= (u32::from(self.horz_rel_to) & 0x3) << 8; // bits8-9
        low |= (u32::from(self.horz_align) & 0x7) << 10; // bits10-12
        low |= u32::from(self.flow_with_text) << 13; // bit13
        let wrap = hwp5_wrap_code(self.text_wrap).unwrap_or(0);
        0x080a_0000 | ((wrap & 0x7) << 21) | low
    }
}

/// Serialize-only helper for [`Table::placement`]: `GsoPlacement` omits the default
/// `text_wrap` on serialization, but a table placement must always write it, SQUARE
/// included, so a JSON IR round trip keeps a SQUARE table distinct from a missing field.
mod table_placement {
    use super::GsoPlacement;
    use serde::{Serialize, Serializer};

    pub fn serialize<S>(placement: &Option<GsoPlacement>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match placement {
            Some(p) => {
                let mut value = serde_json::to_value(p).map_err(serde::ser::Error::custom)?;
                value["text_wrap"] =
                    serde_json::to_value(p.text_wrap).map_err(serde::ser::Error::custom)?;
                value.serialize(serializer)
            }
            None => serializer.serialize_none(),
        }
    }
}

/// Deserialize shadow for [`Table`]: the same fields, but `placement` stays a raw JSON value so
/// the conversion can see `common_data` alongside it. 2.8.0 JSON IR of an .hwp table omitted
/// `text_wrap`, and the wrap lives in the `common_data` attr word (bits 21-23). A missing
/// `text_wrap` therefore recovers from that word when `common_data` carries one; only a table
/// without `common_data` falls back to the TOP_AND_BOTTOM default. An explicit `text_wrap` wins.
/// `#[doc(hidden)]`: not part of the IR surface, so the verbatim-field closure does not
/// classify its fields separately from `Table`'s.
#[derive(Deserialize)]
#[doc(hidden)]
struct TableShadow {
    #[serde(with = "hex_bytes")]
    common_data: Vec<u8>,
    #[serde(default)]
    instance_id: Option<u32>,
    #[serde(default)]
    placement: Option<serde_json::Value>,
    attr: u32,
    rows: u16,
    cols: u16,
    cell_spacing: u16,
    inner_margins: [u16; 4],
    row_cell_counts: Vec<u16>,
    border_fill: BorderFillId,
    #[serde(with = "hex_bytes")]
    table_tail: Vec<u8>,
    cells: Vec<Cell>,
    #[serde(default)]
    caption: Option<Caption>,
    extras: Vec<OpaqueRecord>,
}

impl TryFrom<TableShadow> for Table {
    type Error = serde_json::Error;

    fn try_from(shadow: TableShadow) -> Result<Self, Self::Error> {
        let TableShadow {
            common_data,
            instance_id,
            placement: raw_placement,
            attr,
            rows,
            cols,
            cell_spacing,
            inner_margins,
            row_cell_counts,
            border_fill,
            table_tail,
            cells,
            caption,
            extras,
        } = shadow;
        let placement = match raw_placement {
            None => None,
            Some(value) => {
                let had_text_wrap = value.get("text_wrap").is_some();
                let mut placement: GsoPlacement = serde_json::from_value(value)?;
                if !had_text_wrap {
                    placement.text_wrap = if common_data.len() >= 4 {
                        hwp5_wrap_from_attr(u32::from_le_bytes([
                            common_data[0],
                            common_data[1],
                            common_data[2],
                            common_data[3],
                        ]))
                    } else {
                        TextWrap::TopAndBottom
                    };
                }
                Some(placement)
            }
        };
        Ok(Table {
            common_data,
            instance_id,
            placement,
            attr,
            rows,
            cols,
            cell_spacing,
            inner_margins,
            row_cell_counts,
            border_fill,
            table_tail,
            cells,
            caption,
            extras,
        })
    }
}

/// 표 컨트롤.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "TableShadow")]
pub struct Table {
    /// CTRL_HEADER 페이로드 (개체 공통 속성) — 미해석 보존
    #[serde(with = "hex_bytes")]
    pub common_data: Vec<u8>,
    /// The object's instance id when the source keeps it outside `common_data`: the HWPX object
    /// `id` (#831). `None` when `common_data` carries the id (bytes 32..36, HWP 5.0) or the
    /// source has none. Read it through [`crate::object_instance_id`], never directly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<u32>,
    /// Placement: read from the start tag of an HWPX table, or derived from the `common_data`
    /// of an HWP5 table when that holds at least 24 bytes (None when it is shorter).
    /// Serialization always writes `text_wrap`, SQUARE included, so a JSON IR round trip keeps
    /// a SQUARE table distinct; a missing `text_wrap` on read is recovered from `common_data`
    /// (see [`TableShadow`]). None is written as `null`, as 2.8.0 did.
    #[serde(default, serialize_with = "table_placement::serialize")]
    pub placement: Option<GsoPlacement>,
    pub attr: u32,
    pub rows: u16,
    pub cols: u16,
    pub cell_spacing: u16,
    /// 안쪽 여백 (왼/오른/위/아래)
    pub inner_margins: [u16; 4],
    /// 행별 셀 개수 (실측: 스펙의 "Row Size"는 행 높이가 아니라 셀 수)
    pub row_cell_counts: Vec<u16>,
    pub border_fill: BorderFillId,
    /// TABLE 레코드의 나머지 (영역 속성 등)
    #[serde(with = "hex_bytes")]
    pub table_tail: Vec<u8>,
    /// 셀 목록 (LIST_HEADER 등장 순서 — 행 우선)
    pub cells: Vec<Cell>,
    /// Caption (HWP5 LIST_HEADER before TABLE; HWPX `<hp:caption>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<Caption>,
    pub extras: Vec<OpaqueRecord>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cell {
    /// Raw LIST_HEADER attribute bits, preserved on HWP5 round trips.
    #[serde(default)]
    pub list_attr: u32,
    pub col: u16,
    pub row: u16,
    pub col_span: u16,
    pub row_span: u16,
    pub width: HwpUnit,
    pub height: HwpUnit,
    /// Stored left, right, top and bottom margins. Use Table::cell_margins for layout.
    pub margins: [u16; 4],
    pub border_fill: BorderFillId,
    /// LIST_HEADER 페이로드 중 미해석 부분
    #[serde(with = "hex_bytes")]
    pub header_tail: Vec<u8>,
    pub paragraphs: Vec<Paragraph>,
    /// Set for the time of an edit only.
    #[serde(skip)]
    pub origin: CellOrigin,
}

/// The cell of the document before an edit that a cell comes from, and the width its text had there
/// (#1069). An edit moves cells to other places, and equal text does not tell two of them apart. It
/// follows a cell through the edit, is never written, and no comparison of two cells sees it.
#[derive(Debug, Clone, Default)]
pub struct CellOrigin {
    /// The number of the source cell and the width of its text.
    source: Option<(u32, i32)>,
    /// From [`mark_cell_origins`] to [`drop_stale_cell_lines`].
    in_batch: bool,
    before_column: Option<(std::sync::Arc<ColumnsBefore>, CellBefore)>,
}

/// The columns of a table before the first one was added to it in a batch.
#[derive(Debug, Clone)]
struct ColumnsBefore {
    /// The former place of each column of today, none for an added one.
    places: Vec<Option<u16>>,
    widths: Vec<i32>,
}

/// The stored width, the column and the span a cell had with those columns.
type CellBefore = (HwpUnit, u16, u16);

impl CellOrigin {
    /// Whether the cell is part of an edit that ends with [`drop_stale_cell_lines`].
    pub fn in_batch(&self) -> bool {
        self.in_batch
    }
}

impl PartialEq for CellOrigin {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// Table page-break policy (`Table.attr` bits 0-1, HWPX `pageBreak`).
///
/// The mapping is preserved by the HWP/HWPX readers and writers. Renderer
/// behavior still requires comparison with a Hancom Office oracle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TablePageBreak {
    /// Keep the table together when it fits on one page.
    None,
    /// Split at table row boundaries.
    Table,
    /// Allow cell splitting (currently rendered at row boundaries).
    Cell,
}

impl Table {
    /// Returns the page-break policy (`attr` bits 0-1).
    pub fn page_break_policy(&self) -> TablePageBreak {
        match self.attr & 0x3 {
            1 => TablePageBreak::Table,
            2 => TablePageBreak::Cell,
            _ => TablePageBreak::None,
        }
    }

    /// Returns whether leading header rows repeat (`attr` bit 2).
    pub fn repeat_header(&self) -> bool {
        self.attr & 0x4 != 0
    }
}

/// Inner cell margins (HWPUNIT: left, right, top, bottom) Hangul applies when neither the cell
/// nor its table states one.
pub const DEFAULT_CELL_MARGINS: [u16; 4] = [510, 510, 141, 141];

impl Table {
    /// The inner margins a cell of this table inherits: the table's own side values, with the
    /// `0xffff` sentinel on one side falling back to that side of [`DEFAULT_CELL_MARGINS`]. A
    /// stated zero is a zero (#893). A table that omits the values carries
    /// [`DEFAULT_CELL_MARGINS`] itself, so readers need no second convention.
    pub fn default_cell_margins(&self) -> [u16; 4] {
        std::array::from_fn(|i| {
            if self.inner_margins[i] == u16::MAX {
                DEFAULT_CELL_MARGINS[i]
            } else {
                self.inner_margins[i]
            }
        })
    }

    /// The margins `cell` actually has inside this table (HWPUNIT: left, right, top, bottom).
    ///
    /// A clear own-margin flag ignores even nonzero stored margins (#878). With the
    /// flag set, only 0xffff inherits a side. Preserve the raw values for identity writes.
    pub fn cell_margins(&self, cell: &Cell) -> [u16; 4] {
        cell.resolved_margins(self.default_cell_margins())
    }

    /// The width Hangul lays each cell out at (#1022): that of its columns, or its own stored width
    /// where that is larger or a column's width is not known. A column is as wide as the widest of
    /// its cells that span one column.
    pub fn cell_widths(&self) -> Vec<i32> {
        let mut columns: Vec<i32> = Vec::new();
        // A cell outside the declared grid belongs to no column of the table.
        let single =
            |cell: &&Cell| cell.col_span == 1 && cell.col < self.cols && cell.row < self.rows;
        for cell in self.cells.iter().filter(single) {
            let col = usize::from(cell.col);
            if columns.len() <= col {
                columns.resize(col + 1, 0);
            }
            columns[col] = cell.width.0.max(columns[col]);
        }
        // The width and the number of unknown columns before each column edge, so that a merged cell
        // costs two lookups however many columns it spans.
        let mut edges = vec![(0i64, 0usize)];
        let (mut sum, mut unknown) = (0, 0);
        for width in columns {
            sum += i64::from(width);
            unknown += usize::from(width <= 0);
            edges.push((sum, unknown));
        }
        let width = |cell: &Cell| {
            let first = usize::from(cell.col);
            let last = first + usize::from(cell.col_span.max(1));
            let columns = match (edges.get(first), edges.get(last)) {
                // A file can state any i32 as the width.
                (Some(first), Some(last)) if first.1 == last.1 => {
                    i32::try_from(last.0 - first.0).unwrap_or(i32::MAX)
                }
                _ => 0,
            };
            cell.width.0.max(columns)
        };
        self.cells.iter().map(width).collect()
    }

    /// The width between the left and right margins of each cell, the one its text is laid out in
    /// (#1022). It depends on the table's margins and on the other cells of its columns too, so an
    /// edit of another row can change it.
    pub fn cell_text_widths(&self) -> Vec<i32> {
        let defaults = self.default_cell_margins();
        let cells = self.cells.iter().zip(self.cell_widths());
        cells
            .map(|(cell, width)| {
                // The margins are resolved on a copy: identity writes need the stored ones.
                let margins = cell.resolved_margins(defaults);
                width
                    .saturating_sub(i32::from(margins[0]) + i32::from(margins[1]))
                    .max(1)
            })
            .collect()
    }

    /// For each cell of `edited`, the cell of this table it comes from and whether its text has the
    /// same width in both. The cells of a document without [`mark_cell_origins`] are paired by
    /// position.
    pub fn sources_of(&self, edited: &Table) -> Vec<Option<(&Cell, bool)>> {
        let first = self.cells.first().and_then(|cell| cell.origin.source);
        let widths = self.cell_text_widths();
        (edited.cells.iter().zip(edited.cell_text_widths()))
            .enumerate()
            .map(|(at, (cell, width))| {
                let at = match (first, cell.origin.source) {
                    (Some((first, _)), origin) => origin?.0.checked_sub(first)? as usize,
                    (None, _) => at,
                };
                Some((self.cells.get(at)?, widths[at] == width))
            })
            .collect()
    }

    /// Notes the cells before `count` columns are added at `at`, in a batch. Columns share the width of
    /// the table in whole units, so deleting them again would leave the others some units off (#1069).
    /// `widths` are those of the columns.
    pub fn note_added_columns(&mut self, at: u16, count: u16, widths: Vec<i32>) {
        if self.cells.iter().all(|c| c.origin.before_column.is_none()) {
            if !self.cells.iter().any(|c| c.origin.in_batch) {
                return;
            }
            let columns = std::sync::Arc::new(ColumnsBefore {
                places: (0..self.cols).map(Some).collect(),
                widths,
            });
            for cell in &mut self.cells {
                let before = (cell.width, cell.col, cell.col_span);
                cell.origin.before_column = Some((columns.clone(), before));
            }
        }
        self.change_places(|places| {
            places.splice(
                usize::from(at)..usize::from(at),
                vec![None; usize::from(count)],
            );
        });
    }

    /// Notes that the column at `at` is gone. When it was the last of the added ones and no other
    /// went, each cell gets its stored width back. A cell with other columns than then, or a new one,
    /// takes the width of its columns.
    pub fn note_deleted_column(&mut self, at: u16) {
        let Some(columns) = self.change_places(|places| {
            places.remove(usize::from(at));
        }) else {
            return;
        };
        let same = (columns.places.iter().zip(0..)).all(|(&place, now)| place == Some(now));
        if !same || columns.places.len() != columns.widths.len() {
            return;
        }
        let before = |cell: &Cell| {
            let (_, (width, col, span)) = cell.origin.before_column.as_ref()?;
            ((*col, *span) == (cell.col, cell.col_span)).then_some(*width)
        };
        let mut single = vec![None; columns.widths.len()];
        for cell in self.cells.iter().filter(|cell| cell.col_span == 1) {
            let column = &mut single[usize::from(cell.col)];
            *column = before(cell).map(|width| width.0).max(*column);
        }
        for cell in &mut self.cells {
            cell.width = before(cell).unwrap_or_else(|| {
                let columns = single.iter().zip(&columns.widths).skip(cell.col.into());
                let widths = columns.take(cell.col_span.into());
                HwpUnit(widths.map(|(single, width)| single.unwrap_or(*width)).sum())
            });
        }
        self.forget_columns();
    }

    fn change_places(
        &mut self,
        change: impl FnOnce(&mut Vec<Option<u16>>),
    ) -> Option<std::sync::Arc<ColumnsBefore>> {
        let mut noted = self
            .cells
            .iter()
            .filter_map(|c| c.origin.before_column.as_ref());
        let mut columns = ColumnsBefore::clone(&noted.next()?.0);
        change(&mut columns.places);
        let columns = std::sync::Arc::new(columns);
        for cell in &mut self.cells {
            if let Some((noted, _)) = &mut cell.origin.before_column {
                *noted = columns.clone();
            }
        }
        Some(columns)
    }

    /// Forgets the noted columns: another change gave them new widths.
    pub fn forget_columns(&mut self) {
        for cell in &mut self.cells {
            cell.origin.before_column = None;
        }
    }
}

/// Marks every cell with its place and the width of its text, before the first edit of a batch. The
/// cells of one table get consecutive numbers.
pub fn mark_cell_origins(doc: &mut crate::Document) {
    fn mark(paragraphs: &mut [Paragraph], next: &mut u32) {
        for control in paragraphs.iter_mut().flat_map(|para| &mut para.controls) {
            if let Control::Table(table) = control {
                let widths = table.cell_text_widths();
                for (cell, width) in table.cells.iter_mut().zip(widths) {
                    cell.origin = CellOrigin {
                        source: Some((*next, width)),
                        in_batch: true,
                        before_column: None,
                    };
                    *next = next.saturating_add(1);
                }
            }
            for list in crate::memo::nested_paragraph_lists_mut(control) {
                mark(list, next);
            }
        }
    }
    let mut next = 0;
    for section in &mut doc.sections {
        mark(&mut section.paragraphs, &mut next);
    }
}

/// Drops the saved lines of each marked cell whose text has another width than before the edit
/// (#1069). A change of rows, columns or styles does that to cells it does not touch, because the
/// widest cell of a column sets its width. Call it once after the last edit of a batch: a later edit
/// can give a cell its first width back. The batch ends here; the cells keep their sources.
pub fn drop_stale_cell_lines(doc: &mut crate::Document) {
    fn drop_lines(paragraphs: &mut [Paragraph]) {
        for control in paragraphs.iter_mut().flat_map(|para| &mut para.controls) {
            if let Control::Table(table) = control {
                let widths = table.cell_text_widths();
                for (cell, width) in table.cells.iter_mut().zip(widths) {
                    cell.origin.in_batch = false;
                    cell.origin.before_column = None;
                    if (cell.origin.source).is_some_and(|(_, before)| before != width) {
                        for para in &mut cell.paragraphs {
                            para.line_segs.clear();
                        }
                    }
                }
            }
            for list in crate::memo::nested_paragraph_lists_mut(control) {
                drop_lines(list);
            }
        }
    }
    for section in &mut doc.sections {
        drop_lines(&mut section.paragraphs);
    }
}

impl Cell {
    /// HWP5 cell LIST_HEADER attribute bit 16, HWPX hp:tc@hasMargin (#878).
    pub const OWN_MARGIN: u32 = 1 << 16;

    pub fn has_own_margin(&self) -> bool {
        self.list_attr & Self::OWN_MARGIN != 0
    }

    /// Apply the cell's margin policy to the table's resolved defaults.
    pub fn resolved_margins(&self, defaults: [u16; 4]) -> [u16; 4] {
        if !self.has_own_margin() {
            return defaults;
        }
        std::array::from_fn(|i| match self.margins[i] {
            u16::MAX => defaults[i],
            value => value,
        })
    }

    /// Returns whether this is a header cell (`list_attr` bit 18).
    pub fn is_header(&self) -> bool {
        self.list_attr & (1 << 18) != 0
    }

    /// Returns vertical alignment (`list_attr` bits 5-6).
    pub fn vert_align(&self) -> u8 {
        ((self.list_attr >> 5) & 0x3) as u8
    }
}

/// 의미 파싱하지 않는 컨트롤 (머리말/꼬리말/각주/글상자/필드 등).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GenericControl {
    /// 정방향 ctrl_id (예: b"gso ", b"head")
    pub ctrl_id: [u8; 4],
    /// CTRL_HEADER 페이로드 (ctrl_id 이후)
    #[serde(with = "hex_bytes")]
    pub data: Vec<u8>,
    /// LIST_HEADER 단위 문단 리스트 — 텍스트 추출용 재귀 수집
    pub paragraph_lists: Vec<ParagraphList>,
    pub extras: Vec<OpaqueRecord>,
    /// hwp5 원본 CTRL_HEADER 자식 서브트리(중첩 포함) — 무손실 재직렬화용.
    /// 존재하면 emit 시 이 트리를 그대로 방출하고 paragraph_lists/extras는
    /// 텍스트 추출 전용으로만 쓴다(gso 등 중첩 구조 평탄화 방지).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub raw_children: Vec<OpaqueRecord>,
    /// hwpx 그리기 개체(도형) 기하/스타일 — 렌더 전용(hwpx reader가 채움).
    /// hwp5 도형은 raw_children에서 렌더 시점 파싱하므로 비어 있다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gso_shapes: Vec<ShapeGeom>,
    /// 수식(hp:equation) — 렌더 전용(box+스크립트 근사). 없으면 None.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equation: Option<Box<Equation>>,
    /// 다단 정의(`cold`/hp:colPr) — 렌더러 단 배치·구분선용. 없으면 None.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column_def: Option<ColumnDef>,
    /// Caption (direct LIST_HEADER of an HWP5 GSO / `<hp:caption>` on an HWPX
    /// shape). `raw_children` remains the reserialization source of truth for
    /// HWP5 controls, so this field is the semantic render/text view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<Caption>,
    /// hwpx 원본 run-level 개체(hp:container 등 미해석 개체)의 원문 XML —
    /// 무손실 재직렬화용. hwpx reader가 캡처하며, 존재하면 hwpx writer가
    /// 이 문자열을 그대로 방출한다. hwp5 출신·합성 IR이면 None.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hwpx_raw_xml: Option<String>,
    /// HWPX DrawingML chart data and object placement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chart: Option<Box<crate::chart::Chart>>,
    /// hwpx hp:container 상자 — Some이면 이 Generic은 컨테이너이며 gso_shapes는
    /// 컨테이너 원점 기준 자식 도형. 원문 XML(hwpx_raw_xml)이 재직렬화 원본이다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_box: Option<ContainerBox>,
}

/// A multi-column definition: COLDEF (`cold`) / `hp:colPr`. The renderer places the columns and
/// their divider from it. Source: 한글문서파일형식 5.0 tables 138/139, checked bit by bit against
/// hwplib `ControlColumnDefine`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnDef {
    /// Number of columns (1-255).
    pub count: u16,
    /// Kind: 0 newspaper, 1 balanced, 2 parallel.
    pub kind: u8,
    /// Direction: 0 from the left, 1 from the right, 2 facing pages.
    pub direction: u8,
    /// Whether every column has the same width.
    pub same_width: bool,
    /// Gap between same-width columns (HWPUNIT). Columns of their own widths use `gaps`.
    pub gap: i32,
    /// The stored width of each column when `same_width` is off, otherwise empty. The unit is a
    /// proportion of [`ColumnDef::WIDTH_BASE`] (32768 = the body width), not HWPUNIT, and the
    /// numbers are kept as stored: Hangul does not normalise a sum other than 32768 (#935).
    /// [`ColumnDef::placed_columns`] converts them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub widths: Vec<i32>,
    /// The stored gap after each column of `widths`, in the same unit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gaps: Vec<i32>,
    /// Divider between the columns (`None` when there is none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub divider: Option<crate::header::BorderLine>,
}

impl ColumnDef {
    /// The stored width that equals the whole body width (see [`ColumnDef::widths`]).
    pub const WIDTH_BASE: i64 = 32768;

    /// The offset from the body's left edge and the width of each column that states its own
    /// width, in the unit of `body`: `body x stored / 32768`, rounded to the nearest unit. `None`
    /// for same-width columns and for a definition whose stored numbers do not describe `count`
    /// columns.
    ///
    /// Measured on two Hangul saves with a 42520 HWPUNIT body (#935): 10339 is placed 13416 wide,
    /// 20682 is placed 26837 wide and 14000 is placed 18167 wide.
    pub fn placed_columns(&self, body: i32) -> Option<Vec<(i32, i32)>> {
        let count = usize::from(self.count);
        if self.same_width
            || count < 2
            || self.widths.len() != count
            || self.gaps.len() != count
            || self.widths.iter().any(|width| *width <= 0)
            || self.gaps.iter().any(|gap| *gap < 0)
        {
            return None;
        }
        // At most 65535 columns of two i32 values, so the running sum stays below 2^48. The
        // product is widened to i128 because `body` can add another 2^31.
        let placed = |stored: i64| {
            let base = i128::from(Self::WIDTH_BASE);
            i32::try_from((i128::from(body) * i128::from(stored) + base / 2).div_euclid(base)).ok()
        };
        let mut left = 0i64;
        let mut columns = Vec::with_capacity(count);
        for (width, gap) in self.widths.iter().zip(&self.gaps) {
            columns.push((placed(left)?, placed(i64::from(*width))?));
            left += i64::from(*width) + i64::from(*gap);
        }
        Some(columns)
    }
}

/// An equation script, its common object geometry, and its EQEDIT properties.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Equation {
    pub script: String,
    /// The object's instance id when the source keeps it outside the equation's generic `data`: the HWPX object
    /// `id` (#831). `None` when the generic `data` carries the id (bytes 32..36, HWP 5.0) or the
    /// source has none. Read it through [`crate::object_instance_id`], never directly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<u32>,
    /// Object size in HWPUNIT. Zero leaves the size to the renderer.
    pub width: i32,
    pub height: i32,
    pub inline: bool,
    /// Object offsets in HWPUNIT.
    pub x: i32,
    pub y: i32,
    /// EQEDIT flags. Bit 0 selects line mode.
    #[serde(default)]
    pub props: u32,
    /// Equation font size in HWPUNIT. Zero selects the geometry-based fallback.
    #[serde(default)]
    pub base_unit: u32,
    /// HWP COLORREF (0x00BBGGRR).
    #[serde(default)]
    pub text_color: u32,
    #[serde(default)]
    pub baseline: i16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_name: Option<String>,
    /// Common object placement when available in the source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<GsoPlacement>,
    /// Comment stored in the common object header.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The source contains HWPX-only object properties that cannot be synthesized as HWP5.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hwpx_only: bool,
    /// Original HWPX start-tag attributes (except the regenerated ID).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_attrs: Option<String>,
    /// Original HWPX children in order, excluding the modeled script.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub raw_props: Vec<String>,
}

impl Equation {
    /// Defaults for a newly authored equation. The paired Hancom fixtures
    /// record these values for the single-line equation.
    pub fn authored() -> Self {
        Self {
            base_unit: 1000,
            baseline: 86,
            version: Some("Equation Version 60".into()),
            font_name: Some("HancomEQN".into()),
            ..Self::default()
        }
    }
}

/// 도형 종류 (hwpx 그리기 개체).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShapeKind {
    Rect,
    Ellipse,
    Line,
    Polygon,
    Curve,
    Arc,
}

/// hwpx 그리기 개체 기하/스타일 (HWPUNIT, 페이지 기준). 렌더러가 Item::Path로 변환.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShapeGeom {
    pub kind: ShapeKind,
    /// 경계 상자(HWPUNIT): pos 오프셋 + sz.
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// 선/다각형/곡선의 점(HWPUNIT, 경계 상자 원점 기준).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<(i32, i32)>,
    /// 채움색 COLORREF(없음=0xFFFFFFFF). fill_gradient가 Some면 무시.
    pub fill: u32,
    /// 그러데이션 채움(있으면 fill보다 우선).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_gradient: Option<GradientSpec>,
    /// 테두리 색 COLORREF(없음=0xFFFFFFFF).
    pub border_color: u32,
    /// 테두리 굵기 HWPUNIT(0이면 선 없음).
    pub border_width: i32,
    /// 둥근 사각형 모서리 곡률(%, 0=직각). Rect에만 의미.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub round_ratio: u8,
    /// 테두리 선 종류: 0=실선, 1=파선, 2=점선, 3=일점쇄선, 4=이점쇄선, 5=긴파선.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub border_style: u8,
    /// 선 시작 화살촉: 0=없음, 그 외=화살촉. Line에만 의미.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub arrow_start: u8,
    /// 선 끝 화살촉: 0=없음, 그 외=화살촉. Line에만 의미.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub arrow_end: u8,
    /// 글자처럼 취급(hp:pos treatAsChar) — 참이면 x/y 대신 텍스트 흐름 위치에 배치.
    #[serde(default, skip_serializing_if = "is_false")]
    pub anchored: bool,
    /// Accessible object description (`hp:shapeComment` in HWPX).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The object's `hp:pos` relations, alignment and offsets and its start-tag `textWrap`
    /// (rule B23, #633).
    ///
    /// Filled by: the HWPX shape reader (`collect_shape`). Every other constructor leaves
    /// `None`. Used by: the render layout's B20 placement of a floating shape or text box
    /// (`hwp-render` `gso::b20_plan`). No writer reads it yet; it is not serialized when
    /// `None`, so JSON IR only gains the field for HWPX shapes read with a position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<GsoPlacement>,
    /// The source carried an image fill (`hc:imgBrush`) this model cannot carry. No genuine
    /// HWPX sample establishes that element's attributes or payload encoding, so the reader
    /// drops the fill and marks the site; the HWPX writer reports
    /// `image_fill_unrepresentable` rather than emitting a shape that silently renders
    /// unfilled (#452).
    #[serde(default, skip_serializing_if = "is_false")]
    pub image_fill_dropped: bool,
    /// Text-box inner margins left/right/top/bottom in HWPUNIT (`hp:drawText/hp:textMargin`).
    /// Render-only: Hancom lays the box text inside the box minus these (rule B19, #672). `None`
    /// when the shape has no drawText or the source did not carry the element.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_margins: Option<[u16; 4]>,
    /// Vertical alignment of the shape's own text (`hp:drawText/hp:subList@vertAlign`): 0 top,
    /// 1 center, 2 bottom, the codes `Cell::vert_align` uses. `None` when the shape has no
    /// drawText or the source did not state one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_vert_align: Option<u8>,
}

/// hwpx hp:container 자체 상자(HWPUNIT, PAPER 기준 pos/sz + treatAsChar).
/// GenericControl.container_box가 Some이면 gso_shapes는 컨테이너 원점 기준
/// 상대좌표의 자식 도형이다(렌더 전용; 재직렬화 원본은 hwpx_raw_xml).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerBox {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// 글자처럼 취급(hp:pos treatAsChar) — 참이면 x/y 대신 텍스트 흐름 위치에 배치.
    #[serde(default, skip_serializing_if = "is_false")]
    pub anchored: bool,
    /// 파싱하지 못해 건너뛴 가시 개체(hp:pic/ole/chart/equation/미지 요소) 자식 수.
    /// 0보다 크면 렌더러가 UnsupportedControlOmitted typed loss를 기록한다.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub skipped_objects: u32,
    /// paragraph_lists와 병렬 — 각 문단 리스트의 소유 상자(컨테이너 원점 기준
    /// [x, y, w, h] HWPUNIT). None이면 컨테이너 자체 소유(컨테이너 상자에 조판).
    /// 비어 있으면 비컨테이너 경로·텍스트 없는 컨테이너이며 평탄 조판으로 폴한다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text_boxes: Vec<Option<[i32; 4]>>,
    /// Parallel to `paragraph_lists`: the index in `gso_shapes` of the child each list belongs to
    /// (#879). Untrusted when it comes from a JSON file, and absent from files older versions
    /// wrote; read it through [`GenericControl::text_owners`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text_owners: Vec<Option<usize>>,
    /// Set only by a builder whose `gso_shapes` describe every child completely, so the HWPX
    /// writer may write the group from them (#879). A container read from a file never sets it:
    /// its children can carry nested groups, rotation and scale the model does not hold, and it
    /// is rewritten from `hwpx_raw_xml` or not at all.
    #[serde(default, skip_serializing_if = "is_false")]
    pub authored: bool,
    /// The description of the group itself (`hp:shapeComment` of the `hp:container`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl GenericControl {
    /// For each paragraph list of a drawing object, the index in `gso_shapes` of the shape that
    /// owns it: always one entry per list, and every index is in range. A single shape owns all
    /// its text. In a group, the stored [`ContainerBox::text_owners`] never go back to an earlier
    /// child, so an index that is out of range or out of order counts as `None`, as does text the
    /// group itself owns or whose child was not read.
    pub fn text_owners(&self) -> Vec<Option<usize>> {
        let Some(group) = &self.container_box else {
            let owner = (self.gso_shapes.len() == 1).then_some(0);
            return vec![owner; self.paragraph_lists.len()];
        };
        let mut last = 0;
        (0..self.paragraph_lists.len())
            .map(|list| {
                let owner = group.text_owners.get(list).copied().flatten()?;
                (last..self.gso_shapes.len()).contains(&owner).then(|| {
                    last = owner;
                    owner
                })
            })
            .collect()
    }
}

fn is_zero_u8(v: &u8) -> bool {
    *v == 0
}

fn is_zero_i8(v: &i8) -> bool {
    *v == 0
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// 그러데이션 채움 명세(렌더러 display::Gradient로 변환).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GradientSpec {
    pub radial: bool,
    pub angle_deg: f32,
    /// HWP5 gradation horizontal center (`cx`, `INT32`) / OWPML `hc:gradation@centerX`.
    #[serde(default)]
    pub center_x: i32,
    /// HWP5 gradation vertical center (`cy`, `INT32`) / OWPML `hc:gradation@centerY`.
    #[serde(default)]
    pub center_y: i32,
    /// HWP5 gradation spread (`INT32`) / OWPML `hc:gradation@step`.
    #[serde(default = "default_gradient_step")]
    pub step: i32,
    /// (위치 0..1, COLORREF). 위치 오름차순.
    pub stops: Vec<(f32, u32)>,
}

/// Default `GradientSpec::step` (OWPML `hc:gradation@step`) when the source
/// document genuinely carries no value for it.
fn default_gradient_step() -> i32 {
    255
}

impl GradientSpec {
    /// Parses an HWP5 table 28 gradient block: type, angle, horizontal center,
    /// vertical center, spread, and color count; positions as `INT32[num]`
    /// when `num > 2`; then `COLORREF[num]`. Returns the parsed specification
    /// and consumed byte count.
    pub fn parse_hwp5(d: &[u8], off: usize) -> Option<(Self, usize)> {
        let rd_i32 = |o: usize| -> Option<i32> {
            d.get(o..o + 4)
                .map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        let rd_u32 = |o: usize| -> Option<u32> {
            d.get(o..o + 4)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        // Field widths verified against a genuine Hancom-saved HWP 5.1.1.0 file: a 1-byte
        // gradation type followed by INT32 angle / centre-x / centre-y / step / colour count.
        // The record is self-describing: for the reference file the 35-byte block decodes as
        // 1 + 4*4 + 4 + 2*4 + 4 + 2, which is exactly its length.
        let gtype = d.get(off).copied()? as i16;
        let angle = rd_i32(off + 1)? as f32;
        let center_x = rd_i32(off + 5)?;
        let center_y = rd_i32(off + 9)?;
        let step = rd_i32(off + 13)?;
        let num = rd_i32(off + 17)?;
        if !(1..=16).contains(&num) {
            return None;
        }
        let num = num as usize;
        let mut cur = off + 21;
        let positions: Vec<f32> = if num > 2 {
            let mut v = Vec::with_capacity(num);
            for i in 0..num {
                v.push(rd_i32(cur + i * 4)? as f32);
            }
            cur += num * 4;
            let max = v.iter().cloned().fold(1.0_f32, f32::max);
            v.iter().map(|p| (p / max).clamp(0.0, 1.0)).collect()
        } else {
            (0..num)
                .map(|i| i as f32 / (num.max(2) - 1) as f32)
                .collect()
        };
        let mut stops = Vec::with_capacity(num);
        for i in 0..num {
            let c = rd_u32(cur + i * 4)?;
            stops.push((positions.get(i).copied().unwrap_or(0.0), c));
        }
        cur += num * 4;
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Gradation type 1 is LINEAR, not radial. Established by comparing a
        // Hancom-saved reference document against our conversion of it: the
        // reference renders a clean left-to-right fade in Hancom and its type
        // byte is 1, while treating that as radial made the converted shape
        // render as a corner-weighted blob. The same record also carries a
        // meaningful `angle`, which only a linear gradient uses.
        //
        // Type 2 as radial follows the Table 30 reading and is NOT yet confirmed
        // against a genuine file - no radial reference document exists in the
        // fixture set. Any other type falls back to linear rather than guessing.
        Some((
            GradientSpec {
                radial: gtype == 2,
                angle_deg: angle,
                center_x,
                center_y,
                step,
                stops,
            },
            cur - off,
        ))
    }
}

#[cfg(test)]
mod gradient_spec_tests {
    use super::GradientSpec;

    /// Builds a gradation block in the layout a genuine Hancom-saved file uses:
    /// 1-byte type, then INT32 angle / center_x / center_y / spread / num, then
    /// `COLORREF[num]` (no position array since num <= 2).
    fn gradation_block(gtype: u8, angle: i32, cx: i32, cy: i32, spread: i32) -> Vec<u8> {
        let mut d = Vec::new();
        d.push(gtype);
        d.extend_from_slice(&angle.to_le_bytes());
        d.extend_from_slice(&cx.to_le_bytes());
        d.extend_from_slice(&cy.to_le_bytes());
        d.extend_from_slice(&spread.to_le_bytes());
        d.extend_from_slice(&2i32.to_le_bytes()); // num
        d.extend_from_slice(&0xFF0000u32.to_le_bytes());
        d.extend_from_slice(&0x0000FFu32.to_le_bytes());
        d
    }

    #[test]
    fn gradient_spec_parse_hwp5_reads_center_and_step() {
        let d = gradation_block(0, 45, 30, 70, 120);
        let (gr, consumed) = GradientSpec::parse_hwp5(&d, 0).unwrap();
        assert_eq!(gr.center_x, 30);
        assert_eq!(gr.center_y, 70);
        assert_eq!(gr.step, 120);
        assert_eq!(gr.angle_deg, 45.0);
        assert_eq!(consumed, d.len());
    }

    /// The exact 35-byte gradation tail of a genuine Hancom-saved HWP 5.1.1.0
    /// document (linear, 90 degrees, centre 15/85, spread 200, two colours).
    /// Before this layout was corrected the parser read `num` as 0 here and
    /// bailed, so every real gradient was silently dropped.
    #[test]
    fn gradient_spec_parse_hwp5_reads_a_genuine_hancom_block() {
        let d: [u8; 35] = [
            0x01, 0x5a, 0x00, 0x00, 0x00, 0x0f, 0x00, 0x00, 0x00, 0x55, 0x00, 0x00, 0x00, 0xc8,
            0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0xff, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff,
            0x00, 0x01, 0x00, 0x00, 0x00, 0x32, 0x00,
        ];
        let (gr, _) = GradientSpec::parse_hwp5(&d, 0).expect("genuine gradation must parse");
        assert_eq!(gr.angle_deg, 90.0);
        assert_eq!(gr.center_x, 15);
        assert_eq!(gr.center_y, 85);
        assert_eq!(gr.step, 200);
        assert_eq!(gr.stops.len(), 2);
        // Type byte is 1 in the reference document and Hancom renders it linear.
        assert!(!gr.radial, "genuine type 1 must be linear, not radial");
    }

    #[test]
    fn gradient_spec_parse_hwp5_truncated_returns_none() {
        let full = gradation_block(0, 45, 30, 70, 120);
        // Truncate inside the centre/spread region (past angle, before spread finishes).
        let truncated = &full[..11];
        assert!(GradientSpec::parse_hwp5(truncated, 0).is_none());
    }
}

/// LIST_HEADER 하나가 여는 문단 리스트.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParagraphList {
    /// LIST_HEADER 페이로드 — 미해석 보존
    #[serde(with = "hex_bytes")]
    pub header_data: Vec<u8>,
    pub paragraphs: Vec<Paragraph>,
}

#[cfg(test)]
mod placed_columns_tests {
    use super::ColumnDef;

    fn unequal(widths: &[i32], gaps: &[i32]) -> ColumnDef {
        ColumnDef {
            count: 2,
            kind: 0,
            direction: 0,
            same_width: false,
            gap: 0,
            widths: widths.to_vec(),
            gaps: gaps.to_vec(),
            divider: None,
        }
    }

    /// The measured Hangul saves of #935: a 42520 HWPUNIT body.
    #[test]
    fn stored_widths_are_proportions_of_the_body() {
        let left = unequal(&[10339, 20682], &[1747, 0]);
        assert_eq!(
            left.placed_columns(42520),
            Some(vec![(0, 13416), (15683, 26837)])
        );
        let custom = unequal(&[14000, 26252], &[2268, 0]);
        assert_eq!(custom.placed_columns(42520).unwrap()[0], (0, 18167));
    }

    #[test]
    fn lists_that_do_not_describe_the_columns_are_not_placed() {
        for (widths, gaps) in [
            (&[10339][..], &[0][..]),
            (&[10339, 20682], &[1747]),
            (&[0, 20682], &[0, 0]),
            (&[10339, 20682], &[-1, 0]),
            (&[i32::MIN, 20682], &[0, 0]),
        ] {
            assert_eq!(unequal(widths, gaps).placed_columns(42520), None);
        }
        let same = ColumnDef {
            same_width: true,
            ..unequal(&[10339, 20682], &[1747, 0])
        };
        assert_eq!(same.placed_columns(42520), None);
        assert_eq!(
            unequal(&[i32::MAX, 1], &[0, 0]).placed_columns(i32::MAX),
            None,
            "a width past the i32 range is refused, not wrapped"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{Cell, Equation, GsoPlacement, Table, TablePageBreak, TextWrap};
    use crate::units::HwpUnit;

    /// A table placement serializes `text_wrap` always, SQUARE included, so a SQUARE table
    /// survives a JSON IR round trip (#802). A placement written by 2.8.0 omitted the field
    /// for both the Square default and TOP_AND_BOTTOM tables, so only a *missing* field reads
    /// as the table default TOP_AND_BOTTOM; an explicit `"Square"` stays Square.
    #[test]
    fn a_table_placement_without_text_wrap_reads_as_top_and_bottom() {
        let json = serde_json::json!({
            "common_data": "",
            "attr": 0,
            "rows": 1,
            "cols": 1,
            "cell_spacing": 0,
            "inner_margins": [141, 141, 141, 141],
            "row_cell_counts": [1],
            "border_fill": 1,
            "table_tail": "",
            "cells": [],
            "extras": [],
            "placement": {
                "treat_as_char": true,
                "affect_line_spacing": false,
                "flow_with_text": true,
                "hold_anchor": false,
                "vert_rel_to": 2,
                "horz_rel_to": 3,
                "vert_align": 0,
                "horz_align": 0,
                "vert_offset": 0,
                "horz_offset": 0,
                "z_order": 0,
                "width": 1000,
                "height": 500,
                "out_margins": [0, 0, 0, 0]
            }
        });
        let table: Table = serde_json::from_value(json).unwrap();
        assert_eq!(
            table.placement.unwrap().text_wrap,
            TextWrap::TopAndBottom,
            "a missing text_wrap reads as the table default"
        );
    }

    fn table_with_wrap_json(text_wrap: Option<&str>) -> serde_json::Value {
        let mut json = serde_json::json!({
            "common_data": "",
            "attr": 0,
            "rows": 1,
            "cols": 1,
            "cell_spacing": 0,
            "inner_margins": [141, 141, 141, 141],
            "row_cell_counts": [1],
            "border_fill": 1,
            "table_tail": "",
            "cells": [],
            "extras": [],
            "placement": {
                "treat_as_char": true,
                "affect_line_spacing": false,
                "flow_with_text": true,
                "hold_anchor": false,
                "vert_rel_to": 2,
                "horz_rel_to": 3,
                "vert_align": 0,
                "horz_align": 0,
                "vert_offset": 0,
                "horz_offset": 0,
                "z_order": 0,
                "width": 1000,
                "height": 500,
                "out_margins": [0, 0, 0, 0]
            }
        });
        if let Some(wrap) = text_wrap {
            json["placement"]["text_wrap"] = serde_json::Value::String(wrap.to_owned());
        }
        json
    }

    /// A 2.8.0 JSON IR of an .hwp table carries no `text_wrap`, but its `common_data`
    /// attr word holds the wrap in bits 21-23. Reading it back must recover every code
    /// 0-7 from that word instead of forcing TOP_AND_BOTTOM (#802).
    #[test]
    fn a_legacy_table_without_text_wrap_recovers_the_wrap_from_common_data() {
        for code in 0u32..=7 {
            let attr = (code << 21) | 0x0000_0001;
            let mut json = table_with_wrap_json(None);
            json["common_data"] = serde_json::Value::String(format!(
                "{}00000000000000000000000000000000",
                attr.to_le_bytes()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()
            ));
            let table: Table = serde_json::from_value(json).unwrap();
            assert_eq!(
                table.placement.unwrap().text_wrap,
                super::hwp5_wrap_from_attr(attr),
                "common_data attr {attr:#010x}"
            );
        }
    }

    /// With no `common_data` attr word to read, a missing `text_wrap` still falls back to
    /// the table default TOP_AND_BOTTOM.
    #[test]
    fn a_legacy_table_without_common_data_still_defaults_to_top_and_bottom() {
        let table: Table = serde_json::from_value(table_with_wrap_json(None)).unwrap();
        assert_eq!(table.placement.unwrap().text_wrap, TextWrap::TopAndBottom);
    }

    /// An explicit `text_wrap` wins over the `common_data` attr word.
    #[test]
    fn an_explicit_table_wrap_wins_over_common_data() {
        let mut json = table_with_wrap_json(Some("Square"));
        json["common_data"] = serde_json::Value::String(
            (2u32 << 21)
                .to_le_bytes()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>(),
        );
        let table: Table = serde_json::from_value(json).unwrap();
        assert_eq!(table.placement.unwrap().text_wrap, TextWrap::Square);
    }

    /// An equation without a placement serializes without a `placement` key, so JSON IR
    /// consumers do not see a `null` that a 2.8.0 round trip never wrote (#802).
    #[test]
    fn an_equation_without_placement_omits_the_placement_key() {
        let equation = Equation::default();
        let json = serde_json::to_value(&equation).unwrap();
        assert!(
            json.get("placement").is_none(),
            "a None placement must not serialize: {json}"
        );
        let back: Equation = serde_json::from_value(json).unwrap();
        assert_eq!(back.placement, None);
    }

    #[test]
    fn a_table_placement_always_serializes_text_wrap_including_square() {
        let table: Table = serde_json::from_value(table_with_wrap_json(Some("Square"))).unwrap();
        let json = serde_json::to_value(&table).unwrap();
        assert_eq!(
            json["placement"]["text_wrap"],
            serde_json::Value::String("Square".to_owned()),
            "a SQUARE table placement must write text_wrap: {json}"
        );
    }

    /// A table without a placement keeps writing `"placement": null`, the shape 2.8.0 wrote.
    #[test]
    fn a_table_without_placement_still_writes_null() {
        let mut json = table_with_wrap_json(None);
        json["placement"] = serde_json::Value::Null;
        let table: Table = serde_json::from_value(json).unwrap();
        assert_eq!(table.placement, None);
        let json = serde_json::to_value(&table).unwrap();
        assert_eq!(json.get("placement"), Some(&serde_json::Value::Null));
    }

    #[test]
    fn an_explicit_square_table_wrap_stays_square() {
        let table: Table = serde_json::from_value(table_with_wrap_json(Some("Square"))).unwrap();
        assert_eq!(
            table.placement.unwrap().text_wrap,
            TextWrap::Square,
            "an explicit \"Square\" is a real wrap, not a missing field"
        );
    }

    #[test]
    fn hwp5_wrap_code_rejects_raw_codes_outside_4_to_7() {
        assert_eq!(super::hwp5_wrap_code(TextWrap::Hwp5Code(4)), Some(4));
        assert_eq!(super::hwp5_wrap_code(TextWrap::Hwp5Code(7)), Some(7));
        assert_eq!(super::hwp5_wrap_code(TextWrap::Hwp5Code(0)), None);
        assert_eq!(super::hwp5_wrap_code(TextWrap::Hwp5Code(3)), None);
        assert_eq!(super::hwp5_wrap_code(TextWrap::Hwp5Code(8)), None);
        assert_eq!(super::hwp5_wrap_code(TextWrap::Hwp5Code(255)), None);
    }

    /// Rule B20 (#633): an unedited native picture stays byte-identical. For every combination
    /// of the placement bits (3-12 and 21-23: 2^13 words), reading the word with the reader's
    /// rules (its filter included) and applying the result gives back the same word, with the
    /// other bits set and clear. A word the filter drops has no placement, and the writer keeps
    /// it as is.
    #[test]
    fn applying_the_read_placement_keeps_every_word() {
        let mut kept = 0;
        for others in [0u32, !super::PICTURE_PLACEMENT_ATTR_BITS] {
            for combo in 0u32..(1 << 13) {
                let placement_bits = ((combo & 0x3ff) << 3) | ((combo >> 10) << 21);
                let word = others | placement_bits;
                if let Some(p) = super::picture_placement_from_attr(word) {
                    assert_eq!(
                        super::apply_picture_placement(word, &p),
                        word,
                        "{word:#010x}"
                    );
                    kept += 1;
                }
            }
        }
        // 3 vertical relations x 4 horizontal x 3 x 3 alignments x 8 wraps, twice.
        assert_eq!(kept, 2 * 3 * 4 * 3 * 3 * 8);
    }

    /// Rule B20 (#633): a default (SQUARE) wrap is not serialized, so a table's JSON IR and the
    /// form-plan fingerprint that hashes it stay as before; any other wrap round-trips.
    #[test]
    fn a_default_text_wrap_is_not_serialized_and_others_round_trip() {
        let json = serde_json::to_value(GsoPlacement::default()).unwrap();
        assert!(
            json.get("text_wrap").is_none(),
            "default wrap must not be serialized: {json}"
        );
        for wrap in [
            super::TextWrap::Square,
            super::TextWrap::TopAndBottom,
            super::TextWrap::Tight,
            super::TextWrap::Hwp5Code(6),
        ] {
            let placement = GsoPlacement {
                text_wrap: wrap,
                ..Default::default()
            };
            let text = serde_json::to_string(&placement).unwrap();
            let back: GsoPlacement = serde_json::from_str(&text).unwrap();
            assert_eq!(back, placement, "{text}");
        }
    }

    /// Locks the model accessors to the serialized attribute mappings.
    #[test]
    fn 표_쪽나눔_제목셀_비트_접근자() {
        let table = |attr: u32| Table {
            instance_id: None,
            common_data: Vec::new(),
            placement: None,
            attr,
            rows: 0,
            cols: 0,
            cell_spacing: 0,
            inner_margins: [0; 4],
            row_cell_counts: Vec::new(),
            border_fill: Default::default(),
            table_tail: Vec::new(),
            cells: Vec::new(),
            caption: None,
            extras: Vec::new(),
        };
        assert_eq!(table(0).page_break_policy(), TablePageBreak::None);
        assert_eq!(table(1).page_break_policy(), TablePageBreak::Table);
        assert_eq!(table(2).page_break_policy(), TablePageBreak::Cell);
        assert!(!table(0).repeat_header());
        assert!(table(0b100).repeat_header());
        assert!(table(0b101).repeat_header());

        let cell = |list_attr: u32| Cell {
            origin: Default::default(),
            list_attr,
            col: 0,
            row: 0,
            col_span: 1,
            row_span: 1,
            width: HwpUnit(0),
            height: HwpUnit(0),
            margins: [0; 4],
            border_fill: Default::default(),
            header_tail: Vec::new(),
            paragraphs: Vec::new(),
        };
        assert!(!cell(0).is_header());
        assert!(cell(1 << 18).is_header());
        assert_eq!(cell(0).vert_align(), 0);
        assert_eq!(cell(0x20).vert_align(), 1);
        assert_eq!(cell(0x40).vert_align(), 2);
        // Header and vertical-alignment bits are independent.
        let both = cell((1 << 18) | 0x20);
        assert!(both.is_header());
        assert_eq!(both.vert_align(), 1);
    }

    /// 정품 한라대 .hwp 실측 표 공통 속성 attr를 비트 합성으로 재현하는지 확인한다.
    /// (글자처럼 취급 보존 — 인라인 표가 떠 있는 개체로 빠지던 버그의 회귀 방지.)
    /// The genuine inline-table samples carry TOP_AND_BOTTOM in wrap bits 21-23,
    /// so the high half is 0x082a, the former constant kept by default.
    #[test]
    fn 표_공통속성_attr_정품값_재현() {
        // 인라인 표(제목바·본문·꼬리말): treatAsChar=1, vertRelTo=PARA(2),
        // horzRelTo=PARA(3), flowWithText=1 → 0x082a2311
        let inline = GsoPlacement {
            treat_as_char: true,
            flow_with_text: true,
            vert_rel_to: 2,
            horz_rel_to: 3,
            text_wrap: TextWrap::TopAndBottom,
            ..Default::default()
        };
        assert_eq!(inline.synth_attr(), 0x082a_2311);

        // 표지/꼬리말 3x3: flowWithText=0 → 0x082a0311
        let cover = GsoPlacement {
            flow_with_text: false,
            ..inline.clone()
        };
        assert_eq!(cover.synth_attr(), 0x082a_0311);

        // 목차 박스: treatAsChar=0(떠 있음) → 0x082a2310
        let toc = GsoPlacement {
            treat_as_char: false,
            ..inline.clone()
        };
        assert_eq!(toc.synth_attr(), 0x082a_2310);

        // #802: a named wrap lands in bits 21-23; TIGHT/THROUGH store as SQUARE.
        let mut other = inline;
        other.text_wrap = TextWrap::BehindText;
        assert_eq!(other.synth_attr(), 0x084a_2311);
        other.text_wrap = TextWrap::InFrontOfText;
        assert_eq!(other.synth_attr(), 0x086a_2311);
        other.text_wrap = TextWrap::Square;
        assert_eq!(other.synth_attr(), 0x080a_2311);
        other.text_wrap = TextWrap::Tight;
        assert_eq!(other.synth_attr(), 0x080a_2311);
        other.text_wrap = TextWrap::Through;
        assert_eq!(other.synth_attr(), 0x080a_2311);
    }

    /// #1022: a merged cell has the sum of its columns, unless a column is unknown (or outside the
    /// table) or its own width is larger. Widths that add up past `i32` stop at its maximum.
    #[test]
    fn a_merged_cell_is_as_wide_as_its_known_columns() {
        let cell = |col, col_span, width| Cell {
            origin: Default::default(),
            col,
            col_span,
            width: HwpUnit(width),
            ..margin_cell([0; 4])
        };
        for (cells, expected) in [
            (vec![(0, 1, 5), (1, 1, 7), (0, 2, 1)], vec![5, 7, 12]),
            (
                vec![(0, 1, 5), (0, 1, 9), (1, 1, 7), (0, 2, 20)],
                vec![9, 9, 7, 20],
            ),
            // Column 1 has no cell of its own, or none with a width.
            (
                vec![(0, 1, 5), (2, 1, 7), (0, 3, 3), (2, 1, 1)],
                vec![5, 7, 3, 7],
            ),
            (
                vec![(0, 1, 5), (1, 1, 0), (2, 1, -7), (0, 2, 3), (1, 2, 4)],
                vec![5, 0, 0, 3, 4],
            ),
            (
                vec![(0, 1, 5), (0, 2, 3), (4, 1, 6), (9, 3, 2)],
                vec![5, 3, 6, 2],
            ),
            (
                vec![(0, 1, i32::MAX), (1, 1, i32::MAX), (0, 2, 3)],
                vec![i32::MAX; 3],
            ),
        ] {
            let mut table = margin_table([0; 4]);
            table.cols = 5;
            table.cells = cells
                .iter()
                .map(|&(col, span, width)| cell(col, span, width))
                .collect();
            assert_eq!(table.cell_widths(), expected, "{cells:?}");
        }
        // The table declares one column: the cell at column 1 is no part of the merged cell.
        let mut table = margin_table([0; 4]);
        table.cells = vec![cell(0, 1, 4000), cell(1, 1, 6000), cell(0, 2, 4000)];
        assert_eq!(table.cell_widths(), [4000, 6000, 4000]);
        // It declares one row: a cell below it does not widen the column.
        table.cells = vec![cell(0, 1, 4000), cell(0, 1, 8000)];
        table.cells[1].row = table.rows;
        assert_eq!(table.cell_widths(), [4000, 8000]);
    }

    fn margin_table(inner: [u16; 4]) -> Table {
        Table {
            instance_id: None,
            common_data: Vec::new(),
            placement: None,
            attr: 0,
            rows: 1,
            cols: 1,
            cell_spacing: 0,
            inner_margins: inner,
            row_cell_counts: vec![1],
            border_fill: crate::ids::BorderFillId(0),
            table_tail: Vec::new(),
            cells: Vec::new(),
            caption: None,
            extras: Vec::new(),
        }
    }

    fn margin_cell(margins: [u16; 4]) -> Cell {
        Cell {
            origin: Default::default(),
            list_attr: if margins == [0; 4] {
                0
            } else {
                Cell::OWN_MARGIN
            },
            col: 0,
            row: 0,
            col_span: 1,
            row_span: 1,
            width: HwpUnit(10000),
            height: HwpUnit(1000),
            margins,
            border_fill: crate::ids::BorderFillId(0),
            header_tail: Vec::new(),
            paragraphs: Vec::new(),
        }
    }

    /// An unflagged cell inherits all sides. A flagged cell can explicitly clear them
    /// or inherit individual sides via 0xffff.
    #[test]
    fn cell_margins_resolve_cell_then_table_then_default() {
        let max = u16::MAX;
        let table = margin_table([700, 800, 900, 1000]);
        let mut cell = margin_cell([1, 2, 3, 4]);
        cell.list_attr = 0x20;
        assert_eq!(table.cell_margins(&cell), table.inner_margins);
        cell.list_attr |= Cell::OWN_MARGIN;
        cell.margins = [0; 4];
        assert_eq!(table.cell_margins(&cell), [0; 4]);
        assert_eq!(table.cell_margins(&margin_cell([1, 2, 3, 4])), [1, 2, 3, 4]);
        assert_eq!(
            table.cell_margins(&margin_cell([max, 0, max, max])),
            [700, 0, 900, 1000]
        );
        assert_eq!(
            table.cell_margins(&margin_cell([0; 4])),
            [700, 800, 900, 1000]
        );
        // A stated all-zero table margin stays zero on every side (#893).
        let zeroed = margin_table([0; 4]);
        assert_eq!(zeroed.cell_margins(&margin_cell([0; 4])), [0; 4]);
        assert_eq!(
            zeroed.cell_margins(&margin_cell([max, 0, max, max])),
            [0; 4]
        );
        // A table that states only the sentinel falls back per side.
        let bare = margin_table([max; 4]);
        assert_eq!(
            bare.cell_margins(&margin_cell([0; 4])),
            super::DEFAULT_CELL_MARGINS
        );
        assert_eq!(
            bare.cell_margins(&margin_cell([max, 0, max, max])),
            [510, 0, 141, 141]
        );
        // A table margin of the sentinel on one side only inherits the default on that side.
        let mixed = margin_table([max, 800, max, 1000]);
        assert_eq!(
            mixed.cell_margins(&margin_cell([max; 4])),
            [510, 800, 141, 1000]
        );
        // The resolved value is never the sentinel.
        assert!(!mixed.cell_margins(&margin_cell([max; 4])).contains(&max));
    }
}
