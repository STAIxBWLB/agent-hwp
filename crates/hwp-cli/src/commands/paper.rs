//! Inspect a paper template without altering it.

use std::fs;
use std::io;
use std::path::Path;

use anyhow::Context as _;
use hwp_cli::paper_map::{self, PaperMap};

use crate::commands::{cat, output};

pub(crate) fn run_inspect(
    template: &Path,
    destination: Option<&Path>,
    json: bool,
) -> anyhow::Result<()> {
    let source = fs::canonicalize(template).with_context(|| {
        format!(
            "파일을 열 수 없습니다: {}. 양식 경로와 읽기 권한을 확인한 뒤 다시 실행하세요",
            template.display()
        )
    })?;
    let map = if let Some(destination) = destination {
        let (_, map) = output::write_snapshot_output_set(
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
        eprintln!("논문 스타일 맵 저장: {}", destination.display());
    } else {
        println!(
            "제안 스타일 {}개, 미지정 역할 {}개",
            map.roles.len(),
            map.missing.len()
        );
        for (role, proposal) in &map.roles {
            let role = serde_json::to_value(role)?;
            let confidence = match proposal.confidence {
                paper_map::Confidence::High => "높음",
                paper_map::Confidence::Low => "낮음",
            };
            println!(
                "{}: {} [{}] ({})",
                role.as_str().unwrap_or_default(),
                proposal.style.name.escape_debug(),
                proposal.style.id,
                confidence,
            );
        }
    }
    Ok(())
}

fn inspect_snapshot(snapshot: &Path, hash: &str, template: &Path) -> anyhow::Result<PaperMap> {
    // The extension-neutral snapshot allows format detection from the bytes.
    // Any failure must describe the user's template rather than its private copy.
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
