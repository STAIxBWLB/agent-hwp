//! The separate record disambiguates authored brackets without changing a document.
use anyhow::Context as _;
use hwp_convert::from_markdown::{CaptionKind, WrittenCaption};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

const CONTRACT: &str = "paper-captions-v1";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    contract: String,
    captions: Vec<WrittenCaption>,
}

pub(super) fn beside(document: &Path) -> PathBuf {
    let mut name = document.as_os_str().to_owned();
    name.push(".captions.json");
    name.into()
}

impl Record {
    pub(super) fn new(captions: Vec<WrittenCaption>) -> Self {
        Self {
            contract: CONTRACT.to_owned(),
            captions,
        }
    }

    pub(super) fn read(path: &Path) -> anyhow::Result<Self> {
        anyhow::ensure!(path.is_file(), "일반 파일을 지정하세요");
        let record: Self = serde_json::from_slice(&fs::read(path)?)?;
        anyhow::ensure!(
            record.contract == CONTRACT,
            "paper-captions-v1 파일을 지정하세요"
        );
        anyhow::ensure!(
            record.captions.iter().all(|c| c
                .caption_en
                .as_ref()
                .is_none_or(|s| !s.is_empty() && s.trim() == s)),
            "빈 영문 캡션은 null로 지정하세요"
        );
        Ok(record)
    }

    pub(super) fn stage(&self, destination: &Path, stage: &Path) -> anyhow::Result<()> {
        if destination.try_exists()? {
            Self::read(destination).with_context(|| {
                format!(
                    "{} 파일이 paper-captions-v1 형식이 아닙니다. 파일을 옮기거나 다른 출력 이름을 지정하세요",
                    destination.display()
                )
            })?;
        }
        fs::write(stage, serde_json::to_vec_pretty(self)?).with_context(|| {
            format!(
                "캡션 기록을 쓸 수 없습니다. {} 경로와 쓰기 권한을 확인하세요",
                destination.display()
            )
        })
    }
}

#[derive(Default)]
pub(super) struct Lookup {
    // Conflicting translations for the same printed text stay ambiguous.
    entries: BTreeMap<(CaptionKind, String), Option<String>>,
    pub(super) inferred: usize,
}

impl From<Record> for Lookup {
    fn from(record: Record) -> Self {
        let mut entries = BTreeMap::new();
        let mut ambiguous = std::collections::BTreeSet::new();
        for c in record.captions {
            let key = (c.kind, c.text);
            if entries
                .get(&key)
                .is_some_and(|previous| previous != &c.caption_en)
            {
                ambiguous.insert(key);
            } else {
                entries.insert(key, c.caption_en);
            }
        }
        for key in ambiguous {
            entries.remove(&key);
        }
        Self {
            entries,
            inferred: 0,
        }
    }
}

impl Lookup {
    pub(super) fn get(&self, kind: CaptionKind, text: &str) -> Option<&Option<String>> {
        self.entries.get(&(kind, text.to_owned()))
    }
}
