# 723 — The templates into a service of their own

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** The session templates have no owner: the kernel hands out their store (`EntityStores::session_templates`), which the REST server and the terminal read the templates from and the procedure that makes a session of one reads it from, and the kernel's builder makes their lifecycle among the kinds that lie in scopes, so that the templates are no service.

## The problem

Issue [696](696-the-subjects-into-crates-of-their-own.md) moves the kernel's subjects into crates
of their own; the templates come after the projects
([722](722-the-projects-into-a-service-of-their-own.md)). Today:

- A session template (`caelumora_domain::template::SessionTemplate`) is stored in the entity
  stores. Nothing owns it: the kernel hands the store out with the others
  (`Kernel::entity_stores`).
- The REST server lists the templates a user may start a session of by that store
  (`routes/templates.rs`), and so does the terminal (`caelumora-tui/src/sessions.rs`), each in the
  user's name.
- Making a session of a template reads it from the store too (`procedure/template.rs`), and
  resolves what it names: the agents, the workspace, the channels.
- The `KernelBuilder` makes the templates' lifecycle among the kinds whose documents holders hold
  in their scopes (`held_kinds`); it announces nothing and guards no holder, since only the seed
  makes templates, writing them into their store directly.

## Why it matters

As long as the templates are read by a store the kernel hands out, a frontend reaches them past any
service, and a second service that needs them reaches them through the kernel.

## Considerations

- The design ([work/2026-12-18-service-architecture.md](../work/2026-12-18-service-architecture.md),
  section 8) gives `caelumora-templates` the session templates: kept, read as far as a user may
  start a session of them, taken from the seed. The entity stays in the domain, which builds a
  `Session` of it and whose wire names it.
- The resolution of what a template names is the orchestrator's (`caelumora-procedures`, the
  design's section 7), with the procedure that makes a session of a template: it stays in the
  kernel until the orchestrator's step, and reads the template by the templates' service.
- The pattern is the groups' ([717](717-the-groups-into-a-service-of-their-own.md)), the agents'
  ([721](721-the-agents-into-a-service-of-their-own.md)) and the projects' (722); unlike theirs,
  the templates have no manager and no controller today, since nobody changes one but the seed.
- The seed writes templates into their store directly; it stays so until the seed's step, as it
  does for personalities (721).
- Issue [675](675-a-templates-access-lists-are-checked-only-when-a-session-is-made.md), that a
  template's access lists are checked only as a session is made of it, is the store's validation
  and not this step's.

## Done when

- `caelumora-templates` registers the service of the templates by a plugin of its own, and the
  REST server, the terminal and the procedure that makes a session of a template read templates by
  it, not by the entity stores.
- The kernel's builder makes no lifecycle of templates.
- CRATES.md, ARCHITECTURE.md and PLUGINS.md say where the templates lie.

## History

- **2026-12-23** — Opened as the templates' step of
  [696](696-the-subjects-into-crates-of-their-own.md), after the projects' (722).
- **2026-12-24** — The maintainer decided on the plan: the service comes now and provides the
  lifecycle alone. The seed's step (696) gives it the section `session_templates`, and the client
  API (692, step 6) its views. `EntityStores::session_templates` stays for the views, the seed, the
  procedure and the tests.
- **2026-12-24** — Unlike *Done when*, neither the frontends nor the procedure read templates by the
  service. Until the views are cut (692, step 6), the frontends read them by a node of the kernel's
  views (`TemplateView`), as the agents and projects. The procedure that makes a session of one
  reads it by the store, as a procedure may, until the orchestrator's step.
- **2026-12-24** — Done in three steps:
  - the REST server and the terminal list the templates by the views (`TemplateView`), not by the
    store the kernel hands out;
  - the session templates are the service `templates` of `caelumora-templates`
    (`TemplatesPlugin`), which provides their lifecycle, and the kernel is handed it by the wiring;
  - the documents name the crate.
- **2026-12-25** — Making a session of a template lies in `caelumora-procedures` (issue
  [731](731-the-procedures-across-services-into-a-crate-of-their-own.md)); it reads the template by
  the stores as before (`EntityStores::session_templates`), until the sessions' client API.
