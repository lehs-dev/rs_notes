// SPDX-License-Identifier: GPL-3.0-or-later
//! Asynchronous clipboard reading. Only plain UTF-8 and Markdown are
//! accepted; HTML, file lists, and remote content are never interpreted.

use gtk::prelude::*;
use notes_core::{
    api::{EditorSessionId, ErrorCode},
    editor::{EditorSnapshot, Selection},
};

const LIMIT: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy)]
pub(crate) enum PasteMode {
    Standard,
    Markdown,
    Plain,
}

pub(crate) struct Ticket {
    pub(crate) session: EditorSessionId,
    pub(crate) selection: Selection,
}

impl Ticket {
    pub(crate) fn new(
        session: EditorSessionId,
        snapshot: &EditorSnapshot,
        anchor: i32,
        focus: i32,
    ) -> Option<Self> {
        Some(Self {
            session,
            selection: super::selection(snapshot, anchor, focus)?,
        })
    }

    pub(crate) fn matches(
        &self,
        session: EditorSessionId,
        snapshot: &EditorSnapshot,
        anchor: i32,
        focus: i32,
    ) -> bool {
        self.session == session && super::selection(snapshot, anchor, focus) == Some(self.selection)
    }
}

pub(crate) async fn read(
    clipboard: gtk::gdk::Clipboard,
    mode: PasteMode,
) -> Result<(String, bool), ErrorCode> {
    let priority = gtk::glib::Priority::DEFAULT;
    let prefer_markdown =
        !matches!(mode, PasteMode::Plain) && clipboard.formats().contain_mime_type("text/markdown");
    if prefer_markdown {
        let (stream, mime) = clipboard
            .read_future(&["text/markdown"], priority)
            .await
            .map_err(|_| ErrorCode::IoFailure)?;
        if mime.as_str() != "text/markdown" {
            return Err(ErrorCode::InvalidFormat);
        }
        let mut bytes = Vec::new();
        loop {
            let chunk = stream
                .read_bytes_future(64 * 1024, priority)
                .await
                .map_err(|_| ErrorCode::IoFailure)?;
            if chunk.is_empty() {
                break;
            }
            if bytes.len().saturating_add(chunk.len()) > LIMIT {
                return Err(ErrorCode::InvalidInput);
            }
            bytes.extend_from_slice(chunk.as_ref());
        }
        return String::from_utf8(bytes)
            .map(|text| (text, true))
            .map_err(|_| ErrorCode::InvalidFormat);
    }
    let text = clipboard
        .read_text_future()
        .await
        .map_err(|_| ErrorCode::IoFailure)?
        .ok_or(ErrorCode::InvalidFormat)?;
    if text.len() > LIMIT {
        return Err(ErrorCode::InvalidInput);
    }
    Ok((text.to_string(), matches!(mode, PasteMode::Markdown)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use notes_core::{api::EditorMode, editor::EditorSession};

    #[test]
    fn clipboard_ticket_expires_on_mode_selection_or_session_change() {
        let id = EditorSessionId::generate().unwrap();
        let mut editor = EditorSession::open("**đ😀**".into(), EditorMode::Rich)
            .ok()
            .unwrap();
        let snapshot = editor.snapshot();
        let ticket = Ticket::new(id, &snapshot, 0, 2).unwrap();
        assert!(ticket.matches(id, &snapshot, 0, 2));
        assert!(!ticket.matches(id, &snapshot, 0, 1));
        assert!(!ticket.matches(EditorSessionId::generate().unwrap(), &snapshot, 0, 2));
        let source = editor.set_mode(EditorMode::Source).ok().unwrap().snapshot;
        assert!(!ticket.matches(id, &source, 0, 2));
    }
}
