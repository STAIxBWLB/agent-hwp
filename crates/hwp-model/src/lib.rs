//! Shared HWP/HWPX document model (IR).
//!
//! This product was developed with reference to the public Hangul document format
//! specification 5.0 (.hwp, <https://store.hancom.com/etc/hwpDownload.do>, © Hancom Inc.).
//!
//! Design principles
//! - This crate provides the semantic IR (L1) between the lossless representations
//!   of each format (L0) and derived representations (L2).
//! - HWP 5.0 and HWPX (OWPML) share nearly all semantics, so the IR models HWP directly.
//! - Preserve unknown data in `OpaqueRecord` and `tail`.
//! - Count positions in WCHARs (UTF-16 code units, eight per extended control).
//!   Use [`paragraph::char_kind`] for character classification.
//!
//! This crate depends only on serde. All other crates rely on this API,
//! so its stability affects the entire project.

pub mod chart;
pub mod control;
pub mod cross_ref;
pub mod document;
pub mod header;
pub mod ids;
pub mod list;
pub mod memo;
pub mod object_ids;
pub mod opaque;
pub mod paragraph;
pub mod preservation;
pub mod protection;
pub mod slot;
pub mod text;
pub mod units;

pub use chart::{
    Chart, ChartAxes, ChartAxis, ChartData, ChartKind, ChartLabelPosition, ChartLabels,
    ChartLegend, ChartSeries, ChartStacking,
};
pub use control::{
    BinRef, Caption, CaptionDirection, CaptionSide, Cell, ColumnDef, ContainerBox, Control,
    Equation, GenericControl, GradientSpec, GsoPlacement, HWP5_GENERATED_FLOATING_PICTURE_ATTR,
    HWP5_GENERATED_PICTURE_INSTANCE_IDS, HWP5_LEGACY_GENERATED_FLOATING_PICTURE_ATTR, PageDef,
    ParagraphList, Picture, SECPR_PAGEPR_SLOT, SectionDef, ShapeGeom, ShapeKind, Table,
    TablePageBreak, TextWrap, is_hwp5_generated_floating_picture_header,
    is_hwp5_writer_floating_picture_header,
};
pub use document::{BinStream, DocMeta, Document, Metadata, Section};
pub use header::{
    BinDataItem, BorderFill, BorderLine, CharShape, DocHeader, DocumentProperties, FaceName,
    LANG_COUNT, NumFmt, NumLevel, ParaShape, RawEntry, Style, TabDef, TabItem,
};
pub use ids::{BinDataId, BorderFillId, CharShapeId, FaceNameId, ParaShapeId, StyleId};
pub use object_ids::{
    equation_instance_id, object_instance_id, picture_instance_id, referenced_object_ids,
    set_equation_instance_id, set_object_instance_id, table_instance_id, used_object_ids,
};
pub use opaque::OpaqueRecord;
pub use paragraph::{
    CharKind, Hwp5ParagraphChild, HwpChar, LineSeg, ParaHeaderInfo, Paragraph, char_kind, ctrl_char,
};
pub use preservation::{
    PRESERVATION_REPORT_CONTRACT, PreservationCode, PreservationDisposition, PreservationEvent,
    PreservationReport, PreservationResourceKind, WriteReport,
};
pub use slot::{SlotRequest, SlotToken, is_slot_name_char, slot_lookup, slot_tokens};
pub use text::TextOptions;
pub use units::{
    HwpUnit, filetime_to_iso8601_utc, filetime_to_korean_kst, iso8601_utc_to_filetime,
};
