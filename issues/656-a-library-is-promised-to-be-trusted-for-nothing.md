# 656 — A library is said to be trusted for nothing, which an in-process boundary cannot keep

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Identity and access management
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** The documents say that a library of the agent side is trusted for nothing, but the labels of what it writes, the bounds it checks on its side and its own record are its word, and Rust code in the kernel's process can read memory, files and environment anyway, so that every finding of this kind opens an issue whose fix is impossible in-process or moves the agent side's logic into the kernel.

## The problem

ARCHITECTURE.md (*Principles*) and SECURITY.md call a library "trusted for nothing". The kernel
checks every call through the API in the actor's name, and the crate cut keeps policies, managers
and stores out of a library's reach (`scripts/library-deps.sh`). What a library states remains its
word: the labels of messages, content and staged changes below the place's
([559](559-labels-of-what-an-agent-writes-are-its-word.md)), the list of personalities a sub-agent
may be of ([604](604-the-personalities-of-sub-agents-are-the-agent-side-s-word.md)), a tool's
`requires_approval` and `ToolVisibility`, the agent's transcript. Issue 549 closed one such gap;
559 and 604 are open, and each fix would have the kernel track turns or read a library's
configuration.

## Why it matters

A promise the boundary cannot keep invites the next issue of its kind; the threat that matters in
practice is the model, whose every effect the kernel checks, not the library's code, which is
reviewed.

## Decided

With the maintainer on 2026-11-29 (answer 6 of the architecture review):

- **The guarantee is two levels.** The kernel enforces access to its resources in the actor's name,
  which protects against a mistaken library and against its model. A library is trusted for
  honesty - the labels and content of what it writes, the bounds it checks on its side - and is
  reviewed as kernel code is.
- **559 and 604 are closed as accepted** under it.
- **The mental model of the separation is a process boundary**: libraries - agents - are designed
  as if they ran in a process of their own and reached the kernel through its API alone. It is not
  built; every method of the API has to pass the test "would this work across a process boundary?".

## Considerations

- The crate cut and `scripts/library-deps.sh` stay: cheap, and they keep the API honest.
- The rules of the places (`deny`, `ask`) are the kernel's and hold whatever a library's flags say.

## Done when

- ARCHITECTURE.md, SECURITY.md and PLUGINS.md state the guarantee and the mental model; 559 and 604
  are closed with a History entry each, naming this issue.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T9.5),
  with the maintainer's answer to its question 6.
- **2026-11-29** — Done. ARCHITECTURE.md states the two levels and the process boundary as a
  principle of their own (*The kernel enforces, a library is trusted for its honesty*); SECURITY.md
  (*Where permission checks go*) names what a library's word is and why the kernel does not check
  it, and where it names the sub-agents' list; PLUGINS.md (*What a library is*) states both for a
  library. "Trusted for nothing" is gone from the documents and the doc comments, and the doc
  comment of `ToolDescription` no longer calls approval and visibility the kernel's. 559 and 604
  are closed as accepted.
