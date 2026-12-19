# 704 — Types with many methods

**Status:** open
**Type:** refactoring
**Priority:** low
**Area:** Code structure
**Epic:** [698](698-epic-the-code-follows-the-revised-rules.md)
**Summary:** About 20 types have more than 25 methods, `ChannelLoop` 98, where 90 % of the types have at most 12, and each may hold parts of its own or variants of one method.

## The problem

`scripts/type-size.sh --all` lists them: `ChannelLoop` (98), `Followed` of the terminal (57),
`ChannelView` (50), `AgentMachine` (40), `KernelBuilder` (38), `UserActor` (36),
`ParticipantView` (36), `SessionLoop` (33), `Kernel` (32), `SessionView` (31) and others.
(`Filter` counts the conditions of every kind and is no case.) The number is a pointer
(AGENTS.md, "A large type orchestrates its parts"), not a limit.

## Considerations

For each type: groups of methods on data of their own are parts to cut out; methods that differ in
a kind, a flag or a fixed argument are one generic method (issue
[700](700-methods-cut-for-their-callers.md)); a type whose methods all serve one concept stays. Most
of the kernel's types are cut anew by epic 692; they are looked at as they move.

## Done when

Each listed type is cut, or stays with its reason recorded here.

## History

*   2026-12-19: opened.
