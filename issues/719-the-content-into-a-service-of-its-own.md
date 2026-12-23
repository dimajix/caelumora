# 719 — The content into a service of its own

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** Where binary content lies - the storages of content, their backend `local` and what writes a file whole - is a module of the kernel, whose builder gathers the backends of content and makes the storages the configuration names, so that the plugin that brings the backend `home` links the kernel for it.

## The problem

Issue [696](696-the-subjects-into-crates-of-their-own.md) moves the kernel's subjects into crates of
their own. Today:

- The module `content` of the kernel (`caelumora-kernel/src/content/`) holds `ContentStorage`,
  `keep_digested`, the backend `local` (`LocalContentStorage`) and `local_file`, which writes a file
  whole or not at all (`write_whole`). It uses no other module of the kernel; the local storage of
  workspaces shares `local_file`.
- The `KernelBuilder` gathers the backends of content, its own `local` and those the plugins bring,
  and makes the storages that `content.storage` names, given the policies and the secrets. It hands
  them to the attachments and, by `content_storages`, to the plugins: the artifacts.
- `caelumora-store-home` links the kernel only for `ContentStorage` and `LocalContentStorage`, which
  its backend `home` is built on.

## Why it matters

As long as the kernel makes the storages of content, a backend of content links the kernel, and the
content cannot be had without it. The design of the service architecture puts it beneath the
sessions and the artifacts, as a service of its own (`work/2026-12-18-service-architecture.md`,
question 15).

## Considerations

- The pattern is the secrets' ([714](714-the-secrets-into-a-service-of-their-own.md)): a crate of
  the subject, whose plugin of the microkernel registers the service, which gathers its own backends
  and those the plugins bring (`BackendFactories<dyn ContentStorage>`) and makes what the
  configuration names; the kernel is handed what it provides by the wiring.
- What the service provides, and what its backends are given, is the plan's question.
- `local_file` is shared with the local storage of workspaces, which stays in the kernel until the
  workspaces' step; the design puts it into `caelumora-content`.
- The key spaces of the owners (`attachments/…`, `artifacts/…`) as the service's to give is
  proposed, not decided (the design, section 4); it changes what an owner may do, and is not part of
  this step. Each owner keeps to its prefix by convention, as today.
- The attachments stay in the kernel: they are part of the sessions service (question 15).
- The content comes before the agents, projects and templates of 696's order: its cut needs nothing
  of them, while the agents wait for the agent side's runtime to be renamed.

## Done when

- `caelumora-content` registers the service of the content by a plugin of its own, and the kernel
  has no module `content`.
- The kernel's builder gathers no backend of content and makes no storage of content.
- `caelumora-store-home` does not link the kernel.
- CRATES.md, ARCHITECTURE.md, STORAGE.md and PLUGINS.md say where the content lies.

## History

- **2026-12-23** — Opened as the content's step of
  [696](696-the-subjects-into-crates-of-their-own.md), after the groups'.
- **2026-12-23** — The maintainer accepted the plan: the service provides the storages by their
  names (`NamedBackends<dyn ContentStorage>`), and its backends are given the policies and the
  secrets, as the kernel gave them.
- **2026-12-23** — Done: the storages of content are the service `content` of `caelumora-content`,
  which provides them by their names to the kernel, and `caelumora-store-home` no longer links the
  kernel.
