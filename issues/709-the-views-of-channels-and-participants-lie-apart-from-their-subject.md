# 709 — The views of channels and participants lie apart from their subject

**Status:** open
**Type:** question
**Priority:** low
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** The views of channels and participants lie in `session::view` with the sessions', not in `session::channel` beside the channel they show, as the plan of issue 695 had them; whether they stay one module of the views or follow their subject is undecided.

## The problem

The views of the sessions service lie in one module, `caelumora-kernel/src/session/view/`
(about 6,300 lines): `SessionView`, `ChannelView` and `ParticipantView`, `AgentContextView`,
`Views` as the entry, and what they share: what a viewer reaches (`reach.rs`), how what is stored
is read (`reader.rs`), the names they show (`names.rs`). The plan of issue
[695](695-the-kernel-transposed-from-layers-to-subjects.md) had the views of channels in
`session::channel`, by its example; the work left them where they were.

## Why it matters

Where a view lies decides what a reader of a subject finds in one place. A channel's code is in
`session::channel` and its view in `session::view`; a change to what a channel shows touches both.
Cut by subject, the module of the channel would hold all of it.

## Considerations

- **A, one module of the views (as it is).** The views are one graph: a view is a node, its
  methods the edges to the next, from a session to its channels to their participants, and they
  share the rules of reach and of reading. `session::channel` is the running channel
  (`ChannelLoop`, its actors and states), which the views read but are not part of. The target
  of epic [692](692-epic-a-service-architecture.md) gives every service the same inner layers,
  manager, controller, view and procedures; `session::view` is the sessions service's layer of
  views.
- **B, each view beside its subject.** `ChannelView` and `ParticipantView` would move to
  `session::channel::view`, `SessionView` stay. What they share would be reached from both
  modules, and every edge from a session to a channel would cross a module.
- With the decision on 2026-12-21 the views stay as they are (A) until this is decided. The
  question comes up again when the sessions service is cut out
  ([696](696-the-subjects-into-crates-of-their-own.md)), which sets its inner structure.

## Done when

The place of the views of channels and participants is decided and recorded, and the code follows
it.

## History

- **2026-12-21** — Opened with the maintainer, from the open questions of issue
  [695](695-the-kernel-transposed-from-layers-to-subjects.md): A is followed for now, B kept as a
  question.
