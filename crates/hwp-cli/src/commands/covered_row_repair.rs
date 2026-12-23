//! #904: the one source of the repair for a table with a row in which no cell starts.
//!
//! The repair is described in words, never as a command to copy: a printed command failed for a
//! file name or an option it could not know. The text names commands, tools and options by their
//! bare names only. Every refusal, the `validate` advice, the staged-output check and the template
//! envelope render the value [`covered_row_repair`] returns; nothing else words a covered-row
//! repair. `tests/hwpx_covered_row_guard.rs` performs the described routes.

use std::cell::Cell;
use std::path::Path;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RepairInput {
    /// A document file `ahwp convert` reads (`.hwpx`, `.hwp`, HWPML, HWP 3.x).
    Document,
    /// Such a file under a `.json` name. The loader takes that suffix for JSON IR, so `convert`
    /// cannot read the file until it has its real extension.
    DocumentNamedJson,
    /// JSON IR, which `convert` does not read and `new --from` does.
    JsonIr,
    /// Markdown, HTML or a manuscript: the table is repaired in that source.
    Source,
}

impl RepairInput {
    /// What the bytes at `content` are, and whether the name of `input` hides that from the
    /// loader. They differ when a command reads a private snapshot: its name says nothing about
    /// the file the reader has to repair.
    pub(crate) fn of(content: &Path, input: &Path) -> Self {
        let native = crate::format::detect(content).is_ok()
            || crate::format::detect_legacy(content).is_ok_and(|legacy| legacy.is_some());
        let named_json = input
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("json"));
        match (native, named_json) {
            (true, false) => Self::Document,
            (true, true) => Self::DocumentNamedJson,
            (false, true) => Self::JsonIr,
            (false, false) => Self::Source,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RepairOperation {
    /// Rerun on the repaired file: edit, fill, redact, merge, anonymize.
    Rerun,
    /// An edit whose batch splits cells. Dropping the row also shortens the merge to split, so
    /// the merge is repaired by hand.
    SplitCell,
    SplitPages,
    SplitRange {
        source_sha256: bool,
    },
    /// `convert`, `new` and `paper build`: the repaired file is the output they were asked for.
    Create,
    Validate,
    TemplateReference,
    /// The edit itself left the gap; its input held none.
    CreatesGap,
    /// `validate` found a table `convert` does not change: inside captured XML, or a grid without
    /// cells or with a cell outside `rowCnt`.
    ValidateUnconvertible {
        captured_xml: bool,
    },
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
    /// The input path is a symbolic link. `convert` refuses to write an `.hwp` copy of a symlinked
    /// `.hwp`, so the repair starts from the file the link points to.
    pub(crate) symlink: bool,
    /// The input is encrypted, so reading it needs the password.
    pub(crate) protected: bool,
    /// A covered-row table holds a formula field, so `convert` to `.hwpx` refuses the document.
    pub(crate) formula: bool,
    pub(crate) operation: RepairOperation,
    pub(crate) caller: Caller,
}

impl RepairFacts {
    /// `content` is the file `doc` was read from, `input` the file the caller was given
    /// ([`RepairInput::of`]).
    pub(crate) fn new(
        doc: &hwp_model::Document,
        content: &Path,
        input: &Path,
        operation: RepairOperation,
    ) -> Self {
        Self {
            input: RepairInput::of(content, input),
            symlink: std::fs::symlink_metadata(input)
                .is_ok_and(|metadata| metadata.file_type().is_symlink()),
            protected: is_encrypted(content),
            formula: hwpx::check_covered_row_formulas(doc).is_err(),
            operation,
            caller: caller(),
        }
    }
}

fn is_encrypted(input: &Path) -> bool {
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

/// One sentence of a repair, in Korean and English.
type Sentence = (&'static str, &'static str);

/// The sentences of a repair, in the order to follow.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Repair(Vec<Sentence>);

impl Repair {
    pub(crate) fn render(&self, language: Language) -> String {
        let mut text = String::from(match language {
            Language::Korean => "해결:",
            Language::English => "Repair:",
        });
        for (korean, english) in &self.0 {
            text.push(' ');
            text.push_str(match language {
                Language::Korean => korean,
                Language::English => english,
            });
        }
        text
    }
}

pub(crate) fn covered_row_repair(facts: &RepairFacts) -> Repair {
    match facts.operation {
        RepairOperation::CreatesGap => {
            return Repair(vec![(
                "모든 행에 셀이 시작하도록 병합 범위를 바꾸거나, 출력을 .hwp로 지정하세요.",
                "Change the merge so that a cell starts in every row, or write .hwp.",
            )]);
        }
        RepairOperation::ValidateUnconvertible { captured_xml: true } => {
            return Repair(vec![(
                "이 표는 원본 XML로 보존된 개체(hp:container 등) 안에 있어 writer가 그 XML을 그대로 \
                 복사하므로 변환으로도 고칠 수 없습니다. 그 개체를 만든 원본에서 표를 고쳐 다시 \
                 내보내세요.",
                "The table is inside an object kept as raw XML (such as hp:container), which \
                 converting copies as it is. Fix the table where the object was made and export it \
                 again.",
            )]);
        }
        RepairOperation::ValidateUnconvertible {
            captured_xml: false,
        } => {
            return Repair(vec![(
                "이 표는 셀이 없거나 rowCnt 밖에서 시작하는 셀이 있어 변환으로도 고칠 수 없습니다. \
                 표를 만든 원본에서 다시 만들어 내보내세요.",
                "The table has no cell, or a cell that starts outside rowCnt, so converting does not \
                 fix it. Build it again at its source and export it.",
            )]);
        }
        _ => {}
    }
    if facts.input == RepairInput::Source {
        return Repair(vec![(
            "원본의 표 격자에서 모든 행에 셀이 시작하도록 고친 뒤 다시 실행하세요.",
            "Change the table in the source so that a cell starts in every row, then rerun.",
        )]);
    }

    let mut text: Vec<Sentence> = Vec::new();
    // `new --from` reads JSON IR through a link.
    if facts.symlink && facts.input != RepairInput::JsonIr {
        text.push((
            "입력이 심볼릭 링크이니, 아래에서는 링크가 가리키는 파일을 입력으로 쓰세요.",
            "The input is a symbolic link: use the file it points to as the input below.",
        ));
    }
    if facts.input == RepairInput::DocumentNamedJson {
        text.push((
            "입력은 이름만 .json인 문서 파일입니다. 먼저 실제 형식의 확장자(.hwpx나 .hwp 등)를 붙인 \
             사본을 만들고, 아래에서 그 사본을 입력으로 쓰세요.",
            "The input is a document file that is only named .json: first copy it to a name with the \
             extension of its real format (such as .hwpx or .hwp), and use that copy as the input \
             below.",
        ));
    }

    // The `.hwp` form keeps the row and Hangul opens it, so it takes every input.
    let by_hand = facts.formula || facts.operation == RepairOperation::SplitCell;
    let json = facts.input == RepairInput::JsonIr;
    text.push(match (facts.caller, json, by_hand) {
        (Caller::Cli, false, false) => (
            "`convert`로 입력을 변환해 새 .hwpx 파일을 만드세요.",
            "Use `convert` to write the input to a new .hwpx file.",
        ),
        (Caller::Cli, false, true) => (
            "`convert`로 입력을 변환해 새 .hwp 사본을 만드세요.",
            "Use `convert` to write the input to a new .hwp copy.",
        ),
        (Caller::Cli, true, false) => (
            "`new --from`으로 이 JSON IR에서 새 .hwpx 파일을 만드세요(`convert`는 JSON을 읽지 않습니다).",
            "Use `new --from` to create a new .hwpx file from this JSON IR (`convert` does not read \
             JSON).",
        ),
        (Caller::Cli, true, true) => (
            "`new --from`으로 이 JSON IR에서 새 .hwp 사본을 만드세요(`convert`는 JSON을 읽지 않습니다).",
            "Use `new --from` to create a new .hwp copy from this JSON IR (`convert` does not read \
             JSON).",
        ),
        // MCP converts strictly by default, which refuses some of these inputs; the CLI does not.
        (Caller::Mcp, false, false) => (
            "`hwp_convert`를 `strict`를 끈 채 호출해 입력에서 새 .hwpx 파일을 만드세요.",
            "Call `hwp_convert` with `strict` off to write the input to a new .hwpx file.",
        ),
        (Caller::Mcp, false, true) => (
            "`hwp_convert`를 `strict`를 끈 채 호출해 입력에서 새 .hwp 사본을 만드세요.",
            "Call `hwp_convert` with `strict` off to write the input to a new .hwp copy.",
        ),
        (Caller::Mcp, true, false) => (
            "입력 파일의 내용을 `hwp_new`의 `json`으로 넘겨 새 .hwpx 파일을 만드세요.",
            "Pass the contents of the input as `json` to `hwp_new` to create a new .hwpx file.",
        ),
        (Caller::Mcp, true, true) => (
            "입력 파일의 내용을 `hwp_new`의 `json`으로 넘겨 새 .hwp 사본을 만드세요.",
            "Pass the contents of the input as `json` to `hwp_new` to create a new .hwp copy.",
        ),
    });
    // JSON IR is never encrypted.
    if facts.protected && !json {
        text.push(match facts.caller {
            Caller::Cli => (
                "입력의 암호는 `--password-stdin`으로 넘기세요.",
                "Give the password of the input with `--password-stdin`.",
            ),
            Caller::Mcp => (
                "입력의 암호는 그 호출의 `password`로 넘기세요.",
                "Give the password of the input as `password` of that call.",
            ),
        });
    }
    if by_hand {
        text.push(if facts.formula {
            (
                "한글에서 그 .hwp 사본을 열어(.hwp는 그 행을 유지해 한글이 엽니다) 표의 병합을 고치고, \
                 계산식이 가리키는 셀을 확인한 뒤 저장하세요.",
                "Open that .hwp copy in Hancom (it opens the .hwp form), fix the merge, check the \
                 cells the formula names and save it.",
            )
        } else {
            (
                "한글에서 그 .hwp 사본을 열어(.hwp는 그 행을 유지해 한글이 엽니다) 표의 병합을 고친 뒤 \
                 저장하세요.",
                "Open that .hwp copy in Hancom (it opens the .hwp form), fix the merge and save it.",
            )
        });
        text.push(match facts.caller {
            Caller::Cli => (
                "그다음 `convert`로 그 사본을 변환해 새 .hwpx 파일을 만드세요.",
                "Then use `convert` to write that copy to a new .hwpx file.",
            ),
            Caller::Mcp => (
                "그다음 `hwp_convert`를 `strict`를 끈 채 호출해 그 사본에서 새 .hwpx 파일을 만드세요.",
                "Then call `hwp_convert` with `strict` off to write that copy to a new .hwpx file.",
            ),
        });
        text.push((
            "사본과 새 파일의 이름은 입력이나 이미 있는 파일과 겹치지 않게 정하세요.",
            "Give the copy and the new file names that differ from the input and from every existing \
             file.",
        ));
    } else {
        text.push((
            "새 파일의 이름은 입력이나 이미 있는 파일과 겹치지 않게 정하세요.",
            "Give the new file a name that differs from the input and from every existing file.",
        ));
    }
    if facts.caller == Caller::Mcp {
        text.push((
            "경로는 입력과 같은 작업 폴더 안이어야 합니다.",
            "Its path has to be in the workspace that holds the input.",
        ));
    }
    if facts.protected && !json {
        text.push(if by_hand {
            (
                "입력과 달리 사본과 새 파일은 암호 없는 평문이니 보관 위치에 주의하세요.",
                "Unlike the input, the copy and the new file are plaintext.",
            )
        } else {
            (
                "입력과 달리 새 파일은 암호 없는 평문이니 보관 위치에 주의하세요.",
                "Unlike the input, the new file is plaintext.",
            )
        });
    }
    match facts.operation {
        RepairOperation::Rerun | RepairOperation::Validate => text.push((
            "그다음 새 파일로 작업하세요. 빈 행을 지우고 그 아래 행 번호를 당기므로 셀 주소를 다시 \
             읽고, 양식 바인딩은 discovery와 계획 검토를 새로 하세요.",
            "Then work on the new file, and read cell addresses again: row numbers change.",
        )),
        RepairOperation::SplitCell => text.push((
            "바로 .hwpx로 바꾸면 빈 행과 함께 나눌 병합도 줄어들어 병합을 먼저 고칩니다. 그다음 새 \
             파일에서 셀 주소를 다시 읽고 아직 필요한 편집만 실행하세요. 병합을 고치면서 이미 나눈 \
             셀이 있으면 그 셀 나누기는 빼세요.",
            "Writing .hwpx directly would shorten the merge to split along with the empty row. Then \
             read cell addresses again on the new file and run only the edits still needed: leave \
             out a split that fixing the merge already made.",
        )),
        // Page mode reads the saved line layout, which `convert` does not write.
        RepairOperation::SplitPages => text.push((
            "쪽 단위 분할에는 저장된 줄 배치가 필요하므로, 새 파일을 한글에서 열어 저장하세요. 그다음 \
             쪽 범위를 다시 확인하고 새 파일을 분할하세요.",
            "Splitting by page needs a saved line layout: open the new file in Hancom and save it. \
             Then check the page ranges again and split the new file.",
        )),
        RepairOperation::SplitRange { source_sha256 } => {
            text.push((
                "그다음 새 파일에서 범위의 시작과 끝 앵커를 다시 고르세요.",
                "Then select the range anchors again on the new file.",
            ));
            if source_sha256 {
                text.push(match facts.caller {
                    Caller::Cli => (
                        "`--source-sha256`도 새 파일의 해시로 바꾸세요.",
                        "Change `--source-sha256` to the hash of the new file too.",
                    ),
                    Caller::Mcp => (
                        "`source_sha256`도 새 파일의 해시로 바꾸세요.",
                        "Change `source_sha256` to the hash of the new file too.",
                    ),
                });
            }
        }
        RepairOperation::TemplateReference => text.push((
            "그다음 템플릿의 참조 경로를 새 파일로 바꾸세요.",
            "Then point the template at the new file.",
        )),
        RepairOperation::Create
        | RepairOperation::CreatesGap
        | RepairOperation::ValidateUnconvertible { .. } => {}
    }
    Repair(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #904: the text of every combination, in both languages, describes the repair and holds
    /// nothing to copy: no invocation, tool call, placeholder, invented file name or edit option.
    #[test]
    fn no_repair_text_holds_anything_to_copy() {
        for facts in every_combination() {
            for language in [Language::Korean, Language::English] {
                let text = covered_row_repair(&facts).render(language);
                for printed in [
                    "ahwp",
                    "<",
                    ">",
                    "{",
                    "}",
                    "repaired",
                    " -o",
                    "--split-cell",
                    "split_cell",
                    "--ops",
                    "hwp_edit",
                ] {
                    assert!(!text.contains(printed), "{printed}: {facts:?}: {text}");
                }
                assert!(!text.contains("  "), "{facts:?}: {text}");
                if facts.symlink
                    && facts.operation == RepairOperation::Rerun
                    && matches!(
                        facts.input,
                        RepairInput::Document | RepairInput::DocumentNamedJson
                    )
                {
                    let link = match language {
                        Language::Korean => "링크가 가리키는 파일",
                        Language::English => "symbolic link: use the file it points to",
                    };
                    assert!(text.contains(link), "{facts:?}: {text}");
                }
            }
        }
    }

    fn every_combination() -> Vec<RepairFacts> {
        let mut all = Vec::new();
        for input in [
            RepairInput::Document,
            RepairInput::DocumentNamedJson,
            RepairInput::JsonIr,
            RepairInput::Source,
        ] {
            for operation in [
                RepairOperation::Rerun,
                RepairOperation::SplitCell,
                RepairOperation::SplitPages,
                RepairOperation::SplitRange {
                    source_sha256: false,
                },
                RepairOperation::SplitRange {
                    source_sha256: true,
                },
                RepairOperation::Create,
                RepairOperation::Validate,
                RepairOperation::TemplateReference,
                RepairOperation::CreatesGap,
                RepairOperation::ValidateUnconvertible {
                    captured_xml: false,
                },
                RepairOperation::ValidateUnconvertible { captured_xml: true },
            ] {
                for protected in [false, true] {
                    for formula in [false, true] {
                        for caller in [Caller::Cli, Caller::Mcp] {
                            for symlink in [false, true] {
                                all.push(RepairFacts {
                                    input,
                                    symlink,
                                    protected,
                                    formula,
                                    operation,
                                    caller,
                                });
                            }
                        }
                    }
                }
            }
        }
        all
    }
}
