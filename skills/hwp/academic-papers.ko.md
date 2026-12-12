[한국어](academic-papers.ko.md) · [English](academic-papers.md)

# 학술 논문

학술지나 학회가 제공한 HWP/HWPX 양식에 Markdown 원고를 작성할 때 이 안내서를 사용합니다.
영문이 정본이며, `academic-papers.md`가 전체 한국어 미러입니다.

## 사용할 때

HWP/HWPX 제출 양식이 있고 Markdown으로 원고를 작성할 수 있을 때 논문 작성 절차를 따릅니다.
다른 학술지의 관행으로 스타일, 쪽수 제한, 필수 항목을 추정하지 말고 해당 학술지의 최신 투고
안내를 요청합니다.

## 먼저 요청할 정보

- 학술지 양식(`.hwp` 또는 `.hwpx`)과 최신 투고 안내 링크
- 출력 변형: `review` 또는 `final`
- 선택한 변형에 필요한 제목, 저자 이름, 소속, 연락처, 초록, 키워드, 감사의 글, 약력
- 상대 경로를 가진 그림·표 파일과 이미지 허용 디렉터리
- 지원하는 LaTeX 부분 문법 또는 한글 수식 입력 여부
- 인용 원고라면 `.bib` 또는 CSL-JSON 참고문헌 파일과 인용 키
- 사용 가능한 학술지 규정 JSON. 출처 없이 규정을 만들지 말고, 링크만 받은 경우 프로필 작성 전에
  확인을 요청합니다.

## 작업 순서

### 양식 확인

역할과 스타일의 제안 맵을 만들고, 빌드 전에 항목별 연결을 검토합니다.

```sh
ahwp paper inspect journal.hwp -o paper-map.json
```

맵은 양식의 SHA-256에 묶입니다. 학술지가 개정 양식을 제공하면 다시 검사합니다. 제목, 초록,
본문, 캡션, 참고문헌 역할이 올바른 스타일과 예시 범위를 가리키는지 확인합니다. 신뢰도가 낮거나
빠진 역할은 사람이 검토해야 합니다.

### 심사용 또는 최종본 빌드

변형을 명시하여 빌드합니다. `review`를 선택하면 저자, 소속, 감사의 글, 약력처럼 식별 정보가
담긴 앞부분 역할은 빌더가 생략합니다.

```sh
ahwp paper build --template journal.hwp --map paper-map.json --from manuscript.md \
  --variant review --math latex --root figures --bib references.bib \
  -o paper-review.hwp --report
```

허용할 이미지 디렉터리마다 `--root`를 한 번씩 지정합니다. `--bib`에는 BibTeX 또는 CSL-JSON을
지정하고 모든 인용 키가 파일에 있는지 확인합니다. CLI는 첫 인용 순서대로 숫자를 붙이고 맵에서
정한 참고문헌 범위에 목록을 넣습니다. 인용되지 않은 항목은 경고와 함께 제외됩니다. `--math`가
없으면 달러 기호로 감싼 텍스트는 수식으로 바뀌지 않습니다. 필요 없는 옵션은 빼세요.

### 원고 린트

학술지 린트는 Markdown 원고를 읽습니다. 빌드된 HWP 파일 린트가 원고 검사를 대신하지 않습니다.
렌더링 전에 심사 변형을 엄격 모드로 검사합니다.

```sh
ahwp lint manuscript.md --venue venue-profile.json --variant review --strict
```

모든 결과를 최신 투고 안내와 대조합니다. 엄격 모드는 오류 수준 결과가 있으면 0이 아닌 종료
코드를 반환합니다. 학술지 프로필이 없으면 `ahwp lint manuscript.md --strict`로 표준 Markdown
표기 검사를 할 수 있지만, 이를 학술지 규정 준수 판정으로 보면 안 됩니다.

### 렌더링하고 쪽 검토

심사용 사본을 렌더링한 뒤 모든 쪽을 확인합니다. 특히 제목과 초록 배치, 표, 그림, 수식, 참고문헌을
살펴봅니다.

```sh
ahwp render paper-review.hwp -o paper-review.pdf
```

렌더링은 검토를 돕는 기능입니다. 가능하면 학술지가 지정한 글꼴로 쪽수와 페이지 나눔을 확인하고,
제출 전에 한글 오피스에서 파일을 엽니다.

### 심사용 사본 익명화

맵과 원고를 함께 사용해 식별 정보를 검사하고, 별도 파일로 제거된 사본을 만듭니다.

```sh
ahwp paper anonymize paper-review.hwp --map paper-map.json --from manuscript.md \
  -o paper-review-blind.hwp --json
```

입력 파일은 덮어쓰지 않습니다. 다시 검사해 식별 정보가 남지 않은 경우에만 출력 파일을 만듭니다.
이 `-o` 실행에서 나온 JSON 결과를 확인합니다. 출력 없이 검사하는 방식은 저장된 미리보기 이미지의
내용을 검증할 수 없어 확인 불가 결과를 보고할 수 있습니다. 검출이 남으면 원인을 확인해 원고나
문서에서 제거한 뒤 다시 실행합니다.

## Markdown 작성 규칙

- YAML front matter를 `---` 두 줄 사이에 둡니다. `title`은 필수입니다. 지원 키는 `title_en`,
  `authors`, `abstract`, `abstract_en`, `keywords`, `keywords_en`, `acknowledgement`, `bio`,
  `header`입니다. 저자 항목은 `name`, `name_en`, `affiliation`, `affiliation_en`, `email`,
  `orcid`, `corresponding`을 받습니다. `header`는 `volume`, `number`, `pages`, `doi`를 받습니다.
  알 수 없는 키는 거부됩니다.
- 제목과 객체에 안정적인 레이블을 붙이고 `@sec:`, `@fig:`, `@tbl:`, `@eq:`로 참조합니다. 그림
  레이블은 이미지 속성에, 표 레이블은 Markdown 표 다음에, 수식 레이블은 표시 수식 다음에 둡니다.
  빌더가 참조를 표시된 번호나 제목으로 바꿉니다.
- 수식은 `$...$` 또는 `$$...$$`로 씁니다. 지원하는 부분 문법에는 분수, 제곱근, 위·아래 첨자,
  그리스 문자, 일반 연산자, 악센트, 행렬, cases, aligned가 포함됩니다. 해당 부분 문법에는
  `--math latex`, 이미 한글 수식 입력인 경우에만 `--math hwp`를 지정합니다. 지원되지 않는
  LaTeX 명령은 명령과 원고 줄을 표시하고 실패합니다.
- Pandoc 인용은 `[@key]`, 묶음 인용은 `[@key1; @key2]`, 서술형 인용은 `@key`로 씁니다.
  연결된 BibTeX 또는 CSL-JSON 파일을 `--bib`로 지정합니다. 참고문헌 번호를 직접 입력하지
  마세요. 빌더가 인용 순서대로 지정합니다.
- 상대 경로로 이미지를 연결하고 허용할 모든 디렉터리를 `--root`로 지정합니다. 루트 밖의 경로와
  루트 밖을 가리키는 심볼릭 링크는 출력 전에 거부됩니다.

## 제출 전 확인

- 맵이 정확한 양식에 묶여 있고 역할·참고문헌 범위를 검토했는지 확인합니다.
- 선택 변형의 학술지 린트가 `--strict`로 통과하고, 프로필의 출처 URL과 날짜가 최신 투고 안내와
  일치하는지 확인합니다.
- 출력 파일을 열어 쪽수, 그림, 표, 수식, 인용, 참고문헌을 눈으로 확인합니다.
- `ahwp paper anonymize -o ... --json` 결과가 clean이고 익명 사본이 작성되었는지 확인합니다.
  비익명 제출본은 별도로 `final` 변형으로 빌드합니다.
- 제출 전에 한글 오피스에서 출력물을 열고 최신 학술지 규정과 대조합니다.

## 도구가 하지 않는 일

`ahwp`는 논문 제출, 표절·유사도 검사, 누락된 연구 내용 작성, 모든 학술지 규정 준수를 인증하지
않습니다. 학술지 린트는 구현된 일부 규칙만 검사하며 프로필에 적힌 모든 항목을 검사하지 않습니다.
논문 맵은 사람이 검토해야 하는 제안이고, 렌더링의 쪽 나눔은 한글 오피스와 다를 수 있습니다.
내용, 저자 자격, 연구 윤리와 제출 여부는 저자에게 확인합니다.

작업 예시와 전체 Markdown 예시는
[`docs/manual/academic-papers.ko.md`](../../docs/manual/academic-papers.ko.md)를 참고하세요.
