//! Cross-references (`%xrf`, OWPML `CROSSREF`) to tables, pictures and equations (#831).

use crate::control::GenericControl;

/// The target of a cross-reference (`%xrf`): the Command string
/// `?#<object id>;<kind>;<content>;<hyperlink>;0;` measured in genuine Hancom files (#831), the same
/// in HWP 5.0 and HWPX.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CrossRef {
    /// The object's id: the HWPX object `id`, equal to the HWP 5.0 object instance id.
    pub object_id: u32,
    /// 0 table, 1 picture, 2 equation.
    pub kind: u32,
    /// 0 page, 1 number, 2 caption text, 3 above/below.
    pub content: u32,
    /// Whether the reference is also a hyperlink to its object.
    pub hyperlink: bool,
}

impl CrossRef {
    /// Parses a cross-reference Command. `None` for a Command in any other shape, which the
    /// writers then keep as it is.
    pub fn parse(command: &str) -> Option<Self> {
        let rest = command.strip_prefix("?#")?;
        let mut parts = rest.split(';');
        let mut next = || parts.next()?.parse::<u32>().ok();
        let object_id = next()?;
        let kind = next()?;
        let content = next()?;
        let hyperlink = next()?;
        Some(Self {
            object_id,
            kind,
            content,
            hyperlink: hyperlink != 0,
        })
    }

    /// The Command with `object_id` in place of the stored id, keeping every other value.
    pub fn command_with_object_id(command: &str, object_id: u32) -> Option<String> {
        Self::parse(command)?;
        let rest = command.strip_prefix("?#")?;
        let tail = &rest[rest.find(';')?..];
        Some(format!("?#{object_id}{tail}"))
    }

    /// The OWPML `RefType` parameter Hancom writes for this kind.
    pub fn owpml_ref_type(&self) -> Option<&'static str> {
        match self.kind {
            0 => Some("TARGET_TABLE"),
            1 => Some("TARGET_PICTURE"),
            2 => Some("TARGET_EQUATION"),
            _ => None,
        }
    }

    /// The OWPML `RefContentType` parameter Hancom writes for this content.
    pub fn owpml_content_type(&self) -> Option<&'static str> {
        match self.content {
            0 => Some("OBJECT_TYPE_PAGE"),
            1 => Some("OBJECT_TYPE_NUMBER"),
            2 => Some("OBJECT_TYPE_CONTENTS"),
            3 => Some("OBJECT_TYPE_UPDOWNPOS"),
            _ => None,
        }
    }
}

/// The cross-reference a `%xrf` field control holds, read from its Command. `None` for any
/// other control or a Command in another shape.
pub fn cross_reference(g: &GenericControl) -> Option<CrossRef> {
    if g.ctrl_id != *b"%xrf" {
        return None;
    }
    CrossRef::parse(&crate::memo::field_command(&g.data)?)
}
