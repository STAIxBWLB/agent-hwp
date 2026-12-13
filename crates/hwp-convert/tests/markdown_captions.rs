use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use hwp_convert::from_markdown::{
    CaptionEnglishLayout, PaperHeadingNumberingPattern, PaperMarkupOptions,
    from_paper_manuscript_blocks_report, from_paper_manuscript_blocks_report_with_math,
};
use hwp_model::{CaptionSide, Control, HwpChar, ctrl_char};

struct TempImageDir(PathBuf);

static NEXT_TEMP_IMAGE_DIR: AtomicU64 = AtomicU64::new(0);

impl TempImageDir {
    fn new() -> Self {
        let nonce = NEXT_TEMP_IMAGE_DIR.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "agent-hwp-paper-caption-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir(&path).expect("create temporary image directory");
        Self(path)
    }

    fn write_png(&self) {
        let image = image::RgbaImage::from_pixel(1, 1, image::Rgba([255, 0, 0, 255]));
        image.save(self.0.join("figure.png")).unwrap();
    }
}

impl Drop for TempImageDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn markup<'a>(
    labels: &'a HashMap<String, String>,
    placements: &'a HashMap<String, CaptionSide>,
    number_by_section: bool,
) -> PaperMarkupOptions<'a> {
    markup_with_native_numbers(labels, placements, number_by_section, false)
}

fn markup_with_native_numbers<'a>(
    labels: &'a HashMap<String, String>,
    placements: &'a HashMap<String, CaptionSide>,
    number_by_section: bool,
    native_caption_numbers: bool,
) -> PaperMarkupOptions<'a> {
    PaperMarkupOptions {
        caption_labels: labels,
        caption_placements: placements,
        caption_en_layout: CaptionEnglishLayout::NextLine,
        number_by_section,
        native_caption_numbers,
        section_numbering: None,
        source_line_offset: 0,
    }
}

fn caption_controls(
    document: &hwp_model::Document,
) -> (Vec<&hwp_model::Caption>, Vec<&hwp_model::Caption>) {
    let mut figures = Vec::new();
    let mut tables = Vec::new();
    for control in document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .flat_map(|paragraph| &paragraph.controls)
    {
        match control {
            Control::Picture(picture) => {
                if let Some(caption) = &picture.caption {
                    figures.push(caption);
                }
            }
            Control::Table(table) => {
                if let Some(caption) = &table.caption {
                    tables.push(caption);
                }
            }
            _ => {}
        }
    }
    (figures, tables)
}

#[test]
fn paper_labels_number_objects_and_replace_every_reference_with_native_captions() {
    let images = TempImageDir::new();
    images.write_png();
    let markdown = "# Method {#sec:method}\n\nSee @sec:method, @fig:one, @fig:two, @fig:three, @tbl:first, @tbl:second, @eq:first, and @eq:second.\n\n![One](figure.png){#fig:one}\n\n![Two](figure.png){#fig:two}\n\n![Three](figure.png){#fig:three}\n\n| Item | Value |\n| --- | --- |\n| A | 1 |\n\nTable: First {#tbl:first}\n\n| Item | Value |\n| --- | --- |\n| B | 2 |\nTable: Second {#tbl:second}\n\n$$x = 1$$ {#eq:first}\n\n$$y = 2$$ {#eq:second}\n";
    let labels = HashMap::from([
        ("figure".to_owned(), "<Fig. {n}>".to_owned()),
        ("table".to_owned(), "<Table {n}>".to_owned()),
        ("equation".to_owned(), "({n})".to_owned()),
        ("section".to_owned(), "§{n}".to_owned()),
    ]);
    let placements = HashMap::new();
    let (document, warnings, equation_numbers, _) = from_paper_manuscript_blocks_report_with_math(
        markdown,
        &hwp_convert::MarkdownImportOptions {
            base_dir: Some(&images.0),
            ..Default::default()
        },
        &markup(&labels, &placements, false),
    )
    .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(equation_numbers.len(), 2);

    let text = document.plain_text();
    for label in [
        "§1",
        "<Fig. 1>",
        "<Fig. 2>",
        "<Fig. 3>",
        "<Table 1>",
        "<Table 2>",
        "(1)",
        "(2)",
    ] {
        assert!(text.contains(label), "missing {label:?} in {text:?}");
    }
    assert!(!text.contains("@fig:") && !text.contains("@tbl:") && !text.contains("@eq:"));
    assert!(!text.contains("@sec:"));

    let (figures, tables) = caption_controls(&document);
    assert_eq!(figures.len(), 3);
    assert_eq!(tables.len(), 2);
    assert!(
        figures
            .iter()
            .all(|caption| caption.side == CaptionSide::Bottom)
    );
    assert!(
        tables
            .iter()
            .all(|caption| caption.side == CaptionSide::Top)
    );
    assert!(figures.iter().enumerate().all(|(index, caption)| {
        caption.paragraphs[0]
            .own_text()
            .contains(&format!("<Fig. {}>", index + 1))
    }));
    assert!(tables.iter().enumerate().all(|(index, caption)| {
        caption.paragraphs[0]
            .own_text()
            .contains(&format!("<Table {}>", index + 1))
    }));

    let numbered = document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .find(|paragraph| {
            paragraph.own_text().contains("(1)")
                && paragraph.controls.iter().any(|control| matches!(
                    control,
                    Control::Generic(generic)
                        if generic.equation.as_ref().is_some_and(|equation| equation.script == "x = 1" && !equation.inline)
                ))
        })
        .expect("equation number paragraph");
    assert!(numbered.chars.iter().any(|character| matches!(
        character,
        HwpChar::InlineCtrl {
            code: ctrl_char::TAB,
            ..
        }
    )));
    assert_ne!(numbered.style.0, u16::MAX);
    assert_eq!(numbered.own_text(), "\t(1)");
}

#[test]
fn native_caption_atno_controls_use_figure_and_table_kinds_and_numbers() {
    let images = TempImageDir::new();
    images.write_png();
    let markdown = "![Figure one](figure.png){#fig:one}\n\n![Figure two](figure.png){#fig:two}\n\n![Figure three](figure.png){#fig:three}\n\n| Item | Value |\n| --- | --- |\n| A | 1 |\nTable: Table one {#tbl:one}\n\n| Item | Value |\n| --- | --- |\n| B | 2 |\nTable: Table two {#tbl:two}\n";
    let labels = HashMap::from([
        ("figure".to_owned(), "<Fig. {n}>".to_owned()),
        ("table".to_owned(), "<Table {n}>".to_owned()),
    ]);
    let placements = HashMap::new();
    let (document, warnings, equation_numbers) = from_paper_manuscript_blocks_report(
        markdown,
        &hwp_convert::MarkdownImportOptions {
            base_dir: Some(&images.0),
            ..Default::default()
        },
        &markup_with_native_numbers(&labels, &placements, false, true),
    )
    .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(equation_numbers.is_empty());

    let (figures, tables) = caption_controls(&document);
    assert_eq!(figures.len(), 3);
    assert_eq!(tables.len(), 2);
    for (captions, kind, expected_numbers, prefix) in [
        (&figures, 3u32, vec![1u16, 2, 3], "<Fig. "),
        (&tables, 4u32, vec![1u16, 2], "<Table "),
    ] {
        for (caption, expected_number) in captions.iter().zip(expected_numbers) {
            let atno = caption.paragraphs[0]
                .controls
                .iter()
                .find_map(|control| match control {
                    Control::Generic(generic) if generic.ctrl_id == *b"atno" => {
                        Some(generic.data.as_slice())
                    }
                    _ => None,
                })
                .expect("caption has a native atno control");
            assert_eq!(atno.len(), 12, "atno payload: {atno:?}");
            assert_eq!(u32::from_le_bytes(atno[0..4].try_into().unwrap()), kind);
            assert_eq!(
                u16::from_le_bytes(atno[4..6].try_into().unwrap()),
                expected_number
            );
            assert_eq!(&atno[6..], &[0; 6]);

            let paragraph = &caption.paragraphs[0];
            let index = paragraph
                .chars
                .iter()
                .position(|character| matches!(character, HwpChar::ExtCtrl { code: 18, ctrl_id, .. } if ctrl_id == b"atno"))
                .expect("caption number occupies a native control character");
            let text_before = paragraph.chars[..index]
                .iter()
                .filter_map(|character| match character {
                    HwpChar::Text(character) => Some(*character),
                    _ => None,
                })
                .collect::<String>();
            assert_eq!(text_before, prefix);
            assert!(matches!(
                paragraph.chars.get(index + 1),
                Some(HwpChar::Text('>'))
            ));
        }
    }
}

#[test]
fn native_caption_numbers_fall_back_for_section_and_unsafe_labels() {
    let images = TempImageDir::new();
    images.write_png();
    let cases = [
        (true, "<Fig. {n}>", "number_by_section"),
        (false, "Figure", "exactly one {n}"),
        (false, "Figure {n}/{n}", "exactly one {n}"),
    ];
    for (number_by_section, label, warning_fragment) in cases {
        let labels = HashMap::from([
            ("figure".to_owned(), label.to_owned()),
            ("table".to_owned(), "<Table {n}>".to_owned()),
        ]);
        let placements = HashMap::new();
        let (document, warnings, _) = from_paper_manuscript_blocks_report(
            "![Figure caption](figure.png){#fig:one}\n",
            &hwp_convert::MarkdownImportOptions {
                base_dir: Some(&images.0),
                ..Default::default()
            },
            &markup_with_native_numbers(&labels, &placements, number_by_section, true),
        )
        .unwrap();
        let (figures, _) = caption_controls(&document);
        let paragraph = &figures[0].paragraphs[0];
        assert!(
            paragraph.own_text().contains(&label.replace("{n}", "1")),
            "typed caption should retain the configured label: {:?}",
            paragraph.own_text()
        );
        assert!(!paragraph.controls.iter().any(
            |control| matches!(control, Control::Generic(generic) if generic.ctrl_id == *b"atno")
        ));
        assert!(
            warnings
                .iter()
                .any(|warning| warning.contains(warning_fragment)),
            "expected warning containing {warning_fragment:?}: {warnings:?}"
        );
    }
}

#[test]
fn paper_map_overrides_caption_sides_and_section_numbering() {
    let images = TempImageDir::new();
    images.write_png();
    let labels = HashMap::from([("figure".to_owned(), "Fig. {n}".to_owned())]);
    let placements = HashMap::from([
        ("figure".to_owned(), CaptionSide::Top),
        ("table".to_owned(), CaptionSide::Bottom),
    ]);
    let markdown = "# First {#sec:first}\n\n![One](figure.png){#fig:one}\n\n# Second {#sec:second}\n\n![Two](figure.png){#fig:two}\n";
    let (document, _, equation_numbers) = from_paper_manuscript_blocks_report(
        markdown,
        &hwp_convert::MarkdownImportOptions {
            base_dir: Some(&images.0),
            ..Default::default()
        },
        &markup(&labels, &placements, true),
    )
    .unwrap();
    assert!(equation_numbers.is_empty());
    let (figures, _) = caption_controls(&document);
    assert_eq!(figures.len(), 2);
    assert_eq!(figures[0].side, CaptionSide::Top);
    assert_eq!(figures[1].side, CaptionSide::Top);
    let text = document.plain_text();
    assert!(text.contains("Fig. 1-1"), "{text:?}");
    assert!(text.contains("Fig. 2-1"), "{text:?}");
}

#[test]
fn section_references_follow_template_numbering_for_atx_and_setext_headings() {
    let markdown = "## Earlier {#sec:earlier}\n\n# Chapter {#sec:chapter}\n\n## Results {#sec:results}\n\nThird {#sec:setext}\n=====\n\nSee @sec:chapter, @sec:results, @sec:setext, and @sec:earlier.\n";
    let labels = HashMap::from([("section".to_owned(), "{n}".to_owned())]);
    let placements = HashMap::new();
    let mut options = markup(&labels, &placements, false);
    options.section_numbering = Some([
        Some(PaperHeadingNumberingPattern {
            separator: '.',
            depth: 1,
            suffix: None,
        }),
        Some(PaperHeadingNumberingPattern {
            separator: '.',
            depth: 2,
            suffix: None,
        }),
        None,
        None,
    ]);
    let (document, warnings, equation_numbers) = from_paper_manuscript_blocks_report(
        markdown,
        &hwp_convert::MarkdownImportOptions::default(),
        &options,
    )
    .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(equation_numbers.is_empty());
    let text = document.plain_text();
    assert!(text.contains("See 1, 1.1, 2, and 1.1."), "{text:?}");

    options.section_numbering = Some([None; 4]);
    let (document, warnings, _) = from_paper_manuscript_blocks_report(
        markdown,
        &hwp_convert::MarkdownImportOptions::default(),
        &options,
    )
    .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let text = document.plain_text();
    assert!(
        text.contains("See Chapter, Results, Third, and Earlier."),
        "{text:?}"
    );
    assert!(!text.contains("1-1"), "{text:?}");
}

#[test]
fn latex_math_imports_native_equations_and_keeps_paper_equation_labels_independent() {
    let labels = HashMap::from([("equation".to_owned(), "({n})".to_owned())]);
    let placements = HashMap::new();
    let markdown = "Inline $x^2$.\n\n$$\\frac{a}{b}$$ {#eq:energy}\n\nSee @eq:energy.\n";
    let (document, warnings, equation_numbers, conversions) =
        hwp_convert::from_markdown::from_paper_manuscript_blocks_report_with_math(
            markdown,
            &hwp_convert::MarkdownImportOptions {
                math_mode: hwp_convert::MathMode::Latex,
                ..Default::default()
            },
            &markup(&labels, &placements, false),
        )
        .unwrap();

    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(equation_numbers.len(), 1);
    assert_eq!(conversions.len(), 2);
    assert_eq!(conversions[0].source_latex, "x^2");
    assert!(conversions[0].inline);
    assert_eq!(conversions[1].source_latex, r"\frac{a}{b}");
    assert!(!conversions[1].inline);
    let equations = document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .flat_map(|paragraph| &paragraph.controls)
        .filter_map(|control| match control {
            Control::Generic(generic) => generic.equation.as_deref(),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(equations.len(), 2);
    assert_eq!(equations[0].script, "x^{2}");
    assert!(equations[0].inline);
    assert_eq!(equations[1].script, "{a} over {b}");
    assert!(!equations[1].inline);
    let text = document.plain_text();
    assert!(text.contains("(1)"), "{text:?}");
    assert!(!text.contains("@eq:energy"), "{text:?}");
    assert!(
        document.sections[0].paragraphs[equation_numbers[0] + 1]
            .own_text()
            .contains("See (1)"),
        "the equation marker must not leave a whitespace-only paragraph"
    );
}

#[test]
fn consecutive_labeled_display_equations_keep_their_own_numbers() {
    let labels = HashMap::from([("equation".to_owned(), "({n})".to_owned())]);
    let placements = HashMap::new();
    let markdown = "$$a$$ {#eq:first}\n$$b$$ {#eq:second}\n\nSee @eq:first and @eq:second.\n";
    let (document, warnings, equation_numbers, _) = from_paper_manuscript_blocks_report_with_math(
        markdown,
        &hwp_convert::MarkdownImportOptions::default(),
        &markup(&labels, &placements, false),
    )
    .unwrap();

    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(equation_numbers.len(), 2);
    for (index, (expected_script, expected_number)) in
        equation_numbers.iter().zip([("a", "(1)"), ("b", "(2)")])
    {
        let paragraph = &document.sections[0].paragraphs[*index];
        assert!(paragraph.controls.iter().any(|control| matches!(
            control,
            Control::Generic(generic)
                if generic.equation.as_ref().is_some_and(|equation| {
                    !equation.inline && equation.script == expected_script
                })
        )));
        assert!(
            paragraph
                .own_text()
                .ends_with(&format!("\t{expected_number}")),
            "{:?}",
            paragraph.own_text()
        );
    }
    assert!(document.plain_text().contains("See (1) and (2)."));
}

#[test]
fn ordinary_markdown_keeps_dollar_currency_literal() {
    let markdown = "Budget range: US$5-$10.\n";
    let (document, warnings) = hwp_convert::from_markdown::from_markdown_report(
        markdown,
        &hwp_convert::MarkdownImportOptions::default(),
    )
    .unwrap();

    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(document.plain_text().contains("US$5-$10"));
    assert!(
        !document
            .sections
            .iter()
            .flat_map(|s| &s.paragraphs)
            .any(|p| {
                p.controls.iter().any(|control| {
                    matches!(
                        control,
                        Control::Generic(generic) if generic.equation.is_some()
                    )
                })
            })
    );
}

#[test]
fn math_in_image_alt_stays_text_and_heading_numbers_precede_math() {
    let images = TempImageDir::new();
    images.write_png();
    let markdown = "## $x^2$ Heading\n\n![Plot of $y^2$](figure.png)\n";
    let (document, warnings, conversions) =
        hwp_convert::from_markdown::from_markdown_report_with_math(
            markdown,
            &hwp_convert::MarkdownImportOptions {
                base_dir: Some(&images.0),
                math_mode: hwp_convert::MathMode::Latex,
                ..Default::default()
            },
        )
        .unwrap();

    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(conversions.len(), 1);
    assert_eq!(conversions[0].source_latex, "x^2");
    let equations = document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .flat_map(|paragraph| &paragraph.controls)
        .filter_map(|control| match control {
            Control::Generic(generic) => generic.equation.as_deref(),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        equations.len(),
        1,
        "image alt math must not emit an equation"
    );
    assert_eq!(equations[0].script, "x^{2}");

    let heading = document.sections[0]
        .paragraphs
        .iter()
        .find(|paragraph| {
            paragraph.controls.iter().any(|control| {
                matches!(
                    control,
                    Control::Generic(generic)
                        if generic.equation.as_ref().is_some_and(|equation| equation.inline)
                )
            })
        })
        .expect("math heading paragraph");
    let equation_position = heading
        .chars
        .iter()
        .position(|character| {
            matches!(
                character,
                HwpChar::ExtCtrl { ctrl_id, .. } if *ctrl_id == *b"eqed"
            )
        })
        .expect("equation control marker");
    let text_before_equation = heading.chars[..equation_position]
        .iter()
        .filter_map(|character| match character {
            HwpChar::Text(character) => Some(*character),
            _ => None,
        })
        .collect::<String>();
    assert!(
        text_before_equation.starts_with("1-1. "),
        "{text_before_equation:?}"
    );
}

#[test]
fn display_math_stays_anchored_without_splitting_headings_or_list_items() {
    let markdown = "# Heading before $$x = 1$$ after\n\n1. Solve $$y = 2$$ for y\n";
    let (document, warnings, conversions) =
        hwp_convert::from_markdown::from_markdown_report_with_math(
            markdown,
            &hwp_convert::MarkdownImportOptions {
                math_mode: hwp_convert::MathMode::HwpScript,
                ..Default::default()
            },
        )
        .unwrap();

    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(
        conversions.is_empty(),
        "HWP script mode does not convert scripts"
    );
    let equation_paragraphs = document.sections[0]
        .paragraphs
        .iter()
        .filter_map(|paragraph| {
            paragraph.controls.iter().find_map(|control| match control {
                Control::Generic(generic) => generic
                    .equation
                    .as_deref()
                    .map(|equation| (paragraph, equation)),
                _ => None,
            })
        })
        .collect::<Vec<_>>();
    assert_eq!(equation_paragraphs.len(), 2);

    for (paragraph, equation, before, after) in [
        (
            equation_paragraphs[0].0,
            equation_paragraphs[0].1,
            "Heading before",
            "after",
        ),
        (
            equation_paragraphs[1].0,
            equation_paragraphs[1].1,
            "Solve",
            "for y",
        ),
    ] {
        let text = paragraph.own_text();
        assert!(text.contains(before), "{text:?}");
        assert!(text.contains(after), "{text:?}");
        assert!(
            !equation.inline,
            "display syntax should remain marked as block"
        );
        assert!(
            equation
                .placement
                .as_ref()
                .is_some_and(|placement| placement.treat_as_char),
            "display equations must be anchored: {equation:?}"
        );
    }
}

#[test]
fn malformed_labeled_display_math_cannot_steal_a_previous_equation_number() {
    let labels = HashMap::from([("equation".to_owned(), "({n})".to_owned())]);
    let placements = HashMap::new();
    let markdown = "$$a$$\n\n$$\n\n$$ {#eq:split}\n";
    let error = hwp_convert::from_markdown::from_paper_manuscript_blocks_report_with_math(
        markdown,
        &hwp_convert::MarkdownImportOptions::default(),
        &markup(&labels, &placements, false),
    )
    .unwrap_err();

    assert!(error.contains("eq:split"), "{error}");
    assert!(error.contains("source line 5"), "{error}");
    assert!(
        error.contains("complete parsed `$$...$$` display block"),
        "{error}"
    );
}

#[test]
fn display_math_keeps_markdown_table_cell_boundaries() {
    let markdown = "| left | right |\n| --- | --- |\n| a | b $$x$$ c |\n| $$y$$ | tail |\n";
    let (document, warnings, conversions) =
        hwp_convert::from_markdown::from_markdown_report_with_math(
            markdown,
            &hwp_convert::MarkdownImportOptions::default(),
        )
        .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(
        conversions.is_empty(),
        "HWP script mode does not convert scripts"
    );

    let table = document.sections[0]
        .paragraphs
        .iter()
        .flat_map(|paragraph| &paragraph.controls)
        .find_map(|control| match control {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("Markdown table");
    assert_eq!(table.rows, 3);
    assert_eq!(table.cols, 2);
    assert_eq!(table.row_cell_counts, [2, 2, 2]);
    assert_eq!(table.cells.len(), 6);
    assert!(table.cells.iter().all(|cell| cell.paragraphs.len() == 1));

    for (row, column, expected_script) in [(1, 1, "x"), (2, 0, "y")] {
        let cell = table
            .cells
            .iter()
            .find(|cell| cell.row == row && cell.col == column)
            .expect("equation cell");
        assert!(cell.paragraphs[0].controls.iter().any(|control| matches!(
            control,
            Control::Generic(generic)
                if generic.equation.as_ref().is_some_and(|equation| {
                    !equation.inline && equation.script == expected_script
                })
        )));
    }
}

#[test]
fn latex_math_reports_unsupported_command_at_original_source_line() {
    let error = hwp_convert::from_markdown::from_markdown_report_with_math(
        r#"# Title

$x + \unknown$
"#,
        &hwp_convert::MarkdownImportOptions {
            math_mode: hwp_convert::MathMode::Latex,
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(error.contains(r"\unknown"), "{error}");
    assert!(error.contains("source line 3"), "{error}");
}

#[test]
fn hwp_math_mode_keeps_the_hancom_script_source_unchanged() {
    let (document, warnings, conversions) =
        hwp_convert::from_markdown::from_markdown_report_with_math(
            "$a over b$",
            &hwp_convert::MarkdownImportOptions::default(),
        )
        .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(conversions.is_empty());
    let equation = document.sections[0].paragraphs[0]
        .controls
        .iter()
        .find_map(|control| match control {
            Control::Generic(generic) => generic.equation.as_deref(),
            _ => None,
        })
        .expect("native equation control");
    assert_eq!(equation.script, "a over b");
}

#[test]
fn duplicate_paper_label_reports_first_definition_and_rename_action() {
    let markdown = "# First {#sec:duplicate}\n\n# Second {#sec:duplicate}\n";
    let labels = HashMap::new();
    let placements = HashMap::new();
    let error = from_paper_manuscript_blocks_report(
        markdown,
        &hwp_convert::MarkdownImportOptions::default(),
        &markup(&labels, &placements, false),
    )
    .unwrap_err();

    assert!(
        error.contains("duplicate label sec:duplicate at source line 3"),
        "{error}"
    );
    assert!(error.contains("first defined at source line 1"), "{error}");
    assert!(error.contains("Rename one of the labels"), "{error}");
}

#[test]
fn equation_numbers_stay_in_their_quote_and_list_paragraphs() {
    let markdown = "> $$x = 1$$ {#eq:quoted}\n> quoted continuation\n\n- $$y = 2$$ {#eq:listed}\n- list continuation\n";
    let labels = HashMap::from([("equation".to_owned(), "({n})".to_owned())]);
    let placements = HashMap::new();
    let (document, warnings, equation_paragraphs, _) =
        from_paper_manuscript_blocks_report_with_math(
            markdown,
            &hwp_convert::MarkdownImportOptions::default(),
            &markup(&labels, &placements, false),
        )
        .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(equation_paragraphs.len(), 2);
    for (index, expected) in equation_paragraphs.iter().zip(["(1)", "(2)"]) {
        let paragraph = &document.sections[0].paragraphs[*index];
        assert!(
            paragraph.controls.iter().any(|control| matches!(
                control,
                Control::Generic(generic)
                    if generic.equation.as_ref().is_some_and(|equation| !equation.inline)
            )),
            "{:?}",
            paragraph.controls
        );
        assert!(
            paragraph.own_text().contains(expected),
            "{:?}",
            paragraph.own_text()
        );
        assert!(paragraph.chars.iter().any(|character| matches!(
            character,
            HwpChar::InlineCtrl {
                code: ctrl_char::TAB,
                ..
            }
        )));
        assert!(
            paragraph.own_text().ends_with(&format!("\t{expected}")),
            "equation number should end the paragraph: {:?}",
            paragraph.own_text()
        );
    }
}

#[test]
fn figure_events_keep_caption_queues_aligned_and_parse_each_same_line_label() {
    let images = TempImageDir::new();
    images.write_png();
    let markdown = "`![inline code](missing-inline.png)`\n\n    ![indented code](missing-indented.png)\n\n<!-- ![comment](missing-comment.png) -->\n\n![Reference image][photo] ![First](figure.png){#fig:first} ![Second](figure.png){#fig:second}\n\n[photo]: figure.png\n\nSee @fig:first and @fig:second.\n";
    let labels = HashMap::from([("figure".to_owned(), "<Fig. {n}>".to_owned())]);
    let placements = HashMap::new();
    let (document, warnings, equation_numbers) = from_paper_manuscript_blocks_report(
        markdown,
        &hwp_convert::MarkdownImportOptions {
            base_dir: Some(&images.0),
            ..Default::default()
        },
        &markup(&labels, &placements, false),
    )
    .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(equation_numbers.is_empty());
    let (figures, _) = caption_controls(&document);
    assert_eq!(figures.len(), 2);
    assert!(figures[0].paragraphs[0].own_text().contains("<Fig. 1>"));
    assert!(figures[1].paragraphs[0].own_text().contains("<Fig. 2>"));
    let text = document.plain_text();
    assert!(text.contains("See <Fig. 1> and <Fig. 2>."), "{text:?}");
    assert!(!text.contains("{#fig:first}") && !text.contains("{#fig:second}"));
}

#[test]
fn resolved_html_like_labels_at_line_start_remain_manuscript_text() {
    let images = TempImageDir::new();
    images.write_png();
    let markdown = "| Item | Value |\n| --- | --- |\n| A | 1 |\n\nTable: Result {#tbl:result}\n\n![Architecture](figure.png){#fig:arch}\n\nSee\n@tbl:result starts this continuation.\n\n- @fig:arch starts a list item.\n";
    let labels = HashMap::from([
        ("figure".to_owned(), "<Fig. {n}>".to_owned()),
        ("table".to_owned(), "<Table {n}>".to_owned()),
    ]);
    let placements = HashMap::new();
    let (document, warnings, equation_numbers) = from_paper_manuscript_blocks_report(
        markdown,
        &hwp_convert::MarkdownImportOptions {
            base_dir: Some(&images.0),
            ..Default::default()
        },
        &markup(&labels, &placements, false),
    )
    .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(equation_numbers.is_empty());
    let text = document.plain_text();
    assert!(
        text.contains("See <Table 1> starts this continuation."),
        "{text:?}"
    );
    assert!(text.contains("<Fig. 1> starts a list item."), "{text:?}");
}

#[test]
fn undefined_paper_reference_reports_the_original_source_line() {
    let labels = HashMap::new();
    let placements = HashMap::new();
    let error = from_paper_manuscript_blocks_report(
        "First paragraph.\n\n@fig:missing\n",
        &hwp_convert::MarkdownImportOptions::default(),
        &markup(&labels, &placements, false),
    )
    .unwrap_err();
    assert!(error.contains("fig:missing"), "{error}");
    assert!(error.contains("line 3"), "{error}");
}

#[test]
fn email_addresses_and_csl_citations_pass_through_unchanged() {
    let labels = HashMap::new();
    let placements = HashMap::new();
    let manuscript = "Contact researcher@example.org. Cite [@key] and mention @key.\n";
    let (document, warnings, equation_numbers) = from_paper_manuscript_blocks_report(
        manuscript,
        &hwp_convert::MarkdownImportOptions::default(),
        &markup(&labels, &placements, false),
    )
    .expect("email and non-crossref citations are not paper references");

    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(equation_numbers.is_empty());
    let text = document.plain_text();
    for literal in ["researcher@example.org", "[@key]", "@key"] {
        assert!(text.contains(literal), "{literal:?} changed in {text:?}");
    }
}

#[test]
fn caption_queues_follow_parsed_images_and_tables() {
    let images = TempImageDir::new();
    images.write_png();
    let markdown = "Footnote[^note].\n\n[^note]: ![Footnote image](figure.png)\n\n`![Inline code](figure.png){#fig:fake}`\n\n    ![Indented code](figure.png){#fig:also_fake}\n\n![Unlabeled](figure.png)\n\n![Reference figure][arch]{#fig:reference}\n\n[arch]: figure.png\n\n![Second](figure.png){#fig:second}\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\n> | Item | Value |\n> | --- | --- |\n> | A | 1 |\nTable: Quoted table {#tbl:quoted}\n";
    let labels = HashMap::from([
        ("figure".to_owned(), "Fig. {n}".to_owned()),
        ("table".to_owned(), "Table {n}".to_owned()),
    ]);
    let placements = HashMap::new();
    let (document, warnings, equation_numbers) = from_paper_manuscript_blocks_report(
        markdown,
        &hwp_convert::MarkdownImportOptions {
            base_dir: Some(&images.0),
            ..Default::default()
        },
        &markup(&labels, &placements, false),
    )
    .expect("only parser-recognized images and tables receive captions");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(equation_numbers.is_empty());

    let text = document.plain_text();
    assert!(text.contains("Fig. 1"), "{text:?}");
    assert!(text.contains("Fig. 2"), "{text:?}");
    assert!(text.contains("Table 1"), "{text:?}");
    assert!(!text.contains("@fig:"), "{text:?}");
    let (figures, tables) = caption_controls(&document);
    assert_eq!(figures.len(), 2);
    assert_eq!(tables.len(), 1);
    assert!(
        figures[0].paragraphs[0]
            .own_text()
            .contains("Fig. 1 Reference figure")
    );
    assert!(
        figures[1].paragraphs[0]
            .own_text()
            .contains("Fig. 2 Second")
    );
    assert!(
        tables[0].paragraphs[0]
            .own_text()
            .contains("Table 1 Quoted table")
    );
}

#[test]
fn paper_references_in_code_and_html_contexts_are_ignored() {
    let images = TempImageDir::new();
    images.write_png();
    let markdown = "![Known](figure.png){#fig:known}\n\nNarrative @fig:known: then @fig:known-.\n\n    @fig:missing\n\n<!-- @fig:missing -->\n\n`` `@fig:missing` ``\n";
    let labels = HashMap::from([("figure".to_owned(), "Fig. {n}".to_owned())]);
    let placements = HashMap::new();
    let (document, warnings, equation_numbers) = from_paper_manuscript_blocks_report(
        markdown,
        &hwp_convert::MarkdownImportOptions {
            base_dir: Some(&images.0),
            ..Default::default()
        },
        &markup(&labels, &placements, false),
    )
    .expect("references in code and HTML do not produce undefined-reference errors");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(equation_numbers.is_empty());
    let text = document.plain_text();
    assert!(text.contains("Narrative Fig. 1: then Fig. 1-."), "{text:?}");
    assert!(text.contains("@fig:missing"), "{text:?}");
}

#[test]
fn caption_references_resolve_after_all_labels_are_known() {
    let images = TempImageDir::new();
    images.write_png();
    let markdown = "# Scope {#sec:scope}\n\n![See @tbl:later](figure.png){#fig:first}\n\n| Item | Value |\n| --- | --- |\n| A | 1 |\nTable: See @fig:first and @sec:scope {#tbl:later}\n";
    let labels = HashMap::from([
        ("figure".to_owned(), "Fig. {n}".to_owned()),
        ("table".to_owned(), "Table {n}".to_owned()),
        ("section".to_owned(), "§{n}".to_owned()),
    ]);
    let placements = HashMap::new();
    let (document, warnings, equation_numbers) = from_paper_manuscript_blocks_report(
        markdown,
        &hwp_convert::MarkdownImportOptions {
            base_dir: Some(&images.0),
            ..Default::default()
        },
        &markup_with_native_numbers(&labels, &placements, false, true),
    )
    .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(equation_numbers.is_empty());
    let (figures, tables) = caption_controls(&document);
    assert!(figures[0].paragraphs[0].own_text().contains("See Table 1"));
    assert!(
        tables[0].paragraphs[0]
            .own_text()
            .contains("See Fig. 1 and §1")
    );
    assert!(figures[0].paragraphs[0].controls.iter().any(
        |control| matches!(control, Control::Generic(generic) if generic.ctrl_id == *b"atno")
    ));
    assert!(tables[0].paragraphs[0].controls.iter().any(
        |control| matches!(control, Control::Generic(generic) if generic.ctrl_id == *b"atno")
    ));
}

#[test]
fn undefined_reference_in_caption_reports_its_source_line() {
    let images = TempImageDir::new();
    images.write_png();
    let labels = HashMap::from([("figure".to_owned(), "Fig. {n}".to_owned())]);
    let placements = HashMap::new();
    let error = from_paper_manuscript_blocks_report(
        "![See @fig:missing](figure.png){#fig:known}\n",
        &hwp_convert::MarkdownImportOptions {
            base_dir: Some(&images.0),
            ..Default::default()
        },
        &markup(&labels, &placements, false),
    )
    .unwrap_err();
    assert!(error.contains("fig:missing"), "{error}");
    assert!(error.contains("line 1"), "{error}");
}

#[test]
fn unlabeled_math_and_math_lookalikes_do_not_consume_equation_numbers() {
    let markdown = "`$$fake$$` {#eq:fake}\n\n| Formula |\n| --- |\n| $$table$$ {#eq:table} |\n\n$$unlabeled$$\n\n$$labeled$$ {#eq:real}\n\nSee @eq:real.\n";
    let labels = HashMap::from([("equation".to_owned(), "({n})".to_owned())]);
    let placements = HashMap::new();
    let (document, warnings, equation_numbers, _) = from_paper_manuscript_blocks_report_with_math(
        markdown,
        &hwp_convert::MarkdownImportOptions::default(),
        &markup(&labels, &placements, false),
    )
    .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(equation_numbers.len(), 1);
    let text = document.plain_text();
    assert!(text.contains("(1)"), "{text:?}");
    assert!(text.contains("See (1)."), "{text:?}");
    assert!(!text.contains("(2)"), "{text:?}");
}
