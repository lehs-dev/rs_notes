# ADR-008: External file changes

- Status: Accepted
- Date: 2026-12-05
- Authority: Human Orchestrator

## Decision
Official support from v0.3.

## Context and rationale
Defer full filesystem reconciliation until after MVP.

## Consequences and implementation notes
MVP must still protect against overwriting externally changed data; real-time monitoring and supported external editing are v0.3.
