[한국어](README.ko.md) · [English](README.md)

# DocumentSpec v2 예제

이 예제는 닫힌 SVG 부분집합을 쓰고 두 타겟 모두에 대해 결정론적 PNG fallback을 명시적으로 선택한다.

```bash
ahwp compose examples/document-spec-v2/basic.json -o /tmp/document-spec-v2.hwpx --report
ahwp compose examples/document-spec-v2/basic.json -o /tmp/document-spec-v2.hwp --report
ahwp compose examples/document-spec-v2/native-text-box.json -o /tmp/native-text-box.hwpx --report
```

`visual.svg`는 검증·정규화·래스터화된다. 임베드되는 것은 생성된 PNG뿐이다.

## 2.1 차트

`chart-options.json`은 HWPX에 편집 가능한 차트를 넣고 HWP에는 그림을 허용한다.
컴파일된 구역은 인덱스 0의 빈 문단으로 시작한다. 차트 다섯 개는 0, 2, 4, 6, 8번 문단에
놓이고 각 캡션은 차트 바로 다음 문단에 놓인다.

```bash
ahwp compose examples/document-spec-v2/chart-options.json --report -o charts.hwpx
ahwp compose examples/document-spec-v2/chart-options.json --report -o charts.hwp
```

## 2.1 도형

`shapes.json`은 글자가 있는 상자, 타원, 화살표, 갈매기형, 겹친 원 세 개의 묶음을 배치한다.
HWPX에서는 그리기 개체로, HWP에서는 그림으로 저장한다. 한글 12.30은 HWPX 파일을 열어 도형과 글자를
자체 개체로 다시 저장한다. 한글에서 직접 편집하는 동작은 확인하지 않았다.

`shape-diagrams.json`은 상자를 직접 지정한 묶음으로 다섯 가지 도식을 만든다. 파선 지시선이 있는 피라미드,
화살표로 이은 순환, 2x2 행렬, 노드 여섯 개를 이은 허브, 레이블이 있는 아이콘이다.

```bash
ahwp compose examples/document-spec-v2/shapes.json --report -o shapes.hwpx
ahwp compose examples/document-spec-v2/shapes.json --report -o shapes.hwp
```

## 2.1 표 셀 안의 그림

`cell-images.json`은 사진 행의 캡션 위에 설명이 있는 그림 세 개를 넣고, 병합된 셀에 네 번째 그림을 넣는다.
두 형식 모두 그림 파일을 그대로 포함한다.

```bash
ahwp compose examples/document-spec-v2/cell-images.json --report -o cell-images.hwpx
ahwp compose examples/document-spec-v2/cell-images.json --report -o cell-images.hwp
```

## 2.1 떠 있는 그림으로 만든 표지

`cover.json`은 제목 뒤에 용지 전체 크기의 그림을 깔고, 그 위 오른쪽 가장자리에 파란 색인표를 놓는다.
떠 있는 도형은 한글에서 확인하지 않았으므로 색인표는 도형을 그림으로 저장한다.

```bash
ahwp compose examples/document-spec-v2/cover.json --report -o cover.hwpx
ahwp compose examples/document-spec-v2/cover.json --report -o cover.hwp
```

## 2.1 머리말에 넣은 장 색인표

`chapter-tabs.json`은 표지와 두 장을 각각 구역으로 나눈다. 배경은 표지에만 나온다. 장마다 머리말에 장 제목과
서로 다른 높이의 색인표를 넣어, 쪽이 늘어도 그 장의 모든 쪽에 색인표가 반복된다. 쪽 번호는 표지 다음부터
1로 시작한다.

```bash
ahwp compose examples/document-spec-v2/chapter-tabs.json --report -o chapter-tabs.hwpx
ahwp compose examples/document-spec-v2/chapter-tabs.json --report -o chapter-tabs.hwp
```
