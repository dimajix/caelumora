# 716 — The users into a service of their own

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** The users - their manager, their controllers and the backends that know them - lie in the kernel and are made by its builder, so that the users are no service the other services are wired with, and whoever authenticates a user links the kernel.

## The problem

Issue [696](696-the-subjects-into-crates-of-their-own.md) moves the kernel's subjects into crates
of their own; the users are the next it cuts clearly (696, *Considerations*). Today:

- The module `user` of the kernel (`caelumora-kernel/src/user/`) holds the `UserManager`, the
  `UserController`, the `UserBackend` with `Credential` and `AuthError`, and the backends `file`
  and `accept_any`. It uses no other module of the kernel: the entity machinery, the events, the
  stores, the policies and the factory alone.
- The `KernelBuilder` gathers the user backends (`gathered(wiring, user::register_backends)`),
  makes their chain the configuration names (`users`) and the `UserManager`, and hands it to the
  groups, the agents, the projects and the sessions.
- The REST server and the terminal reach the users through the kernel (`Kernel::user_manager`) and
  link it for `UserManager`, `UserController`, `Credential` and `AuthError`.

## Why it matters

Authentication is the trust boundary of every frontend. As long as the kernel makes the users, the
login depends on the whole kernel, and no service but the kernel can be wired with them.

## Considerations

- The pattern is the secrets'
  ([714](714-the-secrets-into-a-service-of-their-own.md)): a crate of the subject, whose plugin of
  the microkernel registers the service, which gathers the backends the plugins bring after its
  own (`ServiceDecl::needs`, `Wiring::all`) and provides the `UserManager` to the services; the
  kernel is handed it by the wiring.
- The service uses the stores (`users`, `user_profiles`), the event bus, the policies and the
  secrets: its backends are given the policies, the secrets and the store of the users, as today.
- The design (section 8) names the crate `caelumora-identity`; the plan decides the name.

## Done when

- The users' crate registers the service of the users by a plugin of its own, with its backends
  `file` and `accept_any`, and the kernel has no module `user`.
- The kernel's builder makes no `UserManager` and is handed it by the wiring.
- CRATES.md, ARCHITECTURE.md, SECURITY.md, PLUGINS.md and CONFIGURATION.md say where the users
  lie.

## History

- **2026-12-22** — Opened as the users' step of
  [696](696-the-subjects-into-crates-of-their-own.md), the subjects cut clearly going first.
- **2026-12-22** — The maintainer decided the crate's name: `caelumora-users`, the name of the
  module, the types, the section of the configuration and the service.
- **2026-12-23** — Done: the users are the crate `caelumora-users`, whose `UsersPlugin` registers
  the service `users` over its own backends, `file` and `accept_any`, and those the plugins bring;
  the kernel has no module `user` and is handed the `UserManager` by the wiring.
