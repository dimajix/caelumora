# 728 — The subjects on both sides into a crate per boundary

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** The skills, the notes, the artifacts and the memory each keep their service, their part of the agent side, their vocabulary and their routes in one crate, apart only by features (`api`, `kernel`, `library`, `server`), so that a file does not show which side it belongs to and the trust boundary between the sides is held by a build of each side alone, not by the compiler.

## The problem

`caelumora-skills`, `caelumora-notes`, `caelumora-artifacts` and `caelumora-memory` hold both
sides of their subject in one crate. The features `api`, `kernel`, `library` and `server` decide
what is built, the modules lie side by side in `src/`, and only the `#[cfg(feature = …)]` in
`lib.rs` tells which file belongs to which side.

Features unify in a build of the workspace. The TUI asks of the skills `kernel` and `library`
alone, and gets `server` with axum in `cargo build --workspace`, because the app enables it.
Within the crate a component of the agent side can name the manager of the platform and compiles
with the default features; only the pre-commit hook's build of `library` alone refuses it, and
`scripts/crates.sh` lists the files of the library side for `check-library-deps.sh`.

The feature names are also of before the microkernel: `kernel` is the platform's side, `library`
the agent side, while issue [725](725-the-words-of-the-cut.md) gives library the meaning of a crate
that registers nothing.

## Why it matters

A reader cannot see at a glance which file belongs to which side. The trust boundary between the
platform and the agent side is held by a script and a build of each side, not by the compiler.

## Considerations

The design decided it on 2026-12-18 (`work/2026-12-18-service-architecture.md`, section 5, question
14): a subject with a part in several trusts is cut into one crate per boundary, in a directory of
the subject that Cargo takes as members by a pattern, its features removed. For the skills:

- `caelumora-skills/service/`: crate `caelumora-skills`, the platform's service (`manager`,
  `controller`, `view`, `access`, `plugin`).
- `caelumora-skills/domain/`: crate `caelumora-skills-domain`, linked by every trust: the entity,
  the API into the agent side (`SkillReader`, `SkillWriter`, `SkillError`), the wire.
- `caelumora-skills/agent/`: crate `caelumora-skills-agent`, the agent side: the component, its
  plugin, its texts.
- `caelumora-skills/rest/`: crate `caelumora-skills-rest`, a frontend: the routes.

The memory has no routes and gets three crates.

Weighed on 2026-12-25 with the maintainer, and rejected:

- **Directories of modules per feature in one crate.** They show the side of a file, but the
  boundary stays held by a script, as features unify.
- **Two crates, without the domain crate.** Both sides name the API, the entity and the wire. In
  the service's crate the agent side would link the service; in the agent side's crate the platform
  would link its runtime.
- **The routes as a feature of the service.** Routes and service share a trust, so this boundary is
  the weakest. A feature would still unify, building axum into the TUI and keeping the builds of
  each side in the hook. With their own crate no feature is left, and the rule holds without an
  exception: a crate holds a boundary.
- **The vocabulary of a subject in `caelumora-api` or the domain.** The general domain knows
  nothing of a subject that extends it.

Steps:

- The skills come first, as the pattern. Its build time, its manifests and the paths that app and
  TUI import are looked at before the other three follow, one step each.
- The service's crate keeps the subject's name (`caelumora-skills`) in the directory `service/`, as
  the design names it; `caelumora-skills-service` would match its directory. Settled in the first
  step.
- What leaves with the features: the builds of each side in `.githooks/pre-commit`, the list of
  the library side's files in `scripts/crates.sh`, and the box "Plugin and library" of the crate
  graph.
- The words left of 725 for these crates (`…Library` for their plugins of the agent side) are
  settled as they move.

## Done when

- Each of the four subjects lies in its crates, one per boundary, in a directory of its own.
- No crate of the workspace has a feature that cuts it into sides.
- The hook and `scripts/crates.sh` know no side of a crate, and the crate graph draws the four
  subjects by their crates.

## History

- 2026-12-25 — Opened under [696](696-the-subjects-into-crates-of-their-own.md), after
  [727](727-the-kernels-plugins-into-plugins-of-the-microkernel.md), with the alternatives weighed
  with the maintainer in *Considerations*.
- 2026-12-25 — The public API of `caelumora-microkernel` is kept in a snapshot beside those of
  `caelumora-api` and `caelumora-factory` (`scripts/check-public-api.sh`), as the agent side links
  it since [727](727-the-kernels-plugins-into-plugins-of-the-microkernel.md). The domain crates of
  this issue are given to the agent side too: as they come, the script's list of crates is derived
  from the rule, every crate the agent side links that is not of it, from `scripts/crates.sh`, not
  written by hand.
