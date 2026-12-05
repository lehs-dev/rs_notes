// SPDX-License-Identifier: GPL-3.0-or-later
//! A single mutex linearizes all admissions, including the reserved
//! shutdown slot. No producer can wait for ordinary queue capacity.

use crate::api::{Capability, Command, Request, RequestId, RuntimeState, SubmitError};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Arc, Condvar, Mutex, MutexGuard},
    time::Duration,
};

pub(super) struct Work {
    pub(super) request: Request,
    pub(super) canceled: bool,
}

pub(super) enum Next {
    Request(Box<Work>),
    Maintenance,
    Closed,
}

struct State {
    phase: RuntimeState,
    accepting: bool,
    pending: VecDeque<Request>,
    ordinary: usize,
    maintenance_after: Option<usize>,
    seen: HashSet<RequestId>,
    reads: HashMap<RequestId, bool>,
}

pub(super) struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    capacity: usize,
}

fn cancelable(command: &Command) -> bool {
    matches!(
        command.capability(),
        Capability::GetSettings
            | Capability::GetCapabilities
            | Capability::GetCatalog
            | Capability::ListNotes
            | Capability::GetNote
            | Capability::ListTrash
            | Capability::Search
            | Capability::ListRecoveryDrafts
            | Capability::GetRecoveryDraft
    )
}

impl Shared {
    pub(super) fn new(capacity: usize) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                phase: RuntimeState::Running,
                accepting: true,
                pending: VecDeque::new(),
                ordinary: 0,
                maintenance_after: None,
                seen: HashSet::new(),
                reads: HashMap::new(),
            }),
            wake: Condvar::new(),
            capacity,
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn submit(&self, request: Request) -> Result<(), SubmitError> {
        request.validate_scope()?;
        let mut state = self.lock();
        if matches!(state.phase, RuntimeState::Stopped | RuntimeState::Failed) {
            return Err(SubmitError::Closed);
        }
        if state.seen.contains(&request.id) {
            return Err(SubmitError::DuplicateRequestId);
        }
        if !state.accepting {
            return Err(SubmitError::ShuttingDown);
        }
        let shutdown = matches!(request.command, Command::Shutdown);
        if !shutdown && state.ordinary >= self.capacity {
            return Err(SubmitError::QueueFull);
        }
        if shutdown {
            state.accepting = false;
            state.phase = RuntimeState::Draining;
        } else {
            state.ordinary += 1;
        }
        state.seen.insert(request.id);
        if cancelable(&request.command) {
            state.reads.insert(request.id, false);
        }
        state.pending.push_back(request);
        self.wake.notify_one();
        Ok(())
    }

    fn cancel(&self, id: RequestId) -> Result<(), SubmitError> {
        let mut state = self.lock();
        if matches!(state.phase, RuntimeState::Stopped | RuntimeState::Failed) {
            return Err(SubmitError::Closed);
        }
        let canceled = state
            .reads
            .get_mut(&id)
            .ok_or(SubmitError::InvalidRequest)?;
        *canceled = true;
        self.wake.notify_one();
        Ok(())
    }

    /// Reserve one maintenance marker behind everything already admitted.
    /// Subsequent submissions cannot starve it. The same barrier closes
    /// internal admission when Shutdown is accepted.
    pub(super) fn schedule_maintenance(&self) -> bool {
        let mut state = self.lock();
        if !state.accepting || state.maintenance_after.is_some() {
            return false;
        }
        state.maintenance_after = Some(state.pending.len());
        self.wake.notify_one();
        true
    }

    pub(super) fn next(&self, delay: Duration) -> Next {
        let mut state = self.lock();
        if state.pending.is_empty() && state.accepting && state.maintenance_after.is_none() {
            state = self
                .wake
                .wait_timeout_while(state, delay, |s| {
                    s.pending.is_empty() && s.accepting && s.maintenance_after.is_none()
                })
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
        if state.maintenance_after == Some(0) {
            state.maintenance_after = None;
            return Next::Maintenance;
        }
        if let Some(request) = state.pending.pop_front() {
            if let Some(before) = &mut state.maintenance_after {
                *before -= 1;
            }
            if !matches!(request.command, Command::Shutdown) {
                state.ordinary -= 1;
            }
            let canceled = state.reads.remove(&request.id).unwrap_or(false);
            Next::Request(Box::new(Work { request, canceled }))
        } else if state.accepting {
            // This claim is linearized here, before shutdown can close
            // admission. Claimed maintenance runs on the same worker.
            Next::Maintenance
        } else {
            Next::Closed
        }
    }

    pub(super) fn phase(&self) -> RuntimeState {
        self.lock().phase
    }

    pub(super) fn finish(&self, phase: RuntimeState) {
        let mut state = self.lock();
        state.phase = phase;
        state.accepting = false;
        state.pending.clear();
        state.reads.clear();
        state.ordinary = 0;
        state.maintenance_after = None;
        self.wake.notify_all();
    }

    pub(super) fn abandon(&self) {
        let mut state = self.lock();
        state.accepting = false;
        if state.phase == RuntimeState::Running {
            state.phase = RuntimeState::Draining;
        }
        self.wake.notify_all();
    }
}

struct Producers(Arc<Shared>);
impl Drop for Producers {
    fn drop(&mut self) {
        self.0.abandon();
    }
}

#[derive(Clone)]
pub struct CoreHandle(Arc<Producers>);
impl CoreHandle {
    pub(super) fn new(shared: Arc<Shared>) -> Self {
        Self(Arc::new(Producers(shared)))
    }
    pub fn try_submit(&self, request: Request) -> Result<(), SubmitError> {
        self.0.0.submit(request)
    }
    pub fn cancel_read(&self, id: RequestId) -> Result<(), SubmitError> {
        self.0.0.cancel(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::RequestScope;

    fn request(id: u64, command: Command) -> Request {
        Request {
            id: RequestId::new(id),
            scope: RequestScope::App,
            command,
        }
    }

    #[test]
    fn reserved_shutdown_preserves_order_at_capacity() {
        let shared = Shared::new(1);
        let handle = CoreHandle::new(shared.clone());
        handle.try_submit(request(1, Command::GetSettings)).unwrap();
        assert_eq!(
            handle.try_submit(request(2, Command::GetCapabilities)),
            Err(SubmitError::QueueFull)
        );
        handle.cancel_read(RequestId::new(1)).unwrap();
        handle.try_submit(request(3, Command::Shutdown)).unwrap();
        assert_eq!(shared.phase(), RuntimeState::Draining);
        assert_eq!(
            handle.try_submit(request(2, Command::GetCapabilities)),
            Err(SubmitError::ShuttingDown)
        );
        assert_eq!(
            handle.try_submit(request(3, Command::Shutdown)),
            Err(SubmitError::DuplicateRequestId)
        );
        assert_eq!(
            handle.cancel_read(RequestId::new(3)),
            Err(SubmitError::InvalidRequest)
        );
        assert!(
            matches!(shared.next(Duration::ZERO), Next::Request(work) if work.request.id == RequestId::new(1) && work.canceled)
        );
        assert!(
            matches!(shared.next(Duration::ZERO), Next::Request(work) if work.request.id == RequestId::new(3) && !work.canceled)
        );
        assert!(matches!(shared.next(Duration::ZERO), Next::Closed));
    }

    #[test]
    fn concurrent_producers_never_enqueue_after_shutdown() {
        for _ in 0..32 {
            let shared = Shared::new(8);
            let handle = CoreHandle::new(shared.clone());
            let gate = Arc::new(std::sync::Barrier::new(5));
            let mut threads = Vec::new();
            for id in 1..=4 {
                let handle = handle.clone();
                let gate = gate.clone();
                threads.push(std::thread::spawn(move || {
                    gate.wait();
                    handle.try_submit(request(
                        id,
                        if id == 4 {
                            Command::Shutdown
                        } else {
                            Command::GetSettings
                        },
                    ))
                }));
            }
            gate.wait();
            let accepted = threads
                .into_iter()
                .enumerate()
                .filter_map(|(i, t)| {
                    t.join()
                        .unwrap()
                        .ok()
                        .map(|()| RequestId::new(i as u64 + 1))
                })
                .collect::<HashSet<_>>();
            let mut actual = HashSet::new();
            let mut stopped = false;
            while let Next::Request(work) = shared.next(Duration::ZERO) {
                assert!(!stopped);
                assert!(actual.insert(work.request.id));
                stopped = matches!(work.request.command, Command::Shutdown);
            }
            assert!(stopped);
            assert_eq!(actual, accepted);
        }
    }

    #[test]
    fn invalid_scope_and_rejected_full_id_have_no_admission() {
        let shared = Shared::new(1);
        let handle = CoreHandle::new(shared.clone());
        assert_eq!(
            handle.try_submit(request(1, Command::GetCatalog)),
            Err(SubmitError::InvalidRequest)
        );
        handle.try_submit(request(1, Command::GetSettings)).unwrap();
        assert_eq!(
            handle.try_submit(request(2, Command::GetCapabilities)),
            Err(SubmitError::QueueFull)
        );
        assert!(matches!(shared.next(Duration::ZERO), Next::Request(_)));
        handle
            .try_submit(request(2, Command::GetCapabilities))
            .unwrap();
        assert_eq!(
            handle.try_submit(request(1, Command::GetSettings)),
            Err(SubmitError::DuplicateRequestId)
        );
        drop(handle);
        assert!(matches!(shared.next(Duration::ZERO), Next::Request(_)));
        assert!(matches!(shared.next(Duration::ZERO), Next::Closed));
    }
    #[test]
    fn maintenance_has_fifo_position_and_obeys_shutdown_barrier() {
        let shared = Shared::new(2);
        let handle = CoreHandle::new(shared.clone());
        handle.try_submit(request(1, Command::GetSettings)).unwrap();
        handle
            .try_submit(request(2, Command::GetCapabilities))
            .unwrap();
        assert!(shared.schedule_maintenance());
        assert!(!shared.schedule_maintenance());
        assert!(
            matches!(shared.next(Duration::ZERO), Next::Request(work) if work.request.id == RequestId::new(1))
        );
        handle.try_submit(request(3, Command::GetSettings)).unwrap();
        handle.try_submit(request(4, Command::Shutdown)).unwrap();
        assert!(!shared.schedule_maintenance());
        assert!(
            matches!(shared.next(Duration::ZERO), Next::Request(work) if work.request.id == RequestId::new(2))
        );
        assert!(matches!(shared.next(Duration::ZERO), Next::Maintenance));
        assert!(
            matches!(shared.next(Duration::ZERO), Next::Request(work) if work.request.id == RequestId::new(3))
        );
        assert!(
            matches!(shared.next(Duration::ZERO), Next::Request(work) if work.request.id == RequestId::new(4))
        );
        assert!(matches!(shared.next(Duration::ZERO), Next::Closed));
    }
}
