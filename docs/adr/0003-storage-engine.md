# ADR-003: Storage engine

- Status: Accepted
- Date: 2026-12-05
- Authority: Human Orchestrator

## Decision
Markdown + SQLite index.

## Context and rationale
User-owned portable documents and efficient derived queries.

## Consequences and implementation notes
Markdown files and associated metadata are authoritative. SQLite must be disposable and rebuildable; no unique user data in the index.
