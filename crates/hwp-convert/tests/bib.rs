use hwp_convert::bib::{
    BibliographyFormat, BibliographyOptions, CitationStyle, KoreanReferenceRule,
    parse_bibliography, render_references, resolve_citations,
};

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
                "[1] Hong Gil-dong. 2024. Korean Title. Korean Journal (in Korean)",
                "Hong Gil-dong. 2024. Korean Title. Korean Journal",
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
                    "[1] Hong Gil-dong. 2024. Korean Title. Korean Journal (in Korean)",
                ],
                (CitationStyle::AuthorYear, false) => vec![
                    author_year_korean,
                    "Adams, A., Baker, B. 2023. English Article. Journal",
                ],
                (CitationStyle::AuthorYear, true) => vec![
                    "Adams, A., Baker, B. 2023. English Article. Journal",
                    "Hong Gil-dong. 2024. Korean Title. Korean Journal",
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
    assert!(references[0].text.contains("Hong Gil-dong"));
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
            citation.markdown.contains("et al."),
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
