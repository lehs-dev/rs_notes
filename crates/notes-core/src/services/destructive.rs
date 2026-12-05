// SPDX-License-Identifier: GPL-3.0-or-later
//! Pure destructive plan and retention policy. Tokens, monotonic expiry
//! and one-use admission are owned by the CORE-009 runtime. The journal
//! adapter must independently validate exact disk identity before mutation.

use crate::{
    api::{
        AffectedVersion, CatalogGeneration, CoreError, DestructiveIntent, Effect, ErrorCode,
        FolderId, LibraryAccess, NoteId, NoteLocation, RecoveryHint, Timestamp,
    },
    ports::{search::IndexBinding, storage::LibraryScan},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const RETENTION_SECONDS: i64 = 30 * 24 * 60 * 60;
const CLOCK_TOLERANCE_SECONDS: i64 = 5;

fn error(code: ErrorCode) -> CoreError {
    CoreError {
        code,
        effect: Effect::NoChange,
        context: Default::default(),
        recovery: RecoveryHint::Reconfirm,
    }
}

pub(crate) fn expires_at(deleted_at: Timestamp) -> Result<Timestamp, CoreError> {
    deleted_at
        .checked_add_seconds(RETENTION_SECONDS)
        .map_err(Into::into)
}

pub(crate) fn eligible(deleted_at: Timestamp, now: Timestamp, clock_trusted: bool) -> bool {
    clock_trusted && now >= deleted_at && expires_at(deleted_at).is_ok_and(|expires| now >= expires)
}

/// Detect observed backward/forward discontinuities against a monotonic
/// sample. On suspicion, automatic purge remains disabled for this
/// worker lifetime. A jump while closed cannot always be detected.
#[derive(Default)]
pub(crate) struct RetentionClock {
    last: Option<(Timestamp, Duration)>,
    suspicious: bool,
}

impl RetentionClock {
    pub(crate) fn observe(&mut self, wall: Timestamp, monotonic: Duration) -> bool {
        if let Some((prior, prior_mono)) = self.last {
            let valid = monotonic
                .checked_sub(prior_mono)
                .and_then(|delta| i64::try_from(delta.as_secs()).ok())
                .and_then(|seconds| prior.checked_add_seconds(seconds).ok())
                .is_some_and(|expected| {
                    wall >= prior
                        && expected
                            .checked_add_seconds(-CLOCK_TOLERANCE_SECONDS)
                            .is_ok_and(|lower| wall >= lower)
                        && expected
                            .checked_add_seconds(CLOCK_TOLERANCE_SECONDS)
                            .is_ok_and(|upper| wall <= upper)
                });
            self.suspicious |= !valid;
        }
        self.last = Some((wall, monotonic));
        !self.suspicious
    }
}

#[derive(Clone)]
pub(crate) struct PlannedAction {
    pub(crate) binding: IndexBinding,
    pub(crate) generation: CatalogGeneration,
    pub(crate) intent: DestructiveIntent,
    pub(crate) affected: Vec<AffectedVersion>,
    pub(crate) note_count: u64,
    pub(crate) folder_count: u64,
    pub(crate) irreversible: bool,
}

fn note(scan: &LibraryScan, id: NoteId, active: bool) -> Result<AffectedVersion, CoreError> {
    let record = scan
        .notes
        .iter()
        .find(|record| record.id == id)
        .ok_or_else(|| error(ErrorCode::NotFound))?;
    if active != matches!(record.location, NoteLocation::Active(_)) {
        return Err(error(ErrorCode::WrongLocation));
    }
    Ok(AffectedVersion::Note {
        id,
        version: record.version.clone(),
    })
}

fn folder_subtree(
    scan: &LibraryScan,
    root: FolderId,
) -> Result<BTreeMap<FolderId, usize>, CoreError> {
    let mut folders = BTreeMap::new();
    let mut children = BTreeMap::<FolderId, Vec<FolderId>>::new();
    for folder in &scan.folders {
        if folders.insert(folder.id, folder).is_some() {
            return Err(error(ErrorCode::DuplicateId));
        }
        if let Some(parent) = folder.parent_id {
            children.entry(parent).or_default().push(folder.id);
        }
    }
    let mut stack = vec![(root, 0)];
    let mut result = BTreeMap::new();
    while let Some((id, depth)) = stack.pop() {
        let folder = folders.get(&id).ok_or_else(|| error(ErrorCode::NotFound))?;
        if folder.protected || id == scan.default_folder_id {
            return Err(error(ErrorCode::ProtectedFolder));
        }
        if result.insert(id, depth).is_some() || depth > 128 {
            return Err(error(ErrorCode::FolderCycle));
        }
        if let Some(children) = children.get(&id) {
            stack.extend(children.iter().map(|id| (*id, depth + 1)));
        }
    }
    Ok(result)
}

pub(crate) fn plan(
    scan: &LibraryScan,
    generation: CatalogGeneration,
    intent: DestructiveIntent,
) -> Result<PlannedAction, CoreError> {
    if scan.access != LibraryAccess::Ready || !scan.issues.is_empty() {
        return Err(error(ErrorCode::RecoveryRequired));
    }
    let mut affected = Vec::new();
    let mut irreversible = false;
    match &intent {
        DestructiveIntent::TrashNote { id, expected }
        | DestructiveIntent::PurgeNote { id, expected } => {
            irreversible = matches!(&intent, DestructiveIntent::PurgeNote { .. });
            let item = note(scan, *id, !irreversible)?;
            if !matches!(&item, AffectedVersion::Note { version, .. } if version == expected) {
                return Err(error(ErrorCode::RevisionConflict));
            }
            affected.push(item);
        }
        DestructiveIntent::EmptyTrash => {
            irreversible = true;
            let mut notes = scan
                .notes
                .iter()
                .filter(|record| record.location == NoteLocation::Trash)
                .collect::<Vec<_>>();
            notes.sort_by_key(|record| record.id);
            affected.extend(notes.into_iter().map(|record| AffectedVersion::Note {
                id: record.id,
                version: record.version.clone(),
            }));
        }
        DestructiveIntent::DeleteFolder { id, expected } => {
            let root = scan
                .folders
                .iter()
                .find(|folder| folder.id == *id)
                .ok_or_else(|| error(ErrorCode::NotFound))?;
            if &root.version != expected {
                return Err(error(ErrorCode::RevisionConflict));
            }
            let subtree = folder_subtree(scan, *id)?;
            let mut notes = scan
                .notes
                .iter()
                .filter(|record| {
                    record
                        .location
                        .folder_id()
                        .is_some_and(|folder| subtree.contains_key(&folder))
                })
                .collect::<Vec<_>>();
            notes.sort_by_key(|record| record.id);
            affected.extend(notes.into_iter().map(|record| AffectedVersion::Note {
                id: record.id,
                version: record.version.clone(),
            }));
            let mut folders = scan
                .folders
                .iter()
                .filter(|folder| subtree.contains_key(&folder.id))
                .collect::<Vec<_>>();
            // Descendants first; the order is deterministic even at equal depth.
            folders.sort_by_key(|folder| (std::cmp::Reverse(subtree[&folder.id]), folder.id));
            affected.extend(folders.into_iter().map(|folder| AffectedVersion::Folder {
                id: folder.id,
                version: folder.version.clone(),
            }));
        }
    }
    let mut ids = BTreeSet::new();
    let mut folder_ids = BTreeSet::new();
    for item in &affected {
        let unique = match item {
            AffectedVersion::Note { id, .. } => ids.insert(*id),
            AffectedVersion::Folder { id, .. } => folder_ids.insert(*id),
        };
        if !unique {
            return Err(error(ErrorCode::DuplicateId));
        }
    }
    Ok(PlannedAction {
        binding: IndexBinding {
            library: scan.id,
            root_fingerprint: scan.root_fingerprint,
        },
        generation,
        intent,
        affected,
        note_count: u64::try_from(ids.len()).map_err(|_| error(ErrorCode::InternalInvariant))?,
        folder_count: u64::try_from(folder_ids.len())
            .map_err(|_| error(ErrorCode::InternalInvariant))?,
        irreversible,
    })
}

fn same_item(a: &AffectedVersion, b: &AffectedVersion) -> bool {
    match (a, b) {
        (
            AffectedVersion::Note { id: a, version: av },
            AffectedVersion::Note { id: b, version: bv },
        ) => a == b && av == bv,
        (
            AffectedVersion::Folder { id: a, version: av },
            AffectedVersion::Folder { id: b, version: bv },
        ) => a == b && av == bv,
        _ => false,
    }
}

impl PlannedAction {
    pub(crate) fn revalidate(
        &self,
        scan: &LibraryScan,
        generation: CatalogGeneration,
    ) -> Result<(), CoreError> {
        let current = plan(scan, generation, self.intent.clone())
            .map_err(|_| error(ErrorCode::ConfirmationStale))?;
        if self.binding != current.binding
            || self.generation != generation
            || self.affected.len() != current.affected.len()
            || !self
                .affected
                .iter()
                .zip(&current.affected)
                .all(|(a, b)| same_item(a, b))
        {
            return Err(error(ErrorCode::ConfirmationStale));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    #[test]
    fn retention_is_elapsed_thirty_days_and_clock_anomalies_disable_cleanup() {
        let deleted = time("2026-01-01T12:00:00Z");
        let boundary = time("2026-01-31T12:00:00Z");
        assert_eq!(expires_at(deleted).unwrap(), boundary);
        assert!(!eligible(deleted, time("2026-01-31T11:59:59.999Z"), true));
        assert!(eligible(deleted, boundary, true));
        assert!(!eligible(deleted, time("2025-12-31T12:00:00Z"), true));
        assert!(!eligible(deleted, boundary, false));
        assert!(!eligible(
            time("9999-12-30T00:00:00Z"),
            time("9999-12-31T00:00:00Z"),
            true
        ));
        let mut clock = RetentionClock::default();
        assert!(clock.observe(deleted, Duration::ZERO));
        assert!(clock.observe(time("2026-01-01T12:01:00Z"), Duration::from_secs(60)));
        assert!(!clock.observe(boundary, Duration::from_secs(61)));
        assert!(!clock.observe(time("2026-01-31T12:00:01Z"), Duration::from_secs(62)));
        let mut backward = RetentionClock::default();
        assert!(backward.observe(deleted, Duration::ZERO));
        assert!(!backward.observe(time("2026-01-01T11:59:59Z"), Duration::from_secs(1)));
    }
}
