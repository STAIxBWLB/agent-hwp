#!/usr/bin/env python3
"""Author a fictional Korean journal template for the paper-map v1 fixture.

Run with the current ahwp and give the generated HWP to the owner for Hancom
Save As. The two-column divider uses the native payload measured in the
Hancom divider reference. All sample content is original and fictional.
"""

import argparse
import json
from pathlib import Path
import struct
import subprocess
import tempfile
import zlib


# role, native style label, size in pt, line height in percent
STYLES = [
    ("Title", "제목/", 17, 150),
    ("Title En", "영문논제", 14, 150),
    ("Author", "국문 저자명", 10, 145),
    ("Author En", "영문 저자명", 10, 145),
    ("Affiliation", "국문소속", 9, 145),
    ("Affiliation En", "영문소속", 9, 145),
    ("Abstract Heading", "요약 제목", 10, 150),
    ("Abstract", "요약본문", 9, 150),
    ("Abstract En", "영문요약/", 9, 150),
    ("Keywords", "키워드", 9, 145),
    ("Keywords En", "English Keywords", 9, 145),
    ("Heading1", "1./", 12, 160),
    ("Heading2", "1.1", 11, 150),
    ("Heading3", "1.1.1", 10, 150),
    ("Heading4", "1)/", 10, 140),
    ("Body", "본문/", 10, 160),
    ("Body First", "본문 첫문단", 10, 160),
    ("Caption Figure", "그림캡션/", 9, 130),
    ("Caption Table", "표캡션", 9, 130),
    ("Caption Equation", "수식캡션", 9, 130),
    ("Table Text", "표안/", 9, 135),
    ("Equation", "수식", 10, 150),
    ("Footnote", "각주", 8, 135),
    ("Acknowledgement", "감사의 글", 9, 150),
    ("Reference Heading", "참고문헌 제목", 11, 150),
    ("References", "JKX-참고문헌내용", 9, 145),
    ("Appendix Heading", "부록제목", 10, 150),
    ("Bio Heading", "저자약력제목", 10, 150),
    ("Bio", "저자약력/", 9, 145),
]
LABELS = {role: label for role, label, _, _ in STYLES}
SANS = {
    "Title", "Title En", "Abstract Heading", "Heading1", "Heading2",
    "Heading3", "Heading4", "Reference Heading", "Appendix Heading", "Bio Heading",
}


def paragraph(role, text):
    block = {"type": "paragraph", "runs": [{"type": "text", "text": text}]}
    if role:
        block["style"] = LABELS[role]
    return block


def specification():
    styles = {}
    for role, label, size, leading in STYLES:
        style = {
            "font_family": "함초롬돋움" if role in SANS else "함초롬바탕",
            "font_size_pt": size,
            "line_height_percent": leading,
            "spacing_after_pt": 2,
        }
        if role in SANS:
            style.update(bold=True, spacing_before_pt=3)
        if role in {"Title", "Title En", "Author", "Author En", "Affiliation", "Affiliation En", "Caption Figure", "Caption Table"}:
            style["align"] = "center"
        if role == "Equation":
            style["align"] = "right"
        styles[label] = style

    front = [
        paragraph("Title", "작은 관측점에서 얻은 도시 바람의 시간 변화"),
        paragraph("Title En", "Daily Variation of Urban Wind at Small Observation Sites"),
        paragraph("Author", "온솔빛* · 너울샘** · 바람결†"),
        paragraph("Author En", "Solbit On*, Saem Neoul**, Gyeol Baram†"),
        paragraph("Affiliation", "* 모형대학교 환경자료학과  ** 푸른모형연구소  † 예시대학교 도시환경학과"),
        paragraph("Affiliation En", "* Model University  ** Blue Model Institute  † Example University"),
        paragraph("Affiliation", "† 교신저자: journal-contact@example.invalid"),
        paragraph(None, "Received {{received}} · Revised {{revised}} · Accepted {{accepted}}"),
        paragraph("Abstract Heading", "요약"),
        paragraph("Abstract",
            "밀도가 다른 두 가상 관측 지점에서 시간대별 풍속을 비교하는 절차를 제안한다. "
            "예제 자료는 오전과 오후의 관측 간격을 동일하게 두고, 풍속이 없는 시각은 별도 항목으로 기록한다. "
            "관측값을 동일한 시간 창으로 묶어 비교하자 두 지점의 평균 풍속 편차보다 결측 시간대가 비교 결과에 더 큰 영향을 주었다. "
            "따라서 관측소를 비교할 때에는 자료 수집 주기뿐 아니라 유효 관측이 남아 있는 시각을 함께 보고하는 편이 적절하다. "
            "이 원고의 수치와 관측 지점은 양식 확인을 위해 만든 예시이며, 실제 도시나 연구 결과를 뜻하지 않는다. "
            "예시 표와 그림은 동일한 값을 서로 다른 방식으로 제시한다."),
        paragraph("Keywords", "키워드: 도시 바람, 풍속 관측, 결측치, 시간 창"),
        paragraph("Abstract Heading", "Abstract"),
        paragraph("Abstract En",
            "This fictional study illustrates a method for comparing wind speeds at two small urban "
            "observation sites. We group readings into identical time windows and retain a separate "
            "record of missing intervals. The example shows how missing observations can change a "
            "comparison even when both sites use the same sampling period. A table and a figure "
            "summarize the same invented data so that readers can check the consistency of the "
            "reported values. The sample is intended for evaluating the typesetting of bilingual "
            "front matter, captions, equations and references. It does not describe a real survey, "
            "monitoring campaign or set of research findings."),
        paragraph("Keywords En", "Keywords: urban wind, observation, missing data, time window"),
    ]
    rows = [
        {"cells": [{"blocks": [paragraph("Table Text", cell)]} for cell in row]}
        for row in [
            ("Site", "AM (m/s)", "PM (m/s)"),
            ("A", "2.1", "2.8"),
            ("B", "1.7", "2.5"),
        ]
    ]
    body = [
        paragraph("Heading1", "1. 서론"),
        paragraph("Body First", "소규모 관측에서 시간대 구분은 지점 간 비교의 기준이 된다. 이 글은 두 개의 가상 지점을 사용해 같은 시간 창에 속하는 자료를 나란히 놓는 방법을 예시한다."),
        paragraph("Heading2", "1.1 비교 범위"),
        paragraph("Body", "예시의 목적은 장기 추세 설명이 아니라 읽기 쉬운 결과 제시에 있다. 오전과 오후를 따로 보고하며 결측값은 평균의 분모에 포함하지 않는다."),
        paragraph("Heading3", "1.1.1 기록 단위"),
        paragraph("Body", "풍속은 m/s로 기록한다. 시간 창의 시작과 끝을 고정해 표의 수치와 그림의 점을 직접 대조할 수 있도록 하였다."),
        paragraph("Heading1", "2. 자료와 방법"),
        paragraph("Heading2", "2.1 예시 관측값"),
        paragraph("Caption Table", "<표 1> 관측값 · <Table 1> Readings"),
        {"type": "table", "width_mm": 78, "columns": [{"width_mm": 26}] * 3, "rows": rows},
        paragraph("Body", "표의 각 칸은 하나의 시간 창을 나타낸다. 지점 A와 B의 오후 관측값은 이 예에서 오전보다 높다."),
        paragraph("Heading2", "2.2 요약량 정의"),
        {
            "type": "paragraph",
            "style": LABELS["Equation"],
            "runs": [
                {"type": "equation", "script": "m = (x + y) over 2", "width_mm": 34, "height_mm": 6},
                {"type": "text", "text": "     (1)"},
            ],
        },
        paragraph("Body", "식 (1)에서 x와 y는 두 시간 창의 유효 관측값이며 m은 두 값의 평균이다."),
        paragraph("Heading1", "3. 결과"),
        {"type": "image", "path": "figure.png", "width_mm": 72, "height_mm": 34},
        paragraph("Caption Figure", "<그림 1> 두 지점의 예시 풍속"),
        paragraph("Body", "그림의 두 선은 표 1의 지점별 변화를 나타낸다. 시각 비교와 표 비교가 다른 결론을 보여서는 안 된다."),
        paragraph("Heading1", "4. 결론"),
        paragraph("Body", "예시 계산으로 자료 수집 시각과 결측 여부를 함께 보고할 필요를 설명하였다. 별도의 검증 자료가 없으므로 실제 지점에 적용하는 결론은 제시하지 않는다."),
        paragraph("Acknowledgement", "감사의 글: 이 예시 원고는 양식 검증을 위해 작성했으며 연구비를 지원받지 않았다."),
        paragraph("Reference Heading", "참고문헌"),
        paragraph("References", "[1] 푸른모형 자료실, 『바람 관측 기록 예시』, 모형출판, 2025. [가상 문헌]"),
        paragraph("References", "[2] S. On, “Comparing windows of fictional weather data,” Model Methods, vol. 1, no. 2, pp. 5–10, 2025. [Fictional reference]"),
        paragraph("Bio Heading", "저자 약력"),
        paragraph("Bio", "온솔빛은 모형대학교의 가상 연구자다. 예시 관심 분야는 관측 자료의 표현이다."),
        paragraph("Bio", "너울샘은 푸른모형연구소의 가상 연구자다. 예시 관심 분야는 비교 통계다."),
    ]
    return {
        "version": "1.0",
        "metadata": {"title": "작은 관측점에서 얻은 도시 바람의 시간 변화", "author": "가상저자 온솔빛"},
        "page": {
            "width_mm": 210, "height_mm": 297, "margin_top_mm": 30,
            "margin_bottom_mm": 20, "margin_left_mm": 18, "margin_right_mm": 18,
            "margin_header_mm": 8, "margin_footer_mm": 8,
        },
        "styles": styles,
        "sections": [{
            "header": {"default": [{
                "type": "paragraph",
                "runs": [{
                    "type": "text",
                    "font_family": "함초롬바탕",
                    "font_size_pt": 8,
                    "text": ("모형학술연구지 · Journal of Model Studies | Vol {{volume}} No {{number}} "
                             "pp {{pages}} | ISSN {{issn}} | DOI {{DOI}}"),
                }],
            }]},
            "page_number": {"position": "bottom_center"},
            "blocks": front + body,
        }],
    }


def figure_png(path):
    """Draw an original two-series placeholder plot with RGB PNG chunks."""
    width, height = 860, 400
    rows = []
    for y in range(height):
        row = bytearray()
        for x in range(width):
            color = (249, 250, 252)
            if (78 <= x <= 790 and y in (102, 162, 222, 282)) or (y == 330 and 78 <= x <= 790) or (x == 78 and 55 <= y <= 330):
                color = (188, 195, 207)
            if 220 <= x <= 662:
                if abs(y - (230 - (x - 220) * 70 / 442)) < 3:
                    color = (43, 77, 122)
                if abs(y - (270 - (x - 220) * 80 / 442)) < 3:
                    color = (150, 79, 51)
            row.extend(color)
        rows.append(b"\0" + row)

    def chunk(kind, payload):
        return struct.pack(">I", len(payload)) + kind + payload + struct.pack(">I", zlib.crc32(kind + payload))

    path.write_bytes(
        bytes([137]) + b"PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(b"".join(rows)))
        + chunk(b"IEND", b"")
    )


def native_paragraphs(paragraphs):
    for para in paragraphs:
        yield para
        for control in para["controls"]:
            if table := control.get("Table"):
                for cell in table["cells"]:
                    yield from native_paragraphs(cell["paragraphs"])
            elif generic := control.get("Generic"):
                for nested in generic["paragraph_lists"]:
                    yield from native_paragraphs(nested["paragraphs"])


def text_of(para):
    return "".join(char.get("Text", "") for char in para["chars"])


def finish_document(doc, note_doc):
    header = doc["header"]
    styles = header["styles"]
    english_names = {label: role for role, label, _, _ in STYLES}
    body = doc["sections"][0]["paragraphs"]
    all_paras = list(native_paragraphs(body))
    # Drop the default outline definitions the composer did not use. The
    # furniture uses style 0, so its raw native paragraph records stay valid.
    retained = [i for i, style in enumerate(styles) if i == 0 or style["name"] in english_names]
    remap = {i: index for index, i in enumerate(retained)}
    header["styles"] = [styles[i] for i in retained]
    for para in all_paras:
        para["style"] = remap[para["style"]]
        # Preserve the authored caption's single-line metrics, to be moved
        # into its own cell-local line box when writing the raw caption list.
        if not text_of(para).startswith("<표 1>"):
            para["line_segs"] = []
    for style in header["styles"]:
        style["next_style"] = remap.get(style["next_style"], 0)
        style["english_name"] = english_names.get(style["name"], style["english_name"])
    for shape in header["char_shapes"]:
        shape["ratios"] = [95] * len(shape["ratios"])
        shape["spacings"] = [-5] * len(shape["spacings"])
    for style in header["styles"]:
        if style["english_name"] in SANS:
            shape = header["char_shapes"][style["char_shape"]]
            shape["ratios"] = [92] * len(shape["ratios"])
            shape["spacings"] = [-4] * len(shape["spacings"])

    start = next(para for para in body if text_of(para) == "1. 서론")
    ctrl_id = list(b"cold")
    # Same-width two-column HWP5 attribute and 2268 HU gap as measured in
    # #710. The #598 Hancom reference changed precisely bytes 6 and 7 to 1
    # when a solid black 0.12 mm divider was added to this definition.
    data = (struct.pack("<Hh", 0x1008, 2268) + bytes((0, 0, 1, 1, 0, 0, 0, 0))).hex()
    start["chars"].insert(0, {"ExtCtrl": {
        "code": 2, "ctrl_id": ctrl_id, "payload": (b"dloc" + bytes(8)).hex(),
        "ctrl_index": len(start["controls"]),
    }})
    start["controls"].append({"Generic": {
        "ctrl_id": ctrl_id, "data": data, "paragraph_lists": [], "extras": [],
        "column_def": {"count": 2, "kind": 0, "direction": 0, "same_width": True, "gap": 2268},
    }})

    # Keep the picture inline, and reserve its full image height in the line
    # it occupies. HWP5 object common properties (table 70), bit 2, controls
    # whether an inline object's height participates in line spacing.
    figure, picture = next(
        (para, ctrl["Picture"]) for para in body for ctrl in para["controls"] if "Picture" in ctrl
    )
    # The image already supplies the line height. Give its anchor a separate
    # paragraph shape so the body leading does not enlarge the figure gap.
    figure_shape = header["para_shapes"][figure["para_shape"]].copy()
    figure_shape.update(line_spacing_type=0, line_spacing_old=100, line_spacing=100)
    figure["para_shape"] = len(header["para_shapes"])
    header["para_shapes"].append(figure_shape)
    assert picture["treat_as_char"]
    common = bytearray.fromhex(picture["common_data"])
    attr = struct.unpack_from("<I", common)[0]
    struct.pack_into("<I", common, 0, attr | (1 << 2))
    picture["common_data"] = common.hex()

    note_host = note_doc["sections"][0]["paragraphs"][0]
    anchor = next(char for char in note_host["chars"] if char.get("ExtCtrl", {}).get("ctrl_id") == list(b"fn  "))
    control = note_host["controls"][anchor["ExtCtrl"]["ctrl_index"]]
    note = control["Generic"]
    del note["raw_children"]
    footnote_style = next((i, style) for i, style in enumerate(header["styles"]) if style["name"] == LABELS["Footnote"])
    for para in note["paragraph_lists"][0]["paragraphs"]:
        para["style"] = footnote_style[0]
        para["para_shape"] = footnote_style[1]["para_shape"]
        para["char_shape_runs"] = [[0, footnote_style[1]["char_shape"]]]
        para["line_segs"] = []
    dest = next(para for para in body if text_of(para).startswith("소규모 관측에서"))
    anchor["ExtCtrl"]["ctrl_index"] = len(dest["controls"])
    end = len(dest["chars"])
    if dest["chars"][-1:] == [{"CharCtrl": 13}]:
        end -= 1
    dest["chars"].insert(end, anchor)
    dest["controls"].append(control)


def opaque(record):
    return {
        "tag": int(record["tag"], 16),
        "data": record["data_hex"],
        "children": [opaque(child) for child in record["children"]],
    }


def attach_top_caption(doc, records, caption_records):
    """Move the authored caption into the measured native inline-table list."""
    paragraphs = doc["sections"][0]["paragraphs"]
    assert len(paragraphs) == len(records)
    caption_index = next(i for i, p in enumerate(paragraphs) if text_of(p).startswith("<표 1>"))
    table_para = paragraphs[caption_index + 1]
    table_index, = [i for i, control in enumerate(table_para["controls"]) if "Table" in control]
    raw_table, = [
        child for child in records[caption_index + 1]["children"]
        if child["tag"] == "0x047" and bytes.fromhex(child["data_hex"]).startswith(b" lbt")
    ]
    caption_para = opaque(records[caption_index])
    assert caption_para["tag"] == 66

    # In the #598 genuine Top inline caption, the final caption paragraph
    # has one line and bit 31 set in its WCHAR count. Keep the authored
    # text, control mask, style and shape references.
    header = bytearray.fromhex(caption_para["data"])
    nchars, = struct.unpack_from("<I", header)
    struct.pack_into("<I", header, 0, nchars | (1 << 31))
    struct.pack_into("<H", header, 16, 1)
    caption_para["data"] = header.hex()
    # Compose the same label in its 78 mm line box to obtain authored
    # metrics. Native rewrites can leave modified paragraphs cacheless.
    label_text = next(child["data"] for child in caption_para["children"] if child["tag"] == 67)
    authored_label, = [
        record for record in caption_records
        if any(child["tag"] == "0x043" and child["data_hex"] == label_text
               for child in record["children"])
    ]
    authored_line, = [child for child in authored_label["children"] if child["tag"] == "0x045"]
    line = opaque(authored_line)
    metrics = bytearray.fromhex(line["data"])
    assert len(metrics) == 36 and struct.unpack_from("<I", metrics)[0] == 0
    caption_para["children"] = [child for child in caption_para["children"] if child["tag"] != 69]
    caption_para["children"].append(line)

    common = bytearray.fromhex(raw_table["data_hex"])[4:]
    table_width, = struct.unpack_from("<i", common, 12)
    # The matching Hancom Top inline common attribute has its caption bit
    # set and COLUMN horizontal relation. Positions, sizes and IDs belong
    # to this table and are left in place.
    struct.pack_into("<I", common, 0, 0x282A2211)
    # The measured caption line is relative to the table, with a local
    # y origin of zero and a line width equal to the table width.
    struct.pack_into("<i", metrics, 4, 0)
    struct.pack_into("<ii", metrics, 24, 0, table_width)
    line["data"] = metrics.hex()

    # Top inline LIST_HEADER from the genuine one-paragraph case: flags 2,
    # explicit 30 mm width and 3 mm gap, object width, eight reserved zeros.
    caption_list = struct.pack("<iIIiHi", 1, 0, 2, 8504, 850, table_width) + bytes(8)
    table_para["controls"][table_index] = {"Generic": {
        "ctrl_id": list(b"tbl "),
        "data": common.hex(),
        "paragraph_lists": [],
        "extras": [],
        "raw_children": [
            {"tag": 72, "data": caption_list.hex(), "children": []},
            caption_para,
            *(opaque(child) for child in raw_table["children"]),
        ],
    }}
    del paragraphs[caption_index]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ahwp", default="ahwp")
    parser.add_argument("--output", type=Path, default=Path("corpus/hancom-repro/issue-598/journal-template.hwp"))
    args = parser.parse_args()
    args.output.parent.mkdir(parents=True, exist_ok=True)

    def run(*argv):
        subprocess.run([args.ahwp, *map(str, argv)], check=True)

    with tempfile.TemporaryDirectory(prefix="ahwp-journal-template-") as work:
        root = Path(work)
        spec = root / "journal.json"
        journal_spec = specification()
        spec.write_text(json.dumps(journal_spec, ensure_ascii=False), encoding="utf-8")
        figure_png(root / "figure.png")
        run("compose", spec, "-o", root / "base.hwpx")
        run("convert", root / "base.hwpx", "--to", "json", "--embed-bin", "-o", root / "base.json")
        run("new", "--from", root / "base.json", "-o", root / "base.hwp")
        run("convert", root / "base.hwp", "--to", "json", "--embed-bin", "-o", root / "native.json")

        markdown = root / "note.md"
        markdown.write_text(
            "관측 방식[^1].\n\n[^1]: 이 원고의 관측값과 지점은 모두 양식 확인용 예시다.\n",
            encoding="utf-8",
        )
        run("new", "--from", markdown, "-o", root / "note.hwp")
        run("convert", root / "note.hwp", "--to", "json", "-o", root / "note.json")
        doc = json.loads((root / "native.json").read_bytes())
        finish_document(doc, json.loads((root / "note.json").read_bytes()))
        authored = root / "authored.json"
        authored.write_text(json.dumps(doc, ensure_ascii=False), encoding="utf-8")
        stage = root / "staged.hwp"
        run("new", "--from", authored, "-o", stage)
        stage_ir = root / "staged.json"
        run("convert", stage, "--to", "json", "--embed-bin", "-o", stage_ir)
        def dump_body(path):
            dumped = subprocess.check_output([
                args.ahwp, "dump", str(path), "--stream", "BodyText/Section0", "--raw", "--json",
            ])
            return json.loads(dumped)["streams"][0]["records"]

        doc = json.loads(stage_ir.read_bytes())
        label = next(text_of(para).strip() for para in doc["sections"][0]["paragraphs"]
                     if text_of(para).startswith("<표 1>"))
        label_spec = root / "caption.json"
        label_style = LABELS["Caption Table"]
        label_spec.write_text(json.dumps({
            "version": "1.0",
            "page": {"width_mm": 100, "margin_left_mm": 11, "margin_right_mm": 11},
            "styles": {label_style: journal_spec["styles"][label_style]},
            "sections": [{"blocks": [paragraph("Caption Table", label)]}],
        }, ensure_ascii=False), encoding="utf-8")
        label_hwp = root / "caption.hwp"
        run("compose", label_spec, "-o", label_hwp)
        attach_top_caption(doc, dump_body(stage), dump_body(label_hwp))
        authored.write_text(json.dumps(doc, ensure_ascii=False), encoding="utf-8")
        run("new", "--from", authored, "-o", args.output)
        run("validate", args.output)


if __name__ == "__main__":
    main()
