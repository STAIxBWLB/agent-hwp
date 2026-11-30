//! Edits document properties in the stored `Contents/content.hpf` (#694).
//!
//! The model reader is tolerant: it skips forms it doesn't know and keeps one of several
//! duplicates. A caller that must not leave a value behind can't rely on it. This module accepts
//! only the form measured in files saved by Hancom (and written by this crate) and changes nothing
//! but the edited values.

use hwp_model::Metadata;

use crate::write::templates::{CONTAINER_XML, FULL_XMLNS, esc};

/// Some files that Hancom appears to have saved don't declare this namespace on the package (#694).
const OPTIONAL_NAMESPACE: &str =
    r#" xmlns:hwpunitchar="http://www.hancom.co.kr/hwpml/2016/HwpUnitChar""#;
/// Some files that Hancom appears to have saved don't list this root file (#694).
const OPTIONAL_ROOT_FILE: &str =
    r#"<ocf:rootfile full-path="META-INF/container.rdf" media-type="application/rdf+xml"/>"#;
/// Files that Hancom appears to have saved have this on some values (#694).
const PRESERVE: &str = r#" xml:space="preserve""#;
const PROPERTIES: [&str; 10] = [
    "title",
    "language",
    "creator",
    "subject",
    "description",
    "lastsaveby",
    "CreatedDate",
    "ModifiedDate",
    "date",
    "keyword",
];

/// A property's start tag, without its end, and its end tag.
fn tags(name: &str) -> (String, String) {
    match name {
        "title" | "language" => (format!("<opf:{name}"), format!("</opf:{name}>")),
        _ => (
            format!(r#"<opf:meta name="{name}" content="text""#),
            "</opf:meta>".to_string(),
        ),
    }
}

/// The text property a stored name maps to. `edit_stored` doesn't offer the others for editing.
fn field<'a>(meta: &'a mut Metadata, name: &str) -> Option<&'a mut Option<String>> {
    Some(match name {
        "title" => &mut meta.title,
        "creator" => &mut meta.author,
        "subject" => &mut meta.subject,
        "description" => &mut meta.description,
        "lastsaveby" => &mut meta.last_saved_by,
        "keyword" => &mut meta.keywords,
        _ => return None,
    })
}

/// Applies `edit` to the text properties in a stored `content.hpf` and returns the new part. Each
/// value is untrimmed, with its character references resolved. A property `edit` doesn't change
/// keeps its stored bytes, and so does the rest of the part. An emptied property becomes a
/// self-closed element, the form Hancom saves for an empty `creator`. A property the part lacks is
/// not added. `None` means that the part isn't in the accepted form, so a value could be stored
/// where `edit` doesn't see it.
pub fn edit_stored(part: &[u8], edit: impl FnOnce(&mut Metadata)) -> Option<Vec<u8>> {
    let xml = std::str::from_utf8(part).ok()?;
    let (head, rest) = xml.split_once("<opf:metadata>")?;
    let (mut block, tail) = rest.split_once("</opf:metadata>")?;
    if !is_package_start(head) || !is_rest_of_package(tail) {
        return None;
    }

    let mut before = Metadata::default();
    let mut found: Vec<(&str, &str, &str)> = Vec::new();
    while !block.is_empty() {
        let (name, (open, close)) = PROPERTIES
            .iter()
            .map(|name| (*name, tags(name)))
            .find(|(_, (open, _))| block.starts_with(open))?;
        let rest = &block[open.len()..];
        let (space, rest) = match rest.strip_prefix(PRESERVE) {
            Some(rest) => (PRESERVE, rest),
            None => ("", rest),
        };
        let (value, next) = if let Some(next) = rest.strip_prefix("/>") {
            ("", next)
        } else {
            let text = rest.strip_prefix('>')?;
            let (value, next) = text.split_at(text.find('<')?);
            (value, next.strip_prefix(&close)?)
        };
        if found.iter().any(|(seen, ..)| *seen == name) {
            return None;
        }
        let text = quick_xml::escape::unescape(value).ok()?;
        if let Some(slot) = field(&mut before, name) {
            *slot = Some(text.into_owned()).filter(|text| !text.is_empty());
        }
        found.push((name, space, &block[..block.len() - next.len()]));
        block = next;
    }

    let mut after = before.clone();
    edit(&mut after);
    let mut out = format!("{head}<opf:metadata>");
    for (name, space, stored) in found {
        let new = field(&mut after, name).map(|slot| slot.take());
        if new == field(&mut before, name).map(|slot| slot.take()) {
            out.push_str(stored);
            continue;
        }
        let (open, close) = tags(name);
        out.push_str(&open);
        match new.flatten().filter(|value| !value.is_empty()) {
            Some(value) => {
                out.push_str(space);
                out.push('>');
                out.push_str(&esc(&value));
                out.push_str(&close);
            }
            None => out.push_str("/>"),
        }
    }
    out.push_str("</opf:metadata>");
    out.push_str(tail);
    Some(out.into_bytes())
}

/// True when `head` is exactly one of the two measured forms: the XML declaration and the
/// `opf:package` start tag, with or without [`OPTIONAL_NAMESPACE`].
fn is_package_start(head: &str) -> bool {
    let package = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes" ?><opf:package {FULL_XMLNS} version="" unique-identifier="" id="">"#
    );
    head == package || head == package.replace(OPTIONAL_NAMESPACE, "")
}

/// True when `tail` is only the manifest, the spine and the end of the package. This excludes
/// text, comments, CDATA, processing instructions and any other element, such as a second
/// metadata element.
fn is_rest_of_package(tail: &str) -> bool {
    tail.strip_prefix("<opf:manifest>")
        .and_then(|rest| rest.strip_suffix("</opf:spine></opf:package>"))
        .and_then(|rest| rest.split_once("</opf:manifest><opf:spine>"))
        .is_some_and(|(items, references)| {
            let item = ["id", "href", "media-type", "isEmbeded", "hashkey"];
            only_empty_tags(items, "<opf:item", &item)
                && only_empty_tags(references, "<opf:itemref", &["idref", "linear"])
        })
}

/// True when `xml` is only self-closed `open` tags with nothing between them. Each may have only
/// `attributes`, in that order.
fn only_empty_tags(mut xml: &str, open: &str, attributes: &[&str]) -> bool {
    while !xml.is_empty() {
        let Some(mut rest) = xml.strip_prefix(open) else {
            return false;
        };
        for name in attributes {
            if let Some(value) = rest.strip_prefix(&format!(r#" {name}=""#)) {
                let Some(end) = value.find(['"', '<']) else {
                    return false;
                };
                let Some(next) = value[end..].strip_prefix('"') else {
                    return false;
                };
                rest = next;
            }
        }
        let Some(next) = rest.strip_prefix("/>") else {
            return false;
        };
        xml = next;
    }
    true
}

/// True when `META-INF/container.xml` is exactly one of the two measured forms, with or without
/// [`OPTIONAL_ROOT_FILE`]. Both name `Contents/content.hpf` as the only package document.
pub fn is_only_package_document(container: &[u8]) -> bool {
    container == CONTAINER_XML.as_bytes()
        || container == CONTAINER_XML.replace(OPTIONAL_ROOT_FILE, "").as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAIL: &str = r#"<opf:manifest><opf:item id="header" href="Contents/header.xml" media-type="application/xml"/></opf:manifest><opf:spine><opf:itemref idref="header" linear="yes"/></opf:spine></opf:package>"#;

    fn part(block: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes" ?><opf:package {FULL_XMLNS} version="" unique-identifier="" id=""><opf:metadata>{block}</opf:metadata>{TAIL}"#
        )
    }

    fn meta(name: &str, value: &str) -> String {
        format!(r#"<opf:meta name="{name}" content="text">{value}</opf:meta>"#)
    }

    fn clear(part: &str) -> Option<String> {
        edit_stored(part.as_bytes(), |meta| {
            meta.author = None;
            meta.last_saved_by = None;
            meta.title = meta.title.take().map(|title| title.replace("a@b", "***"));
        })
        .map(|bytes| String::from_utf8(bytes).unwrap())
    }

    #[test]
    fn only_edited_values_change() {
        let kept = [
            meta("CreatedDate", "2026-01-02T03:04:05.1234567Z"),
            meta("ModifiedDate", "2026-01-02T03:04:05+09:00"),
            meta("date", "2026-01-02"),
            meta("subject", " A &amp; B &#x41; "),
            r#"<opf:meta name="keyword" content="text"></opf:meta>"#.to_string(),
            r#"<opf:meta name="description" content="text" xml:space="preserve"> D </opf:meta>"#
                .to_string(),
        ]
        .concat();
        let title = r#"<opf:title xml:space="preserve"> "#;
        let input = part(&format!(
            "{title}a&#64;b &lt;</opf:title><opf:language>en</opf:language>{}{}{kept}",
            meta("creator", "A&amp;B"),
            r#"<opf:meta name="lastsaveby" content="text" xml:space="preserve"> C</opf:meta>"#,
        ));
        let expected = part(&format!(
            r#"{title}*** &lt;</opf:title><opf:language>en</opf:language><opf:meta name="creator" content="text"/><opf:meta name="lastsaveby" content="text"/>{kept}"#
        ));
        assert_eq!(clear(&input), Some(expected.clone()));
        assert_eq!(clear(&expected), Some(expected.clone()));
        // The other measured package start.
        assert!(input.contains(OPTIONAL_NAMESPACE));
        assert_eq!(
            clear(&input.replace(OPTIONAL_NAMESPACE, "")),
            Some(expected.replace(OPTIONAL_NAMESPACE, ""))
        );
    }

    #[test]
    fn other_forms_are_not_accepted() {
        let ok = meta("creator", "A");
        assert!(clear(&part(&ok)).is_some());
        for block in [
            r#"<opf:meta name="creator" content="A"/>"#.to_string(),
            r#"<opf:meta content="text" name="creator">A</opf:meta>"#.to_string(),
            "<dc:creator>A</dc:creator>".to_string(),
            meta("manager", "A"),
            format!("{ok}{ok}"),
            format!("<opf:title>T</opf:title>{ok}<opf:title/>"),
            format!("A{ok}"),
            format!("{ok} "),
            format!("<!--A-->{ok}"),
            format!("<?a A?>{ok}"),
            meta("creator", "<![CDATA[A]]>"),
            meta("creator", "<b>A</b>"),
            meta("creator", "&custom;"),
            format!("<opf:wrap>{ok}</opf:wrap>"),
        ] {
            assert_eq!(clear(&part(&block)), None, "{block}");
        }
        let good = part(&ok);
        for (from, to) in [
            (TAIL, format!("<opf:metadata>{ok}</opf:metadata>{TAIL}")),
            (TAIL, format!("A{TAIL}")),
            (TAIL, format!("<!--A-->{TAIL}")),
            (TAIL, format!("{TAIL}A")),
            (TAIL, format!("<x:creator>A</x:creator>{TAIL}")),
            ("<opf:package", "<!DOCTYPE a><opf:package".to_string()),
            ("2007/opf/", "2007/other/".to_string()),
            (
                "<opf:package",
                r#"<opf:package xmlns:opf="urn:x""#.to_string(),
            ),
            ("<opf:package", "<opf:packageExtra".to_string()),
            (r#" id="">"#, r#" id="A">"#.to_string()),
            ("?><opf", "?>\r\n<opf".to_string()),
            (TAIL, format!("<{TAIL}")),
            (TAIL, TAIL.replace("/><", "/><<")),
            (TAIL, TAIL.replace("/>", "></opf:item>")),
            (TAIL, TAIL.replace(" href=", " id=")),
            (TAIL, TAIL.replace(" href=", " name=")),
            (TAIL, TAIL.replace("header.xml", "<")),
            (TAIL, TAIL.replace(r#" linear="yes""#, " A")),
        ] {
            assert!(good.contains(from), "{from}");
            assert_eq!(clear(&good.replacen(from, &to, 1)), None, "{to}");
        }
    }

    /// Well-formed parts that hold the known tags, but not where Hancom saves them.
    #[test]
    fn metadata_elsewhere_is_not_accepted() {
        let good = part(&meta("creator", "A"));
        let (head, rest) = good.split_once("<opf:metadata>").unwrap();
        let (block, _) = rest.split_once("</opf:metadata>").unwrap();
        let block = format!("<opf:metadata>{block}</opf:metadata>");
        let nested = format!(
            "{head}{}",
            TAIL.replacen("<opf:manifest>", &format!("<opf:manifest>{block}"), 1)
        );
        // The prefix is bound to the right namespace only on an element before the metadata.
        let rebound = good
            .replacen("http://www.idpf.org/2007/opf/", "urn:other", 1)
            .replacen(
                "<opf:metadata>",
                r#"<opf:item xmlns:opf="http://www.idpf.org/2007/opf/" id="a"/><opf:metadata>"#,
                1,
            );
        for xml in [nested, rebound] {
            assert_eq!(clear(&xml), None, "{xml}");
        }
    }

    #[test]
    fn only_one_package_document_is_accepted() {
        let older = CONTAINER_XML.replace(OPTIONAL_ROOT_FILE, "");
        assert_ne!(older, CONTAINER_XML);
        assert!(is_only_package_document(CONTAINER_XML.as_bytes()));
        assert!(is_only_package_document(older.as_bytes()));
        let other = "<ocf:rootfiles><ocf:rootfile full-path=\"Contents/other.hpf\" media-type=\"application/hwpml-package+xml\"/>";
        for (from, to) in [
            ("Contents/content.hpf", "Contents/other.hpf"),
            ("<ocf:rootfiles>", other),
            ("<ocf:rootfiles>", "<ocf:rootfiles>A"),
            ("<ocf:container", "<!DOCTYPE a><ocf:container"),
        ] {
            assert!(CONTAINER_XML.contains(from), "{from}");
            let changed = CONTAINER_XML.replacen(from, to, 1);
            assert!(!is_only_package_document(changed.as_bytes()), "{to}");
        }
    }
}
