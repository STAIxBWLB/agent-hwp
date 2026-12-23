//! `paper build -o` picks the written container by its extension (#815): `.hwp` writes HWP 5.0,
//! `.hwpx` writes HWPX through the `convert` writer, anything else is refused before writing.

#[path = "common/temp_path.rs"]
mod temp_path;

#[path = "common/paper_template.rs"]
mod paper_template;

use std::path::Path;
use std::process::Command;

use hwp_model::{Control, Document, Paragraph};

const CFB_MAGIC: [u8; 4] = [0xd0, 0xcf, 0x11, 0xe0];
const ZIP_MAGIC: [u8; 4] = [0x50, 0x4b, 0x03, 0x04];

const MANUSCRIPT: &str = "---\ntitle: Output format\nauthors:\n  - name: Test Author\n---\n\n# Methods {#sec:methods}\n\nA body citation [@alpha] with inline $a+b$ math.\n\n![Mapped figure](figure.png){#fig:one}\n\n| Item | Value |\n| --- | --- |\n| A | 1 |\nTable: Mapped table {#tbl:one}\n\n$$x = 1$$ {#eq:one}\n";

const BIBLIOGRAPHY: &str = "@article{alpha, author={Smith, Alice}, title={Alpha Published Reference}, journal={Example Journal}, year={2024}}";

struct Inputs {
    template: temp_path::TempPath,
    map: temp_path::TempPath,
    _assets: temp_path::TempPath,
    manuscript: std::path::PathBuf,
    bibliography: temp_path::TempPath,
}

fn inputs(prefix: &str, hwpx_template: bool) -> Inputs {
    let (template, map) =
        paper_template::paper_build_reference_template(prefix, 1, false, hwpx_template, |_| {});
    let assets = temp_path::TempPath::new(prefix, "assets");
    std::fs::create_dir(&assets).unwrap();
    image::RgbaImage::from_pixel(1, 1, image::Rgba([240, 30, 30, 255]))
        .save(assets.join("figure.png"))
        .unwrap();
    let manuscript = assets.join("manuscript.md");
    std::fs::write(&manuscript, MANUSCRIPT).unwrap();
    let bibliography = temp_path::TempPath::new(prefix, "refs.bib");
    std::fs::write(&bibliography, BIBLIOGRAPHY).unwrap();
    Inputs {
        template,
        map,
        _assets: assets,
        manuscript,
        bibliography,
    }
}

fn build(inputs: &Inputs, output: &Path, lang: Option<&str>) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ahwp"));
    if let Some(lang) = lang {
        command.args(["--lang", lang]);
    }
    command
        .args(["paper", "build", "--template"])
        .arg(&*inputs.template)
        .arg("--map")
        .arg(&*inputs.map)
        .arg("--from")
        .arg(&inputs.manuscript)
        .arg("--bib")
        .arg(&*inputs.bibliography)
        .args(["--math", "latex"])
        .arg("-o")
        .arg(output)
        .output()
        .unwrap()
}

fn assert_success(run: &std::process::Output, context: &str) {
    assert!(
        run.status.success(),
        "{context}: {}",
        String::from_utf8_lossy(&run.stderr)
    );
}

fn magic(path: &Path) -> [u8; 4] {
    let bytes = std::fs::read(path).unwrap();
    bytes[..4].try_into().unwrap()
}

fn caption_text(caption: &hwp_model::Caption) -> String {
    caption
        .paragraphs
        .iter()
        .map(Paragraph::own_text)
        .collect::<Vec<_>>()
        .join("/")
}

/// The content the issue names (body text, images, equations, tables with cells, captions,
/// references), in document order, independent of container-specific bookkeeping.
fn content(document: &Document) -> Vec<String> {
    fn walk(paragraphs: &[Paragraph], out: &mut Vec<String>) {
        for paragraph in paragraphs {
            out.push(format!("text:{}", paragraph.own_text()));
            for control in &paragraph.controls {
                match control {
                    Control::Picture(picture) => out.push(format!(
                        "picture:{}",
                        picture
                            .caption
                            .as_ref()
                            .map(caption_text)
                            .unwrap_or_default()
                    )),
                    Control::Table(table) => {
                        out.push(format!(
                            "table:{}x{}:{}",
                            table.rows,
                            table.cols,
                            table.caption.as_ref().map(caption_text).unwrap_or_default()
                        ));
                        for cell in &table.cells {
                            walk(&cell.paragraphs, out);
                        }
                    }
                    Control::Generic(generic) => {
                        if let Some(equation) = &generic.equation {
                            out.push(format!("equation:{}", equation.script));
                        }
                    }
                    Control::SectionDef(_) => {}
                }
            }
        }
    }
    let mut out = Vec::new();
    for section in &document.sections {
        walk(&section.paragraphs, &mut out);
    }
    out
}

fn read_hwpx(path: &Path) -> Document {
    hwpx::read_document(path).unwrap().document
}

fn assert_hwpx_matches_convert(prefix: &str, hwpx_template: bool) {
    let inputs = inputs(prefix, hwpx_template);
    let hwp = temp_path::TempPath::new(prefix, "built.hwp");
    assert_success(&build(&inputs, &hwp, None), "build .hwp");
    assert_eq!(magic(&hwp), CFB_MAGIC, ".hwp stays HWP 5.0");

    let direct = temp_path::TempPath::new(prefix, "built.hwpx");
    assert_success(&build(&inputs, &direct, None), "build .hwpx");
    assert_eq!(
        magic(&direct),
        ZIP_MAGIC,
        "paper build -o *.hwpx must write an HWPX (ZIP) package"
    );

    let converted = temp_path::TempPath::new(prefix, "converted.hwpx");
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .arg("convert")
        .arg(&*hwp)
        .arg("-o")
        .arg(&*converted)
        .output()
        .unwrap();
    assert_success(&run, "convert .hwp -> .hwpx");

    let direct_content = content(&read_hwpx(&direct));
    let converted_content = content(&read_hwpx(&converted));
    assert_eq!(direct_content, converted_content);
    for needle in [
        "picture:",
        "table:",
        "equation:",
        "Alpha Published Reference",
        "Mapped figure",
        "Mapped table",
    ] {
        assert!(
            direct_content.iter().any(|entry| entry.contains(needle)),
            "{needle} missing from the .hwpx build: {direct_content:#?}"
        );
    }
}

#[test]
fn paper_build_hwpx_output_from_hwp_template_matches_convert() {
    assert_hwpx_matches_convert("ahwp-paper-format-hwp5", false);
}

#[test]
fn paper_build_hwpx_output_from_hwpx_template_matches_convert() {
    assert_hwpx_matches_convert("ahwp-paper-format-hwpx", true);
}

#[test]
fn paper_build_output_extension_is_case_insensitive() {
    let prefix = "ahwp-paper-format-case";
    let inputs = inputs(prefix, false);
    let upper_hwpx = temp_path::TempPath::new(prefix, "BUILT.HWPX");
    assert_success(&build(&inputs, &upper_hwpx, None), "build .HWPX");
    assert_eq!(magic(&upper_hwpx), ZIP_MAGIC);
    let upper_hwp = temp_path::TempPath::new(prefix, "BUILT.Hwp");
    assert_success(&build(&inputs, &upper_hwp, None), "build .Hwp");
    assert_eq!(magic(&upper_hwp), CFB_MAGIC);
}

#[test]
fn paper_build_refuses_other_output_extensions_before_writing() {
    let prefix = "ahwp-paper-format-refuse";
    let inputs = inputs(prefix, false);
    for name in ["built.docx", "built.pdf", "built", "built.hwp.bak"] {
        let output = temp_path::TempPath::new(prefix, name);
        let run = build(&inputs, &output, Some("ko"));
        assert!(!run.status.success(), "{name} must be refused");
        assert!(!output.exists(), "{name}: no file may be left");
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(
            stderr.contains("-o <이름>.hwp") && stderr.contains("-o <이름>.hwpx"),
            "{name}: {stderr}"
        );

        let run = build(&inputs, &output, Some("en"));
        assert!(!run.status.success(), "{name} must be refused");
        assert!(!output.exists(), "{name}: no file may be left");
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(
            stderr.contains("-o <name>.hwp") && stderr.contains("-o <name>.hwpx"),
            "{name}: {stderr}"
        );
    }
}

fn samples() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/samples")
}

/// A template saved by Hangul carries HWP 5.0 timestamps with 100 ns precision; HWPX keeps
/// seconds, so every such `.hwpx` build reports `metadata_value_removed`. That accounting event
/// is reported and the build publishes, as `ahwp edit` does under the #583 rule.
#[test]
fn paper_build_hwpx_from_hangul_saved_template_reports_metadata_loss_and_publishes() {
    let prefix = "ahwp-paper-format-hangul";
    let template = samples().join("journal-template.hwp");
    let map = temp_path::TempPath::new(prefix, "map.json");
    let run = paper_template::run_inspect(&template, Some(&map));
    assert_success(&run, "paper inspect");
    let output = temp_path::TempPath::new(prefix, "journal.hwpx");
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["--lang", "en", "paper", "build", "--template"])
        .arg(&template)
        .arg("--map")
        .arg(&*map)
        .arg("--from")
        .arg(samples().join("journal-manuscript.md"))
        .arg("-o")
        .arg(&*output)
        .output()
        .unwrap();
    assert_success(&run, "build journal-template.hwp -> .hwpx");
    assert_eq!(magic(&output), ZIP_MAGIC);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(stderr.contains("metadata_value_removed"), "{stderr}");
}

/// A loss the HWPX writer itself reports still refuses and leaves no file. A paragraph range tag
/// (PARA_RANGE_TAG, no HWPX mapping) on a trailing template paragraph is one; `.hwp` keeps it.
#[test]
fn paper_build_hwpx_refuses_a_loss_the_writer_reports() {
    let prefix = "ahwp-paper-format-writer-loss";
    let (template, map) =
        paper_template::paper_build_reference_template(prefix, 1, false, false, |document| {
            // A trailing template paragraph in a style no role uses: kept by the build, so the
            // range tag reaches the writer.
            let style = u16::try_from(document.header.styles.len()).unwrap();
            let mut base = document.sections[0].paragraphs.last().unwrap().clone();
            document.header.styles.push(hwp_model::Style {
                name: "Template note".into(),
                para_shape: base.para_shape,
                char_shape: base.char_shape_runs[0].1,
                ..Default::default()
            });
            base.style = hwp_model::StyleId(style);
            paper_template::set_paper_test_paragraph_text(&mut base, "TEMPLATE_NOTE");
            base.extras.push(hwp_model::OpaqueRecord {
                tag: 0x10 + 54,
                data: vec![0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0],
                children: Vec::new(),
            });
            document.sections[0].paragraphs.push(base);
        });
    let assets = temp_path::TempPath::new(prefix, "assets");
    std::fs::create_dir(&assets).unwrap();
    let manuscript = assets.join("manuscript.md");
    std::fs::write(
        &manuscript,
        "---\ntitle: Writer loss\nauthors:\n  - name: Test Author\n---\n\nBody.\n",
    )
    .unwrap();
    let run_build = |output: &Path| {
        Command::new(env!("CARGO_BIN_EXE_ahwp"))
            .args(["paper", "build", "--template"])
            .arg(&*template)
            .arg("--map")
            .arg(&*map)
            .arg("--from")
            .arg(&manuscript)
            .arg("-o")
            .arg(output)
            .output()
            .unwrap()
    };
    let hwp = temp_path::TempPath::new(prefix, "built.hwp");
    assert_success(&run_build(&hwp), "build .hwp");
    let hwpx = temp_path::TempPath::new(prefix, "built.hwpx");
    let run = run_build(&hwpx);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success(), "{stderr}");
    assert!(!hwpx.exists(), "no file may be left");
    assert!(stderr.contains("paragraph_range_tag"), "{stderr}");
}

/// The template's HWPX thumbnail is not the manuscript's: a `.hwpx` build must not publish it,
/// and the package must not reference it.
#[test]
fn paper_build_hwpx_does_not_publish_the_template_thumbnail() {
    const MARKER: &[u8] = b"\x89PNG\r\n\x1a\nTEMPLATE_THUMBNAIL_MARKER_815";
    let prefix = "ahwp-paper-format-thumbnail";
    let (template, map) =
        paper_template::paper_build_reference_template(prefix, 1, false, true, |document| {
            document.hwpx_preview_image = Some(MARKER.to_vec());
        });
    assert_eq!(
        read_hwpx(&template).hwpx_preview_image.as_deref(),
        Some(MARKER),
        "the template must carry the marker thumbnail"
    );
    let assets = temp_path::TempPath::new(prefix, "assets");
    std::fs::create_dir(&assets).unwrap();
    let manuscript = assets.join("manuscript.md");
    std::fs::write(
        &manuscript,
        "---\ntitle: Thumbnail\nauthors:\n  - name: Test Author\n---\n\nBody.\n",
    )
    .unwrap();
    let output = temp_path::TempPath::new(prefix, "built.hwpx");
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["paper", "build", "--template"])
        .arg(&*template)
        .arg("--map")
        .arg(&*map)
        .arg("--from")
        .arg(&manuscript)
        .arg("-o")
        .arg(&*output)
        .output()
        .unwrap();
    assert_success(&run, "build .hwpx from an HWPX template with a thumbnail");
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        !stderr.contains("PrvImage"),
        "the removal is intended, not a loss: {stderr}"
    );
    let bytes = std::fs::read(&*output).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    assert!(
        archive.by_name("Preview/PrvImage.png").is_err(),
        "the template thumbnail was published"
    );
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap();
        let name = entry.name().unwrap().to_string();
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut data).unwrap();
        assert!(
            !data.windows(MARKER.len()).any(|w| w == MARKER),
            "{name} carries the template thumbnail bytes"
        );
        if name.ends_with(".xml") || name.ends_with(".hpf") || name.ends_with(".rdf") {
            assert!(
                !String::from_utf8_lossy(&data).contains("PrvImage"),
                "{name} references the removed thumbnail"
            );
        }
    }
}

/// A paper template with one trailing paragraph the build keeps (a style no role uses),
/// changed by `edit`.
fn template_with_trailing_note(
    prefix: &str,
    hwpx_template: bool,
    edit: impl FnOnce(&mut Paragraph),
) -> (temp_path::TempPath, temp_path::TempPath) {
    paper_template::paper_build_reference_template(prefix, 1, false, hwpx_template, |document| {
        let style = u16::try_from(document.header.styles.len()).unwrap();
        let mut base = document.sections[0].paragraphs.last().unwrap().clone();
        document.header.styles.push(hwp_model::Style {
            name: "Template note".into(),
            para_shape: base.para_shape,
            char_shape: base.char_shape_runs[0].1,
            ..Default::default()
        });
        base.style = hwp_model::StyleId(style);
        paper_template::set_paper_test_paragraph_text(&mut base, "TEMPLATE_NOTE");
        edit(&mut base);
        document.sections[0].paragraphs.push(base);
    })
}

fn build_minimal(template: &Path, map: &Path, prefix: &str, output: &Path) -> std::process::Output {
    let assets = temp_path::TempPath::new(prefix, "assets-min");
    std::fs::create_dir_all(&assets).unwrap();
    let manuscript = assets.join("manuscript.md");
    std::fs::write(
        &manuscript,
        "---\ntitle: Minimal\nauthors:\n  - name: Test Author\n---\n\nBody.\n",
    )
    .unwrap();
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["paper", "build", "--template"])
        .arg(template)
        .arg("--map")
        .arg(map)
        .arg("--from")
        .arg(&manuscript)
        .arg("-o")
        .arg(output)
        .output()
        .unwrap()
}

/// A `.hwpx` build refused for a code the shared refusal has no remedy for (an opaque control)
/// still names the next step, and offers `.hwp` only for an HWP template.
#[test]
fn paper_build_hwpx_refusal_names_the_next_step() {
    let prefix = "ahwp-paper-format-next-step";
    let (template, map) = template_with_trailing_note(prefix, false, |paragraph| {
        // The cloned paragraph may carry section controls; keep only the opaque one.
        paragraph.controls.clear();
        paragraph
            .chars
            .retain(|ch| !matches!(ch, hwp_model::HwpChar::ExtCtrl { .. }));
        let control_index = 0;
        paragraph
            .controls
            .push(hwp_model::Control::Generic(hwp_model::GenericControl {
                ctrl_id: *b"zzzz",
                // A non-empty payload, so the HWP writer keeps the control in the template.
                data: vec![0; 4],
                paragraph_lists: Vec::new(),
                extras: Vec::new(),
                raw_children: Vec::new(),
                gso_shapes: Vec::new(),
                equation: None,
                column_def: None,
                caption: None,
                hwpx_raw_xml: None,
                chart: None,
                container_box: None,
            }));
        paragraph.chars.insert(
            0,
            hwp_model::HwpChar::ExtCtrl {
                code: 11,
                ctrl_id: *b"zzzz",
                payload: vec![0; 12],
                ctrl_index: Some(control_index),
            },
        );
    });
    let hwpx = temp_path::TempPath::new(prefix, "built.hwpx");
    let run = build_minimal(&template, &map, prefix, &hwpx);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success(), "{stderr}");
    assert!(!hwpx.exists(), "no file may be left");
    assert!(stderr.contains("opaque_control"), "{stderr}");
    assert!(
        stderr.contains("해결:")
            && stderr.contains("-o <이름>.hwp")
            && stderr.contains("ahwp paper inspect"),
        "the refusal must name the next step: {stderr}"
    );
}

/// Every thumbnail slot of an HWPX template stays out of the build: a `Preview/PrvImage.bmp`
/// entry and its `content.hpf` manifest item (the writer emits neither, so the test adds both).
#[test]
fn paper_build_hwpx_drops_every_template_preview_slot() {
    let prefix = "ahwp-paper-format-preview-slots";
    let (template, map) =
        paper_template::paper_build_reference_template(prefix, 1, false, true, |_| {});
    let original = std::fs::read(&*template).unwrap();
    let mut source = zip::ZipArchive::new(std::io::Cursor::new(&original)).unwrap();
    let mut rewritten = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for index in 0..source.len() {
        let mut entry = source.by_index(index).unwrap();
        let name = entry.name().unwrap().to_string();
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut data).unwrap();
        if name == "Contents/content.hpf" {
            let text = String::from_utf8(data).unwrap();
            let item =
                "<opf:item id=\"prvbmp\" href=\"Preview/PrvImage.bmp\" media-type=\"image/bmp\"/>";
            assert!(text.contains("</opf:manifest>"), "{text}");
            data = text
                .replacen("</opf:manifest>", &format!("{item}</opf:manifest>"), 1)
                .into_bytes();
        }
        let method = if name == "mimetype" {
            zip::CompressionMethod::Stored
        } else {
            zip::CompressionMethod::Deflated
        };
        rewritten
            .start_file(
                name.as_str(),
                zip::write::SimpleFileOptions::default().compression_method(method),
            )
            .unwrap();
        std::io::Write::write_all(&mut rewritten, &data).unwrap();
    }
    rewritten
        .start_file(
            "Preview/PrvImage.bmp",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
    std::io::Write::write_all(&mut rewritten, b"BM_TEMPLATE_PREVIEW_SLOT").unwrap();
    let rewritten = rewritten.finish().unwrap().into_inner();
    // The map pins the template by its SHA-256; re-pin it to the rewritten package.
    let hex = |bytes: &[u8]| hwp_cli::template_spec::sha256_hex(bytes);
    let map_text = std::fs::read_to_string(&*map).unwrap();
    assert!(map_text.contains(&hex(&original)), "{map_text}");
    std::fs::write(&*map, map_text.replace(&hex(&original), &hex(&rewritten))).unwrap();
    std::fs::write(&*template, rewritten).unwrap();
    let read_back = read_hwpx(&template);
    assert!(
        read_back
            .hwpx_extra_entries
            .iter()
            .any(|(name, _)| name == "Preview/PrvImage.bmp")
            && read_back
                .hwpx_opf_extra_items
                .iter()
                .any(|(_, href, _)| href == "Preview/PrvImage.bmp"),
        "the rewritten template must carry the .bmp slot and its manifest item"
    );

    let output = temp_path::TempPath::new(prefix, "built.hwpx");
    assert_success(
        &build_minimal(&template, &map, prefix, &output),
        "build .hwpx from a template with preview slots",
    );
    let bytes = std::fs::read(&*output).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap();
        let name = entry.name().unwrap().to_string();
        assert!(
            !name.starts_with("Preview/PrvImage"),
            "{name} was published"
        );
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut data).unwrap();
        assert!(
            !String::from_utf8_lossy(&data).contains("PrvImage"),
            "{name} still names a template preview slot"
        );
    }
}

/// An HWPX template built to `.hwpx` with the same image in two paragraphs publishes: the writer
/// stores equal bytes once and both pictures resolve, so the `#583` rule refuses nothing.
#[test]
fn paper_build_hwpx_from_hwpx_template_with_a_repeated_image_publishes() {
    let prefix = "ahwp-paper-format-repeated-image";
    let (template, map) =
        paper_template::paper_build_reference_template(prefix, 1, false, true, |_| {});
    let assets = temp_path::TempPath::new(prefix, "assets");
    std::fs::create_dir(&assets).unwrap();
    image::RgbaImage::from_pixel(1, 1, image::Rgba([240, 30, 30, 255]))
        .save(assets.join("figure.png"))
        .unwrap();
    let manuscript = assets.join("manuscript.md");
    std::fs::write(
        &manuscript,
        "---\ntitle: Repeated image\nauthors:\n  - name: Test Author\n---\n\nFirst.\n\n![One](figure.png)\n\nSecond.\n\n![Two](figure.png)\n",
    )
    .unwrap();
    let output = temp_path::TempPath::new(prefix, "built.hwpx");
    let run = build_minimal_with(&template, &map, &manuscript, &output);
    assert_success(&run, "build .hwpx with a repeated image");
    let png = std::fs::read(assets.join("figure.png")).unwrap();
    let document = read_hwpx(&output);
    let pictures: Vec<_> = document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .flat_map(|paragraph| &paragraph.controls)
        .filter_map(|control| match control {
            Control::Picture(picture) => Some(picture),
            _ => None,
        })
        .collect();
    assert_eq!(pictures.len(), 2);
    for picture in pictures {
        assert_eq!(
            document.resolve_bin(&picture.bin_ref),
            Some(png.as_slice()),
            "{:?} must resolve to the PNG",
            picture.bin_ref
        );
    }
}

fn build_minimal_with(
    template: &Path,
    map: &Path,
    manuscript: &Path,
    output: &Path,
) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["paper", "build", "--template"])
        .arg(template)
        .arg("--map")
        .arg(map)
        .arg("--from")
        .arg(manuscript)
        .arg("-o")
        .arg(output)
        .output()
        .unwrap()
}

#[test]
fn citation_line_counts_front_matter_line_endings() {
    let inputs = inputs("citation-front-lines", false);
    let output = temp_path::TempPath::new("citation-front-lines", "out.hwpx");
    for (outer, inner) in [("\n", "\n"), ("\r\n", "\r\n"), ("\n", "\r"), ("\r", "\r")] {
        let text = format!("---{outer}title: Example{inner}authors: []{outer}---{outer}[@missing]");
        std::fs::write(&inputs.manuscript, &text).unwrap();
        let run = build(&inputs, &output, Some("en"));
        let error = String::from_utf8_lossy(&run.stderr);
        assert!(!run.status.success());
        assert!(
            error.contains("key `missing` is undefined at source line 5."),
            "{text:?}: {error}"
        );
        assert!(!output.exists());
    }
}
