# ADR-002: Editor engine

- Status: Accepted
- Date: 2026-12-05
- Authority: Human Orchestrator

## Decision
Native GtkTextView.

## Context and rationale
Native GNOME interaction and avoidance of a web editor dependency.

## Consequences and implementation notes
Use GTK text primitives; validate formatting, undo, IME and embedded blocks through a proof of concept. Do not substitute WebKit without a new approved ADR.
