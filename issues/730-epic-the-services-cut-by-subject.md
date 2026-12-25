# 730 — Epic: the services cut by subject

**Status:** open
**Type:** epic
**Priority:** medium
**Area:** Code structure
**Summary:** Epic for cutting every service by subject and side as the skills, the notes, the memory and the artifacts are cut: the wire of a subject's routes lies in `caelumora-rest-api` or in the subject's domain, the routes of most services lie in the kernel's server, and `caelumora-domain` holds the domains of all subjects in one crate whose modules reference each other in cycles.

## The problem

Issue [728](728-the-subjects-on-both-sides-into-a-crate-per-boundary.md) put four subjects into a
crate per boundary: the service, the domain, the agent side and the routes
(`caelumora-<subject>/{service,domain,agent,rest}`). The other services are cut by subject only
where their service lies, and three things are not yet cut at all:

- **The wire.** The requests and responses of the routes of the skills, the notes and the artifacts
  are a module `wire` of the subject's domain, so that every crate that links the domain links them
  too, though only the subject's `rest` crate uses them. The wire of every other route lies in
  `caelumora-rest-api`. That crate's own docs set the pattern: the wire stands apart, so that the
  server and a client depend on it alone. A frontend such as the TUI needs no wire at all.
- **The routes.** The routes of the groups, the projects, the templates, the workspaces, the
  platform's agents and the users with their profile lie in `caelumora-rest-server` beside the
  kernel's own, so that the server links every service and no service brings its routes.
- **The domain.** `caelumora-domain` holds 42,190 lines in 53 modules, the domains of every
  subject that has no crate of its own. Its modules reference each other in cycles: `user` and
  `security`, `group` and `session`; `confidentiality` reaches `channel`, `message`, `context`
  and `tool`, and `store` reaches 25 of the 53 modules. The domain crates of the subjects already
  cut take six types of `caelumora-api` with it: `ViewResult` and `Committing` (the notes),
  `Committing` (the memory), and `ByteStream`, `ContentError` and `StorageGone` (the artifacts).

## Why it matters

A boundary that lies in no crate holds only by review. Where a subject's wire, routes and domain
lie in crates of their own, a crate links what it uses and nothing else, and
`scripts/check-crate-links.sh` holds each boundary as it holds the four subjects cut today. A
cycle among the domain's modules means none of them can move into a crate of its own until the
cycle is broken, so the cycles decide the order of the domain's cut.

## Considerations

- The epic is not nested under [692](692-epic-a-service-architecture.md), since epics are not
  nested, but it carries 692's cut on. Its work begins once 692 is done; open under 692 today are
  [696](696-the-subjects-into-crates-of-their-own.md),
  [715](715-the-texts-into-a-service-of-their-own.md),
  [729](729-a-kind-declares-what-it-is-keyed-by-and-goes-with-it.md),
  [673](673-the-rest-routes-act-on-running-loops.md),
  [697](697-one-container-for-services-and-components.md) and
  [709](709-the-views-of-channels-and-participants-lie-apart-from-their-subject.md).
- The steps, each an issue of its own opened as it begins:
  1. **The wire into crates of their own:** `caelumora-<subject>/wire` for the skills, the notes
     and the artifacts, drawn beside `outside` in the crate graph, which the subject's `rest`
     crate and a client link.
  2. **The other services with routes,** one issue each: the groups, the projects, the templates,
     the workspaces, the platform's agents, and the users with their profile. Each takes its
     routes into `caelumora-<subject>/rest` and its wire into `caelumora-<subject>/wire`. The
     kernel's own routes come last.
  3. **The domain cut.** The graph of the domain's modules is measured and its cycles listed. At
     the start of the step a check of the pre-commit hook, made from the same script, refuses a
     new cycle. The content comes first, as the pattern, taking the six types of `caelumora-api`
     the subject domains use with it; the other leaves of the graph follow.
- The maintainer decided to take the wire and the routes before the domain: once the services are
  cut, the cut of the domain may show more simply.
- Views and staging are general concepts: the views are on a level with the controllers, and
  staging belongs to the turn (`StagedChange` and `StagedChanges` in `caelumora-domain::turn`;
  `Committing` and `CommitError` in `caelumora-api::staging`). Where each goes is decided in the
  domain's step, not by a crate made for them alone.

## Done when

- The wire of every route lies in a crate `caelumora-<subject>/wire`, and `caelumora-rest-api`
  holds only what no subject owns.
- Every service with routes brings them in its `rest` crate, and the server holds the kernel's
  routes alone.
- The modules of `caelumora-domain` reference each other in no cycle, a check of the hook keeps
  it so, and every subject's domain that can stand alone lies in its own crate.

## History

- 2026-12-25 — Opened as the maintainer decided after issues
  [725](725-the-words-of-the-cut.md) and
  [728](728-the-subjects-on-both-sides-into-a-crate-per-boundary.md): the wire into crates of
  their own, the routes of the other services cut alike, then the domain, starting with the
  content; after 692, which it refers to.
- 2026-12-25 — Found with issue
  [731](731-the-procedures-across-services-into-a-crate-of-their-own.md), as the maintainer
  decided: the world of the tests (`caelumora_kernel::testing::World`) is the kernel's, so a plugin
  above the kernel joins it only by helpers of its own (`caelumora_procedures::testing`). It moves
  into a crate of its own above every plugin of the platform, a step of this epic.
