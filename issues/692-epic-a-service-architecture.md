# 692 — Epic: a service architecture

**Status:** open
**Type:** epic
**Priority:** medium
**Area:** Code structure
**Summary:** Epic for cutting today's kernel into services that find each other through a microkernel: the kernel is cut by layer, one subject's parts lying in several of its directories, most of its modules reference each other in one cycle, and services, components and frontends are wired in several ways, so that no boundary between subjects shows in the crates or holds in the wiring.

## The problem

The modules of `caelumora-kernel` that reference each other in a cycle - `channel`, `procedure`,
`view`, `controller`, `actor`, `session`, `command`, `moderator` - hold most of its lines (the
design's section 2 measures them). What belongs to one subject lies in several directories, one per
layer: the groups in `group/`, `controller/team.rs` and `view/group.rs`. Services are fetched from
the kernel, plugins register through builders of their own, components through the
`ComponentRegistry`, and a frontend is handed the kernel; which code may reach which interface is
held by convention, by the two levels of trust (issues
[516](516-the-runtime-trusts-the-agents-linked-into-it.md) and
[517](517-the-model-offers-libraries-what-only-the-kernel-may-decide-by.md)), and by review.

## The decision

The design is [work/2026-12-18-service-architecture.md](../work/2026-12-18-service-architecture.md),
validated by its prototype
([work/2026-12-18-service-architecture/](../work/2026-12-18-service-architecture/)), whose README
says what it showed and what it simplifies. In short: every subject is a service with a public
interface and a private implementation; a microkernel, which knows no domain, wires services,
components and frontends by one pattern and refuses an interface to a client its reach does not
admit; circles of trust (microkernel, platform, agent side, outside), held by crates, and roles
within them, held by the wiring, are two axes; a subject in several circles is one crate per
boundary; a procedure across services takes the services' steps with the proof of a held lock.
The sixteen questions of its section 10 and the findings of three reviews are decided there.

## The order

The steps of the design's section 11, each reviewed and committed on its own:

0.  **Before:** [681](681-managers-answer-questions-that-are-not-the-makers.md) closed, its step 2
    going with [685](685-the-views-find-each-kinds-store-by-hand.md) into this design; parts 1 and 3
    of [664](664-views-hand-out-running-loops.md);
    [556](556-what-an-id-lies-in-is-found-by-searching.md) decided; the measurements of the design
    taken again (sections 2, 7, 8, 10 and 11, by the prototype's `measure.sh`).
1.  **The prototype** and the decisions - done.
2.  *Folded into step 5* (decided 2026-12-19).
3.  **The entity machinery into a library:** [694](694-the-entity-machinery-into-a-library.md);
    after it, the memory's and the notes' reservations stored and their controllers kept in a
    `LiveRegistry` of their own:
    [684](684-plugins-keep-their-controllers-past-the-kernels-registry.md).
4.  **The kernel transposed within its crate**, the `ControllerManager` dissolved:
    [695](695-the-kernel-transposed-from-layers-to-subjects.md).
5.  **The subjects into crates of their own:**
    [696](696-the-subjects-into-crates-of-their-own.md), the first move bringing the microkernel
    with the policies, the event bus, the secrets, the stores and the kernel:
    [693](693-the-microkernel-beside-the-kernel.md).
6.  **The sessions service's client API:** [673](673-the-rest-routes-act-on-running-loops.md), with
    the person's actor. With it the checks of the reach (design, section 5) that no step has yet:
    the circles of the agent side and the roles `Procedure` and `Component` in the microkernel, the
    frontends' declarations (`FrontendDecl`) of the subjects' APIs in place of the kernel, the table
    `[workspace.metadata.reach]` with its script in place of `scripts/check-library-deps.sh`, and a
    check that an interface hands out nothing past the reach of its client.
7.  **One container:** [697](697-one-container-for-services-and-components.md).
8.  **The words of the cut:** service, plugin, library and system service sharpened and told
    apart. They mix independent axes today: where a part is registered and made (the
    microkernel, the `KernelBuilder`, the `LibraryBuilder`), how far it is trusted (it decides, or
    it is the agent side), what it offers an agent's work (a reader and a writer), and the crate
    it comes in; "plugin" names both a crate and a level of trust. Each axis gets one word, decided
    with the maintainer, and GLOSSARY.md and ARCHITECTURE.md say them.

## What it answers

Of epic [632](632-epic-architecture-of-the-core.md): [678](678-manager-names-several-roles.md),
[685](685-the-views-find-each-kinds-store-by-hand.md) and
[682](682-what-is-left-of-the-session-manager.md) but its log of ids; part 2 of
[664](664-views-hand-out-running-loops.md). It reopens the crate cut of the review of 2026-11-29
and decisions of 516, 517, 296, 229, 593, 685 and 525 (the design's section 9). Waiting, the
sessions service's own or the REST server's: 660, 661, 662, 665, 669, 670, 675, 676, 683 and 682's
log of ids. Part 4 of 664, the roles and compartments as configuration, the design does not decide:
it stays with epic 632.

## Done when

- The steps 3 to 7 are done, 684 with step 3: today's kernel is gone, its subjects are services
  in crates of their own, and everything is wired through the microkernel.
- Step 8 is done: each axis of the cut has one word, in the code and the documents.
- The reach of the design's section 5 is checked, not held by review:
  - every row of its table is held by the wiring, each by a test that a client of a role it does
    not admit is refused;
  - a frontend is handed only the interfaces it declares, each a subject's API, and the
    declarations measure what the APIs offer;
  - the circle of every crate is given in `[workspace.metadata.reach]` and checked by a script
    over `cargo metadata`, which replaced `scripts/check-library-deps.sh`;
  - an interface hands out nothing its client's reach does not admit, checked by a tool: a
    subject's API names in its signatures the types of APIs, of the domain and of the wire alone,
    no manager, lifecycle or store.

## History

- **2026-12-18** — Opened with the maintainer, once the design and its prototype were decided and
  committed (`service-architecture`), and issue 690 had landed.
- **2026-12-19** — The maintainer decided the questions of the plan of step 2 and those left from
  step 0. Step 2 is folded into step 5: its first move brings the microkernel with three services,
  the policies, the event bus and the kernel (registered by `KernelPlugin`), made, then opened
  (issue [693](693-the-microkernel-beside-the-kernel.md)). The `ControllerManager` dissolves in
  step 4 ([695](695-the-kernel-transposed-from-layers-to-subjects.md)), each service holding the
  registry of its kind. [681](681-managers-answer-questions-that-are-not-the-makers.md) stays
  done, its rest [685](685-the-views-find-each-kinds-store-by-hand.md)'s;
  [673](673-the-rest-routes-act-on-running-loops.md) takes this epic as its own, as step 6;
  [556](556-what-an-id-lies-in-is-found-by-searching.md) is closed with its decision, its
  implementation [696](696-the-subjects-into-crates-of-their-own.md)'s. *The order* says so.
- **2026-12-19** — A step after step 3 decided by the maintainer, from the plan of
  [694](694-the-entity-machinery-into-a-library.md): the memory's and the notes' reservations of
  new numbers are stored in their documents, not held by their controllers, so that their managers
  keep the controllers weakly in a `LiveRegistry` of their own, as every service, and - once
  `reserve_id` writes on the revision it read (issue 492) - two processes sharing the stores no
  longer hand out one number twice. It answers
  [684](684-plugins-keep-their-controllers-past-the-kernels-registry.md), which is its issue, and
  builds on the registry step 3 makes public.
- **2026-12-19** — [684](684-plugins-keep-their-controllers-past-the-kernels-registry.md) takes
  this epic as its own, after step 3; *The order* and *Done when* say so, and *What it answers*
  no longer counts it among epic 632's.
- **2026-12-19** — [703](703-what-goes-with-an-entity-is-one-concept.md) renamed what goes with an
  entity before step 4. Its step 2 belongs to this epic: once the cascade of a holder no longer
  takes the `&Kernel`, `Within` merges into `HeldKind`, and `ScopedEntities` and `Cascaded` go.
- **2026-12-20** — Step 4 ([695](695-the-kernel-transposed-from-layers-to-subjects.md)) done
  and accepted.
- **2026-12-20** — The maintainer decided that the first move of step 5 makes the secrets and the
  stores services too, five instead of three
  ([693](693-the-microkernel-beside-the-kernel.md)), so that the stores open themselves and the
  kernel opens its seed alone. *The order* names the five.
- **2026-12-21** — The maintainer decided, with the plan of
  [707](707-the-locks-into-a-service-of-their-own.md), that a frontend is handed one API per subject
  (`Sessions`, `Projects`, …, in the module `api` of the subject's crate), provided by the subject's
  service where its acts are its own and by `caelumora-procedures` where they cross services;
  `Procedures` is no interface for frontends. The locks' crate keeps its name, and
  `caelumora-procedures` its own (the design, section 7).
- **2026-12-21** — The maintainer decided, with the plan of
  [707](707-the-locks-into-a-service-of-their-own.md), that each owner of procedures carries them
  out in a context of its own (`Procedure::Context`): its plugin declares what its procedures need,
  its factory builds the context, and it holds the context with the executor. The kernel is the
  first owner (`KernelExecutor`); issue 682 takes the `Kernel` out of the last.
- **2026-12-21** — The locks lie in `caelumora-locks`, a service that `KernelPlugin` registers
  (707, its first step); `Key` lies in the domain.
- **2026-12-22** — [684](684-plugins-keep-their-controllers-past-the-kernels-registry.md) done:
  the memory's and the notes' reservations are stored in their ledgers, and their managers keep
  their controllers weakly in a `LiveRegistry`.
- **2026-12-23** — Step 8 added by the maintainer, from the glossary of issue
  [718](718-an-agent-finds-its-way-by-reading-the-code.md): the words service, plugin, library and
  system service mix independent axes and are sharpened with the cut that moves them.

- **2026-12-23** — The maintainer decided that the reach is part of *Done when*: the design states
  it (section 5), but the epic could have been closed without it being checked. The checks no step
  had are given to step 6. Found with the plan of
  [722](722-the-projects-into-a-service-of-their-own.md): the kernel hands the frontends the
  `AgentManager` and the `ProjectManager` whole (`Kernel::agent_manager`), which the wiring cannot
  see, and with them `AgentManager::exists` and `live_personality`, which read in the system's name;
  they wait for the APIs of step 6.
- **2026-12-23** — Corrected: the frontends declare what they use already (`FrontendDecl`), the
  kernel alone; step 6 has them declare the subjects' APIs in its place.
- **2026-12-24** — Point 8 opened as issue [725](725-the-words-of-the-cut.md), with trust in
  place of circle and library as a crate of no particular role or trust.
- **2026-12-24** — Decided with the maintainer, on whether the microkernel lowers the complexity
  or raises it: the cut into crates by subject and trust is a gain on its own, the wiring by type
  is proven at the end. Two rules for the way there:
  - **A last step, the consolidation**, after 697: what the transition left is merged, measured by
    the mechanisms that wire by type, the methods of the `KernelBuilder` (40 on this day), the
    bindings, and the places that list the platform (the app's and the test world's two). The
    two containers become one mechanism on the factory's engine where they differ only in it,
    keeping the services' and the components' lifetime and trust apart.
  - **A binding names its cycle.** A `Binding` breaks a cycle of services that ask each other; its
    doc comment says which cycle and what would dissolve it, so that the cycle is questioned
    again, not kept by habit. The registry of the components' service (724) dissolves once the
    plugins register their kinds through an extension point of the microkernel.
- **2026-12-24** — Decided with the maintainer in 726: an interface bound is handed to any
  number of services that bind it, and used by any service or frontend, as its reach admits; only
  an extension point has one service, its collector. What a service needed as an extension point
  it collects (`ServiceDecl::collects`, `Wiring::collected`), so that the word says what sets it
  apart from a use and a binding.
- **2026-12-25** — Step 8 is done (issue [725](725-the-words-of-the-cut.md)): trust, role,
  interface, plugin, library and program each have one word, in the code and the documents; who
  registered something is the factory's `Registrar`, derived by the microkernel from the
  provider's trust; CRATES.md draws the crates by where they lie, from the lists the check of
  their links reads. Under step 5, the subjects on both sides lie in a crate per boundary
  ([728](728-the-subjects-on-both-sides-into-a-crate-per-boundary.md)).
- 2026-12-25 — The maintainer decided that the cut carries on in an epic of its own, not nested
  under this one: [730](730-epic-the-services-cut-by-subject.md) takes the wire into crates of
  their own, the routes of the other services and the cut of the domain, once this epic is done.
- 2026-12-25 — Decided with issue
  [731](731-the-procedures-across-services-into-a-crate-of-their-own.md): the kernel's binding of
  the executor is named for what it is, `Kernel::executor` in place of `Kernel::procedures`, so
  that it is not read as `Procedures`, which carries out the procedures across services; in step 6.
