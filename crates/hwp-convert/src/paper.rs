//! Parse the front matter of a Markdown manuscript independently of its template.

use std::collections::BTreeMap;

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaperFrontMatter {
    pub title: String,
    pub title_en: Option<String>,
    #[serde(default)]
    pub authors: Vec<PaperAuthor>,
    pub r#abstract: Option<String>,
    pub abstract_en: Option<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub keywords_en: Vec<String>,
    pub acknowledgement: Option<String>,
    #[serde(default)]
    pub bio: BTreeMap<String, String>,
    pub header: Option<PaperHeader>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaperAuthor {
    pub name: String,
    pub name_en: Option<String>,
    pub affiliation: Option<String>,
    pub affiliation_en: Option<String>,
    pub email: Option<String>,
    pub orcid: Option<String>,
    #[serde(default)]
    pub corresponding: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaperHeader {
    pub volume: Option<String>,
    pub number: Option<String>,
    pub pages: Option<String>,
    pub doi: Option<String>,
}

#[derive(Debug)]
pub enum PaperFrontMatterError {
    MissingDelimiters,
    InvalidYaml(serde_yaml::Error),
    EmptyTitle,
    EmptyAuthorName,
}

impl std::fmt::Display for PaperFrontMatterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingDelimiters => f.write_str("Expected YAML front matter between --- lines"),
            Self::InvalidYaml(error) => write!(f, "{error}"),
            Self::EmptyTitle => f.write_str("title must not be blank"),
            Self::EmptyAuthorName => f.write_str("authors entries must have a nonblank name"),
        }
    }
}

impl std::error::Error for PaperFrontMatterError {}

/// Return the YAML front matter and the unmodified Markdown after its closing delimiter.
pub fn split_front_matter(markdown: &str) -> Option<(&str, &str)> {
    let body = markdown.strip_prefix('\u{feff}').unwrap_or(markdown);
    let rest = body
        .strip_prefix("---\n")
        .or_else(|| body.strip_prefix("---\r\n"))?;
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed == "---" || trimmed == "..." {
            return Some((&rest[..offset], &rest[offset + line.len()..]));
        }
        offset += line.len();
    }
    None
}

/// Parse the front matter and return the unmodified Markdown following its closing delimiter.
pub fn parse_manuscript(markdown: &str) -> Result<(PaperFrontMatter, &str), PaperFrontMatterError> {
    let (yaml, body) =
        split_front_matter(markdown).ok_or(PaperFrontMatterError::MissingDelimiters)?;
    let front: PaperFrontMatter =
        serde_yaml::from_str(yaml).map_err(PaperFrontMatterError::InvalidYaml)?;
    if front.title.trim().is_empty() {
        return Err(PaperFrontMatterError::EmptyTitle);
    }
    if front
        .authors
        .iter()
        .any(|author| author.name.trim().is_empty())
    {
        return Err(PaperFrontMatterError::EmptyAuthorName);
    }
    Ok((front, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_markdown_after_the_front_matter() {
        let (front, body) = parse_manuscript(
            "---\r\ntitle: 논문\r\nauthors: [{name: 저자, corresponding: true}]\r\n---\r\n# 본문\r\n",
        )
        .unwrap();
        assert_eq!(front.title, "논문");
        assert!(front.authors[0].corresponding);
        assert_eq!(body, "# 본문\r\n");
    }

    #[test]
    fn rejects_unknown_and_missing_keys() {
        for yaml in [
            "title_en: Only English",
            "title: Paper\ntitel: Typo",
            "title: Paper\nauthors: [{name: Author, instution: Typo}]",
            "title: Paper\nheader: {issue: Typo}",
            "title: Paper\nauthors: [{email: mail@example.invalid}]",
        ] {
            let error = parse_manuscript(&format!("---\n{yaml}\n---\n")).unwrap_err();
            assert!(
                matches!(error, PaperFrontMatterError::InvalidYaml(_)),
                "{error}"
            );
        }
    }
}
