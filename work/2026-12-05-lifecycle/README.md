# A prototype of a kind's complete lifecycle

The design of issue [639](../../issues/639-a-kinds-lifecycle-is-assembled-from-five-pieces.md)
(*Decided* and *Plan*) - a kind's `Lifecycle` complete, what lies in a holder said by the domain,
the cascade of a holder written once -, validated apart from the code base before its steps 3 to 6.
It is a crate of its own, no member of Caelumora's workspace, with stand-ins for the stores, the
domain and the kernel; once the design stands it is carried over and this directory is removed.

    cd work/2026-12-05-lifecycle && cargo test

## What it is made of

| Module | What it holds |
|---|---|
| `domain` | Scopes, the kinds with their bounds (`Channel: Within = Session`, `Session` not `Scoped`), `Holder`, `LiesIn` |
| `store` | An entity store: marks, a purge begun, the owner's right to delete and restore |
| `lifecycle` | `Lifecycle<T>` with `KeptBehind`, `Companion`, the erased `Guard`, asking ahead |
| `holders` | `ScopeHolders`, the guard of the holders of scopes |
| `companions` | The groups of participants and a session's own project as companions; a session's channels as what is kept behind it |
| `cascade` | The cascade of a holder once: `delete`, `restore`, `purge` over `Cascaded` |
| `tests/scenarios.rs` | The one order of the companions, each holder's cascade, the guard, a project with its sessions |

## What it showed

*   **`LiesIn` is generic.** `impl<T: Scoped, H: Holder> LiesIn<H> for T` stands beside
    `impl LiesIn<Project> for Session`, as long as both and the kinds are in one crate - the
    domain - where nothing else can make `Session` `Scoped`. The plugins' kinds get the generic
    one.
*   **The guard is erased at construction.** `Lifecycle<T: Stored>` holds an
    `Option<Arc<dyn Guard<T>>>`; `guarded` alone needs `T: Scoped`, and wraps the holders
    (`Guarding<G>`), so that nothing else of the lifecycle is bound by the scope.
*   **Companions and holders take the channel as they take the others.**
    `impl<H: Holder> Companion<H> for ParticipantGroups` serves the session, the channel and the
    project; only the members of scopes need `Within = NoEntity`.
*   **What stays per holder is small.** The scopes a holder holds are its own and those its
    companions hold - a session's own project's -, asked of the companion (`Companion::holds`, a
    method the plan did not have). What lies within a holder apart from its scopes is one more
    relation, `Within<H>`, which only the project has: its sessions, each deleted, restored and
    purged by its own cascade. `Cascaded` is then `lifecycle(kernel)` and `within(kernel)`.
*   **`purge_with` stays.** What lies in the scopes of a holder is purged after its purge is begun
    and before the document, between what is kept behind it and its companions. It cannot be a
    keeper of the holder's `Lifecycle`: the own project's lifecycle would hold the sessions' and
    the sessions' the own project's, and the sessions of a project are purged by the cascade,
    which needs the kernel. So the cascade purges by `Lifecycle::purge_with`, which the plan had
    step 6 remove.
*   **The companions' all or none is written by hand.** `Lifecycle::create`, `delete` and
    `restore`, and the groups' companion, take back what they did of their companions if one
    fails - the loops `GroupManager::{delete, restore}_participants` have today. With
    `Compensation` and `all_or_nothing` where `Lifecycle` reaches them, they would be one each.
