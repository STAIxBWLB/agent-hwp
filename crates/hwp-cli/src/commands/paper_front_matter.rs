//! The minimal front-matter reader `ahwp paper anonymize --from` needs (#603).
//!
//! It reads only the author names, emails and ORCIDs from a Markdown manuscript's YAML front
//! matter, using the `authors` keys of #599 (`name`, `name_en`, `email`, `orcid`). Other keys are
//! ignored so the scan also accepts front matter without a complete manuscript.

/// Parse front matter when present, using the shared paper delimiter parser.
pub(crate) fn front_matter_value(markdown: &str) -> anyhow::Result<Option<serde_yaml::Value>> {
    let Some((yaml, _)) = hwp_convert::paper::split_front_matter(markdown) else {
        return Ok(None);
    };
    serde_yaml::from_str(yaml).map(Some).map_err(|_| {
        anyhow::anyhow!("front matter YAML을 읽을 수 없습니다. YAML 문법을 확인하세요")
    })
}

/// Author identifiers found in the front matter, in document order, without duplicates.
pub(crate) fn author_identifiers(markdown: &str) -> anyhow::Result<Vec<String>> {
    let Some(value) = front_matter_value(markdown).map_err(|_| {
        anyhow::anyhow!(
            "front matter YAML을 읽을 수 없습니다. YAML 문법을 확인하거나 --names로 이름을 주세요"
        )
    })?
    else {
        anyhow::bail!(
            "원고 맨 앞에 YAML front matter(--- 로 시작하고 --- 로 끝나는 블록)가 없습니다. authors 목록을 넣거나 --names로 이름을 주세요"
        );
    };
    author_identifiers_from_value(&value, true)
}

/// Author identifiers when a lint input has an optional author list.
pub(crate) fn author_identifiers_if_present(markdown: &str) -> anyhow::Result<Vec<String>> {
    let Some(value) = front_matter_value(markdown)? else {
        return Ok(Vec::new());
    };
    author_identifiers_from_value(&value, false)
}

fn author_identifiers_from_value(
    value: &serde_yaml::Value,
    require_authors: bool,
) -> anyhow::Result<Vec<String>> {
    let authors = value
        .get("authors")
        .and_then(serde_yaml::Value::as_sequence);
    let Some(authors) = authors else {
        if require_authors {
            anyhow::bail!(
                "front matter에 authors 목록이 없습니다. authors: [{{name: ..., email: ...}}] 형식으로 넣거나 --names로 이름을 주세요"
            );
        }
        return Ok(Vec::new());
    };
    let mut found = Vec::new();
    for (index, author) in authors.iter().enumerate() {
        // A mistyped entry would silently drop an author from the scan, so it is refused.
        if !author.is_mapping() {
            anyhow::bail!(
                "front matter authors의 {}번째 항목이 {{name: ..., email: ...}} 형식이 아닙니다. 형식을 고치거나 --names로 이름을 주세요",
                index + 1
            );
        }
        for key in ["name", "name_en", "email", "orcid"] {
            let Some(value) = author.get(key) else {
                continue;
            };
            let Some(text) = value.as_str() else {
                anyhow::bail!(
                    "front matter authors의 {}번째 항목에서 {key} 값이 문자열이 아닙니다. 따옴표로 감싸거나 --names로 이름을 주세요",
                    index + 1
                );
            };
            {
                let text = text.trim();
                if !text.is_empty() && !found.iter().any(|seen| seen == text) {
                    found.push(text.to_owned());
                }
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_author_names_emails_and_orcids() {
        let md = "---\ntitle: 연구\nauthors:\n  - {name: 홍길동, name_en: Gildong Hong, email: hong@example.com, orcid: 0000-0002-1825-0097, corresponding: true}\n  - name: 김철수\n    affiliation: 모형대학교\n---\n# 본문\n";
        assert_eq!(
            author_identifiers(md).unwrap(),
            [
                "홍길동",
                "Gildong Hong",
                "hong@example.com",
                "0000-0002-1825-0097",
                "김철수"
            ]
        );
    }

    #[test]
    fn refuses_missing_front_matter_or_authors() {
        assert!(author_identifiers("# 본문\n").is_err());
        assert!(author_identifiers("---\ntitle: x\n---\n").is_err());
        let mistyped = author_identifiers("---\nauthors:\n  - 홍길동\n---\n").unwrap_err();
        assert!(format!("{mistyped:#}").contains("1번째"), "{mistyped:#}");
        let numeric =
            author_identifiers("---\nauthors:\n  - {name: 홍길동, orcid: 123}\n---\n").unwrap_err();
        assert!(format!("{numeric:#}").contains("orcid"), "{numeric:#}");
        let malformed = author_identifiers("---\nauthors: [{name: 홍\n---\n").unwrap_err();
        assert_eq!(malformed.chain().count(), 1);
        assert!(
            format!("{malformed:#}").contains("--names"),
            "{malformed:#}"
        );
    }
}
