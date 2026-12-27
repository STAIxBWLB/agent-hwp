[한국어](academic-papers.ko.md) · [English](academic-papers.md)

# 학술 논문

`ahwp`로 Markdown 원고를 HWP 또는 HWPX 학술지 양식에 맞춰 준비하는 절차를 설명합니다. 심사용과
최종본의 양식 처리, 지원하는 원고 문법, 제출 전 확인을 다룹니다. 에이전트가 따를 체크리스트는
[hwp 학술 논문 하위 안내서](../../skills/hwp/academic-papers.ko.md)를 참고하세요.

## 사용할 때

한국 학술지나 학회가 HWP/HWPX 양식과 투고 규정을 제공할 때 이 절차를 사용합니다. 스타일이나
쪽수 제한을 정하기 전에 최신 양식과 규정을 요청합니다. 논문 맵 제안, 선택한 변형의 빌드,
학술지 프로필에 따른 Markdown 검사, 렌더링, 식별 정보 검사를 진행합니다.

## 먼저 요청할 정보

- 학술지 양식 파일(`.hwp` 또는 `.hwpx`). `paper inspect`는 구형 HWP 3.x나 HWPML을 빌드 양식으로
  받지 않습니다. 먼저 HWP 5.0 또는 HWPX로 변환합니다.
- 최신 투고 규정 URL 또는 출처와 날짜가 적힌 `venue-profile-v1` JSON 파일
- 논문 제목과 지원되는 YAML front matter. 최종본에 포함할 저자 정보도 확인합니다.
- Markdown 원고, 로컬 이미지와 이미지가 든 디렉터리
- 필요한 변형(`review` 또는 `final`), 수식 문법, 인용이 있다면 참고문헌 파일
- 페이지 검토에 사용할 수 있는 학술지 지정 글꼴

## 작업 순서

### 양식을 확인하고 맵 검토

`paper inspect`로 `paper-map-v1` 제안 맵을 만듭니다. 맵은 양식의 SHA-256에 묶이므로 이전 양식용
맵은 양식이 바뀌면 거부됩니다.

```sh
ahwp paper inspect fixtures/samples/journal-template.hwp -o paper-map.json
```

실제 양식과 스타일 ID를 대조해 제안된 역할을 검토합니다. 제목, 저자, 초록, 본문, 캡션,
참고문헌 역할을 확인합니다. 예시 본문 범위와 참고문헌 예시 범위가 의도한 문단을 가리켜야 합니다.
제안에 없는 역할은 양식에서 스타일을 확인한 후 `unmapped` 목록에서 선택합니다. 확인한 역할은
`confidence: high`, `evidence: reviewed`로 표시합니다. 분리해야 할 역할에 같은 스타일을 재사용하지
마세요.

### 선택 변형 빌드

검토한 맵을 사용합니다. 아래는 Markdown 원고에 수식, 참고문헌, 그림을 넣고 `figures/` 아래의
이미지만 허용하여 심사용 변형을 빌드하는 예입니다. 심사용 빌드만으로는 익명화가 되지 않습니다.
블라인드 심사본으로 사용하기 전에 `paper anonymize`를 실행해 깨끗한 결과를 확인합니다.

```sh
ahwp paper build --template fixtures/samples/journal-template.hwp \
  --map paper-map.json --from manuscript.md --variant review \
  --math latex --root figures --bib references.bib \
  -o paper-review.hwp --report
```

`--variant`의 기본값은 `final`이므로 심사용 파일은 `review`를 명시합니다. 심사용 변형은 맵에
지정된 저자, 소속, 감사의 글, 약력 역할을 생략합니다. 기본 인용 방식은 숫자형이며 처음 인용한
순서대로 번호를 붙입니다. BibTeX와 CSL-JSON을 참고문헌 입력으로 받습니다. 맵에는 참고문헌 표제와
항목 역할이 있어야 합니다. 인용되지 않은 항목은 경고와 함께 제외되고, 정의되지 않은 인용 키가
있으면 원고 줄을 표시하고 빌드를 중단합니다. `--bib` 없이 빌드하면 양식의 예시 참고문헌 목록(참고문헌
표제와 항목)을 지우므로 원고에 쓴 참고문헌만 남습니다. 맵의 범위를 안전하게 지울 수 없으면 예시 목록
전체를 남기고 경고하므로 맵의 `reference_heading`과 `reference` 역할을 확인합니다. 안전하지 않은 경우는 맵에 두
참고문헌 역할 중 하나만 있거나, 표제가 여럿이거나, 다른 역할과 스타일이 겹치거나, 본문 범위와 겹치거나, 표제 바로
뒤에 항목이 없거나, 범위 밖에 reference 스타일 문단이 있거나(목록 안에 맵에 없는 스타일 문단이 끼어든 경우 등),
지울 문단에 개체가 있거나, 구역이 비게 되는 경우입니다. 참고문헌 역할이 없는 맵은 아무것도 바꾸지 않습니다.
`--report`는 선택 기능이며
`paper-build-report-v1` JSON을 출력합니다.

허용할 이미지 디렉터리마다 `--root`를 반복 지정할 수 있습니다. 상대 이미지 경로는 원고 디렉터리,
상대 `--root` 경로는 현재 작업 디렉터리를 기준으로 해석합니다. 모든 루트 밖의 경로와 루트 밖을
가리키는 심볼릭 링크는 출력 전에 거부됩니다. `--root`가 없으면 기존 이미지 경로 처리를 사용합니다.

`--math`가 없으면 달러로 감싼 텍스트는 그대로 남습니다. `--math latex`는 지원하는 LaTeX 부분
문법을 변환하고 `--math hwp`는 한글 수식 입력으로 처리합니다. 지원하지 않는 LaTeX 명령은 원고
줄과 함께 오류로 보고합니다.

### Markdown 원고 린트

학술지 린트는 Markdown 원고와, `--map`을 주면 빌드한 HWP를 읽습니다. 빌드할 변형과
같은 변형을 선택하고 `--strict`로 오류 수준 결과를 실패 처리합니다.

```sh
ahwp lint manuscript.md --venue examples/venue-profiles/profile-b.json \
  --variant review --strict
```

린트는 항상 일반 Markdown 표기 규칙을 실행합니다. `--venue`를 지정하면 해당 프로필에 선언된
검사만 실행합니다. 프로필에 따라 초록 분량, 영문 초록 단어 수, 키워드 수, 필수 블록, 캡션 언어,
익명 심사 문구, 참고문헌 형식을 검사할 수 있습니다. 프로필이 `caption_language`나 `blind_review`를 선언하지
않으면 해당 항목은 검사하지 않습니다. 결과가 깨끗해도 선언된 검사만 통과한 것입니다. 일반 구조 규칙은
`# I. 서론` 같은 ASCII 로마 숫자 제목과 `(1)` 또는 `가.`로 시작하는 문단을 오류로 표시합니다.
투고 규정이 허용하면 유니코드 로마 숫자 `# Ⅰ. 서론`을 사용해 제목 오류를 피할 수 있습니다.
규정이 ASCII 숫자 형식을 요구하면 그대로 따르고 일반 규칙의 결과를 린트의 한계로 봅니다.
학술지 검사가 모두 통과해도 `--strict`는 종료 코드 1을 반환할 수 있습니다. 프로필의 URL·확인
날짜를 최신 규정과 대조합니다. `--venue` 없이 `ahwp lint --strict`를 실행하면 일반 규칙만
실행하며 학술지 규정 준수를 판정하지 않습니다.

Markdown에서 필수 `references` 블록 규칙은 `References` 또는 `참고문헌` 제목 아래 텍스트만 보며
`paper build --bib`에 지정한 참고문헌은 받지 않습니다.

원고의 참고문헌 수는 수식 변환을 켠 빌드를 기준으로 셉니다. 수식만 있는 문단은 항목에서
제외합니다. 수식 변환에 실패하면 달러 기호를 일반 텍스트로 처리해 다시 검사합니다.
`--math` 없이 빌드하면 수식이 일반 텍스트 항목으로 집계될 수 있으므로 빌드한 사본에서
실제 항목 수를 확인합니다.

빌드한 사본도 빌드에 쓴 맵과 함께 린트합니다. 빌드한 `.hwp`/`.hwpx`에서는 쪽수 제한(조판 추정값, 경고),
캡션 위치, `paper build`가 쓴 참고문헌 목록(`--bib` 목록 포함)도 검사합니다. `paper/reference-format`은
두 입력 모두에서 DOI, 한국어 항목의 영문 표기, 번호식·저자-연도식, 항목 수를 검사합니다. 빌드한 사본의
익명 심사 검사는 문서의 메타데이터와 기록, 식별 역할 문단을 검사하며, 검사가 아무것도 찾지 못하면 통과합니다. 검사가 문제를 보고하면 `paper anonymize -o`로 익명 사본을 만들어 그 사본을 린트합니다.

```sh
ahwp lint review.hwp --venue venue-profile.json --map paper-map.json --variant review --strict
```

맵이 `same_line_brackets`이면 `paper build`는 문서와 함께 `paper.hwp.captions.json` 같은
캡션 기록을 저장합니다. 원고와 함께 보관하고 투고 파일에서는 제외하세요. `paper anonymize -o`로
만든 복사본은 위 명령에 `--captions paper.hwp.captions.json`을 추가해 원본 기록을 사용하세요.
`next_line`에서는 기록이 필요 없으므로 이 옵션을 빼세요.

`--bib` 없이 빌드하면 맵으로 안전하게 범위를 확인할 수 있는 양식의 예시 참고문헌 목록은 제거합니다.
범위가 안전하지 않으면 목록을 남기고 경고하므로, 빌드 린트는 남은 예시 목록을 판정합니다.

맵은 하나의 스타일에 여러 역할을 지정할 수 있습니다. 빌드 린트는 본문, 첫 문단, 참고문헌 역할이
같은 스타일을 공유할 때 공유하는 모든 역할을 검사하므로, 이 스타일 공유 때문에 검사가 빠지지 않습니다.
front matter 필드 역할이나 제목 역할이 다른 역할과 같은 스타일을 공유하면 스타일만으로 둘을 구분할 수 없으므로,
빌드 린트는 조용히 깨끗하다고 보고하지 않고 맵을 거부하며 역할마다 별도 스타일을 지정하도록 요청합니다.
거부되는 필드 역할은 `title`, `title_en`, `abstract`, `abstract_en`, `keywords`, `keywords_en`, `author`, `acknowledgement`, `bio`와 모든 제목 역할입니다. front matter 역할 `author_en`, `affiliation`, `affiliation_en`은 그 자체로 거부되지 않습니다. 빌드 린트는 이 역할들을 읽지만 구분하지 않습니다. 프로필의 익명 심사 규칙이 적용되는 경우, 이 역할 중 하나가 저자를 식별하지 않는 역할과 스타일을 공유하면 해당 스타일의 모든 문단이 식별 문단으로 세어지므로 맵을 거부합니다. `author_en`, `affiliation`, `affiliation_en`끼리만 스타일을 공유하는 경우는 허용되며, `author`, `acknowledgement`, `bio`, `bio_heading`은 위 front matter 규칙에서 거부됩니다.
빌드 린트가 읽지 않는 역할(캡션, 표 내용 등)이 스타일을 공유하는 경우는 허용됩니다.

### 페이지 렌더링 및 확인

빌드 파일을 렌더링해 페이지별로 확인합니다. PDF는 페이지를 넘겨보고 쪽수를 셀 때 편리합니다.
PNG와 SVG 출력도 사용할 수 있습니다.

```sh
ahwp render paper-review.hwp -o paper-review.pdf
```

제목과 초록, 제목 단계, 표·그림 위치, 수식, 인용 표시, 참고문헌, 페이지 나눔을 확인합니다.
지정 글꼴이 있으면 사용합니다. `ahwp render`는 시각 검토를 돕지만 한글 오피스와 같은 쪽 나눔을
보장하지 않습니다.

### 심사용 사본 익명화 및 재검사

검토한 맵과 원고를 함께 사용해 빌드한 심사용 파일을 검사합니다. `-o`는 별도 출력 파일을
만들며 입력을 덮어쓰지 않습니다.

```sh
ahwp paper anonymize paper-review.hwp --map paper-map.json \
  --from manuscript.md -o paper-review-blind.hwp --json
```

문서 메타데이터, 이력, 맵에 적힌 식별 문단, 지정한 이름·이메일·ORCID, 미리보기 내용과 저장된
바이트를 검사합니다. 캡션처럼 수정할 수 없는 식별 요소는 발견 결과로 보고될 수 있습니다. 재검사에서
식별 정보가 없을 때만 제거 사본을 발행합니다. 종료 코드 1은 식별 정보가 남았거나 맵의 식별 역할을
찾지 못한 경우입니다. 역할을 찾지 못했을 때는 `findings`가 비어 있고 `unresolved_roles`에 원인이
표시될 수 있습니다. JSON 결과가 `clean: true`이고 `output`에 경로가 있을 때만 진행합니다. 출력하지
않고 검사만 하려면 `-o`를 빼세요. 출력 없는 검사는 저장된 미리보기 이미지를 확인할 수 없어 검증
불가로 보고할 수 있습니다. 별도 익명 사본을 만들고 다시 검사할 때 `-o`를 지정합니다.

## Markdown 작성 규칙

### YAML front matter

파일 첫 부분을 `---` 두 줄 사이의 YAML front matter로 작성합니다. `title`은 필수이고 알 수 없는
키는 거부됩니다. 지원 키는 다음과 같습니다.

| 키 | 내용 |
|---|---|
| `title`, `title_en` | 한국어 제목, 선택 영문 제목 |
| `authors` | 저자 객체 목록: `name`, `name_en`, `affiliation`, `affiliation_en`, `email`, `orcid`, `corresponding` |
| `abstract`, `abstract_en` | 한국어 초록과 선택 영문 초록 |
| `keywords`, `keywords_en` | 키워드 목록 |
| `acknowledgement` | 감사의 글 |
| `bio` | 저자 이름을 약력 문구에 연결하는 맵 |
| `header` | 선택 `volume`, `number`, `pages`, `doi` 값 |

저자 이메일은 `corresponding: true`인 교신 저자의 연락처 각주에만 기록됩니다. 다른 저자 항목의
이메일은 출력되지 않습니다.

예시:

```yaml
---
title: 합성 관측
title_en: Repeated observations of synthetic data
authors:
  - name: 예시 연구자
    name_en: Example Researcher
    affiliation: 예시 연구소
    email: researcher@example.invalid
    corresponding: true
abstract: 합성 자료를 사용한 짧은 연구다.
abstract_en: A short synthetic study.
keywords: [합성 자료, 관측]
keywords_en: [synthetic data, observation]
acknowledgement: 합성 예제에만 쓰인 내용이다.
bio:
  예시 연구자: 합성 예제를 연구한다.
header:
  volume: "1"
  number: "1"
  pages: 1-5
---
```

값이 있는 각 front matter 블록에는 맵의 역할과 양식의 예시 문단이 있어야 합니다. 둘 중 하나가
없으면 빌드가 오류로 중단됩니다. 맵에 역할을 추가하거나 빌드 전에 해당 키를 제거합니다. 심사용
빌드는 식별 역할을 생략하고 최종 빌드는 맵에 연결된 역할에 원고의 값을 채웁니다. front matter는
양식에서 빠진 정보를 추론하지 않습니다. `header` 블록은 예외입니다. `volume`, `number`, `pages`, `doi`는
문단 역할이 아니라 맵의 머리말·꼬리말 슬롯에 연결되며, 일치하는 슬롯이 없으면 오류 없이 생략됩니다.
심사용 빌드에는 header 값이 적용되지 않습니다. 필요한 슬롯을 맵에 연결하고 렌더링한 최종본에서 각 값이
표시되는지 확인합니다.

### 레이블과 상호 참조

제목, 그림, 표, 표시 수식에 안정적인 레이블을 넣고 원고에서 참조합니다.

```markdown
# 연구 방법 {#sec:method}

@sec:method, @fig:architecture, @eq:energy를 확인한다.

![구조도](figures/architecture.png){#fig:architecture caption_en="Architecture"}

$$E = mc^2$$ {#eq:energy}

| 항목 | 값 |
| --- | --- |
| A | 1 |
Table: 결과 {#tbl:results caption_en="Results"}
```

참조에는 `@sec:`, `@fig:`, `@tbl:`, `@eq:`를 씁니다. 레이블은 한 번만 정의합니다. 그림 캡션은
이미지의 대체 텍스트와 속성을 사용하고, 표 캡션은 표 다음에 둡니다. 번호와 레이블은 자동 번호
필드가 아니라 출력 문서의 일반 텍스트입니다.

### 수식

`--math latex`는 지원하는 LaTeX 부분 문법에서만 사용합니다. 분수, 제곱근, 위·아래 첨자, 그리스
문자, 일반 연산자, 악센트, 행렬, cases, aligned를 지원합니다.

```markdown
문장 안에는 $x_i^2$를 쓸 수 있습니다.

$$
\frac{a}{b} = \sqrt{x_1^2 + x_2^2}
$$ {#eq:distance}
```

`--math`가 없으면 달러로 감싼 원문을 유지합니다. `--math hwp`는 한글 수식 문법으로 이미 작성된
경우에 사용합니다. 제목, 목록 항목, 표 셀의 표시 수식은 해당 블록 안에 유지되고 별도 문단으로
분리되지 않습니다. 그림 대체 텍스트의 수식은 캡션 문자열로 남습니다. 지원되지 않는 명령은
추정하지 않고 오류로 거부합니다.

### 인용과 참고문헌

본문에 Pandoc 형식으로 인용하고 일치하는 참고문헌 파일을 빌드에 지정합니다.

```markdown
이전 연구도 같은 패턴을 보고했다 [@sample2026].
두 연구를 비교한다 [@sample2026; @model2025].
예를 들어 [see @sample2026, p. 4; compare @model2025, pp. 5-7, 설명]처럼 앞말과 뒷말을 넣습니다.
저자를 생략하려면 [-@sample2026, chap. 2]를 사용합니다.
@sample2026 [p. 4]는 합성 기준선을 설명한다.
[@sample2026]은 합성 기준선을 설명한다.
```

인용 묶음은 텍스트 앞말과 뒷말, 페이지 위치(`p.`, `pp.`), 장 위치(`chap.`), 저자 생략(`-@key`)을
지원합니다.
페이지 위치에는 숫자 또는 올바른 로마 숫자의 단일 값, 범위, 쉼표로 구분한 목록을 쓸 수 있으며 끝에
`passim`을 붙일 수 있습니다. `chap.`에는 장 번호 하나를 씁니다. 대괄호 인용 묶음에서 위치 값
뒤의 텍스트는 인용 뒷말로 남고, 작성한 `p.`, `pp.` 레이블도 유지합니다. 서술형 인용 키 뒤에서
`p.`, `pp.`, `chap.`으로 시작하는 대괄호에는 지원되는 위치 표기 하나만 넣어야 합니다. 그 밖의
대괄호 텍스트는 일반 본문으로 남습니다. 앞말·뒷말에 대괄호, 다른 `@` 참조, 인라인 Markdown 서식,
백슬래시 이스케이프 또는 문자 참조가 있으면 키와 원고 줄을 표시하며 거부합니다. 인용 키 없는
세미콜론 구간이나 위치 표기의 레이블 뒤에 유효한 값이 없는 경우에도 거부합니다.

`--bib`에는 BibTeX(`.bib`) 또는 CSL-JSON(`.json`, `.csljson`)을 지정합니다. 현재 CLI는 숫자형
인용을 사용하고 처음 인용한 순서대로 번호를 붙입니다. 인용된 항목만 맵의 참고문헌 범위에 씁니다.
양식의 예시 범위에 번호나 참고문헌을 직접 입력하지 마세요. 정의되지 않은 키는 원고 줄을 표시하고
빌드를 중단하며, 사용되지 않은 항목은 경고와 함께 제외됩니다. 서술형 인용 `@key` 뒤에 조사나
다른 한글을 붙이지 마세요. 한글도 키의 일부로 읽힙니다. 조사를 붙이려면 `[@key]은`처럼 대괄호
형식을 사용하거나 `@key 은`처럼 공백으로 구분합니다. `--bib`를 지정하지 않으면 인용 표시는
출력에서 원문 그대로 남고 빌드가 오류를 보고하지 않습니다.

## 제출 전 확인

- 양식과 `paper-map-v1`이 일치하며 역할, 예시 범위, 참고문헌 예시를 검토했는지 확인합니다.
- Markdown 원고를 선택한 `--variant`, `--strict`로 학술지 린트합니다. 통과하거나 남은 오류가 모두
  문서화된 린트 한계이고 최신 투고 규정과 수동 대조되어야 합니다. 경고도 확인합니다. CLI는 구현한
  규칙만 검사합니다.
- 필요한 경우 `review`와 `final`을 각각 빌드합니다. 심사용 파일을 저자 정보가 포함된 최종 제출본으로
  사용하지 않습니다.
- 렌더링 파일과 HWP/HWPX를 한글 오피스에서 엽니다. 쪽수, 줄바꿈, 캡션, 수식 번호, 인용 표시,
  참고문헌을 지정 글꼴로 확인합니다.
- `ahwp paper anonymize -o ... --json`을 실행해 식별 정보가 없는 심사용 사본이 발행되었는지
  확인합니다. 결과에 검출이 있으면 진행하지 않습니다.
- 업로드 전에 저자에게 원고의 최종 내용과 최신 투고 규정을 확인받습니다.

## 도구가 하지 않는 일

`ahwp`는 논문 제출, 표절·유사도 검사, 연구 내용 작성·사실 확인, 저자 결정, 모든 투고 규정 준수
인증을 하지 않습니다. 학술지 린트는 위에서 설명한 일부 규칙만 확인하며 프로필에 적힌 모든
항목을 강제하지 않습니다. 맵은 사람이 검토해야 하는 제안입니다. 렌더링과 쪽수는 한글 오피스와
다를 수 있고, 익명화 성공이 학술지의 게재를 보장하지 않습니다.

## fixture walkthrough

추적되는 시작 자료는 `fixtures/samples/journal-template.hwp`와 표, 각주, 네 단계 제목이 포함된 합성
원고 `fixtures/samples/journal-manuscript.md`입니다. 원고를 임시 작업 디렉터리에 복사하고, 내장
`profile-b.json`에 맞도록 양쪽 언어 키워드를 각각 5개로 늘립니다. `[@example2026]` 같은 인용과
일치하는 합성 CSL-JSON 항목도 추가합니다. 저자 정보는 합성값으로 유지합니다. 맵을 검사·검토하고,
`review`를 빌드하고, Markdown 원고를 린트하고, HWP를 렌더링한 다음 별도 파일로 익명화합니다.
fixture 자체는 수정하지 않습니다. 재현할 수 있도록 정확한 명령과 린트·익명화 결과를 pull request에
기록합니다.
