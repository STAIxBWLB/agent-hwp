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
