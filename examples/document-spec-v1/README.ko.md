[한국어](README.ko.md) · [English](README.md)

# DocumentSpec v1 예제

`basic.json`과 `comprehensive.yaml`은 자급식이다.

```bash
ahwp compose examples/document-spec-v1/basic.json -o /tmp/basic.hwpx
ahwp compose examples/document-spec-v1/comprehensive.yaml -o /tmp/comprehensive.hwpx
```

`image-block.yaml`은 자산 상대경로 이미지 저작을 보여준다. `examples/document-spec-v1/assets/logo.png`에
유효한 PNG를 두거나 `path`를 기존 PNG/JPEG/GIF/BMP로 바꿔라. 생성된 문서는 수동 편집이 필요 없다.
자산 파일은 임베드되며 `height_mm`을 생략하면 고유 종횡비가 유지된다.

`table-formatting.yaml`은 서명 전 결재란, 신청 정보 표와 구매 내역 표를 HWP 또는 HWPX로 합성한다.
`table-blank.yaml`은 재사용할 HWPX 빈 양식이고 `table-values.json`은 양식에 넣을 데이터다.
명령과 서식 우선순위는 [문서 작성 안내](../../docs/manual/authoring.ko.md#표-서식-지정하기)를 참조한다.

`typography.json`은 글자 너비, 자간, 첫 줄 내어 쓰기와 leader가 있는 탭 정지점을 지정하고 런 안에
탭 문자를 쓴다. [문서 작성 안내](../../docs/manual/authoring.ko.md#글자-모양과-탭-정지점)를 참조한다.

`table-spans.json`에는 병합한 결재란, 숫자와 단위의 서식을 구분한 지표 네 개, 12개월 일정표,
머리행 두 개를 병합한 통계표가 있다. 마지막 표의 병합 셀은 안쪽 여백이 3 mm이고 아래에
굵은 녹색 선이 있다.
