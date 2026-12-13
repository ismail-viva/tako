# 1. Record architecture decisions

Date: 2026-12-13

## Status

Accepted

## Context

Tako is built in 57 small steps, each in a fresh session that knows only what is in the repo. Choices made in one step (a crate boundary, a library, a protocol shape) must be visible to every later step, with the reason, or they get re-argued or silently undone.

## Decision

We record every significant architecture decision as a short Architecture Decision Record (ADR) in `docs/adr/`, following Michael Nygard's format: Context, Decision, Consequences.

- Files are numbered in order: `NNNN-short-title.md`, starting at 0001.
- An ADR is written in the same commit as the change it describes.
- Accepted ADRs are not edited for substance. A changed decision gets a new ADR that supersedes the old one, and the old one's Status says "Superseded by NNNN".
- PROGRESS.md lists each new decision with a link to its ADR.

## Consequences

- A session can learn why the code is shaped the way it is by reading `docs/adr/`, without chat history.
- Writing an ADR costs a few minutes per significant decision; small, local choices stay in code comments or PROGRESS.md.
- The next ADR is 0002, the stack decision, written by step 0.2 with its measurements.
