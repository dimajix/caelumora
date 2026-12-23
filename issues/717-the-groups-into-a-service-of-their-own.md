# 717 — The groups into a service of their own

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** The groups - the teams, their manager and controllers, and the groups of the participants of sessions, channels and projects - lie in the kernel and are made by its builder, which also binds the memberships the policies read to its store of groups, so that the groups are no service and the policies stay registered by the kernel's plugin.

## The problem

Issue [696](696-the-subjects-into-crates-of-their-own.md) moves the kernel's subjects into crates
of their own; the groups come after the users (696, *Considerations*). Today:

- The module `group` of the kernel (`caelumora-kernel/src/group/`) holds the `GroupManager`, the
  `TeamController`, `GroupSpec`, `GroupError`, the `ParticipantGroups` - the dependent part of the
  lifecycles of sessions, channels and projects that keeps their groups - and the `GroupView`. All
  but the view use no other module of the kernel; the view is a node of the kernel's views
  (`session::view`).
- The `KernelBuilder` makes the lifecycle of groups, the `ParticipantGroups` and the
  `GroupManager`, and hands them to the lifecycles of sessions, channels and projects, to the
  managers and, as `NamedGroups`, to the plugins.
- The policies learn who belongs to a group from the store of groups (`StoreMemberships`), which the
  kernel binds once it has opened its stores. Since `caelumora-security` cannot make the
  memberships - `caelumora-store` links it -, the service `policies` is registered by
  `KernelPlugin` "until the groups leave the kernel" (issue
  [693](693-the-microkernel-beside-the-kernel.md), question 7 of its plan).

## Why it matters

The groups decide who may read what an access list names; as long as the kernel makes them and
binds their memberships, the policies depend on the kernel being built.

## Considerations

- The pattern is the users' ([716](716-the-users-into-a-service-of-their-own.md)): a crate of the
  subject, whose plugin of the microkernel registers the service, which provides its manager and
  its dependent part to the services; the kernel is handed them by the wiring.
- The service uses the stores, the event bus, the policies and the users (`NamedUsers`).
- The `GroupView` is a node of the kernel's views, which reach every kind: it stays with them until
  the views are cut with the client API (692, step 6).
- Who binds the memberships, and where the service `policies` goes, is the plan's question: the
  decision of 693 assumed that `caelumora-security` could register it once the groups have left.
- A binding of the microkernel holds what it is bound to strongly, as a use does; a provider that
  holds its holder breaks the cycle by a weak reference. The microkernel is to break such cycles
  too, at a shutdown of the program, which it does not have yet (decided 2026-12-23).

## Done when

- `caelumora-groups` registers the service of the groups by a plugin of its own, and the kernel has
  no module `group`.
- The kernel's builder makes no `GroupManager` and no `ParticipantGroups`, and binds no memberships.
- CRATES.md, ARCHITECTURE.md, SECURITY.md and PLUGINS.md say where the groups lie.

## History

- **2026-12-23** — Opened as the groups' step of
  [696](696-the-subjects-into-crates-of-their-own.md), after the users'.
- **2026-12-23** — The maintainer decided the cut: the policies become a service of
  `caelumora-security`, and the groups answer the memberships, by a binding of the microkernel
  (`Binding`, a step of its own before), which holds what it is bound to strongly.
- **2026-12-23** — Done in three steps: the microkernel binds (`ServiceDecl::binds`, `Binding`);
  the policies are the service `policies` of `caelumora-security` (`PoliciesPlugin`), which binds
  the memberships; the groups are the service `groups` of `caelumora-groups` (`GroupsPlugin`),
  which provides the `GroupManager`, the `ParticipantGroups` and the memberships of its store. The
  `GroupView` stays with the kernel's views. With the maintainer's decision, what is done as the
  system is done "in the system's name" throughout the code and the documents.
