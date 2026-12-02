//! Format-independent evidence for the document rewrite gate.

/// Stable, non-localized codes for known and unclassified protection signals.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Protection {
    pub reasons: Vec<&'static str>,
    pub unclassified: Vec<&'static str>,
}

impl Protection {
    pub fn writable(&self) -> bool {
        self.reasons.is_empty() && self.unclassified.is_empty()
    }
}
