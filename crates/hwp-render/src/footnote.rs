//! Footnote and endnote collection in anchor order.
//!
//! The anchor's ExtCtrl points to a generic control whose paragraph lists hold the note.

use std::collections::HashMap;

use hwp_model::{Control, GenericControl, HwpChar, Paragraph};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NoteKind {
    Foot,
    End,
}

/// A note with its section-local number and enclosing body object, if any.
pub struct Note<'a> {
    pub kind: NoteKind,
    pub number: u32,
    pub content: &'a GenericControl,
    body_object: Option<&'a Control>,
}

/// Classify generic note controls.
fn note_kind(g: &GenericControl) -> Option<NoteKind> {
    match &g.ctrl_id {
        b"fn  " => Some(NoteKind::Foot),
        b"en  " => Some(NoteKind::End),
        _ => None,
    }
}

/// Native HWP uses a gso text list, while HWPX rectangles keep their own control ID.
pub(crate) fn is_text_box(control: &GenericControl) -> bool {
    !control.paragraph_lists.is_empty()
        && (control.ctrl_id == *b"gso "
            || (control.ctrl_id == *b"rect"
                && control
                    .gso_shapes
                    .iter()
                    .any(|shape| shape.kind == hwp_model::ShapeKind::Rect)))
}

/// Number footnotes and endnotes separately in depth-first anchor order (#677).
pub fn collect_notes(paras: &[Paragraph]) -> Vec<Note<'_>> {
    let mut notes = Vec::new();
    collect_in_paragraphs(paras, None, &mut [0; 2], &mut notes);
    notes
}

fn collect_in_paragraphs<'a>(
    paras: &'a [Paragraph],
    body_object: Option<&'a Control>,
    numbers: &mut [u32; 2],
    notes: &mut Vec<Note<'a>>,
) {
    for para in paras {
        for ch in &para.chars {
            let HwpChar::ExtCtrl {
                ctrl_index: Some(ci),
                ..
            } = ch
            else {
                continue;
            };
            let Some(control) = para.controls.get(*ci as usize) else {
                continue;
            };
            let enclosing = body_object.or(Some(control));
            match control {
                Control::Table(table) => {
                    let mut cells: Vec<_> = table.cells.iter().collect();
                    cells.sort_by_key(|cell| (cell.row, cell.col));
                    for cell in cells {
                        collect_in_paragraphs(&cell.paragraphs, enclosing, numbers, notes);
                    }
                }
                Control::Generic(g) => {
                    if let Some(kind) = note_kind(g) {
                        let number = &mut numbers[usize::from(kind == NoteKind::End)];
                        *number += 1;
                        notes.push(Note {
                            kind,
                            number: *number,
                            content: g,
                            body_object,
                        });
                    } else if is_text_box(g) {
                        for list in &g.paragraph_lists {
                            collect_in_paragraphs(&list.paragraphs, enclosing, numbers, notes);
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

/// Whether any note, footnote or endnote, sits inside the top-level `object`.
pub fn object_has_notes(notes: &[Note<'_>], object: &Control) -> bool {
    notes.iter().any(|note| {
        note.body_object
            .is_some_and(|owner| std::ptr::eq(owner, object))
    })
}

/// Footnotes attached to the top-level object that owns their pagination.
pub fn object_footnotes<'a, 'n>(
    notes: &'a [Note<'n>],
    object: &Control,
) -> impl Iterator<Item = &'a Note<'n>> {
    notes.iter().filter(move |note| {
        note.kind == NoteKind::Foot
            && note
                .body_object
                .is_some_and(|owner| std::ptr::eq(owner, object))
    })
}

/// The paragraph's display numbers keyed by control index.
pub fn para_marks(notes: &[Note], para: &Paragraph) -> HashMap<u32, u32> {
    let mut marks = HashMap::new();
    for (ci, ctrl) in para.controls.iter().enumerate() {
        if let Control::Generic(g) = ctrl
            && let Some(n) = notes.iter().find(|n| std::ptr::eq(n.content, g))
        {
            marks.insert(ci as u32, n.number);
        }
    }
    marks
}

/// The notes anchored directly in this paragraph, in anchor order.
///
/// Each entry carries the WCHAR offset of its anchor, measured the same way a placed glyph
/// run's `start_wchar` is. A caller that breaks a page in the middle of a paragraph - the
/// fallback layout band (#282) - needs it to decide which side of the break a note goes to.
pub fn para_notes<'a, 'n>(notes: &'a [Note<'n>], para: &Paragraph) -> Vec<(u32, &'a Note<'n>)> {
    let mut out = Vec::new();
    let mut at = 0u32;
    for ch in &para.chars {
        if let HwpChar::ExtCtrl {
            ctrl_index: Some(ci),
            ..
        } = ch
            && let Some(Control::Generic(g)) = para.controls.get(*ci as usize)
            && let Some(n) = notes.iter().find(|n| std::ptr::eq(n.content, g))
        {
            out.push((at, n));
        }
        at += ch.wchar_width();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use hwp_model::Paragraph;

    fn generic(id: &[u8; 4]) -> GenericControl {
        GenericControl {
            ctrl_id: *id,
            data: Vec::new(),
            paragraph_lists: Vec::new(),
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: Vec::new(),
            equation: None,
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        }
    }

    fn anchor(ci: u32) -> HwpChar {
        HwpChar::ExtCtrl {
            code: 17,
            ctrl_id: *b"fn  ",
            payload: vec![0; 12],
            ctrl_index: Some(ci),
        }
    }

    /// Footnotes and endnotes are numbered separately in body anchor order.
    #[test]
    fn notes_are_numbered_by_kind_in_anchor_order() {
        let para = Paragraph {
            controls: vec![
                Control::Generic(generic(b"fn  ")),
                Control::Generic(generic(b"en  ")),
                Control::Generic(generic(b"fn  ")),
            ],
            chars: vec![
                HwpChar::Text('가'),
                anchor(0), // Footnote 1.
                HwpChar::Text('나'),
                anchor(1), // Endnote 1.
                anchor(2), // Footnote 2.
            ],
            ..Paragraph::default()
        };
        let notes = collect_notes(std::slice::from_ref(&para));
        assert_eq!(notes.len(), 3);
        assert_eq!((notes[0].kind, notes[0].number), (NoteKind::Foot, 1));
        assert_eq!((notes[1].kind, notes[1].number), (NoteKind::End, 1));
        assert_eq!((notes[2].kind, notes[2].number), (NoteKind::Foot, 2));

        // Body markers map control indices to display numbers.
        let marks = para_marks(&notes, &para);
        assert_eq!(marks.get(&0), Some(&1)); // Footnote 1.
        assert_eq!(marks.get(&1), Some(&1)); // Endnote 1.
        assert_eq!(marks.get(&2), Some(&2)); // Footnote 2.

        // All three notes are returned with the WCHAR offset of each anchor.
        let anchored = para_notes(&notes, &para);
        assert_eq!(anchored.len(), 3);
        assert_eq!(
            anchored.iter().map(|&(at, _)| at).collect::<Vec<_>>(),
            vec![1, 10, 18]
        );
    }

    /// A paragraph without notes returns no markers.
    #[test]
    fn paragraph_without_notes_returns_no_markers() {
        let para = Paragraph {
            chars: vec![HwpChar::Text('가'), HwpChar::Text('나')],
            ..Paragraph::default()
        };
        assert!(collect_notes(std::slice::from_ref(&para)).is_empty());
        assert!(para_marks(&[], &para).is_empty());
    }
}
