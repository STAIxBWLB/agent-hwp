//! Edits document properties in the stored `Contents/content.hpf` (#694).
//!
//! The model reader is tolerant: it skips forms it doesn't know and keeps one of several
//! duplicates. A caller that must not leave a value behind can't rely on it. This module accepts
//! only the form measured in files saved by Hancom (and written by this crate) and changes nothing
//! but the edited values.

use hwp_model::Metadata;

use crate::write::templates::esc;

const PART: &str = "Contents/content.hpf";
const DECLARATION: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes" ?>"#;
const NAMESPACE: &str = r#" xmlns:opf="http://www.idpf.org/2007/opf/""#;
/// Each property: its start tag without the end, and its end tag. The longer title form is first.
const PROPERTIES: [(&str, &str, &str); 11] = [
    (
        "title",
        r#"<opf:title xml:space="preserve""#,
        "</opf:title>",
    ),
    ("title", "<opf:title", "</opf:title>"),
    ("language", "<opf:language", "</opf:language>"),
    (
        "creator",
        r#"<opf:meta name="creator" content="text""#,
        "</opf:meta>",
    ),
    (
        "subject",
        r#"<opf:meta name="subject" content="text""#,
        "</opf:meta>",
    ),
    (
        "description",
        r#"<opf:meta name="description" content="text""#,
        "</opf:meta>",
    ),
    (
        "lastsaveby",
        r#"<opf:meta name="lastsaveby" content="text""#,
        "</opf:meta>",
    ),
    (
        "CreatedDate",
        r#"<opf:meta name="CreatedDate" content="text""#,
        "</opf:meta>",
    ),
    (
        "ModifiedDate",
        r#"<opf:meta name="ModifiedDate" content="text""#,
        "</opf:meta>",
    ),
    (
        "date",
        r#"<opf:meta name="date" content="text""#,
        "</opf:meta>",
    ),
    (
        "keyword",
        r#"<opf:meta name="keyword" content="text""#,
        "</opf:meta>",
    ),
];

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
    let mut found: Vec<(&str, &str, &str, &str)> = Vec::new();
    while !block.is_empty() {
        let (name, open, close, after) = PROPERTIES.iter().find_map(|(name, open, close)| {
            Some((*name, *open, *close, block.strip_prefix(*open)?))
        })?;
        let (value, next) = if let Some(next) = after.strip_prefix("/>") {
            ("", next)
        } else {
            let text = after.strip_prefix('>')?;
            let (value, next) = text.split_at(text.find('<')?);
            (value, next.strip_prefix(close)?)
        };
        if found.iter().any(|(seen, ..)| *seen == name) {
            return None;
        }
        let text = quick_xml::escape::unescape(value).ok()?;
        if let Some(slot) = field(&mut before, name) {
            *slot = Some(text.into_owned()).filter(|text| !text.is_empty());
        }
        found.push((name, open, close, &block[..block.len() - next.len()]));
        block = next;
    }

    let mut after = before.clone();
    edit(&mut after);
    let mut out = format!("{head}<opf:metadata>");
    for (name, open, close, stored) in found {
        let new = field(&mut after, name).map(|slot| slot.take());
        if new == field(&mut before, name).map(|slot| slot.take()) {
            out.push_str(stored);
            continue;
        }
        out.push_str(open);
        match new.flatten().filter(|value| !value.is_empty()) {
            Some(value) => {
                out.push('>');
                out.push_str(&esc(&value));
                out.push_str(close);
            }
            None => out.push_str("/>"),
        }
    }
    out.push_str("</opf:metadata>");
    out.push_str(tail);
    Some(out.into_bytes())
}

/// True when `head` is only the XML declaration and the `opf:package` start tag, which binds the
/// `opf` prefix. The metadata is then the package's first child. A single quote is refused so that
/// the binding can't be text inside another attribute's value.
fn is_package_start(head: &str) -> bool {
    head.strip_prefix(DECLARATION)
        .and_then(|rest| rest.strip_prefix("<opf:package"))
        .and_then(|rest| rest.strip_suffix('>'))
        .is_some_and(|attributes| {
            attributes.contains(NAMESPACE)
                && !attributes.ends_with('/')
                && !attributes.contains(['<', '>', '\''])
        })
}

/// True when `tail` is only the manifest, the spine and the end of the package. This excludes
/// text, comments, CDATA, processing instructions and any other element, such as a second
/// metadata element.
fn is_rest_of_package(tail: &str) -> bool {
    tail.strip_prefix("<opf:manifest>")
        .and_then(|rest| rest.strip_suffix("</opf:spine></opf:package>"))
        .and_then(|rest| rest.split_once("</opf:manifest><opf:spine>"))
        .is_some_and(|(items, references)| {
            only_empty_tags(items, "opf:item ") && only_empty_tags(references, "opf:itemref ")
        })
}

/// True when `xml` is only self-closed tags that start with `name`, with nothing between them.
fn only_empty_tags(xml: &str, name: &str) -> bool {
    xml.is_empty()
        || xml
            .strip_prefix('<')
            .and_then(|rest| rest.strip_suffix("/>"))
            .is_some_and(|tags| {
                tags.split("/><")
                    .all(|tag| tag.starts_with(name) && !tag.contains(['<', '>']))
            })
}

/// True when `META-INF/container.xml` names `Contents/content.hpf` as its only package document,
/// and every other root file is one that Hancom saves. Any element other than
/// `container/rootfiles/rootfile` in the OCF namespace is refused.
pub fn is_only_package_document(container: &[u8]) -> bool {
    use quick_xml::events::Event;
    use quick_xml::name::ResolveResult;
    const OCF: &str = "urn:oasis:names:tc:opendocument:xmlns:container";
    const LEVELS: [&str; 3] = ["container", "rootfiles", "rootfile"];
    let mut reader = quick_xml::NsReader::from_reader(container);
    let mut buffer = Vec::new();
    let (mut depth, mut roots, mut packages) = (0, 0, 0);
    loop {
        let Ok((namespace, event)) = reader.read_resolved_event_into(&mut buffer) else {
            return false;
        };
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                let known = LEVELS.get(depth) == Some(&e.local_name().as_ref());
                if !known || !matches!(namespace, ResolveResult::Bound(ns) if ns.as_ref() == OCF) {
                    return false;
                }
                roots += usize::from(depth == 0);
                if depth == 2 {
                    let get = |name: &str| {
                        e.try_get_attribute(name)
                            .ok()
                            .flatten()
                            .map(|a| a.value.as_ref().to_owned())
                    };
                    match (get("full-path").as_deref(), get("media-type").as_deref()) {
                        (Some(PART), Some("application/hwpml-package+xml")) => packages += 1,
                        (Some("Preview/PrvText.txt"), Some("text/plain"))
                        | (Some("META-INF/container.rdf"), Some("application/rdf+xml")) => {}
                        _ => return false,
                    }
                }
                depth += usize::from(matches!(event, Event::Start(_)));
            }
            Event::End(_) => depth -= 1,
            Event::Eof => return depth == 0 && roots == 1 && packages == 1,
            _ => {}
        }
        buffer.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAIL: &str = r#"<opf:manifest><opf:item id="header" href="Contents/header.xml" media-type="application/xml"/></opf:manifest><opf:spine><opf:itemref idref="header" linear="yes"/></opf:spine></opf:package>"#;

    fn part(block: &str) -> String {
        format!(
            r#"{DECLARATION}<opf:package xmlns:opf="http://www.idpf.org/2007/opf/" version="" unique-identifier="" id=""><opf:metadata>{block}</opf:metadata>{TAIL}"#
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
        ]
        .concat();
        let title = r#"<opf:title xml:space="preserve"> "#;
        let input = part(&format!(
            "{title}a&#64;b &lt;</opf:title><opf:language>en</opf:language>{}{}{kept}",
            meta("creator", "A&amp;B"),
            meta("lastsaveby", "C"),
        ));
        let expected = part(&format!(
            r#"{title}*** &lt;</opf:title><opf:language>en</opf:language><opf:meta name="creator" content="text"/><opf:meta name="lastsaveby" content="text"/>{kept}"#
        ));
        assert_eq!(clear(&input), Some(expected.clone()));
        assert_eq!(clear(&expected), Some(expected));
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
            (DECLARATION, format!("{DECLARATION}<!DOCTYPE a>")),
            ("2007/opf/", "2007/other/".to_string()),
            (TAIL, format!("<{TAIL}")),
            (TAIL, TAIL.replace("/><", "/><<")),
            (TAIL, TAIL.replace("/>", "></opf:item>")),
            (
                r#" xmlns:opf="http://www.idpf.org/2007/opf/""#,
                r#" xmlns:opf="urn:x" a=' xmlns:opf="http://www.idpf.org/2007/opf/"'"#.to_string(),
            ),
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
        let root = |path: &str, kind: &str| {
            format!(r#"<ocf:rootfile full-path="{path}" media-type="{kind}"/>"#)
        };
        let package = root(PART, "application/hwpml-package+xml");
        let preview = root("Preview/PrvText.txt", "text/plain");
        const OCF: &str = "urn:oasis:names:tc:opendocument:xmlns:container";
        let document = |namespace: &str, files: &str| {
            format!(
                r#"<ocf:container xmlns:ocf="{namespace}"><ocf:rootfiles>{files}</ocf:rootfiles></ocf:container>"#
            )
        };
        let check = |files: &str| is_only_package_document(document(OCF, files).as_bytes());
        assert!(check(&format!("{package}{preview}")));
        assert!(!check(&preview));
        assert!(!check(&format!("{package}{package}")));
        let other = root("Contents/other.hpf", "application/hwpml-package+xml");
        assert!(!check(&other));
        assert!(!check(&format!("{package}{other}")));
        assert!(!check(&format!("<ocf:other>{package}</ocf:other>")));
        assert!(!check(&package.replace("ocf:", "x:")));
        assert!(!is_only_package_document(
            document("urn:other", &package).as_bytes()
        ));
        let twice = document(OCF, &package) + &document(OCF, "");
        assert!(!is_only_package_document(twice.as_bytes()));
        assert!(!is_only_package_document(
            document(OCF, &package)
                .trim_end_matches("</ocf:container>")
                .as_bytes()
        ));
    }
}
