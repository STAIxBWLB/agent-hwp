<!-- 자동 생성 문서 — 수동 편집 금지. 재생성: HWP_UPDATE_DOCS=1 cargo test -p agent-hwp --test cli_reference -->

[한국어](cli-reference.ko.md) · [English](cli-reference.md)

# ahwp CLI 명령 레퍼런스

이 문서는 `ahwp` CLI의 clap 정의에서 자동 생성된다. 직접 편집하지 말고, 명령·플래그가 바뀌면 `HWP_UPDATE_DOCS=1 cargo test -p agent-hwp --test cli_reference`로 재생성하라 — CI 테스트가 코드와 문서의 동기화를 강제한다.

## 전역 옵션

| 옵션 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `--lang` | `en` \| `ko` |  | 도움말과 공통 CLI 오류 표시 언어 (기본: 로케일, 없으면 영문). HWP_LANG로도 지정 가능 [가능한 값: en, ko] |
| `--color` | `auto` \| `always` \| `never` | `auto` | 사람이 읽는 출력의 색상 모드 [가능한 값: auto, always, never] [기본값: auto] |
| `--ascii` |  |  | 사람이 읽는 출력에 ASCII 기호 사용 |

## 명령 색인

- [`ahwp info`](#ahwp-info)
- [`ahwp cat`](#ahwp-cat)
- [`ahwp grep`](#ahwp-grep)
- [`ahwp convert`](#ahwp-convert)
- [`ahwp merge`](#ahwp-merge)
- [`ahwp split`](#ahwp-split)
- [`ahwp render`](#ahwp-render)
- [`ahwp new`](#ahwp-new)
- [`ahwp compose`](#ahwp-compose)
- [`ahwp template`](#ahwp-template)
- [`ahwp diff`](#ahwp-diff)
- [`ahwp compare`](#ahwp-compare)
- [`ahwp edit`](#ahwp-edit)
- [`ahwp fields`](#ahwp-fields)
- [`ahwp bookmarks`](#ahwp-bookmarks)
- [`ahwp styles`](#ahwp-styles)
- [`ahwp slots`](#ahwp-slots)
- [`ahwp fill`](#ahwp-fill)
- [`ahwp validate`](#ahwp-validate)
- [`ahwp redact`](#ahwp-redact)
- [`ahwp lint`](#ahwp-lint)
- [`ahwp certify`](#ahwp-certify)
- [`ahwp corpus`](#ahwp-corpus)
- [`ahwp mcp`](#ahwp-mcp)
- [`ahwp serve`](#ahwp-serve)
- [`ahwp update`](#ahwp-update)
- [`ahwp paper`](#ahwp-paper)
- [`ahwp paper inspect`](#ahwp-paper-inspect)
- [`ahwp paper build`](#ahwp-paper-build)
- [`ahwp paper anonymize`](#ahwp-paper-anonymize)
- [`ahwp skill`](#ahwp-skill)
- [`ahwp skill export`](#ahwp-skill-export)
- [`ahwp dump`](#ahwp-dump)

## `ahwp info`

파일 정보 표시: 포맷/버전/속성/스트림 목록

**사용법:** `ahwp info [OPTIONS] <file>`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `<file>` |  |  | 대상 HWP/HWPX 파일 |
| `--json` |  |  | HWP/HWPX 문서 보호에 따른 다시 쓰기 가능 여부를 포함해 JSON으로 출력 |
| `--body-stats` |  |  | 본문을 파싱해 표 배치 수(전체/인라인/부유)도 출력. 기본은 컨테이너만 읽음(본문이 깨진 파일도 진단 가능) |

**예시**

```sh
ahwp info report.hwp
```

## `ahwp cat`

텍스트 추출

**사용법:** `ahwp cat [OPTIONS] <file>`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `<file>` |  |  | 대상 HWP/HWPX 파일 |
| `--format` | `plain` \| `markdown` \| `json` \| `html` \| `csv` | `plain` | 출력 포맷 [가능한 값: plain, markdown, json, html, csv] [기본값: plain] |
| `--json` |  |  | JSON으로 출력 |
| `--preview` |  |  | 본문 파싱 없이 PrvText 미리보기만 출력 |
| `--with-header-footer` |  |  | 머리말/꼬리말 텍스트도 추출에 포함 (기본: 제외) |
| `--with-hidden` |  |  | 숨은 설명 텍스트도 추출에 포함 (기본: 제외) |
| `--with-memos` |  |  | 본문 뒤에 문서의 메모를 덧붙여 출력: 번호, 메모가 달린 글자, UTC 작성 시각, 내용 (plain/markdown). 작성자는 --memo-authors를 함께 줄 때만 출력 |
| `--memo-authors` |  |  | --with-memos와 함께, 각 메모의 작성자(계정 이름)도 출력 |
| `--with-segments` |  |  | 각 출력 문자 범위의 원본 좌표를 한 줄 JSON 봉투로 함께 출력. 버전은 --segments로 고른다 — v1은 markdown 전용, v2는 --format json도 받는다 |
| `--segments` | `v1` \| `v2` | `v1` | --with-segments 봉투 버전. v1은 바이트가 고정된 v0.8.x 봉투(markdown 전용), v2는 7종 세그먼트·안정 id·세그먼트별 스타일을 담고 markdown과 json에서 쓸 수 있다 [기본값: v1] |
| `--password` | `<password>` |  | 명령줄에서 직접 입력할 암호 |
| `--password-stdin` |  |  | 표준 입력에서 UTF-8 암호 한 줄 읽기 |

**예시**

```sh
ahwp cat report.hwp
```

## `ahwp grep`

문단 텍스트 검색 (grep 의미 — 일치 없으면 종료 코드 1)

**사용법:** `ahwp grep [OPTIONS] <pattern> <file>`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `<pattern>` |  |  | 검색 패턴 (부분 문자열 일치) |
| `<file>` |  |  | 대상 HWP/HWPX 파일 |
| `--ignore-case` |  |  | 대소문자 무시 일치 |

**예시**

```sh
ahwp grep budget report.hwp
```

## `ahwp convert`

포맷 변환

**사용법:** `ahwp convert [OPTIONS] <inputs>...`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `<inputs>` |  |  | 입력 HWP/HWPX 파일들 ("-"는 stdin; 여러 입력은 --out-dir 필요) (반복 가능) |
| `-o, --output` | `<output>` |  | 출력 파일 경로 ("-"는 텍스트 포맷(md/json/html/txt/csv)에 한해 stdout; 단일 입력에서 필수) |
| `--out-dir` | `<out-dir>` |  | 여러 입력의 출력 디렉터리 (파일명은 "<스템>.<확장자>", --to 필요) |
| `--to` | `hwp` \| `hwpx` \| `md` \| `json` \| `html` \| `pdf` \| `odt` \| `txt` \| `csv` \| `docx` |  | 출력 포맷 (생략 시 확장자에서 추론) [가능한 값: hwp, hwpx, md, json, html, pdf, odt, txt, csv, docx] |
| `--strict` |  |  | 변환 중 보존 불가능한(opaque) 데이터 발견 시 실패 처리 |
| `--loss-report` | `<loss-report>` |  | typed 보존 ledger(hwp-preservation-report-v1)를 JSON으로 기록 — 무손실 성공 시에도 작성 (단일 입력 전용). 보존 검사는 hwp/hwpx 출력에서만 실행되므로 그 외 포맷(docx, md 등)의 ledger에는 레거시(HWPML, HWP 3.x) 리더가 생략한 내용만 남는다 |
| `--preserve-layout` |  |  | 줄 배치 캐시 보존 (무수정 왕복 전용 — 한글은 내용과 어긋난 줄 배치를 변조로 판정하므로 기본은 제거) |
| `--embed-bin` |  |  | JSON 출력 시 첨부 바이너리(이미지)를 base64로 임베드 (자급식 JSON) |
| `--media-dir` | `<media-dir>` |  | (md) 이미지 추출 디렉터리 — 기본 "<출력스템>.media". 상대경로는 출력 파일 기준으로 해석하고 링크는 입력한 경로 그대로 쓴다 (예: figs) |
| `--with-header-footer` |  |  | (md) 머리말/꼬리말 텍스트도 포함 (기본: 제외) |
| `--with-hidden` |  |  | (md) 숨은 설명 텍스트도 포함 (기본: 제외) |
| `--font-dir` | `<font-dir>` |  | (pdf) 추가 폰트 디렉터리 (반복 가능, 기본: HWP_FONT_DIR 또는 fonts/) |
| `--password` | `<password>` |  | 명령줄에서 직접 입력할 암호 |
| `--password-stdin` |  |  | 표준 입력에서 UTF-8 암호 한 줄 읽기 |

**예시**

```sh
ahwp convert report.hwp -o report.hwpx
```

## `ahwp merge`

여러 HWP5/HWPX 입력을 하나로 병합 (입력마다 구역 하나, 인자 순서대로 이어붙임; 쪽/각주/차례 번호는 각 입력의 시작/이어달기 설정을 그대로 유지하므로 병합 후 수동 조정이 필요할 수 있음)

**사용법:** `ahwp merge [OPTIONS] --output <output> <input> <input>...`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `<input>` |  |  | 입력 HWP/HWPX 파일들, 2개 이상, 이어붙이는 순서대로 (표준 입력 "-"는 지원하지 않음 — 파일 경로를 직접 지정) (반복 가능) |
| `-o, --output` | `<output>` |  | 출력 파일 경로 (".hwp"는 HWP5, ".hwpx"는 HWPX로 저장) |
| `--strict` |  |  | 병합 중 보존 불가능한(opaque) 데이터 발견 시 실패 처리 |
| `--loss-report` | `<loss-report>` |  | typed 보존 ledger(hwp-preservation-report-v1)를 JSON으로 기록 — 무손실 성공 시에도 작성 |
| `--password` | `<password>` |  | 명령줄에서 직접 입력할 암호 |
| `--password-stdin` |  |  | 표준 입력에서 UTF-8 암호 한 줄 읽기 |

**예시**

```sh
ahwp merge cover.hwp report.hwp -o combined.hwp
```

## `ahwp split`

문서 하나를 여러 출력으로 분할 (기본은 구역 단위; 페이지 범위는 --pages로 opt-in하며 한글 자체 쪽 나누기와 다를 수 있는 추정치)

**사용법:** `ahwp split [OPTIONS] --out-dir <out-dir> <input>`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `<input>` |  |  | 입력 HWP/HWPX 파일 |
| `--out-dir` | `<out-dir>` |  | 출력 디렉터리 (파일명은 "<입력 stem>-NNN.<소문자 입력 확장자>") |
| `--pages` | `<pages>` |  | 구역 대신 나눌 페이지 범위, "N" 또는 "N-M" (1부터 시작, 포함, 반복 가능). 경계는 한글이 문서 레이아웃 캐시에 저장한 페이지 시작 지점에서 가져오며, 문단 중간에 걸치면 다음 문단 시작으로 보정됩니다 — 한글 자체 쪽 나누기와 다를 수 있는 추정치입니다 |
| `--from` | `<from>` |  | 분할 대신 형식 있는 범위 하나를 추출 — 시작 지점: "heading:<제목>"(`ahwp cat`이 출력하는 문단 자신의 텍스트와 같은 본문 문단 하나. 탭·줄바꿈·고정 공백 포함), "bookmark:<이름>", "at:<구역>.<문단>"(둘 다 0부터). 범위는 한 구역의 최상위 본문 문단 연속 구간이라 표는 통째로 포함되며, 조각은 구역 설정·전체 머리·조각이 쓰는 바이너리를 모두 유지합니다. 바이너리는 조각 어디에서도 쓰이지 않음이 증명될 때에만 빠지며, 도구가 읽을 수 없는 참조(이미지 채움, 원본 도형·OLE 개체)가 있으면 모두 유지하고 그 자리를 보고합니다 |
| `--to` | `<to>` |  | 범위 끝 지점, --from과 같은 문법 (기본: 시작 지점이 속한 구역의 끝) |
| `--end-exclusive` |  |  | --to 문단을 범위에서 제외 (기본은 포함) |
| `--source-sha256` | `<source-sha256>` |  | 선택을 만든 원본 파일의 SHA-256(16진수) — 다른 파일이면 아무것도 쓰기 전에 거부 |
| `--range-report` | `<range-report>` |  | 범위 보고서(hwp-range-extraction-v1: 원본 해시, 지점 종류와 주소(지점 텍스트는 담지 않음), 원본→출력 주소, 유지·미검증 유지·제외·형식이 버린 바이너리, 읽을 수 없는 참조 자리)를 JSON으로 기록 — 조각과 함께 게시. 지정하지 않으면 기록하지 않으며 --loss-report와 같은 파일일 수 없습니다 |
| `--strict` |  |  | 분할 중 보존 불가능한(opaque) 데이터 발견 시 실패 처리 |
| `--loss-report` | `<loss-report>` |  | typed 보존 ledger(hwp-preservation-report-v1)를 JSON으로 기록 — 무손실 성공 시에도 작성 |
| `--password` | `<password>` |  | 명령줄에서 직접 입력할 암호 |
| `--password-stdin` |  |  | 표준 입력에서 UTF-8 암호 한 줄 읽기 |

**예시**

```sh
ahwp split report.hwp --out-dir sections
```

## `ahwp render`

페이지 렌더링

**사용법:** `ahwp render [OPTIONS] --output <output> <input>`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `<input>` |  |  | 입력 HWP/HWPX 파일 |
| `-o, --output` | `<output>` |  | 출력 파일 경로 |
| `--pages` | `<pages>` | `all` | 페이지 범위: "1", "1-3", "all" [기본값: all] |
| `--dpi` | `<dpi>` | `96` | 해상도 DPI (유한한 36..=600) [기본값: 96] |
| `--format` | `png` \| `svg` \| `pdf` \| `jpeg` \| `webp` |  | 출력 포맷 (생략 시 확장자에서 추론) [가능한 값: png, svg, pdf, jpeg, webp] |
| `--report` | `<report>` |  | 기계 판독 렌더 보고서(JSON)를 원자적으로 기록 |
| `--layout-json` | `<layout-json>` |  | 쪽별 세그먼트 기하(hwp-render-layout-v1)를 원자적으로 기록. 상자는 쪽 좌상단을 원점으로 한 포인트 단위라 PNG·SVG·PDF와 모든 --dpi에서 동일한 파일이 나옴. 기록은 옵트인이며 비용은 비대칭: 이 플래그가 없으면 비용이 전혀 없고, 있으면 스팬 기록을 위해 문서를 한 번 더 배치하므로 렌더 시간이 대략 두 배가 됨 |
| `--receipt` | `<receipt>` |  | 입력, PDF, --layout-json 파일, --report 파일의 SHA-256과 선택한 쪽, 렌더러 버전, 폰트 적용 범위를 담은 영수증(hwp-render-receipt-v1)을 기록. PDF 출력과 --layout-json, --report가 모두 필요하며, 다른 파일을 모두 쓴 뒤 마지막에만 기록함. 이 경로에는 아직 아무것도 없어야 하며, 있는 파일을 지우거나 덮어쓰지 않음 |
| `--font-dir` | `<font-dir>` |  | 추가 폰트 디렉터리 (반복 가능) |
| `--password` | `<password>` |  | 명령줄에서 직접 입력할 암호 |
| `--password-stdin` |  |  | 표준 입력에서 UTF-8 암호 한 줄 읽기 |

**예시**

```sh
ahwp render report.hwp -o report.pdf
```

## `ahwp new`

새 문서 생성

**사용법:** `ahwp new [OPTIONS]`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `-o, --output` | `<output>` |  | 출력 HWP/HWPX 경로 |
| `--from` | `<from>` |  | 입력 markdown/JSON 파일 (생략 시 빈 문서) |
| `--math` | `latex` \| `hwp` |  | Markdown 수식 파싱 켜기 (미지정 시 달러 구분 텍스트 유지; 지정값: latex 또는 hwp) [가능한 값: latex, hwp] |
| `--template` | `<template>` |  | 내장 문서 템플릿을 영문 슬러그 또는 한국어 별칭으로 사용 (--list-templates 참고). 자체 프로필과, 템플릿의 {{슬롯}}을 기본값으로 갖는 네이티브 두문/결문 프레임을 함께 가져온다. --from과는 함께 쓸 수 없고, --preset과 프레임 플래그는 그 기본값을 하나씩 덮어쓴다 |
| `--list-templates` |  |  | 내장 문서 템플릿(슬러그·한국어 별칭)을 모두 나열하고 종료; -o 불필요 |
| `--set-meta` | `<set-meta>` |  | 메타데이터 설정 "키=값" (키: title\|author\|subject\|keywords, 반복 가능) |
| `--preset` | `<preset>` |  | 공문서 프로필 (markdown 입력 전용): official/report/plan/notice/minutes/press. 기존·한국어 별칭은 하나의 프로필로 정규화. official·report는 공문서식 머리글 번호 사다리(Ⅰ./1./가./1))도 함께 선택하고, 나머지 프로필과 프리셋 생략 시에는 절 번호 사다리(1./1-1./1-1-1.)를 유지 |
| `--margin-top` | `<margin-top>` |  | 위쪽 페이지 여백(mm, 0..=200) |
| `--margin-bottom` | `<margin-bottom>` |  | 아래쪽 페이지 여백(mm, 0..=200) |
| `--margin-left` | `<margin-left>` |  | 왼쪽 페이지 여백(mm, 0..=200) |
| `--margin-right` | `<margin-right>` |  | 오른쪽 페이지 여백(mm, 0..=200) |
| `--strict` |  |  | markdown import가 내용을 드롭하면(HTML 블록 계약 위반) 실패 처리. 기본: 경고 후 진행 (종료 코드 0) |
| `--doc-head` | `<doc-head>` |  | 공문서 두문 블록 "키=값" (키: 기관명\|수신\|경유, 반복 가능) |
| `--doc-foot` | `<doc-foot>` |  | 공문서 결문 블록 "키=값" (키: 발신명의, 기안자, 검토자, 결재자, 협조자, 시행번호, 시행일자, 접수번호, 접수일자, 주소, 홈페이지, 전화, 팩스, 이메일, 공개구분, 수신자, 반복 가능. 수신자는 두문이 "수신자 참조"인 다수 수신 문서의 수신처 목록으로, 지정할 때만 결문 마지막 줄로 나온다) |
| `--notice-head` | `<notice-head>` |  | 공고문 머리 블록 "키=값" (키: 기관명\|공고번호, 반복 가능) |
| `--notice-foot` | `<notice-foot>` |  | 공고문 꼬리 블록 "키=값" (키: 공고일자\|발신명의, 반복 가능) |
| `--press-head` | `<press-head>` |  | 보도자료 머리 블록 "키=값" (키: 기관명\|보도시점\|배포일\|담당부서\|담당자\|연락처, 반복 가능) |
| `--table-placement` | `inline` \| `floating` |  | 표 배치: inline은 글자처럼 취급(기존 동작), floating은 문단에 고정해 긴 표가 페이지를 넘어 나뉠 수 있게 함. 입력이 만드는 모든 표에 적용, 그림은 영향 없음. 생략 시 기존 기본(명시적 배치 없음) [가능한 값: inline, floating] |
| `--section-strips` |  |  | 번호 붙은 3수준 제목(`### N. 제목`)을 1x3 절 띠 표로 바꾼다: 음영 번호 칸, 여백 칸, 아래 테두리 제목 칸. `cat --format markdown`에서 같은 제목으로 읽힌다. markdown 입력 전용, 기본 꺼짐 |
| `--toc` |  |  | `##`·`###` 제목(개요 2·개요 3 스타일, `#` 제목은 제외)을 나열한 앞쪽 목차를 넣고, 쪽 번호는 레이아웃 계산으로 채운다. 본문 쪽 번호는 목차 다음 쪽에서 1부터 다시 시작한다. 쪽 나눔은 글꼴에 따라 달라지므로 --font-dir(또는 HWP_FONT_DIR)로 문서 글꼴을 지정한다. markdown 입력 전용, 기본 꺼짐 |
| `--font-dir` | `<font-dir>` |  | --toc용 폰트 디렉터리: 목차 레이아웃 계산과, .hwp 출력이면 줄 캐시 합성·미리보기에 씀 (반복 가능, HWP_FONT_DIR보다 우선) |

**예시**

```sh
ahwp new -o blank.hwpx
```

## `ahwp compose`

DocumentSpec v1/v2(JSON/YAML)에서 구조 문서를 deterministic 합성

**사용법:** `ahwp compose [OPTIONS] --output <output> <spec>`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `<spec>` |  |  | DocumentSpec v1/v2 입력 파일(.json, .yaml, .yml) |
| `-o, --output` | `<output>` |  | 출력 HWP/HWPX |
| `--format` | `json` \| `yaml` |  | 입력 포맷 (생략 시 spec 확장자에서 추론) [가능한 값: json, yaml] |
| `--dry-run` |  |  | 검증·컴파일 보고서만 생성하고 파일은 쓰지 않음 |
| `--report` |  |  | 실행 보고서를 JSON으로 출력 |
| `--allow-visual-fallback` |  |  | [deprecated] v1 호환 전용 — v2는 이 정책 덮어쓰기를 거부한다 |

**예시**

```sh
ahwp compose report.json -o report.hwpx
```

## `ahwp template`

TemplateSpec/Data v1에서 typed native HWP/HWPX 생성

**사용법:** `ahwp template [OPTIONS] --data <data> --output <output> <template>`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `<template>` |  |  | TemplateSpec v1 입력 파일(.json, .yaml, .yml) |
| `--data` | `<data>` |  | TemplateData v1 입력 파일(.json, .yaml, .yml) |
| `-o, --output` | `<output>` |  | 출력 HWP/HWPX |
| `--template-format` | `json` \| `yaml` |  | TemplateSpec 입력 포맷 (생략 시 확장자에서 추론) [가능한 값: json, yaml] |
| `--data-format` | `json` \| `yaml` |  | TemplateData 입력 포맷 (생략 시 확장자에서 추론) [가능한 값: json, yaml] |
| `--dry-run` |  |  | 실제 확장·writer·검증 경로를 실행하되 결과 파일은 게시하지 않음 |
| `--report` |  |  | preservation/expansion 보고서를 JSON으로 출력 |

**예시**

```sh
ahwp template journal.json --data article.json -o article.hwpx
```

## `ahwp diff`

같은 DPI에서 렌더한 쪽을 한컴 기준 PNG와 대조한다. 잉크 적용률은 기준 이미지 대비 잉크 양을 나타낸다. 위치 오프셋은 가로·세로 정렬 오차를 픽셀로 표시한다. 픽셀 차이율은 허용 오차를 넘긴 픽셀의 비율이며 평균 절대 오차는 255점 척도다.

**사용법:** `ahwp diff [OPTIONS] --ref <ref> <input>`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `<input>` |  |  | 입력 HWP/HWPX 파일 |
| `--ref` | `<ref>` |  | 한글에서 같은 페이지를 같은 DPI로 내보낸 기준 PNG |
| `--page` | `<page>` | `1` | 비교할 페이지 (1-기반) [기본값: 1] |
| `--dpi` | `<dpi>` | `96` | 해상도 DPI (유한한 36..=600) [기본값: 96] |
| `-o, --out` | `<out>` |  | 차이 이미지 출력 경로 (생략 시 <ref>.diff.png) |
| `--font-dir` | `<font-dir>` |  | 추가 폰트 디렉터리 (반복 가능) |
| `--tolerance` | `<tolerance>` | `16` | 채널 차이 허용 오차 (이하면 동일 취급) [기본값: 16] |
| `--format` | `text` \| `json` | `text` | 리포트 출력 형식 (json = 기계 판독, parity 배치 러너용) [가능한 값: text, json] [기본값: text] |
| `--json` |  |  | JSON으로 출력 |
| `--ours-png` | `<ours-png>` |  | 문서 렌더 대신 이 래스터(우리 PDF의 pdftoppm 결과)를 --ref와 비교; 입력 경로는 리포트 기록용 |

**예시**

```sh
ahwp diff report.hwp --ref reference.png
```

## `ahwp compare`

두 문서의 텍스트·구조 차이를 보고하고 둘 다 수정하지 않음 (한글 기준 PNG와 비교하는 diff와 다름). 종료 코드는 diff(1) 관례를 따름: 0 동일, 1 차이 발견, 2 실행 자체 실패 — --strict 없이는 항상 0을 반환하는 lint와 의도적으로 다름

**사용법:** `ahwp compare [OPTIONS] <a> <b>`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `<a>` |  |  | 첫 번째 HWP/HWPX 파일 |
| `<b>` |  |  | 두 번째 HWP/HWPX 파일 |
| `--format` | `text` \| `json` | `text` | 리포트 출력 형식 [가능한 값: text, json] [기본값: text] |
| `--json` |  |  | JSON으로 출력 |
| `--password` | `<password>` |  | 명령줄에서 직접 입력할 암호 |
| `--password-stdin` |  |  | 표준 입력에서 UTF-8 암호 한 줄 읽기 |

**예시**

```sh
ahwp compare before.hwp after.hwp
```

## `ahwp edit`

기존 문서 편집 (텍스트 치환·표 셀 설정) — 이미지·서식 보존

**사용법:** `ahwp edit [OPTIONS] --output <output> <input>`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `<input>` |  |  | 입력 HWP/HWPX 파일. JSON IR(.json) 입력은 JSON과 Markdown 출력만 지원합니다. HWP/HWPX로 저장하려면 먼저 `ahwp new --from`으로 문서를 만든 뒤 편집하세요. |
| `-o, --output` | `<output>` |  | 출력 파일 경로 |
| `--ops` | `<file>` |  | 편집 연산 JSON 파일(edit-ops-v1 배열)로 일괄 적용 ("-"는 표준 입력; 개별 편집 플래그와 함께 쓸 수 없음) |
| `--replace` | `<replace>` |  | 텍스트 치환 "찾기=>바꾸기" (반복 가능, 모든 일치 치환) |
| `--set-cell` | `<set-cell>` |  | 표 셀 설정 "표:행:열=값" (반복 가능, 0-기반 인덱스) |
| `--set-cell-by-label` | `<set-cell-by-label>` |  | 양식 레이블의 값 셀 설정 "레이블=값" (반복 가능, 정확 일치) |
| `--label-table` | `<label-table>` |  | 모든 --set-cell-by-label 요청을 이 0-기반 재귀 표 인덱스로 제한 |
| `--set-field` | `<set-field>` |  | 필드/누름틀 채우기 "이름=값" (반복 가능 — ahwp fields로 이름 확인) |
| `--set-meta` | `<set-meta>` |  | 메타데이터 설정 "키=값" (키: title\|author\|subject\|keywords, 반복 가능) |
| `--create-field` | `<create-field>` |  | 누름틀 생성 "앵커=>이름" 또는 "앵커=>이름=값" — 앵커 텍스트 뒤에 %clk 필드 삽입 (반복 가능) |
| `--create-bookmark` | `<create-bookmark>` |  | 책갈피 생성 "앵커=>이름" — 앵커 텍스트 뒤에 bokm 지점 표식 삽입 (반복 가능) |
| `--create-hyperlink` | `<create-hyperlink>` |  | 하이퍼링크 생성 "앵커=>URL" 또는 "앵커=>표시=>URL" — 앵커 뒤에 %hlk 삽입 (반복 가능) |
| `--insert-image` | `<insert-image>` |  | 이미지 삽입 "앵커=>경로" 또는 "앵커=>경로@너비x높이"(mm) — 앵커 뒤에 그림 삽입 (반복 가능) |
| `--seal` | `<seal>` |  | 도장 날인 "앵커=>경로" 또는 "앵커=>경로@크기mm" — 앵커 문구 위에 도장 부유 배치. 도장은 글 앞에 떠서 겹치므로 배경이 불투명하면 아래 내용을 가린다 — 배경이 투명한 이미지를 쓸 것 (반복 가능) |
| `--set-format` | `<set-format>` |  | 글자 서식 "찾기:속성=값,..." (속성: bold\|italic\|underline\|strike\|size\|color\|font; 예: "제목:bold=on,size=16,color=#FF0000,font=맑은 고딕") (반복 가능) |
| `--set-align` | `<set-align>` |  | 문단 정렬 "찾기=정렬" (left/right/center/justify/distribute) (반복 가능) |
| `--insert-para` | `<insert-para>` |  | 문단 삽입 "앵커=>텍스트" — 앵커가 있는 문단 뒤에 새 문단. 앵커는 표 셀·중첩 표·캡션 안에서도 찾는다 (반복 가능) |
| `--insert-para-before` | `<insert-para-before>` |  | 문단 삽입(앞) "앵커=>텍스트" — 앵커가 있는 문단 앞에 새 문단. 앵커는 표 셀·중첩 표·캡션 안에서도 찾는다 (반복 가능) |
| `--delete-para` | `<delete-para>` |  | 문단 삭제 "텍스트" — 텍스트가 있는 문단 삭제. 표 셀·캡션 안도 지우며, 리스트마다 최소 1문단은 남긴다 (반복 가능) |
| `--add-row` | `<add-row>` |  | 표 행 추가 "표[:위치[:개수[:템플릿행]]]" — 위치 생략·end면 끝, 숫자면 그 행 앞에 삽입 (반복 가능, 0-기반; 병합 표도 지원) |
| `--add-col` | `<add-col>` |  | 표 열 추가 "표[:위치[:개수]]" — 위치 생략·end면 끝, 숫자면 그 열 앞에 삽입. 전체 폭 유지(기존 열 균등 축소). 병합 표도 지원 (반복 가능, 0-기반) |
| `--delete-row` | `<delete-row>` |  | 표 행 삭제 "표:행" — N번째 표의 R행 (반복 가능, 0-기반; 병합 행은 거부) |
| `--delete-col` | `<delete-col>` |  | 표 열 삭제 "표:열" — N번째 표의 열 삭제. 전체 폭 유지(남은 열에 재분배). 병합 셀은 축소 (반복 가능, 0-기반) |
| `--merge-cells` | `<merge-cells>` |  | 셀 병합 "표:r1:c1:r2:c2" — 사각 영역을 좌상단 앵커로 병합 (반복 가능, 0-기반) |
| `--split-cell` | `<split-cell>` |  | 셀 분할 "표:행:열" — 병합 셀을 1×1로 분해 (반복 가능, 0-기반) |
| `--add-table` | `<add-table>` |  | 표 삽입 "앵커=>행JSON" — 앵커 문단 뒤에 균일 표 삽입. 행JSON은 문자열 배열의 배열 (반복 가능) |
| `--clone-table` | `<clone-table>` |  | 표 복제 "원본표=>앵커[=>blank\|keep]" — N번째 표(0-기반, 재귀 순서)를 깊은 복제해 앵커 문단 뒤에 삽입. blank(기본)는 구조·서식만 남기고 셀 내용을 비우고, keep은 지원 콘텐츠(중첩 표·그림)까지 복제(id 재부여) (반복 가능) |
| `--set-para` | `<set-para>` |  | 문단 모양 "찾기=>키:값[,키:값]" — 키: line-spacing(% 또는 Npt), indent, left, right, top, bottom (mm), align (left\|right\|center\|justify\|distribute) (반복 가능) |
| `--set-cell-para` | `<set-cell-para>` |  | 셀 문단 모양 "표:행:열=>키:값[,키:값]" — 앵커 없이 그 셀의 모든 문단에 적용. 키는 --set-para와 같고, 한 번의 실행에서 --set-cell 뒤에 돈다 (반복 가능, 0-기반) |
| `--set-page` | `<set-page>` |  | 페이지 설정 "키:값" — 키: width, height, margin-left, margin-right, margin-top, margin-bottom (mm), orientation (portrait\|landscape) (반복 가능) |
| `--delete-image` | `<delete-image>` |  | 그림 삭제 "앵커" — 앵커 문단의 그림 삭제 (반복 가능) |
| `--delete-table` | `<delete-table>` |  | 표 삭제 "n"(0-기반 인덱스) 또는 "앵커"(앵커 문단의 표) (반복 가능) |
| `--delete-field` | `<delete-field>` |  | 필드 삭제 "이름" (반복 가능; 이름은 ahwp fields로 확인) |
| `--delete-bookmark` | `<delete-bookmark>` |  | 책갈피 삭제 "이름" (반복 가능; 이름은 ahwp bookmarks로 확인) |
| `--style-tables` | `<style-tables>` |  | 공문서 프리셋으로 모든 적용 대상 표 스타일링(헤더 셰이딩·굵게·가운데 정렬, 내용비례 폭) — official\|report\|plan\|notice\|minutes\|press. 1열 표(테두리 블록)는 건너뜀. 두 번 적용해도 바이트 동일 |
| `--table-placement` | `inline` \| `floating` |  | 표 배치 설정: inline은 글자처럼 취급 복원, floating은 문단 고정으로 긴 표가 페이지를 넘어 나뉠 수 있게 함. 모든 표 또는 --table로 한 표만. 두 번 적용해도 바이트 동일 [가능한 값: inline, floating] |
| `--table` | `<table>` |  | --table-placement를 이 0-기반 재귀 표 인덱스 하나로 제한 (--label-table과 같은 주소 체계) |
| `--verify` |  |  | 쓰기 후 재읽기로 검증 |
| `--allow-partial` |  |  | 일부 요청이 대상을 찾지 못해도 일치한 편집만 게시 (기본: 하나라도 미적용이면 실패) |
| `--report` | `<file>` |  | 각 연산의 상태·건드린 조각 수·변경된 segment id(전/후 쌍)를 담은 edit-report-v1 JSON 파일을 이 경로에 씀 — "ahwp compose --report"(표준 출력으로만 찍는 플래그)와 달리 파일 경로를 받으며, --loss-report와 같은 모양 |
| `--dry-run` |  |  | 배치 전체를 메모리에서 실제 writer·검증 경로로 적용하되 출력 파일은 게시하지 않음. --report가 없으면 edit-report-v1 보고서를 표준 출력에 찍음 |

**예시**

```sh
ahwp edit report.hwp --ops edits.json -o revised.hwp
```

## `ahwp fields`

필드/누름틀 목록 표시 (이름·종류·값)

**사용법:** `ahwp fields [OPTIONS] <file>`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `<file>` |  |  | 대상 HWP/HWPX 파일 |
| `--json` |  |  | JSON으로 출력 |

**예시**

```sh
ahwp fields report.hwp
```

## `ahwp bookmarks`

책갈피 목록 표시 (이름)

**사용법:** `ahwp bookmarks [OPTIONS] <file>`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `<file>` |  |  | 대상 HWP/HWPX 파일 |
| `--json` |  |  | JSON으로 출력 |

**예시**

```sh
ahwp bookmarks report.hwp
```

## `ahwp styles`

이름 있는 스타일 목록 표시 (해석된 속성, used_by는 cat --with-segments --segments v2가 내는 문단 세그먼트 id)

**사용법:** `ahwp styles [OPTIONS] <file>`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `<file>` |  |  | 대상 HWP/HWPX 파일 |
| `--format` | `text` \| `json` | `text` | 출력 포맷 [가능한 값: text, json] [기본값: text] |
| `--json` |  |  | JSON으로 출력 |

**예시**

```sh
ahwp styles report.hwp
```

## `ahwp slots`

`{{name}}` 텍스트 자리표시자(템플릿 슬롯) 목록 표시 (이름은 중괄호·제어문자를 뺀 임의 텍스트, 중괄호 안 공백은 제거)

**사용법:** `ahwp slots [OPTIONS] <file>`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `<file>` |  |  | 대상 HWP/HWPX 파일 |
| `--json` |  |  | JSON으로 출력 |
| `--forms` |  |  | 한국 공문서 양식 필드도 나열 — 레이블 셀, 본문의 "라벨: 값", 자리표시자를 키·레이블·출처·신뢰도·등장 횟수·필수 여부와 함께 (JSON "fields"; kordoc 규칙) |
| `--occurrences` |  |  | 원본 해시에 묶인 개별 양식 위치와 지원하지 않는 대상을 JSON으로 표시 (--forms --json 필요) |

**예시**

```sh
ahwp slots template.hwpx
```

## `ahwp fill`

충실도 보존 템플릿 채우기 (hwpx의 `{{name}}`·공백을 넣은 `{{ name }}` 치환, 패키지 보존, 값은 그대로 삽입)

**사용법:** `ahwp fill [OPTIONS] --output <output> <input>`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `<input>` |  |  | 입력 HWPX 템플릿 |
| `-o, --output` | `<output>` |  | 출력 파일 경로 |
| `--set` | `<set>` |  | 자리표시자 채우기 "이름=값" (반복 가능; `{{이름}}` 치환, 공백을 넣은 `{{ 이름 }}`도 포함). "이름=@부분.md"이면 `{{이름}}` 앵커 문단을 부분 파일(md+HTML 표 블록, 계약 docs/design/18)로 교체 — 대규모 문서의 부분별 조합. "@@"는 리터럴 '@'. 이름은 첫 '='에서 끝나므로 '='가 든 이름은 --data로 넘김 |
| `--data` | `<data>` |  | 자리표시자 이름→값 JSON 객체 파일 (일괄 채우기; 이름은 `{{ 이름 }}`처럼 앞뒤 공백 제거; "parts": {"이름": "경로"} 부분 파일 교체, "tables": [...] 표 행 채우기) |
| `--json` |  |  | 치환 요약을 JSON으로 출력 ({output, replaced, counts}) |
| `--allow-partial` |  |  | 일부 요청이 자리를 찾지 못해도 일치한 값만 게시 (기본: 하나라도 미치환이면 실패). 하나도 일치하지 않으면 입력을 그대로 게시하고 모든 건수를 0으로 보고 |
| `--forms` |  |  | 같은 값으로 한국 공문서 양식 필드도 채움 (hwpx) — 레이블 셀 옆·아래 칸, 본문의 "라벨: 값", "라벨( )" 빈칸, "□항목" 확인란, "(라벨: )" 빈칸. 비어 있지 않은 값 칸과 "라벨:" 뒤 본문 텍스트는 덮어씀(덮어쓸 때마다 경고), 누름틀·그림·표가 든 칸은 쓰지 않으며 값은 그대로 넣음. 키는 공백·쌍점·괄호를 무시하고 비교하며, 보고서에 "unmatched"가 추가됨. 출력은 .hwpx |

**예시**

```sh
ahwp fill template.hwpx --set name=Kim -o filled.hwpx
```

## `ahwp validate`

구조 검증 (mimetype/필수 엔트리/XML 파싱) — 유효하면 종료코드 0

**사용법:** `ahwp validate [OPTIONS] <file>`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `<file>` |  |  | 대상 HWP/HWPX 파일 |
| `--json` |  |  | JSON으로 출력 |

**예시**

```sh
ahwp validate report.hwpx
```

## `ahwp redact`

개인정보(주민등록번호·전화·이메일·카드·계좌·여권·운전면허번호)를 글자 수와 구분자를 그대로 둔 채 마스킹 — 레이아웃이 움직이지 않음. 출력은 입력과 같은 형식이며 보고서와 stderr에는 검출 값이 절대 들어가지 않음. 마스킹할 값이 없으면 검증된 사본을 게시. --dry-run을 포함한 모든 모드에서 보호된 입력은 HWP_DOCUMENT_NOT_WRITABLE로 거부

**사용법:** `ahwp redact [OPTIONS] --output <output> <input>`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `<input>` |  |  | 입력 .hwp/.hwpx 파일 |
| `-o, --output` | `<output>` |  | 출력 경로 (입력과 같은 형식) |
| `--only` | `<only>` |  | 이 범주만 검출 (쉼표 구분 또는 반복): rrn, phone, email, card, account, passport, driver (반복 가능) |
| `--exclude` | `<exclude>` |  | 이 범주는 건너뜀 (쉼표 구분 또는 반복) (반복 가능) |
| `--mask-char` | `<mask-char>` | `*` | 마스킹 문자: 영문자·숫자·공백·구분자가 아닌 BMP 문자 하나 [기본값: *] |
| `--strict-accounts` | `true` \| `false` | `true` | 계좌번호는 같은 문단·표 행·열 머리글에 은행/계좌 표지가 있어야 검출 — false면 계좌 모양 숫자를 모두 마스킹 [가능한 값: true, false] [기본값: true] |
| `--report` | `<report>` |  | 다시 쓰기 가능 여부를 포함한 검출 값 없는 hwp-redact-report-v1 JSON을 기록 |
| `--dry-run` |  |  | 검출·기록·검증까지 한 임시 출력을 게시하지 않음 — --report가 없으면 보고서를 stdout으로 출력 |
| `--verify` |  |  | 출력을 다시 읽어 마스킹된 문서와 비교까지 수행 |
| `--metadata` |  |  | 작성자와 마지막 저장자도 지우고 제목·주제·키워드·설명을 마스킹. 나머지 저장된 항목과 이 텍스트 항목에 적힌 이름은 그대로 둠. 메모·변경 추적 작성자·문서 이력이 있거나 문서 정보가 ahwp가 인식하지 못하는 형식인 파일은 거부 |
| `--metadata-only` |  |  | --metadata와 같지만 본문은 그대로 둠: 본문과 미리보기의 개인정보는 검사하지도 마스킹하지도 않음 |

**예시**

```sh
ahwp redact report.hwpx -o redacted.hwpx
```

## `ahwp lint`

공문서 표기법·구조 규칙 검사 — 기본은 권고(advisory)이며 항상 종료코드 0. --strict는 오류 심각도 지적이 있을 때만 종료코드 1. diff(1) 관례(1 = 차이 발견)를 따르는 compare와 의도적으로 다름

**사용법:** `ahwp lint [OPTIONS] <file>`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `<file>` |  |  | 검사 대상 .md/.hwp/.hwpx 파일 ("-"는 stdin을 markdown으로 읽음) |
| `--profile` | `gongmun` \| `report` | `gongmun` | 린트 프로필: gongmun(기본) 또는 report — v1에서는 같은 규칙 표 사용 [가능한 값: gongmun, report] [기본값: gongmun] |
| `--json` |  |  | hwp-lint-report-v1 JSON 리포트로 출력 |
| `--strict` |  |  | 오류 심각도 지적이 있으면 종료 코드 1 (기본: 항상 종료 코드 0) |
| `--venue` | `<profile.json>` |  | venue-profile-v1 JSON 규칙 프로필 |
| `--variant` | `review` \| `final` | `review` | 심사본 또는 최종본 규칙을 선택 (기본: review) [가능한 값: review, final] [기본값: review] |
| `--map` | `<paper-map.json>` |  | 문서를 빌드할 때 쓴 논문 맵(paper-map-v1). .hwp/.hwpx에 --venue를 쓸 때 필수 |
| `--captions` | `<file>` |  | same_line_brackets 맵으로 paper build가 만든 캡션 기록 (기본: <문서>.captions.json) |

**예시**

```sh
ahwp lint paper.md --venue profile.json --strict
ahwp lint built.hwp --venue profile.json --map paper-map.json --strict
```

## `ahwp certify`

versioned policy로 package/semantic/native render/independent import 인증

**사용법:** `ahwp certify --policy <policy> --report <report> <input>`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `<input>` |  |  | 인증할 HWP/HWPX 입력 |
| `--policy` | `<policy>` |  | hwp-certification-policy-v1 JSON/YAML |
| `--report` | `<report>` |  | 새로 만들 원자적 artifact 디렉터리(기존 경로 거부) |

**예시**

```sh
ahwp certify report.hwp --policy policy.json --report evidence
```

## `ahwp corpus`

버전 고정 구조 문서 코퍼스를 2회 생성·재개방·native 인증

**사용법:** `ahwp corpus --manifest <manifest> --report <report>`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `--manifest` | `<manifest>` |  | hwp-structured-corpus-v1 manifest JSON |
| `--report` | `<report>` |  | 새로 만들 원자적 실행 보고서 디렉터리(기존 경로 거부) |

**예시**

```sh
ahwp corpus --manifest cases.json --report evidence
```

## `ahwp mcp`

MCP(Model Context Protocol) stdio 서버 — AI 에이전트용 도구 인터페이스

**사용법:** `ahwp mcp [OPTIONS]`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `--font-dir` | `<font-dir>` |  | 렌더/diff 도구의 기본 폰트 디렉터리 (반복 가능) |
| `--root` | `<root>` |  | 모든 파일 접근을 이 디렉터리 아래로 제한 (반복 가능). 기본: 제한 없음 |

**예시**

```sh
ahwp mcp --root .
```

## `ahwp serve`

컨테이너 배포용 MCP HTTP 서버 — 같은 도구를 POST /mcp로 제공

**사용법:** `ahwp serve [OPTIONS] --root <root>`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `--addr` | `<addr>` | `0.0.0.0:8080` | 수신 주소. 포트가 0이면 빈 포트를 골라 바인드된 주소를 stderr로 출력 [기본값: 0.0.0.0:8080] |
| `--root` | `<root>` |  | 작업 공간 root — 모든 파일 접근을 이 디렉터리 아래로 제한 |
| `--font-dir` | `<font-dir>` |  | 렌더/diff 도구의 기본 폰트 디렉터리 (반복 가능) |
| `--files` |  |  | root 아래에서 POST/GET /files/{name} 업로드·다운로드 활성화 |

**예시**

```sh
ahwp serve --root . --addr 127.0.0.1:8080
```

## `ahwp update`

자체 업데이트 — GitHub 릴리스에서 최신 `ahwp`를 받아 실행 중인 바이너리를 교체

**사용법:** `ahwp update [OPTIONS]`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `--check` |  |  | 교체 없이 현재/최신 버전만 확인 |
| `--tag` | `<tag>` |  | 특정 릴리스로 고정 (예: "v0.2.0" — 이전 버전으로 되돌릴 때) |
| `--force` |  |  | 같은 버전이어도 다시 받아 교체 (손상된 설치 복구용) |
| `--json` |  |  | JSON으로 출력 |

**예시**

```sh
ahwp update --check
```

## `ahwp paper`

학술지 양식을 점검하거나 원고를 작성하고 심사용으로 검사합니다.

**사용법:** `ahwp paper <COMMAND>`

_인자·플래그 없음_

**예시**

```sh
ahwp paper inspect journal.hwp
```

## `ahwp paper inspect`

논문 역할별 스타일 맵 제안

**사용법:** `ahwp paper inspect [OPTIONS] <template>`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `<template>` |  |  | 학술지 HWP/HWPX 양식 |
| `-o, --output` | `<output>` |  | paper-map-v1 JSON 파일 저장 |
| `--json` |  |  | 논문 스타일 맵을 JSON으로 표준 출력에 표시 |

**예시**

```sh
ahwp paper inspect journal.hwp -o map.json
```

## `ahwp paper build`

맵에 지정된 학술지 스타일로 예시 본문을 바꾸고 원고를 작성합니다.

**사용법:** `ahwp paper build --template <t> --map <m> --from <md> -o <out> [options]`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `--template` | `<file>` |  | 학술지 HWP/HWPX 양식 |
| `--map` | `<map>` |  | 검토한 paper-map-v1 JSON |
| `--from` | `<md>` |  | YAML 머리말이 있는 마크다운 원고 |
| `--math` | `latex` \| `hwp` |  | 원고 수식 문법 (미지정 시 달러 구분 텍스트 유지; 지정값: latex 또는 hwp) [가능한 값: latex, hwp] |
| `--root` | `<dir>` |  | 이미지 참조를 허용할 디렉터리 (반복 가능; 이 밖의 이미지는 거부) |
| `-o, --output` | `<out>` |  | 작성한 원고 저장: .hwp는 HWP 5.0, .hwpx는 HWPX로 작성 (다른 확장자는 거부) |
| `--variant` | `review` \| `final` | `final` | 심사용 또는 최종 원고 선택 [가능한 값: review, final] [기본값: final] |
| `--bib` | `<bib>` |  | 인용을 확인하고 참고문헌을 작성할 BibTeX 또는 CSL-JSON 파일 |
| `--report` |  |  | paper-build-report-v1 JSON을 표준 출력에 표시 |

**예시**

```sh
ahwp paper build --template t.hwp --map m.json --from p.md -o f.hwp
ahwp paper build --template t.hwp --map m.json --from p.md -o f.hwpx
```

## `ahwp paper anonymize`

저자를 드러내는 항목(문서 정보, 문서 이력, 논문 맵의 저자·소속·감사의 글·저자 소개 역할 문단, 지정한 이름·이메일·ORCID, 자동으로 지울 수 없는 캡션, 미리보기와 저장된 데이터, 파일 이름)을 보고합니다. -o를 주면 지운 사본을 쓰고, 다시 검사해 깨끗할 때만 저장하며 입력은 바꾸지 않습니다. 검출이 남으면 종료 코드 1

**사용법:** `ahwp paper anonymize [OPTIONS] <input>`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `<input>` |  |  | HWP/HWPX 원고 |
| `--map` | `<map>` |  | 저자·소속·감사의 글·저자 소개 스타일을 지정한 paper-map-v1 JSON |
| `--names` | `<names>` |  | 찾을 이름·이메일·ORCID (쉼표로 구분) (반복 가능) |
| `--from` | `<from>` |  | front matter에 저자 목록이 있는 Markdown 원고 |
| `-o, --output` | `<output>` |  | 지운 사본 저장 (입력 파일은 불가) |
| `--json` |  |  | anonymize-report-v1 JSON을 표준 출력에 표시 |

**예시**

```sh
ahwp paper anonymize paper.hwp --names Hong,hong@example.com
ahwp paper anonymize paper.hwp --map map.json --from paper.md -o review.hwp
```

## `ahwp skill`

번들된 에이전트 스킬(AI 코딩 어시스턴트용 SKILL.md) 관리

**사용법:** `ahwp skill <COMMAND>`

_인자·플래그 없음_

**예시**

```sh
ahwp skill export -o ./hwp
```

## `ahwp skill export`

임베드된 스킬 트리(SKILL.md, SKILL.ko.md, 공문서·학술 논문 안내, references/, templates/)를 디렉터리에 기록 (기본 ./hwp)

**사용법:** `ahwp skill export [OPTIONS]`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `-o, --output` | `<output>` |  | 스킬 트리 출력 디렉터리 (--install과 동시 사용 불가) |
| `--install` | `claude-code` \| `codex` \| `amazon-quick` |  | 대신 알려진 에이전트 스킬 디렉터리에 설치 |
| `--quick-profile` | `<id-or-absolute-path>` |  | Amazon Quick 프로필 ID 또는 절대 프로필 디렉터리 (Amazon Quick 설치 전용) |

**예시**

```sh
ahwp skill export --install codex
```

## `ahwp dump`

[개발자용] 레코드/패키지 구조 덤프

**사용법:** `ahwp dump [OPTIONS] <file>`

| 인자/플래그 | 값 | 기본값 | 설명 |
|---|---|---|---|
| `<file>` |  |  | 대상 HWP/HWPX 파일 |
| `--stream` | `<stream>` |  | 대상 스트림/엔트리 (예: "DocInfo", "BodyText/Section0", "Contents/header.xml") |
| `--raw` |  |  | 레코드 페이로드를 hex로 출력 |
| `--json` |  |  | JSON으로 출력 |

**예시**

```sh
ahwp dump report.hwp --stream DocInfo
```
