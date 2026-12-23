//! `\x05HwpSummaryInformation` parser (an MS-OLEPS property set).
//!
//! The inverse of `write.rs::hwp_summary_information`. Extracts the title, subject, author and
//! keywords (PIDSI 0x02/0x03/0x04/0x05, VT_LPWSTR), the description (0x06) and last saver (0x08,
//! VT_LPWSTR), and the creation and modification times (0x0C/0x0D, VT_FILETIME raw u64).
//! Best effort: if the form is wrong at any step, it returns a [`Metadata`] with the values read
//! so far, so `info` can keep diagnosing a damaged file.

use hwp_model::Metadata;

const VT_LPWSTR: u32 = 31;
const VT_FILETIME: u32 = 64;

const PID_TITLE: u32 = 0x02;
const PID_SUBJECT: u32 = 0x03;
const PID_AUTHOR: u32 = 0x04;
const PID_KEYWORDS: u32 = 0x05;
const PID_COMMENTS: u32 = 0x06; // Description
const PID_LASTAUTHOR: u32 = 0x08; // Last saver
const PID_CREATE_DTM: u32 = 0x0C; // Creation time
const PID_LASTSAVE_DTM: u32 = 0x0D; // Modification (last-save) time
// PID 0x14 is a Korean KST date string (VT_LPWSTR). In every genuine sample it is the creation
// time (0x0C) in KST, so it can be **derived** and has no IR field. The reader ignores it, keeping
// only create_time, and write.rs regenerates it, so round-tripping create_time preserves it.
// `edit_stored` keeps the stored string instead.

fn u16_at(b: &[u8], off: usize) -> Option<u16> {
    b.get(off..off + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
}

fn u32_at(b: &[u8], off: usize) -> Option<u32> {
    b.get(off..off + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// Reads a VT_LPWSTR value. `off` is where the value starts (its type code).
fn read_lpwstr(b: &[u8], off: usize) -> Option<String> {
    if u32_at(b, off)? != VT_LPWSTR {
        return None;
    }
    let count = u32_at(b, off + 4)? as usize; // Code units, including the NUL terminator
    let chars_start = off + 8;
    // A damaged or hostile count could reserve about 8.5 GB, so cap it by the bytes left.
    let max_units = b.len().saturating_sub(chars_start) / 2;
    let mut units = Vec::with_capacity(count.saturating_sub(1).min(max_units));
    for i in 0..count {
        let u = u16_at(b, chars_start + i * 2)?;
        if u == 0 {
            break; // NUL terminator
        }
        units.push(u);
    }
    let s = String::from_utf16_lossy(&units);
    if s.is_empty() { None } else { Some(s) }
}

/// Reads a VT_FILETIME value as a raw u64. `off` is where the value starts (its type code).
/// A FILETIME is dwLowDateTime(4) then dwHighDateTime(4), little-endian. 0 (unset) is None.
fn read_filetime(b: &[u8], off: usize) -> Option<u64> {
    if u32_at(b, off)? != VT_FILETIME {
        return None;
    }
    let lo = u32_at(b, off + 4)? as u64;
    let hi = u32_at(b, off + 8)? as u64;
    let ft = (hi << 32) | lo;
    if ft == 0 { None } else { Some(ft) }
}

/// Parses metadata from the summary stream's bytes (best effort).
pub fn parse_summary(data: &[u8]) -> Metadata {
    parse_summary_with_writer(data).0
}

pub(crate) fn parse_summary_with_writer(data: &[u8]) -> (Metadata, bool) {
    let mut written_by_ahwp = false;
    let mut meta = Metadata::default();
    // Header: byteorder(2) format(2) osver(4) clsid(16) sectioncount(4) = 28,
    // then the first section's FMTID(16) and section offset(4).
    let Some(0xFFFE) = u16_at(data, 0) else {
        return (meta, false);
    };
    let Some(section_count) = u32_at(data, 24) else {
        return (meta, false);
    };
    if section_count == 0 {
        return (meta, false);
    }
    // First section offset (after the 16-byte FMTID at position 28).
    let Some(sec_off) = u32_at(data, 28 + 16).map(|v| v as usize) else {
        return (meta, false);
    };
    // Section: section_size(4) prop_count(4), then a table of [pid(4) offset(4)].
    let Some(prop_count) = u32_at(data, sec_off + 4).map(|v| v as usize) else {
        return (meta, false);
    };
    let table = sec_off + 8;
    for i in 0..prop_count {
        let entry = table + i * 8;
        let (Some(pid), Some(val_off)) = (u32_at(data, entry), u32_at(data, entry + 4)) else {
            break;
        };
        // The offset is relative to the section start.
        let abs = sec_off + val_off as usize;
        match pid {
            PID_TITLE => meta.title = read_lpwstr(data, abs),
            PID_SUBJECT => meta.subject = read_lpwstr(data, abs),
            PID_AUTHOR => meta.author = read_lpwstr(data, abs),
            PID_KEYWORDS => meta.keywords = read_lpwstr(data, abs),
            PID_COMMENTS => meta.description = read_lpwstr(data, abs),
            PID_LASTAUTHOR => meta.last_saved_by = read_lpwstr(data, abs),
            // HwpSummaryInformation application (summary_stream). Compare the
            // fixed stamp without allocating from a file-supplied length.
            0x09 => {
                let stamp = "hwp-cli".encode_utf16().chain([0]);
                written_by_ahwp = u32_at(data, abs) == Some(VT_LPWSTR)
                    && u32_at(data, abs + 4) == Some(8)
                    && stamp
                        .enumerate()
                        .all(|(i, u)| u16_at(data, abs + 8 + i * 2) == Some(u));
            }
            PID_CREATE_DTM => meta.create_time = read_filetime(data, abs),
            PID_LASTSAVE_DTM => meta.modify_time = read_filetime(data, abs),
            _ => {}
        }
    }
    (meta, written_by_ahwp)
}

/// Applies `edit` to the properties in a stored summary stream and returns the new stream (#694).
/// Only the edited values change, with the sizes and offsets that depend on them. Values
/// [`Metadata`] doesn't hold (the header's OS version, the displayed date, the application, the
/// print time and the two numbers) are kept as stored.
///
/// The reader above is tolerant, so a caller that must not leave a value behind can't rely on it.
/// This function first writes the values it read in the one layout measured in files saved by
/// Hangul. If the result isn't byte-identical to `data`, it returns `None`. A value in another
/// type, property or section, after a string's NUL, or in padding, a gap or the dictionary is
/// therefore never missed.
pub fn edit_stored(data: &[u8], edit: impl FnOnce(&mut Metadata)) -> Option<Vec<u8>> {
    let section = 48;
    let value = |pid: u32| {
        (0..14)
            .map(|i| section + 8 + i * 8)
            .find(|entry| u32_at(data, *entry) == Some(pid))
            .and_then(|entry| u32_at(data, entry + 4))
            .map(|offset| section + offset as usize)
    };
    let extras = crate::write::SummaryExtras {
        os_version: u32_at(data, 4)?,
        date: read_lpwstr(data, value(0x14)?).unwrap_or_default(),
        application: read_lpwstr(data, value(0x09)?).unwrap_or_default(),
        printed: read_filetime(data, value(0x0B)?).unwrap_or_default(),
        pages: u32_at(data, value(0x0E)? + 4)?,
        reserved: u32_at(data, value(0x15)? + 4)?,
    };
    let mut meta = parse_summary(data);
    if crate::write::summary_stream(&meta, &extras) != data {
        return None;
    }
    edit(&mut meta);
    Some(crate::write::summary_stream(&meta, &extras))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::write;

    #[test]
    fn round_trips_metadata() {
        let meta = Metadata {
            title: Some("제목 테스트".into()),
            author: Some("홍길동".into()),
            subject: Some("Subject A".into()),
            keywords: Some("ai, hwp".into()),
            ..Default::default()
        };
        let bytes = write::hwp_summary_information(&meta);
        let parsed = parse_summary(&bytes);
        assert_eq!(parsed, meta);
    }

    #[test]
    fn edit_stored_keeps_what_the_model_does_not_hold() {
        let extras = || write::SummaryExtras {
            os_version: 0x0002_0105,
            date: "2026".into(),
            application: "13, 0, 0, 1".into(),
            printed: 5,
            pages: 6,
            reserved: 7,
        };
        let mut meta = Metadata {
            author: Some("A".into()),
            last_saved_by: Some("B".into()),
            create_time: Some(9),
            ..Default::default()
        };
        let stored = write::summary_stream(&meta, &extras());
        let edited = edit_stored(&stored, |meta| meta.author = None).unwrap();
        meta.author = None;
        assert_eq!(edited, write::summary_stream(&meta, &extras()));
        assert_eq!(edit_stored(&edited, |_| ()), Some(edited.clone()));
        for end in 0..stored.len() {
            assert_eq!(edit_stored(&stored[..end], |_| ()), None, "cut at {end}");
        }
    }

    /// The description, last saver and raw u64 creation and modification times round-trip.
    #[test]
    fn 요약정보_확장필드_왕복() {
        let meta = Metadata {
            title: Some("보고서".into()),
            author: Some("작성자".into()),
            subject: Some("주제".into()),
            keywords: Some("키워드".into()),
            description: Some("문서 설명입니다".into()),
            last_saved_by: Some("최종 저장자".into()),
            // Raw u64 FILETIME, close to a measured value (about 2025-09-17 04:32:50Z).
            create_time: Some(133_713_837_705_000_000),
            modify_time: Some(133_713_839_930_000_000),
        };
        let bytes = write::hwp_summary_information(&meta);
        let parsed = parse_summary(&bytes);
        assert_eq!(parsed, meta);
    }

    /// PID 0x14 (the date string) is written as create_time in KST, as in genuine files.
    /// Genuine sample: create=2004-04-19T06:24:11Z gives "2004년 4월 19일 월요일 오후 3:24:11".
    #[test]
    fn 요약정보_pid14_날짜문자열_작성일시_kst() {
        // 2004-04-19 06:24:11 UTC = FILETIME 127268294518110000 (to the second).
        let ft = hwp_model::iso8601_utc_to_filetime("2004-04-19T06:24:11Z").unwrap();
        let meta = Metadata {
            create_time: Some(ft),
            // 0x14 comes from the creation time even when the modification time differs.
            modify_time: Some(hwp_model::iso8601_utc_to_filetime("2025-07-17T07:13:43Z").unwrap()),
            ..Default::default()
        };
        let bytes = write::hwp_summary_information(&meta);
        // The stream must contain the KST date string (UTF-16LE).
        let needle: Vec<u8> = "2004년 4월 19일 월요일 오후 3:24:11"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert!(
            bytes.windows(needle.len()).any(|w| w == needle.as_slice()),
            "PID 0x14에 작성일시 KST 문자열이 없다"
        );
        // The parser ignores 0x14, so only create_time and modify_time round-trip.
        let parsed = parse_summary(&bytes);
        assert_eq!(parsed.create_time, meta.create_time);
        assert_eq!(parsed.modify_time, meta.modify_time);
    }

    /// Without create_time, 0x14 falls back to modify_time.
    #[test]
    fn 요약정보_pid14_작성일시없으면_수정일시() {
        let ft = hwp_model::iso8601_utc_to_filetime("2025-09-17T04:32:50Z").unwrap();
        let meta = Metadata {
            modify_time: Some(ft),
            ..Default::default()
        };
        let bytes = write::hwp_summary_information(&meta);
        let needle: Vec<u8> = "2025년 9월 17일 수요일 오후 1:32:50"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert!(
            bytes.windows(needle.len()).any(|w| w == needle.as_slice()),
            "PID 0x14 대체(수정일시 KST) 문자열이 없다"
        );
    }

    #[test]
    fn empty_metadata_parses_to_default() {
        let bytes = write::hwp_summary_information(&Metadata::default());
        assert_eq!(parse_summary(&bytes), Metadata::default());
    }

    #[test]
    fn garbage_is_tolerated() {
        assert_eq!(parse_summary(&[0u8; 4]), Metadata::default());
        assert_eq!(parse_summary(&[]), Metadata::default());
    }
}
