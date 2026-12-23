use hwp_convert::bib::{
    BibliographyError, BibliographyFormat, BibliographyOptions, CitationStyle, KoreanReferenceRule,
    parse_bibliography, render_references, resolve_citations,
};
use hwp_convert::from_markdown::{MarkdownImportOptions, from_markdown_report_with_math};

fn sample_entries() -> std::collections::BTreeMap<String, hwp_convert::bib::BibliographyEntry> {
    parse_bibliography(
        r#"@article{ko,
  author={홍길동}, title={한국어 제목}, title_en={Korean Title}, shorttitle={K. Title},
  journal={한국 저널}, container_en={Korean Journal}, language={ko}, year={2024},
  author_roman={Hong Gil-dong}, author_en={Hong Gil-dong}
}
@article{en,
  author={Adams, Amy and Baker, Bob}, title={English Article}, journal={Journal}, year={2023}, doi={10.1234/en}
}
@article{ja,
  author={佐藤}, title={日本語題名}, title_en={Japanese Title}, language={ja}, year={2022}
}
"#,
        BibliographyFormat::BibTeX,
    )
    .unwrap()
}

#[test]
fn both_citation_families_render_all_five_korean_forms() {
    let entries = sample_entries();
    assert_eq!(entries["ko"].title_short.as_deref(), Some("K. Title"));
    assert_eq!(entries["ko"].title_en.as_deref(), Some("Korean Title"));

    for style in [CitationStyle::Numeric, CitationStyle::AuthorYear] {
        for (rule, numeric_korean, author_year_korean) in [
            (
                KoreanReferenceRule::TranslationNextLine,
                "[1] 홍길동. 2024. 한국어 제목\nKorean Title. 한국 저널 (in Korean)",
                "홍길동. 2024. 한국어 제목\nKorean Title. 한국 저널",
            ),
            (
                KoreanReferenceRule::KoreanAndEnglish,
                "[1] 홍길동. 2024. 한국어 제목 / Korean Title. 한국 저널 (in Korean)",
                "홍길동. 2024. 한국어 제목 / Korean Title. 한국 저널",
            ),
            (
                KoreanReferenceRule::EnglishThenKorean,
                "[1] 홍길동. 2024. Korean Title (한국어 제목). 한국 저널 (in Korean)",
                "홍길동. 2024. Korean Title (한국어 제목). 한국 저널",
            ),
            (
                KoreanReferenceRule::RomanizedAuthor,
                "[1] Hong Gil-dong [홍길동]. 2024. 한국어 제목. 한국 저널 (in Korean)",
                "Hong Gil-dong [홍길동]. 2024. 한국어 제목. 한국 저널",
            ),
            (
                KoreanReferenceRule::TranslatedAtEnd,
                "[1] Gil-dong, H. 2024. Korean Title. Korean Journal (in Korean)",
                "Gil-dong, H. 2024. Korean Title. Korean Journal",
            ),
        ] {
            let options = BibliographyOptions {
                style,
                korean_rule: rule,
                ..BibliographyOptions::default()
            };
            let references = render_references(&entries, &["ko".into()], &options).unwrap();
            let expected_korean = match style {
                CitationStyle::Numeric => numeric_korean,
                CitationStyle::AuthorYear => author_year_korean,
            };
            assert_eq!(references[0].text, expected_korean, "{style:?}/{rule:?}");
            assert!(!references[0].text.contains("K. Title"));

            let mixed = render_references(&entries, &["ko".into(), "en".into()], &options).unwrap();
            let translated_at_end = rule == KoreanReferenceRule::TranslatedAtEnd;
            let expected_mixed = match (style, translated_at_end) {
                (CitationStyle::Numeric, false) => vec![
                    numeric_korean,
                    "[2] Adams, A., Baker, B. 2023. English Article. Journal",
                ],
                (CitationStyle::Numeric, true) => vec![
                    "[2] Adams, A., Baker, B. 2023. English Article. Journal",
                    "[1] Gil-dong, H. 2024. Korean Title. Korean Journal (in Korean)",
                ],
                (CitationStyle::AuthorYear, false) => vec![
                    author_year_korean,
                    "Adams, A., Baker, B. 2023. English Article. Journal",
                ],
                (CitationStyle::AuthorYear, true) => vec![
                    "Adams, A., Baker, B. 2023. English Article. Journal",
                    "Gil-dong, H. 2024. Korean Title. Korean Journal",
                ],
            };
            assert_eq!(
                mixed
                    .iter()
                    .map(|reference| reference.text.as_str())
                    .collect::<Vec<_>>(),
                expected_mixed,
                "{style:?}/{rule:?} mixed references"
            );
            assert!(
                !mixed
                    .iter()
                    .any(|reference| reference.text.contains("K. Title"))
            );
        }
    }
}

#[test]
fn korean_first_orders_language_buckets_and_numeric_labels_follow_first_citations() {
    let entries = sample_entries();
    let options = BibliographyOptions {
        korean_rule: KoreanReferenceRule::TranslatedAtEnd,
        ..BibliographyOptions::default()
    };
    let resolved = resolve_citations("[@ko] then [@en] and [@ja]", &entries, &options, 0).unwrap();
    let references = render_references(&entries, &resolved.used_keys, &options).unwrap();

    assert_eq!(
        references
            .iter()
            .map(|reference| (reference.key.as_str(), reference.number))
            .collect::<Vec<_>>(),
        [("en", Some(2)), ("ja", Some(3)), ("ko", Some(1))]
    );
    assert!(
        resolved.markdown.contains("\\[1\\]"),
        "{}",
        resolved.markdown
    );
    assert!(resolved.markdown.contains("\\[2\\]"));
    assert!(resolved.markdown.contains("\\[3\\]"));

    let author_year = BibliographyOptions {
        style: CitationStyle::AuthorYear,
        korean_first: true,
        ..BibliographyOptions::default()
    };
    let references = render_references(
        &entries,
        &["en".into(), "ja".into(), "ko".into()],
        &author_year,
    )
    .unwrap();
    assert_eq!(
        references
            .iter()
            .map(|reference| reference.key.as_str())
            .collect::<Vec<_>>(),
        ["ko", "ja", "en"]
    );
}

#[test]
fn english_only_uses_translated_fields_without_the_korean_suffix() {
    let entries = sample_entries();
    let options = BibliographyOptions {
        english_only: true,
        ..BibliographyOptions::default()
    };
    let references = render_references(&entries, &["ko".into()], &options).unwrap();
    assert!(references[0].text.contains("Korean Title"));
    assert!(references[0].text.contains("Korean Journal"));
    assert!(references[0].text.contains("Gil-dong, H."));
    assert!(!references[0].text.contains("(in Korean)"));
}

#[test]
fn et_al_cutoff_and_doi_output_follow_options() {
    let entries = sample_entries();
    let options = BibliographyOptions {
        et_al_after: 1,
        doi: true,
        ..BibliographyOptions::default()
    };
    let references = render_references(&entries, &["en".into()], &options).unwrap();
    assert!(
        references[0].text.contains("et al."),
        "{}",
        references[0].text
    );
    assert!(
        references[0].text.contains("https://doi.org/10.1234/en"),
        "{}",
        references[0].text
    );

    let author_year_options = BibliographyOptions {
        style: CitationStyle::AuthorYear,
        et_al_after: 1,
        ..BibliographyOptions::default()
    };
    for source in ["[@en]", "@en"] {
        let citation = resolve_citations(source, &entries, &author_year_options, 0).unwrap();
        assert!(
            citation.markdown.contains(r"et al\."),
            "{}",
            citation.markdown
        );
        assert!(
            !citation.markdown.contains("Baker"),
            "{}",
            citation.markdown
        );
    }
}

#[test]
fn english_only_uses_sidecar_authors_when_the_korean_author_list_is_empty() {
    let json = serde_json::json!([{
        "id": "sidecar-only",
        "type": "article-journal",
        "title": "한국어 제목",
        "title_en": "English title",
        "language": "ko",
        "author_en": [{"literal": "English Institute"}],
        "issued": {"date-parts": [[2024]]}
    }])
    .to_string();
    let entries = parse_bibliography(&json, BibliographyFormat::CslJson).unwrap();
    let options = BibliographyOptions {
        english_only: true,
        ..BibliographyOptions::default()
    };
    let resolved = resolve_citations("Earlier @sidecar-only.", &entries, &options, 0).unwrap();

    assert!(
        resolved.markdown.contains("English Institute"),
        "sidecar-only author should be used in English-only narrative citations: {}",
        resolved.markdown
    );
    assert!(!resolved.markdown.contains("English title"));
}

#[test]
fn translated_at_end_uses_author_en_in_numeric_narrative_citations() {
    let entries = sample_entries();
    let options = BibliographyOptions {
        korean_rule: KoreanReferenceRule::TranslatedAtEnd,
        ..BibliographyOptions::default()
    };
    let resolved = resolve_citations("Prior work by @ko.", &entries, &options, 0).unwrap();

    assert!(
        resolved.markdown.contains("Gil\\-dong"),
        "translated narrative citation should use author_en: {}",
        resolved.markdown
    );
    assert!(
        !resolved.markdown.contains("홍길동"),
        "{}",
        resolved.markdown
    );
}

#[test]
fn translated_at_end_uses_sidecar_only_author_in_numeric_narrative_citations() {
    let json = serde_json::json!([{
        "id": "sidecar-only",
        "type": "article-journal",
        "title": "한국어 제목",
        "title_en": "English title",
        "language": "ko",
        "author_en": [{"literal": "English Institute"}],
        "issued": {"date-parts": [[2024]]}
    }])
    .to_string();
    let entries = parse_bibliography(&json, BibliographyFormat::CslJson).unwrap();
    let options = BibliographyOptions {
        korean_rule: KoreanReferenceRule::TranslatedAtEnd,
        ..BibliographyOptions::default()
    };
    let resolved = resolve_citations("Earlier @sidecar-only.", &entries, &options, 0).unwrap();

    assert!(
        resolved.markdown.contains("English Institute"),
        "translated narrative citation should use its sidecar-only author: {}",
        resolved.markdown
    );
    assert!(
        !resolved.markdown.contains("한국어 제목"),
        "{}",
        resolved.markdown
    );
}

#[test]
fn english_only_keeps_literal_author_en_names_containing_and_as_one_name() {
    let json = serde_json::json!([{
        "id": "institution",
        "type": "article-journal",
        "title": "한국어 제목",
        "title_en": "English title",
        "language": "ko",
        "author": [{"literal": "홍길동"}],
        "author_en": [{"literal": "Research and Development"}],
        "issued": {"date-parts": [[2024]]}
    }])
    .to_string();
    let entries = parse_bibliography(&json, BibliographyFormat::CslJson).unwrap();
    assert_eq!(entries["institution"].author_en.len(), 1);
    assert_eq!(
        entries["institution"].author_en[0].name,
        "Research and Development"
    );
    let options = BibliographyOptions {
        english_only: true,
        ..BibliographyOptions::default()
    };
    let resolved = resolve_citations("Earlier @institution.", &entries, &options, 0).unwrap();
    let references = render_references(&entries, &resolved.used_keys, &options).unwrap();

    assert!(
        resolved.markdown.contains("Research and Development"),
        "citation should retain the literal organization name: {}",
        resolved.markdown
    );
    assert!(
        references[0].text.contains("Research and Development"),
        "reference should retain the literal organization name: {}",
        references[0].text
    );
}

#[test]
fn multiline_citation_groups_remain_one_group_across_soft_and_hard_breaks() {
    let entries = parse_bibliography(
        "@misc{a, title={First}, year={2024}}\n@misc{b, title={Second}, year={2024}}",
        BibliographyFormat::BibTeX,
    )
    .unwrap();
    let options = BibliographyOptions::default();
    let cases = ["[@a;\n@b]", "[@a;  \n@b]", "[@a;\\\n@b]"];
    let results = cases
        .iter()
        .map(|source| {
            resolve_citations(source, &entries, &options, 0)
                .map(|resolved| (resolved.markdown, resolved.used_keys))
        })
        .collect::<Result<Vec<_>, _>>()
        .unwrap();

    for (source, (markdown, used_keys)) in cases.iter().zip(results) {
        assert_eq!(
            markdown, "\\[1\\, 2\\]",
            "citation group split across {source:?}"
        );
        assert_eq!(used_keys, ["a", "b"]);
    }
}

fn assert_unsupported_bracketed_citation(
    source: &str,
    source_line_offset: usize,
    expected_key: &str,
    expected_line: usize,
) {
    let error = resolve_citations(
        source,
        &sample_entries(),
        &BibliographyOptions::default(),
        source_line_offset,
    )
    .expect_err("unsupported bracketed citation must not fall back to narrative replacement");

    assert!(
        matches!(
            &error,
            BibliographyError::UnsupportedCitationForm { key, line }
                if key == expected_key && *line == expected_line
        ),
        "expected unsupported key `{expected_key}` at line {expected_line}, got {error}"
    );
    let message = error.to_string();
    assert!(
        message.contains(&format!("`{expected_key}` at source line {expected_line}")),
        "error message omits the key or line: {message}"
    );
}

#[test]
fn bracketed_citation_affixes_and_locators_match_pandoc_golden_output() {
    // Goldens match Pandoc 3.13 --citeproc with equivalent numeric and author-date CSL layouts.
    let entries = parse_bibliography(
        "@article{alpha, author={Adams, Amy}, title={Alpha}, journal={Journal}, year={2020}}\n\
         @article{beta, author={Lee, Bo}, title={Beta}, journal={Journal}, year={2021}}",
        BibliographyFormat::BibTeX,
    )
    .unwrap();
    let source = "See [see @alpha, p. 4, emphasis added; compare @beta, pp. 5-7].";

    for (style, expected) in [
        (
            CitationStyle::Numeric,
            "See \\[see 1\\, p\\. 4\\, emphasis added\\, compare 2\\, pp\\. 5–7\\].",
        ),
        (
            CitationStyle::AuthorYear,
            "See \\(see Adams\\, 2020\\, p\\. 4\\, emphasis added\\; compare Lee\\, 2021\\, pp\\. 5–7\\).",
        ),
    ] {
        let options = BibliographyOptions {
            style,
            ..BibliographyOptions::default()
        };
        let resolved = resolve_citations(source, &entries, &options, 0);
        assert!(
            matches!(&resolved, Ok(resolved) if resolved.used_keys == ["alpha", "beta"] && resolved.markdown == expected),
            "Pandoc golden mismatch for {style:?}: {resolved:?}"
        );
    }
}

#[test]
fn suppressed_author_locators_match_pandoc_golden_output_in_both_styles() {
    // Goldens match Pandoc 3.13 --citeproc with equivalent numeric and author-date CSL layouts.
    let entries = parse_bibliography(
        "@article{alpha, author={Adams, Amy}, title={Alpha}, journal={Journal}, year={2020}}",
        BibliographyFormat::BibTeX,
    )
    .unwrap();

    for (style, expected) in [
        (CitationStyle::Numeric, "\\[1\\, chap\\. 2\\]."),
        (CitationStyle::AuthorYear, "\\(2020\\, chap\\. 2\\)."),
    ] {
        let options = BibliographyOptions {
            style,
            ..BibliographyOptions::default()
        };
        let resolved = resolve_citations("[-@alpha, chap. 2].", &entries, &options, 0);
        assert!(
            matches!(&resolved, Ok(resolved) if resolved.used_keys == ["alpha"] && resolved.markdown == expected),
            "Pandoc golden mismatch for {style:?}: {resolved:?}"
        );
    }
}

#[test]
fn suppressed_author_does_not_create_year_suffixes_for_distinct_authors() {
    let entries = parse_bibliography(
        concat!(
            "@article{alpha, author={Adams, Amy}, title={Alpha}, journal={Journal}, year={2020}}\n",
            "@article{beta, author={Brown, Bea}, title={Beta}, journal={Journal}, year={2020}}\n",
            "@article{gam, author={Clark, Cam}, title={Gamma}, journal={Journal}, year={2021}}"
        ),
        BibliographyFormat::BibTeX,
    )
    .unwrap();
    let options = BibliographyOptions {
        style: CitationStyle::AuthorYear,
        ..BibliographyOptions::default()
    };

    for source in [
        "[-@alpha] and [-@beta].",
        "Adams [-@alpha; -@beta].",
        "[-@alpha] and [@gam] and [-@beta].",
    ] {
        let resolved = resolve_citations(source, &entries, &options, 0).unwrap();

        assert!(
            !resolved.markdown.contains("2020a") && !resolved.markdown.contains("2020b"),
            "false year suffix in citation body for {source:?}: {}",
            resolved.markdown
        );
        assert!(
            resolved.references.iter().all(|reference| {
                !reference.text.contains("2020a") && !reference.text.contains("2020b")
            }),
            "false year suffix in references for {source:?}: {:?}",
            resolved.references
        );
    }
}

#[test]
fn suppressed_author_does_not_suffix_distinct_author_references() {
    let entries = parse_bibliography(
        concat!(
            "@article{alpha, author={Adams, Amy}, title={Alpha}, journal={Journal}, year={2020}}\n",
            "@article{beta, author={Brown, Bea}, title={Beta}, journal={Journal}, year={2020}}"
        ),
        BibliographyFormat::BibTeX,
    )
    .unwrap();
    let options = BibliographyOptions {
        style: CitationStyle::AuthorYear,
        ..BibliographyOptions::default()
    };

    let resolved = resolve_citations("[-@alpha] and [-@beta].", &entries, &options, 0).unwrap();

    assert!(
        resolved.references.iter().all(|reference| {
            !reference.text.contains("2020a") && !reference.text.contains("2020b")
        }),
        "false year suffix in references: {:?}",
        resolved.references
    );
}

#[test]
fn suppressed_author_keeps_suffixes_for_same_author_year_works() {
    let entries = parse_bibliography(
        concat!(
            "@article{alpha, author={Adams, Amy}, title={Alpha}, journal={Journal}, year={2020}}\n",
            "@article{alpha2, author={Adams, Amy}, title={Alpha Two}, journal={Journal}, year={2020}}"
        ),
        BibliographyFormat::BibTeX,
    )
    .unwrap();
    let options = BibliographyOptions {
        style: CitationStyle::AuthorYear,
        ..BibliographyOptions::default()
    };

    let resolved = resolve_citations(
        "[-@alpha] [-@alpha2] [@alpha, p. 3] @alpha2.",
        &entries,
        &options,
        0,
    )
    .unwrap();

    assert!(
        resolved.markdown.contains("2020a") && resolved.markdown.contains("2020b"),
        "genuine year suffixes are missing from citation body: {}",
        resolved.markdown
    );
    assert!(
        resolved.markdown.contains("p\\. 3"),
        "{}",
        resolved.markdown
    );
    assert!(resolved.references[0].text.contains("2020a"));
    assert!(resolved.references[1].text.contains("2020b"));
}

#[test]
fn suppressed_author_without_a_date_uses_a_nonempty_label() {
    let entries = parse_bibliography(
        "@article{undated, author={Adams, Amy}, title={Undated}, journal={Journal}}",
        BibliographyFormat::BibTeX,
    )
    .unwrap();
    let options = BibliographyOptions {
        style: CitationStyle::AuthorYear,
        ..BibliographyOptions::default()
    };

    let resolved = resolve_citations("[-@undated]", &entries, &options, 0).unwrap();

    assert_eq!(resolved.markdown, "\\(n\\.d\\.\\)");
}

#[test]
fn page_locator_lists_keep_the_plural_label_and_leave_suffix_text() {
    let entries = parse_bibliography(
        "@article{alpha, author={Adams, Amy}, title={Alpha}, journal={Journal}, year={2020}}",
        BibliographyFormat::BibTeX,
    )
    .unwrap();

    for (style, expected_locator) in [
        (CitationStyle::Numeric, "pp\\. 4\\, 7"),
        (CitationStyle::AuthorYear, "pp\\. 4\\, 7"),
    ] {
        let options = BibliographyOptions {
            style,
            ..BibliographyOptions::default()
        };
        let resolved = resolve_citations(
            "[@alpha, pp. 4, 7, emphasis added] and [@alpha, pp. iv, 6-8].",
            &entries,
            &options,
            0,
        )
        .unwrap();

        assert!(
            resolved.markdown.contains(expected_locator),
            "plural page list lost its label for {style:?}: {}",
            resolved.markdown
        );
        assert!(
            resolved.markdown.contains("emphasis added"),
            "suffix after page list was consumed for {style:?}: {}",
            resolved.markdown
        );
        assert!(
            resolved.markdown.contains("pp\\. iv"),
            "roman page list lost its plural label for {style:?}: {}",
            resolved.markdown
        );
    }
}

#[test]
fn citation_suffix_keeps_space_before_opening_parenthesis() {
    let entries = sample_entries();
    let options = BibliographyOptions {
        style: CitationStyle::AuthorYear,
        ..BibliographyOptions::default()
    };

    let resolved = resolve_citations("[@en (emphasis added)]", &entries, &options, 0).unwrap();

    assert!(
        resolved.markdown.contains("2023 \\(emphasis added\\)"),
        "space before parenthesized suffix was lost: {}",
        resolved.markdown
    );
}

#[derive(Clone, Copy, Debug)]
enum CitationFormCase {
    Bracketed,
    Narrative,
    SuppressedAuthor,
    TwoItemGroup,
}

#[derive(Clone, Copy, Debug)]
struct LocatorCase {
    name: &'static str,
    label: &'static str,
    value: &'static str,
    rendered_value: &'static str,
}

#[test]
fn narrowed_citation_matrix_preserves_locator_labels_and_suffixes() {
    // The citation frames and locator punctuation match Pandoc 3.13 with equivalent CSL layouts.
    let entries = parse_bibliography(
        concat!(
            "@article{alpha, author={Adams, Amy}, title={Alpha}, journal={Journal}, year={2020}}\n",
            "@article{beta, author={Brown, Bea}, title={Beta}, journal={Journal}, year={2021}}"
        ),
        BibliographyFormat::BibTeX,
    )
    .unwrap();
    let locators = [
        LocatorCase {
            name: "single",
            label: "p.",
            value: "4",
            rendered_value: "4",
        },
        LocatorCase {
            name: "range",
            label: "pp.",
            value: "4-6",
            rendered_value: "4–6",
        },
        LocatorCase {
            name: "list",
            label: "pp.",
            value: "4, 6",
            rendered_value: "4, 6",
        },
        LocatorCase {
            name: "roman",
            label: "pp.",
            value: "iv-vi",
            rendered_value: "iv–vi",
        },
        LocatorCase {
            name: "passim",
            label: "pp.",
            value: "4 passim",
            rendered_value: "4 passim",
        },
        LocatorCase {
            name: "range passim",
            label: "pp.",
            value: "4-6 passim",
            rendered_value: "4–6 passim",
        },
        LocatorCase {
            name: "list passim",
            label: "pp.",
            value: "4, 6 passim",
            rendered_value: "4, 6 passim",
        },
        LocatorCase {
            name: "chapter",
            label: "chap.",
            value: "2",
            rendered_value: "2",
        },
    ];
    let suffixes = [
        ("none", "", ""),
        ("comma", ", note", ", note"),
        ("own p. locator", " and p. 9", " and p. 9"),
        ("own pp. locator", " and pp. 9-12", " and pp. 9-12"),
        ("parenthetical", " (note)", " (note)"),
    ];
    let forms = [
        CitationFormCase::Bracketed,
        CitationFormCase::Narrative,
        CitationFormCase::SuppressedAuthor,
        CitationFormCase::TwoItemGroup,
    ];

    for style in [CitationStyle::Numeric, CitationStyle::AuthorYear] {
        let options = BibliographyOptions {
            style,
            ..BibliographyOptions::default()
        };
        for form in forms {
            for locator in locators {
                for (suffix_name, suffix, rendered_suffix) in suffixes {
                    let source = match form {
                        CitationFormCase::Bracketed => {
                            format!("[@alpha, {} {}{}]", locator.label, locator.value, suffix)
                        }
                        CitationFormCase::Narrative => {
                            format!("@alpha [{} {}{}]", locator.label, locator.value, suffix)
                        }
                        CitationFormCase::SuppressedAuthor => {
                            format!("[-@alpha, {} {}{}]", locator.label, locator.value, suffix)
                        }
                        CitationFormCase::TwoItemGroup => format!(
                            "[@alpha, {} {}{}; @beta]",
                            locator.label, locator.value, suffix
                        ),
                    };
                    let suffix_is_inside_narrative_locator =
                        matches!(form, CitationFormCase::Narrative) && !suffix.is_empty();
                    let resolved = resolve_citations(&source, &entries, &options, 0);

                    if suffix_is_inside_narrative_locator {
                        assert!(
                            matches!(
                                &resolved,
                                Err(BibliographyError::UnsupportedCitationForm { key, line })
                                    if key == "alpha" && *line == 1
                            ),
                            "narrative locator must refuse its {suffix_name} suffix for {} {} in {style:?}: {source:?}: {resolved:?}",
                            locator.name,
                            locator.label
                        );
                        continue;
                    }

                    let citation_item = match form {
                        CitationFormCase::Bracketed | CitationFormCase::TwoItemGroup => match style
                        {
                            CitationStyle::Numeric => {
                                format!(
                                    "1, {} {}{}",
                                    locator.label, locator.rendered_value, rendered_suffix
                                )
                            }
                            CitationStyle::AuthorYear => {
                                format!(
                                    "Adams, 2020, {} {}{}",
                                    locator.label, locator.rendered_value, rendered_suffix
                                )
                            }
                        },
                        CitationFormCase::SuppressedAuthor => match style {
                            CitationStyle::Numeric => {
                                format!(
                                    "1, {} {}{}",
                                    locator.label, locator.rendered_value, rendered_suffix
                                )
                            }
                            CitationStyle::AuthorYear => {
                                format!(
                                    "2020, {} {}{}",
                                    locator.label, locator.rendered_value, rendered_suffix
                                )
                            }
                        },
                        CitationFormCase::Narrative => match style {
                            CitationStyle::Numeric => {
                                format!("Adams [1, {} {}]", locator.label, locator.rendered_value)
                            }
                            CitationStyle::AuthorYear => format!(
                                "Adams (2020, {} {})",
                                locator.label, locator.rendered_value
                            ),
                        },
                    };
                    let citation_item = if matches!(form, CitationFormCase::TwoItemGroup) {
                        match style {
                            CitationStyle::Numeric => format!("{citation_item}, 2"),
                            CitationStyle::AuthorYear => {
                                format!("{citation_item}; Brown, 2021")
                            }
                        }
                    } else {
                        citation_item
                    };
                    let expected = match form {
                        CitationFormCase::Narrative => citation_item,
                        _ => match style {
                            CitationStyle::Numeric => format!("[{citation_item}]"),
                            CitationStyle::AuthorYear => format!("({citation_item})"),
                        },
                    };
                    let resolved = resolved.unwrap_or_else(|error| {
                        panic!(
                            "narrowed form {form:?}, {} locator, {suffix_name} suffix failed for {style:?}: {source:?}: {error}",
                            locator.name
                        )
                    });
                    let expected = escape_expected_citation(&expected);
                    assert_eq!(
                        resolved.markdown, expected,
                        "wrong citation text for {form:?}, {} locator, {suffix_name} suffix in {style:?}: {source:?}",
                        locator.name
                    );
                    assert_eq!(
                        resolved.used_keys,
                        if matches!(form, CitationFormCase::TwoItemGroup) {
                            vec!["alpha", "beta"]
                        } else {
                            vec!["alpha"]
                        }
                    );
                    assert_eq!(
                        resolved.markdown.matches("\\(").count(),
                        resolved.markdown.matches("\\)").count(),
                        "unbalanced parentheses for {form:?}, {} locator, {suffix_name} suffix in {style:?}",
                        locator.name
                    );
                    assert_eq!(
                        resolved.markdown.matches("\\[").count(),
                        resolved.markdown.matches("\\]").count(),
                        "unbalanced brackets for {form:?}, {} locator, {suffix_name} suffix in {style:?}",
                        locator.name
                    );
                }
            }
        }
    }
}

fn escape_expected_citation(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        if character.is_ascii_punctuation() {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

#[test]
fn nested_bracket_suffix_with_defined_key_is_refused() {
    assert_unsupported_bracketed_citation("[@en [note] and @ja]", 0, "en", 1);
}

#[test]
fn nested_bracket_suffix_with_undefined_key_is_refused() {
    assert_unsupported_bracketed_citation("[@en [note] and @missing]", 0, "en", 1);
}

#[test]
fn paper_references_inside_citation_affixes_are_refused() {
    assert_unsupported_bracketed_citation("[@en, see @fig:chart]", 0, "en", 1);
    assert_unsupported_bracketed_citation("[see @sec:method and @en]", 0, "en", 1);
}

#[test]
fn semicolon_segments_without_a_citation_key_are_refused() {
    assert_unsupported_bracketed_citation("[see foo; @en]", 0, "en", 1);
}

#[test]
fn citation_groups_with_a_second_keyless_semicolon_segment_are_refused() {
    assert_unsupported_bracketed_citation("[@en; see chapter; @ja]", 0, "en", 1);
}

#[test]
fn malformed_and_non_locator_narrative_brackets_follow_the_narrowed_scope() {
    let entries = sample_entries();
    for source in [
        "[@en, p.]",
        "@en [p. 4 (table 2)]",
        "@en [p. 4, note]",
        "@en [p. 4, including table 2]",
        "@en [pp. 4-6 emphasis added]",
    ] {
        let error = resolve_citations(source, &entries, &BibliographyOptions::default(), 0)
            .expect_err("malformed locator values and narrative locator suffixes must refuse");
        assert!(
            matches!(
                &error,
                BibliographyError::UnsupportedCitationForm { key, line }
                    if key == "en" && *line == 1
            ),
            "expected a key-and-line refusal for {source:?}, got {error}"
        );
    }

    for source in ["@en [and others]", "@en [page 4]"] {
        let resolved =
            resolve_citations(source, &entries, &BibliographyOptions::default(), 0).unwrap();
        assert_eq!(resolved.used_keys, ["en"]);
        let expected_bracket = if source.contains("and others") {
            "[and others]"
        } else {
            "[page 4]"
        };
        assert!(
            resolved.markdown.contains(expected_bracket),
            "ordinary narrative bracket was changed for {source:?}: {}",
            resolved.markdown
        );
    }
}

#[test]
fn blockquote_breaks_inside_page_lists_do_not_enter_the_locator_value() {
    let entries = parse_bibliography(
        "@article{alpha, author={Adams, Amy}, title={Alpha}, journal={Journal}, year={2020}}",
        BibliographyFormat::BibTeX,
    )
    .unwrap();
    for (style, expected) in [
        (CitationStyle::Numeric, "> \\[1\\, pp\\. 4\\, 7\\]"),
        (
            CitationStyle::AuthorYear,
            "> \\(Adams\\, 2020\\, pp\\. 4\\, 7\\)",
        ),
    ] {
        let options = BibliographyOptions {
            style,
            ..BibliographyOptions::default()
        };
        let resolved = resolve_citations("> [@alpha, pp. 4,\n> 7]", &entries, &options, 0).unwrap();
        assert_eq!(
            resolved.markdown, expected,
            "wrong wrapped locator for {style:?}"
        );
        assert!(!resolved.markdown.contains("> 7"));
    }
}

#[test]
fn passim_after_page_ranges_and_lists_keeps_its_space_in_both_styles() {
    let entries = parse_bibliography(
        "@article{alpha, author={Adams, Amy}, title={Alpha}, journal={Journal}, year={2020}}",
        BibliographyFormat::BibTeX,
    )
    .unwrap();
    for style in [CitationStyle::Numeric, CitationStyle::AuthorYear] {
        let options = BibliographyOptions {
            style,
            ..BibliographyOptions::default()
        };
        for (source, numeric, author_year) in [
            (
                "[@alpha, pp. 4-6 passim]",
                "[1, pp. 4–6 passim]",
                "(Adams, 2020, pp. 4–6 passim)",
            ),
            (
                "[@alpha, pp. 4, 6 passim, note]",
                "[1, pp. 4, 6 passim, note]",
                "(Adams, 2020, pp. 4, 6 passim, note)",
            ),
        ] {
            let expected = match style {
                CitationStyle::Numeric => numeric,
                CitationStyle::AuthorYear => author_year,
            };
            let resolved = resolve_citations(source, &entries, &options, 0).unwrap();
            assert_eq!(
                resolved.markdown,
                escape_expected_citation(expected),
                "passim spacing changed for {style:?}: {source:?}"
            );
        }
    }
}

#[test]
fn comma_suffixes_starting_with_roman_letters_or_digits_remain_suffix_text() {
    let entries = parse_bibliography(
        "@article{alpha, author={Adams, Amy}, title={Alpha}, journal={Journal}, year={2020}}",
        BibliographyFormat::BibTeX,
    )
    .unwrap();
    let suffixes = [
        "including table 2",
        "very relevant",
        "x-ray results",
        "literature review",
        "civil war cases",
        "discussing X",
        "mixed methods",
        "2nd ed.",
        "5a",
        "i.e. the table",
    ];
    for style in [CitationStyle::Numeric, CitationStyle::AuthorYear] {
        let options = BibliographyOptions {
            style,
            ..BibliographyOptions::default()
        };
        let mut mismatches = Vec::new();
        for suffix in suffixes {
            let source = format!("[@alpha, p. 4, {suffix}]");
            let expected = match style {
                CitationStyle::Numeric => format!("[1, p. 4, {suffix}]"),
                CitationStyle::AuthorYear => format!("(Adams, 2020, p. 4, {suffix})"),
            };
            match resolve_citations(&source, &entries, &options, 0) {
                Ok(resolved) if resolved.markdown == escape_expected_citation(&expected) => {}
                Ok(resolved) => mismatches.push(format!(
                    "comma suffix {suffix:?} changed in {style:?}: {}",
                    resolved.markdown
                )),
                Err(error) => mismatches.push(format!(
                    "comma suffix {suffix:?} was refused in {style:?}: {error}"
                )),
            }
        }

        for (value, rendered_value) in [("4, 6", "4, 6"), ("4, vi", "4, vi"), ("4, 6-8", "4, 6–8")]
        {
            let source = format!("[@alpha, pp. {value}]");
            let expected = match style {
                CitationStyle::Numeric => format!("[1, pp. {rendered_value}]"),
                CitationStyle::AuthorYear => format!("(Adams, 2020, pp. {rendered_value})"),
            };
            match resolve_citations(&source, &entries, &options, 0) {
                Ok(resolved) if resolved.markdown == escape_expected_citation(&expected) => {}
                Ok(resolved) => mismatches.push(format!(
                    "valid list continuation {value:?} changed in {style:?}: {}",
                    resolved.markdown
                )),
                Err(error) => mismatches.push(format!(
                    "valid list continuation {value:?} was refused in {style:?}: {error}"
                )),
            }
        }
        assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    }
}

#[test]
fn passim_after_a_comma_keeps_the_authored_comma_in_both_styles() {
    let entries = parse_bibliography(
        "@article{alpha, author={Adams, Amy}, title={Alpha}, journal={Journal}, year={2020}}",
        BibliographyFormat::BibTeX,
    )
    .unwrap();
    for style in [CitationStyle::Numeric, CitationStyle::AuthorYear] {
        let options = BibliographyOptions {
            style,
            ..BibliographyOptions::default()
        };
        let resolved =
            resolve_citations("[@alpha, pp. 4, 6, passim]", &entries, &options, 0).unwrap();
        let expected = match style {
            CitationStyle::Numeric => "[1, pp. 4, 6, passim]",
            CitationStyle::AuthorYear => "(Adams, 2020, pp. 4, 6, passim)",
        };
        assert_eq!(
            resolved.markdown,
            escape_expected_citation(expected),
            "comma before passim was lost in {style:?}"
        );
    }
}

#[test]
fn citation_prefix_spacing_matches_the_authored_whitespace() {
    let entries = sample_entries();
    for (source, expected) in [("[(@en)]", "[(1)]"), ("[( @en)]", "[( 1)]")] {
        let resolved =
            resolve_citations(source, &entries, &BibliographyOptions::default(), 0).unwrap();
        assert_eq!(
            resolved.markdown,
            escape_expected_citation(expected),
            "citation prefix spacing changed for {source:?}"
        );
    }
}

#[test]
fn inline_markdown_escapes_and_character_references_in_affixes_are_refused() {
    let entries = sample_entries();
    for source in [
        "[@en, *emphasis added*]",
        "[see **Smith** @en]",
        "[@en, `code span`]",
        "[@en, 5\\% more]",
        "[see R&amp;D report, @en]",
        "[see R&#38;D report, @en]",
        "[see R&#x26;D report, @en]",
        "[@en, R&amp;D report]",
        "[@en, R&#38;D report]",
        "[@en, R&#x26;D report]",
    ] {
        let error = resolve_citations(source, &entries, &BibliographyOptions::default(), 0)
            .expect_err("unsupported Markdown affix syntax must not be printed literally");
        assert!(
            matches!(&error, BibliographyError::UnsupportedCitationForm { key, line } if key == "en" && *line == 1),
            "unexpected error for affix {source:?}: {error}"
        );
    }
}

#[test]
fn undated_author_year_citations_keep_the_no_date_term_with_locators() {
    let entries = parse_bibliography(
        "@article{und, author={Adams, Amy}, title={Undated}, journal={Journal}}",
        BibliographyFormat::BibTeX,
    )
    .unwrap();
    let options = BibliographyOptions {
        style: CitationStyle::AuthorYear,
        ..BibliographyOptions::default()
    };

    for (source, expected) in [
        ("[-@und, p. 4]", "(n.d., p. 4)"),
        ("-@und [p. 4]", "(n.d., p. 4)"),
        ("@und [p. 4]", "Adams (n.d., p. 4)"),
        ("[@und, p. 4]", "(Adams, n.d., p. 4)"),
    ] {
        let resolved = resolve_citations(source, &entries, &options, 0).unwrap();
        assert_eq!(
            resolved.markdown,
            escape_expected_citation(expected),
            "wrong undated locator output for {source:?}"
        );
    }
}

#[test]
fn punctuation_after_locator_values_is_preserved_as_suffix_text() {
    let entries = parse_bibliography(
        "@article{alpha, author={Adams, Amy}, title={Alpha}, journal={Journal}, year={2020}}",
        BibliographyFormat::BibTeX,
    )
    .unwrap();
    for style in [CitationStyle::Numeric, CitationStyle::AuthorYear] {
        let options = BibliographyOptions {
            style,
            ..BibliographyOptions::default()
        };
        for (source, numeric, author_year) in [
            (
                "[@alpha, p. 4: see table]",
                "[1, p. 4: see table]",
                "(Adams, 2020, p. 4: see table)",
            ),
            ("[@alpha, p. 4.]", "[1, p. 4.]", "(Adams, 2020, p. 4.)"),
            (
                "[@alpha, p. 4(a)]",
                "[1, p. 4(a)]",
                "(Adams, 2020, p. 4(a))",
            ),
        ] {
            let expected = match style {
                CitationStyle::Numeric => numeric,
                CitationStyle::AuthorYear => author_year,
            };
            let resolved = resolve_citations(source, &entries, &options, 0).unwrap();
            assert_eq!(
                resolved.markdown,
                escape_expected_citation(expected),
                "punctuation after a locator value was not kept as suffix text for {style:?}: {source:?}"
            );
        }
        let malformed = resolve_citations("[@alpha, p. 4a]", &entries, &options, 0)
            .expect_err("an alphanumeric continuation is not suffix punctuation");
        assert!(matches!(
            malformed,
            BibliographyError::UnsupportedCitationForm { key, line }
                if key == "alpha" && line == 1
        ));
    }
}

#[test]
fn unsupported_citation_message_explains_narrowed_refusal_rules() {
    let entries = sample_entries();
    let error = resolve_citations(
        "[@en, see @fig:chart]",
        &entries,
        &BibliographyOptions::default(),
        0,
    )
    .expect_err("cross-references in affixes are refused");
    let message = error.to_string();
    for required in [
        "key `en`",
        "source line 1",
        "square brackets",
        "another `@` reference",
        "semicolon-delimited segment",
        "narrative locator brackets",
        "inline Markdown formatting",
        "backslash escapes",
        "character references",
    ] {
        assert!(
            message.contains(required),
            "missing {required:?} in {message:?}"
        );
    }
}

#[test]
fn narrative_citations_share_locator_and_suppressed_author_parsing() {
    let entries = parse_bibliography(
        "@article{alpha, author={Adams, Amy}, title={Alpha}, journal={Journal}, year={2020}}\n\
         @article{beta, author={Lee, Bo}, title={Beta}, journal={Journal}, year={2021}}",
        BibliographyFormat::BibTeX,
    )
    .unwrap();

    for style in [CitationStyle::Numeric, CitationStyle::AuthorYear] {
        let options = BibliographyOptions {
            style,
            ..BibliographyOptions::default()
        };
        let expected = match style {
            CitationStyle::Numeric => "Narrative Adams \\[1\\, p\\. 4\\] and \\[2\\].",
            CitationStyle::AuthorYear => "Narrative Adams \\(2020\\, p\\. 4\\) and \\(2021\\).",
        };
        let resolved =
            resolve_citations("Narrative @alpha [p. 4] and -@beta.", &entries, &options, 0);
        assert!(
            matches!(&resolved, Ok(resolved) if resolved.used_keys == ["alpha", "beta"] && resolved.markdown == expected),
            "Pandoc narrative golden mismatch for {style:?}: {resolved:?}"
        );
    }
}

#[test]
fn narrative_comma_locator_does_not_consume_following_prose() {
    let entries = parse_bibliography(
        "@article{alpha, author={Adams, Amy}, title={Alpha}, journal={Journal}, year={2020}}",
        BibliographyFormat::BibTeX,
    )
    .unwrap();

    for (style, expected) in [
        (CitationStyle::Numeric, "Adams \\[1\\], p. 4 shows a gain."),
        (
            CitationStyle::AuthorYear,
            "Adams \\(2020\\), p. 4 shows a gain.",
        ),
    ] {
        let options = BibliographyOptions {
            style,
            ..BibliographyOptions::default()
        };
        let resolved = resolve_citations("@alpha, p. 4 shows a gain.", &entries, &options, 0);
        assert!(
            matches!(&resolved, Ok(resolved) if resolved.used_keys == ["alpha"] && resolved.markdown == expected),
            "narrative comma locator consumed prose for {style:?}: {resolved:?}"
        );
    }
}

#[test]
fn citation_suffixes_with_another_key_refuse_the_whole_group() {
    for source in [
        "[@alpha and @beta]",
        "[@alpha, @beta]",
        "[@alpha, p. 4, @beta]",
    ] {
        assert_unsupported_bracketed_citation(source, 0, "alpha", 1);
    }
}

#[test]
fn email_addresses_in_citation_looking_contexts_remain_prose() {
    let entries = sample_entries();

    for source in [
        "[contact author@example.org]",
        "Contact author@example.org, p.4.",
        "Contact author@example.org [p.4].",
    ] {
        for style in [CitationStyle::Numeric, CitationStyle::AuthorYear] {
            let options = BibliographyOptions {
                style,
                ..BibliographyOptions::default()
            };
            let resolved = resolve_citations(source, &entries, &options, 0);
            assert!(
                matches!(&resolved, Ok(resolved) if resolved.used_keys.is_empty() && resolved.markdown == source),
                "email address was treated as a citation for {style:?}: {source:?}: {resolved:?}"
            );
        }
    }
}

#[test]
fn author_year_locators_with_parentheses_keep_the_whole_citation() {
    let entries = parse_bibliography(
        "@article{alpha, author={Adams, Amy}, title={Alpha}, journal={Journal}, year={2020}}",
        BibliographyFormat::BibTeX,
    )
    .unwrap();
    let options = BibliographyOptions {
        style: CitationStyle::AuthorYear,
        ..BibliographyOptions::default()
    };

    for (source, expected) in [
        (
            "[@alpha, p. 4 (table 2)].",
            "\\(Adams\\, 2020\\, p\\. 4 \\(table 2\\)\\).",
        ),
        (
            "[-@alpha, p. 4 (table 2)].",
            "\\(2020\\, p\\. 4 \\(table 2\\)\\).",
        ),
    ] {
        let resolved = resolve_citations(source, &entries, &options, 0);
        assert!(
            matches!(&resolved, Ok(resolved) if resolved.used_keys == ["alpha"] && resolved.markdown == expected),
            "parenthesized locator damaged author-year output for {source:?}: {resolved:?}"
        );
    }
}

#[test]
fn malformed_supported_locator_keeps_the_key_and_source_line_refusal() {
    assert_unsupported_bracketed_citation("\n[@en, p.]", 7, "en", 9);
}

#[test]
fn malformed_locator_keeps_a_mixed_citation_group_atomic() {
    assert_unsupported_bracketed_citation("[see @en; compare @ko, pp.]", 0, "en", 1);
}

#[test]
fn prefixed_mixed_citation_group_keeps_first_citation_order() {
    let resolved = resolve_citations(
        "\n[see @ko; also @en]",
        &sample_entries(),
        &BibliographyOptions::default(),
        2,
    );
    assert!(
        matches!(&resolved, Ok(resolved) if resolved.used_keys == ["ko", "en"]),
        "prefixed citation group should preserve first-citation order: {resolved:?}"
    );
}

#[test]
fn ordinary_brackets_before_a_citation_group_do_not_invalidate_it() {
    let result = resolve_citations(
        "[note] [@en]",
        &sample_entries(),
        &BibliographyOptions::default(),
        0,
    );
    assert!(
        result.is_ok(),
        "ordinary bracket text before a valid citation group must not be rejected: {result:?}"
    );
    let resolved = result.unwrap();
    assert_eq!(resolved.used_keys, ["en"]);
    assert_eq!(resolved.markdown, "[note] \\[1\\]");
}

#[test]
fn escaped_opening_bracket_after_ordinary_bracket_keeps_narrative_citation() {
    let result = resolve_citations(
        r"[note] \[literal @en]",
        &sample_entries(),
        &BibliographyOptions::default(),
        0,
    );

    assert!(
        result.is_ok(),
        "an escaped bracket after ordinary bracket text should leave @en narrative: {result:?}"
    );
    assert_eq!(result.unwrap().used_keys, ["en"]);
}

#[test]
fn narrative_citation_after_double_underscore_opener_resolves() {
    let resolved = resolve_citations(
        "__@en__",
        &sample_entries(),
        &BibliographyOptions::default(),
        0,
    )
    .unwrap();

    assert_eq!(resolved.used_keys, ["en"]);
    assert!(
        resolved.markdown.starts_with("__Adams") && resolved.markdown.ends_with("__"),
        "citation should resolve while keeping strong emphasis delimiters: {}",
        resolved.markdown
    );
}

#[test]
fn narrative_citation_with_text_inside_strikethrough_resolves() {
    let resolved = resolve_citations(
        "~~@en reports~~",
        &sample_entries(),
        &BibliographyOptions::default(),
        0,
    )
    .unwrap();

    assert_eq!(resolved.used_keys, ["en"]);
    assert!(
        resolved.markdown.starts_with("~~Adams") && resolved.markdown.ends_with(" reports~~"),
        "citation should resolve without consuming trailing prose or delimiters: {}",
        resolved.markdown
    );
}

#[test]
fn unsupported_bracketed_citation_inside_emphasis_reports_key_and_line() {
    assert_unsupported_bracketed_citation("[see __@en__]", 0, "en", 1);
}

#[test]
fn unsupported_bracketed_citation_inside_triple_underscore_emphasis_reports_key_and_line() {
    assert_unsupported_bracketed_citation("[see ___@en___]", 0, "en", 1);
}

#[test]
fn malformed_nested_bracketed_citations_are_rejected_without_blocking_links() {
    let entries = sample_entries();
    let malformed = ["[see [note] @en]", "[see \\] @en]", "[see *a]* @en]"].map(|source| {
        (
            source,
            resolve_citations(source, &entries, &BibliographyOptions::default(), 0),
        )
    });
    for (source, result) in &malformed {
        assert!(
            matches!(
                result,
                Err(BibliographyError::UnsupportedCitationForm { key, line })
                    if key == "en" && *line == 1
            ),
            "malformed bracket span {source:?} must be refused at the citation, got {result:?}"
        );
    }

    let escaped_bracket =
        resolve_citations(r"\[@en]", &entries, &BibliographyOptions::default(), 0)
            .expect("an escaped opening bracket must keep its narrative citation behavior");
    assert_eq!(escaped_bracket.used_keys, ["en"]);

    let link_label = "[@en](url)";
    let linked = resolve_citations(link_label, &entries, &BibliographyOptions::default(), 0)
        .expect("citations in explicit link labels remain untouched");
    assert_eq!(linked.markdown, link_label);
    assert!(linked.used_keys.is_empty());

    let after_link = resolve_citations("[x](u) @en", &entries, &BibliographyOptions::default(), 0)
        .expect("a narrative citation after a link is outside the link label");
    assert_eq!(after_link.used_keys, ["en"]);
}

#[test]
fn multiline_group_undefined_key_reports_the_key_line_with_source_offset() {
    let entries = sample_entries();
    let error = resolve_citations(
        "[@en;\n@missing]",
        &entries,
        &BibliographyOptions::default(),
        6,
    )
    .unwrap_err();

    assert!(
        matches!(&error, hwp_convert::bib::BibliographyError::UndefinedKey { key, line: 8 } if key == "missing"),
        "undefined key should report its own line after source offset: {error}"
    );
}

#[test]
fn multiline_citation_groups_remain_one_group_inside_quotes_and_list_items() {
    let entries = parse_bibliography(
        "@misc{a, title={First}, year={2024}}\n@misc{b, title={Second}, year={2024}}",
        BibliographyFormat::BibTeX,
    )
    .unwrap();
    let options = BibliographyOptions::default();
    let cases = [
        ("> See [@a;\n> @b].", "> See \\[1\\, 2\\]."),
        ("> See [@a;\\\n> @b].", "> See \\[1\\, 2\\]."),
        ("> > See [@a;\n> > @b].", "> > See \\[1\\, 2\\]."),
        ("- See [@a;\n  @b].", "- See \\[1\\, 2\\]."),
    ];

    for (source, expected) in cases {
        let resolved = resolve_citations(source, &entries, &options, 0).unwrap();
        assert_eq!(resolved.markdown, expected, "group split in {source:?}");
        assert_eq!(
            resolved.used_keys,
            ["a", "b"],
            "wrong citation keys in {source:?}"
        );
    }
}

#[test]
fn generated_metadata_and_references_escape_all_ascii_punctuation_for_math_import() {
    let punctuation = (b'!'..=b'~')
        .map(char::from)
        .filter(char::is_ascii_punctuation)
        .collect::<String>();
    let json = serde_json::json!([{
        "id": "punctuation",
        "type": "article-journal",
        "title": punctuation.clone(),
        "author": [{"literal": punctuation.clone()}],
        "issued": {"date-parts": [[2024]]}
    }, {
        "id": "title-fallback",
        "type": "article-journal",
        "title": punctuation.clone(),
        "issued": {"date-parts": [[2024]]}
    }])
    .to_string();
    let entries = parse_bibliography(&json, BibliographyFormat::CslJson).unwrap();
    let options = BibliographyOptions::default();
    let resolved = resolve_citations(
        "Prior work @punctuation, and @title-fallback.",
        &entries,
        &options,
        0,
    )
    .unwrap();
    let reference_markdown = hwp_convert::bib::references_markdown(&resolved.references);
    for generated in [&resolved.markdown, &reference_markdown] {
        let imported = from_markdown_report_with_math(generated, &MarkdownImportOptions::default());
        assert!(
            imported.is_ok(),
            "all generated author/title/reference punctuation should import literally: {imported:?}"
        );
        let (document, _, _) = imported.unwrap();
        assert!(
            document.plain_text().contains(&punctuation),
            "imported generated Markdown lost literal punctuation: {:?}",
            document.plain_text()
        );
    }
}

#[test]
fn author_year_disambiguates_same_author_year_in_citations_and_references() {
    let json = serde_json::json!([
        {
            "id": "alpha",
            "type": "article-journal",
            "title": "Alpha article",
            "author": [{"family": "Smith", "given": "Jane"}],
            "issued": {"date-parts": [[2024]]}
        },
        {
            "id": "beta",
            "type": "article-journal",
            "title": "Beta article",
            "author": [{"family": "Smith", "given": "Jane"}],
            "issued": {"date-parts": [[2024]]}
        }
    ])
    .to_string();
    let entries = parse_bibliography(&json, BibliographyFormat::CslJson).unwrap();
    let options = BibliographyOptions {
        style: CitationStyle::AuthorYear,
        ..BibliographyOptions::default()
    };
    let resolved = resolve_citations(
        "See [@alpha] and [@beta]; also @alpha and @beta.",
        &entries,
        &options,
        0,
    )
    .unwrap();
    let references = resolved.references.clone();

    assert!(resolved.markdown.contains("2024a"), "{}", resolved.markdown);
    assert!(resolved.markdown.contains("2024b"), "{}", resolved.markdown);
    assert!(
        references[0].text.contains("2024a"),
        "{}",
        references[0].text
    );
    assert!(
        references[1].text.contains("2024b"),
        "{}",
        references[1].text
    );
}

#[test]
fn author_year_disambiguates_mixed_narrative_and_bracketed_forms() {
    let json = serde_json::json!([
        {
            "id": "alpha",
            "type": "article-journal",
            "title": "Alpha article",
            "author": [{"family": "Smith", "given": "Jane"}],
            "issued": {"date-parts": [[2024]]}
        },
        {
            "id": "beta",
            "type": "article-journal",
            "title": "Beta article",
            "author": [{"family": "Smith", "given": "Jane"}],
            "issued": {"date-parts": [[2024]]}
        }
    ])
    .to_string();
    let entries = parse_bibliography(&json, BibliographyFormat::CslJson).unwrap();
    let options = BibliographyOptions {
        style: CitationStyle::AuthorYear,
        ..BibliographyOptions::default()
    };
    let resolved = resolve_citations("@alpha and [@beta]", &entries, &options, 0).unwrap();

    assert!(resolved.markdown.contains("2024a"), "{}", resolved.markdown);
    assert!(resolved.markdown.contains("2024b"), "{}", resolved.markdown);
    for (reference, suffix) in resolved.references.iter().zip(["2024a", "2024b"]) {
        assert!(reference.text.contains(suffix), "{}", reference.text);
    }
    let standalone =
        render_references(&entries, &["alpha".into(), "beta".into()], &options).unwrap();
    for (reference, suffix) in standalone.iter().zip(["2024a", "2024b"]) {
        assert!(reference.text.contains(suffix), "{}", reference.text);
    }
}

#[test]
fn author_year_sorts_editor_only_entries_by_editor_name() {
    let json = serde_json::json!([
        {
            "id": "edited-zulu",
            "type": "book",
            "title": "Zulu title",
            "title_en": "Zulu English",
            "language": "ko",
            "editor": [{"literal": "Adams"}],
            "issued": {"date-parts": [[2024]]}
        },
        {
            "id": "authored-alpha",
            "type": "book",
            "title": "Alpha title",
            "title_en": "Alpha English",
            "language": "ko",
            "author": [{"literal": "Zimmer"}],
            "issued": {"date-parts": [[2024]]}
        }
    ])
    .to_string();
    let entries = parse_bibliography(&json, BibliographyFormat::CslJson).unwrap();
    let options = BibliographyOptions {
        style: CitationStyle::AuthorYear,
        ..BibliographyOptions::default()
    };
    let references = render_references(
        &entries,
        &["authored-alpha".into(), "edited-zulu".into()],
        &options,
    )
    .unwrap();

    assert_eq!(
        references
            .iter()
            .map(|reference| reference.key.as_str())
            .collect::<Vec<_>>(),
        ["edited-zulu", "authored-alpha"]
    );
    assert!(
        references[0].text.contains("Adams"),
        "{}",
        references[0].text
    );
}

#[test]
fn author_year_suffix_order_follows_reversed_first_citation_order() {
    let json = serde_json::json!([
        {
            "id": "alpha",
            "type": "article-journal",
            "title": "Alpha article",
            "author": [{"family": "Smith", "given": "Jane"}],
            "issued": {"date-parts": [[2024]]}
        },
        {
            "id": "beta",
            "type": "article-journal",
            "title": "Beta article",
            "author": [{"family": "Smith", "given": "Jane"}],
            "issued": {"date-parts": [[2024]]}
        }
    ])
    .to_string();
    let entries = parse_bibliography(&json, BibliographyFormat::CslJson).unwrap();
    let options = BibliographyOptions {
        style: CitationStyle::AuthorYear,
        ..BibliographyOptions::default()
    };
    let resolved = resolve_citations("See [@beta] then [@alpha].", &entries, &options, 0).unwrap();

    assert!(resolved.markdown.contains("2024a"), "{}", resolved.markdown);
    assert!(resolved.markdown.contains("2024b"), "{}", resolved.markdown);
    assert_eq!(resolved.references[0].key, "beta");
    assert!(resolved.references[0].text.contains("2024a"));
    assert_eq!(resolved.references[1].key, "alpha");
    assert!(resolved.references[1].text.contains("2024b"));
}

#[test]
fn non_article_references_keep_publisher_edition_and_url_for_both_styles() {
    let json = serde_json::json!([
        {
            "id": "book",
            "type": "book",
            "title": "Book title",
            "author": [{"family": "Book", "given": "Amy"}],
            "publisher": "Book Press",
            "edition": "third edition",
            "issued": {"date-parts": [[2020]]}
        },
        {
            "id": "report",
            "type": "report",
            "title": "Report title",
            "author": [{"family": "Report", "given": "Ruth"}],
            "publisher": "Report Institute",
            "edition": "report edition",
            "issued": {"date-parts": [[2021]]}
        },
        {
            "id": "thesis",
            "type": "thesis",
            "title": "Thesis title",
            "author": [{"family": "Thesis", "given": "Ivy"}],
            "publisher": "Graduate University",
            "issued": {"date-parts": [[2022]]}
        },
        {
            "id": "webpage",
            "type": "webpage",
            "title": "Web page title",
            "author": [{"family": "Web", "given": "Wes"}],
            "URL": "https://example.com/research",
            "issued": {"date-parts": [[2023]]}
        }
    ])
    .to_string();
    let entries = parse_bibliography(&json, BibliographyFormat::CslJson).unwrap();
    let expected = [
        ("book", "Book Press"),
        ("book", "third edition"),
        ("report", "Report Institute"),
        ("report", "report edition"),
        ("thesis", "Graduate University"),
        ("webpage", "https://example.com/research"),
    ];

    for style in [CitationStyle::Numeric, CitationStyle::AuthorYear] {
        let options = BibliographyOptions {
            style,
            ..BibliographyOptions::default()
        };
        let references = render_references(
            &entries,
            &[
                "book".into(),
                "report".into(),
                "thesis".into(),
                "webpage".into(),
            ],
            &options,
        )
        .unwrap();
        for (key, metadata) in expected {
            let reference = references
                .iter()
                .find(|reference| reference.key == key)
                .unwrap();
            assert!(
                reference.text.contains(metadata),
                "{style:?}/{key} lost {metadata:?}: {}",
                reference.text
            );
        }
    }
}

#[test]
fn invalid_csl_publisher_returns_entry_error() {
    let input =
        r#"[{"id":"bad-publisher","type":"book","title":"Title","publisher":"ACME } Press"}]"#;
    let result = parse_bibliography(input, BibliographyFormat::CslJson);
    assert!(
        matches!(
            result,
            Err(BibliographyError::InvalidEntry { ref key, ref detail })
                if key == "bad-publisher" && detail.contains("publisher")
        ),
        "invalid CSL publisher must return InvalidEntry instead of disappearing: {result:?}"
    );
}

#[test]
fn numeric_csl_publisher_is_preserved_as_text() {
    let input = serde_json::json!([{
        "id": "numeric-publisher",
        "type": "book",
        "title": "Title",
        "author": [{"family": "Example", "given": "A."}],
        "issued": {"date-parts": [[2024]]},
        "publisher": 123
    }])
    .to_string();
    let parsed = parse_bibliography(&input, BibliographyFormat::CslJson);
    assert!(
        parsed.is_ok(),
        "numeric CSL publisher metadata must parse as text: {parsed:?}"
    );
    let entries = parsed.unwrap();
    let references = render_references(
        &entries,
        &["numeric-publisher".into()],
        &BibliographyOptions::default(),
    )
    .unwrap();
    assert!(
        references[0].text.contains("123"),
        "numeric CSL publisher metadata must be retained: {}",
        references[0].text
    );
}

#[test]
fn csl_date_as_publisher_returns_entry_error() {
    let input = serde_json::json!([{
        "id": "date-publisher",
        "type": "book",
        "title": "Title",
        "publisher": {"date-parts": [[2024]]}
    }])
    .to_string();
    let result = parse_bibliography(&input, BibliographyFormat::CslJson);
    assert!(
        matches!(
            result,
            Err(BibliographyError::InvalidEntry { ref key, ref detail })
                if key == "date-publisher"
                    && detail.contains("publisher")
                    && detail.contains("must be a string")
        ),
        "date-valued CSL publisher metadata must return InvalidEntry: {result:?}"
    );
}

#[test]
fn csl_name_list_as_publisher_returns_entry_error() {
    let input = serde_json::json!([{
        "id": "name-list-publisher",
        "type": "book",
        "title": "Title",
        "publisher": [{"family": "Press", "given": "Example"}]
    }])
    .to_string();
    let result = parse_bibliography(&input, BibliographyFormat::CslJson);
    assert!(
        matches!(
            result,
            Err(BibliographyError::InvalidEntry { ref key, ref detail })
                if key == "name-list-publisher"
                    && detail.contains("publisher")
                    && detail.contains("must be a string")
        ),
        "name-list CSL publisher metadata must return InvalidEntry: {result:?}"
    );
}

#[test]
fn invalid_csl_url_returns_entry_error() {
    let input = r#"[{"id":"bad-url","type":"webpage","title":"Title","URL":"not a URL"}]"#;
    let result = parse_bibliography(input, BibliographyFormat::CslJson);
    assert!(
        matches!(
            result,
            Err(BibliographyError::InvalidEntry { ref key, ref detail })
                if key == "bad-url" && detail.contains("URL")
        ),
        "invalid CSL URL must return InvalidEntry instead of disappearing: {result:?}"
    );
}

#[test]
fn numeric_csl_url_returns_entry_error() {
    let input = serde_json::json!([{
        "id": "numeric-url",
        "type": "webpage",
        "title": "Title",
        "URL": 123
    }])
    .to_string();
    let result = parse_bibliography(&input, BibliographyFormat::CslJson);
    assert!(
        matches!(
            result,
            Err(BibliographyError::InvalidEntry { ref key, ref detail })
                if key == "numeric-url" && detail.contains("URL") && detail.contains("is invalid")
        ),
        "numeric CSL URL metadata must return InvalidEntry: {result:?}"
    );
}

#[test]
fn standalone_cr_counts_as_a_source_line_break() {
    let source = "first\r[@missing]";
    let result = resolve_citations(
        source,
        &sample_entries(),
        &BibliographyOptions::default(),
        0,
    );
    assert!(
        matches!(
            result,
            Err(BibliographyError::UndefinedKey { ref key, line: 2 }) if key == "missing"
        ),
        "undefined key after a standalone CR should report line 2, got {result:?}"
    );
}

#[test]
fn crlf_counts_as_one_source_line_break() {
    let source = "first\r\n[@missing]";
    let result = resolve_citations(
        source,
        &sample_entries(),
        &BibliographyOptions::default(),
        0,
    );
    assert!(
        matches!(
            result,
            Err(BibliographyError::UndefinedKey { ref key, line: 2 }) if key == "missing"
        ),
        "undefined key after CRLF should report line 2, got {result:?}"
    );
}

#[test]
fn numeric_narrative_citations_use_editors_for_editor_only_entries() {
    let json = serde_json::json!([{
        "id": "edited-volume",
        "type": "book",
        "title": "Collected Essays",
        "editor": [
            {"family": "Adams", "given": "Amy"},
            {"family": "Baker", "given": "Bob"}
        ],
        "issued": {"date-parts": [[2024]]}
    }])
    .to_string();
    let entries = parse_bibliography(&json, BibliographyFormat::CslJson).unwrap();
    let resolved = resolve_citations(
        "Earlier @edited-volume.",
        &entries,
        &BibliographyOptions::default(),
        0,
    )
    .unwrap();

    assert!(
        resolved.markdown.contains("Adams\\, Baker"),
        "numeric narrative citations should use the same editor names as author-year: {}",
        resolved.markdown
    );
    assert!(!resolved.markdown.contains("Collected Essays"));
}

#[test]
fn numeric_narrative_citations_list_authors_like_author_year_and_apply_cutoff() {
    let two_authors = serde_json::json!([{
        "id": "two-authors",
        "type": "article-journal",
        "title": "A title",
        "author": [
            {"family": "Adams", "given": "Amy"},
            {"family": "Baker", "given": "Bob"}
        ],
        "issued": {"date-parts": [[2023]]}
    }])
    .to_string();
    let entries = parse_bibliography(&two_authors, BibliographyFormat::CslJson).unwrap();

    for style in [CitationStyle::Numeric, CitationStyle::AuthorYear] {
        let result = resolve_citations(
            "Prior work by @two-authors.",
            &entries,
            &BibliographyOptions {
                style,
                ..BibliographyOptions::default()
            },
            0,
        )
        .unwrap();
        assert!(
            result.markdown.contains("Adams") && result.markdown.contains("Baker"),
            "{style:?} narrative citation must name both authors: {}",
            result.markdown
        );
        assert!(
            result.markdown.contains("Adams\\, Baker"),
            "{style:?} narrative citation should use the author-year name form: {}",
            result.markdown
        );
    }

    let authors = [
        "Adams", "Baker", "Clark", "Davis", "Evans", "Foster", "Gray",
    ]
    .map(|family| serde_json::json!({"family": family}))
    .to_vec();
    let seven_authors = serde_json::json!([{
        "id": "seven-authors",
        "type": "article-journal",
        "title": "A title",
        "author": authors,
        "issued": {"date-parts": [[2023]]}
    }])
    .to_string();
    let entries = parse_bibliography(&seven_authors, BibliographyFormat::CslJson).unwrap();
    let result = resolve_citations(
        "Prior work by @seven-authors.",
        &entries,
        &BibliographyOptions::default(),
        0,
    )
    .unwrap();
    assert!(result.markdown.contains("Foster"), "{}", result.markdown);
    assert!(result.markdown.contains("et al"), "{}", result.markdown);
    assert!(!result.markdown.contains("Gray"), "{}", result.markdown);
}

#[test]
fn numeric_narrative_citations_use_romanized_authors() {
    let bibliography = parse_bibliography(
        "@article{ko,\n  author={홍길동 and 김철수},\n  title={한국어 제목},\n  title_en={Korean Title},\n  journal={한국 학술지},\n  container_en={Korean Journal},\n  language={ko},\n  year={2024},\n  author_roman={Hong Gil-dong and Kim Cheol-su}\n}",
        BibliographyFormat::BibTeX,
    )
    .unwrap();
    let options = BibliographyOptions {
        korean_rule: KoreanReferenceRule::RomanizedAuthor,
        ..BibliographyOptions::default()
    };
    let result = resolve_citations("Prior work by @ko.", &bibliography, &options, 0).unwrap();

    assert!(
        result
            .markdown
            .contains(r"Hong Gil\-dong \[홍길동\]\, Kim Cheol\-su \[김철수\]"),
        "numeric narrative citations must use the RomanizedAuthor adaptation: {}",
        result.markdown
    );
}

#[test]
fn csl_non_dropping_particle_is_retained_in_citations_and_references() {
    let entries = particle_entries(Some("Von Der"), None);
    assert_particle_citation_forms(&entries, "Von Der Leyen", &["Von Der", "Leyen"]);
}

#[test]
fn csl_dropping_particle_remains_a_reference_prefix() {
    let entries = particle_entries(None, Some("de"));
    assert_particle_citation_forms(&entries, "Leyen", &["Leyen", "de"]);
}

#[test]
fn csl_both_particles_keep_short_and_reference_forms() {
    let entries = particle_entries(Some("Von Der"), Some("de"));
    assert_particle_citation_forms(&entries, "Von Der Leyen", &["Leyen", "Von Der", "de"]);
}

#[test]
fn narrative_citations_after_strikethrough_delimiter_resolve() {
    let resolved = resolve_citations(
        "~~@en~~",
        &sample_entries(),
        &BibliographyOptions::default(),
        0,
    )
    .unwrap();

    assert_eq!(resolved.used_keys, ["en"]);
    assert!(
        resolved.markdown.starts_with("~~Adams") && resolved.markdown.ends_with("~~"),
        "citation should resolve while keeping strikethrough delimiters: {}",
        resolved.markdown
    );
}

fn particle_entries(
    non_dropping_particle: Option<&str>,
    dropping_particle: Option<&str>,
) -> std::collections::BTreeMap<String, hwp_convert::bib::BibliographyEntry> {
    let mut author = serde_json::json!({"family": "Leyen", "given": "Ursula"});
    if let Some(particle) = non_dropping_particle {
        author["non-dropping-particle"] = serde_json::json!(particle);
    }
    if let Some(particle) = dropping_particle {
        author["dropping-particle"] = serde_json::json!(particle);
    }
    let json = serde_json::json!([{
        "id": "particle-author",
        "type": "article-journal",
        "title": "A title",
        "author": [author],
        "issued": {"date-parts": [[2024]]}
    }])
    .to_string();
    parse_bibliography(&json, BibliographyFormat::CslJson).unwrap()
}

fn assert_particle_citation_forms(
    entries: &std::collections::BTreeMap<String, hwp_convert::bib::BibliographyEntry>,
    short_name: &str,
    reference_parts: &[&str],
) {
    for (style, source) in [
        (CitationStyle::Numeric, "Earlier @particle-author."),
        (CitationStyle::AuthorYear, "Earlier @particle-author."),
        (CitationStyle::AuthorYear, "[@particle-author]"),
    ] {
        let resolved = resolve_citations(
            source,
            entries,
            &BibliographyOptions {
                style,
                ..BibliographyOptions::default()
            },
            0,
        )
        .unwrap();
        assert_eq!(resolved.used_keys, ["particle-author"]);
        assert!(
            resolved.markdown.contains(short_name),
            "{style:?} citation lost {short_name:?}: {}",
            resolved.markdown
        );
    }

    let references = render_references(
        entries,
        &["particle-author".into()],
        &BibliographyOptions {
            style: CitationStyle::AuthorYear,
            ..BibliographyOptions::default()
        },
    )
    .unwrap();
    for part in reference_parts {
        assert!(
            references[0].text.contains(part),
            "reference lost {part:?}: {}",
            references[0].text
        );
    }
}

#[test]
fn narrative_citations_leave_trailing_key_punctuation_in_the_text() {
    let entries = sample_entries();
    for punctuation in ['?', ':', '/'] {
        let source = format!("Prior work @en{punctuation}");
        let result = resolve_citations(&source, &entries, &BibliographyOptions::default(), 0);
        assert!(
            result.is_ok(),
            "trailing punctuation {punctuation:?} should stay outside the citation key: {result:?}"
        );
        let resolved = result.unwrap();
        assert_eq!(resolved.used_keys, ["en"]);
        assert!(
            resolved.markdown.ends_with(punctuation),
            "trailing punctuation {punctuation:?} was consumed: {}",
            resolved.markdown
        );
    }
}

#[test]
fn malformed_raw_csl_dates_in_other_fields_return_controlled_errors() {
    let json = r#"[{"id":"malformed-note-date","type":"article-journal","title":"A title","note":{"raw":"2024-00"}}]"#;
    let parsed = std::panic::catch_unwind(|| parse_bibliography(json, BibliographyFormat::CslJson));

    assert!(parsed.is_ok(), "a malformed raw date in `note` panicked");
    assert!(
        matches!(
            parsed.unwrap(),
            Err(hwp_convert::bib::BibliographyError::InvalidEntry { key, detail })
                if key == "malformed-note-date" && detail.contains("note")
        ),
        "a malformed raw date in `note` should return a controlled field-specific error"
    );
}

#[test]
fn malformed_bibtex_date_components_return_errors_without_panicking() {
    for (key, fields) in [
        ("bad-month", "date = {2024-00-XX}"),
        ("bad-month-spaces", "date = {2024 - 00 - XX}"),
        ("bad-day", "date = {2024-01-00}"),
        ("bad-day-uncertain", "date = {2024-01-00~}"),
        ("bad-year-width", "date = {12345-01-XX}"),
        ("non-ascii-number", "date = {٢٠٢٤}"),
        ("bad-month-field", "year = {2024}, month = {0}"),
    ] {
        let source = format!("@book{{{key}, title = {{A book}}, {fields}}}");
        let parsed =
            std::panic::catch_unwind(|| parse_bibliography(&source, BibliographyFormat::BibTeX));

        assert!(parsed.is_ok(), "date `{fields}` panicked");
        assert!(parsed.unwrap().is_err(), "date `{fields}` was accepted");
    }
}

#[test]
fn bibtex_date_sign_whitespace_is_rejected_without_panicking() {
    let mut unsafe_dates = Vec::new();
    for raw in ["- 2024", "+ 2024", "2020 / - 2024", "2020 / + 2024"] {
        let source = format!("@book{{signed-date, title = {{A book}}, date = {{{raw}}}}}");
        match std::panic::catch_unwind(|| parse_bibliography(&source, BibliographyFormat::BibTeX)) {
            Err(_) => unsafe_dates.push(format!("{raw:?} panicked")),
            Ok(Ok(_)) => unsafe_dates.push(format!("{raw:?} was accepted")),
            Ok(Err(_)) => {}
        }
    }

    assert!(
        unsafe_dates.is_empty(),
        "date signs must be adjacent to ASCII year digits in every endpoint: {unsafe_dates:?}"
    );
}

#[test]
fn bibtex_concatenation_cannot_create_the_reserved_formatting_marker() {
    let source = r#"
@string{marker_prefix = "__HWP_BIB_TITLE_"}
@string{marker_suffix = "EN_LINE__"}
@book{marker-collision,
  title = {A book},
  title_en = marker_prefix # marker_suffix,
  year = {2024}
}
"#;

    assert!(
        matches!(
            parse_bibliography(source, BibliographyFormat::BibTeX),
            Err(BibliographyError::ReservedFormattingMarker { .. })
        ),
        "decoded BibTeX field values must not contain the reserved formatter marker"
    );
}

#[test]
fn sidecar_only_english_containers_are_kept_for_bibtex_and_csl_json() {
    let bibtex = r#"@article{bibtex-container,
  author = {홍길동},
  author_en = {Hong Gil-dong},
  title = {한국어 논문},
  title_en = {Korean Paper},
  container_en = {English Journal},
  language = {ko},
  year = {2024}
}"#;
    let csl_json = serde_json::json!([{
        "id": "csl-container",
        "type": "article-journal",
        "title": "한국어 논문",
        "title_en": "Korean Paper",
        "author": [{"literal": "홍길동"}],
        "author_en": [{"literal": "Hong Gil-dong"}],
        "container_en": "English Journal",
        "language": "ko",
        "issued": {"date-parts": [[2024]]}
    }])
    .to_string();

    let mut missing_containers = Vec::new();
    for (source, format, options) in [
        (
            bibtex,
            BibliographyFormat::BibTeX,
            BibliographyOptions {
                korean_rule: KoreanReferenceRule::TranslatedAtEnd,
                ..BibliographyOptions::default()
            },
        ),
        (
            csl_json.as_str(),
            BibliographyFormat::CslJson,
            BibliographyOptions {
                english_only: true,
                ..BibliographyOptions::default()
            },
        ),
    ] {
        let entries = parse_bibliography(source, format).unwrap();
        let key = entries.keys().next().unwrap();
        let references = render_references(&entries, std::slice::from_ref(key), &options).unwrap();

        if !references[0].text.contains("English Journal") {
            missing_containers.push(format!("{format:?}: {}", references[0].text));
        }
    }
    assert!(
        missing_containers.is_empty(),
        "sidecar-only English containers were dropped: {missing_containers:?}"
    );
}

#[test]
fn bibtex_date_fields_never_panic_on_small_inputs() {
    fn check(field: &str, raw: &str) {
        let source = if field == "month" {
            format!("@book{{date-probe, title = {{A book}}, year = {{2024}}, month = {{{raw}}}}}")
        } else {
            format!("@book{{date-probe, title = {{A book}}, {field} = {{{raw}}}}}")
        };
        let parsed =
            std::panic::catch_unwind(|| parse_bibliography(&source, BibliographyFormat::BibTeX));
        assert!(
            parsed.is_ok(),
            "BibTeX {field} value {raw:?} panicked while parsing"
        );

        if let Ok(entries) = parsed.unwrap() {
            let rendered = std::panic::catch_unwind(|| {
                render_references(
                    &entries,
                    &["date-probe".into()],
                    &BibliographyOptions::default(),
                )
            });
            assert!(
                rendered.is_ok(),
                "BibTeX {field} value {raw:?} panicked while rendering"
            );
        }
    }

    let alphabet = ['1', '9', ' ', '-', '/', '?', '~', '%', 'X'];
    for field in ["year", "month", "date"] {
        for length in 0..=4u32 {
            for mut value in 0..alphabet.len().pow(length) {
                let mut chars = vec![' '; length as usize];
                for character in chars.iter_mut().rev() {
                    *character = alphabet[value % alphabet.len()];
                    value /= alphabet.len();
                }
                let raw = chars.into_iter().collect::<String>();
                check(field, &raw);
            }
        }
    }
}

#[test]
fn translated_editor_only_entries_use_english_editor_names() {
    let json = serde_json::json!([{
        "id": "editor-only",
        "type": "book",
        "title": "한국어 책",
        "title_en": "English book",
        "language": "ko",
        "editor": [{"literal": "홍길동 편집자"}],
        "author_en": [{"literal": "Hong Editor"}],
        "issued": {"date-parts": [[2024]]}
    }])
    .to_string();
    let entries = parse_bibliography(&json, BibliographyFormat::CslJson).unwrap();

    for style in [CitationStyle::Numeric, CitationStyle::AuthorYear] {
        for options in [
            BibliographyOptions {
                style,
                english_only: true,
                ..BibliographyOptions::default()
            },
            BibliographyOptions {
                style,
                korean_rule: KoreanReferenceRule::TranslatedAtEnd,
                ..BibliographyOptions::default()
            },
        ] {
            let resolved = resolve_citations("Earlier @editor-only.", &entries, &options, 0)
                .expect("translated editor-only citation should resolve");
            assert!(
                resolved.markdown.contains("Editor"),
                "translated {style:?} citation should use author_en for the editor: {}",
                resolved.markdown
            );
            assert!(!resolved.markdown.contains("홍길동 편집자"));
            let reference = resolved
                .references
                .iter()
                .find(|reference| reference.key == "editor-only")
                .unwrap();
            assert!(
                reference.text.contains("Hong Editor"),
                "translated {style:?} reference should use author_en for the editor: {}",
                reference.text
            );
            assert!(!reference.text.contains("홍길동 편집자"));
        }
    }
}

#[test]
fn bibtex_month_text_is_validated_before_biblatex_slices_it() {
    let source = "@book{month-panic, title = {A book}, year = {2024}, month = {1 999}}";
    let parsed =
        std::panic::catch_unwind(|| parse_bibliography(source, BibliographyFormat::BibTeX));

    assert!(
        parsed.is_ok(),
        "BibTeX month value 1 999 panicked while parsing"
    );
    assert!(
        matches!(
            parsed.unwrap(),
            Err(BibliographyError::BibTeXParse { detail })
                if detail.contains("month-panic") && detail.contains("month")
        ),
        "invalid month text should be refused with its entry key and field"
    );
}

#[test]
fn translated_editor_only_entries_require_author_en() {
    let json = serde_json::json!([{
        "id": "editor-only",
        "type": "book",
        "title": "한국어 책",
        "title_en": "English book",
        "language": "ko",
        "editor": [{"literal": "홍길동 편집자"}],
        "issued": {"date-parts": [[2024]]}
    }])
    .to_string();
    let entries = parse_bibliography(&json, BibliographyFormat::CslJson).unwrap();

    for style in [CitationStyle::Numeric, CitationStyle::AuthorYear] {
        for options in [
            BibliographyOptions {
                style,
                english_only: true,
                ..BibliographyOptions::default()
            },
            BibliographyOptions {
                style,
                korean_rule: KoreanReferenceRule::TranslatedAtEnd,
                ..BibliographyOptions::default()
            },
        ] {
            assert!(
                matches!(
                    resolve_citations("Earlier @editor-only.", &entries, &options, 0),
                    Err(hwp_convert::bib::BibliographyError::MissingEnglishField {
                        key,
                        field: "author_en",
                        ..
                    }) if key == "editor-only"
                ),
                "{style:?} translated editor-only entries require `author_en`"
            );
        }
    }
}

#[test]
fn missing_english_field_reports_first_citation_line_with_source_offset() {
    let json = serde_json::json!([{
        "id": "ko",
        "type": "article-journal",
        "title": "한국어 제목",
        "language": "ko",
        "author": [{"literal": "홍길동"}],
        "issued": {"date-parts": [[2024]]}
    }])
    .to_string();
    let entries = parse_bibliography(&json, BibliographyFormat::CslJson).unwrap();
    let error = resolve_citations(
        "\n\nFirst citation @ko.\n\nRepeated @ko.",
        &entries,
        &BibliographyOptions::default(),
        7,
    )
    .unwrap_err();

    let message = error.to_string();
    assert!(message.contains("`ko`"), "{message}");
    assert!(message.contains("`title_en`"), "{message}");
    assert!(
        message.contains("source line 10"),
        "missing English field should report the first citation's offset line: {message}"
    );
}

#[test]
fn translated_editor_only_bibtex_entries_use_english_editor_names() {
    let source = r#"@book{editor-only,
  title = {한국어 책},
  title_en = {English book},
  language = {ko},
  editor = {홍길동 편집자},
  author_en = {Hong Editor},
  year = {2024}
}"#;
    let entries = parse_bibliography(source, BibliographyFormat::BibTeX).unwrap();

    for style in [CitationStyle::Numeric, CitationStyle::AuthorYear] {
        for options in [
            BibliographyOptions {
                style,
                english_only: true,
                ..BibliographyOptions::default()
            },
            BibliographyOptions {
                style,
                korean_rule: KoreanReferenceRule::TranslatedAtEnd,
                ..BibliographyOptions::default()
            },
        ] {
            let resolved = resolve_citations("Earlier @editor-only.", &entries, &options, 0)
                .expect("translated editor-only citation should resolve");
            assert!(
                resolved.markdown.contains("Editor"),
                "translated {style:?} citation should use author_en for the editor: {}",
                resolved.markdown
            );
            assert!(!resolved.markdown.contains("홍길동 편집자"));
            let reference = resolved
                .references
                .iter()
                .find(|reference| reference.key == "editor-only")
                .unwrap();
            assert!(
                reference.text.contains("Editor"),
                "translated {style:?} reference should use author_en for the editor: {}",
                reference.text
            );
            assert!(!reference.text.contains("홍길동 편집자"));
        }
    }
}

#[test]
fn citation_keys_cannot_end_with_ascii_key_punctuation() {
    for key in [
        "key_", "key-", "key:", "key/", "key#", "key%", "key+", "key?", "key&", "key~",
    ] {
        let json = serde_json::json!([{
            "id": key,
            "type": "article-journal",
            "title": "A title"
        }])
        .to_string();
        assert!(
            matches!(
                parse_bibliography(&json, BibliographyFormat::CslJson),
                Err(hwp_convert::bib::BibliographyError::UnsupportedCitationKey { key: found })
                    if found == key
            ),
            "terminal punctuation should be rejected for key {key:?}"
        );
    }
}

#[test]
fn prefix_space_survives_tight_blockquote_marker() {
    for source in ["> [see\n>@en]", "> [see\n> @en]", "> [see\\\r\n>@en]"] {
        let result = resolve_citations(
            source,
            &sample_entries(),
            &BibliographyOptions::default(),
            0,
        )
        .unwrap();
        assert_eq!(
            result.markdown,
            format!("> {}", escape_expected_citation("[see 1]")),
            "{source:?}"
        );
    }
}

#[test]
fn suffix_space_survives_hard_break_after_key_or_locator() {
    for (source, expected) in [
        ("[@en\\\nand others]", "[1 and others]"),
        ("[@en, p. 4\\\r\nnote]", "[1, p. 4 note]"),
        ("[@en\nand others]", "[1 and others]"),
    ] {
        let result = resolve_citations(
            source,
            &sample_entries(),
            &BibliographyOptions::default(),
            0,
        )
        .unwrap();
        assert_eq!(
            result.markdown,
            escape_expected_citation(expected),
            "{source:?}"
        );
    }
}

#[test]
fn strike_across_key_is_refused_but_around_group_is_allowed() {
    assert_unsupported_bracketed_citation("[~~see @en~~]", 4, "en", 5);
    let result = resolve_citations(
        "~~[see @en]~~",
        &sample_entries(),
        &BibliographyOptions::default(),
        0,
    )
    .unwrap();
    assert_eq!(
        result.markdown,
        format!("~~{}~~", escape_expected_citation("[see 1]"))
    );
}

fn mixed_dates(source: &str) -> (String, Vec<String>) {
    let entries = parse_bibliography(
        r#"@article{u1,author={Dean, Dana},title={Alpha},journal={Journal}}
@article{u2,author={Dean, Dana},title={Beta},journal={Journal}}
@article{d,author={Dean, Dana},title={Dated},journal={Journal},year={2024}}"#,
        BibliographyFormat::BibTeX,
    )
    .unwrap();
    let options = BibliographyOptions {
        style: CitationStyle::AuthorYear,
        ..Default::default()
    };
    let result = resolve_citations(source, &entries, &options, 0).unwrap();
    (
        result.markdown,
        result.references.into_iter().map(|r| r.text).collect(),
    )
}

#[test]
fn undated_author_year_without_locator_has_date_term() {
    let (text, _) = mixed_dates("@u1 [@u1] [-@u1]");
    assert_eq!(
        text,
        escape_expected_citation("Dean (n.d.) (Dean, n.d.) (n.d.)")
    );
}

#[test]
fn undated_disambiguation_keeps_date_term_before_suffix_and_locator() {
    let (text, refs) = mixed_dates("[@u1, p. 4] [-@u1] @u1 [p. 5] @u2 [@u2] [-@u2, p. 9] [@d]");
    assert_eq!(
        refs,
        [
            "Dean, D. a. Alpha. Journal",
            "Dean, D. b. Beta. Journal",
            "Dean, D. 2024. Dated. Journal"
        ]
    );
    assert_eq!(
        text,
        escape_expected_citation(
            "(Dean, n.d.a, p. 4) (n.d.a) Dean (n.d.a, p. 5) Dean (n.d.b) (Dean, n.d.b) (n.d.b, p. 9) (Dean, 2024)"
        )
    );
}

#[test]
fn dated_citations_and_reference_list_are_stable() {
    let (text, refs) = mixed_dates("@d [@d, p. 4] [-@d]");
    assert_eq!(refs, ["Dean, D. 2024. Dated. Journal"]);
    assert_eq!(
        text,
        escape_expected_citation("Dean (2024) (Dean, 2024, p. 4) (2024)")
    );
}

#[test]
fn parser_emphasis_cannot_partially_expand_a_bracketed_group() {
    let entries = sample_entries();
    for source in ["[see ____@en____]", r"[see \___@en___]", "[see __@en___]"] {
        let result = resolve_citations(source, &entries, &BibliographyOptions::default(), 4);
        assert!(
            matches!(&result, Err(BibliographyError::UnsupportedCitationForm { key, line: 5 }) if key == "en"),
            "{source:?}: {result:?}"
        );
    }
}

#[test]
fn unmatched_tilde_runs_preserve_literal_text() {
    let entries = sample_entries();
    for source in ["~~@en~", "~@en~~", "[see ~~@en~]", "[see ~@en~~]"] {
        let result =
            resolve_citations(source, &entries, &BibliographyOptions::default(), 0).unwrap();
        assert_eq!(result.markdown, source);
        assert!(result.used_keys.is_empty());
    }
}

#[test]
fn parser_delimiters_keep_resolved_and_literal_siblings_separate() {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
    let entries = sample_entries();
    let options = BibliographyOptions::default();
    let resolve = |s: &str| resolve_citations(s, &entries, &options, 0);
    let expanded = resolve("@en").unwrap().markdown;
    for marker in ["_", "~"] {
        for left in 1..=5 {
            for right in 1..=5 {
                for escape in ["", "\\"] {
                    let before = format!("{escape}{}", marker.repeat(left));
                    let after = marker.repeat(right);
                    let source =
                        format!("한 {before}@en{after} and `@en` [@en](url) ![@en](img) @en");
                    let mut depth = 0;
                    let mut formatted = false;
                    let key = source.find("@en").unwrap();
                    for (event, range) in
                        Parser::new_ext(&source, Options::ENABLE_STRIKETHROUGH).into_offset_iter()
                    {
                        match event {
                            Event::Start(Tag::Emphasis | Tag::Strong | Tag::Strikethrough) => {
                                depth += 1
                            }
                            Event::End(
                                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough,
                            ) => depth -= 1,
                            Event::Text(_) if range.contains(&key) => {
                                formatted = depth > 0 && range.start == key;
                                break;
                            }
                            _ => (),
                        }
                    }
                    let result = resolve(&source).unwrap();
                    let first = if formatted { &expanded } else { "@en" };
                    assert_eq!(
                        result.markdown,
                        format!(
                            "한 {before}{first}{after} and `@en` [@en](url) ![@en](img) {expanded}"
                        ),
                        "{source:?}"
                    );
                    assert_eq!(result.used_keys, ["en"]);
                    let group = format!("[see {before}@en{after}]");
                    let outcome = resolve(&group);
                    if formatted {
                        assert!(
                            matches!(&outcome, Err(BibliographyError::UnsupportedCitationForm { key, line: 1 }) if key == "en"),
                            "{group:?}: {outcome:?}"
                        );
                    } else {
                        assert_eq!(outcome.unwrap().markdown, group);
                    }
                }
            }
        }
    }
}
