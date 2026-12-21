# 706 — A member's reach is its type's

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [698](698-epic-the-code-follows-the-revised-rules.md)
**Summary:** 1,359 methods and fields in 267 files carry a reach of their own (`pub(crate)`, `pub(super)`), so that a type can open a method to a single caller elsewhere without it being part of its interface, and 75 methods are opened so.

## The problem

CODING-GUIDELINES.md ("Visibility") makes the type the unit of its interface, as a class is: a
member is `pub`, its type's interface as far as the type reaches, or private. Until 2026-12-20 the
lint `unreachable_pub` asked the opposite, a reach written at every member. That made it cheap to
open a method to one caller: of the 205 `pub(crate)` methods whose name is unique in the
workspace, 75 are called by exactly one module elsewhere in their crate and by nothing nearer. Most
of those callers are procedures, which carry a change out by the objects' building blocks
(ARCHITECTURE.md, "Managers and controllers"), and so need a step of each object opened for them.

`scripts/member-visibility.sh` refuses a new member with a reach of its own; the existing ones are
listed by running it against the empty tree.

## Considerations

*   **Not mechanically.** Replacing `pub(crate) fn` by `pub fn` would make every one of the 75
    part of its type's interface unseen, which is what the rule is to prevent. Each type is
    converted on its own, asking of each member opened for one caller: is it part of the interface,
    and named for the concept, or is its work the owner's?
*   **Within epic [692](692-epic-a-service-architecture.md).** The procedures' building blocks
    become the services' steps there. Whether a step is part of its service's API or a piece
    opened for an orchestrator is decided there, type by type, and the members are converted as
    their subject moves. The rest is converted after.
*   **A procedure's step takes the proof of a held lock** (decided by the maintainer on 2026-12-20).
    The steps on public types are not made public as they are: whoever holds a controller could take
    one without the locks and checks of its procedure. Once the locks have moved in step 5 of epic
    692 (issue [696](696-the-subjects-into-crates-of-their-own.md)), a step asks for the proof
    `Locked`, which the executor of procedures alone hands out, and is public then. Until then a
    step needed within its subject alone is a function of its module with a reach of its own, as
    `project::controller::lift` is. The 18 methods on public types keep theirs: `require_approver`,
    `may_answer_questions`, `require_may_say`, `agents_named_in`, `announce_waiting_changed`,
    `lies_in`, `announce_resting`, `send_call`, `take_invocation`, `cancel_actors`,
    `require_reclassifying`, `start_member`, `threads_taken_part_in`, `set_workspace`,
    `set_project`, `follow_workspace`, `close_thread` and `kept_content`. So does the field `kernel`
    of the `ChannelRuntime`, read by the `ParticipantRuntime`, until that type is converted.
*   **A type's `impl` stays in its module.** Seven types have one elsewhere: `Filter` by design (its
    conditions beside each kind's fields), `SessionLoop`, `ToolOutput`, `Chain`, `SkillsComponent`,
    `McpServer` and `OpenApiServer` to be looked at.
*   **The crate's API.** `pub` on an item no longer says by a lint that the crate's root reaches it.
    Decided with the maintainer on 2026-12-20: the public API of `caelumora-api`, what the agent
    side is given, is kept in `caelumora-api/public-api.txt`, written by `cargo public-api` and
    checked by the hook (`scripts/public-api.sh`), so that every change of the grants shows in a
    commit. Plugins are trusted as the kernel and have no snapshot.

## The methods opened for one caller

Measured on 2026-12-20 by name, so a method called through a trait or by a name defined twice is
missing. The script is
[work/2026-12-19-rules/analyse-skripte/distant-callers.py](../work/2026-12-19-rules/analyse-skripte/distant-callers.py).

| Method | Defined in | Called from |
|---|---|---|
| `prepare_resume` | `caelumora-agents/src/agent_channel/mod.rs:246` | `caelumora-agents/src/actor/agent.rs` |
| `start_anew` | `caelumora-agents/src/agent_channel/mod.rs:195` | `caelumora-agents/src/actor/external_agent/exchange.rs` |
| `classifications_given` | `caelumora-agents/src/agent_channel/mod.rs:728` | `caelumora-agents/src/actor/external_agent/exchange.rs` |
| `give_notice` | `caelumora-agents/src/agent_channel/mod.rs:393` | `caelumora-agents/src/actor/external_agent/mod.rs` |
| `perceive` | `caelumora-agents/src/agent_channel/mod.rs:255` | `caelumora-agents/src/actor/intake.rs` |
| `modify` | `caelumora-agents/src/agent_channel/mod.rs:277` | `caelumora-agents/src/actor/intake.rs` |
| `wake` | `caelumora-agents/src/agent_channel/mod.rs:105` | `caelumora-agents/src/actor/machine.rs` |
| `model_request` | `caelumora-agents/src/turn/context.rs:40` | `caelumora-agents/src/actor/machine.rs` |
| `offer_tools` | `caelumora-agents/src/turn/context.rs:61` | `caelumora-agents/src/actor/machine.rs` |
| `set_context` | `caelumora-agents/src/turn/context.rs:76` | `caelumora-agents/src/actor/machine.rs` |
| `take_call` | `caelumora-agents/src/turn/mod.rs:324` | `caelumora-agents/src/actor/machine.rs` |
| `take_activity_output` | `caelumora-agents/src/turn/mod.rs:345` | `caelumora-agents/src/actor/machine.rs` |
| `register_calls` | `caelumora-agents/src/turn/tool_calls.rs:25` | `caelumora-agents/src/actor/machine.rs` |
| `inquiries` | `caelumora-agents/src/turn/tool_calls.rs:36` | `caelumora-agents/src/actor/machine.rs` |
| `inquiry` | `caelumora-agents/src/turn/tool_calls.rs:43` | `caelumora-agents/src/actor/machine.rs` |
| `seeing` | `caelumora-agents/src/turn/view.rs:78` | `caelumora-agents/src/actor/model_call.rs` |
| `saw_private_knowledge` | `caelumora-agents/src/turn/view.rs:211` | `caelumora-agents/src/actor/model_call.rs` |
| `as_uuid` | `caelumora-domain/src/digest.rs:39` | `caelumora-domain/src/context/resolver.rs` |
| `is_model` | `caelumora-domain/src/operation/invoker.rs:26` | `caelumora-domain/src/context/resolver.rs` |
| `classifications` | `caelumora-domain/src/confidentiality/clearance.rs:82` | `caelumora-domain/src/history/filter.rs` |
| `as_recorded` | `caelumora-domain/src/actor/event.rs:596` | `caelumora-domain/src/history/recorded.rs` |
| `require_approver` | `caelumora-kernel/src/channel/run.rs:767` | `caelumora-kernel/src/actor/approval.rs` |
| `may_answer_questions` | `caelumora-kernel/src/channel/door.rs:203` | `caelumora-kernel/src/actor/user.rs` |
| `require_may_say` | `caelumora-kernel/src/channel/door.rs:251` | `caelumora-kernel/src/actor/user.rs` |
| `agents_named_in` | `caelumora-kernel/src/channel/participants.rs:348` | `caelumora-kernel/src/actor/user.rs` |
| `of_person` | `caelumora-kernel/src/command/operations.rs:54` | `caelumora-kernel/src/actor/user.rs` |
| `announce_waiting_changed` | `caelumora-kernel/src/controller/channel.rs:345` | `caelumora-kernel/src/actor/user.rs` |
| `sync` | `caelumora-kernel/src/actor/delegate.rs:111` | `caelumora-kernel/src/channel/delegation.rs` |
| `lies_in` | `caelumora-kernel/src/attachment/manager.rs:437` | `caelumora-kernel/src/channel/door.rs` |
| `announce_resting` | `caelumora-kernel/src/controller/channel.rs:325` | `caelumora-kernel/src/channel/participants.rs` |
| `require_entering` | `caelumora-kernel/src/controller/channel_state.rs:414` | `caelumora-kernel/src/channel/participants.rs` |
| `require_leaving` | `caelumora-kernel/src/controller/channel_state.rs:429` | `caelumora-kernel/src/channel/participants.rs` |
| `send_call` | `caelumora-kernel/src/actor/user.rs:369` | `caelumora-kernel/src/command/mod.rs` |
| `is_library` | `caelumora-kernel/src/registration.rs:26` | `caelumora-kernel/src/component/registry.rs` |
| `extensions_declared` | `caelumora-kernel/src/component/registry.rs:105` | `caelumora-kernel/src/kernel/builder.rs` |
| `keeps_libraries_to_their_side` | `caelumora-kernel/src/component/registry.rs:125` | `caelumora-kernel/src/kernel/builder.rs` |
| `registering` | `caelumora-kernel/src/component/registry.rs:176` | `caelumora-kernel/src/kernel/builder.rs` |
| `take_invocation` | `caelumora-kernel/src/channel/invocations.rs:74` | `caelumora-kernel/src/kernel/call_policy.rs` |
| `library_section` | `caelumora-kernel/src/kernel/builder.rs:826` | `caelumora-kernel/src/library.rs` |
| `cancel_actors` | `caelumora-kernel/src/channel/control.rs:42` | `caelumora-kernel/src/procedure/channel.rs` |
| `resolve_existing` | `caelumora-kernel/src/channel/resolved.rs:94` | `caelumora-kernel/src/procedure/channel.rs` |
| `require_reclassifying` | `caelumora-kernel/src/controller/channel.rs:109` | `caelumora-kernel/src/procedure/channel.rs` |
| `scoped_entities` | `caelumora-kernel/src/kernel/mod.rs:330` | `caelumora-kernel/src/procedure/holder.rs` |
| `reconcile_stored` | `caelumora-kernel/src/controller/channel_state.rs:111` | `caelumora-kernel/src/procedure/in_session.rs` |
| `channel_state_controller` | `caelumora-kernel/src/controller/manager.rs:232` | `caelumora-kernel/src/procedure/in_session.rs` |
| `start_member` | `caelumora-kernel/src/channel/participants.rs:71` | `caelumora-kernel/src/procedure/participant.rs` |
| `require_own_act` | `caelumora-kernel/src/channel/participation.rs:63` | `caelumora-kernel/src/procedure/participant.rs` |
| `require_own_leave` | `caelumora-kernel/src/channel/participation.rs:81` | `caelumora-kernel/src/procedure/participant.rs` |
| `require_own` | `caelumora-kernel/src/channel/participation.rs:114` | `caelumora-kernel/src/procedure/participant.rs` |
| `threads_taken_part_in` | `caelumora-kernel/src/channel/threads.rs:87` | `caelumora-kernel/src/procedure/participant.rs` |
| `in_systems_name` | `caelumora-kernel/src/controller/channel_state.rs:564` | `caelumora-kernel/src/procedure/participant.rs` |
| `lift` | `caelumora-kernel/src/controller/project.rs:174` | `caelumora-kernel/src/procedure/project.rs` |
| `set_workspace` | `caelumora-kernel/src/controller/session.rs:179` | `caelumora-kernel/src/procedure/session.rs` |
| `set_project` | `caelumora-kernel/src/controller/session.rs:193` | `caelumora-kernel/src/procedure/session.rs` |
| `process_reaper` | `caelumora-kernel/src/kernel/mod.rs:295` | `caelumora-kernel/src/procedure/session.rs` |
| `own_projects` | `caelumora-kernel/src/project/manager.rs:93` | `caelumora-kernel/src/procedure/session.rs` |
| `make_anew` | `caelumora-kernel/src/project/own.rs:42` | `caelumora-kernel/src/procedure/session.rs` |
| `deleted_with` | `caelumora-kernel/src/project/own.rs:71` | `caelumora-kernel/src/procedure/session.rs` |
| `follow_workspace` | `caelumora-kernel/src/session/mod.rs:562` | `caelumora-kernel/src/procedure/session.rs` |
| `stop_running` | `caelumora-kernel/src/session/register.rs:203` | `caelumora-kernel/src/procedure/session.rs` |
| `end_processes_in` | `caelumora-kernel/src/workspace/reaper.rs:109` | `caelumora-kernel/src/procedure/session.rs` |
| `close_thread` | `caelumora-kernel/src/channel/threads.rs:167` | `caelumora-kernel/src/procedure/thread.rs` |
| `kept_content` | `caelumora-kernel/src/attachment/manager.rs:285` | `caelumora-kernel/src/view/channel.rs` |
| `read_user_channel_state` | `caelumora-kernel/src/controller/manager.rs:368` | `caelumora-kernel/src/view/channel.rs` |
| `usable_in` | `caelumora-kernel/src/controller/workspace.rs:141` | `caelumora-kernel/src/view/channel.rs` |
| `usable_in_channel` | `caelumora-kernel/src/controller/workspace.rs:247` | `caelumora-kernel/src/workspace/reaper.rs` |
| `answer_approval` | `caelumora-tui/src/talk.rs:681` | `caelumora-tui/src/commands/approval.rs` |
| `switch_channel` | `caelumora-tui/src/talk.rs:544` | `caelumora-tui/src/commands/channel.rs` |
| `decline_questions` | `caelumora-tui/src/talk.rs:792` | `caelumora-tui/src/commands/question.rs` |
| `begin_answering` | `caelumora-tui/src/talk.rs:806` | `caelumora-tui/src/commands/question.rs` |
| `switch_session` | `caelumora-tui/src/talk.rs:646` | `caelumora-tui/src/commands/session.rs` |
| `list_threads` | `caelumora-tui/src/talk.rs:565` | `caelumora-tui/src/commands/thread.rs` |
| `follow_thread` | `caelumora-tui/src/talk.rs:586` | `caelumora-tui/src/commands/thread.rs` |
| `follow_line` | `caelumora-tui/src/talk.rs:610` | `caelumora-tui/src/commands/thread.rs` |
| `is_marked` | `caelumora-tui/src/activity.rs:52` | `caelumora-tui/src/screen/full/styled.rs` |

## Done when

`scripts/member-visibility.sh` against the empty tree finds no member, every method of the table is
part of its type's interface or its work moved to its owner.

## History

*   2026-12-20: opened with the rule; the snapshot of `caelumora-api`'s public API added.
*   2026-12-20: with issue [695](695-the-kernel-transposed-from-layers-to-subjects.md), the members
    of the types that stay within the crate converted wherever a subject moved; 1,113 members in
    the crates are left, 285 of them in the kernel. Of the table, 18 methods of `ChannelLoop`,
    `SessionLoop`, `ChannelController`, `SessionController`, `UserActor` and `AttachmentManager`
    keep their reach: these types are public, and made public, the steps of the procedures would be
    offered to plugins and frontends without the locks and checks around them. For the maintainer
    to decide. Seven more lie in modules that did not move (`component`, `kernel`,
    `registration`). The check reads renamed files too.
*   2026-12-20: two corrections after issue 695. `ProjectController::lift` had become public with
    it; lifting a project and handing out the lifecycle of projects (`ProjectManager::lifecycle`)
    are functions of their modules now, as far as `project` reaches. The `ChannelRuntime`, public
    for tests alone, stays within the crate, its methods public as far as it reaches; a channel is
    built by `build_channel`. 1,091 members in the crates are left, 263 of them in the kernel.
*   2026-12-21: with issue [707](707-the-locks-into-a-service-of-their-own.md), the steps take the
    proof of the procedure's lock. `cancel_actors`, `close_thread`, `set_workspace` and
    `set_project` are public now, `follow_workspace` private, a part of the session's step
    `SessionAt::set_workspace`. `start_member` keeps its reach while `ResolvedParticipant` is the
    crate's; `lift` and `ProjectManager::lifecycle` stay functions of their module.
