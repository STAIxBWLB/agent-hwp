//! #904: the one source of the repair for a table with a row in which no cell starts.
//!
//! Invariant: the repair a refusal prints works on the input it was printed for. Every guard
//! message, the `validate` advice and the template envelope render the value
//! [`covered_row_repair`] returns; nothing else spells a covered-row repair command.
//! `tests/hwpx_covered_row_guard.rs` runs the printed steps.

use std::cell::Cell;
use std::fmt::Write as _;
use std::path::Path;

const REPAIRED: &str = "repaired.hwpx";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RepairInput {
    /// A document file `ahwp convert` reads (`.hwpx`, `.hwp`, HWPML, HWP 3.x).
    Document,
    /// JSON IR, which `convert` does not read and `new --from` does.
    JsonIr,
    /// Markdown, HTML or a manuscript: the table is repaired in that source.
    Source,
}

impl RepairInput {
    /// Decided as the shared loader does: the bytes first, then the `.json` suffix.
    pub(crate) fn of(path: &Path) -> Self {
        if crate::format::detect(path).is_ok()
            || crate::format::detect_legacy(path).is_ok_and(|legacy| legacy.is_some())
        {
            Self::Document
        } else if path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
        {
            Self::JsonIr
        } else {
            Self::Source
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RepairOperation {
    /// Rerun on the repaired file: edit, fill, redact, merge, anonymize.
    Rerun,
    /// An edit whose batch splits cells. Dropping the row also shortens the merge to split, so
    /// the merge is repaired by hand. The caller's own edit options are never printed.
    SplitCell,
    SplitPages,
    SplitRange {
        source_sha256: bool,
    },
    /// `convert`, `new` and `paper build`: the repaired file is the output they were asked for.
    Create,
    Validate,
    TemplateReference,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Caller {
    Cli,
    Mcp,
}

/// What a refusal knows about the document it refuses.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RepairFacts {
    pub(crate) input: RepairInput,
    /// The input is encrypted, so reading it needs the password.
    pub(crate) protected: bool,
    /// A covered-row table holds a formula field, so `convert` to `.hwpx` refuses the document.
    pub(crate) formula: bool,
    pub(crate) operation: RepairOperation,
    pub(crate) caller: Caller,
}

impl RepairFacts {
    pub(crate) fn new(doc: &hwp_model::Document, input: &Path, operation: RepairOperation) -> Self {
        Self {
            input: RepairInput::of(input),
            protected: is_encrypted(input),
            formula: hwpx::check_covered_row_formulas(doc).is_err(),
            operation,
            caller: caller(),
        }
    }
}

pub(crate) fn is_encrypted(input: &Path) -> bool {
    crate::format::detect(input)
        .ok()
        .and_then(|format| super::protection::read(input, format).ok())
        .is_some_and(|verdict| verdict.reasons.contains(&"encrypted"))
}

thread_local! {
    static CALLER: Cell<Caller> = const { Cell::new(Caller::Cli) };
}

pub(crate) fn caller() -> Caller {
    CALLER.get()
}

/// Runs an MCP tool call. Refusals raised inside name MCP tools, not CLI commands.
pub(crate) fn as_mcp<T>(call: impl FnOnce() -> T) -> T {
    struct Restore(Caller);
    impl Drop for Restore {
        fn drop(&mut self) {
            CALLER.set(self.0);
        }
    }
    let _restore = Restore(CALLER.replace(Caller::Mcp));
    call()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Language {
    Korean,
    English,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Placeholder {
    Input,
    /// The `.hwp` copy between the steps.
    Copy,
    Password,
    InputText,
}

impl Placeholder {
    fn text(self, language: Language) -> &'static str {
        match (self, language) {
            (Self::Input, Language::Korean) => "<입력>",
            (Self::Input, Language::English) => "<reference>",
            (Self::Copy, Language::Korean) => "<사본>.hwp",
            (Self::Copy, Language::English) => "<copy>.hwp",
            (Self::Password, Language::Korean) => "<암호>",
            (Self::Password, Language::English) => "<password>",
            (Self::InputText, Language::Korean) => "<입력 파일의 내용>",
            (Self::InputText, Language::English) => "<contents of the reference>",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Argument {
    Literal(&'static str),
    Named(Placeholder),
    /// JSON `false`, for a tool argument.
    False,
}

impl Argument {
    fn text(self, language: Language) -> &'static str {
        match (self, language) {
            (Self::Literal(text), _) => text,
            (Self::Named(placeholder), _) => placeholder.text(language),
            (Self::False, _) => "false",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ManualStep {
    /// Repair the merge in the `.hwp` copy, and check the formula when the table holds one.
    FixCopy { formula: bool },
    /// Save the repaired file so it holds a line layout.
    SaveLayout,
    /// Give every row a starting cell in the Markdown, HTML or manuscript source.
    FixSource,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Step {
    /// `ahwp` with these arguments.
    Command(Vec<Argument>),
    /// An MCP tool with these JSON arguments.
    Tool(&'static str, Vec<(&'static str, Argument)>),
    Manual(ManualStep),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Note {
    Paths,
    Plaintext,
    ReadAddresses,
    /// Which edits of a batch that splits cells are still to run.
    RemainingEdits,
    CheckPages,
    ReselectAnchors {
        source_sha256: bool,
    },
    PointTemplate,
}

/// The ordered steps and what to mind afterwards.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Repair {
    steps: Vec<Step>,
    notes: Vec<Note>,
}

pub(crate) fn covered_row_repair(facts: &RepairFacts) -> Repair {
    use Argument::{Literal, Named};

    if facts.input == RepairInput::Source {
        return Repair {
            steps: vec![Step::Manual(ManualStep::FixSource)],
            notes: Vec::new(),
        };
    }

    // Reads the refused input. The `.hwp` form keeps the row, so it takes every input.
    let read_input = |output: Argument| match (facts.caller, facts.input) {
        (Caller::Cli, RepairInput::JsonIr) => Step::Command(vec![
            Literal("new"),
            Literal("--from"),
            Named(Placeholder::Input),
            Literal("-o"),
            output,
        ]),
        (Caller::Cli, _) => {
            let mut arguments = vec![
                Literal("convert"),
                Named(Placeholder::Input),
                Literal("-o"),
                output,
            ];
            if facts.protected {
                arguments.push(Literal("--password-stdin"));
            }
            Step::Command(arguments)
        }
        (Caller::Mcp, RepairInput::JsonIr) => Step::Tool(
            "hwp_new",
            vec![("json", Named(Placeholder::InputText)), ("output", output)],
        ),
        (Caller::Mcp, _) => {
            // MCP converts strictly by default; the CLI commands above do not.
            let mut arguments = vec![
                ("input", Named(Placeholder::Input)),
                ("output", output),
                ("strict", Argument::False),
            ];
            if facts.protected {
                arguments.push(("password", Named(Placeholder::Password)));
            }
            Step::Tool("hwp_convert", arguments)
        }
    };
    let copy = Named(Placeholder::Copy);
    let repaired = Literal(REPAIRED);
    let convert_copy = match facts.caller {
        Caller::Cli => Step::Command(vec![Literal("convert"), copy, Literal("-o"), repaired]),
        Caller::Mcp => Step::Tool(
            "hwp_convert",
            vec![
                ("input", copy),
                ("output", repaired),
                ("strict", Argument::False),
            ],
        ),
    };

    let mut steps = Vec::new();
    if facts.formula || facts.operation == RepairOperation::SplitCell {
        steps.push(read_input(copy));
        steps.push(Step::Manual(ManualStep::FixCopy {
            formula: facts.formula,
        }));
        steps.push(convert_copy);
    } else {
        steps.push(read_input(repaired));
    }

    let mut notes = Vec::new();
    if facts.caller == Caller::Mcp {
        notes.push(Note::Paths);
    }
    if facts.protected {
        notes.push(Note::Plaintext);
    }
    match facts.operation {
        RepairOperation::Rerun | RepairOperation::Validate => notes.push(Note::ReadAddresses),
        RepairOperation::SplitCell => notes.push(Note::RemainingEdits),
        RepairOperation::SplitPages => {
            // Page mode reads the saved line layout, which the commands above do not write.
            steps.push(Step::Manual(ManualStep::SaveLayout));
            notes.push(Note::CheckPages);
        }
        RepairOperation::SplitRange { source_sha256 } => {
            notes.push(Note::ReselectAnchors { source_sha256 });
        }
        RepairOperation::Create => {}
        RepairOperation::TemplateReference => notes.push(Note::PointTemplate),
    }
    Repair { steps, notes }
}

impl Repair {
    pub(crate) fn render(&self, language: Language) -> String {
        let mut text = String::from(match language {
            Language::Korean => "해결:",
            Language::English => "Repair:",
        });
        let numbered = self.steps.len() > 1;
        for (index, step) in self.steps.iter().enumerate() {
            text.push(' ');
            if numbered {
                let _ = write!(text, "({}) ", index + 1);
            }
            text.push_str(&step.text(language));
        }
        for note in &self.notes {
            text.push(' ');
            text.push_str(note.text(language));
        }
        text
    }
}

impl Step {
    fn text(&self, language: Language) -> String {
        let run = |call: String| match language {
            Language::Korean => format!("`{call}`를 실행하세요."),
            Language::English => format!("Run `{call}`."),
        };
        match self {
            Self::Command(arguments) => {
                let mut call = String::from("ahwp");
                for argument in arguments {
                    call.push(' ');
                    call.push_str(argument.text(language));
                }
                run(call)
            }
            Self::Tool(name, arguments) => {
                let arguments: Vec<String> = arguments
                    .iter()
                    .map(|(key, value)| match value {
                        Argument::False => format!("\"{key}\": false"),
                        value => format!("\"{key}\": \"{}\"", value.text(language)),
                    })
                    .collect();
                run(format!("{name} {{{}}}", arguments.join(", ")))
            }
            Self::Manual(step) => step.text(language).to_owned(),
        }
    }
}

impl ManualStep {
    fn text(self, language: Language) -> &'static str {
        match (self, language) {
            (Self::FixCopy { formula: false }, Language::Korean) => {
                "한글에서 그 .hwp 사본을 열어(.hwp는 그 행을 유지해 한글이 엽니다) 표의 병합을 고친 뒤 \
                 같은 파일에 저장하세요."
            }
            (Self::FixCopy { formula: false }, Language::English) => {
                "Open that .hwp copy in Hancom (it opens the .hwp form), fix the merge and save it."
            }
            (Self::FixCopy { formula: true }, Language::Korean) => {
                "한글에서 그 .hwp 사본을 열어(.hwp는 그 행을 유지해 한글이 엽니다) 표의 병합을 고치고, \
                 계산식이 가리키는 셀을 확인한 뒤 같은 파일에 저장하세요."
            }
            (Self::FixCopy { formula: true }, Language::English) => {
                "Open that .hwp copy in Hancom (it opens the .hwp form), fix the merge, check the \
                 cells the formula names and save it."
            }
            (Self::SaveLayout, Language::Korean) => {
                "쪽 단위 분할에는 저장된 줄 배치가 필요하므로, repaired.hwpx를 한글에서 열어 저장하세요."
            }
            (Self::SaveLayout, Language::English) => {
                "Splitting by page needs a saved line layout: open repaired.hwpx in Hancom and save it."
            }
            (Self::FixSource, Language::Korean) => {
                "원본의 표 격자에서 모든 행에 셀이 시작하도록 고친 뒤 다시 실행하세요."
            }
            (Self::FixSource, Language::English) => {
                "Change the table in the source so that a cell starts in every row, then rerun."
            }
        }
    }
}

impl Note {
    fn text(self, language: Language) -> &'static str {
        match (self, language) {
            (Self::Paths, Language::Korean) => "파일 이름은 입력과 같은 작업 폴더의 경로로 쓰세요.",
            (Self::Paths, Language::English) => {
                "Give each file name as a path in the workspace that holds the reference."
            }
            (Self::Plaintext, Language::Korean) => {
                "입력은 암호로 보호돼 있지만 만들어지는 파일은 암호 없는 평문이니 보관 위치에 주의하세요."
            }
            (Self::Plaintext, Language::English) => {
                "The input is encrypted, but the files these steps write are plaintext."
            }
            (Self::ReadAddresses, Language::Korean) => {
                "그다음 repaired.hwpx로 작업하세요. 빈 행을 지우고 그 아래 행 번호를 당기므로 셀 주소를 \
                 다시 읽고, 양식 바인딩은 discovery와 계획 검토를 새로 하세요."
            }
            (Self::ReadAddresses, Language::English) => {
                "Then work on repaired.hwpx, and read cell addresses again: row numbers change."
            }
            (Self::RemainingEdits, Language::Korean) => {
                "바로 .hwpx로 바꾸면 빈 행과 함께 나눌 병합도 줄어들어 병합을 먼저 고칩니다. 그다음 \
                 repaired.hwpx에서 셀 주소를 다시 읽고 아직 필요한 편집만 실행하세요. 병합을 고치면서 \
                 이미 나눈 셀이 있으면 그 셀 나누기는 빼세요."
            }
            (Self::RemainingEdits, Language::English) => {
                "Writing .hwpx directly would shorten the merge to split along with the empty row. \
                 Then read cell addresses again on repaired.hwpx and run only the edits still \
                 needed: leave out a split that fixing the merge already made."
            }
            (Self::CheckPages, Language::Korean) => {
                "그다음 쪽 범위를 다시 확인하고 repaired.hwpx를 분할하세요."
            }
            (Self::CheckPages, Language::English) => {
                "Then check the page ranges again and split repaired.hwpx."
            }
            (
                Self::ReselectAnchors {
                    source_sha256: false,
                },
                Language::Korean,
            ) => "그다음 repaired.hwpx에서 범위의 시작과 끝 앵커를 다시 고르세요.",
            (
                Self::ReselectAnchors {
                    source_sha256: true,
                },
                Language::Korean,
            ) => {
                "그다음 repaired.hwpx에서 범위의 시작과 끝 앵커를 다시 고르세요. 원본 해시\
                 (`--source-sha256`, MCP는 source_sha256)도 repaired.hwpx의 해시로 바꾸세요."
            }
            (
                Self::ReselectAnchors {
                    source_sha256: false,
                },
                Language::English,
            ) => "Then select the range anchors again on repaired.hwpx.",
            (
                Self::ReselectAnchors {
                    source_sha256: true,
                },
                Language::English,
            ) => "Then select the range anchors again on repaired.hwpx and pass its SHA-256.",
            (Self::PointTemplate, Language::Korean) => {
                "그다음 템플릿의 참조 경로를 repaired.hwpx로 바꾸세요."
            }
            (Self::PointTemplate, Language::English) => "Then point the template at repaired.hwpx.",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #904: a batch that splits cells takes the formula route for every input kind and caller,
    /// and no repair prints an edit option of the caller.
    #[test]
    fn split_cell_takes_the_formula_route_and_no_repair_prints_edit_options() {
        let operations = [
            RepairOperation::Rerun,
            RepairOperation::SplitCell,
            RepairOperation::SplitPages,
            RepairOperation::SplitRange {
                source_sha256: true,
            },
            RepairOperation::Create,
            RepairOperation::Validate,
            RepairOperation::TemplateReference,
        ];
        for input in [
            RepairInput::Document,
            RepairInput::JsonIr,
            RepairInput::Source,
        ] {
            for protected in [false, true] {
                for formula in [false, true] {
                    for caller in [Caller::Cli, Caller::Mcp] {
                        let facts = |operation, formula| RepairFacts {
                            input,
                            protected,
                            formula,
                            operation,
                            caller,
                        };
                        let comparable = |repair: Repair| -> Vec<Step> {
                            repair
                                .steps
                                .into_iter()
                                .map(|step| match step {
                                    Step::Manual(ManualStep::FixCopy { .. }) => {
                                        Step::Manual(ManualStep::FixCopy { formula: true })
                                    }
                                    step => step,
                                })
                                .collect()
                        };
                        assert_eq!(
                            comparable(covered_row_repair(&facts(
                                RepairOperation::SplitCell,
                                formula
                            ))),
                            comparable(covered_row_repair(&facts(RepairOperation::Rerun, true))),
                        );
                        for operation in operations {
                            let repair = covered_row_repair(&facts(operation, formula));
                            for language in [Language::Korean, Language::English] {
                                let text = repair.render(language);
                                for option in [
                                    "--split-cell",
                                    "split_cell",
                                    "셀나누기",
                                    "ahwp edit",
                                    "hwp_edit",
                                ] {
                                    assert!(!text.contains(option), "{option}: {text}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
