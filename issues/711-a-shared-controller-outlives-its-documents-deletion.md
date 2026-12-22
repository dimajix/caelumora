# 711 — A shared controller outlives its document's deletion

**Status:** done
**Type:** question
**Priority:** medium
**Area:** Persistence
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** A controller this instance shares (`SharedControllers`) follows the changes of its document's attributes but not its deletion, and lives on while anything holds it, so that whoever holds or is handed it reads, and acts by, a document that is gone, such as an agent acting with the roles of an owner deleted after it was loaded.

## The problem

`SharedControllers` keeps one controller per document in an instance, shared by all that use it,
and has it read its document again at every announced change of its attributes
(`SharedController::changed`, by default `changes_attributes()`). A deletion is not among them:
the controller lives on, unchanged, for as long as anything holds it, and is handed out again to
whoever asks (`SharedControllers::controller` loads only a controller that does not live).

So a deleted document goes on in every controller that lives:

- An agent's controller holds its owner's (`AgentController::owner`) and acts with the owner's
  roles (`AgentController::security_context`). An owner deleted after the agent was loaded
  leaves it their roles until the agent's controller goes.
- A user's controller is held by the channels they take part in, their `UserActor` and every
  agent they own. Who asks `UserManager::controller` for a deleted user is handed it.
- An agent's controller outlives its deletion while an actor of it runs; `AgentManager::exists`
  asks the store for that reason, and `ActorDirectory::resolve` asks it first.
- A user's inbox that fell behind is delivered the context of the agents whose context they may
  read (`ChannelLoop::contexts_read_by`), asked of the agents' controllers: a deleted agent's
  context too, while a controller of it lives. The read of the history
  (`ChannelView::contexts_read`) asks the store and leaves it out at once.

A user's deletion is not even announced: no API deletes a user, an operator deletes the record in
the store (CHANNELS.md). No controller can follow what nobody announces.

## Why it matters

Each caller that builds a context or decides by a controller has to know that the controller may
outlive its document, and ask the store besides: `ActorDirectory::resolve` for agents,
`UserManager::controller` for users since issue
[710](710-the-process-reaper-asks-in-the-name-of-who-no-longer-takes-part.md). What a controller
already holds, an agent its owner's, no such check reaches, since it is read synchronously as the
agent acts. The rule is a convention, kept at each place, and the harm where it is missed is
rights kept by who is gone.

## Considerations

- **A pattern for every controller.** A shared controller follows its document's deletion as it
  follows its changes: it learns it is deleted, answers so (a state of its own, or the registry
  dropping it from what it hands out), and what holds it, an agent its owner's, reads that. Then
  no caller asks the store besides, and the checks of 710 and of the agents go.
- **What a controller does once deleted.** Its document may be restored, so it cannot simply end;
  a deleted user's controller gives no roles, a deleted agent's is handed to nobody. What each
  kind answers is the kind's, the following is `SharedControllers`'.
- **A deletion has to be announced.** Every kind's deletion through its `Lifecycle` is announced
  (`EntityChange::Deleted`). A user's is not: it needs an act that deletes a user, or the users'
  controllers read anew from time to time, as the controllers that lost announcements are.
- **The cost of 710.** `UserManager::controller` asks the store at every hand-out, so the REST
  server reads the user store at every request and every stream opened, twice for a controller not
  held. The maintainer accepted it for now; the pattern is to take it away, as a controller that
  knows its document deleted answers so without asking the store.
- Related: issue [710](710-the-process-reaper-asks-in-the-name-of-who-no-longer-takes-part.md)
  fixes what is built anew (B of its decision); this issue is what is held.

## Done when

It is decided how a shared controller follows its document's deletion, for every kind, and the
checks that ask the store besides the controllers are gone. A test of the security suite holds,
through the kernel's public path, that a deleted owner gives what is built in their name
(`owner_context`: a channel's components, a session's commands) no roles, whether their controller
is held or loaded anew.

## History

- **2026-12-21** — Opened with the maintainer, from the review of issue
  [710](710-the-process-reaper-asks-in-the-name-of-who-no-longer-takes-part.md): 710 has
  `UserManager::controller` ask the store, this issue is the general pattern for all controllers.
- **2026-12-21** — From the merge of issue
  [710](710-the-process-reaper-asks-in-the-name-of-who-no-longer-takes-part.md): its cost, a read
  of the user store at every REST request, is accepted until this issue takes it away.
- **2026-12-22** — From an open question of the review of issue
  [710](710-the-process-reaper-asks-in-the-name-of-who-no-longer-takes-part.md): the inbox that
  fell behind (`ChannelLoop::contexts_read_by`) added to the places the problem names; the
  maintainer left it to this issue, with the doc comment of `contexts_read_by` saying what holds.
  A test of `owner_context` with a deleted owner through the public path added to what is done.
- **2026-12-22** — Decided with the maintainer and done. A shared controller knows its document
  deleted (`SharedController::is_deleted`, of its `LiveDocument`) and is handed out to nobody
  until it is restored. It learns so from the announcement, and from catching up where
  announcements were lost; a deletion or a restoring made in this instance it takes in before it
  is announced, since the registry of a kind's controllers is a dependent of its lifecycle
  (`Dependent::follow_removal`, which every way of the lifecycle to delete or restore calls once
  stored). Asking the store at every hand-out, or waiting for the event queue at each, was
  rejected for its cost per hand-out. A user is not deleted: no act deletes one and a record
  deleted in the store is not supported, so the check of issue
  [710](710-the-process-reaper-asks-in-the-name-of-who-no-longer-takes-part.md) in
  `UserManager::controller` goes, with the read of the user store at every REST request, and with
  it the test of `owner_context` with a deleted owner this issue was to add. What reconciles the
  participants of a channel with the store asks the store still (`AgentManager::exists` in
  `ActorDirectory::resolve` and `follow_agents`): of a deletion another process sharing the store
  made, no controller here hears, until a bus the instances share (issue
  [122](122-several-instances.md)).
