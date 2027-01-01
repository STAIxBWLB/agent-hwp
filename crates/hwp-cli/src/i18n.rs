//! CLI language selection and help localization.
//!
//! English is the default; Korean locales display Korean. Explicit `--lang <en|ko>` or
//! `HWP_LANG` settings take precedence over the locale.
//!
//! English doc comments in [`crate::cli`] (= clap help) are canonical; this module owns the
//! canonical Korean overlay. Missing entries silently retain English, so `tests/cli_reference.rs`
//! enforces **a Korean entry for every command and argument**.

use clap::builder::{EnumValueParser, PossibleValue, TypedValueParser};
use clap::{Command, ValueEnum};

use crate::cli::{InstallTarget, SegmentVersion};

/// CLI display language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    Ko,
}

impl Lang {
    /// Accepts `en`, `ko` and locale strings such as `ko_KR.UTF-8`; unknown values return None.
    pub fn parse(value: &str) -> Option<Self> {
        let head = value
            .split(['.', '_', '-', '@'])
            .next()
            .unwrap_or(value)
            .to_ascii_lowercase();
        match head.as_str() {
            "ko" | "kor" | "korean" => Some(Self::Ko),
            "en" | "eng" | "english" | "c" | "posix" => Some(Self::En),
            _ => None,
        }
    }

    /// Determines the display language from the actual process environment.
    ///
    /// Precedence: `--lang <value>` (or `--lang=<value>`) -> `HWP_LANG` -> `LC_ALL` -> `LC_MESSAGES`
    /// -> `LANG` -> English. Scan argv directly because this must run *before* clap prints help.
    pub fn detect() -> Self {
        let args: Vec<String> = std::env::args().collect();
        Self::resolve(&args, |key| std::env::var(key).ok())
    }

    /// Pure-function form of [`Lang::detect`] for tests.
    pub fn resolve<F>(args: &[String], env: F) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        let mut iter = args.iter();
        while let Some(arg) = iter.next() {
            let value = if let Some(rest) = arg.strip_prefix("--lang=") {
                Some(rest.to_string())
            } else if arg == "--lang" {
                iter.next().cloned()
            } else {
                None
            };
            // Ignore invalid values here and let clap report the formal error.
            if let Some(parsed) = value.as_deref().and_then(Self::parse) {
                return parsed;
            }
        }
        for key in ["HWP_LANG", "LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Some(parsed) = env(key).as_deref().and_then(Self::parse) {
                return parsed;
            }
        }
        Self::En
    }
}

/// Normalizes value names and applies the selected help language.
pub fn localize(command: Command, lang: Lang) -> Command {
    let command = normalize_value_names(command);
    match lang {
        Lang::En => command,
        Lang::Ko => translate(command, ""),
    }
}

/// Translates the metadata of a typed enum parser without changing accepted values or their types.
#[derive(Clone)]
struct LocalizedEnum<T: ValueEnum + Clone + Send + Sync + 'static> {
    parser: EnumValueParser<T>,
    help: &'static [(&'static str, &'static str)],
}

impl<T: ValueEnum + Clone + Send + Sync + 'static> LocalizedEnum<T> {
    fn new(help: &'static [(&'static str, &'static str)]) -> Self {
        Self {
            parser: EnumValueParser::new(),
            help,
        }
    }
}

impl<T: ValueEnum + Clone + Send + Sync + 'static> TypedValueParser for LocalizedEnum<T> {
    type Value = T;

    fn parse_ref(
        &self,
        command: &Command,
        arg: Option<&clap::Arg>,
        value: &std::ffi::OsStr,
    ) -> Result<T, clap::Error> {
        self.parser.parse_ref(command, arg, value)
    }

    fn possible_values(&self) -> Option<Box<dyn Iterator<Item = PossibleValue> + '_>> {
        let values = self.parser.possible_values()?;
        Some(Box::new(values.map(|value| {
            match self.help.iter().find(|(name, _)| *name == value.get_name()) {
                Some((_, description)) => value.help(*description),
                None => value,
            }
        })))
    }
}

const KO_SEGMENT_VALUES: &[(&str, &str)] = &[
    (
        "v1",
        "고정된 v0.8.x 엔벌로프. Markdown에서 문단마다 para 세그먼트 하나를 출력합니다.",
    ),
    (
        "v2",
        "공개 v2 엔벌로프. 스키마는 schemas/segment-envelope-v2.schema.json입니다.",
    ),
];

const KO_INSTALL_VALUES: &[(&str, &str)] = &[
    ("claude-code", "~/.claude/skills/hwp/"),
    ("codex", "~/.codex/skills/hwp/"),
    (
        "amazon-quick",
        "~/.quickwork/ 아래의 활성 Amazon Quick Desktop 프로필",
    ),
];

fn normalize_value_names(command: Command) -> Command {
    let normalize = |name: &str| name.to_ascii_lowercase().replace('_', "-");
    command
        .mut_args(|arg| {
            if !arg.get_action().takes_values() {
                return arg;
            }
            let names = arg.get_value_names().map_or_else(
                || vec![normalize(arg.get_id().as_str())],
                |names| names.iter().map(|name| normalize(name.as_str())).collect(),
            );
            arg.value_names(names)
        })
        .mut_subcommands(normalize_value_names)
}

/// `path` is the subcommand name (the root is the empty string). Nested subcommands
/// (`export` under `skill`, etc.) are also keyed by the bare name itself, regardless
/// of depth (e.g. `("export", …)`).
fn translate(command: Command, path: &str) -> Command {
    let command = match lookup(path, "") {
        Some(text) => match KO_SUMMARIES.iter().find(|(name, _)| *name == path) {
            Some((_, summary)) => command.about(*summary).long_about(text),
            None => command.about(text),
        },
        None => command,
    };
    let after = command
        .get_after_help()
        .map(|text| text.to_string().replacen("Examples:", "예시:", 1));
    let command = match after {
        Some(after) => command.after_help(after),
        None => command,
    };
    let mut template = String::from("{before-help}{about-with-newline}\n사용법: {usage}\n");
    if command.get_subcommands().any(|sub| !sub.is_hide_set()) {
        template.push_str("\n명령:\n{subcommands}\n");
    }
    if command
        .get_arguments()
        .any(|arg| arg.is_positional() && !arg.is_hide_set())
    {
        template.push_str("\n인자:\n{positionals}\n");
    }
    template.push_str("\n옵션:\n{options}{after-help}");
    let command = command.help_template(template).mut_args(|arg| {
        let id = arg.get_id().as_str().to_owned();
        let Some(text) = lookup(path, &id) else {
            return arg;
        };
        let summary = KO_FLAG_SUMMARIES
            .iter()
            .find(|(cmd, name, _)| *cmd == path && *name == id)
            .map(|(_, _, summary)| *summary);
        if !arg.get_action().takes_values() {
            return match summary {
                Some(summary) => arg.help(summary).long_help(text),
                None => arg.help(text),
            };
        }
        let mut arg = match (path, id.as_str()) {
            ("cat", "segments") => {
                arg.value_parser(LocalizedEnum::<SegmentVersion>::new(KO_SEGMENT_VALUES))
            }
            ("export", "install") => {
                arg.value_parser(LocalizedEnum::<InstallTarget>::new(KO_INSTALL_VALUES))
            }
            _ => arg,
        };
        let mut help = text.to_owned();
        let values = arg.get_possible_values();
        let has_descriptions = values
            .iter()
            .any(|value| !value.is_hide_set() && value.get_help().is_some());
        if !has_descriptions && !arg.is_hide_possible_values_set() && !values.is_empty() {
            let visible = values
                .iter()
                .filter(|value| !value.is_hide_set())
                .map(|value| value.get_name())
                .collect::<Vec<_>>();
            if !visible.is_empty() {
                help.push_str(&format!(" [가능한 값: {}]", visible.join(", ")));
                arg = arg.hide_possible_values(true);
            }
        }
        let defaults = arg.get_default_values();
        if !arg.is_hide_default_value_set() && !defaults.is_empty() {
            let visible = defaults
                .iter()
                .map(|value| value.to_string_lossy())
                .collect::<Vec<_>>();
            help.push_str(&format!(" [기본값: {}]", visible.join(", ")));
        }
        let arg = arg.hide_default_value(true);
        match summary {
            Some(summary) => arg.help(summary).long_help(help),
            None => arg.help(help),
        }
    });
    command.mut_subcommands(|sub| {
        let name = sub.get_name().to_string();
        translate(sub, &name)
    })
}

fn lookup(path: &str, arg: &str) -> Option<&'static str> {
    KO.iter()
        .find(|(cmd, id, _)| *cmd == path && *id == arg)
        .map(|(_, _, text)| *text)
}

const KO_FLAG_SUMMARIES: &[(&str, &str, &str)] = &[
    ("split", "from", "제목, 책갈피 또는 주소에서 조각 시작하기"),
    ("split", "to", "제목, 책갈피 또는 주소에서 조각 끝내기"),
    ("render", "layout_json", "배치 좌표를 JSON으로 기록하기"),
    ("render", "receipt", "PDF 렌더를 레이아웃·보고서와 묶기"),
    ("new", "doc_foot", "문서 결문 필드 설정하기"),
    (
        "fill",
        "set",
        "자리표시자 값을 설정하거나 문서 조각 삽입하기",
    ),
    ("fill", "forms", "양식 필드도 함께 채우기"),
    ("edit", "insert_para", "앵커 뒤에 문단 삽입하기"),
    ("edit", "insert_para_before", "앵커 앞에 문단 삽입하기"),
    ("edit", "delete_para", "텍스트를 기준으로 문단 지우기"),
    ("edit", "add_row", "표에 행 추가하기"),
    ("edit", "add_col", "표에 열 추가하기"),
    ("edit", "clone_table", "앵커 뒤에 표 복제하기"),
    ("edit", "set_para", "문단 서식 설정하기"),
    ("edit", "set_cell_para", "셀 전체의 문단 서식 설정하기"),
    ("edit", "set_page", "용지 크기, 여백 또는 방향 설정하기"),
];

const KO_SUMMARIES: &[(&str, &str)] = &[
    ("", "HWP와 HWPX 문서 다루기"),
    ("info", "문서 정보 보기"),
    ("cat", "문서 텍스트 추출하기"),
    ("grep", "문서 텍스트 검색하기"),
    ("convert", "문서 형식 변환하기"),
    ("merge", "입력 순서대로 문서 병합하기"),
    ("split", "문서를 구역이나 쪽 범위로 나누기"),
    ("render", "문서 쪽 렌더링하기"),
    ("new", "새 문서 만들기"),
    ("compose", "명세로 문서 조립하기"),
    ("template", "양식과 데이터로 문서 만들기"),
    ("diff", "렌더 결과와 기준 PNG 비교하기"),
    ("compare", "두 문서 비교하기"),
    ("edit", "문서 편집하기"),
    ("fields", "문서 필드 나열하기"),
    ("bookmarks", "책갈피 나열하기"),
    ("styles", "문서 스타일 나열하기"),
    ("slots", "양식 자리표시자 나열하기"),
    ("fill", "양식 자리표시자 채우기"),
    ("validate", "문서 구조 검사하기"),
    ("redact", "개인정보 가리기"),
    ("lint", "문서 표기와 구조 검사하기"),
    ("certify", "정책에 따라 문서 인증하기"),
    ("corpus", "구조화 문서 코퍼스 검증하기"),
    ("mcp", "표준 입출력 MCP 서버 시작하기"),
    ("serve", "HTTP MCP 서버 시작하기"),
    ("update", "ahwp 업데이트 확인하거나 설치하기"),
    ("paper", "학술지 양식 점검과 원고 작성하기"),
    ("inspect", "논문 역할별 스타일 맵 제안하기"),
    ("build", "마크다운 원고를 학술지 양식으로 만들기"),
    ("anonymize", "심사용으로 저자 신원 찾거나 지우기"),
    ("skill", "내장 에이전트 스킬 관리하기"),
    ("export", "내장 스킬 내보내거나 설치하기"),
    ("dump", "레코드와 패키지 구조 보기"),
];

/// Korean help overlay: `(subcommand, argument id, text)`.
/// An empty subcommand means the root; an empty argument id means the command description.
pub const KO: &[(&str, &str, &str)] = &[
    ("", "", "HWP/HWPX 문서 처리 도구"),
    (
        "",
        "lang",
        "도움말과 공통 CLI 오류 표시 언어 (기본: 로케일, 없으면 영문). HWP_LANG로도 지정 가능",
    ),
    (
        "paper",
        "",
        "학술지 양식을 점검하거나 원고를 작성하고 심사용으로 검사합니다.",
    ),
    ("inspect", "", "논문 역할별 스타일 맵 제안"),
    ("inspect", "template", "학술지 HWP/HWPX 양식"),
    ("inspect", "output", "paper-map-v1 JSON 파일 저장"),
    (
        "inspect",
        "json",
        "논문 스타일 맵을 JSON으로 표준 출력에 표시",
    ),
    (
        "build",
        "",
        "맵에 지정된 학술지 스타일로 예시 본문을 바꾸고 원고를 작성합니다.",
    ),
    ("build", "template", "학술지 HWP/HWPX 양식"),
    ("build", "map", "검토한 paper-map-v1 JSON"),
    ("build", "from", "YAML 머리말이 있는 마크다운 원고"),
    (
        "build",
        "math",
        "원고 수식 문법 (미지정 시 달러 구분 텍스트 유지; 지정값: latex 또는 hwp)",
    ),
    (
        "build",
        "root",
        "이미지 참조를 허용할 디렉터리 (반복 가능; 이 밖의 이미지는 거부)",
    ),
    (
        "build",
        "output",
        "작성한 원고 저장: .hwp는 HWP 5.0, .hwpx는 HWPX로 작성 (다른 확장자는 거부)",
    ),
    ("build", "variant", "심사용 또는 최종 원고 선택"),
    (
        "build",
        "bib",
        "인용을 확인하고 참고문헌을 작성할 BibTeX 또는 CSL-JSON 파일",
    ),
    (
        "build",
        "report",
        "paper-build-report-v1 JSON을 표준 출력에 표시",
    ),
    (
        "anonymize",
        "",
        "저자를 드러내는 항목(문서 정보, 문서 이력, 논문 맵의 저자·소속·감사의 글·저자 소개 역할 문단, 지정한 이름·이메일·ORCID, 자동으로 지울 수 없는 캡션, 미리보기와 저장된 데이터, 파일 이름)을 보고합니다. -o를 주면 지운 사본을 쓰고, 다시 검사해 깨끗할 때만 저장하며 입력은 바꾸지 않습니다. 검출이 남으면 종료 코드 1",
    ),
    ("anonymize", "input", "HWP/HWPX 원고"),
    (
        "anonymize",
        "map",
        "저자·소속·감사의 글·저자 소개 스타일을 지정한 paper-map-v1 JSON",
    ),
    ("anonymize", "names", "찾을 이름·이메일·ORCID (쉼표로 구분)"),
    (
        "anonymize",
        "from",
        "front matter에 저자 목록이 있는 Markdown 원고",
    ),
    ("anonymize", "output", "지운 사본 저장 (입력 파일은 불가)"),
    (
        "anonymize",
        "json",
        "anonymize-report-v1 JSON을 표준 출력에 표시",
    ),
    ("", "color", "사람이 읽는 출력의 색상 모드"),
    ("", "ascii", "사람이 읽는 출력에 ASCII 기호 사용"),
    // info
    ("info", "", "파일 정보 표시: 포맷/버전/속성/스트림 목록"),
    ("info", "file", "대상 HWP/HWPX 파일"),
    (
        "info",
        "json",
        "HWP/HWPX 문서 보호에 따른 다시 쓰기 가능 여부를 포함해 JSON으로 출력",
    ),
    (
        "info",
        "body_stats",
        "본문을 파싱해 표 배치 수(전체/인라인/부유)도 출력. 기본은 컨테이너만 읽음(본문이 깨진 파일도 진단 가능)",
    ),
    // cat
    ("cat", "", "텍스트 추출"),
    ("cat", "file", "대상 HWP/HWPX 파일"),
    ("cat", "json", "JSON으로 출력"),
    ("cat", "format", "출력 포맷"),
    ("cat", "password", "명령줄에서 직접 입력할 암호"),
    (
        "cat",
        "password_stdin",
        "표준 입력에서 UTF-8 암호 한 줄 읽기",
    ),
    ("cat", "preview", "본문 파싱 없이 PrvText 미리보기만 출력"),
    (
        "cat",
        "with_header_footer",
        "머리말/꼬리말 텍스트도 추출에 포함 (기본: 제외)",
    ),
    (
        "cat",
        "with_hidden",
        "숨은 설명 텍스트도 추출에 포함 (기본: 제외)",
    ),
    (
        "cat",
        "with_memos",
        "본문 뒤에 문서의 메모를 덧붙여 출력: 번호, 메모가 달린 글자, UTC 작성 시각, 내용 (plain/markdown). 작성자는 --memo-authors를 함께 줄 때만 출력",
    ),
    (
        "cat",
        "memo_authors",
        "--with-memos와 함께, 각 메모의 작성자(계정 이름)도 출력",
    ),
    (
        "cat",
        "with_segments",
        "각 출력 문자 범위의 원본 좌표를 한 줄 JSON 봉투로 함께 출력. 버전은 --segments로 고른다 — v1은 markdown 전용, v2는 --format json도 받는다",
    ),
    (
        "cat",
        "segments",
        "--with-segments 봉투 버전. v1은 바이트가 고정된 v0.8.x 봉투(markdown 전용), v2는 7종 세그먼트·안정 id·세그먼트별 스타일을 담고 markdown과 json에서 쓸 수 있다",
    ),
    // grep
    (
        "grep",
        "",
        "문단 텍스트 검색 (grep 의미 — 일치 없으면 종료 코드 1)",
    ),
    ("grep", "pattern", "검색 패턴 (부분 문자열 일치)"),
    ("grep", "file", "대상 HWP/HWPX 파일"),
    ("grep", "ignore_case", "대소문자 무시 일치"),
    // convert
    ("convert", "", "포맷 변환"),
    ("convert", "password", "명령줄에서 직접 입력할 암호"),
    (
        "convert",
        "password_stdin",
        "표준 입력에서 UTF-8 암호 한 줄 읽기",
    ),
    (
        "convert",
        "inputs",
        "입력 HWP/HWPX 파일들 (\"-\"는 stdin; 여러 입력은 --out-dir 필요)",
    ),
    (
        "convert",
        "output",
        "출력 파일 경로 (\"-\"는 텍스트 포맷(md/json/html/txt/csv)에 한해 stdout; 단일 입력에서 필수)",
    ),
    (
        "convert",
        "out_dir",
        "여러 입력의 출력 디렉터리 (파일명은 \"<스템>.<확장자>\", --to 필요)",
    ),
    ("convert", "to", "출력 포맷 (생략 시 확장자에서 추론)"),
    (
        "convert",
        "strict",
        "변환 중 보존 불가능한(opaque) 데이터 발견 시 실패 처리",
    ),
    (
        "convert",
        "loss_report",
        "typed 보존 ledger(hwp-preservation-report-v1)를 JSON으로 기록 — 무손실 성공 시에도 작성 (단일 입력 전용). 보존 검사는 hwp/hwpx 출력에서만 실행되므로 그 외 포맷(docx, md 등)의 ledger에는 레거시(HWPML, HWP 3.x) 리더가 생략한 내용만 남는다",
    ),
    (
        "convert",
        "preserve_layout",
        "줄 배치 캐시 보존 (무수정 왕복 전용 — 한글은 내용과 어긋난 줄 배치를 변조로 판정하므로 기본은 제거)",
    ),
    (
        "convert",
        "embed_bin",
        "JSON 출력 시 첨부 바이너리(이미지)를 base64로 임베드 (자급식 JSON)",
    ),
    (
        "convert",
        "media_dir",
        "(md) 이미지 추출 디렉터리 — 기본 \"<출력스템>.media\". 상대경로는 출력 파일 기준으로 해석하고 링크는 입력한 경로 그대로 쓴다 (예: figs)",
    ),
    (
        "convert",
        "with_header_footer",
        "(md) 머리말/꼬리말 텍스트도 포함 (기본: 제외)",
    ),
    (
        "convert",
        "with_hidden",
        "(md) 숨은 설명 텍스트도 포함 (기본: 제외)",
    ),
    (
        "convert",
        "font_dir",
        "(pdf) 추가 폰트 디렉터리 (반복 가능, 기본: HWP_FONT_DIR 또는 fonts/)",
    ),
    // merge
    (
        "merge",
        "",
        "여러 HWP5/HWPX 입력을 하나로 병합 (입력마다 구역 하나, 인자 순서대로 이어붙임; 쪽/각주/차례 번호는 각 입력의 시작/이어달기 설정을 그대로 유지하므로 병합 후 수동 조정이 필요할 수 있음)",
    ),
    ("merge", "password", "명령줄에서 직접 입력할 암호"),
    (
        "merge",
        "password_stdin",
        "표준 입력에서 UTF-8 암호 한 줄 읽기",
    ),
    (
        "merge",
        "inputs",
        "입력 HWP/HWPX 파일들, 2개 이상, 이어붙이는 순서대로 (표준 입력 \"-\"는 지원하지 않음 — 파일 경로를 직접 지정)",
    ),
    (
        "merge",
        "output",
        "출력 파일 경로 (\".hwp\"는 HWP5, \".hwpx\"는 HWPX로 저장)",
    ),
    (
        "merge",
        "strict",
        "병합 중 보존 불가능한(opaque) 데이터 발견 시 실패 처리",
    ),
    (
        "merge",
        "loss_report",
        "typed 보존 ledger(hwp-preservation-report-v1)를 JSON으로 기록 — 무손실 성공 시에도 작성",
    ),
    // split
    (
        "split",
        "",
        "문서 하나를 여러 출력으로 분할 (기본은 구역 단위; 페이지 범위는 --pages로 opt-in하며 한글 자체 쪽 나누기와 다를 수 있는 추정치)",
    ),
    ("split", "password", "명령줄에서 직접 입력할 암호"),
    (
        "split",
        "password_stdin",
        "표준 입력에서 UTF-8 암호 한 줄 읽기",
    ),
    ("split", "input", "입력 HWP/HWPX 파일"),
    (
        "split",
        "out_dir",
        "출력 디렉터리 (파일명은 \"<입력 stem>-NNN.<소문자 입력 확장자>\")",
    ),
    (
        "split",
        "pages",
        "구역 대신 나눌 페이지 범위, \"N\" 또는 \"N-M\" (1부터 시작, 포함, 반복 가능). 경계는 한글이 문서 레이아웃 캐시에 저장한 페이지 시작 지점에서 가져오며, 문단 중간에 걸치면 다음 문단 시작으로 보정됩니다 — 한글 자체 쪽 나누기와 다를 수 있는 추정치입니다",
    ),
    (
        "split",
        "from",
        "분할 대신 형식 있는 범위 하나를 추출 — 시작 지점: \"heading:<제목>\"(`ahwp cat`이 출력하는 문단 자신의 텍스트와 같은 본문 문단 하나. 탭·줄바꿈·고정 공백 포함), \"bookmark:<이름>\", \"at:<구역>.<문단>\"(둘 다 0부터). 범위는 한 구역의 최상위 본문 문단 연속 구간이라 표는 통째로 포함되며, 조각은 구역 설정·전체 머리·조각이 쓰는 바이너리를 모두 유지합니다. 바이너리는 조각 어디에서도 쓰이지 않음이 증명될 때에만 빠지며, 도구가 읽을 수 없는 참조(이미지 채움, 원본 도형·OLE 개체)가 있으면 모두 유지하고 그 자리를 보고합니다",
    ),
    (
        "split",
        "to",
        "범위 끝 지점, --from과 같은 문법 (기본: 시작 지점이 속한 구역의 끝)",
    ),
    (
        "split",
        "end_exclusive",
        "--to 문단을 범위에서 제외 (기본은 포함)",
    ),
    (
        "split",
        "source_sha256",
        "선택을 만든 원본 파일의 SHA-256(16진수) — 다른 파일이면 아무것도 쓰기 전에 거부",
    ),
    (
        "split",
        "range_report",
        "범위 보고서(hwp-range-extraction-v1: 원본 해시, 지점 종류와 주소(지점 텍스트는 담지 않음), 원본→출력 주소, 유지·미검증 유지·제외·형식이 버린 바이너리, 읽을 수 없는 참조 자리)를 JSON으로 기록 — 조각과 함께 게시. 지정하지 않으면 기록하지 않으며 --loss-report와 같은 파일일 수 없습니다",
    ),
    (
        "split",
        "strict",
        "분할 중 보존 불가능한(opaque) 데이터 발견 시 실패 처리",
    ),
    (
        "split",
        "loss_report",
        "typed 보존 ledger(hwp-preservation-report-v1)를 JSON으로 기록 — 무손실 성공 시에도 작성",
    ),
    // render
    ("render", "", "페이지 렌더링"),
    ("render", "password", "명령줄에서 직접 입력할 암호"),
    (
        "render",
        "password_stdin",
        "표준 입력에서 UTF-8 암호 한 줄 읽기",
    ),
    ("render", "input", "입력 HWP/HWPX 파일"),
    ("render", "output", "출력 파일 경로"),
    ("render", "pages", "페이지 범위: \"1\", \"1-3\", \"all\""),
    ("render", "dpi", "해상도 DPI (유한한 36..=600)"),
    ("render", "format", "출력 포맷 (생략 시 확장자에서 추론)"),
    (
        "render",
        "report",
        "기계 판독 렌더 보고서(JSON)를 원자적으로 기록",
    ),
    (
        "render",
        "layout_json",
        "쪽별 세그먼트 기하(hwp-render-layout-v1)를 원자적으로 기록. 상자는 쪽 좌상단을 원점으로 한 포인트 단위라 PNG·SVG·PDF와 모든 --dpi에서 동일한 파일이 나옴. 기록은 옵트인이며 비용은 비대칭: 이 플래그가 없으면 비용이 전혀 없고, 있으면 스팬 기록을 위해 문서를 한 번 더 배치하므로 렌더 시간이 대략 두 배가 됨",
    ),
    (
        "render",
        "receipt",
        "입력, PDF, --layout-json 파일, --report 파일의 SHA-256과 선택한 쪽, 렌더러 버전, 폰트 적용 범위를 담은 영수증(hwp-render-receipt-v1)을 기록. PDF 출력과 --layout-json, --report가 모두 필요하며, 다른 파일을 모두 쓴 뒤 마지막에만 기록함. 이 경로에는 아직 아무것도 없어야 하며, 있는 파일을 지우거나 덮어쓰지 않음",
    ),
    ("render", "font_dir", "추가 폰트 디렉터리 (반복 가능)"),
    // new
    ("new", "", "새 문서 생성"),
    ("new", "output", "출력 HWP/HWPX 경로"),
    ("new", "from", "입력 markdown/JSON 파일 (생략 시 빈 문서)"),
    (
        "new",
        "math",
        "Markdown 수식 파싱 켜기 (미지정 시 달러 구분 텍스트 유지; 지정값: latex 또는 hwp)",
    ),
    (
        "new",
        "template",
        "내장 문서 템플릿을 영문 슬러그 또는 한국어 별칭으로 사용 (--list-templates 참고). 자체 프로필과, 템플릿의 {{슬롯}}을 기본값으로 갖는 네이티브 두문/결문 프레임을 함께 가져온다. --from과는 함께 쓸 수 없고, --preset과 프레임 플래그는 그 기본값을 하나씩 덮어쓴다",
    ),
    (
        "new",
        "list_templates",
        "내장 문서 템플릿(슬러그·한국어 별칭)을 모두 나열하고 종료; -o 불필요",
    ),
    (
        "new",
        "set_meta",
        "메타데이터 설정 \"키=값\" (키: title|author|subject|keywords, 반복 가능)",
    ),
    (
        "new",
        "preset",
        "공문서 프로필 (markdown 입력 전용): official/report/plan/notice/minutes/press. 기존·한국어 별칭은 하나의 프로필로 정규화. official·report는 공문서식 머리글 번호 사다리(Ⅰ./1./가./1))도 함께 선택하고, 나머지 프로필과 프리셋 생략 시에는 절 번호 사다리(1./1-1./1-1-1.)를 유지",
    ),
    ("new", "margin_top", "위쪽 페이지 여백(mm, 0..=200)"),
    ("new", "margin_bottom", "아래쪽 페이지 여백(mm, 0..=200)"),
    ("new", "margin_left", "왼쪽 페이지 여백(mm, 0..=200)"),
    ("new", "margin_right", "오른쪽 페이지 여백(mm, 0..=200)"),
    (
        "new",
        "strict",
        "markdown import가 내용을 드롭하면(HTML 블록 계약 위반) 실패 처리. 기본: 경고 후 진행 (종료 코드 0)",
    ),
    (
        "new",
        "doc_head",
        "공문서 두문 블록 \"키=값\" (키: 기관명|수신|경유, 반복 가능)",
    ),
    (
        "new",
        "doc_foot",
        "공문서 결문 블록 \"키=값\" (키: 발신명의, 기안자, 검토자, 결재자, 협조자, 시행번호, 시행일자, 접수번호, 접수일자, 주소, 홈페이지, 전화, 팩스, 이메일, 공개구분, 수신자, 반복 가능. 수신자는 두문이 \"수신자 참조\"인 다수 수신 문서의 수신처 목록으로, 지정할 때만 결문 마지막 줄로 나온다)",
    ),
    (
        "new",
        "notice_head",
        "공고문 머리 블록 \"키=값\" (키: 기관명|공고번호, 반복 가능)",
    ),
    (
        "new",
        "notice_foot",
        "공고문 꼬리 블록 \"키=값\" (키: 공고일자|발신명의, 반복 가능)",
    ),
    (
        "new",
        "section_strips",
        "번호 붙은 3수준 제목(`### N. 제목`)을 1x3 절 띠 표로 바꾼다: 음영 번호 칸, 여백 칸, 아래 테두리 제목 칸. `cat --format markdown`에서 같은 제목으로 읽힌다. markdown 입력 전용, 기본 꺼짐",
    ),
    (
        "new",
        "toc",
        "`##`·`###` 제목(개요 2·개요 3 스타일, `#` 제목은 제외)을 나열한 앞쪽 목차를 넣고, 쪽 번호는 레이아웃 계산으로 채운다. 본문 쪽 번호는 목차 다음 쪽에서 1부터 다시 시작한다. 쪽 나눔은 글꼴에 따라 달라지므로 --font-dir(또는 HWP_FONT_DIR)로 문서 글꼴을 지정한다. markdown 입력 전용, 기본 꺼짐",
    ),
    (
        "new",
        "font_dir",
        "--toc용 폰트 디렉터리: 목차 레이아웃 계산과, .hwp 출력이면 줄 캐시 합성·미리보기에 씀 (반복 가능, HWP_FONT_DIR보다 우선)",
    ),
    (
        "new",
        "press_head",
        "보도자료 머리 블록 \"키=값\" (키: 기관명|보도시점|배포일|담당부서|담당자|연락처, 반복 가능)",
    ),
    (
        "new",
        "table_placement",
        "표 배치: inline은 글자처럼 취급(기존 동작), floating은 문단에 고정해 긴 표가 페이지를 넘어 나뉠 수 있게 함. 입력이 만드는 모든 표에 적용, 그림은 영향 없음. 생략 시 기존 기본(명시적 배치 없음)",
    ),
    // compose
    (
        "compose",
        "",
        "DocumentSpec v1/v2(JSON/YAML)에서 구조 문서를 deterministic 합성",
    ),
    (
        "compose",
        "spec",
        "DocumentSpec v1/v2 입력 파일(.json, .yaml, .yml)",
    ),
    ("compose", "output", "출력 HWP/HWPX"),
    (
        "compose",
        "format",
        "입력 포맷 (생략 시 spec 확장자에서 추론)",
    ),
    (
        "compose",
        "dry_run",
        "검증·컴파일 보고서만 생성하고 파일은 쓰지 않음",
    ),
    ("compose", "report", "실행 보고서를 JSON으로 출력"),
    (
        "compose",
        "allow_visual_fallback",
        "[deprecated] v1 호환 전용 — v2는 이 정책 덮어쓰기를 거부한다",
    ),
    // template
    (
        "template",
        "",
        "TemplateSpec/Data v1에서 typed native HWP/HWPX 생성",
    ),
    (
        "template",
        "template",
        "TemplateSpec v1 입력 파일(.json, .yaml, .yml)",
    ),
    (
        "template",
        "data",
        "TemplateData v1 입력 파일(.json, .yaml, .yml)",
    ),
    ("template", "output", "출력 HWP/HWPX"),
    (
        "template",
        "template_format",
        "TemplateSpec 입력 포맷 (생략 시 확장자에서 추론)",
    ),
    (
        "template",
        "data_format",
        "TemplateData 입력 포맷 (생략 시 확장자에서 추론)",
    ),
    (
        "template",
        "dry_run",
        "실제 확장·writer·검증 경로를 실행하되 결과 파일은 게시하지 않음",
    ),
    (
        "template",
        "report",
        "preservation/expansion 보고서를 JSON으로 출력",
    ),
    // diff
    (
        "diff",
        "",
        "같은 DPI에서 렌더한 쪽을 한컴 기준 PNG와 대조한다. 잉크 적용률은 기준 이미지 대비 잉크 양을 나타낸다. 위치 오프셋은 가로·세로 정렬 오차를 픽셀로 표시한다. 픽셀 차이율은 허용 오차를 넘긴 픽셀의 비율이며 평균 절대 오차는 255점 척도다.",
    ),
    ("diff", "input", "입력 HWP/HWPX 파일"),
    (
        "diff",
        "ref",
        "한글에서 같은 페이지를 같은 DPI로 내보낸 기준 PNG",
    ),
    ("diff", "page", "비교할 페이지 (1-기반)"),
    ("diff", "dpi", "해상도 DPI (유한한 36..=600)"),
    (
        "diff",
        "out",
        "차이 이미지 출력 경로 (생략 시 <ref>.diff.png)",
    ),
    ("diff", "font_dir", "추가 폰트 디렉터리 (반복 가능)"),
    (
        "diff",
        "tolerance",
        "채널 차이 허용 오차 (이하면 동일 취급)",
    ),
    ("diff", "json", "JSON으로 출력"),
    (
        "diff",
        "format",
        "리포트 출력 형식 (json = 기계 판독, parity 배치 러너용)",
    ),
    (
        "diff",
        "ours_png",
        "문서 렌더 대신 이 래스터(우리 PDF의 pdftoppm 결과)를 --ref와 비교; 입력 경로는 리포트 기록용",
    ),
    // compare
    (
        "compare",
        "",
        "두 문서의 텍스트·구조 차이를 보고하고 둘 다 수정하지 않음 (한글 기준 PNG와 비교하는 diff와 다름). \
         종료 코드는 diff(1) 관례를 따름: 0 동일, 1 차이 발견, 2 실행 자체 실패 — \
         --strict 없이는 항상 0을 반환하는 lint와 의도적으로 다름",
    ),
    ("compare", "a", "첫 번째 HWP/HWPX 파일"),
    ("compare", "b", "두 번째 HWP/HWPX 파일"),
    ("compare", "json", "JSON으로 출력"),
    ("compare", "format", "리포트 출력 형식"),
    ("compare", "password", "명령줄에서 직접 입력할 암호"),
    (
        "compare",
        "password_stdin",
        "표준 입력에서 UTF-8 암호 한 줄 읽기",
    ),
    // edit
    (
        "edit",
        "",
        "기존 문서 편집 (텍스트 치환·표 셀 설정) — 이미지·서식 보존",
    ),
    (
        "edit",
        "input",
        "입력 HWP/HWPX 파일. JSON IR(.json) 입력은 JSON과 Markdown 출력만 지원합니다. HWP/HWPX로 저장하려면 먼저 `ahwp new --from`으로 문서를 만든 뒤 편집하세요.",
    ),
    ("edit", "output", "출력 파일 경로"),
    (
        "edit",
        "replace",
        "텍스트 치환 \"찾기=>바꾸기\" (반복 가능, 모든 일치 치환)",
    ),
    (
        "edit",
        "set_cell",
        "표 셀 설정 \"표:행:열=값\" (반복 가능, 0-기반 인덱스)",
    ),
    (
        "edit",
        "set_cell_by_label",
        "양식 레이블의 값 셀 설정 \"레이블=값\" (반복 가능, 정확 일치)",
    ),
    (
        "edit",
        "label_table",
        "모든 --set-cell-by-label 요청을 이 0-기반 재귀 표 인덱스로 제한",
    ),
    (
        "edit",
        "set_field",
        "필드/누름틀 채우기 \"이름=값\" (반복 가능 — ahwp fields로 이름 확인)",
    ),
    (
        "edit",
        "set_meta",
        "메타데이터 설정 \"키=값\" (키: title|author|subject|keywords, 반복 가능)",
    ),
    (
        "edit",
        "create_field",
        "누름틀 생성 \"앵커=>이름\" 또는 \"앵커=>이름=값\" — 앵커 텍스트 뒤에 %clk 필드 삽입 (반복 가능)",
    ),
    (
        "edit",
        "create_bookmark",
        "책갈피 생성 \"앵커=>이름\" — 앵커 텍스트 뒤에 bokm 지점 표식 삽입 (반복 가능)",
    ),
    (
        "edit",
        "create_hyperlink",
        "하이퍼링크 생성 \"앵커=>URL\" 또는 \"앵커=>표시=>URL\" — 앵커 뒤에 %hlk 삽입 (반복 가능)",
    ),
    (
        "edit",
        "insert_image",
        "이미지 삽입 \"앵커=>경로\" 또는 \"앵커=>경로@너비x높이\"(mm) — 앵커 뒤에 그림 삽입 (반복 가능)",
    ),
    (
        "edit",
        "seal",
        "도장 날인 \"앵커=>경로\" 또는 \"앵커=>경로@크기mm\" — 앵커 문구 위에 도장 부유 배치. \
         도장은 글 앞에 떠서 겹치므로 배경이 불투명하면 아래 내용을 가린다 — 배경이 투명한 \
         이미지를 쓸 것 (반복 가능)",
    ),
    (
        "edit",
        "set_format",
        "글자 서식 \"찾기:속성=값,...\" (속성: bold|italic|underline|strike|size|color|font; \
         예: \"제목:bold=on,size=16,color=#FF0000,font=맑은 고딕\")",
    ),
    (
        "edit",
        "set_align",
        "문단 정렬 \"찾기=정렬\" (left/right/center/justify/distribute)",
    ),
    (
        "edit",
        "insert_para",
        "문단 삽입 \"앵커=>텍스트\" — 앵커가 있는 문단 뒤에 새 문단. 앵커는 표 셀·중첩 표·캡션 안에서도 찾는다 (반복 가능)",
    ),
    (
        "edit",
        "insert_para_before",
        "문단 삽입(앞) \"앵커=>텍스트\" — 앵커가 있는 문단 앞에 새 문단. 앵커는 표 셀·중첩 표·캡션 안에서도 찾는다 (반복 가능)",
    ),
    (
        "edit",
        "delete_para",
        "문단 삭제 \"텍스트\" — 텍스트가 있는 문단 삭제. 표 셀·캡션 안도 지우며, 리스트마다 최소 1문단은 남긴다 (반복 가능)",
    ),
    (
        "edit",
        "add_row",
        "표 행 추가 \"표[:위치[:개수[:템플릿행]]]\" — 위치 생략·end면 끝, 숫자면 그 행 앞에 삽입 (반복 가능, 0-기반; 병합 표도 지원)",
    ),
    (
        "edit",
        "add_col",
        "표 열 추가 \"표[:위치[:개수]]\" — 위치 생략·end면 끝, 숫자면 그 열 앞에 삽입. 전체 폭 유지(기존 열 균등 축소). 병합 표도 지원 (반복 가능, 0-기반)",
    ),
    (
        "edit",
        "delete_row",
        "표 행 삭제 \"표:행\" — N번째 표의 R행 (반복 가능, 0-기반; 병합 행은 거부)",
    ),
    (
        "edit",
        "delete_col",
        "표 열 삭제 \"표:열\" — N번째 표의 열 삭제. 전체 폭 유지(남은 열에 재분배). 병합 셀은 축소 (반복 가능, 0-기반)",
    ),
    (
        "edit",
        "merge_cells",
        "셀 병합 \"표:r1:c1:r2:c2\" — 사각 영역을 좌상단 앵커로 병합 (반복 가능, 0-기반)",
    ),
    (
        "edit",
        "split_cell",
        "셀 분할 \"표:행:열\" — 병합 셀을 1×1로 분해 (반복 가능, 0-기반)",
    ),
    (
        "edit",
        "add_table",
        "표 삽입 \"앵커=>행JSON\" — 앵커 문단 뒤에 균일 표 삽입. 행JSON은 문자열 배열의 배열 (반복 가능)",
    ),
    (
        "edit",
        "clone_table",
        "표 복제 \"원본표=>앵커[=>blank|keep]\" — N번째 표(0-기반, 재귀 순서)를 깊은 복제해 앵커 문단 뒤에 삽입. blank(기본)는 구조·서식만 남기고 셀 내용을 비우고, keep은 지원 콘텐츠(중첩 표·그림)까지 복제(id 재부여) (반복 가능)",
    ),
    (
        "edit",
        "set_para",
        "문단 모양 \"찾기=>키:값[,키:값]\" — 키: line-spacing(% 또는 Npt), indent, left, right, top, bottom (mm), align (left|right|center|justify|distribute) (반복 가능)",
    ),
    (
        "edit",
        "set_cell_para",
        "셀 문단 모양 \"표:행:열=>키:값[,키:값]\" — 앵커 없이 그 셀의 모든 문단에 적용. 키는 --set-para와 같고, 한 번의 실행에서 --set-cell 뒤에 돈다 (반복 가능, 0-기반)",
    ),
    (
        "edit",
        "set_page",
        "페이지 설정 \"키:값\" — 키: width, height, margin-left, margin-right, margin-top, margin-bottom (mm), orientation (portrait|landscape) (반복 가능)",
    ),
    (
        "edit",
        "delete_image",
        "그림 삭제 \"앵커\" — 앵커 문단의 그림 삭제 (반복 가능)",
    ),
    (
        "edit",
        "delete_table",
        "표 삭제 \"n\"(0-기반 인덱스) 또는 \"앵커\"(앵커 문단의 표) (반복 가능)",
    ),
    (
        "edit",
        "delete_field",
        "필드 삭제 \"이름\" (반복 가능; 이름은 ahwp fields로 확인)",
    ),
    (
        "edit",
        "delete_bookmark",
        "책갈피 삭제 \"이름\" (반복 가능; 이름은 ahwp bookmarks로 확인)",
    ),
    (
        "edit",
        "style_tables",
        "공문서 프리셋으로 모든 적용 대상 표 스타일링(헤더 셰이딩·굵게·가운데 정렬, 내용비례 폭) — official|report|plan|notice|minutes|press. 1열 표(테두리 블록)는 건너뜀. 두 번 적용해도 바이트 동일",
    ),
    (
        "edit",
        "table_placement",
        "표 배치 설정: inline은 글자처럼 취급 복원, floating은 문단 고정으로 긴 표가 페이지를 넘어 나뉠 수 있게 함. 모든 표 또는 --table로 한 표만. 두 번 적용해도 바이트 동일",
    ),
    (
        "edit",
        "table",
        "--table-placement를 이 0-기반 재귀 표 인덱스 하나로 제한 (--label-table과 같은 주소 체계)",
    ),
    ("edit", "verify", "쓰기 후 재읽기로 검증"),
    (
        "edit",
        "allow_partial",
        "일부 요청이 대상을 찾지 못해도 일치한 편집만 게시 (기본: 하나라도 미적용이면 실패)",
    ),
    (
        "edit",
        "ops",
        "편집 연산 JSON 파일(edit-ops-v1 배열)로 일괄 적용 (\"-\"는 표준 입력; 개별 편집 플래그와 함께 쓸 수 없음)",
    ),
    (
        "edit",
        "report",
        "각 연산의 상태·건드린 조각 수·변경된 segment id(전/후 쌍)를 담은 edit-report-v1 JSON 파일을 이 경로에 씀 — \"ahwp compose --report\"(표준 출력으로만 찍는 플래그)와 달리 파일 경로를 받으며, --loss-report와 같은 모양",
    ),
    (
        "edit",
        "dry_run",
        "배치 전체를 메모리에서 실제 writer·검증 경로로 적용하되 출력 파일은 게시하지 않음. --report가 없으면 edit-report-v1 보고서를 표준 출력에 찍음",
    ),
    // fields / bookmarks / slots
    ("fields", "", "필드/누름틀 목록 표시 (이름·종류·값)"),
    ("fields", "file", "대상 HWP/HWPX 파일"),
    ("fields", "json", "JSON으로 출력"),
    ("bookmarks", "", "책갈피 목록 표시 (이름)"),
    ("bookmarks", "file", "대상 HWP/HWPX 파일"),
    ("bookmarks", "json", "JSON으로 출력"),
    (
        "styles",
        "",
        "이름 있는 스타일 목록 표시 (해석된 속성, used_by는 cat --with-segments --segments v2가 내는 문단 세그먼트 id)",
    ),
    ("styles", "file", "대상 HWP/HWPX 파일"),
    ("styles", "json", "JSON으로 출력"),
    ("styles", "format", "출력 포맷"),
    (
        "slots",
        "",
        "`{{name}}` 텍스트 자리표시자(템플릿 슬롯) 목록 표시 (이름은 중괄호·제어문자를 뺀 임의 텍스트, 중괄호 안 공백은 제거)",
    ),
    ("slots", "file", "대상 HWP/HWPX 파일"),
    ("slots", "json", "JSON으로 출력"),
    (
        "slots",
        "occurrences",
        "원본 해시에 묶인 개별 양식 위치와 지원하지 않는 대상을 JSON으로 표시 (--forms --json 필요)",
    ),
    (
        "slots",
        "forms",
        "한국 공문서 양식 필드도 나열 — 레이블 셀, 본문의 \"라벨: 값\", 자리표시자를 키·레이블·출처·신뢰도·등장 횟수·필수 여부와 함께 (JSON \"fields\"; kordoc 규칙)",
    ),
    // fill
    (
        "fill",
        "",
        "충실도 보존 템플릿 채우기 (hwpx의 `{{name}}`·공백을 넣은 `{{ name }}` 치환, 패키지 보존, 값은 그대로 삽입)",
    ),
    ("fill", "input", "입력 HWPX 템플릿"),
    ("fill", "output", "출력 파일 경로"),
    (
        "fill",
        "set",
        "자리표시자 채우기 \"이름=값\" (반복 가능; `{{이름}}` 치환, 공백을 넣은 `{{ 이름 }}`도 포함). \"이름=@부분.md\"이면 `{{이름}}` 앵커 문단을 부분 파일(md+HTML 표 블록, 계약 docs/design/18)로 교체 — 대규모 문서의 부분별 조합. \"@@\"는 리터럴 '@'. 이름은 첫 '='에서 끝나므로 '='가 든 이름은 --data로 넘김",
    ),
    (
        "fill",
        "data",
        "자리표시자 이름→값 JSON 객체 파일 (일괄 채우기; 이름은 `{{ 이름 }}`처럼 앞뒤 공백 제거; \"parts\": {\"이름\": \"경로\"} 부분 파일 교체, \"tables\": [...] 표 행 채우기)",
    ),
    (
        "fill",
        "json",
        "치환 요약을 JSON으로 출력 ({output, replaced, counts})",
    ),
    (
        "fill",
        "allow_partial",
        "일부 요청이 자리를 찾지 못해도 일치한 값만 게시 (기본: 하나라도 미치환이면 실패). 하나도 일치하지 않으면 입력을 그대로 게시하고 모든 건수를 0으로 보고",
    ),
    (
        "fill",
        "forms",
        "같은 값으로 한국 공문서 양식 필드도 채움 (hwpx) — 레이블 셀 옆·아래 칸, 본문의 \"라벨: 값\", \"라벨(  )\" 빈칸, \"□항목\" 확인란, \"(라벨:  )\" 빈칸. 비어 있지 않은 값 칸과 \"라벨:\" 뒤 본문 텍스트는 덮어씀(덮어쓸 때마다 경고), 누름틀·그림·표가 든 칸은 쓰지 않으며 값은 그대로 넣음. 키는 공백·쌍점·괄호를 무시하고 비교하며, 보고서에 \"unmatched\"가 추가됨. 출력은 .hwpx",
    ),
    // validate
    (
        "validate",
        "",
        "구조 검증 (mimetype/필수 엔트리/XML 파싱) — 유효하면 종료코드 0",
    ),
    ("validate", "file", "대상 HWP/HWPX 파일"),
    ("validate", "json", "JSON으로 출력"),
    // redact
    (
        "redact",
        "",
        "개인정보(주민등록번호·전화·이메일·카드·계좌·여권·운전면허번호)를 글자 수와 구분자를 그대로 둔 채 마스킹 — 레이아웃이 움직이지 않음. 출력은 입력과 같은 형식이며 보고서와 stderr에는 검출 값이 절대 들어가지 않음. 마스킹할 값이 없으면 검증된 사본을 게시. --dry-run을 포함한 모든 모드에서 보호된 입력은 HWP_DOCUMENT_NOT_WRITABLE로 거부",
    ),
    ("redact", "input", "입력 .hwp/.hwpx 파일"),
    ("redact", "output", "출력 경로 (입력과 같은 형식)"),
    (
        "redact",
        "only",
        "이 범주만 검출 (쉼표 구분 또는 반복): rrn, phone, email, card, account, passport, driver",
    ),
    (
        "redact",
        "exclude",
        "이 범주는 건너뜀 (쉼표 구분 또는 반복)",
    ),
    (
        "redact",
        "mask_char",
        "마스킹 문자: 영문자·숫자·공백·구분자가 아닌 BMP 문자 하나",
    ),
    (
        "redact",
        "strict_accounts",
        "계좌번호는 같은 문단·표 행·열 머리글에 은행/계좌 표지가 있어야 검출 — false면 계좌 모양 숫자를 모두 마스킹",
    ),
    (
        "redact",
        "report",
        "다시 쓰기 가능 여부를 포함한 검출 값 없는 hwp-redact-report-v1 JSON을 기록",
    ),
    (
        "redact",
        "dry_run",
        "검출·기록·검증까지 한 임시 출력을 게시하지 않음 — --report가 없으면 보고서를 stdout으로 출력",
    ),
    (
        "redact",
        "verify",
        "출력을 다시 읽어 마스킹된 문서와 비교까지 수행",
    ),
    (
        "redact",
        "metadata",
        "작성자와 마지막 저장자도 지우고 제목·주제·키워드·설명을 마스킹. 나머지 저장된 항목과 이 텍스트 항목에 적힌 이름은 그대로 둠. 메모·변경 추적 작성자·문서 이력이 있거나 문서 정보가 ahwp가 인식하지 못하는 형식인 파일은 거부",
    ),
    (
        "redact",
        "metadata_only",
        "--metadata와 같지만 본문은 그대로 둠: 본문과 미리보기의 개인정보는 검사하지도 마스킹하지도 않음",
    ),
    // lint
    (
        "lint",
        "",
        "공문서 표기법·구조 규칙 검사 — 기본은 권고(advisory)이며 항상 종료코드 0. --strict는 오류 심각도 지적이 있을 때만 종료코드 1. \
         diff(1) 관례(1 = 차이 발견)를 따르는 compare와 의도적으로 다름",
    ),
    (
        "lint",
        "file",
        "검사 대상 .md/.hwp/.hwpx 파일 (\"-\"는 stdin을 markdown으로 읽음)",
    ),
    (
        "lint",
        "profile",
        "린트 프로필: gongmun(기본) 또는 report — v1에서는 같은 규칙 표 사용",
    ),
    ("lint", "json", "hwp-lint-report-v1 JSON 리포트로 출력"),
    (
        "lint",
        "strict",
        "오류 심각도 지적이 있으면 종료 코드 1 (기본: 항상 종료 코드 0)",
    ),
    ("lint", "venue", "venue-profile-v1 JSON 규칙 프로필"),
    (
        "lint",
        "variant",
        "심사본 또는 최종본 규칙을 선택 (기본: review)",
    ),
    (
        "lint",
        "map",
        "문서를 빌드할 때 쓴 논문 맵(paper-map-v1). .hwp/.hwpx에 --venue를 쓸 때 필수",
    ),
    (
        "lint",
        "captions",
        "same_line_brackets 맵으로 paper build가 만든 캡션 기록 (기본: <문서>.captions.json)",
    ),
    // certify
    (
        "certify",
        "",
        "versioned policy로 package/semantic/native render/independent import 인증",
    ),
    ("certify", "input", "인증할 HWP/HWPX 입력"),
    ("certify", "policy", "hwp-certification-policy-v1 JSON/YAML"),
    (
        "certify",
        "report",
        "새로 만들 원자적 artifact 디렉터리(기존 경로 거부)",
    ),
    // corpus
    (
        "corpus",
        "",
        "버전 고정 구조 문서 코퍼스를 2회 생성·재개방·native 인증",
    ),
    (
        "corpus",
        "manifest",
        "hwp-structured-corpus-v1 manifest JSON",
    ),
    (
        "corpus",
        "report",
        "새로 만들 원자적 실행 보고서 디렉터리(기존 경로 거부)",
    ),
    // mcp
    (
        "mcp",
        "",
        "MCP(Model Context Protocol) stdio 서버 — AI 에이전트용 도구 인터페이스",
    ),
    (
        "mcp",
        "font_dir",
        "렌더/diff 도구의 기본 폰트 디렉터리 (반복 가능)",
    ),
    (
        "mcp",
        "root",
        "모든 파일 접근을 이 디렉터리 아래로 제한 (반복 가능). 기본: 제한 없음",
    ),
    // serve
    (
        "serve",
        "",
        "컨테이너 배포용 MCP HTTP 서버 — 같은 도구를 POST /mcp로 제공",
    ),
    (
        "serve",
        "addr",
        "수신 주소. 포트가 0이면 빈 포트를 골라 바인드된 주소를 stderr로 출력",
    ),
    (
        "serve",
        "root",
        "작업 공간 root — 모든 파일 접근을 이 디렉터리 아래로 제한",
    ),
    (
        "serve",
        "font_dir",
        "렌더/diff 도구의 기본 폰트 디렉터리 (반복 가능)",
    ),
    (
        "serve",
        "files",
        "root 아래에서 POST/GET /files/{name} 업로드·다운로드 활성화",
    ),
    // update
    (
        "update",
        "",
        "자체 업데이트 — GitHub 릴리스에서 최신 `ahwp`를 받아 실행 중인 바이너리를 교체",
    ),
    ("update", "check", "교체 없이 현재/최신 버전만 확인"),
    (
        "update",
        "tag",
        "특정 릴리스로 고정 (예: \"v0.2.0\" — 이전 버전으로 되돌릴 때)",
    ),
    (
        "update",
        "force",
        "같은 버전이어도 다시 받아 교체 (손상된 설치 복구용)",
    ),
    ("update", "json", "JSON으로 출력"),
    // skill (the nested export subcommand is keyed by the bare name "export")
    (
        "skill",
        "",
        "번들된 에이전트 스킬(AI 코딩 어시스턴트용 SKILL.md) 관리",
    ),
    (
        "export",
        "",
        "임베드된 스킬 트리(SKILL.md, SKILL.ko.md, 공문서·학술 논문 안내, references/, templates/)를 디렉터리에 기록 (기본 ./hwp)",
    ),
    (
        "export",
        "output",
        "스킬 트리 출력 디렉터리 (--install과 동시 사용 불가)",
    ),
    (
        "export",
        "install",
        "대신 알려진 에이전트 스킬 디렉터리에 설치",
    ),
    (
        "export",
        "quick_profile",
        "Amazon Quick 프로필 ID 또는 절대 프로필 디렉터리 (Amazon Quick 설치 전용)",
    ),
    // dump
    ("dump", "", "[개발자용] 레코드/패키지 구조 덤프"),
    ("dump", "file", "대상 HWP/HWPX 파일"),
    (
        "dump",
        "stream",
        "대상 스트림/엔트리 (예: \"DocInfo\", \"BodyText/Section0\", \"Contents/header.xml\")",
    ),
    ("dump", "raw", "레코드 페이로드를 hex로 출력"),
    ("dump", "json", "JSON으로 출력"),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn explicit_flag_wins_over_environment_and_locale() {
        let env = |key: &str| match key {
            "HWP_LANG" => Some("en".to_string()),
            "LANG" => Some("en_US.UTF-8".to_string()),
            _ => None,
        };
        assert_eq!(
            Lang::resolve(&args(&["hwp", "--lang", "ko", "info", "a.hwp"]), env),
            Lang::Ko
        );
        assert_eq!(
            Lang::resolve(&args(&["hwp", "--lang=ko", "info"]), env),
            Lang::Ko
        );
    }

    #[test]
    fn environment_wins_over_locale_and_locale_wins_over_default() {
        let with = |key: &'static str, value: &'static str| {
            move |k: &str| (k == key).then(|| value.to_string())
        };
        assert_eq!(
            Lang::resolve(&args(&["hwp"]), with("HWP_LANG", "ko")),
            Lang::Ko
        );
        assert_eq!(
            Lang::resolve(&args(&["hwp"]), with("LANG", "ko_KR.UTF-8")),
            Lang::Ko
        );
        assert_eq!(
            Lang::resolve(&args(&["hwp"]), with("LC_ALL", "ko_KR.UTF-8")),
            Lang::Ko
        );
        // The C locale and unsupported locales fall back to English.
        assert_eq!(Lang::resolve(&args(&["hwp"]), with("LANG", "C")), Lang::En);
        assert_eq!(
            Lang::resolve(&args(&["hwp"]), with("LANG", "fr_FR.UTF-8")),
            Lang::En
        );
        assert_eq!(Lang::resolve(&args(&["hwp"]), |_| None), Lang::En);
    }

    #[test]
    fn unknown_flag_value_falls_through_to_environment() {
        // Ignore invalid --lang values here and let clap report the formal error.
        assert_eq!(
            Lang::resolve(&args(&["hwp", "--lang", "de"]), |k| (k == "LANG")
                .then(|| "ko_KR.UTF-8".to_string())),
            Lang::Ko
        );
    }

    #[test]
    fn korean_overlay_has_no_duplicate_keys() {
        let mut seen = std::collections::BTreeSet::new();
        for (cmd, id, _) in KO {
            assert!(seen.insert((*cmd, *id)), "중복 항목: ({cmd}, {id})");
        }
    }
}

/// Labels shared by the human listings. JSON uses its established schema names.
#[derive(Clone, Copy)]
pub enum ReportLabel {
    Preservation,
    Edit,
    EditReport,
    PaperStyleMap,
    Role,
    Confidence,
    MissingRoles,
    SavedPaperStyleMap,
    SkillExport,
    ConvertedDocument,
    RenderedOutput,
    RenderReport,
    LayoutReport,
    RenderReceipt,
    FontCoverage,
    UpdateProgress,
    Redaction,
    RedactionMetadata,
    MergedDocuments,
    SplitDocument,
    CreatedDocument,
    ComposedDocument,
    GeneratedTemplate,
    FilledTemplate,
    DocumentWrite,
    Validation,
    Status,
    Valid,
    Invalid,
    DocumentLint,
    Findings,
    Clean,
    Error,
    Warning,
    RenderComparison,
    Page,
    Dimensions,
    InkRatio,
    PositionOffset,
    PixelDifference,
    MeanAbsoluteError,
    DifferenceImage,
    RenderDiagnostics,
    Structure,
    Paragraphs,
    ChangedTables,
    ChangedControls,
    CellParagraphs,
    Summary,
    Identical,
    Different,
    Info,
    File,
    Format,
    Version,
    Properties,
    Sections,
    Title,
    Author,
    Subject,
    Keywords,
    Tables,
    Streams,
    Entries,
    Fields,
    Bookmarks,
    Styles,
    Placeholders,
    FormFields,
    Results,
    Empty,
    Id,
    Name,
    EnglishName,
    Kind,
    Control,
    Value,
    Instruction,
    Size,
    Uses,
    Source,
    Occurrences,
}

impl ReportLabel {
    pub fn text(self, lang: Lang) -> &'static str {
        let (en, ko) = match self {
            Self::Preservation => ("Preservation", "보존"),
            Self::Edit => ("Document edit", "문서 편집"),
            Self::EditReport => ("Edit report", "편집 보고서"),
            Self::PaperStyleMap => ("Paper style map", "논문 스타일 맵"),
            Self::Role => ("ROLE", "역할"),
            Self::Confidence => ("CONFIDENCE", "신뢰도"),
            Self::MissingRoles => ("Missing roles", "미지정 역할"),
            Self::SavedPaperStyleMap => ("Saved paper style map", "논문 스타일 맵 저장 완료"),
            Self::SkillExport => ("Skill export", "스킬 내보내기"),
            Self::ConvertedDocument => ("Converted document", "문서 변환 완료"),
            Self::RenderedOutput => ("Rendered output", "렌더 출력 저장 완료"),
            Self::RenderReport => ("Render report", "렌더 보고서"),
            Self::LayoutReport => ("Layout JSON", "레이아웃 JSON"),
            Self::RenderReceipt => ("Render receipt", "렌더 영수증"),
            Self::FontCoverage => ("Font coverage", "글꼴 커버리지"),
            Self::UpdateProgress => ("Update", "업데이트"),
            Self::Redaction => ("Redaction", "개인정보 가리기"),
            Self::RedactionMetadata => ("Redacted metadata", "문서 정보 가리기"),
            Self::MergedDocuments => ("Merged documents", "문서 병합 완료"),
            Self::SplitDocument => ("Split document", "문서 분할 완료"),
            Self::CreatedDocument => ("Created document", "문서 생성 완료"),
            Self::ComposedDocument => ("Composed document", "문서 합성 완료"),
            Self::GeneratedTemplate => ("Generated from template", "양식에서 문서 생성 완료"),
            Self::FilledTemplate => ("Filled template", "양식 채우기 완료"),
            Self::DocumentWrite => ("Document write", "문서 저장"),
            Self::Validation => ("Document validation", "문서 검증"),
            Self::Status => ("Status", "결과"),
            Self::Valid => ("Valid", "유효"),
            Self::Invalid => ("Invalid", "오류"),
            Self::DocumentLint => ("Document lint", "문서 검사"),
            Self::Findings => ("Findings", "발견 사항"),
            Self::Clean => ("No findings", "발견 사항 없음"),
            Self::Error => ("error", "오류"),
            Self::Warning => ("warning", "경고"),
            Self::RenderComparison => ("Render comparison", "렌더 대조"),
            Self::Page => ("Page", "쪽"),
            Self::Dimensions => ("Dimensions", "크기"),
            Self::InkRatio => ("Ink ratio", "잉크 적용률"),
            Self::PositionOffset => ("Position offset", "위치 오프셋"),
            Self::PixelDifference => ("Pixel difference", "픽셀 차이율"),
            Self::MeanAbsoluteError => ("Mean absolute error", "평균 절대 오차"),
            Self::DifferenceImage => ("Difference image", "차이 이미지"),
            Self::RenderDiagnostics => ("Render diagnostics", "렌더 진단"),
            Self::Structure => ("Structure", "구조"),
            Self::Paragraphs => ("Paragraphs", "문단"),
            Self::ChangedTables => ("Changed tables", "변경된 표"),
            Self::ChangedControls => ("Changed control kinds", "변경된 컨트롤 종류"),
            Self::CellParagraphs => ("Cell paragraphs", "표 내부 문단"),
            Self::Summary => ("Summary", "요약"),
            Self::Identical => ("Identical documents", "문서가 동일함"),
            Self::Different => ("Differences found", "차이가 있음"),
            Self::Info => ("Document information", "문서 정보"),
            Self::File => ("File", "파일"),
            Self::Format => ("Format", "포맷"),
            Self::Version => ("Version", "버전"),
            Self::Properties => ("Properties", "속성"),
            Self::Sections => ("Sections", "구역"),
            Self::Title => ("Title", "제목"),
            Self::Author => ("Author", "지은이"),
            Self::Subject => ("Subject", "주제"),
            Self::Keywords => ("Keywords", "키워드"),
            Self::Tables => ("Tables", "표"),
            Self::Streams => ("Streams", "스트림"),
            Self::Entries => ("Entries", "엔트리"),
            Self::Fields => ("Fields", "필드"),
            Self::Bookmarks => ("Bookmarks", "책갈피"),
            Self::Styles => ("Styles", "스타일"),
            Self::Placeholders => ("Placeholders", "자리표시자"),
            Self::FormFields => ("Form fields", "양식 필드"),
            Self::Results => ("Results", "결과"),
            Self::Empty => ("No results", "결과 없음"),
            Self::Id => ("ID", "ID"),
            Self::Name => ("NAME", "이름"),
            Self::EnglishName => ("ENGLISH NAME", "영문 이름"),
            Self::Kind => ("KIND", "종류"),
            Self::Control => ("CONTROL", "컨트롤"),
            Self::Value => ("VALUE", "값"),
            Self::Instruction => ("INSTRUCTION", "명령"),
            Self::Size => ("SIZE", "크기"),
            Self::Uses => ("USES", "사용 문단"),
            Self::Source => ("SOURCE", "출처"),
            Self::Occurrences => ("OCCURRENCES", "등장 횟수"),
        };
        match lang {
            Lang::En => en,
            Lang::Ko => ko,
        }
    }
}
