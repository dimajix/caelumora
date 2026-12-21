# 707 — The locks into a service of their own

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** The lock table, the executor of procedures and the leases of sessions lie in the kernel, which every later move of epic 692 needs to carry its procedures out, and the steps of the procedures are kept from plugins and frontends by their reach alone, not by the lock they need.

## The problem

The second move of step 5 of epic 692 (issue
[696](696-the-subjects-into-crates-of-their-own.md), the design's section 11): the locks leave the
kernel for `caelumora-locks`, a service wired by the microkernel. The executor hands every
procedure the `Kernel` and holds a `Weak<Kernel>` to do so, which a crate beneath the kernel cannot
name. The leases' backend (`SessionLocks`) lies in `caelumora-store` and is made by the kernel. And
the building blocks that are steps of procedures keep a reach of their own on public types (issue
[706](706-a-members-reach-is-its-types.md)): made public as they are, whoever holds a
`ChannelLoop` could take them past the locks and checks of their procedure. The plan is
`work/2026-12-21-locks.md`, which comes with the branch.

## Why it matters

Every later move carries procedures out by the executor, and every step in a crate of its own needs
a way to require that its object is held. Without the proof, a step can be public only by trusting
its callers.

## Considerations

Decided by the maintainer on 2026-12-21, from the plan:

- **What a procedure is carried out in** is its context, `Procedure::Context`: the services its
  owner was wired. One context per owner is the target and is built so: the owner's plugin
  declares what its procedures need together, its factory builds the context, and the owner holds
  it with the executor and hands it to each procedure as it runs. The kernel binds its own today
  (`KernelExecutor`, the `Kernel` its context); each later owner builds its context as it moves,
  and issue 682 takes the `Kernel` out of the last. Not the caller handing it at every run, nor a
  procedure holding what it uses, nor a context per procedure, which is a value made per call.
- **The key:** today's `Key` moves into the domain as it is; the table stays concrete. `LockKey`
  comes with the second kind of key, the sessions service's addresses.
- **The registration:** `KernelPlugin` registers `locks`, made of the backends it gathers, as it
  registers `secrets` and `stores`; `SessionLocks` moves to `caelumora-locks`. The stores' step,
  which takes the backends out of the kernel, comes right after this one, before the secrets.
- **`Locked`:** the proof that a procedure holds a key exclusively, borrowed from its locks and had
  in `carry_out` from `&Locks`; it covers what lies beneath the key on its path. A step takes
  `Locked`, not `Locks`: the grant of the one object it changes. The context and the locks are
  parameters of their own; the plan carries what `enumerate` found.
- **The steps that take it:** `ChannelLoop::cancel_actors`, `close_thread`, `start_member` and
  `open_thread`, `SessionController::set_project`, and one step of the session found for a
  procedure that sets its workspace and follows it; each public then, with a private method beside
  it where the loop does the same work itself. `project::controller::lift` and the lifecycle of
  projects take it and stay functions of their module. The reads a procedure asks ahead take none.
- **What can be taken back is a trait**, `Compensation`; today's type is renamed
  `CompensationLog`, a compensation of compensations; a step returns `Compensated<T>`. A step that
  an undo would call again gives its own undo instead, which needs no proof.
- **Two steps on one branch:** the move, then `Locked` with its steps, each reviewed and accepted.
  Before them, a refactoring: `Wiring::failed` and `PluginBuilder::failed` name the client that
  failed, so that no factory names itself.

## Done when

- `caelumora-locks` holds the lock table, the executor, the leases and their backend; the kernel
  binds the executor to itself and uses the service `locks`.
- The steps named take `Locked` and are public; the undos of the steps that give their own are
  theirs; the documents and issue 706 say so.

## History

- **2026-12-21** — Opened with the maintainer's decisions on the questions of the plan.
- **2026-12-21** — The first step, the move, implemented. `Procedure` cannot be implemented over
  `InSession` by a blanket implementation once it is another crate's trait (Rust's orphan rule):
  `procedure_in_session!` implements it for each procedure within a session instead, by two
  generic functions of `in_session`. Only the kernel binds the executor to itself (`lock::bind`).
- **2026-12-21** — The second step implemented. `carry_out` is handed the procedure's locks;
  `Locks::locked` gives the proof of a key held exclusively, also of one beneath it, as the key
  above covers it. The steps require it covered: `ChannelLoop::cancel_actors`, `open_thread`,
  `close_thread`, `start_member`, `SessionController::set_workspace` and `set_project`,
  `SessionAt::set_workspace` (storing and following it, taken back as a whole) and
  `project::controller::lift`. The parts of a procedure that hand a proof on take the locks
  (`take_in`, `thread::open`, `move_to`, the workspace's `attach`). `Compensation` is a trait,
  `CompensationLog` one, and `open_thread` and both workspace steps return `Compensated`.
  `start_member` keeps its reach, as `ResolvedParticipant` is the crate's; the lifecycle of
  projects takes no proof, as the cascade of every holder hands it out (`Cascaded::lifecycle`).
- **2026-12-21** — The third step, decided with the acceptance's question on the reach of the
  executor: an error keeps to the trust boundary it crosses. `SessionError` and `ProjectError`
  no longer wrap the executor's `ProcedureError`: a session another process runs is their
  `RunsElsewhere`, Caelumora ending their `ShuttingDown`, and a fault of the procedure or of the
  leases their `Failed`, judged along its chain as any other failure. A step's proof that does not
  cover what it changes is such a fault too: the second step's `Uncovered` variants are folded
  into `Failed`, the refusal its cause. A model is told a fault of the executor as a failure the
  log explains, no longer in the executor's words. The REST server and the terminal no longer
  link `caelumora-locks`. CODING-GUIDELINES *Types* states the rule, and AGENTS.md names the API
  the frontends are handed among the trust boundaries.
- **2026-12-21** — A fault older than the work, found in the review of the third step: an executor's
  answer passed on bare in `anyhow` (a kernel gone as a session opened) was told as a failure, 500,
  not as Caelumora ending, 503 `shutting_down`. `From<anyhow::Error> for SessionError` tells it as
  the executor's answer is, held by a test.
- **2026-12-21** — Steps from the acceptance, with the maintainer: `ProjectError` tells a session
  another process runs as one variant, `RunsElsewhere(Option<SessionId>)`, named to who may read
  it, `SessionElsewhere` gone; what `refused` answers whom is held by a test. `ScopeNotEmpty` lies
  in the domain (`caelumora_domain::scope`), judged for users by the API, and the REST server no
  longer links `caelumora-entity`. `scripts/type-size.sh` leaves out an item guarded for tests,
  `cfg(any(test, …))` too, up to its end, no longer the rest of its file: `ChannelLoop` counts
  150, not 100. Its size is issue
  [708](708-the-channel-loop-is-still-one-type-of-some-150-methods.md).
- **2026-12-21** — Accepted by the maintainer and merged into `main`; done. Of *Done when*, two
  steps take no proof of the lock, as the maintainer accepted: `start_member` stays crate-private,
  and the projects' lifecycle takes none (issue
  [706](706-a-members-reach-is-its-types.md)). The proof is no boundary against plugins yet; that
  boundary comes with the service `locks` alone making the executor.
