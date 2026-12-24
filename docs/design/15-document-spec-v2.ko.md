[한국어](15-document-spec-v2.ko.md) · [English](15-document-spec-v2.md)

# DocumentSpec v2

## 상태와 정본

`schemas/document-spec-v2.schema.json`이 규범적 입력 계약, `schemas/document-report-v2.schema.json`이
규범적 compose 리포트 계약이다. `hwp_cli::document_spec_v2`가 둘의 닫힌 Rust/serde 구현이다.
v2의 `document` 속성에 DocumentSpec v1 본문을 넣는다.

v2는 writer와 쓰기 후 검증기가 **증명할 수 있는** 시각 연산만 의도적으로 고정한다.

- PNG·JPEG·GIF·BMP의 정확한 임베드
- fallback이 명시적으로 허용됐을 때의 결정론적 crop·회전·리사이즈 후 PNG 변환
- bounded·닫힌 SVG 기하 부분집합을 결정론적 PNG로 래스터화
- HWPX의 네이티브 인라인 사각형 글상자
- 2.1부터 인라인 차트 시각 객체
- 2.1부터 HWPX의 네이티브 인라인 도형과 도형 묶음
- 2.1부터 표 셀 문단의 인라인 그림

다이어그램 자동 배치, 연결선, 자유 곡선, 도형 회전과 투명도, 부유 배치, SVG 텍스트, 그리고 모든
암묵적 시각 fallback은 이 버전 밖이다. 결정론적 폰트·렌더링 계약이나 네이티브 writer 계약이 생긴 뒤의 이후 스키마 버전이 필요하다.

## 타겟 정책

모든 시각 객체는 `policy.hwp`와 `policy.hwpx` 값을 독립적으로 가진다.

- `required_native`(기본): 타겟이 요청된 표현을 네이티브로 보존할 수 없으면 실패
- `prefer_native`: 가능하면 네이티브, 아니면 증명된 시각 fallback만 사용
- `force_visual_fallback`: 증명된 fallback 경로를 요구

생략된 타겟은 `required_native`가 기본이다. deprecated된 CLI/MCP `allow_visual_fallback` 플래그는
DocumentSpec v1 호환 입력으로만 남아 있다. v2와 함께 주면 typed `policy_conflict`이며, 타겟별 v2
정책을 절대 덮어쓰지 않는다.

## 2.1 차트 시각 객체

`content.type = chart`일 때 `content.data`는 v1의 `$defs/chartData` 정의를 참조한다. 각 시각
객체에 ID, 문단 위치, 크기, 대체 텍스트와 형식별 정책을 지정한다. `document` 안의 차트 블록에는
시각 객체 정책이 없다. HWP dry run과 실제 쓰기 모두 이 블록을 `chart_control_unrepresentable`로
거부한다.

HWPX에서 네이티브 차트를 선택하면 `native_hwpx_chart_available`을 기록한다. HWP에서 차트를
그림으로 렌더하려면 `prefer_native` 또는 `force_visual_fallback`을 명시한다. 해당 객체의 사유에는
`chart_picture`가 포함된다. 그림에서 차트 값을 편집할 수 없으므로 수정할 때 쓸 원본 사양을 보관한다.
렌더링 글꼴은 `chart_font_resolved`와 `chart_font_substituted`로 확인한다. 필요한 글꼴을 찾지 못하면
`chart_font_missing`으로 실패한다. 글꼴 폴더를 `HWP_FONT_DIR`로 지정하거나 격리 글꼴 목록에 해당 파일을 추가한다.
`chart_font_load`에 표시된 파일 경로를 확인하거나 격리 글꼴 목록에서 읽을 수 있는 글꼴 파일로 교체한다.
`chart_label_fit` 경고가 있으면 지정한 크기에서 레이블이 어떻게
보이는지 확인한다. 한글에서 네이티브 차트를 편집하고 저장한 뒤 다시 열었을 때 데이터와 표시가
유지되는지는 별도로 검증해야 한다.

[한글에서 묶은 가로 막대 차트를 확인한 결과](https://github.com/STAIxBWLB/agent-hwp/pull/934#issuecomment-7975623952),
레이블 설정이 있는 계열은 차트 기본값을 무시하며 표시를 명시한 경우에만 값을 보여 준다.
저장할 때 계열의 표시 여부를 명시하고, 표시할 각 점에 숫자 형식과 지원하는 위치를 기록한다.
불러온 차트에 점마다 다른 스타일이 있으면 미리보기에서는 계열 스타일 하나를 사용한다.

HWPX 차트의 데이터를 읽을 수 있으면 값과 지원하는 스타일은 유지하고 지원하지 않는 스타일만
항목별로 제외한다. 누적 방식을 지원하지 않으면 계열을 누적하지 않고 표시한다. 점 번호가 없거나
범위를 벗어난 레이블은 무시하고, 번호가 중복된 점에는 개별 레이블 설정을 적용하지 않는다.
원본 차트 파트는 보존한다. DocumentSpec 검증에서는 지원하지 않는 옵션을 계속 거부한다.

## 2.1 도형과 묶음

`content.type = shape`는 시각 객체 상자 안에 도형 하나를 그린다. `content.type = group`은 함께
이동하고 크기가 바뀌는 도형을 2개에서 500개까지 묶는다. 도형이 하나뿐인 묶음은 한글이 레이블을 그리지 않는다. `children`의 각 항목에는 묶음의 왼쪽 위를 기준으로 한
상자(mm)와 `shape`를 적는다. 자식 상자는 묶음 안에 있어야 하고, 나중 자식이 앞선 자식 위에 그려진다.
2.0에서는 두 형식을 모두 `shape_requires_v2_1`로 거부한다.

| `kind` | 모양 | HWPX 요소 |
|---|---|---|
| `rect` | 상자 자체, `corner_radius_percent` 0~50 | `hp:rect` |
| `ellipse` | 상자에 내접하는 타원 | `hp:ellipse` |
| `line` | `points_mm` 두 점, `arrow_start`와 `arrow_end` 선택 | `hp:line` |
| `polygon` | `points_mm` 3~1000개 | `hp:polygon` |
| `arc` | 사분 타원의 중심, 시작, 끝을 `points_mm`로 지정 | `hp:arc` |
| `chevron`, `pentagon_arrow`, `hexagon`, `triangle`, `speech_bubble`, `ribbon` | 상자 크기에 맞춘 고정 윤곽 | `hp:polygon` |

`points_mm`는 도형 상자의 왼쪽 위를 기준으로 재며 상자 안에 있어야 한다. HWPUNIT(1/7200인치)로 반올림한 뒤
서로 다른 점이 선은 2개, 호와 다각형은 3개보다 적으면 거부하고, 호와 다각형의 점이 모두 한 직선 위에
있어도 거부한다. 도형은 단색 `fill`이나
두 색 `gradient` 중 하나를 쓰고, 여섯 가지 선 종류의 `border`를 더할 수 있다. 선과 호에는 `border`가
필요하고 채우기나 글자를 넣을 수 없다. 채우기, 그러데이션, 테두리, 글자가 모두 없는 도형은 거부한다.

그러데이션의 `angle_deg`는 한글이 저장하는 각도이며 정수만 받는다. 0과 180은 첫 색이 위, 둘째 색이 아래이고, 90과 270은
왼쪽에서 오른쪽으로 진행한다. 그 밖의 각도에서 한글은 기울어진 선에서 양쪽으로 옅어지게 그리지만
`ahwp render`는 한 방향으로만 그리므로 0이나 90을 권장한다.

`text.blocks`에는 문서 스타일을 쓰는 v1 문단을 넣는다. 도형 안의 목록, 표, 필드, 이미지, 하이퍼링크는
거부하며, XML에 담을 수 없는 문자도 거부한다. 시각 객체 하나의 글자는 최대 32768자, 줄바꿈은 최대
1000개다. `vertical_align`의 기본값은 `center`, `padding_mm`의 기본값은 1(최대 231.19)이다. 안쪽 여백을
뺀 자리는 너비 8 pt(2.83 mm), 높이 1 mm 이상이어야 한다. 문단 스타일의 들여쓰기나
내어쓰기를 뺀 너비도 8 pt 이상이어야 한다. 문단은 줄바꿈으로 끝날 수 없고(빈 문단을 쓴다),
스타일의 `line_height_percent`는 100 이상이어야 한다. 그보다 좁으면 줄이 겹친다. 글자에 맞춰 상자를 키우지
않는다. compose가 실행 환경의 글꼴로 레이블을 배치해 보고, 글이 상자의 높이나 너비를 넘으면 해당 도형이나 자식의
경로와 함께 `shape_text_fit`을 보고한다. `shape_text_fit_unchecked`는 이 검사를 하지 못했다는 뜻이다.
두 경우 모두 글자는 그대로 저장한다. 이 검사와 `.hwp`용 그림은 한글이 글상자에 저장하는 줄 배치를 따른다.
줄 높이는 그 줄에서 가장 큰 글자 크기이고 문단 간격과 여백도 계산에 넣는다. `.hwpx`를 `ahwp render`로 그린
결과는 한글에서 한 번 저장하기 전까지 덜 정확하다. 모든 줄 높이를 문단의 첫 글자 모양에서 얻고 문단 사이
간격을 넣지 않기 때문이다.

HWPX에서는 `native_hwpx_shape_available`을 기록한다. HWP에는 네이티브 도형 writer가 없다.
`required_native`는 거부하고, `prefer_native`나 `force_visual_fallback`은 도형이나 묶음 전체를 그림
하나로 렌더하며 사유에 `shape_picture`를 남긴다. 그림은 편집할 수 없으므로 원본 사양을 보관한다.
테두리와 화살촉은 지정한 상자 밖으로 나간다. 그림은 이 부분까지 담고 도형을 지정한 크기로 유지하므로
상자보다 크다. 그림 크기는 보고서의 `dimensions`에 있고, 사양 하나의 전체 화소 한도에도 이 크기가 쓰인다.
도형이나 묶음 하나에서 파선과 점선 윤곽의 선 조각이 모두 합쳐 90만 개를 넘으면 그림에 그릴 수 없으므로
거부한다.

묶음에는 도형만 넣을 수 있고 그림은 넣을 수 없다. 간단한 아이콘은 도형으로 그리거나, 같은 문단에 이미지
시각 객체와 도형을 함께 둔다. 한글은 한 문단의 인라인 객체를 글자 뒤에 줄을 따라 놓지만 `ahwp render`는 왼쪽
끝에서부터 세로로 쌓으므로, 렌더 결과가 중요하면 객체마다 문단을 따로 둔다.

## 접근성과 배치

`alt`는 필수다. 임베드 객체 설명은 서로 다른 비어 있지 않은 title이 있으면 `title + "\n\n" + alt`로,
아니면 trim된 `alt`로 유도한다. 결과는 XML 안전해야 하고, 캐리지 리턴을 포함하지 않아야 하며,
UTF-16 코드 단위 65,535 안에 들어가야 한다. 글상자 내용도 같은 문자 게이트를 적용한다.

v2는 `inline` 배치만 지원한다. 한 문단 위치의 여러 객체는 문단 컨트롤 순서를 통해 배열 순서를
유지하며, 인라인 z-order는 HWP·HWPX 모두에서 규범적으로 0이다. `location.paragraph`는 컴파일한 구역의
문단을 센다. 0번 문단은 구역 설정을 담으므로 구역의 첫 블록은 1번 문단이다.

## 2.1 표 셀 안의 그림

표 셀에 넣을 그림은 `location.paragraph` 대신 `location.cell`로 위치를 지정한다.

```json
"location": {"section": 0, "cell": {"table": "photos", "row": 0, "column": 1, "paragraph": 0}}
```

- `table`은 구역 본문에 직접 놓인 표 블록의 `id`다. 컴파일한 구역에서 한 번만 쓰인 id여야 한다. 셀,
  머리말, 꼬리말 안의 표는 지정할 수 없다.
- `row`와 `column`은 셀 왼쪽 위 모서리의 격자 좌표이며 0부터 센다. 앞 셀이나 윗줄의 병합이 덮은 열도
  센다. 병합된 셀의 안쪽을 지정하면 `covered_cell`로 거부하고 써야 할 모서리 좌표를 알린다.
- `paragraph`는 셀 안의 문단 번호이며 0부터 센다. 그림은 그 문단의 글자 뒤에 놓인다. 빈 문단을 지정하면
  그림이 한 줄을 차지하고, 다음 문단에 편집할 수 있는 캡션을 둘 수 있다.

위치는 목차와 절 띠를 만들기 전에 찾으므로 이 블록들이 그림을 옮기지 않는다. `image`만 넣을 수 있고
(`cell_location_requires_image`), 2.0에서는 `cell_location_requires_v2_1`로 거부한다. 변환하지 않는 그림은
원본 바이트를 그대로 보존하며, 설명, 자산, 정책 규칙은 본문과 같다.

그림은 셀의 왼쪽과 오른쪽 안 여백 사이에 들어가야 한다. 쓸 수 있는 너비는 셀이 차지하는 열 너비의 합에서
두 여백을 뺀 값이고, 각 값은 writer와 같이 HWPUNIT으로 반올림한다. 더 넓은 그림은
`$.visuals[i].width_mm`의 `layout_overflow`로 거부하며 크기를 줄이지 않는다. 없는 표나 범위를 벗어난 번호는
`invalid_location`, 두 번 쓰인 id는 `ambiguous_location`이다. 거부하면 종료 코드 1로 끝나고 기존 출력 파일은
그대로 둔다. 셀 위치가 없는 명세의 출력 바이트는 바뀌지 않는다.

## 격리된 자산과 SVG fallback

자산 경로는 상대 normal component만 포함한다. 컴파일러는 링크를 따라가지 않고 spec 디렉터리 아래에서
열며, 하드링크를 거부하고, bounded 불변 스냅샷을 한 번 읽어 검증·해시·변환·임베드에 **같은 바이트**를
쓴다. 경로는 유니코드 스칼라 4,096, UTF-8 바이트 4,096으로 제한한다. JSON Schema `maxLength`는 스칼라
경계를 표현하고, 런타임 격리 게이트가 두 경계를 모두 강제한다.

SVG 부분집합은 `svg`·`g`·`rect`·`ellipse`·`circle`·`line`·`polyline`·`polygon`과 요소별 수치·색
속성만 허용한다. DTD·처리 명령·스크립트·스타일·텍스트·path·transform·접두사·외부 참조·리소스 요소·
미지원 속성은 거부한다. 정규화·소독된 SVG는 리소스 조회를 끈 채 파싱해 선언된 출력 픽셀 크기로
렌더한다. 원본 SVG는 절대 임베드하지 않는다. 리포트는 원본·소독본·의미·최종 PNG 해시를 구분한다.

항목별·총합 바이트, 픽셀, 요소, 중첩, 점, 렌더 작업량 예산을 게시 전에 검사한다. 비어 있거나 완전히
투명한 SVG 렌더는 실패한다.

crop 필드는 JSON Schema가 각각 0..1로 제한한다. draft 2020-12는 형제 속성 간 산술을 표현할 수 없으므로
런타임 의미 게이트가 `x + width <= 1`, `y + height <= 1`을 추가로 요구하며, 위반은 typed `invalid_crop`
오류다.

## 실행과 의미 검증

CLI와 MCP는 최상위 `version`으로 분기하고 같은 컴파일·게시 경로를 공유한다. dry-run이 아닌 합성은
출력을 원자적으로 staging하고, writer `DROP:` 경고를 거부하며, staged HWP/HWPX를 다시 열어 전체 규범
문서 투영을 비교한다. 투영은 writer가 생성한 정확한 뼈대와 캐시만 정규화한다. PNG 바이트와 해시
동일성, 치수, 유도된 객체 설명, 인라인 배치·순서, 그 밖의 모든 활성 의미는 비교 대상으로 남는다.

리포트에는 원본 경로·title·대체 텍스트·설명·출력 경로가 담기지 않는다. 안정적인 정책·표현 사유와
의미·원본·소독기·미디어 해시만 기록한다.
