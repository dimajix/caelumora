# 664 — The views hand out running loops, and a security context carries a place no decision reads

**Status:** open
**Type:** refactoring
**Priority:** low
**Area:** Identity and access management
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** `SessionView::session_loop` hands a plugin's writer the running session so that it can act on a channel, though a view offers nothing that acts; `Views` is a service locator of 15 fields, holding `Participation` for one listing; and `SecurityContext` carries a session and a channel that no decision reads and only the sub-agents' writer uses to find its channel.

## The problem

- `view/session.rs:83-89` (`session_loop()`), `view/channel.rs:183-188` (`running()`): public so
  that the sub-agents' writer (`caelumora-subagents/src/writer.rs:83`) acts on a running channel,
  decided in issue [557](557-a-conversation-cannot-go-on-two-ways-at-once.md), T2. SECURITY.md:
  "a view ... offers nothing that changes something or acts in someone's name".
- `Views` (`view/mod.rs:149-195`) holds `Participation`, `ActorManager`, `ControllerManager`,
  `AttachmentManager`, `WorkspaceManager`, `ComponentRegistry` and more; `Participation` only for
  `candidates`.
- `SecurityContext::session_id`/`channel_id` (`caelumora-security/src/context.rs:43-44`) are set by
  every constructor and read by `caelumora-subagents/src/writer.rs` alone (six sites);
  PERMISSION-CHECKS.md keeps the place "but no decision reads it".
- Roles and compartments are reached through the confidentiality policy trait
  (`confidentiality.rs:58-63`); `domain/role.rs:1-7` names the wrong policy.

## Why it matters

The view is the route to the thing that acts, and identity and location share one type.

## Considerations

- Writers are bound by the kernel (`extend_writers`): give the writer what it acts on as it is
  bound, not through a view; `Views` then needs neither the loops publicly nor `Participation`.
  Conflicts with 557 T2.
- `SecurityContext` without the place; the writer takes the channel from the work's place.
- Roles and compartments as configuration held by `Policies`, the policy trait keeping decisions.

## Done when

- No view hands out a running object; the security context names who, not where; roles and
  compartments are configuration beside the policies.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T9.6,
  T9.7 and Appendix A).
- **2026-12-18** — With the design of epic [692](692-epic-a-service-architecture.md): parts 1 and 3
  (no view hands out a running object; the security context names who, not where) are step 0 of the
  epic, taken before the cut. Issue 690 removed the sub-agents' writer
  (`caelumora-subagents/src/writer.rs`), which this issue names as the user of both, so what is left
  of them is checked as they are taken. Part 2, `Views` as one type holding the services, is
  answered by the design's section 7: each service's views hold what they read. Part 4, the roles
  and compartments as configuration, the design does not decide: it stays with epic 632.
