// SPDX-License-Identifier: GPL-3.0-or-later
//! Only owned core DTOs cross the bridge thread. GLib polls this mailbox
//! without waiting; neither startup nor recv/join occurs on GTK callbacks.

use notes_core::{CoreHandle, api::*, start_core};
use std::{io, sync::mpsc, thread};

enum Wire {
    Ready(CoreHandle),
    Message(Box<CoreMessage>),
    StartupFailed(CoreError),
    Closed(ReceiveError),
}

pub(crate) enum Notice {
    Ready,
    Message(Box<CoreMessage>),
    Failed(ErrorCode),
    Closed,
}

pub(crate) struct Bridge {
    inbox: mpsc::Receiver<Wire>,
    handle: Option<CoreHandle>,
    next_id: RequestId,
    terminal: bool,
}

impl Bridge {
    pub(crate) fn start() -> io::Result<Self> {
        let (tx, inbox) = mpsc::channel();
        thread::Builder::new()
            .name("rs-notes-gtk-bridge".into())
            .spawn(move || match start_core(CoreConfig::default()) {
                Ok(connection) => {
                    let mut messages = connection.messages;
                    if tx.send(Wire::Ready(connection.handle)).is_err() {
                        return;
                    }
                    loop {
                        match messages.recv() {
                            Ok(message) => {
                                if tx.send(Wire::Message(Box::new(message))).is_err() {
                                    return;
                                }
                            }
                            Err(error) => {
                                let _ = tx.send(Wire::Closed(error));
                                return;
                            }
                        }
                    }
                }
                Err(error) => {
                    let _ = tx.send(Wire::StartupFailed(error.error));
                }
            })?;
        Ok(Self {
            inbox,
            handle: None,
            next_id: RequestId::default(),
            terminal: false,
        })
    }

    pub(crate) fn submit(
        &mut self,
        scope: RequestScope,
        command: Command,
    ) -> Result<RequestId, SubmitError> {
        let handle = self.handle.as_ref().ok_or(SubmitError::Closed)?;
        let id = self
            .next_id
            .checked_next()
            .map_err(|_| SubmitError::InvalidRequest)?;
        self.next_id = id;
        handle.try_submit(Request { id, scope, command })?;
        Ok(id)
    }

    /// Bound each main-context dispatch batch; avoid starving native input
    /// when a large number of completions/events arrive together.
    pub(crate) fn poll(&mut self) -> Vec<Notice> {
        let mut notices = Vec::new();
        for _ in 0..32 {
            match self.inbox.try_recv() {
                Ok(Wire::Ready(handle)) => {
                    self.handle = Some(handle);
                    notices.push(Notice::Ready);
                }
                Ok(Wire::Message(message)) => notices.push(Notice::Message(message)),
                Ok(Wire::StartupFailed(error)) => {
                    self.handle = None;
                    self.terminal = true;
                    notices.push(Notice::Failed(error.code));
                }
                Ok(Wire::Closed(error)) => {
                    self.handle = None;
                    self.terminal = true;
                    notices.push(match error {
                        ReceiveError::WorkerFailed => Notice::Failed(ErrorCode::WorkerUnavailable),
                        ReceiveError::Closed => Notice::Closed,
                    });
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.handle = None;
                    if !self.terminal {
                        self.terminal = true;
                        notices.push(Notice::Failed(ErrorCode::WorkerUnavailable));
                    }
                    break;
                }
            }
        }
        notices
    }
}
