//! `hwp certify` CLI wrapper. The implementation is shared with MCP in the library module.

use std::path::Path;

pub fn run(input: &Path, policy: &Path, report: &Path) -> anyhow::Result<()> {
    let outcome = hwp_cli::certification::execute(input, policy, report)?;
    println!(
        "{}",
        serde_json::json!({
            "overall": outcome.overall,
            "report": outcome.report_dir,
        })
    );
    if outcome.overall == hwp_cli::certification::OverallStatus::Passed {
        Ok(())
    } else {
        let directory = report.display();
        match hwp_cli::i18n::Lang::detect() {
            hwp_cli::i18n::Lang::En => anyhow::bail!(
                "Certification did not pass. Inspect the report directory at {directory}"
            ),
            hwp_cli::i18n::Lang::Ko => anyhow::bail!(
                "문서 인증을 통과하지 못했습니다. 보고서 디렉터리 {directory}를 확인하세요"
            ),
        }
    }
}
