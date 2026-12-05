# 677 — A kind without a controller has its attributes written by its manager

**Status:** open
**Type:** refactoring
**Priority:** low
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** Teams, skills, artifacts, the memory and the notes have no controller: their manager writes their attributes, or is itself the writer of their document, so that for these kinds the manager is maker and writer at once.

## The problem

Found while working on issue [639](639-a-kinds-lifecycle-is-assembled-from-five-pieces.md):

- Sessions, channels, agents, users, workspaces and projects have a controller, which stores a
  change of their attributes and announces it (ARCHITECTURE.md, *Managers and controllers*).
- Teams (`GroupManager`), skills (`SkillManager`) and artifacts (`ArtifactManager`) have none:
  their manager changes their attributes besides making, deleting, restoring and purging them.
- The memory and the notes have no controller either; their plugins' managers are the writers of
  their documents.

ARCHITECTURE.md states this as the rule ("a controller is made for a kind once something holds it
live, not for the sake of this split"), but the managers of these kinds then answer two
questions - what makes the kind, and what writes it.

## Why it matters

A manager is to be described in one sentence (AGENTS.md, *One owner per concern*). Where it is
the writer as well, the line between what its `Lifecycle` does and what its own methods write is
drawn per kind, and a new kind has no pattern to follow.

## Considerations

- Keep the rule of ARCHITECTURE.md and name the second role: the manager of a kind without a
  controller is its writer too - documented as the one exception, in PATTERNS.md *Manager*.
- A controller for every kind, held by the `ControllerManager` like the others, whether or not
  anything holds it live: one pattern, but types that hold nothing live.
- A writer type apart from the manager (`…Writer`) for these kinds: the manager stays the maker,
  but a third concept is added.

## Done when

- The kinds without a controller follow one decided pattern, and PATTERNS.md and ARCHITECTURE.md
  say which.

## History

- **2026-12-05** — Opened from the findings of issue 639.
