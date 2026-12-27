//! Inspect a paper template without altering it.

use std::fs;
use std::io;
use std::path::Path;

use anyhow::Context as _;
use hwp_cli::i18n::{Lang, ReportLabel as Label};
use hwp_cli::paper_map::{self, PaperMap};
use hwp_cli::terminal_output::{OutputPolicy, Role};

use crate::commands::{cat, output};
use crate::format::{self, LegacyFormat};

/// `paper inspect` refuses a read-only legacy template (HWPML, HWP 3.x) before any map is
/// built: `paper build` fills only HWP 5.0 or HWPX templates, so a map bound to a legacy
/// input could never be consumed (#768). Both formats convert with `ahwp convert`.
#[derive(Debug)]
pub(crate) struct LegacyTemplateRefusal {
    pub format: LegacyFormat,
    pub template: String,
}

impl std::fmt::Display for LegacyTemplateRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "논문 양식은 HWP 5.0(.hwp) 또는 HWPX(.hwpx)여야 합니다: {}은(는) 읽기 전용 {} 파일입니다. \
             먼저 `ahwp convert \"{}\" -o <출력>.hwp`(또는 .hwpx)로 변환한 뒤 변환한 파일로 다시 실행하세요",
            self.template,
            self.format.label(),
            self.template
        )
    }
}

impl std::error::Error for LegacyTemplateRefusal {}

pub(crate) fn run_inspect(
    template: &Path,
    destination: Option<&Path>,
    json: bool,
    policy: &OutputPolicy,
) -> anyhow::Result<()> {
    let source = fs::canonicalize(template).with_context(|| {
        format!(
            "파일을 열 수 없습니다: {}. 양식 경로와 읽기 권한을 확인한 뒤 다시 실행하세요",
            template.display()
        )
    })?;
    let map = if let Some(destination) = destination {
        let (_, map) = output::write_snapshot_output_set(
            crate::commands::output::Emitted::Other,
            &source,
            &[],
            u64::MAX,
            &[(destination.to_owned(), true)],
            |snapshot, stages, hash| {
                let map = inspect_snapshot(snapshot, hash, template)?;
                let mut file = fs::File::create(&stages[0])?;
                write_json(&mut file, &map)?;
                Ok(map)
            },
        )?;
        map
    } else {
        output::read_private_input_snapshot(&source, |snapshot, hash| {
            inspect_snapshot(snapshot, hash, template)
        })?
    };

    if json {
        write_json(&mut io::stdout().lock(), &map)?;
    } else if let Some(destination) = destination {
        let label = Label::SavedPaperStyleMap.text(policy.language());
        policy.confirmation(&format!("{label}: {}", destination.display()))?;
    } else {
        let lang = policy.language();
        let rows = map
            .roles
            .iter()
            .map(|(role, proposal)| {
                let role = serde_json::to_value(role)?;
                let confidence = match (lang, proposal.confidence) {
                    (Lang::En, paper_map::Confidence::High) => "High",
                    (Lang::En, paper_map::Confidence::Low) => "Low",
                    (Lang::Ko, paper_map::Confidence::High) => "높음",
                    (Lang::Ko, paper_map::Confidence::Low) => "낮음",
                };
                Ok([
                    role.as_str().unwrap_or_default().to_owned(),
                    proposal.style.id.to_string(),
                    confidence.to_owned(),
                    proposal.style.name.clone(),
                ])
            })
            .collect::<Result<Vec<_>, serde_json::Error>>()?;
        policy.report_table(
            Label::PaperStyleMap,
            [Label::Role, Label::Id, Label::Confidence, Label::Name],
            3,
            rows,
        )?;
        let label = Label::MissingRoles.text(lang);
        policy.report_row(
            Role::Key,
            &format!("{label}:"),
            format_args!(" {}", map.missing.len()),
        )?;
    }
    Ok(())
}

fn inspect_snapshot(snapshot: &Path, hash: &str, template: &Path) -> anyhow::Result<PaperMap> {
    // The extension-neutral snapshot allows format detection from the bytes.
    // Any failure must describe the user's template rather than its private copy.
    // A legacy-signature error (an unsupported HWP 1.x/2.x variant) is left to the loader below,
    // which reports it with the template's own path.
    if let Ok(Some(format)) = format::detect_legacy(snapshot) {
        return Err(LegacyTemplateRefusal {
            format,
            template: template.to_string_lossy().into_owned(),
        }
        .into());
    }
    let document = cat::load_document_with_options(snapshot, &cat::LoadOptions::default())
        .map_err(|error| {
            let template = template.to_string_lossy();
            if let cat::LoadDocumentError::Password(_) = error {
                // The file is HWP or HWPX already, and `paper inspect` takes no password, so
                // the format hint and the shared refusal's `--password-stdin` step both mislead.
                return anyhow::anyhow!(
                    "논문 양식이 암호로 보호되어 있어 읽을 수 없습니다: {template}. 한글에서 암호를 해제해 저장한 뒤 다시 실행하세요"
                );
            }
            let cause =
                format!("{error:#}").replace(snapshot.to_string_lossy().as_ref(), &template);
            anyhow::anyhow!(
                "논문 양식을 읽을 수 없습니다: {template}. {cause}. HWP 5.0(.hwp) 또는 HWPX(.hwpx) 파일을 지정하세요"
            )
        })?;
    Ok(paper_map::inspect(&document, hash.to_owned()))
}

fn write_json(writer: &mut impl io::Write, map: &PaperMap) -> anyhow::Result<()> {
    serde_json::to_writer_pretty(&mut *writer, map)?;
    writer.write_all(b"\n")?;
    Ok(())
}
