// SPDX-License-Identifier: GPL-3.0-or-later
//! Serialized headless worker; only owned DTOs cross the channel.
mod admission;
mod dispatch;
mod tokens;

use crate::{api::*, storage::paths::XdgPaths};
pub use admission::CoreHandle;
use admission::{Next, Shared};
use dispatch::Worker;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, mpsc},
    thread,
};

pub struct CoreConnection {
    pub handle: CoreHandle,
    pub messages: CoreReceiver,
}

pub struct CoreReceiver {
    rx: mpsc::Receiver<CoreMessage>,
    shared: Arc<Shared>,
}

impl CoreReceiver {
    fn disconnected(&self) -> ReceiveError {
        if self.shared.phase() == RuntimeState::Failed {
            ReceiveError::WorkerFailed
        } else {
            ReceiveError::Closed
        }
    }

    pub fn recv(&mut self) -> Result<CoreMessage, ReceiveError> {
        self.rx.recv().map_err(|_| self.disconnected())
    }

    pub fn try_recv(&mut self) -> Result<Option<CoreMessage>, ReceiveError> {
        match self.rx.try_recv() {
            Ok(message) => Ok(Some(message)),
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => Err(self.disconnected()),
        }
    }
}

/// Start on a bridge/background thread, not the GTK main loop. Only a
/// startup handshake blocks; ordinary submission never waits for capacity.
pub fn start_core(config: CoreConfig) -> Result<CoreConnection, StartupError> {
    let paths = XdgPaths::from_env().map_err(|error| StartupError { error })?;
    start_with_paths(config, paths)
}

fn start_with_paths(config: CoreConfig, paths: XdgPaths) -> Result<CoreConnection, StartupError> {
    let shared = Shared::new(config.queue_capacity.get());
    let handle = CoreHandle::new(shared.clone());
    let (tx, rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::sync_channel(1);
    let worker_shared = shared.clone();
    thread::Builder::new()
        .name("rs-notes-core".into())
        .spawn(move || {
            let result = catch_unwind(AssertUnwindSafe(|| match Worker::compose(paths) {
                Ok(worker) => {
                    if ready_tx.send(Ok(())).is_ok() {
                        run(worker, &worker_shared, &tx);
                    }
                }
                Err(error) => {
                    worker_shared.finish(RuntimeState::Failed);
                    let _ = ready_tx.send(Err(StartupError { error }));
                }
            }));
            if result.is_err() {
                worker_shared.finish(RuntimeState::Failed);
                // Disconnect is the authoritative fatal signal. Do not
                // fabricate a terminal outcome for an in-flight mutation.
            }
        })
        .map_err(|error| StartupError {
            error: CoreError::from_io(&error, Effect::NoChange),
        })?;
    ready_rx.recv().map_err(|_| StartupError {
        error: dispatch::error(ErrorCode::WorkerUnavailable),
    })??;
    Ok(CoreConnection {
        handle,
        messages: CoreReceiver { rx, shared },
    })
}

fn event(
    tx: &mpsc::Sender<CoreMessage>,
    sequence: &mut u64,
    epoch: Option<LibraryEpoch>,
    kind: EventKind,
) {
    if let Some(next) = sequence.checked_add(1) {
        *sequence = next;
        let _ = tx.send(CoreMessage::Event(CoreEvent {
            epoch,
            sequence: next,
            kind,
        }));
    }
}

fn operation_event(
    tx: &mpsc::Sender<CoreMessage>,
    sequence: &mut u64,
    epoch: Option<LibraryEpoch>,
    report: &OperationReport,
) {
    if report.state == OperationState::RecoveryRequired {
        event(
            tx,
            sequence,
            epoch,
            EventKind::RecoveryRequired {
                operation_id: report.operation_id,
                affected: report.pending.clone(),
            },
        );
    }
}

fn run(mut worker: Worker, shared: &Shared, tx: &mpsc::Sender<CoreMessage>) {
    let mut sequence = 0;
    loop {
        let previous = worker.generation();
        let previous_status = worker.status();
        match shared.next(worker.maintenance_delay()) {
            Next::Closed => {
                let result = worker.shutdown();
                shared.finish(if result.is_ok() {
                    RuntimeState::Stopped
                } else {
                    RuntimeState::Failed
                });
                return;
            }
            Next::Maintenance => {
                if let Some(result) = worker.maintenance() {
                    match result {
                        Ok(receipt) => {
                            operation_event(tx, &mut sequence, worker.epoch(), &receipt.value)
                        }
                        Err(error) => {
                            if let Some(op) = error.context.operation_id {
                                event(
                                    tx,
                                    &mut sequence,
                                    worker.epoch(),
                                    EventKind::RecoveryRequired {
                                        operation_id: op,
                                        affected: Vec::new(),
                                    },
                                );
                            }
                        }
                    }
                }
            }
            Next::Request(work) => {
                let Request { id, scope, command } = work.request;
                if matches!(command, Command::Shutdown) {
                    let outcome = worker.shutdown().map(|()| Reply::Stopped);
                    shared.finish(if outcome.is_ok() {
                        RuntimeState::Stopped
                    } else {
                        RuntimeState::Failed
                    });
                    let _ = tx.send(CoreMessage::Completed(Completion {
                        id,
                        request_scope: scope,
                        outcome,
                    }));
                    return;
                }
                let outcome = if work.canceled {
                    Err(dispatch::error(ErrorCode::Canceled))
                } else {
                    worker.dispatch(scope, command)
                };
                match &outcome {
                    Ok(Reply::LibraryOpened(info, _)) => event(
                        tx,
                        &mut sequence,
                        worker.epoch(),
                        EventKind::LibraryChanged(info.clone()),
                    ),
                    Ok(Reply::Operation(receipt)) => {
                        operation_event(tx, &mut sequence, worker.epoch(), &receipt.value)
                    }
                    Err(error) if error.effect != Effect::NoChange => {
                        if let Some(op) = error.context.operation_id {
                            event(
                                tx,
                                &mut sequence,
                                worker.epoch(),
                                EventKind::RecoveryRequired {
                                    operation_id: op,
                                    affected: Vec::new(),
                                },
                            );
                        }
                    }
                    _ => {}
                }
                let _ = tx.send(CoreMessage::Completed(Completion {
                    id,
                    request_scope: scope,
                    outcome,
                }));
            }
        }
        if previous != worker.generation() {
            event(
                tx,
                &mut sequence,
                worker.epoch(),
                EventKind::CatalogChanged {
                    generation: worker.generation(),
                    affected: Vec::new(),
                },
            );
        }
        if previous_status != worker.status() {
            event(
                tx,
                &mut sequence,
                worker.epoch(),
                EventKind::IndexChanged(worker.status()),
            );
        }
    }
}

#[cfg(test)]
mod tests;
