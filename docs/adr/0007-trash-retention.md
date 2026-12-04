# ADR-007: Trash retention

- Status: Accepted
- Date: 2026-12-05
- Authority: Human Orchestrator

## Decision
30 days.

## Context and rationale
Recover accidentally deleted notes without indefinite trash growth.

## Consequences and implementation notes
Use recoverable deletion; do not purge before retention expires. Expiry scheduling and restoration details require specification.
