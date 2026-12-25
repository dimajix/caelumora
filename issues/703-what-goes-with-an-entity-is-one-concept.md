# 703 — What goes with an entity is one concept

**Status:** in progress
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [698](698-epic-the-code-follows-the-revised-rules.md)
**Summary:** What goes with an entity as it is deleted, restored or purged is said by ten names from four families of words (`Holder`, `LiesIn`, `Companion`, `KeptBehind`, `KeepsBehind`, `Within`, `ScopedKind`, `ScopedEntities`, `Cascaded`, `ScopeHolders`), and `Stored::Within` means the opposite of the trait `Within`.

## The problem

Issue [639](639-a-kinds-lifecycle-is-assembled-from-five-pieces.md) made the mechanism one and chose
three relations: what lies in a holder, its companions, and what lies behind it. The vocabulary
grew to ten names. `Within` and `ScopedKind` have the same three verbs with the same meaning.
`Cascaded` is `Holder` with an accessor of its `Lifecycle`. The associated type `Stored::Within` is
what an entity lies in, the trait `Within` what lies in a holder.

## The decision

Decided with the maintainer on 2026-12-19, and revised the same day: two families of words, one
for each contract, instead of one concept in three forms. This revises the vocabulary of 639 and
question 13 of the service architecture (three extension points become two). The draft is §5 of
[work/2026-12-19-rules/caelumora-konzepte.md](../work/2026-12-19-rules/caelumora-konzepte.md).

*   **A dependent** depends on an entity and goes with it, in the kernel's name and
    unconditionally, as the entity's `Lifecycle` carries it out.
*   **What a holder holds** lies in the scopes it holds, and goes with it in the caller's name, as
    far as the caller may; what is left keeps the holder.

Containment was weighed for the second and rejected for the first: a session's own project is its
dependent part, while the session lies in the project, and what is kept behind an agent in a
channel depends on both at once, which no containment says. `Held…` beside `Holder` is one family
with the word the domain has; `HeldIn` was rejected as a participle with a preposition, which the
rule for type names rules out.

| Today | After |
|---|---|
| `KeptBehind<T>` | `Dependent<T>`: purge only, in the kernel's name; what a plugin implements |
| `Companion<T>` | `DependentPart<T>`: made with the entity, goes with it as one, in the kernel's name |
| `ScopedKind`, later with `Within<H>` | `HeldKind`: what lies in the scopes of a holder, in the caller's name, as far as the caller may |
| `ScopedEntities`, `Cascaded` | gone: the list of held kinds and parameters of the cascade |
| `LiesIn<H>` | `Holding<H>`, with `lying_in(holder)` |
| `Holder` | stays |
| `ScopeHolders`, `HolderKind`, `StoredHolders` | stay as the implementation of `Lifecycle::guarded`, no terms of the documents |
| `Stored::Within`, `Enclosing` | `Stored::Parent`, `ParentKind`; the field `within` of the global events becomes `parent` |

`Stored::Within` names no scope but an address: the entity in whose name space an entity's id lies
(a channel's session). Its new name is the word the rules use for it already ("the entity above is
reached through the parent").

It is carried out in two steps. The renames come first, before step 4 of epic 692 (issue
[695](695-the-kernel-transposed-from-layers-to-subjects.md)), so that the kernel is transposed and
the services are written with the new names. `Within` goes into `HeldKind`, and `ScopedEntities`
and `Cascaded` go, once epic 692 replaces the `&Kernel` the cascade of a project's sessions is
given: `HeldKind` lies in `caelumora-entity`, which knows no kernel.

Reachability does not change: a plugin implements only the purge form, and the part form takes no
caller's context. Since `caelumora-entity` is public to the plugins, the kernel's builder holds
this, not the visibility: a plugin is given its lifecycles by the builder. The order of the purge
stays as `Lifecycle::purge_with` states it.

## Considerations

*   Best done within epic 692, before the extension points are written into the services' APIs;
    the renames alone could go first.
*   Issue [662](662-participation-is-written-per-place.md) changes `ParticipantGroups`, a part
    dependent: one after the other.
*   Open in the service architecture: what becomes of a holder's refusal when something is left
    (`ScopeNotEmpty`), and how a service registers a dependent of another's kind (and so whether
    `KeepsBehind` goes).

## Done when

The ten names are the family of the table, ARCHITECTURE.md says it in one paragraph, and
`Stored::Within` has a name of its own.

## History

*   2026-12-19: opened, with the decision.
*   2026-12-19: the decision revised with the maintainer: two families of words, `Dependent` and
    `DependentPart` for what goes in the kernel's name, `Holder`, `HeldKind` and `Holding` for what
    lies in the scopes of a holder; `Stored::Within` becomes `Stored::Parent`, `Enclosing` becomes
    `ParentKind`, the events' field `within` becomes `parent`. Carried out in two steps: the renames
    before issue 695, the merge of `Within` into `HeldKind` once epic 692 replaces the `&Kernel` of
    the cascade.
*   2026-12-19: step 1 done. `Stored::Within` is `Stored::Parent`, `Enclosing` is `ParentKind`, and
    the global events name the `parent`, the web UI with them. `KeptBehind` is `Dependent` (its
    method `purge`), `EntityStore::purge_behind` is `purge_with`, `Companion` is `DependentPart`,
    `ScopedKind` is `HeldKind` and `LiesIn` is `Holding`, with their methods, modules and the
    documents. `KeepsBehind`, `Within`,
    `ScopedEntities` and `Cascaded` stay until step 2.
*   2026-12-22: the maintainer decided that `ScopeHolders` is a trait of the entity machinery with
    the one question of a scope's own holder, which the kernel answers by an exhaustive `match`
    over `Scope`, one `StoredHolders` a kind, so that no scope with a holder is left without its
    kind. `HolderKind` and `Holder::holder_id` go: the list of kinds was open, but `Scope` is
    closed, so it only let a kind be left out.
*   2026-12-25: how a service registers a dependent of another's kind is decided by issue
    [727](727-the-kernels-plugins-into-plugins-of-the-microkernel.md), step 6: it provides it as
    `dyn Dependent<T>`, which the service that makes the kind's lifecycle collects (`agents` those
    of agents, the kernel those of channels). `KeepsBehind` is gone.
