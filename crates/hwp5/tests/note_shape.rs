//! HWPX to HWP: the section's footnote and endnote number format survives into the two note
//! shapes (#690), for the fields Hancom's native HWP Save As established.

#[path = "../../hwp-cli/tests/common/temp_path.rs"]
mod temp_path;

const REST_FOOT: &str = r##"<hp:noteLine length="-1" type="SOLID" width="0.12 mm" color="#000000"/><hp:noteSpacing betweenNotes="283" belowLine="567" aboveLine="850"/><hp:numbering type="CONTINUOUS" newNum="1"/><hp:placement place="EACH_COLUMN" beneathText="0"/>"##;
const REST_END: &str = r##"<hp:noteLine length="14692344" type="SOLID" width="0.12 mm" color="#000000"/><hp:noteSpacing betweenNotes="0" belowLine="567" aboveLine="850"/><hp:numbering type="CONTINUOUS" newNum="1"/><hp:placement place="END_OF_DOCUMENT" beneathText="0"/>"##;

fn note_pr(element: &str, format: &str, rest: &str) -> String {
    format!("<{element}>{format}{rest}</{element}>")
}

/// Writes a Markdown document whose section carries `children` as its HWPX secPr children and
/// returns the reread footnote and endnote shapes with the write warnings.
fn shapes(name: &str, children: Vec<String>) -> (Vec<u8>, Vec<u8>, Vec<String>) {
    let mut doc = hwp_convert::from_markdown("note shapes");
    let def = doc.sections[0].paragraphs[0]
        .controls
        .iter_mut()
        .find_map(|c| match c {
            hwp_model::Control::SectionDef(def) => Some(def),
            _ => None,
        })
        .expect("section definition");
    assert!(def.extras.is_empty(), "a synthesized section");
    def.secpr_raw_children = children;
    let out = temp_path::TempPath::new("hwp5-note-shape-tests", name);
    let warnings = hwp5::write_document(&doc, &out, &hwp5::WriteOptions::default()).unwrap();
    let reread = hwp5::read_document(&out).unwrap().document;
    let def = reread.sections[0].paragraphs[0]
        .controls
        .iter()
        .find_map(|c| match c {
            hwp_model::Control::SectionDef(def) => Some(def.clone()),
            _ => None,
        })
        .expect("reread section definition");
    (
        def.footnote_shape_raw.expect("footnote shape"),
        def.endnote_shape_raw.expect("endnote shape"),
        warnings,
    )
}

#[test]
fn hwpx_note_number_formats_survive_into_the_hwp_note_shapes() {
    // AC1/AC3: different settings per kind. The footnote is the #677 probe's setting, whose
    // Hancom native HWP Save As bytes start 03 10 00 00 00 00 28 00 29 00.
    let (foot, end, warnings) = shapes(
        "formats.hwp",
        vec![
            note_pr(
                "hp:footNotePr",
                r#"<hp:autoNumFormat type="ROMAN_SMALL" userChar="" prefixChar="(" suffixChar=")" supscript="1"/>"#,
                REST_FOOT,
            ),
            note_pr(
                "hp:endNotePr",
                r#"<hp:autoNumFormat type="DIGIT" userChar="" prefixChar="[" suffixChar="]" supscript="0"/>"#,
                REST_END,
            ),
        ],
    );
    assert_eq!(
        foot[..10],
        [0x03, 0x10, 0, 0, 0, 0, 0x28, 0, 0x29, 0],
        "footnote: ROMAN_SMALL, superscript, ( and )"
    );
    assert_eq!(
        end[..10],
        [0, 0, 0, 0, 0, 0, 0x5b, 0, 0x5d, 0],
        "endnote: DIGIT, no superscript, [ and ]"
    );
    assert!(
        !warnings.iter().any(|w| w.contains("NotePr")),
        "mapped settings report nothing: {warnings:?}"
    );
}

#[test]
fn default_and_unmeasured_note_settings_keep_the_default_shapes() {
    // AC4: no secPr children gives the default shapes; an unmeasured type keeps the default
    // number shape and is reported.
    let (foot, end, _) = shapes("defaults.hwp", Vec::new());
    let (foot_u, _, warnings) = shapes(
        "unmeasured.hwp",
        vec![note_pr(
            "hp:footNotePr",
            r#"<hp:autoNumFormat type="ROMAN_CAPITAL" userChar="" prefixChar="" suffixChar=")" supscript="0"/>"#,
            REST_FOOT,
        )],
    );
    assert_eq!(foot[..4], [0, 0, 0, 0]);
    assert_eq!(end[..4], [0, 0, 0, 0]);
    assert_eq!(foot_u, foot, "an unmeasured type keeps the default shape");
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("footNotePr") && w.contains("ROMAN_CAPITAL")),
        "an unmeasured type is reported: {warnings:?}"
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("HWPX로 저장하거나 지원하는 값으로 설정을 변경하세요")),
        "the report gives a next step: {warnings:?}"
    );
}

const ROMAN: [u8; 10] = [0x03, 0x10, 0, 0, 0, 0, 0x28, 0, 0x29, 0];

#[test]
fn single_quoted_note_attributes_map() {
    // #690 review: single quotes are the same XML.
    let (foot, _, _) = shapes(
        "single-quotes.hwp",
        vec![note_pr(
            "hp:footNotePr",
            "<hp:autoNumFormat type='ROMAN_SMALL' userChar='' prefixChar='(' suffixChar=')' supscript='1'/>",
            REST_FOOT,
        )],
    );
    assert_eq!(foot[..10], ROMAN, "single-quoted ROMAN_SMALL maps to 03 10");
}

#[test]
fn an_aliased_note_prefix_maps() {
    // #690 review: the reader matches by local name, so another prefix bound to the same
    // namespace is the same element.
    let (_, end, _) = shapes(
        "aliased.hwp",
        vec![format!(
            "<x:endNotePr xmlns:x=\"http://www.hancom.co.kr/hwpml/2011/paragraph\">{}{}</x:endNotePr>",
            r#"<x:autoNumFormat type="ROMAN_SMALL" userChar="" prefixChar="(" suffixChar=")" supscript="1"/>"#,
            REST_END.replace("<hp:", "<x:")
        )],
    );
    assert_eq!(end[..10], ROMAN, "an aliased prefix maps");
}

#[test]
fn reordered_default_note_attributes_report_no_loss() {
    // #690 review: the defaults are compared as attribute sets, so another attribute or child
    // order, or other whitespace, is no difference.
    let (_, _, warnings) = shapes(
        "reordered.hwp",
        vec![format!(
            "<hp:endNotePr>{}{}</hp:endNotePr>",
            r#"<hp:autoNumFormat supscript="1" suffixChar=")" prefixChar="(" userChar="" type="ROMAN_SMALL"/>"#,
            r##"<hp:placement beneathText="0" place="END_OF_DOCUMENT"/><hp:noteLine  color="#000000" width="0.12 mm" type="SOLID" length="14692344" /><hp:noteSpacing aboveLine="850" belowLine="567" betweenNotes="0"/><hp:numbering newNum="1" type="CONTINUOUS"/>"##
        )],
    );
    assert!(
        !warnings.iter().any(|w| w.contains("NotePr")),
        "reordered default attributes and children report nothing: {warnings:?}"
    );
}

#[test]
fn boolean_supscript_words_map_and_other_values_are_reported() {
    // #690 review: supscript is xs:boolean, so "true"/"false" are lexical forms too. Any other
    // value keeps the default bit and is reported.
    let (foot, end, warnings) = shapes(
        "supscript-words.hwp",
        vec![
            note_pr(
                "hp:footNotePr",
                r#"<hp:autoNumFormat type="ROMAN_SMALL" userChar="" prefixChar="(" suffixChar=")" supscript="true"/>"#,
                REST_FOOT,
            ),
            note_pr(
                "hp:endNotePr",
                r#"<hp:autoNumFormat type="DIGIT" userChar="" prefixChar="" suffixChar=")" supscript="yes"/>"#,
                REST_END,
            ),
        ],
    );
    assert_eq!(
        foot[..10],
        ROMAN,
        "supscript=\"true\" sets the superscript bit"
    );
    assert_eq!(
        end[1] & 0x10,
        0,
        "an invalid supscript keeps the default bit"
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("endNotePr") && w.contains("supscript=yes")),
        "an invalid supscript is reported: {warnings:?}"
    );
}

#[test]
fn omitted_note_children_report_no_loss() {
    // #690 review: a footNotePr holding only autoNumFormat (the reduced form some producers
    // write) omits the other children, and an omitted child loses nothing.
    let (foot, _, warnings) = shapes(
        "autonum-only.hwp",
        vec![note_pr(
            "hp:footNotePr",
            r#"<hp:autoNumFormat type="ROMAN_SMALL" userChar="" prefixChar="(" suffixChar=")" supscript="1"/>"#,
            "",
        )],
    );
    assert_eq!(foot[..10], ROMAN);
    assert!(
        !warnings.iter().any(|w| w.contains("NotePr")),
        "omitted children report nothing: {warnings:?}"
    );
}

#[test]
fn omitted_auto_number_characters_are_empty() {
    let format = r#"<hp:autoNumFormat type="ROMAN_SMALL"/>"#;
    let (foot, end, warnings) = shapes(
        "omitted-number-characters.hwp",
        vec![
            note_pr("hp:footNotePr", format, ""),
            note_pr("hp:endNotePr", format, ""),
        ],
    );
    for shape in [foot, end] {
        assert_eq!(shape[0], 3);
        assert_eq!(&shape[6..10], &[0; 4], "omitted characters are empty");
    }
    assert!(!warnings.iter().any(|w| w.contains("NotePr")));
}

#[test]
fn default_placement_boolean_word_reports_no_loss() {
    let (_, _, warnings) = shapes(
        "default-placement-word.hwp",
        vec![note_pr(
            "hp:endNotePr",
            "",
            r#"<hp:placement place="END_OF_DOCUMENT" beneathText="false"/>"#,
        )],
    );
    assert!(
        !warnings.iter().any(|w| w.contains("NotePr")),
        "{warnings:?}"
    );
}

#[test]
fn omitted_placement_boolean_reports_no_loss() {
    let (_, _, warnings) = shapes(
        "default-placement-omitted.hwp",
        vec![note_pr(
            "hp:endNotePr",
            "",
            r#"<hp:placement place="END_OF_DOCUMENT"/>"#,
        )],
    );
    assert!(
        !warnings.iter().any(|w| w.contains("NotePr")),
        "{warnings:?}"
    );
}

#[test]
fn local_namespace_declarations_on_note_children_are_not_settings() {
    let (_, _, warnings) = shapes(
        "note-child-namespace.hwp",
        vec![note_pr(
            "hp:endNotePr",
            "",
            r#"<hp:placement xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph" xmlns="urn:example:extension" place="END_OF_DOCUMENT" beneathText="0"/>"#,
        )],
    );
    assert!(
        !warnings.iter().any(|w| w.contains("NotePr")),
        "{warnings:?}"
    );
}

#[test]
fn a_same_named_note_element_of_another_namespace_is_not_mapped() {
    // #690 review: only the OWPML paragraph namespace's footNotePr is the note setting. A
    // vendor element that shares its local name keeps the default and is not a loss.
    let (foot, _, warnings) = shapes(
        "foreign-namespace.hwp",
        vec![format!(
            "<v:footNotePr xmlns:v=\"urn:example:vendor\">{}</v:footNotePr>",
            r#"<v:autoNumFormat type="ROMAN_SMALL" userChar="" prefixChar="(" suffixChar=")" supscript="1"/>"#,
        )],
    );
    let (default, _, _) = shapes("foreign-namespace-default.hwp", Vec::new());
    assert_eq!(
        foot, default,
        "a foreign footNotePr keeps the default shape"
    );
    assert!(
        !warnings.iter().any(|w| w.contains("NotePr")),
        "a foreign element is no note setting: {warnings:?}"
    );
}

#[test]
fn an_unbound_note_prefix_is_reported_not_guessed() {
    // #690 review: a prefix no binding reaches leaves the namespace unknown, so the element is
    // neither mapped nor silently dropped.
    let (foot, _, warnings) = shapes(
        "unbound-prefix.hwp",
        vec![note_pr(
            "q:footNotePr",
            r#"<q:autoNumFormat type="ROMAN_SMALL" userChar="" prefixChar="(" suffixChar=")" supscript="1"/>"#,
            "",
        )],
    );
    let (default, _, _) = shapes("unbound-prefix-default.hwp", Vec::new());
    assert_eq!(
        foot, default,
        "an unresolved element keeps the default shape"
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("footNotePr") && w.contains("namespace")),
        "an unresolved namespace is reported: {warnings:?}"
    );
}

#[test]
fn integer_defaults_compare_numerically() {
    // #690 review: "01" is the integer 1, so a lexical variant of a default is no loss.
    let (_, _, warnings) = shapes(
        "numeric-defaults.hwp",
        vec![note_pr(
            "hp:endNotePr",
            r#"<hp:autoNumFormat type="ROMAN_SMALL" userChar="" prefixChar="(" suffixChar=")" supscript="1"/>"#,
            r#"<hp:numbering type="CONTINUOUS" newNum="01"/><hp:noteSpacing betweenNotes="00" belowLine="+567" aboveLine="850"/>"#,
        )],
    );
    assert!(
        !warnings.iter().any(|w| w.contains("NotePr")),
        "integer variants of the defaults report nothing: {warnings:?}"
    );
}
