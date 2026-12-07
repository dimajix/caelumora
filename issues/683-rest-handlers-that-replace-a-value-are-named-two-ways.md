# 683 — REST handlers that replace a value are named two ways

**Status:** open
**Type:** refactoring
**Priority:** low
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** The handlers of the REST server that replace a value of a session, a channel or the profile are named `set_…` for some values and `update_…` for others, though issue 677 names every controller's setter `set_…`, and the private `update_project` runs the procedure `Move` rather than setting anything.

## The problem

Found in the review of step 5 of issue
[677](677-a-kind-without-a-controller-has-its-attributes-written-by-its-manager.md), which named
the setters of every controller `set_…`, after the value they replace (`update` being the word of
a kind's update event), and left the REST handlers as they were, since they are no controllers.
The handlers that replace a value are named both ways in `caelumora-rest-server/src/routes/`:

- `set_…`: `sessions::set_session_language`, `set_session_time_zone`,
  `channels::set_channel_language`, `workspaces::set_uses_workspace`, `projects::set_members`,
  `set_access`, `workspaces::set_access`, `groups::set_members`;
- `update_…`: `sessions::update_session_privacy`, `update_session_approval_rules`,
  `update_session_purpose`, `channels::update_channel_approval_rules`, `update_channel_purpose`,
  `profile::update_profile`.

Each runs a procedure or calls a setter of the same value (`SessionController::set_privacy`,
`ChannelController::set_purpose`, `UserController::set_profile`, as issue 677 names them), so
nothing tells the two names apart. The private `projects::update_project` sets no value either:
it runs `procedure::session::Move`, which puts a session into a project or takes it out.

## Why it matters

One concept has two names in one crate, and a reader of the routes cannot tell from the name of a
handler whether it differs from its neighbours. A new handler copies whichever is nearest.

## Considerations

- **`set_…` for every handler that replaces a value**, as the setter or the procedure it reaches,
  and the private helper of `Move` named after it (`move_session`). The routes and their paths
  stay as they are; only the names of the functions change. Recommended.
- **Leave them**: the handlers are private to the REST server, and their names are not part of
  its API. But the crate is read as the map from HTTP to the kernel, and the names are its words.

## Done when

- Every handler that replaces a value is named `set_…`, and `update_project` is named after the
  procedure it runs.

## History

- **2026-12-07** — Opened from the review of step 5 of issue
  [677](677-a-kind-without-a-controller-has-its-attributes-written-by-its-manager.md).
