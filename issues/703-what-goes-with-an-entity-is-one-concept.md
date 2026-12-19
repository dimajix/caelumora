# 703 — What goes with an entity is one concept

**Status:** open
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

Decided with the maintainer on 2026-12-19: one concept, a **dependent** (what depends on an entity
and goes with it), in three forms, because the three contracts are real. This revises the
vocabulary of 639 and question 13 of the service architecture (three extension points become two).
The draft is §5 of
[work/2026-12-19-rules/caelumora-konzepte.md](../work/2026-12-19-rules/caelumora-konzepte.md).

| Today | After |
|---|---|
| `KeptBehind<T>` | `Dependent<T>`: purge only, in the kernel's name; what a plugin implements |
| `Companion<T>` | `DependentPart<T>`: made with the entity, goes with it as one, in the kernel's name |
| `Within<H>`, `ScopedKind` | `DependentContent<E>`: given the scopes, in the caller's name, as far as the caller may |
| `ScopedEntities`, `Cascaded` | gone: the list of dependents and parameters of the cascade |
| `LiesIn<H>` | a domain trait of the same family, named by the rule for type names |
| `ScopeHolders` | stays as the implementation of `Lifecycle::guarded`, no term of the documents |
| `Stored::Within` | renamed |

Reachability does not change: a plugin implements only the purge form, and the part form takes no
caller's context. The order of the purge stays as `Lifecycle::purge_with` states it.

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
