# ADR-009: UI architecture

- Status: Accepted
- Date: 2026-12-05
- Authority: Human Orchestrator

## Decision
Plain gtk4-rs.

## Context and rationale
Keep GTK integration direct and avoid an additional UI framework.

## Consequences and implementation notes
Use gtk4-rs with libadwaita; do not introduce Relm4 without an approved change.
