# 645 — Tools and commands are described by two parallel models, and a command's issuer is a user's actor

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Tools and approvals
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** An operation an actor may invoke is described twice - `ToolDescription` and `CommandDescription` with six more pairs of parallel types and five policy actions for invoking -, the same capability is written as a tool and as a command with two error translations, and `CommandContext` names its issuer `&UserActor` though commands use of it nothing a user alone has.

## The problem

- Born the same day (issues [583](583-a-command-has-no-object-of-its-own.md),
  [584](584-a-tool-has-no-object-of-its-own.md)): `ToolDescription`/`CommandDescription`,
  `ToolParameters`/`CommandParameter` and `ParameterKind`, `ToolVisibility`/`CommandVisibility`,
  `ToolOutput`/`CommandOutput`, `ToolError`/`CommandError`/`ActivityError`,
  `ToolProviders`/`CommandSet`, `ToolExecutor`/`CommandExecutor`; and `ShowCommand`,
  `ExecuteCommand`, `ShowAgentCommand`, `ExecuteAgentCommand`, `CallTool`.
- One capability written twice: `/skill` and `load_skill`, `/skills` and `list_skills`,
  `/subagent` and `start_subagent`, `/compact` and the compaction activity, `/workspace run` and
  `run_command`.
- `CommandContext::issuer: &'a UserActor` (`caelumora-kernel/src/command/mod.rs:80`); the 23
  channel commands use of it the security context (~20), the id (3) and sending in its own name
  (2), all of which an agent's actor has. This typing, more than a decision, is what makes
  commands for agents impossible.

## Why it matters

Every change of how an operation is described, refused or shown is made twice; and a command is
the one place where users and agents are not interchangeable by its type.

## Considerations

- One description of an operation: name, short forms, description, typed parameters (the
  `ToolParameters` tree with a kind hint and each parameter's order and keyword for the line
  form), policy flags. A generic parser turns a command line into the argument object; `/help`,
  completion and the model's tool list are written from the same data; one set finds by name and
  refuses collisions.
- `CommandContext::issuer` becomes the acting participant: its id, its security context, a sender
  in its own name.
- Channel commands keep their own run context (channel and session, no turn); only description and
  issuer are unified here. How a person's invocation runs is
  [646](646-a-persons-invocation-of-an-agents-operation-is-a-command-turn.md).

## Done when

- Tools and commands share one description model and one set; the command line is parsed by the
  typed parameters; no command names a user's actor as its issuer. No behaviour changes.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T3.1,
  T3.2).
