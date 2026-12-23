//! Font resolution chain.
//!
//! Resolve the requested family, its alternate, Korean fallbacks, then the system default.
//! Record every result because font choice affects pixel placement.

use std::collections::HashMap;
use std::sync::Arc;

use fontdb::{Database, Family, Query, Source, Weight};
use hwp_model::Document;
use sha2::{Digest as _, Sha256};

use crate::issues::{RenderIssueAccumulator, RenderIssueCode};

pub const MAX_FONT_RESOLUTIONS: usize = 512;

/// Korean fallback priority for unclassified requests.
const FALLBACKS: &[&str] = &[
    "함초롬바탕",
    "함초롬돋움",
    "Apple SD Gothic Neo",
    "AppleGothic",
    "NanumGothic",
    "나눔고딕",
    "Noto Sans CJK KR",
    "Noto Sans KR",
];

/// Sans-serif fallbacks.
const GOTHIC_FALLBACKS: &[&str] = &[
    "함초롬돋움",
    "Apple SD Gothic Neo",
    "나눔고딕",
    "NanumGothic",
    "맑은 고딕",
    "Malgun Gothic",
    "AppleGothic",
    "Noto Sans CJK KR",
    "Noto Sans KR",
];

/// Serif fallbacks.
const SERIF_FALLBACKS: &[&str] = &[
    "함초롬바탕",
    "AppleMyungjo",
    "나눔명조",
    "NanumMyeongjo",
    "Batang",
    "바탕",
    "Noto Serif CJK KR",
    "Apple SD Gothic Neo",
];

#[derive(Clone, Copy, PartialEq)]
enum FontClass {
    Gothic,
    Serif,
}

/// Use Korean and Latin name fragments to keep substitutions in the same class
/// and minimize glyph changes.
fn classify(name: &str) -> Option<FontClass> {
    let lower = name.to_ascii_lowercase();
    const GOTHIC: &[&str] = &["돋움", "돋음", "고딕", "헤드라인", "굴림"];
    const GOTHIC_L: &[&str] = &["gothic", "dotum", "gulim", "headline", "sans"];
    const SERIF: &[&str] = &["바탕", "명조", "신명조", "궁서"];
    const SERIF_L: &[&str] = &[
        "batang", "myungjo", "myeongjo", "gungsuh", "serif", "mincho",
    ];
    if GOTHIC.iter().any(|k| name.contains(k)) || GOTHIC_L.iter().any(|k| lower.contains(k)) {
        return Some(FontClass::Gothic);
    }
    if SERIF.iter().any(|k| name.contains(k)) || SERIF_L.iter().any(|k| lower.contains(k)) {
        return Some(FontClass::Serif);
    }
    None
}

pub struct LoadedFont {
    pub data: Arc<Vec<u8>>,
    pub index: u32,
    /// Resolved family name for reports.
    pub family: String,
}

/// A resolved face together with the shaping effect still required for it.
///
/// A bold request uses a real `Weight::BOLD` face when one exists. The renderer
/// only applies its synthetic stroke when the selected face is not an exact
/// bold face, preserving the previous faux-bold fallback behavior.
#[derive(Clone)]
pub(crate) struct FontSelection {
    pub font: Arc<LoadedFont>,
    pub faux_bold: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum FontCacheKey {
    Family {
        requested: String,
        alt: Option<String>,
        bold: bool,
    },
    Coverage {
        character: char,
        bold: bool,
    },
}

/// Font resolution observed during rendering.
///
/// Certification uses this stable record independently of the human-readable report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontResolution {
    pub requested: String,
    /// Whether the request asked for a bold face.  Regular and bold requests
    /// for the same family can resolve to different faces and must stay
    /// distinct records, so identity includes the requested weight state.
    pub requested_bold: bool,
    pub resolved: Option<String>,
    pub resolved_sha256: Option<String>,
    pub resolved_face_index: Option<u32>,
    pub outcome: FontResolutionOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontResolutionOutcome {
    /// fontdb resolved the directly requested family name.  The requested
    /// name may be a secondary family alias of the selected face (fontdb
    /// matches every family name a face carries); that is still a direct
    /// match, not a substitution.
    Matched,
    /// Resolution through the document's alt name, a class fallback-list
    /// entry, or the generic sans fallback — anything that is not the
    /// directly requested family.
    Substituted,
    Missing,
    /// A character-specific fallback supplied a missing glyph.
    CoverageSubstituted,
}

pub struct FontStore {
    db: Database,
    /// Loaded fonts by fontdb ID.
    loaded: HashMap<fontdb::ID, Arc<LoadedFont>>,
    /// Resolution cache keyed by requested family, alternate family, and weight.
    resolved: HashMap<FontCacheKey, Option<FontSelection>>,
    /// Source-bounded resolution diagnostics without document text.
    pub issues: RenderIssueAccumulator,
    /// Record each machine-readable result once per cached request.
    pub resolutions: Vec<FontResolution>,
    pub resolutions_complete: bool,
    /// Table-cell content heights from the layout measure pass, for one document
    /// layout at a time (#321). The layout owns the lifetime: it clears this on
    /// entry and exit, since the keys are cell addresses inside that document.
    pub(crate) measured_cells: HashMap<MeasuredCell, f32>,
    /// Set by the layout when a floating table in a measured switched body fails the B23
    /// body-bottom fit (Q9 in two columns, #730), for the section being laid out.
    pub(crate) switch_table_unfit: bool,
    /// The address of the top-level paragraph of a measured switched body whose objects the
    /// layout is placing, so the table arm can tell an admitted switched-body table that lost
    /// its B23 placement (no anchor, F2, a boundary, the body-bottom fit) from a nested one
    /// (#730). `None` outside that call.
    pub(crate) switched_top_para: Option<usize>,
    /// Sections whose measured one-to-two switch keeps the fallback because a switched-body
    /// floating table failed that fit in an earlier pass (#730). Owned by the layout like
    /// `measured_cells`.
    pub(crate) switch_off: Vec<usize>,
}

/// A table cell's measure-pass input: its address in the document being laid
/// out, the content width and the page size, as `f32` bits, and the B20 anchor
/// frames its nested objects resolve against, if any (#633 phase B).
pub(crate) type MeasuredCell = (usize, u32, u32, u32, bool, Option<[u32; 11]>);

impl FontStore {
    pub fn new() -> Self {
        let mut db = Database::new();
        db.load_system_fonts();
        Self::from_database(db)
    }

    /// Start without system fonts. Certification loads only explicitly named directories
    /// to exclude ambient fallback.
    pub fn new_isolated() -> Self {
        Self::from_database(Database::new())
    }

    fn from_database(db: Database) -> Self {
        Self {
            db,
            loaded: HashMap::new(),
            resolved: HashMap::new(),
            issues: RenderIssueAccumulator::new(),
            resolutions: Vec::new(),
            resolutions_complete: true,
            measured_cells: HashMap::new(),
            switch_table_unfit: false,
            switched_top_para: None,
            switch_off: Vec::new(),
        }
    }

    /// Load an additional font directory for --font-dir.
    pub fn load_dir(&mut self, dir: &std::path::Path) {
        self.db.load_fonts_dir(dir);
        self.resolved.clear();
    }

    /// Load one file in caller order. Certification uses the verified manifest order
    /// so directory enumeration cannot affect face selection.
    pub fn load_file(&mut self, path: &std::path::Path) -> std::io::Result<()> {
        let result = self.db.load_font_file(path);
        self.resolved.clear();
        result
    }

    /// Give an isolated chart font set a generic fallback before its first lookup.
    pub(crate) fn use_first_family_as_sans(&mut self) -> bool {
        let family = self
            .db
            .faces()
            .find_map(|face| face.families.first().map(|(name, _)| name.clone()));
        if let Some(family) = family {
            self.db.set_sans_serif_family(family);
            true
        } else {
            false
        }
    }

    /// Resolve a document language slot and face ID.
    pub fn resolve(
        &mut self,
        doc: &Document,
        lang_slot: usize,
        face_id: u16,
    ) -> Option<Arc<LoadedFont>> {
        self.resolve_with_style(doc, lang_slot, face_id, false)
    }

    /// Resolve a face for a bold or regular shaping request.
    ///
    /// This is the public style-aware wrapper. Callers that also need to know
    /// whether synthetic bold is required should use the crate-internal
    /// `resolve_selection` helper.
    pub fn resolve_with_style(
        &mut self,
        doc: &Document,
        lang_slot: usize,
        face_id: u16,
        bold: bool,
    ) -> Option<Arc<LoadedFont>> {
        self.resolve_selection(doc, lang_slot, face_id, bold)
            .map(|selection| selection.font)
    }

    /// Resolve a face and retain the faux-bold decision for shaping.
    pub(crate) fn resolve_selection(
        &mut self,
        doc: &Document,
        lang_slot: usize,
        face_id: u16,
        bold: bool,
    ) -> Option<FontSelection> {
        let face = doc.header.fonts.get(lang_slot)?.get(face_id as usize);
        let requested = face.map(|f| f.name.clone()).unwrap_or_default();
        let alt = face.and_then(|f| f.alt_name.clone());
        self.resolve_by_name(requested, alt, bold)
    }

    /// Resolve an external family such as WMF LOGFONT through the regular fallback chain.
    /// The font_substituted issue records replacements.
    pub(crate) fn resolve_family_selection(
        &mut self,
        name: &str,
        bold: bool,
    ) -> Option<FontSelection> {
        self.resolve_by_name(name.to_string(), None, bold)
    }

    /// Keep family caching, diagnostics and resolution records together.
    fn resolve_by_name(
        &mut self,
        requested: String,
        alt: Option<String>,
        bold: bool,
    ) -> Option<FontSelection> {
        let cache_key = FontCacheKey::Family {
            requested: requested.clone(),
            alt: alt.clone(),
            bold,
        };

        if let Some(cached) = self.resolved.get(&cache_key) {
            return cached.clone();
        }

        let mut candidates: Vec<&str> = Vec::new();
        if !requested.is_empty() {
            candidates.push(&requested);
        }
        if let Some(alt) = &alt {
            candidates.push(alt);
        }
        // Minimize glyph changes with same-class fallbacks.
        let class = classify(&requested).or_else(|| alt.as_deref().and_then(classify));
        candidates.extend(match class {
            Some(FontClass::Gothic) => GOTHIC_FALLBACKS,
            Some(FontClass::Serif) => SERIF_FALLBACKS,
            None => FALLBACKS,
        });

        let mut result = None;
        for name in &candidates {
            if let Some(selection) = self.try_family_with_style(name, bold) {
                let font = &selection.font;
                if *name != requested {
                    self.issues.push(
                        RenderIssueCode::FontSubstituted,
                        resolution_detail(&requested, name, bold),
                    );
                    self.record_resolution(FontResolution {
                        requested: requested.clone(),
                        requested_bold: bold,
                        resolved: Some(font.family.clone()),
                        resolved_sha256: Some(sha256_hex(&font.data)),
                        resolved_face_index: Some(font.index),
                        outcome: FontResolutionOutcome::Substituted,
                    });
                } else {
                    self.issues.push(
                        RenderIssueCode::FontMatched,
                        resolution_detail(&requested, name, bold),
                    );
                    self.record_resolution(FontResolution {
                        requested: requested.clone(),
                        requested_bold: bold,
                        resolved: Some(font.family.clone()),
                        resolved_sha256: Some(sha256_hex(&font.data)),
                        resolved_face_index: Some(font.index),
                        outcome: FontResolutionOutcome::Matched,
                    });
                }
                result = Some(selection);
                break;
            }
        }
        // Last resort when Korean fonts are unavailable.
        if result.is_none()
            && let Some(id) = self.db.query(&Query {
                families: &[Family::SansSerif],
                weight: requested_weight(bold),
                ..Query::default()
            })
            && let Some(selection) = self.load_selection_by_id(id, bold)
        {
            let font = &selection.font;
            self.issues.push(
                RenderIssueCode::FontSubstituted,
                resolution_detail(&requested, &font.family, bold),
            );
            self.record_resolution(FontResolution {
                requested: requested.clone(),
                requested_bold: bold,
                resolved: Some(font.family.clone()),
                resolved_sha256: Some(sha256_hex(&font.data)),
                resolved_face_index: Some(font.index),
                outcome: FontResolutionOutcome::Substituted,
            });
            result = Some(selection);
        }
        if result.is_none() {
            self.issues
                .push(RenderIssueCode::FontMissing, requested.as_bytes());
            self.record_resolution(FontResolution {
                requested: requested.clone(),
                requested_bold: bold,
                resolved: None,
                resolved_sha256: None,
                resolved_face_index: None,
                outcome: FontResolutionOutcome::Missing,
            });
        }
        self.resolved.insert(cache_key, result.clone());
        result
    }

    /// Find a non-.notdef glyph using HCR then CJK fallbacks.
    /// Cache coverage per character so a missing glyph changes only that character.
    pub fn font_covering(&mut self, c: char) -> Option<Arc<LoadedFont>> {
        self.font_covering_with_style(c, false)
    }

    /// Resolve a coverage fallback for a regular or bold shaping request.
    pub fn font_covering_with_style(&mut self, c: char, bold: bool) -> Option<Arc<LoadedFont>> {
        self.font_covering_selection(c, bold)
            .map(|selection| selection.font)
    }

    /// Resolve a coverage fallback and retain the faux-bold decision for shaping.
    pub(crate) fn font_covering_selection(&mut self, c: char, bold: bool) -> Option<FontSelection> {
        const COVERAGE_FALLBACKS: &[&str] = &[
            "함초롬바탕",
            "HCR Batang",
            "함초롬돋움",
            "HCR Dotum",
            "Noto Serif CJK KR",
            "Noto Sans CJK KR",
            "NanumMyeongjo",
            "NanumGothic",
            "Apple SD Gothic Neo",
            "AppleMyungjo",
        ];
        let key = FontCacheKey::Coverage { character: c, bold };
        if let Some(cached) = self.resolved.get(&key) {
            return cached.clone();
        }
        let mut result = None;
        for name in COVERAGE_FALLBACKS {
            if let Some(selection) = self.try_family_with_style(name, bold)
                && font_has_char(&selection.font, c)
            {
                let font = &selection.font;
                self.record_resolution(FontResolution {
                    requested: "coverage_fallback".to_string(),
                    requested_bold: bold,
                    resolved: Some(font.family.clone()),
                    resolved_sha256: Some(sha256_hex(&font.data)),
                    resolved_face_index: Some(font.index),
                    outcome: FontResolutionOutcome::CoverageSubstituted,
                });
                result = Some(selection);
                break;
            }
        }
        if result.is_none() {
            self.record_resolution(FontResolution {
                requested: "coverage_fallback".to_string(),
                requested_bold: bold,
                resolved: None,
                resolved_sha256: None,
                resolved_face_index: None,
                outcome: FontResolutionOutcome::Missing,
            });
        }
        self.resolved.insert(key, result.clone());
        result
    }

    fn try_family_with_style(&mut self, name: &str, bold: bool) -> Option<FontSelection> {
        let id = self.db.query(&Query {
            families: &[Family::Name(name)],
            weight: requested_weight(bold),
            ..Query::default()
        })?;
        self.load_selection_by_id(id, bold)
    }

    fn record_resolution(&mut self, resolution: FontResolution) {
        if self
            .resolutions
            .iter()
            .any(|existing| existing == &resolution)
        {
            return;
        }
        if self.resolutions.len() >= MAX_FONT_RESOLUTIONS {
            self.issues.push_once(
                RenderIssueCode::FontResolutionBudgetExceeded,
                b"font_resolution_budget_exceeded",
            );
            self.resolutions_complete = false;
            return;
        }
        self.resolutions.push(resolution);
    }

    fn load_by_id(&mut self, id: fontdb::ID) -> Option<Arc<LoadedFont>> {
        if let Some(loaded) = self.loaded.get(&id) {
            return Some(loaded.clone());
        }
        let face = self.db.face(id)?;
        let index = face.index;
        let family = face
            .families
            .first()
            .map(|(n, _)| n.clone())
            .unwrap_or_default();
        let data: Arc<Vec<u8>> = match &face.source {
            Source::File(path) => Arc::new(std::fs::read(path).ok()?),
            Source::Binary(bin) => Arc::new(bin.as_ref().as_ref().to_vec()),
            Source::SharedFile(_, bin) => Arc::new(bin.as_ref().as_ref().to_vec()),
        };
        let loaded = Arc::new(LoadedFont {
            data,
            index,
            family,
        });
        self.loaded.insert(id, loaded.clone());
        Some(loaded)
    }

    fn load_selection_by_id(&mut self, id: fontdb::ID, bold: bool) -> Option<FontSelection> {
        let actual_weight = self.db.face(id)?.weight;
        let font = self.load_by_id(id)?;
        Some(FontSelection {
            font,
            faux_bold: bold && actual_weight != Weight::BOLD,
        })
    }
}

fn requested_weight(bold: bool) -> Weight {
    if bold { Weight::BOLD } else { Weight::NORMAL }
}

fn resolution_detail(requested: &str, resolved: &str, bold: bool) -> String {
    if bold {
        format!("{requested}\0{resolved}\0bold")
    } else if requested == resolved {
        requested.to_string()
    } else {
        format!("{requested}\0{resolved}")
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl Default for FontStore {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether a character has a glyph other than .notdef.
fn font_has_char(font: &LoadedFont, c: char) -> bool {
    rustybuzz::ttf_parser::Face::parse(&font.data, font.index)
        .ok()
        .and_then(|f| f.glyph_index(c))
        .is_some_and(|g| g.0 != 0)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use hwp_model::{Document, FaceName};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    // A 400-byte outline font from ttf-parser's public test corpus. The test
    // builds two named faces from it, changing only the family name and OS/2
    // weight, so no host font directory is consulted.
    const DEMO_TTF_HEX: &str = "000100000007004000020030636d617000090076000001000000002c676c7966f1cb6698000001340000005c68656164f235ddf80000007c0000003668686561066100ca000000b400000024686d74780474006a000000f8000000086c6f6361002e00140000012c000000066d6178700005000b000000d8000000200001000000010000f59c29445f0f3cf5000203e800000000b492f40000000000dc2fa65c00060000025802bc000000030002000000000000000100000400fe70000002580006ffff0258000100000000000000000000000000000002000100000002000b00020000000000000000000000000000000000000000000002580064021c000600000001000000030000000c00040020000000040004000100000041ffff00000041ffffffc000010000000000000014002e0000000200640000025802bc00030007000033112111252111216401f4fe3401a4fe5c02bcfd4428026c000200060000021d02900002000a00001333030113331323272307adc463fef8da60dd593eef42010b0140fdb50290fd70c8c800";
    static TEMP_FONT_COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn hex_bytes(hex: &str) -> Vec<u8> {
        assert_eq!(hex.len() % 2, 0);
        (0..hex.len())
            .step_by(2)
            .map(|offset| u8::from_str_radix(&hex[offset..offset + 2], 16).unwrap())
            .collect()
    }

    fn be_u16(bytes: &[u8], offset: usize) -> u16 {
        u16::from_be_bytes([bytes[offset], bytes[offset + 1]])
    }

    fn be_u32(bytes: &[u8], offset: usize) -> u32 {
        u32::from_be_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ])
    }

    fn push_u16(bytes: &mut Vec<u8>, value: u16) {
        bytes.extend_from_slice(&value.to_be_bytes());
    }

    fn push_u32(bytes: &mut Vec<u8>, value: u32) {
        bytes.extend_from_slice(&value.to_be_bytes());
    }

    fn align4(bytes: &mut Vec<u8>) {
        while !bytes.len().is_multiple_of(4) {
            bytes.push(0);
        }
    }

    fn table_checksum(bytes: &[u8]) -> u32 {
        bytes
            .chunks(4)
            .map(|chunk| {
                let mut word = [0; 4];
                word[..chunk.len()].copy_from_slice(chunk);
                u32::from_be_bytes(word)
            })
            .fold(0u32, u32::wrapping_add)
    }

    fn weight_font(family: &str, weight: u16) -> Vec<u8> {
        weight_font_with_families(&[(family, 0x0409)], weight)
    }

    /// Build a single-face font carrying one family name per (name, language)
    /// pair, so a face with a secondary family alias can be tested without a
    /// host font directory.
    fn weight_font_with_families(families: &[(&str, u16)], weight: u16) -> Vec<u8> {
        let base = hex_bytes(DEMO_TTF_HEX);
        let table_count = usize::from(be_u16(&base, 4));
        let mut tables = Vec::<([u8; 4], Vec<u8>)>::with_capacity(table_count + 2);
        for index in 0..table_count {
            let record = 12 + index * 16;
            let mut tag = [0; 4];
            tag.copy_from_slice(&base[record..record + 4]);
            let offset = be_u32(&base, record + 8) as usize;
            let length = be_u32(&base, record + 12) as usize;
            tables.push((tag, base[offset..offset + length].to_vec()));
        }

        let post_script = families[0].0.replace(' ', "");
        let mut encoded: Vec<(u16, u16, Vec<u8>)> = families
            .iter()
            .map(|(name, language)| {
                (
                    1u16,
                    *language,
                    name.encode_utf16().flat_map(u16::to_be_bytes).collect(),
                )
            })
            .collect();
        encoded.push((
            6u16,
            0x0409,
            post_script
                .encode_utf16()
                .flat_map(u16::to_be_bytes)
                .collect(),
        ));
        let mut name = Vec::new();
        push_u16(&mut name, 0); // format
        push_u16(&mut name, encoded.len() as u16); // count
        push_u16(&mut name, 6 + encoded.len() as u16 * 12); // string storage offset
        let mut storage = Vec::new();
        for (name_id, language, bytes) in &encoded {
            push_u16(&mut name, 3); // Windows Unicode BMP
            push_u16(&mut name, 1);
            push_u16(&mut name, *language);
            push_u16(&mut name, *name_id);
            push_u16(&mut name, bytes.len() as u16);
            push_u16(&mut name, storage.len() as u16);
            storage.extend_from_slice(bytes);
        }
        name.extend_from_slice(&storage);
        tables.push((*b"name", name));

        let mut os2 = vec![0; 78];
        os2[0..2].copy_from_slice(&0u16.to_be_bytes()); // version
        os2[4..6].copy_from_slice(&weight.to_be_bytes()); // usWeightClass
        os2[6..8].copy_from_slice(&5u16.to_be_bytes()); // usWidthClass: normal
        tables.push((*b"OS/2", os2));
        tables.sort_by_key(|(tag, _)| *tag);

        let count = tables.len() as u16;
        let mut out =
            Vec::with_capacity(256 + tables.iter().map(|(_, data)| data.len()).sum::<usize>());
        push_u32(&mut out, 0x0001_0000);
        push_u16(&mut out, count);
        push_u16(&mut out, 128); // searchRange for 16 records
        push_u16(&mut out, 3); // entrySelector
        push_u16(&mut out, count * 16 - 128); // rangeShift
        out.resize(12 + usize::from(count) * 16, 0);

        for (index, (tag, data)) in tables.iter().enumerate() {
            align4(&mut out);
            let offset = out.len() as u32;
            out.extend_from_slice(data);
            let record = 12 + index * 16;
            out[record..record + 4].copy_from_slice(tag);
            out[record + 4..record + 8].copy_from_slice(&table_checksum(data).to_be_bytes());
            out[record + 8..record + 12].copy_from_slice(&offset.to_be_bytes());
            out[record + 12..record + 16].copy_from_slice(&(data.len() as u32).to_be_bytes());
        }
        out
    }

    fn temp_font_path(label: &str) -> PathBuf {
        let serial = TEMP_FONT_COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "hwp-render-font-weight-{}-{serial}-{label}.ttf",
            std::process::id()
        ))
    }

    pub(crate) fn isolated_layout_font(doc: &mut Document) -> FontStore {
        let family = "HWP Layout Fixture";
        let mut fonts = FontStore::new_isolated();
        fonts.db.load_font_data(weight_font(family, 400));
        for slot in &mut doc.header.fonts {
            if slot.is_empty() {
                slot.push(FaceName::default());
            }
            for face in slot {
                face.name = family.into();
            }
        }
        fonts
    }

    fn test_document(family: &str) -> Document {
        let mut document = Document::default();
        document.header.fonts[0].push(FaceName {
            name: family.to_string(),
            ..FaceName::default()
        });
        document
    }

    #[test]
    fn more_than_512_distinct_font_requests_are_bounded_and_fatal() {
        let mut store = FontStore::new_isolated();
        for index in 0..=MAX_FONT_RESOLUTIONS {
            store.record_resolution(FontResolution {
                requested: format!("font-{index}"),
                requested_bold: false,
                resolved: None,
                resolved_sha256: None,
                resolved_face_index: None,
                outcome: FontResolutionOutcome::Missing,
            });
        }
        assert_eq!(store.resolutions.len(), MAX_FONT_RESOLUTIONS);
        assert!(!store.resolutions_complete);
        let report = store.issues.finish();
        assert_eq!(report.issue_count, 1);
        assert_eq!(
            report.issues[0].code,
            RenderIssueCode::FontResolutionBudgetExceeded
        );
        assert!(report.has_required_failure());
    }

    #[test]
    fn isolated_weight_resolution_selects_regular_and_bold_bytes_deterministically() {
        let family = "HWP Weight Fixture";
        let regular_bytes = weight_font(family, 400);
        let bold_bytes = weight_font(family, 700);
        let regular_hash = sha256_hex(&regular_bytes);
        let bold_hash = sha256_hex(&bold_bytes);
        assert_ne!(regular_hash, bold_hash);

        let regular_path = temp_font_path("regular");
        let bold_path = temp_font_path("bold");
        std::fs::write(&regular_path, &regular_bytes).unwrap();
        std::fs::write(&bold_path, &bold_bytes).unwrap();

        let document = test_document(family);
        let mut store = FontStore::new_isolated();
        store.load_file(&regular_path).unwrap();
        store.load_file(&bold_path).unwrap();
        let regular = store.resolve(&document, 0, 0).unwrap();
        let bold = store.resolve_with_style(&document, 0, 0, true).unwrap();
        assert_eq!(sha256_hex(&regular.data), regular_hash);
        assert_eq!(sha256_hex(&bold.data), bold_hash);
        assert_eq!(store.resolutions.len(), 2);
        let mut weight_states: Vec<bool> = store
            .resolutions
            .iter()
            .map(|resolution| resolution.requested_bold)
            .collect();
        weight_states.sort();
        assert_eq!(
            weight_states,
            vec![false, true],
            "regular and bold requests stay distinct identity records"
        );
        assert!(store.resolutions.iter().any(|resolution| {
            resolution.resolved_sha256.as_deref() == Some(regular_hash.as_str())
                && resolution.resolved_face_index == Some(0)
        }));
        assert!(store.resolutions.iter().any(|resolution| {
            resolution.resolved_sha256.as_deref() == Some(bold_hash.as_str())
                && resolution.resolved_face_index == Some(0)
        }));

        // Reversing the explicitly loaded manifest order must not change the
        // CSS-style weight match because the faces have distinct weights.
        let mut reversed = FontStore::new_isolated();
        reversed.load_file(&bold_path).unwrap();
        reversed.load_file(&regular_path).unwrap();
        let reversed_regular = reversed.resolve(&document, 0, 0).unwrap();
        let reversed_bold = reversed.resolve_with_style(&document, 0, 0, true).unwrap();
        assert_eq!(sha256_hex(&reversed_regular.data), regular_hash);
        assert_eq!(sha256_hex(&reversed_bold.data), bold_hash);

        // With no exact bold face the selected regular bytes remain the
        // fallback, and shaping can still apply faux-bold.
        let mut regular_only = FontStore::new_isolated();
        regular_only.load_file(&regular_path).unwrap();
        let selection = regular_only
            .resolve_selection(&document, 0, 0, true)
            .unwrap();
        assert_eq!(sha256_hex(&selection.font.data), regular_hash);
        assert!(selection.faux_bold);

        let _ = std::fs::remove_file(regular_path);
        let _ = std::fs::remove_file(bold_path);
    }

    #[test]
    fn bold_request_on_a_regular_only_face_is_a_distinct_record() {
        // Without the requested weight state, the bold resolution selects the
        // same regular bytes and dedups into the regular record, hiding the
        // bold request from the report.
        let family = "HWP Bold Identity Fixture";
        let bytes = weight_font(family, 400);
        let hash = sha256_hex(&bytes);
        let path = temp_font_path("regular-only");
        std::fs::write(&path, &bytes).unwrap();

        let document = test_document(family);
        let mut store = FontStore::new_isolated();
        store.load_file(&path).unwrap();
        store.resolve(&document, 0, 0).unwrap();
        store.resolve_with_style(&document, 0, 0, true).unwrap();
        assert_eq!(store.resolutions.len(), 2);
        let mut states: Vec<bool> = store
            .resolutions
            .iter()
            .map(|resolution| resolution.requested_bold)
            .collect();
        states.sort();
        assert_eq!(states, vec![false, true]);
        assert!(store.resolutions.iter().all(|resolution| {
            resolution.outcome == FontResolutionOutcome::Matched
                && resolution.resolved_sha256.as_deref() == Some(hash.as_str())
        }));

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn secondary_family_alias_on_the_selected_face_stays_matched() {
        // fontdb matches every family name a face carries, so requesting the
        // secondary (Korean-language) alias resolves the same face directly.
        let bytes = weight_font_with_families(
            &[
                ("HWP Alias Primary", 0x0409),
                ("HWP Alias Secondary", 0x0412),
            ],
            400,
        );
        let hash = sha256_hex(&bytes);
        let path = temp_font_path("aliased");
        std::fs::write(&path, &bytes).unwrap();

        let document = test_document("HWP Alias Secondary");
        let mut store = FontStore::new_isolated();
        store.load_file(&path).unwrap();
        let resolved = store.resolve(&document, 0, 0).unwrap();
        assert_eq!(sha256_hex(&resolved.data), hash);
        assert_eq!(store.resolutions.len(), 1);
        let resolution = &store.resolutions[0];
        assert_eq!(resolution.outcome, FontResolutionOutcome::Matched);
        assert_eq!(resolution.resolved_sha256.as_deref(), Some(hash.as_str()));

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn alt_name_and_class_fallback_are_substitution_outcomes() {
        // The document's own alt name resolves the face but is not the
        // directly requested family.
        let alt_bytes = weight_font("HWP Alt Face", 400);
        let alt_hash = sha256_hex(&alt_bytes);
        let alt_path = temp_font_path("alt");
        std::fs::write(&alt_path, &alt_bytes).unwrap();
        let mut document = test_document("HWP Missing Primary");
        document.header.fonts[0][0].alt_name = Some("HWP Alt Face".to_string());
        let mut store = FontStore::new_isolated();
        store.load_file(&alt_path).unwrap();
        store.resolve(&document, 0, 0).unwrap();
        assert_eq!(store.resolutions.len(), 1);
        assert_eq!(
            store.resolutions[0].outcome,
            FontResolutionOutcome::Substituted
        );
        assert_eq!(
            store.resolutions[0].resolved_sha256.as_deref(),
            Some(alt_hash.as_str())
        );

        // A class fallback-list entry is likewise a typed substitution.
        let fallback_bytes = weight_font("함초롬돋움", 400);
        let fallback_hash = sha256_hex(&fallback_bytes);
        let fallback_path = temp_font_path("fallback");
        std::fs::write(&fallback_path, &fallback_bytes).unwrap();
        let document = test_document("미지정 고딕체");
        let mut store = FontStore::new_isolated();
        store.load_file(&fallback_path).unwrap();
        store.resolve(&document, 0, 0).unwrap();
        assert_eq!(store.resolutions.len(), 1);
        assert_eq!(
            store.resolutions[0].outcome,
            FontResolutionOutcome::Substituted
        );
        assert_eq!(
            store.resolutions[0].resolved_sha256.as_deref(),
            Some(fallback_hash.as_str())
        );

        let _ = std::fs::remove_file(alt_path);
        let _ = std::fs::remove_file(fallback_path);
    }
}
