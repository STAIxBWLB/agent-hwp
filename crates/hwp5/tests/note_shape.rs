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
    shapes_in(name, Vec::new(), children)
}

/// [`shapes`] for a section whose HWPX secPr had `section_xmlns` in scope.
fn shapes_in(
    name: &str,
    section_xmlns: Vec<String>,
    children: Vec<String>,
) -> (Vec<u8>, Vec<u8>, Vec<String>) {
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
    def.secpr_xmlns = section_xmlns;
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
            .any(|w| w.contains("footNotePr(unbound prefix)")),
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

const PARAGRAPH_NS: &str = "http://www.hancom.co.kr/hwpml/2011/paragraph";

#[test]
fn an_alias_declared_only_on_the_section_root_maps() {
    // #206 review: the captured fragment inherits the section root's bindings, so an alias
    // declared there (not on the fragment) is the OWPML element.
    let (foot, _, warnings) = shapes_in(
        "inherited-alias.hwp",
        vec![format!("xmlns:x=\"{PARAGRAPH_NS}\"")],
        vec![note_pr(
            "x:footNotePr",
            r#"<x:autoNumFormat type="ROMAN_SMALL" userChar="" prefixChar="(" suffixChar=")" supscript="1"/>"#,
            "",
        )],
    );
    assert_eq!(foot[..10], ROMAN, "an inherited alias maps");
    assert!(
        !warnings.iter().any(|w| w.contains("NotePr")),
        "an inherited alias reports nothing: {warnings:?}"
    );
}

#[test]
fn a_prefix_the_section_root_binds_elsewhere_is_not_owpml() {
    // #206 review: the same prefix bound on the section root to another URI is a foreign
    // element, neither mapped nor reported as a loss.
    let (foot, _, warnings) = shapes_in(
        "inherited-foreign.hwp",
        vec!["xmlns:x=\"urn:example:vendor\"".to_string()],
        vec![note_pr(
            "x:footNotePr",
            r#"<x:autoNumFormat type="ROMAN_SMALL" userChar="" prefixChar="(" suffixChar=")" supscript="1"/>"#,
            "",
        )],
    );
    let (default, _, _) = shapes("inherited-foreign-default.hwp", Vec::new());
    assert_eq!(foot, default, "a foreign binding keeps the default shape");
    assert!(
        !warnings.iter().any(|w| w.contains("NotePr")),
        "a foreign element is no note setting: {warnings:?}"
    );
}

#[test]
fn a_foreign_qualified_attribute_never_stands_in_for_an_owpml_one() {
    // #206 review: `f:type` of another namespace neither overwrites the real `type` nor
    // supplies one that is missing.
    let format = |attrs: &str| {
        note_pr(
            "hp:footNotePr",
            &format!(
                r#"<hp:autoNumFormat xmlns:f="urn:example:vendor" {attrs} userChar="" prefixChar="(" suffixChar=")" supscript="1"/>"#
            ),
            "",
        )
    };
    let (both, _, warnings) = shapes(
        "foreign-attr-both.hwp",
        vec![format(r#"type="ROMAN_SMALL" f:type="DIGIT""#)],
    );
    assert_eq!(both[..10], ROMAN, "f:type does not overwrite type");
    assert!(
        !warnings.iter().any(|w| w.contains("NotePr")),
        "{warnings:?}"
    );
    let (alone, _, _) = shapes(
        "foreign-attr-alone.hwp",
        vec![format(r#"f:type="ROMAN_SMALL""#)],
    );
    assert_eq!(alone[0], 0, "f:type alone supplies no number shape");
}

#[test]
fn a_boolean_default_takes_only_its_lexical_forms() {
    // #206 review: beneathText is xs:boolean, so "00" is no form of 0 and is reported.
    let (_, _, warnings) = shapes(
        "boolean-forms.hwp",
        vec![note_pr(
            "hp:footNotePr",
            "",
            r#"<hp:placement place="EACH_COLUMN" beneathText="00"/>"#,
        )],
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("footNotePr") && w.contains("placement")),
        "a non-boolean form is reported: {warnings:?}"
    );
}

/// The SectionDef the HWPX reader builds for one `section.xml`.
fn read_section_def(xml: &str) -> hwp_model::SectionDef {
    let (section, _) = hwpx::read::section::parse_section(xml).expect("section parses");
    section.paragraphs[0]
        .controls
        .iter()
        .find_map(|c| match c {
            hwp_model::Control::SectionDef(def) => Some(def.clone()),
            _ => None,
        })
        .expect("a section definition")
}

fn section_xml(root_x: &str, secpr_x: Option<&str>) -> String {
    let secpr_decl = secpr_x.map_or(String::new(), |uri| format!(" xmlns:x=\"{uri}\""));
    format!(
        concat!(
            r#"<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" "#,
            r#"xmlns:hp="{p}" xmlns:x="{root_x}"><hp:p id="0" paraPrIDRef="0" styleIDRef="0">"#,
            r#"<hp:run charPrIDRef="0"><hp:secPr{secpr_decl}><x:footNotePr>"#,
            r#"<x:autoNumFormat type="ROMAN_SMALL" userChar="" prefixChar="(" suffixChar=")" supscript="1"/>"#,
            r#"</x:footNotePr></hp:secPr></hp:run></hp:p></hs:sec>"#
        ),
        p = PARAGRAPH_NS,
        root_x = root_x,
        secpr_decl = secpr_decl,
    )
}

/// Writes one section per definition (their captured children and scopes) and returns each
/// reread footnote shape with the write warnings.
fn footnote_shapes(name: &str, defs: &[hwp_model::SectionDef]) -> (Vec<Vec<u8>>, Vec<String>) {
    let mut doc = hwp_convert::from_markdown("note scopes");
    let template = doc.sections[0].clone();
    doc.sections.clear();
    for source in defs {
        let mut section = template.clone();
        for control in &mut section.paragraphs[0].controls {
            if let hwp_model::Control::SectionDef(def) = control {
                def.secpr_raw_children = source.secpr_raw_children.clone();
                def.secpr_xmlns = source.secpr_xmlns.clone();
            }
        }
        doc.sections.push(section);
    }
    let out = temp_path::TempPath::new("hwp5-note-shape-tests", name);
    let warnings = hwp5::write_document(&doc, &out, &hwp5::WriteOptions::default()).unwrap();
    let reread = hwp5::read_document(&out).unwrap().document;
    let shapes = reread
        .sections
        .iter()
        .map(|section| {
            section.paragraphs[0]
                .controls
                .iter()
                .find_map(|c| match c {
                    hwp_model::Control::SectionDef(def) => def.footnote_shape_raw.clone(),
                    _ => None,
                })
                .expect("footnote shape")
        })
        .collect();
    (shapes, warnings)
}

#[test]
fn each_section_resolves_a_prefix_with_its_own_binding() {
    // #206 review: two sections bind `x` to different URIs. Each note resolves against its
    // own section, never a document-wide merge.
    let owpml = read_section_def(&section_xml(PARAGRAPH_NS, None));
    let foreign = read_section_def(&section_xml("urn:example:vendor", None));
    let (default, _, _) = shapes("scopes-default.hwp", Vec::new());
    for (order, defs) in [
        ("owpml-first", [owpml.clone(), foreign.clone()]),
        ("foreign-first", [foreign.clone(), owpml.clone()]),
    ] {
        let (shapes, warnings) = footnote_shapes(&format!("scopes-{order}.hwp"), &defs);
        for (shape, def) in shapes.iter().zip(&defs) {
            let expected: &[u8] = if def == &owpml {
                &ROMAN
            } else {
                &default[..10]
            };
            assert_eq!(
                &shape[..10],
                expected,
                "{order}: each section uses its own x"
            );
        }
        assert!(
            !warnings.iter().any(|w| w.contains("NotePr")),
            "{order}: {warnings:?}"
        );
    }
}

#[test]
fn a_secpr_declaration_overrides_the_section_root() {
    // #206 review: a binding declared on secPr itself is in scope for its captured children
    // and overrides the section root's binding of the same prefix.
    let def = read_section_def(&section_xml("urn:example:vendor", Some(PARAGRAPH_NS)));
    let (shapes, warnings) = footnote_shapes("secpr-local.hwp", &[def]);
    assert_eq!(shapes[0][..10], ROMAN, "the secPr binding wins");
    assert!(
        !warnings.iter().any(|w| w.contains("NotePr")),
        "{warnings:?}"
    );
}

#[test]
fn a_note_element_in_no_namespace_keeps_the_default_with_its_own_reason() {
    // #206 review: an unprefixed element with no default namespace is not OWPML. It keeps
    // the default and is reported as such, not as an unbound prefix.
    let (foot, _, warnings) = shapes(
        "no-namespace.hwp",
        vec![
            r#"<footNotePr><autoNumFormat type="ROMAN_SMALL" userChar="" prefixChar="(" suffixChar=")" supscript="1"/></footNotePr>"#
                .to_string(),
        ],
    );
    let (default, _, _) = shapes("no-namespace-default.hwp", Vec::new());
    assert_eq!(
        foot, default,
        "a no-namespace element keeps the default shape"
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("footNotePr(no namespace)")),
        "reported with its own reason: {warnings:?}"
    );
}

#[test]
fn an_older_ir_without_secpr_bindings_falls_back_to_the_section_root_aliases() {
    // #206 review: JSON IR exported before `secpr_xmlns` existed has no per-section scope.
    // Its section-root alias, kept in `Document::hwpx_section_xmlns`, still resolves.
    let mut doc = hwp_convert::from_markdown("older IR");
    for control in &mut doc.sections[0].paragraphs[0].controls {
        if let hwp_model::Control::SectionDef(def) = control {
            def.secpr_raw_children = vec![note_pr(
                "x:footNotePr",
                r#"<x:autoNumFormat type="ROMAN_SMALL" userChar="" prefixChar="(" suffixChar=")" supscript="1"/>"#,
                "",
            )];
        }
    }
    doc.hwpx_section_xmlns = vec![format!("xmlns:x=\"{PARAGRAPH_NS}\"")];
    let json = serde_json::to_string(&doc).unwrap();
    assert!(
        !json.contains("secpr_xmlns"),
        "the older IR carries no secpr_xmlns"
    );
    let doc: hwp_model::Document = serde_json::from_str(&json).unwrap();
    let out = temp_path::TempPath::new("hwp5-note-shape-tests", "older-ir.hwp");
    let warnings = hwp5::write_document(&doc, &out, &hwp5::WriteOptions::default()).unwrap();
    let reread = hwp5::read_document(&out).unwrap().document;
    let foot = reread.sections[0].paragraphs[0]
        .controls
        .iter()
        .find_map(|c| match c {
            hwp_model::Control::SectionDef(def) => def.footnote_shape_raw.clone(),
            _ => None,
        })
        .expect("footnote shape");
    assert_eq!(foot[..10], ROMAN, "the root alias of an older IR maps");
    assert!(
        !warnings.iter().any(|w| w.contains("NotePr")),
        "{warnings:?}"
    );
}

#[test]
fn an_alias_declared_on_the_run_is_in_scope_at_secpr() {
    // #206 review: secPr sits in hp:p and hp:run, so their declarations are in scope too.
    let xml = section_xml("urn:example:vendor", None).replace(
        r#"<hp:run charPrIDRef="0">"#,
        &format!(r#"<hp:run charPrIDRef="0" xmlns:x="{PARAGRAPH_NS}">"#),
    );
    let def = read_section_def(&xml);
    let (shapes, warnings) = footnote_shapes("run-alias.hwp", &[def]);
    assert_eq!(
        shapes[0][..10],
        ROMAN,
        "the run's binding wins over the root's"
    );
    assert!(
        !warnings.iter().any(|w| w.contains("NotePr")),
        "{warnings:?}"
    );
}
