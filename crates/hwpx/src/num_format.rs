//! The hwp5 number-shape code <-> OWPML `numFormat`/`autoNumFormat@type` names, shared by the
//! HWPX reader and writer so an autoNum format survives HWPX -> HWPX unchanged (#675).
//!
//! The codes are the number shapes of the hwp5 atno payload bits 4-11 (한글문서파일형식 5.0
//! §4.3.10.5, table 143), the same codes the renderer's `format_page_number` and the hwp5
//! footnote shape use. `ROMAN_SMALL` (3) is measured on a genuine Hancom resave
//! (`issue-672/notes-c.hwpx` atno `31100000...`); the other codes follow the specification. The
//! names are the ones the header reader/writer already exchange for paragraph numbering
//! (`read/header.rs:num_fmt`, `write/header.rs:num_format_name`): genuine HWPX writes
//! `CIRCLED_DIGIT`, never `CIRCLE_DIGIT`.

/// (hwp5 code, OWPML name) for every shape both sides map. Codes outside this table read and
/// write as `DIGIT` (0).
pub(crate) const NUM_FORMATS: [(u32, &str); 8] = [
    (0, "DIGIT"),
    (1, "CIRCLED_DIGIT"),
    (2, "ROMAN_CAPITAL"),
    (3, "ROMAN_SMALL"),
    (4, "LATIN_CAPITAL"),
    (5, "LATIN_SMALL"),
    (8, "HANGUL_SYLLABLE"),
    (10, "HANGUL_JAMO"),
];

/// hwp5 number-shape code -> OWPML name (`DIGIT` for an unmapped code).
pub(crate) fn num_format_name(code: u32) -> &'static str {
    NUM_FORMATS
        .iter()
        .find(|(c, _)| *c == code)
        .map_or("DIGIT", |(_, name)| name)
}

/// OWPML name -> hwp5 number-shape code (0 for an unknown name). The legacy `CIRCLE_DIGIT`
/// spelling some older ahwp output used still reads as circled digits.
pub(crate) fn num_format_code(name: &str) -> u32 {
    if name == "CIRCLE_DIGIT" {
        return 1;
    }
    NUM_FORMATS
        .iter()
        .find(|(_, n)| *n == name)
        .map_or(0, |(code, _)| *code)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every mapped shape round-trips both ways, so read then write gives the same name back.
    #[test]
    fn every_mapped_format_round_trips() {
        for (code, name) in NUM_FORMATS {
            assert_eq!(num_format_name(code), name);
            assert_eq!(num_format_code(name), code);
            assert_eq!(num_format_name(num_format_code(name)), name);
        }
        assert_eq!(num_format_code("CIRCLE_DIGIT"), 1);
        assert_eq!(num_format_name(99), "DIGIT");
        assert_eq!(num_format_code("UNKNOWN"), 0);
    }
}
