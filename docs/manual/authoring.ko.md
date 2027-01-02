[한국어](authoring.ko.md) · [English](authoring.md)

# 문서 작성

새 HWP/HWPX 파일을 만드는 방법을 다룬다. DocumentSpec·TemplateSpec 명세에서 합성하기, 공문서 작성하기, JSON IR에서 재생성하기다. 기존 문서를 고치는 것이 아니라 문서를 새로 쓰는 사람과 에이전트를 위한 페이지다.

## 명세로 문서 합성하기

`compose`는 v1 JSON/YAML 명세를 문단·런·스타일·목록·표·수식·필드·머리말/꼬리말·쪽 번호·구역으로
컴파일한다. v2는 그 문서를 감싸고 접근성 설명이 포함된 이미지, 닫힌 SVG→PNG fallback, HWPX 네이티브
사각형 글상자, 네이티브 도형과 도형 묶음을 더한다. v2 fallback policy는 타겟별로 명시하며 생략하면 native-only로 실패한다.

```sh
# 쓰지 않고 스키마·참조·표 span·자산·네이티브 지원 여부 확인
ahwp compose examples/document-spec-v1/basic.json -o /tmp/basic.hwpx --dry-run --report

# 검증된 파일을 원자적으로 게시
ahwp compose examples/document-spec-v1/comprehensive.yaml -o /tmp/report.hwpx --report
```

`--report`나 `--dry-run`을 주면 경고는 stdout의 JSON에 들어갑니다. 둘 다 없으면 `compose`가 경고를 stderr에
한 줄씩 출력합니다.

`template`은 문자열 보간이나 표현식 실행 없이 typed `value`/`if`/`each` AST만 허용한다. `reference_hwpx`는
기존 패키지의 지정 텍스트/필드만 외과적으로 채우며, 구조 재생성은 명시적 strict gate가 필요하다.

정본 스키마는 [`schemas/`](../../schemas/)에, 계약 문서는 [13-document-spec-v1](../design/13-document-spec-v1.ko.md),
[14-template-spec-v1](../design/14-template-spec-v1.ko.md), [15-document-spec-v2](../design/15-document-spec-v2.ko.md)에 있다.
예제는 [`examples/`](../../examples/).

### 본문 단 설정

구역을 같은 너비의 2단으로 시작하려면 `sections[].columns`에
`{"count": 2, "gap_mm": 8}`을 지정한다. 제목을 본문 전체 너비로 쓰려면
1단으로 시작하고 2단으로 배치할 첫 문단 앞에 다음 블록을 넣는다.

```json
{
  "type": "columns",
  "count": 2,
  "gap_mm": 8,
  "divider": {"style": "solid", "width_mm": 0.12, "color": "#247362"}
}
```

`count`는 1~4로 지정한다. 단 간격은 기본 0 mm이며, 본문을 놓을 공간이 남는
범위에서 최대 115 mm까지 지정할 수 있다. 파일은 길이를 1/7200인치 단위로 저장하므로, 단 너비가 4단위보다
좁아지는 간격도 거부하고 메시지에 넣을 수 있는 최대 간격을 알려 준다. 구분선이 필요 없으면 `divider`를
생략한다. 구분선을 넣을 때는 `solid`, HWP 표준 선 굵기(mm), `#RRGGBB` 색상을
모두 지정한다. 단 수가 바뀌는 구역의 미리보기에서는 구분선이 글이 있는 마지막 단의 끝에서 멈춘다.
처음부터 끝까지 단 설정이 하나인 구역에서는 본문 아래 끝까지 그린다.
단마다 너비를 따로 지정하는 `widths_mm`은 거부한다.
1단일 때는 구분선을 생략하고 간격은 0으로 둔다. `columns` 블록 뒤에는 본문 내용을 넣는다.

`{"type":"break","kind":"column"}`을 넣으면 다음 단에서 시작한다.
더 긴 단 아래에서 본문 전체 너비를 다시 쓰려면 `{"type":"columns","count":1}`을
넣는다. 표와 이미지, 차트의 너비는 현재 단 너비를 기준으로 검사하고, 표 셀 안의 이미지와 차트는
셀 여백을 뺀 셀 너비를 기준으로 검사한다.
본문이 2단 이상으로 흐르는 곳에서는 표의 열 너비를 파일에 저장되는 값으로도 더해 본다. 열마다 따로 반올림하므로
밀리미터로는 단 너비에 꼭 맞는 표가 몇 단위 넘쳐 거부될 수 있다. 예를 들어 5.4 mm 열 15개는 81 mm 단에 들어가지
않는다. 표의 열 하나를 조금 좁힌다. 표의 `outer_margin_mm` 왼쪽·오른쪽 값도 이 합계에 넣는다.
[소식지 예제](../../examples/document-spec-v1/newsletter.json)에서는 본문 너비
170 mm에서 단 간격 8 mm를 빼고 나누면 각 단이 81 mm다. 너비 78 mm인 수령 시간표는
오른쪽 단에 들어간다. 너비 168 mm인 달력은 1단으로 돌아온 뒤에 배치한다.

다단 본문에는 텍스트, 하이퍼링크, 필드와 한 문단을 단독으로 차지하는 인라인 표를 쓸 수 있다.
인라인 그림과 HWPX 차트는 단 너비에 맞춰 캡션과 바깥 여백 없이 별도 문단에 넣는다.
v2 시각 요소는 빈 문단에 배치한다. HWP에서 차트를 그림으로 넣으려면 v2 대체 정책을 지정한다.
떠 있는 개체와 수식은 별도의 1단 `sections[]` 항목에 둔다. 떠 있는 표는 표 셀 안에서도 거부하므로 `placement`를
`inline`으로 바꾼다. 단 배치를 막는 개체가 있으면 조합을 거부한다.
이 조건과 아래 조건은 한 곳이라도 2단 이상을 쓰는 `sections[]` 항목 전체에 적용한다.
`{"type":"break","kind":"section"}` 블록으로는 끝나지 않으므로, 1단이 필요한 내용은 새 `sections[]` 항목에 둔다.
이런 항목에서는 문단의 좌우 여백과 들여쓰기를 빼고도 단이나 표 셀에 글을 놓을 너비가 남아야 한다. 스타일에서 온
설정도 마찬가지이며, 메시지에 해당 설정을 표시한다.
한 곳이라도 2단 이상을 쓰는 구역에서는 `keep_with_next`와 `keep_lines`도 거부하며, 스타일에서
온 설정과 표 셀 안의 블록도 마찬가지다. 해당 블록에서 `false`로 끄거나 구역을 1단으로 둔다.
이런 구역에서는 `line_height_percent`가 100 이상이어야 하고, 표와 그림에 `caption`을 쓸 수 없다(#1004).
캡션 글은 해당 블록 위나 아래의 문단에 쓰거나 구역을 1단으로 둔다.
1단의 캡션은 한 줄 글이어야 하므로 `text`와 `caption_en`에 줄바꿈, 탭 등 U+0020 미만의 문자나
U+FFFE, U+FFFF가 있으면 거부한다.
본문 글에 탭 문자도 쓸 수 없다. 줄을 넘는 채움선이 다음 단을 가로지르기 때문이다(#1006). 항목을 맞춰
놓으려면 표를 쓰거나 구역을 1단으로 둔다. 이 조건은 모두 표 셀 안의 블록에도 적용한다.
이런 구역의 표 셀에는 표, 차트, 수식, 떠 있는 그림을 넣을 수 없고, 글이나 다른 개체와 한 문단을 나눠 쓰는 그림도 넣을 수
없다. 행 높이에 이 개체들이 반영되지 않아 다음 영역이 표 안에서 시작하기 때문이다(#1000). 개체를 셀 밖으로
옮기거나, 그림을 `inline`으로 배치해 문단을 따로 두거나, 구역을 1단으로 둔다.
모든 셀이 병합된(`row_span`이 2 이상인) 행이 있는 표에서는 셀 끝의 줄바꿈도 거부한다. 저장되는 표 줄이 실제 행보다
낮을 수 있기 때문이다(#1013). 줄바꿈을 지우거나 행마다 `row_span`이 1인 셀을 둔다.
이런 구역의 표 셀에서는 문단 첫 글자보다 큰 글자가 뒤에 오는 것도 거부한다(예: 10pt 뒤의 24pt). 저장되는 표 줄이 첫 글자
크기만 반영하기 때문이다(#987). 큰 글자를 문단 맨 앞에 두거나 별도 문단으로 나눈다.
`columns` 블록은 구역 본문에만 넣을 수 있다. 표 셀, 머리말, 꼬리말과 `edit`의 `insert_blocks` 작업에서는
거부한다.
`.hwp`에서는 목록 문단의 첫 줄을 나눌 때 기호 너비를 빼먹고(#1008), 붙어 있는 두 필드 다음 줄의 시작
위치가 앞당겨진다(#1009). 두 경우 모두 줄이 단 끝을 넘을 수 있으며, 1단에서도 오른쪽 여백을 넘는다.
빈 쪽에 들어가는 인라인 그림이나 차트는 남은 자리가 모자라면 다음 단이나 다음 쪽으로 옮긴다. 쪽 본문보다
큰 것은 글 한 줄처럼 놓는다. 남은 자리에 글 한 줄도 들어가지 않을 때만 옮기고 쪽 아래로 넘치며, 렌더
보고서에 `paragraph_line_content_overflow`로 나온다.
쪽 아래쪽에서 1단으로 돌아오면 위 간격이 있는 문단이 `.hwp`와 `.hwpx` 미리보기에서 서로 다른
쪽에 놓일 수 있다(#998).
한 곳이라도 2단 이상을 쓰는 구역에서는 단이나 쪽 끝에 있는 글과 표, 그림의 위치가 잘못되거나 `.hwp`와
`.hwpx` 미리보기에서 서로 다를 수 있다. 글이 쪽 아래로 넘칠 수 있다. 위 간격이 있는 높은 인라인 그림이나 줄바꿈으로 끝나는
문단의 다음 문단은 시작 높이가 잘못될 수 있다(#1000). 이런 쪽은 한글에서 확인한다.
`.hwp`에서 `ahwp`는 본문 문단의 글 줄을 모두 문단 첫 글자 크기로 저장한다. 더 큰 글자만 있는 줄도 같다.
그래서 저장된 줄과 `.hwp` 미리보기에서는 다음 영역과 구분선처럼 큰 글자 아래에 오는 내용이 너무 위에서
시작하며, 1단에서도 같다(#1014). 가장 큰 글자로 문단을 시작하거나 한 크기만 쓴다.
`.hwpx` 미리보기는 세 경우를 빼고 줄간격을 따른다. 줄간격이 160%보다 좁은 글과, 음영이나 테두리가 있거나
글 흐름에 개체를 둔 문단 사이는 160% 거리를 유지해 글이 가려지지 않게 한다. 글자에 준 음영과 테두리도
해당한다. 이런 글 아래에 더 작은 글이 오면 조금 낮은 곳에서 시작해 두 줄 사이를 `.hwp` 미리보기와 같게
하되, 줄간격 160%일 때보다 낮추지는 않는다. 줄간격이 100%보다 작으면 다음 문단이 `.hwp` 미리보기보다 높은 곳에서 시작할 수 있다. `.hwp`
미리보기는 앞줄 아래끝보다 위에서 줄을 시작하지 않으므로, 줄간격과 문단 사이 간격의 합이 줄 높이보다
작을 때 차이가 난다.
`columns` 블록 바로 뒤의 빈 문단은 두 미리보기 모두 자기 스타일이 정한 높이를 차지한다. 그 자리에 간격을
넣으려면 그 문단 `style`의 글자 크기를 정한다.
`.hwp`에서는 안쪽 여백을 뺀 너비가 약 5 mm보다 좁은 표 셀에서 글이 줄바꿈되면 다음 문단이 표 안에서
시작할 수 있다. 1단에서도 같다(#1013). 이런 셀은 더 넓게 만든다.
목록 문단이 인라인 그림으로 시작하면 미리보기에서 그림이 번호나 글머리표를 덮는다. 1단에서도
같다(#1015). 그림은 목록이 아닌 문단에 넣는다.
줄 기록이 일부만 남았거나 지원하지 않는 떠 있는 개체가 있으면 렌더러가 기존 대체 배치를
적용해 본문을 한 단으로 표시할 수 있다.
단을 직접 나누지 않고 단 수를 다시 바꾸면 한글은 앞 영역의 줄을 여러 단에 고르게 나눌 수 있다.
렌더러는 저장된 줄 위치를 따르지만 줄 기록이 없으면 앞 단부터 채우므로 쪽 수가 달라질 수 있다.

```sh
ahwp compose examples/document-spec-v1/newsletter.json -o /tmp/newsletter.hwpx --report
ahwp compose examples/document-spec-v1/newsletter.json -o /tmp/newsletter.hwp --report
```

### 네이티브 하이퍼링크

본문이나 표 셀 문단에 `hyperlink` 런을 넣으면 HWP와 HWPX 모두 편집 가능한
하이퍼링크 필드를 저장한다. 표시 문구에는 파란색 밑줄이 생긴다. 같은 문구라도
런마다 다른 주소를 지정할 수 있다. 일반 텍스트 런의 URL은 그대로 표시된다.

```json
{"type":"hyperlink","text":"안내서 열기","url":"https://example.org/guide"}
```

`text`와 `url`은 각각 유니코드 문자 1~4096자로 입력한다. 표시 문구는 한 줄로
쓰고 공백 이외의 문자를 포함해야 한다. 주소는 호스트가 있는 HTTPS 절대 주소여야
하며 사용자 정보와 공백을 넣을 수 없다. 두 값 모두 제어 문자를 허용하지 않는다.
합성 시 주소에 접속하지 않는다. [본문과 표 예제](../../examples/document-spec-v1/hyperlinks.json)를 참고한다.

### 글자 모양과 탭 정지점

[`typography.json`](../../examples/document-spec-v1/typography.json)은 아래 네 필드를 한 쪽에 모아
보여준다. 중간 런만 넓고 느슨해진 혼합 문자 제목, 첫 줄이 내어 쓴 채 줄바꿈되는 문단, 금액이 점선
지시선을 두른 오른쪽 탭에서 끝나고 시기 라벨이 150 mm 오른쪽 정지점에서 끝나는 예산 행 두 개,
소수점이 같은 정지점에 맞는 두 열 표다.

- `char_width_percent`(50~200)와 `letter_spacing_percent`(-50~50)는 글자 모양의 너비 비율과 자간을
  지정하고 스타일의 다른 필드는 그대로 둔다. 렌더러는 텍스트를 측정할 때 두 값을 반영하므로 좁힌
  글자는 한 줄에 더 많이 들어가고 줄바꿈과 쪽 나눔, 쪽 수가 저장된 값을 따라간다. 둘 다 지정하지
  않은 스타일은 기존 모양을 유지하고, 둘 다 없는 명세는 기존 바이트를 유지한다.
- `indent_first_line_mm`가 양수면 첫 줄만 들여 쓴다. 음수면 첫 줄은 문단 왼쪽 여백에서 시작하고
  둘째 줄부터 절댓값만큼 들여 쓴다. 예제의 `Reference`는 `-8`을 지정해 첫 줄은 본문 왼쪽 끝에서,
  다음 줄부터는 그보다 오른쪽으로 8 mm 떨어진 곳에서 시작한다.
- `tab_stops`는 최대 65535개 정지점을 받는다(네이티브 탭 정의가 항목 수를 16비트 필드에 담는다).
  각 정지점은 `position_mm`(0.01~1000, 문단 왼쪽 가장자리 또는 셀 안쪽 왼쪽 가장자리부터),
  `align`(`left`, `center`, `right`, `decimal`), `leader`(`none`,
  `dot`, `dash`, `solid`)로 이루어진다. 명세에 적은 순서와 관계없이 위치 순으로 저장하며, 소수점
  정지점은 뒤따르는 수의 첫 소수점을 맞춘다. `tab_stops`를 생략하면 상위 스타일의 탭 정의를
  공유하며, 상위 정의가 없으면 문서 기본값을 유지한다. 상속한 정지점을 지우려면 `[]`를 지정한다.
- 탭 문자는 텍스트 런 안에 `\t`로 쓴다. JSON에서는 `"인건비\t"`, YAML에서는 실제 탭 문자다. 네이티브
  탭 문자로 컴파일되어 다음 정지점으로 이동하고 그 사이에 leader를 그린다.
- 런이 `char_width_percent`와 `letter_spacing_percent`를 직접 지정할 수 있다. 런의 모양은 그 런에만
  스타일 값을 대신하고, 스타일과 같은 값을 런에 적으면 원래 모양으로 돌아간다.
- 범위를 벗어난 값은 종료 코드 1로 거부하며 JSON 경로를 밝힌다. 예를 들어
  `$.styles.Ledger.char_width_percent`다. 알 수 없는 정렬·leader 이름은 명세를 파싱할 때 거부한다.

두 형식은 같은 정지점을 저장한다. HWPX는 의미론적 탭 정의를 쓰고 HWP는 네이티브 TAB_DEF 레코드를
다시 직렬화하므로, `ahwp cat --format json`은 어느 파일에서든 같은 `header.tab_stops` 항목을
보고한다.

```sh
ahwp compose examples/document-spec-v1/typography.json -o typography.hwp
ahwp compose examples/document-spec-v1/typography.json -o typography.hwpx
ahwp cat typography.hwp --format json
```

### 문단과 표를 같은 쪽에 배치하기

[회신 공문](../../examples/document-spec-v1/official-reply.json)에서 본문은 다음 쪽까지 이어질 수 있다.
남은 공간이 좁으면 붙임 목록과 끝 표시, 발신 명의가 함께 다음 쪽으로 넘어간다.

- 제목에 `keep_with_next: true`를 지정하면 다음 문단이나 표의 시작 부분이 제목과 같은 쪽에 놓인다.
  한 문단의 모든 줄을 같은 쪽에 놓으려면 `keep_lines: true`를 쓴다. 두 속성 모두 문단 스타일과
  개별 문단에 지정할 수 있다. 상속한 값을 해제하려면 `false`를 명시한다. 쪽, 단, 구역 나누기를
  직접 넣으면 그 앞에서 묶음이 끝난다.
- 짧은 회신 표와 서명란을 묶으려면 표 자체에 `keep_with_next: true`를 지정한다.
  글자처럼 취급하는 표(`placement: inline`)가 속한 문단에 적용된다.
- [회의록](../../examples/document-spec-v1/minutes.json)의 제목은 표의 시작 부분과 같은 쪽에 놓인다.
  표는 `floating`이므로 다음 쪽까지 이어질 수 있다. 표의 `placement`가 v2의 문서 기본값
  `tables.placement`보다 우선한다. 둘 다 생략하면 `inline`을 쓴다.
- 새 쪽에도 묶음이 들어가지 않으면 `compose`가 `keep_group_too_tall`과 구역, 문단 위치를
  알려 준다. 묶음을 줄이거나 속성 하나를 해제한다. 글꼴 대체 경고가 나오면 `HWP_FONT_DIR`로
  문서 글꼴을 지정하고 다시 확인한다.

```sh
ahwp compose examples/document-spec-v1/official-reply.json -o reply.hwp
ahwp compose examples/document-spec-v1/minutes.json -o minutes.hwpx
ahwp render minutes.hwpx -o minutes.pdf --layout-json minutes-layout.json
ahwp render minutes.hwpx -o minutes.pdf --layout-json minutes-layout.json \
  --report minutes-report.json --receipt minutes-receipt.json
```

PDF와 레이아웃, 보고서를 함께 전달할 때는 `--receipt`를 더한다. 출력이 PDF여야 하고
`--layout-json`과 `--report`를 함께 지정해야 한다. 영수증에는 입력과 세 파일의 길이와 SHA-256,
선택한 쪽, DPI, 렌더러 버전이 들어간다. `font_coverage`는 문서 글꼴에 대한 보고서의 판정을 그대로
옮기고, `font_outcomes`는 보고서의 글꼴 기록을 결과별로 센다. `font_coverage`에서 빠질 수 있는
글자 단위 대체 글꼴도 여기에 들어간다. 글자 수가 아니라 기록 수이며, `font_resolution_complete`가
false이면 일부 기록만 센 값이다.

검증할 때는 각 파일의 해시를 계산해 영수증과 비교한다. 다른 렌더의 레이아웃이 섞이면 쪽수가
같아도 내용이 다르면 값이 어긋난다. 같은 쪽을 DPI만 바꿔 렌더하면 레이아웃 파일이 똑같으므로 그
레이아웃은 영수증과 맞는다.

영수증 경로는 비어 있어야 한다. 예전 영수증이든 다른 파일이든, 빈 파일이나 폴더, 링크라도 있으면
문서를 읽기 전에 거부하고 아무 파일도 바꾸지 않는다. 다시 렌더하려면 영수증에 새 이름을 주거나 예전
영수증을 직접 지운다. PDF와 레이아웃, 보고서는 다른 렌더와 마찬가지로 덮어쓴다. 예전 영수증은
파일의 바이트가 바뀐 때에만 맞지 않게 된다. 같은 바이트를 다시 쓴 실행은 예전 영수증과도 맞으므로
두 실행을 구별할 수 없다.

영수증은 맨 마지막에 쓰며, 다 쓴 뒤에야 지정한 경로에 나타난다. 실패한 실행은 그 경로에 영수증을
남기지 않는다. 실행마다 출력 경로를 따로 쓰고, 파일을
사용하는 시점에 검증한다. 다른 프로세스가 나중에 파일을 바꾸는 것까지 영수증이 막지는 못한다.
영수증은 어떤 파일이 한 묶음인지 알려 줄 뿐, PDF가 한글 화면과 얼마나 같은지는 보증하지 않는다.
형식은
[`render-receipt-v1.schema.json`](../../schemas/render-receipt-v1.schema.json)에 있다.

### 표 서식 지정하기

[구매 요청서 예제](../../examples/document-spec-v1/table-formatting.yaml)는 직접 편집할 수 있는 표 세 개로
구성한다. 빈 결재 칸에는 나중에 내용을 입력할 수 있다. 단가·금액·합계는 호출자가 계산해 문자열로
전달한다. 금액을 오른쪽에 맞추려면 문단 스타일에 `align: right`를 지정한다.

- 표와 행에는 `cell_defaults`를 지정한다. 같은 속성은 셀, 행, 표 순으로 우선한다.
  `fill`에 `"#RRGGBB"`를 지정하고 상속한 배경색을 지울 때는 `none`을 쓴다.
  `vertical_align`은 `top`, `middle`, `bottom` 중 하나다.
- 셀 안쪽 여백은 `padding_mm`, 표 바깥쪽 여백은 `outer_margin_mm`이다. 값 하나 또는 왼쪽, 오른쪽,
  위, 아래 순의 값 네 개를 쓴다. 병합한 셀은 해당 열의 너비를 더한 뒤 좌우 여백을 뺀 공간에 내용을
  배치한다. 표의 `align`은 `left`, `center`, `right` 중 하나로 파일에 저장한다. 현재 미리보기는
  글자처럼 취급하는 표를 본문 왼쪽에 표시한다(#890). 표에 지정한 여백을 행이나 셀에서
  `padding_mm: 0`으로 지울 수 있다. 여백은 지정한 그대로 파일에 기록되므로 `padding_mm`을
  생략하면 한글 기본 여백(왼쪽·오른쪽 1.80 mm, 위·아래 0.50 mm)을 저장하고, 네 값을 모두 0으로
  지정하면 미리보기와 JSON에서도 0으로 남는다(#893). 쓸 수 있는 너비가 남지 않으면 열을 넓히거나
  여백을 줄인다.
- `borders`의 `left`, `right`, `top`, `bottom`을 각각 지정한다. 각 변의 `style`은 `solid`, `dashed`,
  `dotted`, `double`, `none`(선 지우기) 중 하나다. 선은 기본적으로 검은색 0.12 mm다.
  `width_mm`은 [스키마](../../schemas/document-spec-v1.schema.json)에 있는 한글 선 굵기 중에서 고른다.
  공유 경계는 셀, 행, 표 순으로 우선하고 같은 우선순위에서는 행 순서상 먼저 나온 셀을 따른다.
  병합 셀의 긴 변과 맞닿은 짧은 변에는 모두 같은 선을 적용한다.
- 행의 최소 높이는 `height_mm`로 지정한다. 처음부터 연속된 머리행에는 `header: true`를 쓴다. 모든
  셀이 병합된 행에는 자체 최소 높이가 없다. 이 행의 `height_mm`는 병합 셀의 높이에 더해지므로, 이웃
  행이 글 때문에 높아지면 그만큼 줄어들 수 있다. 최소 높이를 지키려면 그 행에 `row_span`이 1인 셀을
  둔다.
  머리행과 본문을 가로질러 셀을 합치지 않는다. 각 행에서 시작하는 셀이 하나 이상 있어야 한다.
  긴 표에는 `placement: floating`을 지정한다. 다음 쪽에도 지정한
  머리행이 나타나고 행과 행 사이에서 쪽이 나뉜다. 글자처럼 취급하는 표는 한 덩어리로 유지된다.

두 형식으로 직접 합성할 수 있다. 재사용할 HWPX 빈 양식은 먼저 자리표시자를 조회한 뒤
[예제 데이터](../../examples/document-spec-v1/table-values.json)로 채운다.

```sh
ahwp compose examples/document-spec-v1/table-formatting.yaml -o purchase.hwp
ahwp compose examples/document-spec-v1/table-formatting.yaml -o purchase.hwpx
ahwp compose examples/document-spec-v1/table-spans.json -o spans.hwpx
ahwp compose examples/document-spec-v1/table-blank.yaml -o blank.hwpx
ahwp slots blank.hwpx --json
ahwp fill blank.hwpx --data examples/document-spec-v1/table-values.json -o filled.hwpx
ahwp validate filled.hwpx
ahwp lint --strict filled.hwpx
ahwp cat filled.hwpx --format json
ahwp render filled.hwpx -o filled.png
```

### 표 셀에 그림 넣기

설명이 있는 그림을 표 셀에 넣으려면 [2.1 시각 객체](../../examples/document-spec-v2/cell-images.json)의
위치를 `cell`로 지정합니다. 표에 `id`를 붙이고 그림이 들어갈 자리에 빈 문단을 두세요.

```json
{
  "id": "photo-before", "alt": "공사 전 출입구",
  "location": {"section": 0, "cell": {"table": "photos", "row": 0, "column": 0, "paragraph": 0}},
  "width_mm": 40, "height_mm": 30,
  "content": {"type": "image", "path": "before.png"}
}
```

행, 열, 문단 번호는 0부터 셉니다. 병합된 셀은 왼쪽 위 모서리의 번호를 씁니다. 캡션은 같은 셀의 다음 문단에
두면 편집할 수 있는 글자로 남습니다. 그림 너비는 셀이 차지하는 열 너비에서 왼쪽과 오른쪽 안 여백을 뺀 값을
넘을 수 없습니다. 더 넓은 그림은 줄이지 않고 거부합니다. 그림 파일은 그대로 포함되고, 설명은 `.hwpx`와
`.hwp`에 모두 저장됩니다.

### 표지 그림과 떠 있는 그림 넣기

[2.1 시각 객체](../../examples/document-spec-v2/cover.json)는 줄 안에 놓는 대신 지정한 자리에 띄울 수
있습니다. 표지 제목 뒤에 용지 전체 크기의 그림을 까는 예입니다.

```json
{
  "id": "background", "alt": "표지 사진",
  "location": {"section": 0, "paragraph": 1},
  "width_mm": 210, "height_mm": 297,
  "placement": {
    "mode": "floating", "anchor": "paper", "wrap": "behind_text",
    "horizontal": {"offset_mm": 0}, "vertical": {"offset_mm": 0}
  },
  "content": {"type": "image", "path": "cover.png"}
}
```

`paper`와 `page`는 `behind_text`나 `in_front_of_text`와, `paragraph`는 `square`나 `top_and_bottom`과 함께
씁니다. 방향마다 `offset_mm`이나 `align` 중 하나를 지정하세요. 용지나 단을 벗어나는 상자, 그리고 본문의 같은
문단에서 양쪽 모두 `allow_overlap`을 켜지 않은 채 겹치는 상자는 거부합니다. `wrap`이 같은 상자끼리 겹치면
`z_order`가 큰 쪽이 위에 놓이고, `in_front_of_text`는 항상 `behind_text`보다 위에 놓입니다. 용지나 쪽 기준
본문 그림의 문단에는 표나 글자처럼 놓인 개체를 함께 둘 수 없습니다. 쪽 위쪽의 짧은 문단을 고르세요. 문단이 다음 쪽에 걸치거나 통째로
넘어가면 `ahwp render`가 그림을 본문 안에 그립니다. 떠 있는
도형은 배경이 흰 그림으로만 저장하므로 정책을 `prefer_native`나 `force_visual_fallback`으로 지정하세요. 글상자는 띄울 수
없으니 글자를 넣은 사각형 도형을 쓰세요. 자세한 규칙은 [DocumentSpec v2 문서](../design/15-document-spec-v2.ko.md#21-떠-있는-시각-객체)에
있습니다.

가장자리의 색인표처럼 한 장의 모든 쪽에 반복할 그림은 그 장의 머리말에 넣습니다. 장마다 구역을 나누고
머리말을 만든 다음 `location`으로 머리말을 가리키세요.

```json
"location": {"section": 1, "header": {"paragraph": 0}}
```

기준은 `paper`나 `page`, 배치 방식은 `behind_text`를 씁니다. 위치는 그대로 용지나 본문에서 잽니다. 표지는
머리말이 없는 별도 구역으로 두면 색인표, 머리말, 쪽 번호가 나오지 않습니다. 표지와 두 장으로 된 예제는
[chapter-tabs.json](../../examples/document-spec-v2/chapter-tabs.json)에 있습니다.

## 공문서 작성하기

한국 공문서는 표기법과 배치가 정해져 있다. 이 계층은 프롬프트에 맡기지 않고 바이너리에 내장했다.

**프로파일**(`--preset`)은 문서 종류별 여백, 번호 매기기, 문단 모양을 지정한다. `official`(기안문·
공문서), `report`(보고서), `plan`(사업계획서), `notice`(공고문), `minutes`(회의록),
`press`(보도자료) 여섯 가지가 있다. `기안문`, `보고서`, `공고` 같은 한국어 별칭도 같은 여섯 가지로
정규화된다. 중첩 목록은 법정 8단계 항목 부호로 렌더된다.

**템플릿**(`--template`)은 여기서 한 걸음 더 나아간다. 각 템플릿은 자체 프로파일과 함께 네이티브
두문·결문 표를 가져오며, 그 표는 `{{슬롯}}`으로 미리 채워져 있다.

| 슬러그 | 한국어 별칭 | 비고 |
|---|---|---|
| `gian-internal` | 기안문-내부결재 | 내부 결재용 |
| `gian-external` | 기안문-대외시행 | 대외 시행용 |
| `gongmun-basic` | 공문서-기본 | 다수 수신 형식(`{{수신자}}`) |
| `report` | 보고서 | |
| `plan` | 사업계획서 | |
| `minutes` | 회의록 | |
| `notice` | 공고문 | |
| `press` | 보도자료 | |

**문서 틀** 플래그는 그 두문·결문 항목을 직접 채운다. `--doc-head 기관명=…`,
`--doc-foot 발신명의=…`, `--notice-head`, `--notice-foot`, `--press-head`가 여기에 해당한다.
v0.10.0부터 `--preset`과 문서 틀 플래그는 거부되지 않고 템플릿 자체 기본값을 **덮어쓴다**.

**채우기** 생성된 문서 자체가 템플릿이다. `ahwp slots`는 아직 채우지 않은 항목을 나열하고,
`ahwp fill`은 `{{name}}`을 치환하면서 hwpx 패키지의 나머지 부분을 바이트 단위로 보존한다. 두 명령은
슬롯을 같은 방식으로 읽는다. 이름은 중괄호·제어문자를 뺀 임의 텍스트이고(`{{성 명}}`,
`{{사업명(국문)}}`), 중괄호 안 공백(`{{ name }}`)과 요청한 이름의 앞뒤 공백은 제거한다. 값은 한 번에
그대로 삽입하므로, 슬롯처럼 생긴 값이 다시 채워지지 않는다. 일치하지 않는 슬롯이 있으면 오류로
처리하며, `--allow-partial`을 주지 않는 한 아무것도 쓰지 않는다. `--allow-partial`이면 하나도
일치하지 않아도 입력을 그대로 게시하고 건수 0을 보고한다.

**양식 필드** 한국 공문서 양식에는 슬롯이 거의 없다. `ahwp slots --forms`는 레이블 셀(성명, 연락처
등), 본문의 `라벨: 값`, 슬롯을 키·레이블·출처·신뢰도·등장 횟수와 함께 나열한다. `ahwp fill --forms`는
같은 `--data`/`--set` 값으로 이들을 한 번에 채운다. 레이블 셀 옆이나 아래 칸, 본문 라벨 뒤 텍스트,
`학년(  )반` 빈칸, `□동의` 확인란, `(비고:   )` 빈칸이 대상이다. 비어 있지 않은 값 칸과 `라벨:` 뒤
본문 텍스트(쉼표, 세미콜론, 다음 `라벨:`, 줄 끝까지. `(한문:   )`처럼 라벨을 감싼 괄호와 `(서명/인)`
같은 괄호 메모는 남김)는 kordoc처럼 덮어쓰며, 덮어쓸 때마다 보고서에
경고를 남긴다. 누름틀·그림·표가 든 칸은 쓰지 않고, 값은 적힌 그대로 넣는다. 키는 공백·쌍점·괄호를 무시하고 비교하며,
`--json`에 `unmatched` 키가 추가된다. 규칙은 [kordoc](https://github.com/chrisryugj/kordoc)(MIT)에서
이식했다. 이 경로는 IR을 거치며 `.hwpx`만 쓴다. 바뀐 구역만 `ahwp edit`와 같은 방식으로 다시 쓰고,
나머지 구역과 패키지 엔트리는 바이트 단위로 복사한다.

**린트** `ahwp lint`는 `.md`, `.hwp`, `.hwpx` 파일에(또는 `-`로 표준 입력의 markdown에) 10개 규칙을
적용한다. 표기법 규칙 7개(날짜 `2026. 8. 20.`, 시각, 금액, `붙임:`의 쌍점과 번호, 마무리 `끝.`,
문장부호), 장식 기호(`■ ▶ ▲ ◆ ● ※`. 공문서에서는 `□ ○`나 중첩 목록으로 써야 한다)를 잡는 규칙
1개, 그리고 법정 항목 부호와 로마자 제목을 검사하는 구조 규칙 2개로 이루어진다. 오류 등급은 구조
규칙 2개뿐이고 표기법 지적은 모두 경고다. 이 명령은 권고 성격이라 `--strict`를 주지 않으면 항상 0으로
종료한다.

**학술지 프로필 검사** `--venue <profile.json>`은 `venue-profile-v1` 규칙을 검사한다: 국문 초록 길이,
영문 초록 단어 수, 필수 언어 키워드 수, 필수 블록, 캡션 언어, 익명 심사, 참고문헌 형식이며, 빌드한 문서에서는
쪽수 제한과 캡션 위치도 검사한다. 입력은 YAML front matter가 있는 Markdown이거나 `ahwp paper build`로 만든
`.hwp`/`.hwpx`다. 빌드한 문서에는 빌드에 쓴 논문 맵을 `--map <paper-map.json>`으로 함께 지정한다.
맵 역할의 스타일 ID나 이름이 문서와 일치하지 않으면 해당 역할과 복구 방법을 오류로 알리고 검사를
중단한다. 이 맵 불일치는 익명 심사 신원 지적과 별도로 보고한다.
`--variant review|final`은 변형별 필수 블록을 선택한다(기본값 `review`). 익명 심사 검사는 `review` 변형에서만
필수로 지정하고 실행할 수 있다. 리뷰 결과물에서는 저자, 감사의 글, ORCID, 약력 블록을 제거하므로 이 블록은
`final` 변형에서만 필수로 지정할 수 있다. 익명 심사 검사는 Markdown 변환 결과의 텍스트를 검사하므로 인라인 서식과
일반 줄바꿈 및 강제 줄바꿈을 반영하고 주석이나 참조되지 않은 링크 정의는 무시한다.
초록의 글자 수 제한은 Markdown과 빌드 문서 모두 앞뒤 공백을 무시하고, 내부 공백은 글자 수에 포함한다.
키워드 수는
선택한 변형에서 필수인 `keywords` 또는 `keywords_en` 목록을 센다. 두 목록이 모두 필수면 각각 프로필
범위를 충족해야 한다. 키워드 값은 하나로 합친 뒤 쉼표, 세미콜론, 가운데점, 세로줄, 줄바꿈으로 나누므로
Markdown과 빌드 문서에서 같은 방식으로 센다. 필수 `references` 블록은 Markdown `References` 또는 `참고문헌` 제목 아래에
실제로 출력되는 문단이나 목록 텍스트가 있는지 확인한다. 제목 끝에 `{#sec:...}` 라벨이 있어도 인식하며, 표의
네이티브 캡션 지시문은 참고문헌 항목으로 세지 않는다. `paper/reference-format`은 그 제목 아래의 문단을
항목 하나로 읽으며, `paper build`가 그렇게 출력하므로 목록 항목의 문단도 각각 항목 하나로 센다(setext 제목과
줄바꿈으로 이어진 항목은 제목 하나, 항목 하나로 읽는다).
`doi_required`이면 모든 항목에 DOI가 있어야 한다(맨 `10.x/y`도 인정하고 `DOI: unavailable`은 인정하지 않는다).
`korean_requires_english`이면 한글이 든 항목에 라틴 문자 단어가 연속으로 둘 이상 있어야 하며, 그중 적어도 하나는
두 글자 이상이어야 한다. `A Study`, `Hong, G. D.`처럼 긴 단어 옆의 단일 글자나 이니셜은 인정하지만 `A, B`처럼
한 글자만 있는 조합은 인정하지 않는다.
`style`이 `numeric`이면 모든 항목에 `[1]`, `1.` 또는 번호 목록 번호가 있어야 하고, `author_year`이면 번호가
없고 연도가 있어야 하며, `any`는 두 방식을 섞은 목록을 거부한다(`style`을 생략하면 방식은 검사하지 않는다). `max_count`는 항목 수 상한이다.
영어 캡션 프로필은 라벨이 있는 캡션에 `caption_en="..."`이 있으면 그 값을 사용한다. 빈 캡션은 언어 검사에
통과하지 못하며, 각주 정의 안의 캡션은 검사하지 않는다.

Markdown과 빌드 문서는 참고문헌에 같은 문단 순회를 사용한다. `References`/`참고문헌` 제목 아래에서 실제로
출력된 비어 있지 않은 각 문단을 항목 하나로 센다. 중첩 목록 문단과 펜스 코드 블록 문단도 포함하며, 한 문단 안의
일반 줄바꿈과 강제 줄바꿈은 공백처럼 합친다. 빌드한 문서에서는 `paper build`가 역할을 정하는 방식대로 맵에서
역할을 읽는다: 문단 스타일이 역할의 스타일이면 그 역할이다. 작성한 References 제목 아래의 Body/BodyFirst 문단과
ReferenceHeading 역할 뒤의 연속된 맵 범위에 있는 Reference 역할 문단을 모두 검사한다. Reference 스타일이 아닌
문단은 비어 있어도 범위를 닫으며, Reference 스타일을 유지한 빈 문단은 범위 안에 있지만 항목으로 세지 않는다.
범위 밖의 같은 스타일 문단은 항목이 아니다. References 아래 Markdown H5/H6 텍스트 제목은 `paper build`에서 본문 텍스트로
출력되므로 원고와 빌드한 문서 모두에서 항목으로 센다. 원고 검사는 이런 제목마다 `paper build`와 같은 경고도 출력한다. #826 이후 만든 빌드는 `--bib`를 생략하고 맵에서 안전하게 범위를 찾을 수 있으면 양식의
예시 참고문헌 목록을 제거한다. 안전한 범위를 찾지 못하면 목록을 유지하고 경고한다. 이전 빌드 문서에는 예시 항목이
남아 있을 수 있으며, 작성한 참고문헌과 함께 검사한다. 캡션은 표와 그림의 네이티브 캡션이다. `paper/caption-placement`는 맵의
`caption_placement`에 따라 `paper build`가 쓴 위치를 프로필과 비교하고, `paper/caption-language`는
`next_line`과 `same_line_brackets` 배치 모두에서 Markdown 규칙과 같이 영문 캡션만 판정한다.
`same_line_brackets` 배치에서는 `paper build`가 문서 옆에 `<문서>.captions.json`을 쓴다.
린트는 그림과 표의 종류와 번호를 포함한 첫 캡션 문단이 일치하는 기록을 찾는다. 영문 캡션이
없다고 기록된 경우 원문 끝의 대괄호도 본문으로 판정한다. 기록을 읽을 수 없거나 일치하는
항목이 없거나 서로 모순되면 끝의 짝이 맞는 `[...]`를 영문으로 추정한다. 이때
`caption_language` 규칙이 있으면 stderr에 추정한 개수를 한 번 알린다. 복사본은
`--map`과 함께 `--captions paper.hwp.captions.json`으로 원래 기록을 지정한다.
`paper/page-limit`는 조판 단계의 쪽수를 추정값으로 보고하며 `--strict`를 실패시키지 않는 경고다. 쪽수는
한글에서 확인한다. `paper/blind-review`는 저장된 미리보기 이미지를 보지 않고 `paper anonymize` 검사(문서 정보,
이력, 식별 역할 문단)를 실행하므로 바뀌지 않은 한글 미리보기만으로는 지적하지 않고 `paper anonymize -o` 결과는
통과한다. 양식에서 물려받은 마지막 저장자 같은 문서 정보는 지적한다. 빌드한 문서에는 저자 이름 목록이 없어
본문에 적힌 저자 이름은 검사하지 않으며, 경고 `paper/blind-review-names-unchecked`가 이를 알린다. 이름은
`paper anonymize --map <맵> --from <원고.md>`로 검사한다. Markdown 린트는 이 이름도 검사한다. 나머지 논문 규칙 위반은 오류 등급이며
`--strict`는 오류가 있을 때 1로 종료한다.
세 가지 예제 프로필에는 출처 URL과 확인 날짜가 들어 있으며, 현재 학술지 규정을 보증하는 자료는 아니다.

```sh
ahwp lint paper.md --venue examples/venue-profiles/profile-a.json --strict
ahwp lint paper.md --venue examples/venue-profiles/profile-c.json --variant review --strict
ahwp lint review.hwp --venue examples/venue-profiles/profile-a.json --map paper-map.json --strict
```

**표 서식** `ahwp edit --style-tables <preset>`은 해당 프로파일의 표 모양을 적용한다. 단일 열 표는
건너뛰며, 두 번 적용해도 바이트가 동일한 결과가 나온다.

**표 배치와 쪽 나눔.** `--table-placement` 없이 Markdown, HTML 또는 `edit --add-table`로 만든 표는 형식마다
다르게 쓴다. `.hwp`에서는 글자처럼 취급하지 않는 표로 써서 쪽 경계에서 행 사이나 높은 행의 셀 안에서 나뉘므로 긴 표가 다음 쪽으로
이어진다. `.hwpx`에서는 글자처럼 취급하는 표로 써서 나뉘지 않는다. `.hwpx`에서 나뉘는 표가 필요하면
`--table-placement floating`을 지정한다. 제목 줄 반복 속성은 켜 두지만 첫 행을 제목 셀로 표시하지 않으므로 두 형식
모두 다음 쪽에서 반복되지 않는다.

## 보고서 블록: 목차와 절 띠

둘 다 선택 기능이며 지정하지 않으면 출력이 바뀌지 않는다. `ahwp new`의 markdown 입력과
DocumentSpec v2(`report_blocks`)에 적용된다.

```bash
ahwp new --from report.md -o report.hwpx --preset report --toc --section-strips --font-dir ./fonts
```

- `--section-strips`는 `### N. 제목` 제목을 1x3 절 띠 표(음영 번호 칸, 여백 칸, 아래 테두리 제목
  칸)로 바꾼다. `cat --format markdown`에서는 같은 제목으로 읽힌다.
- `--toc`는 `##`·`###` 제목(스타일 `개요 2`·`개요 3`, `#` 제목은 제외)을 나열한 앞쪽 목차를
  넣고, 본문 쪽 번호는 그 다음 쪽에서 1부터 다시 시작한다. 쪽 번호는 기록된 파일을 레이아웃 계산해 얻으며, 값이 바뀌지 않을 때까지 반복한다.
  쪽 나눔은 글꼴에 따라 달라지므로 `--font-dir` 또는 `HWP_FONT_DIR`로 문서 글꼴을 지정한다.
  지정하지 않으면 대체 글꼴 경고가 나오고 한글과 쪽 나눔이 다를 수 있다.
- DocumentSpec v2에서는 `"report_blocks": {"toc": true, "section_strips": true}`. 제목은 스타일
  이름이 `개요 2` 또는 `개요 3`인 문단이다. 목차는 아직 다단 구역과 함께 쓸 수 없어
  조합을 거부한다. `toc`를 끄거나 모든 구역을 1단으로 둔다. 띠 너비는 150mm이고, 본문 폭이 그보다 좁은
  쪽에서는 본문 폭에, 다단 구역에서는 단 너비에 맞춘다. 본문이나 단이 띠를 담지 못할 만큼 좁으면 거부한다. 다단 구역에서는 줄바꿈 없는 공백이 있는 제목도, 처음부터 마지막 줄바꿈 없는 공백 뒤 글자까지 한 줄에 들어가지 않으면 거부한다. 이때 글자 폭은 모두 글자 높이와 같게 세므로 간신히 들어가는 제목도 거부될 수 있다. 실행하는 컴퓨터의 글꼴로 잰 제목 한 줄이 칸보다 넓을 때도 거부한다. `toc`를 켜면 쪽과 관계없이 150mm로 둔다.
- 표지 뒤의 목차(DocumentSpec 2.1): `toc` 대신 본문의 첫 구역과 마지막 구역 id를 적는다. 예:
  `"report_blocks": {"body_toc": {"first_section": "chapter-1", "last_section": "chapter-2"}}`.
  목차는 `first_section` 앞 구역의 끝에서 새 쪽으로 시작하고, 본문 구역의 제목만 문서 순서대로
  나열한다. 앞 구역이 단 나누기로 끝나면 그것을 쪽 나누기로 바꾸므로 목차 앞에 빈 쪽이 생기지 않는다.
  본문 첫 쪽이 1쪽이며(구역이 쪽 나누기로 시작해 첫 쪽이 비어 있어도 같다) 번호는 `last_section`까지 이어진다. `toc`, 다단 구역, 본문 앞 구역의
  `page_number`, 본문 안에서 1이 아닌 `page_number.start`와는 함께 쓸 수 없다. 문서에 있는 id를
  순서대로 지정하고 본문에 제목을 하나 이상 넣는다. 제목에 수식 같은 개체만 있으면 같은 문단에
  제목 글자를 추가한다. `--dry-run`에서도 제목 글자가 필요한 문단의 경로를 알려 준다.
  파일을 쓸 때는 목차 제목과 표가 한 쪽에 들어가는지, 각 항목의 제목이 쪽 번호 칸과의 경계선을
  넘는지도 확인한다. 경계선을 넘으면 제목을 줄이거나 묶음 빈칸을 보통 빈칸으로 바꾸거나 본문 앞
  구역의 본문 폭을 넓힌다.
- 제한: 목차 표는 한 쪽의 본문 영역(아래 여백과 꼬리말 여백 위)에 들어가야 한다(글자처럼 취급하는 표는
  쪽을 넘겨 나뉘지 않는다). 더 길면 해결 방법과 함께 거부한다. `body_toc`에서는 목차 제목도 같은 쪽에
  들어가야 하고, 쪽 너비가 두 열을 담을 만큼 넓어야 한다. `toc`는 첫 구역의 쪽을 쓰고 그 구역의 제목만 목록에
  넣는다. `body_toc`는 본문 앞 구역의 쪽을 쓴다. DocumentSpec의 `page_number.start`를 1이 아닌 값으로
  주면 목차의 1부터 다시 시작과 충돌하므로 `toc`와 함께 쓸 때는 지정하지 않는다.
  `new --toc`는 같은 글꼴 경로를 줄 배치 캐시 합성에 사용한다. HWPX 출력은 여러 줄로 나뉜
  일반 본문 문단의 줄바꿈을 캐시에 저장한다. `cat --format markdown`은 `개요 3` 문단 아래 같은 모양의
  1x3 표를 `--section-strips`로 만든 것이 아니어도 `### N. 제목`으로 읽는다.
- 목차 쪽 번호는 ahwp 레이아웃 계산 결과를 사용한다. 목차 16항목 보고서 표본에서 현재 HWP와
  HWPX는 모두 한글에서 목차를 포함해 20쪽이며, 목차 16항목이 실제 제목 쪽과 일치했다.
  다른 문서는 쪽 나눔이 달라질 수 있으므로 배포 전에 한글에서 목차를 확인한다.
  [T4 비교](../design/07-hangul-compat-rules.ko.md)

## 한글 줄나눔

Markdown 출력은 HWPX `KEEP_WORD`(HWP5 문단 모양 비트 7 켜짐)를 사용한다.
이 설정은 한글 단어 안에서 줄을 나눌 수 있다. `BREAK_WORD`(비트 7 꺼짐)
스타일에서는 새로 줄을 배치하는 본문의 순수 한글 음절 단어가 남은 폭에
들어가지 않으면 다음 줄로 옮긴다. 구두점·숫자·다른 문자가 섞인 단어와
셀·캡션·글상자는 글자 단위로 나눈다. 빈 줄보다 긴 단어는 단어 안에서
나눈다. 사용 가능한 줄 캐시의 기존 줄바꿈은 유지한다.

## Markdown으로 논문 만들기

`ahwp paper build`는 YAML front matter가 있는 원고와 검토된 `paper-map-v1` 파일을 읽는다.
지원하는 Markdown 부분 문법은 그림, 표, 수식과 라벨이 붙은 제목에 빌드 시점 번호를 부여한 뒤
`@fig:`, `@tbl:`, `@eq:`, `@sec:` 참조를 표시할 번호 텍스트로 바꾼다.
섹션 참조는 paper template의 제목 번호 형식을 따르며, 제목에 번호가 없으면 제목 텍스트를 쓴다.
제목은 1~4단계(`#`~`####`)가 Heading1~Heading4 역할에 대응한다. 5단계나 6단계 제목은 본문 텍스트로 쓰며,
제목 텍스트와 단계를 밝힌 경고를 출력한다.

```sh
ahwp paper build --template journal.hwp --map paper-map.json --from manuscript.md -o paper.hwp
```

`-o`의 확장자(대소문자 무관)가 작성 형식을 정한다. `.hwp`는 HWP 5.0을, `.hwpx`는
`ahwp convert --to hwpx`와 같은 작성기로 HWPX를 쓰며 양식은 HWP와 HWPX 모두 쓸 수 있다. 다른 확장자나
확장자가 없으면 아무것도 쓰기 전에 거부한다. 구조 검증과 쪽수는 두 형식에 모두 적용된다.
대체 글꼴 경고는 `.hwp`에서만 나온다: HWP 작성기가 계산하는 줄 배치에서 나오는데 HWPX 작성기는 줄 배치를 하지 않는다.
HWPX 양식의 미리보기 그림(`Preview/PrvImage.*`와 그 매니페스트 항목)은 원고가 아니라 양식을 보여 주므로 결과물에 넣지 않는다.
`.hwp`는 보존 손실이 있으면 거부한다. `.hwpx`는 HWP 5.0에서 HWPX로 저장할 때의 `ahwp edit` 규칙을 따른다:
HWPX 작성기 자신이 보고한 손실은 거부하고, 나머지는 경고로 출력한 뒤 파일을 쓴다. 거부할 때는 다음 단계를 알려 준다:
한글에서 양식의 해당 개체를 제거해 저장한 뒤 `ahwp paper inspect`를 다시 실행하고 다시 빌드하거나, HWP 양식이면
`-o <이름>.hwp`로 빌드한다. 한글로 저장한 양식에서는
HWPX가 시각을 초 단위로 저장하므로 거의 항상 `metadata_value_removed` 경고가 나온다.

`--bib references.bib`(또는 CSL-JSON `.json` 파일)을 지정하면 `[@key]`, `[@a; @b]`, 서술형
`@key` 같은 Pandoc 인용을 확인한다. 인용 번호는 처음 등장한 순서로 정하고, `reference_heading`
스타일 아래의 맵 참고문헌 예시를 생성된 목록으로 바꾼다. 맵에는 서로 다른
`reference_heading` 및 `reference` 역할이 있어야 한다. 인용되지 않은 항목은 경고와 함께 제외하며,
정의되지 않은 키가 있으면 원고 줄 번호를 표시하고 빌드를 중단한다.

`--root <dir>`는 로컬 이미지 참조를 기존 디렉터리 안으로 제한하며, 여러 디렉터리를 허용하려면 반복해서
지정한다. Markdown 이미지와 HTML `<img>`, `<x:img>` 참조를 검사한다. 모든 루트 밖의 참조는 빌드를
중단하고 출력 파일을 쓰지 않는다. 루트 안의 심링크가 바깥 파일을 가리키는 경우도 거부한다. 오류에는
이미지 참조와 가능한 경우 원본 줄 번호, 이미지를 루트 아래로 옮기거나 해당 디렉터리를 `--root`에
추가하라는 안내가 나온다. 이 옵션은 이미지 경로에만 적용하며 template, map, manuscript 경로는 호출자가
선택한다. `--root`가 없으면 기존 이미지 로딩 동작을 유지한다. `--report`와 함께 루트를 지정하면 정규화된
경로가 선택 항목인 `image_roots`에 기록된다. 각주 안 이미지도 검사해 임베드하며, 상대 경로는 본문 이미지처럼
원고 디렉터리를 기준으로 해석한다.

```markdown
# Method {#sec:method}

See @sec:method, @fig:architecture and @eq:energy.

![Architecture](architecture.png){#fig:architecture caption_en="Architecture"}

$$E = mc^2$$ {#eq:energy}

| Item | Value |
| --- | --- |
| A | 1 |

Table: Results {#tbl:results caption_en="Results"}
```

양식에서 단 너비를 읽을 수 있으면 본문 그림을 그 너비에 맞춘다. 표 자체의 너비가 단보다 넓으면(Markdown 표는 기본 본문 너비 42520 HWPUNIT로 만들고, 글자에 따라 더 넓어지기도 한다)
열 너비 비율대로 단 너비에 정확히 맞게 줄인다: 각 행의 너비 합은 단 너비와 같고, 병합한 셀은 걸친 열 너비의 합을 유지하며, 중첩 표는 들어 있는 셀의 안쪽(셀 너비에서
왼쪽·오른쪽 셀 여백을 뺀 너비)에 맞추고, 셀 안의 그림은 새 셀 너비를 따른다. 줄인 표는 왼쪽·오른쪽 바깥 여백이 없어 단의 왼쪽 끝에서 시작해 오른쪽 끝에서 끝나며,
`.hwpx`에서는 표만 있는 문단의 왼쪽·오른쪽 여백과 들여쓰기도 없앤다. 셀 안에 들어가지 않는 중첩 표는 원래 너비로 두고 경고를 낸다. 표 자체의 너비가 단에 들어가는 표와
그 안의 중첩 표, 양식에 원래 있던 표는 너비를 유지한다. 행 높이는 최소값이라 좁아진 셀에서 글이 더 많이 줄바꿈되면 한글이 행을 높인다. 양식의 단 너비가 서로 다르면
내용이 어느 단에 놓일지 알 수 없으므로 표와 그림을 가장 좁은 단에 맞춘다.

기본적으로 캡션 번호는 출력 문서에 텍스트로 기록한다. paper map에
`native_caption_numbers: true`를 설정하면 그림·표 캡션 번호를 네이티브 번호로 출력한다. 이 번호는
개체를 옮기면 Hancom이 갱신하지만 본문 참조는 텍스트라 갱신하지 않는다. `number_by_section`이
켜져 있거나, 그림·표 라벨에 `{n}`이 정확히 하나 있지 않거나, 남겨 둔 양식의 내용 또는 문서·구역
설정이 그림·표 번호를 소비하거나 다시 시작하면 캡션 번호는 텍스트로 유지한다. 캡션은 IR의
네이티브 캡션으로 저장하며 기본 위치는 표 위, 그림 아래다. paper map의 `caption_label`,
`caption_placement`, `caption_en_layout` 설정으로 라벨과 배치를 바꿀 수 있다.
`number_by_section`을 켜면 최상위 제목마다 객체 번호를 다시 시작한다.
수식 번호는 닫는 구분자 뒤에 오른쪽 정렬 탭과 함께 수식 문단에 추가하며, 맵의 수식 스타일을 사용한다.
정의하지 않은 참조가 있으면 라벨과 원본 줄 번호를 출력하고 빌드를 중단한다. `%xrf` 필드는 만들지
않는다.

논문 빌드와 `ahwp new --from`은 `--math`를 지정하지 않으면 달러 구분 텍스트를 그대로 둔다.
지원되는 LaTeX 부분 문법을 변환하려면 `--math latex`를, 구분자 안의 내용이 이미 Hancom 수식 스크립트일
때는 `--math hwp`를 지정한다. 지원 부분 문법에는 분수, 루트,
위·아래 첨자, 그리스 문자, 기본 연산자,
악센트, 행렬, cases, 정렬 수식이 포함된다. 지원하지 않는 명령은 명령명과 원본 줄 번호를 표시하고
실패한다. `--math latex`를 지정한 경우에만 `paper build --report`에 변환된 수식과 HWP 스크립트가 기록된다.
블록 수식은 문단 흐름에 고정되며, 제목이나 목록 안의 수식은 해당 문단에 유지된다. 그림 대체 텍스트 안의
수식 원문은 두 모드 모두 캡션에 문자 그대로 남고 네이티브 수식으로 변환되지 않는다.

## JSON IR로 문서 재생성하기

기존 문서를 편집하지 않고 처음부터 똑같이 신규 생성할 수 있다.

```sh
ahwp convert report.hwpx -o report.json   # hwp/hwpx → JSON IR (--embed-bin: 이미지까지)
ahwp new --from report.json -o regen.hwpx # JSON IR → 신규 문서
```

재생성 검증(`crates/hwp-cli/tests/regen.rs`)은 validate 통과, `ahwp cat` 출력 전문 동일, 표 지도
(개수·행/열·병합·셀 폭) 동일, secPr·tabProperties 슬라이스 바이트 동일을 확인한다. 차이가 남는 것은
설계상 재생성 대상인 줄 배치 캐시(한글이 열 때 재계산), 미리보기 이미지, settings.xml뿐이다.

## HWPX 차트

DocumentSpec 본문의 `chart` 블록에는 mm 단위 크기와 DrawingML 데이터를 지정한다.
`column`, `bar`, `line`, `pie`, `doughnut`, `area`, `scatter`를 지원한다.
원형과 도넛 차트는 음수가 없고 합계가 양수인 계열 하나를 사용한다. 산점도의
`x_values`를 생략하면 1부터 연속된 값이 들어간다.
v1 차트 블록은 v2 문서 안에서도 HWPX에 네이티브 데이터로 저장된다. `.hwp` 출력은
dry run과 실제 쓰기 모두 `chart_control_unrepresentable` 오류로 거부한다.

### 차트 옵션

[v1 예제](../../examples/document-spec-v1/chart-options.json)는 같은 눈금에서 전후 막대를 비교하고
100% 누적 막대, 조각별로 색을 지정한 원형 차트, 묶은 세로 막대, 레이블이 있는 꺾은선을 보여 준다.

- 세로 막대, 가로 막대, 영역 차트의 `data.stacking`은 `none`(기본값), `stacked`, `percent` 중
  하나다. 누적 계열은 길이가 같아야 한다. `percent`는 음수를 허용하지 않으며 범주별 합계가
  양수여야 한다. 막대 간격은 `gap_width_percent`로 0부터 500까지 지정한다.
- 차트 데이터의 `data_labels`를 계열별로 재정의할 수 있다. `show`는 필수다. `position`은
  `outside_end`, `inside_end`, `center` 중 하나다. `number_format`은 `0`, `0.0`, `0.00` 또는
  그 뒤에 `%`를 붙인 형식이다. 표시 형식을 바꿔도 원본 수치는 유지된다.
  꺾은선과 분산형 차트의 바깥쪽 레이블은 점 위에, 안쪽 레이블은 점 아래에 놓인다.
  누적 막대와 누적 세로 막대의 바깥쪽 레이블은 중앙에 놓인다. 영역과 도넛은 자동 배치하며
  미리보기에서는 중앙에 표시한다. 개별 값도 이 위치를 따른다. 표시할 공간이 부족하면
  렌더링 보고서에 `chart_label_fit` 경고가 기록된다.
  레이블 위치가 바뀌면 작성 보고서에 `chart_label_position`이 기록된다. 백분율 누적 차트의
  미리보기와 HWP 그림에서는 `axes.y.number_format`을 지정하지 않으면 눈금에 백분율을 표시한다.
- 계열에 `"point_labels": {"0": false}`를 지정하면 작은 첫 구간의 값은 유지하고 레이블만 숨긴다.
  인덱스는 0부터 시작하며 실제 데이터 범위 안에 있어야 한다. `point_colors` 배열이 비어 있지
  않으면 계열 값마다 `#RRGGBB` 색상을 하나씩 지정한다. 영역 차트는 계열별 단색을 사용하며 값별 색상을 거부한다.
- `axes.x`와 `axes.y`에 각각 `visible`과 `gridlines`를 지정할 수 있다. 값 축인 `axes.y`에는
  `min`, `max`와 레이블과 같은 `number_format`도 지정할 수 있다. 원형과 도넛에는 축이 없다.

### HWP에 그림으로 넣기

[2.1 시각 객체 예제](../../examples/document-spec-v2/chart-options.json)처럼 `content.type`을
`chart`로 지정하고 같은 데이터를 `content.data`에 넣는다. ID, 문단 위치, 대체 텍스트, 너비와
높이를 지정한다. HWP에 그림으로 넣으려면 `policy.hwp`를 `prefer_native` 또는
`force_visual_fallback`으로 설정한다. 기본값 `required_native`는 HWP 출력을 거부한다.
HWPX에 편집 가능한 데이터를 유지하려면 `policy.hwpx`는 기본값으로 둔다. 객체별 보고서에서
`chart_picture`가 포함된 사유와 글꼴 대체 경고를 확인한다. `chart_label_fit`이 나오면 차트를
키우거나 일부 레이블을 숨긴 뒤 렌더링 결과를 확인한다.

### 기본 차트 블록

```json
{
  "type": "chart",
  "width_mm": 120,
  "height_mm": 65,
  "data": {
    "kind": "column",
    "title": "Enrollment",
    "categories": ["2025", "2026"],
    "series": [{"name": "Students", "values": [120, 145], "color": "#173F73"}]
  }
}
```
