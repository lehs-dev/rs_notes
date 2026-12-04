# Requirements

S01–S02 baseline; S02 functional and UX acceptance criteria approved on 2026-12-05. IDs are stable; roadmap and nonfunctional targets remain proposed. Accepted ADRs constrain every requirement. [S02 UX specification](UX_SPEC.md) and [acceptance matrix](ACCEPTANCE_CRITERIA.md) expand functional criteria; Approved S03/S04 define implementation contracts.

| ID | Requirement | Milestone |
|---|---|---|
| FR-001 | Create note | 0.1 |
| FR-002 | Edit note | 0.1 |
| FR-003 | Autosave | 0.1 |
| FR-004 | Recoverable delete | 0.1 |
| FR-005 | List notes | 0.1 |
| FR-006 | Derived title | 0.1 |
| FR-007 | Preview | 0.1 |
| FR-008 | Basic search | 0.1 |
| FR-009 | Adaptive layout | 0.1 |
| FR-010 | System light/dark | 0.1 |
| FR-011 | Nested folders | 0.2 |
| FR-012 | Move notes | 0.2 |
| FR-013 | Pin notes | 0.2 |
| FR-014 | Sort/group by date | 0.2 |
| FR-015 | Recently Deleted UI; retention engine 0.1 | 0.2 |
| FR-016 | Restore notes; minimal recovery path 0.1 | 0.2 |
| FR-017 | Rich Text formatting | 0.2 |
| FR-018 | Headings | 0.2 |
| FR-019 | Bullet/ordered lists | 0.2 |
| FR-020 | Checklist | 0.2 |
| FR-021 | Horizontal rule | 0.2 |
| FR-022 | Undo/redo | 0.2 |
| FR-023 | Markdown clipboard | 0.2 |
| FR-024 | Find in Note | 0.2 |
| FR-025 | Focus mode | 0.2 |
| FR-026 | Full-text search FTS5 | 0.2 |
| FR-027 | Markdown import/export | 0.2 |
| FR-028 | Fold heading sections | 0.3 |
| FR-029 | Tables | 0.3 |
| FR-030 | Image attachments | 0.3 |
| FR-031 | PDF/document attachments | 0.3 |
| FR-032 | Internal note links | 0.3 |
| FR-033 | Section links | 0.3 |
| FR-034 | Tags | 0.3 |
| FR-035 | Smart folders | 0.3 |
| FR-036 | Attachment gallery | 0.3 |
| FR-037 | Quick Note | 0.3 |
| FR-038 | GNOME search provider | 0.3 |
| FR-039 | PDF/HTML export | 0.3 |
| FR-040 | External change monitoring/reconciliation | 0.3 |
| FR-041 | Markdown Source Mode (ADR-004) | 0.2 |
| FR-042 | Library location selection (ADR-005) | 0.2 |
| FR-043 | English/Vietnamese UI (ADR-011) | 0.2 |

## Nonfunctional requirements
Proposed targets, not benchmarks; see [S05 testing protocol](TESTING.md); reference machine approved under TD-011, measurements pending.

| ID | Requirement |
|---|---|
| NFR-001 | Cold start under 2 s |
| NFR-002 | Typical note switch under 100 ms |
| NFR-003 | Autosave debounce about 500 ms |
| NFR-004 | Search 10,000 notes under 300 ms |
| NFR-005 | Idle memory target under 150 MB |
| NFR-006 | Offline use |
| NFR-007 | UTF-8 and Vietnamese IME |
| NFR-008 | Keyboard and screen reader accessibility |
| NFR-009 | Atomic saves, no partial-file corruption; protect drafts and conflicts |
| NFR-010 | Rebuildable index |
| NFR-011 | Clear module boundaries |
| NFR-012 | No telemetry by default |
| NFR-013 | Portable user-readable data |
| NFR-014 | No long I/O on GTK main thread |

## Invariants (approved S03/S04 baseline)
Stable note ID; title derived from body; explicit save failures; no silent external overwrite; pinned notes grouped; trash excluded from default search; restoration preserves ID; unknown Markdown preserved; no data loss on layout/mode switches; no irreversible deletion without explicit action except documented expiry; index never authoritative. Security includes path containment, symlink/attachment handling, unsafe HTML/link handling, no secret commits. See approved [S03 data model](DATA_MODEL.md), [storage](STORAGE_SPEC.md), [editor](EDITOR_SPEC.md) and approved [S04 architecture](ARCHITECTURE.md), [API contract](API_CONTRACT.md) and [S05 testing](TESTING.md), [security](SECURITY.md) for proposed verification rules.

## CORE-000 clarifications
TD-010 mandates persistent draft recovery in Core Foundation (FR-002/003, NFR-009); no auto-overwrite or promise beyond durable snapshot coverage. [TECHNICAL_BASELINE](TECHNICAL_BASELINE.md) records TD-001–012, and [CONTRACT_CLARIFICATIONS](CONTRACT_CLARIFICATIONS.md) adds 51 acceptance scenarios without new FR/NFR IDs. Existing milestones and targets otherwise unchanged; no implementation evidence.
