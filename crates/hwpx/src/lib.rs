//! Reader and writer for the HWPX format (OWPML, KS X 6101).
//!
//! HWPX is a ZIP container with XML:
//! - `mimetype`               - `application/hwp+zip` (first entry, stored)
//! - `version.xml`            - format and authoring application versions
//! - `META-INF/container.xml`, `META-INF/manifest.xml`
//! - `Contents/header.xml`    - the DocInfo counterpart (ID reference tables)
//! - `Contents/section0.xml...` - body
//! - `BinData/*`, `Preview/*`
//!
//! [`package`] handles the container, [`read`] parses OWPML and [`write`] writes it. [`patch`] and
//! [`stored_meta`] change parts of an existing package.

mod chart;
pub mod error;
pub mod long_name;
mod num_format;
pub mod package;
pub mod patch;
pub mod read;
pub mod stored_meta;
pub mod write;

pub use error::HwpxError;
pub use package::{
    HwpxPackage, NATIVE_PACKAGE_LIMITS, NATIVE_PACKAGE_LIMITS_PROFILE,
    NATIVE_PACKAGE_LIMITS_PROFILE_NAME, NATIVE_PACKAGE_LIMITS_RATIONALE, PackageLimits,
    PackageLimitsProfile,
};
pub use read::hml::{
    HML_LIMITS, HmlLimits, HmlReadResult, looks_like_hml, read_hml, read_hml_with_limits,
};
pub use read::{
    ReadOptions, ReadResult, parse_content_meta, read_document, read_document_with_options,
    read_structure,
};
pub use write::covered_rows::{
    CoveredRowFormula, check_covered_row_formulas, project_covered_rows,
};
pub use write::{
    DEFAULT_SETTINGS_XML, DEFAULT_VERSION_XML, HwpxWriteOptions, write_document,
    write_document_with, write_document_with_limits, write_document_with_report,
    write_document_with_report_with, write_document_with_report_with_limits,
};

/// Validate a chart's data and emitted DrawingML size before document compilation.
pub fn validate_chart_part(data: &hwp_model::ChartData) -> std::result::Result<(), String> {
    data.validate()?;
    if chart::write(data, false).len() > chart::MAX_PART {
        return Err(format!(
            "chart DrawingML exceeds the {}-byte part limit",
            chart::MAX_PART
        ));
    }
    Ok(())
}
