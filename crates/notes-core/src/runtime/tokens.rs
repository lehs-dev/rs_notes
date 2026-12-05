// SPDX-License-Identifier: GPL-3.0-or-later
//! Worker-local confirmation authority. Tokens are consumed before any
//! execution attempt; storage still revalidates actual destination evidence.

use crate::{
    api::{
        ConfirmationPlan, ConfirmationToken, CoreError, DestinationToken, Effect, ErrorCode,
        ExportDestination, LibraryEpoch, RecoveryHint, Timestamp,
    },
    ports::storage::{ExportAuthorization, ExportObservation},
    services::destructive::PlannedAction,
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

const TTL: Duration = Duration::from_secs(300);
const MAX_OUTSTANDING: usize = 1024;

struct Timed<T> {
    issued: Instant,
    expires: Instant,
    value: T,
}

impl<T> Timed<T> {
    fn new(now: Instant, value: T) -> Result<Self, CoreError> {
        Ok(Self {
            issued: now,
            expires: now.checked_add(TTL).ok_or_else(invariant)?,
            value,
        })
    }

    fn live(&self, now: Instant) -> bool {
        now >= self.issued && now < self.expires
    }

    fn consume(self, now: Instant) -> Result<T, CoreError> {
        if self.live(now) {
            Ok(self.value)
        } else {
            Err(stale())
        }
    }
}

fn error(code: ErrorCode, recovery: RecoveryHint) -> CoreError {
    CoreError {
        code,
        effect: Effect::NoChange,
        context: Default::default(),
        recovery,
    }
}

fn stale() -> CoreError {
    error(ErrorCode::ConfirmationStale, RecoveryHint::Reconfirm)
}

fn invariant() -> CoreError {
    error(ErrorCode::InternalInvariant, RecoveryHint::ReportIssue)
}

fn entropy() -> Result<[u8; 32], CoreError> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| invariant())?;
    Ok(bytes)
}

#[derive(Default)]
pub(crate) struct Tokens {
    destinations: HashMap<DestinationToken, Timed<ExportObservation>>,
    plans: HashMap<ConfirmationToken, Timed<(LibraryEpoch, PlannedAction)>>,
}

impl Tokens {
    fn reserve(&mut self, now: Instant) -> Result<(), CoreError> {
        self.destinations.retain(|_, item| item.live(now));
        self.plans.retain(|_, item| item.live(now));
        if self.destinations.len() + self.plans.len() >= MAX_OUTSTANDING {
            return Err(error(ErrorCode::Busy, RecoveryHint::RetryAfterCheck));
        }
        Ok(())
    }

    pub(crate) fn destination(
        &mut self,
        observation: ExportObservation,
        now: Instant,
    ) -> Result<ExportDestination, CoreError> {
        if observation.existing.is_none() {
            return Ok(ExportDestination {
                exists: false,
                overwrite_token: None,
            });
        }
        self.reserve(now)?;
        let token = DestinationToken::from_verified_bytes(entropy()?);
        if self.destinations.contains_key(&token) {
            return Err(invariant());
        }
        self.destinations
            .insert(token.clone(), Timed::new(now, observation)?);
        Ok(ExportDestination {
            exists: true,
            overwrite_token: Some(token),
        })
    }

    /// Remove first, before destination inspection or source validation.
    /// A caller must pass the returned evidence to the checked storage
    /// export path; it is not an unconditional overwrite authorization.
    pub(crate) fn consume_destination(
        &mut self,
        token: DestinationToken,
        now: Instant,
    ) -> Result<ExportAuthorization, CoreError> {
        let observation = self
            .destinations
            .remove(&token)
            .ok_or_else(stale)?
            .consume(now)?;
        Ok(ExportAuthorization::Confirmed(observation))
    }

    pub(crate) fn plan(
        &mut self,
        epoch: LibraryEpoch,
        plan: PlannedAction,
        now: Instant,
        wall: Timestamp,
    ) -> Result<ConfirmationPlan, CoreError> {
        self.reserve(now)?;
        let token = ConfirmationToken::from_verified_bytes(entropy()?);
        if self.plans.contains_key(&token) {
            return Err(invariant());
        }
        let reply = ConfirmationPlan {
            token: token.clone(),
            affected_note_count: plan.note_count,
            affected_folder_count: plan.folder_count,
            affected: plan.affected.clone(),
            catalog_generation: plan.generation,
            action: plan.intent.clone(),
            irreversible: plan.irreversible,
            expires_at: wall.checked_add_seconds(300)?,
        };
        self.plans.insert(token, Timed::new(now, (epoch, plan))?);
        Ok(reply)
    }

    /// A mismatching epoch also consumes the token. The executor must
    /// still revalidate the exact affected set, versions and root.
    pub(crate) fn consume_plan(
        &mut self,
        token: ConfirmationToken,
        epoch: LibraryEpoch,
        now: Instant,
    ) -> Result<PlannedAction, CoreError> {
        let (bound_epoch, plan) = self.plans.remove(&token).ok_or_else(stale)?.consume(now)?;
        if epoch != bound_epoch {
            return Err(stale());
        }
        Ok(plan)
    }

    /// Called on successful library switch and shutdown admission/drain.
    pub(crate) fn invalidate(&mut self) {
        self.destinations.clear();
        self.plans.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        api::{CatalogGeneration, DestructiveIntent, Revision},
        ports::{search::IndexBinding, storage::ExistingDestination},
    };

    fn observation(existing: bool) -> ExportObservation {
        ExportObservation {
            path: "/synthetic/destination.md".into(),
            parent_identity: [1; 32],
            existing: existing.then(|| ExistingDestination {
                revision: Revision::of_bytes(b"old"),
                identity: [2; 32],
            }),
        }
    }

    fn planned() -> PlannedAction {
        PlannedAction {
            binding: IndexBinding {
                library: "00000000-0000-4000-8000-000000000001".parse().unwrap(),
                root_fingerprint: Revision::of_bytes(b"synthetic-root"),
            },
            generation: CatalogGeneration::new(4),
            intent: DestructiveIntent::EmptyTrash,
            affected: Vec::new(),
            note_count: 0,
            folder_count: 0,
            irreversible: true,
        }
    }

    #[test]
    fn destination_is_exact_one_use_monotonic_and_runtime_local() {
        let now = Instant::now();
        let mut tokens = Tokens::default();
        let absent = tokens.destination(observation(false), now).unwrap();
        assert!(!absent.exists && absent.overwrite_token.is_none());
        let token = tokens
            .destination(observation(true), now)
            .unwrap()
            .overwrite_token
            .unwrap();
        assert!(
            Tokens::default()
                .consume_destination(token.clone(), now)
                .is_err()
        );
        let authorization = tokens
            .consume_destination(token.clone(), now + TTL - Duration::from_millis(1))
            .unwrap();
        assert!(
            matches!(authorization, ExportAuthorization::Confirmed(value) if value == observation(true))
        );
        assert!(tokens.consume_destination(token, now).is_err());
        let expired = tokens
            .destination(observation(true), now)
            .unwrap()
            .overwrite_token
            .unwrap();
        assert!(
            tokens
                .consume_destination(expired.clone(), now + TTL)
                .is_err()
        );
        assert!(tokens.consume_destination(expired, now).is_err());
        let invalidated = tokens
            .destination(observation(true), now)
            .unwrap()
            .overwrite_token
            .unwrap();
        tokens.invalidate();
        assert!(tokens.consume_destination(invalidated, now).is_err());
    }

    #[test]
    fn destructive_plan_expiry_and_wrong_epoch_are_consuming_failures() {
        let now = Instant::now();
        let wall = "2026-12-05T00:00:00Z".parse().unwrap();
        let epoch = LibraryEpoch::new(1);
        let mut tokens = Tokens::default();
        let plan = tokens.plan(epoch, planned(), now, wall).unwrap();
        assert_eq!(plan.expires_at, "2026-12-05T00:05:00Z".parse().unwrap());
        assert!(
            tokens
                .consume_plan(plan.token.clone(), LibraryEpoch::new(2), now)
                .is_err()
        );
        assert!(tokens.consume_plan(plan.token, epoch, now).is_err());
        let plan = tokens.plan(epoch, planned(), now, wall).unwrap();
        assert_eq!(
            tokens
                .consume_plan(plan.token, epoch, now)
                .unwrap()
                .generation,
            CatalogGeneration::new(4)
        );
        let plan = tokens.plan(epoch, planned(), now, wall).unwrap();
        assert!(tokens.consume_plan(plan.token, epoch, now + TTL).is_err());
    }
}
