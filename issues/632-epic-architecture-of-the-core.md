# 632 — Epic: the architecture of the core

**Status:** open
**Type:** epic
**Priority:** medium
**Area:** Code structure
**Summary:** Epic for the architecture review of the core of 2026-11-29: the bracket around issues 633–665, which make the core's concepts general - one machinery for entity kinds, one actor contract with capabilities, one model of operations, one record of what happened, one writer of a channel's state - so that a feature stops changing the core in many places, and their recommended order.

## The problem

Half of all commits of the four weeks before the review touched the core, and 107 of the 294 that
name an issue were refactorings. The architecture review
([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), with the
seven reviewers' reports in [its folder](../work/2026-11-29-architecture-review/)) found three
causes:

- **Facts held in several places.** A new axis - threads (602), the owner's reasoning for the
  readers of an agent's context (628, 630), a new kind of event (621) - had to visit every holder of
  the same fact: thread membership in four places, who sees what in method pairs on five types, one
  happening in four representations.
- **Missing generics for what every kind has.** The store's bookkeeping, name, description and
  access list, the lifecycle with what lies in a scope and behind an entity, the views, the access
  questions, who may own what is made - written per kind. Issue 492 touched 70 files, 498 the same
  13 lines in 13 kinds.
- **Tests coupled to the how.** The security suites assert literal transcripts, so a refactoring
  reads as a change of permissions.

## The frame

Decided with the maintainer on 2026-11-29, by twelve answers recorded in section 12 of the review:

- **Users and agents** differ where one is a person and the other acts with its owner's rights:
  whoever answers for something is a person (later an organisation, 340); only persons approve and
  answer questions in person. Everything else is a capability or a policy, keyed as such.
- **Approval** is needed where someone acts with the rights of one who did not agree; a person's
  invocation of an agent's operation is a call, approved by being made by one who answers for the
  agent. Whether a call is a public act is declared by the operation.
- **The kernel and the library**: the kernel enforces access to its resources in the actor's name;
  a library is trusted for honesty. The mental model is a process boundary: libraries are designed
  as if they ran in a process of their own.
- **State and runtime are cut apart**: a `ChannelStateController` writes a channel's state, the
  running objects orchestrate actors and reconcile; procedures change stored state and do not start
  sessions; the lock table holds a session against other processes.
- **Several instances** (122) are not on the roadmap, but every decision keeps them open: a session
  runs in exactly one instance; everything else stays in step through stored state and global
  events.
- Procedures, views, controllers, components and the crate cut are kept as concepts; the review
  lists in its Appendix B what was examined and kept.

## Recommended order

Within a phase, steps without a change of behaviour come before those with one; each issue is
reviewed and committed step by step. The state and the runtime come before the rest of the machinery
of entity kinds, since `ChannelLoop` is where most issues of the later phases would change code that
658 then moves again (History, 2026-11-30).

1. **First, no change of behaviour.**
   [633](633-the-security-suite-asserts-literal-transcripts.md) (the suites, first, since it makes
   every later refactoring cheaper to review),
   [656](656-a-library-is-promised-to-be-trusted-for-nothing.md) (documents),
   [634](634-names-that-mean-several-things-in-the-core.md),
   [635](635-backends-registered-twice-replace-without-a-word.md),
   [636](636-a-procedure-is-defined-as-a-lifecycle-change.md),
   [637](637-every-kind-carries-the-stores-bookkeeping.md).
2. **The controllers.** [638](638-attributes-are-changed-by-copies-per-kind.md), whose one registry
   of controllers lets a session's and a channel's controllers be reached whether they run or not.
3. **State and runtime.**
   [657](657-the-state-store-is-written-per-state-kind.md),
   [658](658-the-channel-loop-holds-state-and-runtime-at-once.md),
   [659](659-procedures-start-a-session-to-change-it.md).
4. **The rest of the machinery of entity kinds.**
   [641](641-who-may-own-what-is-made-is-decided-in-twelve-places.md) (once its interface is
   decided, before 639 if it can be),
   [639](639-a-kinds-lifecycle-is-assembled-from-five-pieces.md),
   [640](640-views-and-access-questions-are-written-per-kind.md),
   [642](642-kernel-acts-are-variants-instead-of-verbs.md),
   [680](680-documents-are-made-past-their-lifecycle.md),
   [681](681-managers-answer-questions-that-are-not-the-makers.md).
5. **Actors and operations.**
   [667](667-an-agents-state-machine-is-implicit.md) (before 643, whose `Turns` facet depends on
   how the agent's state is cut),
   [668](668-the-work-of-a-turn-is-not-composed.md) (on 667),
   [643](643-the-actor-trait-is-an-agents-trait.md),
   [644](644-the-actor-runtime-takes-the-work-at-every-call.md),
   [645](645-tools-and-commands-are-described-twice.md) (step 1),
   [649](649-users-and-agents-differ-without-a-reason.md),
   [648](648-approvals-and-questions-are-implemented-twice.md),
   [645](645-tools-and-commands-are-described-twice.md) (step 2).
6. **The record.**
   [650](650-the-history-records-a-copy-of-the-event.md),
   [651](651-who-sees-what-is-decided-by-method-pairs.md),
   [652](652-a-person-is-told-by-the-chat-role.md),
   [653](653-the-agent-sides-recording-rules-lie-in-the-domain.md),
   [654](654-a-clearance-is-not-the-flow-rule.md),
   [655](655-a-person-reads-a-channel-whole-or-not-at-all.md) (its questions first); then
   [645](645-tools-and-commands-are-described-twice.md) (step 3).
7. **The moderator and delegation.**
   [660](660-the-moderator-is-a-facet-nobody-can-implement.md),
   [661](661-delegation-is-followed-twice.md) (its check first).
8. **Addressing.** The containment address is decided within issue
   [556](556-what-an-id-lies-in-is-found-by-searching.md) (the review's T8: one typed locator for
   stable containment, passed beside opaque ids); then
   [662](662-participation-is-written-per-place.md).

At any time, when the module is changed anyway:
[663](663-component-registry-and-kinds-small-findings.md),
[664](664-views-hand-out-running-loops.md),
[665](665-smaller-findings-of-the-architecture-review.md),
[677](677-a-kind-without-a-controller-has-its-attributes-written-by-its-manager.md),
[678](678-manager-names-several-roles.md),
[679](679-the-groups-of-participants-are-a-copy-of-the-participants.md),
[682](682-what-is-left-of-the-session-manager.md).

## Recorded decisions this epic reopens

Each is recorded in the issue concerned's History as the step that changes it is decided: 28
(645), 133 (654), 174 (660), 198 (633), 211 (653), 223 (650), 323 cut 1 (642), 323 cut 3
and 71 (640), 520 step 1 (663), 557 T2 (664), T3 (661) and "a person branches once" (649), 593
(636, 658, 659), 594 D2 (649), 628 (651), 65 (657). Issues 559 and 604 are closed as accepted by
656.

## Done when

- The issues above are done or decided against, and ARCHITECTURE.md describes the core as the
  review's target picture, as far as it was carried out.

## History

- **2026-11-29** — Opened from the architecture review of the core and the maintainer's answers to
  its twelve questions, as the bracket around the issues opened from it.
- **2026-11-30** — The order revised with the maintainer, as 636 was looked at: 659 builds on the
  one registry of controllers of 638, so that a session's and a channel's controllers are reached
  whether they run or not, and on the `ChannelStateController` of 658, which builds on 657. And
  `ChannelLoop` is where most issues of the phases 3 and 4 would change code that 658 then moves
  again - 643 (capabilities by kind of actor), 649 (nudges, mentions, threads), 650 to 652 (what
  is recorded and who sees it), 660 (the moderator) -; taken apart first, it receives their changes
  in their place. 641 depends on no other issue, and done before 639 takes the scattered ownership
  checks out of the managers before they are rebuilt.
- **2026-11-30** — The recommended order rewritten as revised above, at the maintainer's request.
- **2026-12-03** — [667](667-an-agents-state-machine-is-implicit.md) (the agent's state machine)
  and [668](668-the-work-of-a-turn-is-not-composed.md) (the work of a turn composed) opened with
  the maintainer and added to phase 5: the review cut the actor's interface (T2) but did not look
  at the agent's inside. 667 comes before 643, since the `Turns` facet and its `TurnStep` follow
  from how the agent's state is cut.
- **2026-12-05** — [639](639-a-kinds-lifecycle-is-assembled-from-five-pieces.md) done: a kind's
  lifecycle is complete in its `Lifecycle`, what lies in a holder is the domain's to say
  (`LiesIn`), the cascade of a holder is written once (`procedure::holder`), and the register of
  running sessions is an object of its own (`SessionRegister`). Its findings are opened as issues
  of this epic:
  [677](677-a-kind-without-a-controller-has-its-attributes-written-by-its-manager.md),
  [678](678-manager-names-several-roles.md),
  [679](679-the-groups-of-participants-are-a-copy-of-the-participants.md),
  [680](680-documents-are-made-past-their-lifecycle.md) (what 639's *Done when* is not met in
  for), [681](681-managers-answer-questions-that-are-not-the-makers.md) and
  [682](682-what-is-left-of-the-session-manager.md); 680 and 681 belong to phase 4, beside 640
  and 642, the others to no phase, taken when their modules are changed; the recommended order
  says so. Next: [640](640-views-and-access-questions-are-written-per-kind.md).
- **2026-12-06** — [640](640-views-and-access-questions-are-written-per-kind.md) done: the views
  of stored entities are one node and navigation (`EntityView`), the access questions about a verb
  on one entity one question (`AccessQuestions::may`), `view/mod.rs` split by concern; the
  findings in the documents around it are fixed. Next:
  [642](642-kernel-acts-are-variants-instead-of-verbs.md).
- **2026-12-06** — [642](642-kernel-acts-are-variants-instead-of-verbs.md) done: the acts of the
  kernel on one entity are verbs of its kind, each saying what entitles one to it (`Entitlement`),
  an agent acting as itself in the place it takes part in; what someone wrote is one action
  (`Authored`). Next: [680](680-documents-are-made-past-their-lifecycle.md).
- **2026-12-06** —
  [677](677-a-kind-without-a-controller-has-its-attributes-written-by-its-manager.md) taken before
  [680](680-documents-are-made-past-their-lifecycle.md), with the maintainer: a new version of an
  artifact is a write of its controller, which 677 gives every kind with attributes; 680 follows
  it.
- **2026-12-10** — [689](689-the-channel-loop-holds-its-actors-tasks-and-table-itself.md) opened
  with the maintainer: `ChannelLoop` cut into the parts it orchestrates, the tasks of its actors
  (`RunningActors`) and the table of its participants (`ChannelActors`); a refactoring without a
  change of behaviour, before [660](660-the-moderator-is-a-facet-nobody-can-implement.md) and
  [662](662-participation-is-written-per-place.md).
- **2026-12-11** — [646](646-a-persons-invocation-of-an-agents-operation-is-a-command-turn.md)
  and [647](647-agents-cannot-invoke-the-kernels-operations.md) merged into
  [645](645-tools-and-commands-are-described-twice.md) as its steps 2 and 3, with the maintainer:
  one model of operations, which tools and commands both reach, whatever their place. The order
  above stays, by the steps.
- **2026-12-18** — Continued by epic [692](692-epic-a-service-architecture.md), the service
  architecture. Of the open issues here, 681 is closed and 556 decided by it, parts 1 and 3 of 664
  are its step 0 and 673 its step 6; 678, 684, 685, part 2 of 664 and 682 but its log of ids are
  answered by its design. 660, 661, 662, 665, 669, 670, 675, 676, 683 and 682's log of ids are the
  sessions service's own or the REST server's, and wait or are taken by priority outside its steps;
  part 4 of 664, the roles and compartments as configuration, stays here.
- **2026-12-19** — [684](684-plugins-keep-their-controllers-past-the-kernels-registry.md) taken
  into epic [692](692-epic-a-service-architecture.md), as the step after its step 3.
