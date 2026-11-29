# 655 — A person reads a channel whole or not at all, while an agent reads what of it was released

**Status:** open
**Type:** question
**Priority:** medium
**Area:** Identity and access management
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** An agent reads the entries of a channel that were released to the level of its place, even where it may not read the channel whole, while a person who may read a channel but is not cleared for it reads nothing of it - not even what was released to a level they are cleared for, which reaches them only through an agent.

## The problem

`channel_reading` (`caelumora-kernel/src/view/mod.rs:974`): both need `GetChannel`; then an agent
reading from its place reads the channel whole if what is there may be copied into its place, and
otherwise what of it may (`Reading::Released`, entry by entry, issue
[421](421-history-filter-as-data.md)); a person reads it whole if cleared for its classification,
and not at all otherwise - "a channel they are not cleared for is not found, and not listed - even
for its owner" (CONFIDENTIALITY.md). A summary released from a `strictly_confidential` channel to
`internal` is read by an agent of an `internal` channel and repeated there, where the person reads
it.

## Why it matters

Releasing means that something may reach that level; whether it reaches a person directly or
through an agent should not differ.

## Decided

With the maintainer on 2026-11-29 (answer 5c of the architecture review): **a release holds for
every reader** - a person reads the released entries of a channel they may read but are not cleared
for, as an agent does. With [654](654-a-clearance-is-not-the-flow-rule.md) a person's bound is
their clearance as an agent's is its place; `ReadingBasis` reduces to choosing the bound.

## To decide before it is built

- **Which channels are listed, and as what.** A proposal: listed for whoever `GetChannel` admits
  and reads at least one released entry, with its name; entries not released are invisible.
- **Gaps in the positions.** The positions of a history page may reveal how many entries are left
  out; whether the pages agents read reveal it today, and whether it matters, is to be checked.
- How the REST API and the web UI show a channel read in part.

## Done when

- The questions above are decided with the maintainer; then a person reads the released entries of
  such a channel by the same rule as an agent, and CONFIDENTIALITY.md says so.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T9), with
  the maintainer's answer to its question 5c, which left the listing and the gaps to this issue.
