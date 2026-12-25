# REST Server

`caelumora-rest-server` makes the kernel available over HTTP: a REST API, two server-sent event
streams, and the login that guards both. It is a crate the program links; the program that serves it
is `caelumora-app`, under `/api`, with the web UI beside it. It decides nothing itself - what a user
may see or do is decided by the kernel, and the server maps the answers to responses. The browser
frontend built on it is described in [WEB-UI.md](WEB-UI.md), the policy behind the permissions in
[SECURITY.md](SECURITY.md), and its configuration (`server`, `auth`) in
[CONFIGURATION.md](CONFIGURATION.md).

## Structure

| File | Holds |
|---|---|
| `state.rs` | `AppState`: the `Auth`, the `Kernel` every handler reaches - its views and its `KernelExecutor` among them - and the `Procedures` across services |
| `auth.rs` | Login, logout, renewal, and the middleware `require_auth` and `require_stream_auth` |
| `routes/` | The handlers, by resource, and `routes::api`, the router of all of them and of the plugins' routes |
| `plugin.rs` | `PluginRoutes`, the routes a plugin serves of its own |
| `error.rs` | `ApiError` and the problem details it answers with; the `Json`, `Path` and `Query` extractors |
| `sse.rs` | What both event streams have in common |

The request and response types are not the server's: they lie in the crate `caelumora-rest-api`,
one module per subject (`session`, `channel`, `workspace`, …), which depends on the domain alone, so
that a client reads them without the server (issue 323). A response is made there from the domain's
entities and snapshots, by `From` or an `of`. What only the kernel knows - the names of the places a
message's knowledge was read in, a file of a workspace - the handler puts into the response itself.
Where the domain's type is itself the wire, written as `serde` writes it, the API answers it as it
is: a `Message`, a `ProcessState`.

### The program

`caelumora-app` is the composition root: its `main.rs` reads the configuration, lists the plugins
(`platform()`) and their routes (`plugin_routes()`), builds the kernel with them (`KernelPlugin`),
makes the `AppState`, and serves:

*   the API under `/api` - `routes::api` nested there, with the routes of the plugins
    (`plugin_routes()`), every path of this document below it, and a path no route takes answered as
    a problem (`404 not_found`) like every other error;
*   the web UI everywhere else, with the feature `web-ui` (on by default): the files `npm run build`
    made in `caelumora-web-ui/dist`, embedded in a release build and read from there in a debug
    build. A path that names no file is answered with `index.html`, which is never cached; the files
    under `assets/`, whose names change with their content, are cached for long. Without the feature
    the program serves the API alone.

The build does not build the UI: `build.rs` checks that `dist/index.html` is there and otherwise
fails, saying how to build it; with `CAELUMORA_BUILD_UI=1` it runs `npm ci` and `npm run build`
itself. Node is a requirement of a build with the UI built in, not of every `cargo build`.

The request span and the request id (`error::request_id`) are layers the program puts around
everything it serves.

### The routes of a plugin

A plugin that serves routes of its own (issue 323) has them served by a `PluginRoutes`, a trait of
its own with `routes(state)`. A subject cut by boundary implements it on a type of its `-rest` crate
(`SkillsRoutes`, `ArtifactsRoutes`, `NotesRoutes`), any other plugin on itself. The routes are a
`Router` built with the `AppState`, from which the plugin takes what its handlers need - its manager
among the kernel's services - into a state of their own, so that a handler does not reach it through
the kernel at every request. `routes::api` merges the routes of every plugin the program lists
behind the same login as the kernel's (`require_auth`). A handler builds on the public modules of
this crate - `auth`, `error`, `state`, `sse` -, answers its errors as the kernel's do
([Errors](#errors)), and its paths are the plugin's to choose, as long as no kernel route has them.

## How a handler works

A handler translates; it does not decide. Every handler derives its `SecurityContext` from the
`AuthenticatedUser` the authentication middleware put into the request.

*   **It reaches a session through the kernel, and starts it only to act in a channel.** A handler
    that only reads reaches the session through the views, running or not. A handler whose change
    is a procedure - of a session, a participant, a channel, a thread, the session's workspace -
    makes the procedure, which reaches the session itself and opens it only where opening it is
    the change (issues 593, 659). Only a handler that acts in a running channel opens the session,
    as `open_channel` reaches it: the running one, or loaded and started, and only if the user may
    read it - a session that does not exist answered `404`, one that cannot be started `500`,
    naming e.g. the broken component.
*   **It acts on a channel through `open_channel`**, the one way a handler that writes, approves or
    runs a command gets the running channel. A handler that only reads - the history, the notes,
    what an agent saw, the channel's stream - reaches the channel through the views
    (`routes::channel_view`; the stream by the views it holds), running or not, and starts nothing.
    Either way a channel the user may not read is answered as absent, like one that does not exist;
    the kernel decides that.
*   **It acts through the user's actor.** Writing, approving and running commands go through
    `user_actor_of`, the user's own actor in the channel. Someone who is not a participant has none
    and is refused with `403`. See [CHANNELS.md](CHANNELS.md#acting-in-a-channel).
*   **It reads through the views.** What a client lists and offers - sessions, channels,
    participants, `can_change`, `can_read_context` - a handler reaches through the kernel's views as
    the user and answers with their snapshots, which `caelumora-rest-api` maps to responses. The
    server asks the `AccessPolicy` nothing itself. See [SECURITY.md](SECURITY.md#views).

## Endpoints

Every path below lies under `/api`. Everything except `POST /auth/login` and `POST /auth/logout`
requires a logged-in user. `…` stands for `/sessions/{id}/channels/{cid}` (or `/sessions/{id}` for
the list of channels). What each route does in the kernel is described with it - channels and
participants in [CHANNELS.md](CHANNELS.md), approvals and questions in [APPROVALS.md](APPROVALS.md),
commands in [COMMANDS.md](COMMANDS.md), notes in [MEMORY.md](MEMORY.md), the context of a message in
[AGENT-TURN.md](AGENT-TURN.md#asking-what-an-agent-saw) - and the request and response of each in
its handler's doc comment.

An actor of a path - `{aid}` of `…/participants/{aid}` and `…/actors/{aid}` - is named by its kind
and its id, `User:<uuid>` or `Agent:<uuid>` (`ActorPath`, issue
[590](../issues/590-a-session-lets-nobody-go.md)): the server hands it on as it is, and whether it
takes part is asked where it is asked anyway. Anything else, a bare UUID among it, is
`400 invalid_path`. Every other id of one kind - of a path, of a request's body, in a plugin's
routes too - is read as the type of its kind (`SessionId`, `ChannelId`, `SkillId`, ...), written
as the UUID it wraps; a path's id that is no UUID is `400 invalid_path` as well. A handler binds
it as the `…_id` of its kind (`session_id`, `channel_id`, `actor_id`), whatever the route calls
it (`{id}`, `{cid}`, `{aid}`). An id whose kind is given beside it, as in an entry of an access
list (`AccessEntry`), is a bare UUID.

| Endpoint | Does |
|---|---|
| `POST /auth/login`, `POST /auth/logout`, `GET /auth/me`, `POST /auth/refresh` | Log in and out, the logged-in user, renew the session |
| `GET /templates`, `GET /compartments` | The session templates, with the workspace their sessions get; the compartments a classification may name |
| `GET`, `PUT /profile`; `POST /profile/approval-rules`, `DELETE /profile/approval-rules/{id}` | The user's own profile - introduction, preferred language, approval rules; add or take back one of the rules |
| `GET`, `POST /sessions`; `GET`, `PATCH`, `DELETE /sessions/{id}`; `POST /sessions/{id}/restore`, `…/purge` | Sessions: list, create from a template (with a workspace chosen instead of the template's, and in a shared project - made in its own and put there, or not made at all), fetch without starting, rename, delete, restore, purge |
| `PUT /sessions/{id}/language`, `…/time-zone`, `…/privacy`, `…/purpose`, `…/approval-rules`; `PUT`, `DELETE /sessions/{id}/workspace`; `PUT`, `DELETE /sessions/{id}/project` | Change the language its channels without one of their own are held in, its time zone, whom the session lets read what was said, what it is for, what it restricts of tool calls; attach or take away its workspace; put it into a shared project or take it out into its own (issue 467) |
| `POST /sessions/{id}/participants`, `…/join`; `GET /sessions/{id}/candidates?prefix=&channel=` | Take a user or agent into the session - and a channel at once; join it by one's own act; search whom to take in by the beginning of their name, with whether they take part and why they cannot be taken in |
| `DELETE /sessions/{id}/participants/{aid}`; `POST /sessions/{id}/participants/{aid}/leave` | Let a participant go from the session and every channel of it, as whoever may change the session; take oneself, or one's own agent, out of it by one's own act - `404 participant_not_found` for one who takes part in neither |
| `GET /sessions/{id}/actors/{aid}/private_notes` | The private notes an agent wrote in the channels of the session the user may read, served by their routes `caelumora-notes-rest` |
| `GET`, `POST /agents`; `GET`, `PATCH`, `DELETE /agents/{id}`; `POST /agents/{id}/restore`, `…/purge`; `GET /personalities` | Agents: list, make one of a personality in the user's scope, the global one or a session's or channel's they may read, fetch with the channels it takes part in that the user may read, rename, delete (it rests in its channels as a former participant), restore (back into them), purge; the personalities the user may make an agent of |
| `GET`, `POST /workspaces`; `GET /workspaces/storages`; `GET`, `PATCH`, `DELETE /workspaces/{id}`; `PUT /workspaces/{id}/access`, `…/description`, `…/classification`; `POST /workspaces/{id}/restore`, `…/purge` | Workspaces: list, make, the storages they can be made in, fetch, rename, delete, share, describe, reclassify, restore, purge |
| `GET /workspaces/{id}/files?path=`; `GET`, `PUT`, `DELETE /workspaces/{id}/files/{path}` | List a directory of a workspace, download, upload or delete a file |
| `GET`, `POST /skills`; `GET`, `PATCH`, `DELETE /skills/{id}`; `PUT /skills/{id}/description`, `…/body`, `…/classification`; `POST /skills/{id}/restore`, `…/purge` | Skills, served by their routes `caelumora-skills-rest`: list without bodies, make, fetch with body, rename, delete, change, restore, purge |
| `GET`, `POST /groups`; `GET`, `PATCH`, `DELETE /groups/{id}`; `PUT /groups/{id}/members`; `POST /groups/{id}/restore`, `…/purge` | Teams, and the groups of the participants of a session or channel, or of the members of a project (`scope: project`, `project_id`), the user reads: list, make, fetch, rename, delete, set a team's members, restore, purge |
| `GET`, `POST /projects`; `GET`, `PATCH`, `DELETE /projects/{id}`; `GET /projects/{id}/sessions`; `PUT /projects/{id}/description`, `…/members`, `…/access`; `POST /projects/{id}/lift`, `…/restore`, `…/purge` | Projects (issue 467): list the shared ones the user reaches, make one, fetch any they read - a session's own too, `name: own` with its `session_id` -, list the sessions in it they read, rename, describe, set its members, share, lift a session's own into the user's scope or the global one, delete with its sessions and what lies in it, restore, purge. An access entry names a project's members as `kind: project` with the project's id |
| `GET /artifacts`; `GET`, `DELETE /artifacts/{id}`; `PUT /artifacts/{id}/description`, `…/access`; `POST /artifacts/{id}/restore`, `…/purge`; `GET /projects/{id}/artifacts` | Artifacts, served by their routes `caelumora-artifacts-rest`: list the user's own and those shared with them, fetch, delete, describe, share, restore, purge; those that lie in a project (issue 467) |
| `GET /artifacts/{id}/versions/{n}/content` | Download a version's content (the plugin's) |
| `GET`, `POST …/channels`; `GET`, `DELETE …/channels/{cid}`; `POST …/channels/{cid}/restore` | Channels: list, create, fetch (with its former participants), delete, restore |
| `PUT …/channels/{cid}/classification`, `…/language`, `…/purpose`, `…/uses-workspace`, `…/approval-rules` | Change a channel: reclassify it, its language, what it is for, whether it uses the session's workspace, what it restricts of tool calls |
| `GET …/channels/{cid}/artifacts` | The artifacts with a version published in the channel (the plugin's) |
| `POST …/channels/{cid}/processes/{process_id}/kill` | End a process of the workspace's shell started in the channel, with what it started |
| `GET …/history`, `POST …/messages` | A page of the channel's history as items; write a message - its `content`, the `attachments` it carries by their ids, or both -, in the thread `thread` names, the line if none, which draws the writer and whom it mentions by name into it unless its circle is closed (issue 602); failing at once where the writer may say nothing there (issue 690): `404 thread_not_found` for a thread closed or not the channel's, `409 closed_circle` for one whose circle is closed to them |
| `POST …/attachments?name=&level=&compartments=` | Upload a file for a message the user is about to write (issue 282): the body, with its `Content-Length` (`411 length_required` without), classified by `level` and `compartments` (comma-separated) - the channel's if no level is given -; answers `201` with the reference a message names by its `id` |
| `GET …/messages/{mid}/attachments/{aid}` | Download an attachment of a message the user sees in the history, or what one of its tool results the user is shown gave or showed its model: a png, jpeg or webp image inline, anything else as a download |
| `PUT …/read` | Mark the channel's line read up to a message (`message_id`): the newest of someone else the user was shown; `404 message_not_found` for one outside the history they may read |
| `GET`, `PUT`, `DELETE …/messages/{mid}`; `PUT …/messages/{mid}/classification`; `POST …/messages/{mid}/retry` | Read a message as it stands (`404 message_not_found` where it lies outside the history the user may read); modify or take back one's own message - a modification names its `attachments` as they are to stand, so that one naming none removes them all -; reclassify a message; ask the agent that said it to answer again, in the thread it was said in |
| `POST …/inquiries/{iid}` | Answer an inquiry of an agent's call with an `InquiryReply`: approve or deny it, or answer or decline its questions |
| `POST …/cancel` | End the current turn of every agent in the channel |
| `POST …/threads` | Open a thread at a message of the line (`message`), its circle open, founded with the user and agents of theirs (`founders`) - one new to the channel takes part in the thread alone (issue 595): `201` with the thread as the channel lists it, `404 message_not_found` for a message not said in the line |
| `POST …/threads/{tid}/cancel` | End the turns under way in one thread alone and keep it quiet (issue 595), under the channel's `CancelChannel`: `404 thread_not_found` for a thread not open |
| `PUT …/threads/{tid}/read` | Mark a thread read up to a message said in it (`message_id`), as `PUT …/read` the line (issue 595): `404 message_not_found` for one not said there or out of the user's view |
| `POST`, `DELETE …/participants`, `…/participants/{aid}`; `GET …/participants/{aid}` | Add or remove a participant - one not in the session yet is taken into it, too; one participant, with who it is |
| `GET …/participants/{aid}/usage` | What one participant's model calls used alone, as its state holds it - `null` for one that is no agent or counted no call yet -, failing if its state cannot be read: what a client reads again after an agent's turn |
| `POST …/participants/{aid}/retry`, `…/cancel`, `…/tool-calls/{call_id}/cancel` | Ask one agent to answer again - its turn `turn_id`, in the thread it runs or ran in -; end its turn alone; interrupt one tool call of its turn |
| `POST …/participants/{aid}/leave` | Take oneself, or one's own agent, out of the channel by one's own act, without the right to change it; they stay in the session |
| `POST …/threads/{tid}/participants`, `DELETE …/threads/{tid}/participants/{aid}` | Take a participant of the channel into a further thread of it (`participant`), or let them go from one thread alone, as whoever may change the channel (issue 602): `409 already_in_thread`, `409 in_one_thread_alone` for an external agent, `409 closed_circle` for a thread whose circle is closed - a sub-agent's -, `409 last_thread` for the one thread they take part in |
| `POST …/threads/{tid}/participants/{aid}/join`, `…/leave` | Take oneself, or one's own agent, into a further thread of the channel, or out of one, by one's own act |
| `GET …/notes` | The notes the channel's agents published, served by their routes `caelumora-notes-rest` |
| `GET …/actors/{aid}/messages/{mid}/context` | What an agent's model saw when it wrote a message, its transcript read from the store on whichever branch: `403 agent_forbidden`, `404 context_not_recorded` (not produced by that actor), `404 context_unavailable` (recorded, no longer resolvable), `500 context_failed` (the store could not be read) |
| `GET …/actors/{aid}/history`, `…/components`, `…/tools` | A page of all that was offered to an agent and what it said; the components it was built from in the channel; the tools it has now |
| `GET`, `POST …/commands` | The commands of the channel the user may see; issue one, as the line after the slash (`line`), in the thread `thread` names, the line if none - where what it sends happens, a nudge among it (issue 602); said in its thread, as a message is, and refused as one there is, asked before the command is looked for (issue 690): `404 thread_not_found` for a thread closed or not the channel's, `409 closed_circle` for one whose circle is closed to the user |
| `GET …/channels/{cid}/events`, `GET /events` | The channel's stream; the global stream |

Some rules hold across the endpoints:

*   **Deleted things are kept.** `DELETE` marks and keeps; `?deleted=true` on a list lists what was
    deleted, each entry saying whether the user may restore or purge it. Restoring answers
    `409 name_taken` if the name was taken meanwhile. Deleting a session, channel or project answers
    `409 scope_not_empty` if something of its scope - of a project, its sessions among it - is left
    that the user may not delete; what they may is deleted. Purging is as the policy allows, by
    default the system's alone. A channel is purged only with its session. A session that runs in
    another process sharing the store is neither opened, stopped, changed, moved, deleted, restored
    nor purged, no workspace is attached to it, and nothing in it changes:
    `409 session_runs_elsewhere` to whoever may read it, and to whoever may not an answer as for one
    that is not there.
*   **A channel can be unavailable.** One whose components or history cannot be read does not
    run, though its session does (see [CHANNELS.md](CHANNELS.md#running-channels)): it is listed,
    read and deleted as any other, says why in `unavailable`, and whatever is to be done in it
    answers `409 channel_unavailable`.
*   **A channel can be read in part** (issue 655): one the user may read but is not cleared for is
    listed and fetched once something of its history was released to them, with `reading:
    "released"` - `"whole"` otherwise. Its history gives the entries released alone, and it gives
    nothing else it holds: no summary, briefing, participants, threads, workspace, `unread` or
    `waiting`, and `can_change` is false. Nothing is done in it: whatever acts in it - writing,
    threads, approvals, uploads, commands - answers as for a channel that is not there; joining it
    is refused as for anyone not cleared for it, `403 not_cleared` (see
    [CONFIDENTIALITY.md](CONFIDENTIALITY.md#reading-a-channel-in-part)).
*   **Files are reached by their workspace alone**, never through a channel; whoever the workspace's
    access list lets read and who is cleared for its classification reads them, whoever it lets
    change them writes (`403 read_only` otherwise).
*   **A download is never shown inline** - of a file, of an artifact's version, of an attachment:
    `application/octet-stream`, `Content-Disposition: attachment`, `nosniff` and `no-store`, so that
    HTML or SVG never run in the web UI's origin. The one exception is an attachment that is a png,
    jpeg or webp image, as its bytes say: served as what it is, inline, since a browser runs nothing
    of it (issue 282). An attachment is reached through the message that carries it, by whoever
    reads the message - what a tool's result showed through the message of the result, where the
    result is shown.
*   **Sending into a channel is answered once it is on its way** - a message, a change to one, a
    retry, the answers to questions. Whether the channel lets it in arrives on the stream (see [Who
    follows a channel](#who-follows-a-channel)).
*   **What costs, or concerns one thing, is given where one thing is fetched**, not where things are
    listed: what a participant's model calls used, a briefing, an artifact's places of publication.
    An access list is given to whoever may change what it is of. What is new in a channel to the
    user (`unread`) is given wherever channels are, listed or fetched: it is what a list is read
    for; what is new in each of its threads wherever its threads are given. What waits for the
    user in a channel (`waiting`: how many inquiries put to them, issue 594) is given where
    channels are listed and where one is fetched alone, not in the snapshot of its stream, which
    holds what waits itself; a client fetches it again on the channel's `waiting_changed` naming
    the user.
*   **What a client offers it reads from flags** (`can_change`, `can_retry`, `can_cancel`,
    `can_read_context`, ...) the views decide for the user, not from rules of its own.

Renaming a channel (`ChannelController::set_name`) has no endpoint yet.

When the REST API changes, `caelumora-web-ui` has to change with it: its types in `src/types` mirror
those of `caelumora-rest-api`.

## Authentication

Login verifies username and password through the `UserManager` (see
[SECURITY.md](SECURITY.md#users)) and answers with a signed JWT (HS256) in a cookie.

*   **The cookie** is `HttpOnly`, `SameSite=Strict` and `Secure` - `Secure` unless
    `auth.secure_cookie` is switched off, for plain HTTP in a test setup.
*   **No server-side session store:** the token is the session.
*   **`require_auth`** verifies the cookie on each request and puts an `AuthenticatedUser` into it.

A cookie rather than an `Authorization` header, because `EventSource` cannot send headers, and an
`HttpOnly` cookie is out of reach of injected scripts.

### Renewal

Sessions are renewed by use: any request past half a token's lifetime gets fresh cookies. A renewal
asks the `UserManager` about the user, so roles given or taken meanwhile take effect then (see
[SECURITY.md](SECURITY.md#users)).

Server-sent events cannot do that: one long response cannot set headers again, and their reconnects
deliberately do not renew (see [Streams and the token](#streams-and-the-token)). So a client that
only watches renews by itself: the web UI calls `POST /auth/refresh` on a timer while its tab is
visible (see [WEB-UI.md](WEB-UI.md)).

Next to the token cookie the server sets `caelumora_session_expires`, deliberately without
`HttpOnly`. It holds only the expiry, and lets the UI - and any other tab - see when the next
renewal is due.

### Bounding a token

A JWT cannot be revoked, so its validity is bounded instead:

*   Tokens are short-lived (`auth.token_lifetime_secs`) and renewed once past half their lifetime.
*   Only on renewal are the backends asked whether they still know the user, and the record
    whether it was deleted (`UserManager::get_user`).
*   The `auth_time` claim survives renewal, so a login ends after `auth.max_session_secs`
    regardless.
*   The event streams end with the token they were opened with, so the bound holds for them too.

The signing key is the secret named by `auth.jwt_secret`, resolved in the system's name (see
[SECURITY.md](SECURITY.md#secrets)). If it is missing, a random key is generated at startup, and
every restart logs everybody out.

## Errors

Errors are answered as RFC 9457 problem details (`application/problem+json`) with two extension
participants:

*   `code`, a stable identifier, also the last segment of `type` (`urn:caelumora:problem:<code>`);
    a client decides by it rather than by the text;
*   `request_id`, which also appears as the `x-request-id` header and on the request's log span.

Client errors state their cause. A text of the request that does not fit the field it is for - too
long, of whitespace alone, of several lines where one is asked for - is `400 invalid_value`, naming
the field (`ValueError`), wherever it is found out. A name that another of its kind has in its name
space - a channel's in its session, an agent's in its scope, also one found where a template asks
for it but of another personality or storage - is `409 name_taken`, for every kind alike; a change
refused because what it changes was changed meanwhile is `409 changed_meanwhile` (issue 492).
Something the user may not read is answered as absent (`404`), like something that does not exist. A
request that cannot be read at all is answered so too, by the extractors `Json`, `Path` and `Query`
of `error.rs` in place of axum's: a malformed body is `invalid_request_body`, a malformed path
`invalid_path`, a malformed query string - `?limit=abc` - `400 invalid_query` (issue 384).

Every error answers itself, by its type and its variant, not by what the handler was doing (issue
323), and a handler passes it on with `?`. Each error type that reaches a handler is converted to
an `ApiError` beside the handlers: by `From<…> for ApiError` where their crate owns the error (the
kernel's in `error.rs`, a plugin's beside its routes), else by a function of their crate
(`caelumora-skills-rest`, whose errors are the skills' domain's). A plugin's error reaches only
the plugin's own handlers; to the kernel, a plugin answers in the kernel's types (see
[PLUGINS.md](PLUGINS.md#errors-a-plugin-answers-the-kernel-in-the-kernels-types)).

*   **A refusal** is `403 <subject>_forbidden`, named by what was refused: the error carries the
    kernel's `Refused` as its source, and its subject is the kind of the entity (`skill_forbidden`,
    `session_forbidden`, `agent_forbidden` for what an agent saw, its tools and components) or what
    one of the kernel's own actions concerns (`command_forbidden`, …). The
    detail is the kernel's text. A refusal is found anywhere in an error's chain, also in an error
    of a type the server does not know. A command's refusal that holds no `Refused` - a plugin's,
    told as a text (`CommandError::PermissionDenied`, issue 596) - is `403 command_refused` where
    it reaches a handler; an agent's operation, which is what a plugin's is, answers in the stream
    as the result of its call.
*   **What a request named and was not found** is told by the act's own error
    (`SessionError::NotFound`, `ViewError::ChannelNotFound`, …), as `<kind>_not_found`. A
    `StoreError::NotFound` of another kind than the act's own - the holder of a scope, a
    personality missing while a session is loaded -, whether its error carries it or it is passed
    on bare in `anyhow`, is `<that kind>_not_found` as well, naming what is missing. An act
    that answers `false` where there was nothing the caller could see - a deletion, a purge - is no
    error to the kernel; its handler answers that as `<kind>_not_found` itself.
*   **A storage's failure** is answered alike whatever the storage keeps - the files of a
    workspace, an artifact's versions, the attachments of a message -: each kind carries its
    storage's error (`StorageError`, `ContentError`), which answers itself once. Content larger
    than allowed is `413 file_too_large`, content other than the request said it was
    `400 changed`, a storage that failed `503 storage_unavailable`, telling what happened, never
    where. A storage not configured depends on who named it: the client, for a workspace made in
    it, `400 unknown_storage`; what is kept - a workspace, an artifact's version, an attachment in
    a storage since removed from the configuration (`StorageGone`) -, `503 storage_unavailable`,
    its name for the log alone. Purging the dependents of something as it is purged, such as a
    workspace's place or an artifact's versions, is the store's: a storage gone or failing then is
    `500 internal_error`, whether it is purged alone or with what holds its scope.
*   **An `anyhow::Error`** is answered by an invalid value anywhere in its chain, then by its
    outermost error if that is of a type the kernel knows, then by a name taken or a refusal
    anywhere in the chain.
*   **A server error** is `500 internal_error` (or a code of the error type's own, such as
    `command_failed`), and states its cause only if `caelumora_kernel::error::user_message` allows
    it, otherwise pointing to the log; the full chain is logged in the request's span.

How handlers produce errors is a rule of [CODING-GUIDELINES.md](CODING-GUIDELINES.md#rest-errors).

## Streams

The server has two server-sent event streams:

*   the **global stream**, `GET /events`, carrying `GlobalEvent`s from the event bus (see
    [EVENTS.md](EVENTS.md));
*   a **channel's stream**, `GET /sessions/{id}/channels/{cid}/events`, carrying `Envelope`s as
    they are: their time, their `EventContext` and their event. An envelope carries no
    `SecurityContext` (issues 432, 516): in whose name it was checked the channel built as it
    admitted it, and no client sees it.

Both are built of the same parts in `sse`: snapshot, resync on lag, and the end at the token's
expiry. The global stream is one `sse::stream`; a channel's follows the user's actor across its
runs (`ChannelFollower`, below).

Both end as the server shuts down (issue 297): on SIGINT or SIGTERM, the sessions are shut down
first (see [CHANNELS.md](CHANNELS.md#shutting-down)) - meanwhile requests are answered, but one that
reaches a session, which is a procedure, with `503 shutting_down` -, then `AppState::shutdown` ends
every stream, and the server takes no new request and waits a second for those under way. A
channel's stream ends only after what the user's actor showed before - the end of its run among
it -, so that its client is left with the channel's state as it stopped. A client is not told why:
`EventSource` retries by itself until the server is back, and the snapshot it asks for then restores
the rest.

An `Envelope`'s event is an `ActorEvent` as serde writes it. An agent's answer begins with
`ResponseStarted` and its `turn_id`, and every message of it, partial or complete, carries the same
`turn_id` - also in a channel's history - so that a client tells which messages are one answer, and
which answer is under way after a reload, by the id rather than by who sent what when. A user's
message carries none: it is said outside of any turn. A turn ends with `TurnFinished` or
`TurnGivenUp` and its reason; a stopped agent sends neither. A `TurnFinished` marked `deferred`
ends a turn without its answer - an external agent's whose remote task goes on (issue 591) -: the
same `turn_id` ends once more with a `TurnFinished` and the answer, or a `TurnGivenUp`, when the
task does. What an agent does of its own accord
within a turn - compacting its context - begins with `ActivityStarted` and ends with
`ActivityFinished`, which says what came of it, or with the turn's being given up. An event the
channel's history records carries the position of its entry (`context.position`, issue 417): the
`seq` of the item a client reads it as later.

A history - the channel's, and an agent's, which is the channel's as the agent saw it (issue 417) -
is a list of items in the order they happened, each with its position (`seq`) and the thread it
happened in (`thread`, issue 595; absent for what happens in the whole channel): messages said,
where a step of a plan began, how turns ended, commands carried out with what they answered
(`command_executed`) or not (`command_failed`), what an agent did of its own accord and what came of
it (`activity_finished`), who joined or left the channel, by whose act and named as they were then
(`participant_joined`, `participant_left`), the notices its reader was given - an answer to a
request to answer again (`retry_accepted`, `retry_refused`), a chain cut off (`chain_cut_off`), that
it could not be decided who responds (`responder_undecided`), whom their message mentioned by name
but its thread did not draw in (`not_drawn_in`, issue 602), something of theirs not let in
(`event_rejected`) or not taken (`event_refused`), a request to respond (`response_requested`) -,
what a thread's delegate gave to read (`given_to_read`, in the channel's history alone - an agent's
holds it as what it was given -, what is given back of a brief with `back`, the brief it is of and
what came of it, issue 690), threads opened and closed (`thread_opened`, `thread_closed`, issue
557) and delegated (`thread_delegated`, issue 621), and - in an agent's history only - compactions
of its context, what it was given to read, as said items, and where it stopped reading a prompt part
given (`withdrawn`), an item of its own, since what it read stays as it read it. A reader is given
what went to them: a private answer, a rejection or a refusal, a request to the one it went to. Read
from another channel, a history holds only the messages released, and neither a turn's end nor the
start of a step.

Both histories are read in pages, alike (issue 218): `?limit=` items (50 unless asked, at most 200)
before `?before=`, the last ones without it, as `{"items": […], "earlier": …}`. `earlier` is the
position in the history of the oldest item of the page, what the page before it is read with
(`?before=`), and `null` once there is none; a client passes it on and computes nothing with it. A
page of the channel's history is what the view of its line shows the user - the line, what happens
in the whole channel, and what addresses them in another thread; with `?thread=`, of that thread
instead (issue 557). A page of an agent's history is of every thread it
took part in, of one with `?thread=`. With `?attachments=true`, a page holds only the messages
carrying attachments, and counts only them (issue 509) - what a tool's result gave its model is no
attachment and not among them. A page holds what its reader sees and counts only that (issue 417):
what went to every participant while they were one - from what was shared with them as they joined
up to where they left -, what went to them by name, and what they sent. Its messages stand as they
do now, with every change made since. A page is read from the store in the cost of the page (issue
379, see [STORAGE.md](STORAGE.md#histories)). On a page of an agent's history, whether each message
reached the agent's transcript (`in_transcript`) is asked of the store once for the page, on
whichever branch (issue 380).

### Who follows a channel

A channel is followed live only by its participants, through their own actor's outbox
(`ChannelView::user_follow`, see [CHANNELS.md](CHANNELS.md#acting-in-a-channel)). The stream is what
their actor shows: what the moderator routes to the user, what it says for them, why the channel
did not let in what the user sent (`EventRejected` with its reason), and why the actor it went to
did not take it (`EventRefused` with its reason - the approver an answer it does not count, issue
567). A request that sends something into the channel is answered once it is on its way, so a
rejection or a refusal arrives on the stream, after what the user sent - but a message where they
may say nothing, which fails at once (`POST …/messages`, issue 690). Any number of streams may
follow one actor - two tabs, two devices; one that falls too far behind loses the oldest events and
is sent a snapshot instead, if it asked for snapshots.

Following a channel does not start it (issue 386). Nothing new is said in a channel that does not
run - whoever acts in it, by writing, approving or retrying, starts its session - so there is
nothing to follow until then, and a stopped session stays stopped while browsers have its channels
open. The outbox outlives the actor: while the channel does not run, the stream waits on it, and
the actor of the next run shows to it again. Where a run begins and where it ends, after
everything it showed, the stream reaches the channel through the views again and starts anew from
its state: with `?snapshot=true` a snapshot - at a stop without a participant's state or an answer
under way -, without, a named `started` or `stopped` event. So what the user says to start the
channel comes after the state it started from. The stream ends when the user is no longer a
participant - they left the channel or were removed, or it or its session was deleted while it ran -
or may no longer read it. A session deleted while it does not run has no actor to tell its
followers: their stream ends with its token, and the reconnect is answered `404`.

Anyone else who may read the channel - its session's owner, say - reads its history over REST but
does not follow it.

### What the global stream shows

The global stream is filtered by what the user may read: its snapshot through the store, its events
through a subscription to the `EventBus` in the user's name. An event is written as serde writes a
`GlobalEvent` (see [EVENTS.md](EVENTS.md#the-form-of-an-event)): `{"kind": "session", "id": "…",
"change": "Deleted"}`, with `{"Updated": …}` or `{"Custom": {"name": "started", "data": null}}` as
its change; one about a channel with the id of its session as `parent`: `{"kind": "channel", "id":
"<channel id>", "parent": "<session id>", "change": "Deleted"}`. Global events name sessions and
channels by id alone; a client follows them with `GET /sessions/{id}`, which answers in the
snapshot's own form without starting a stopped session.

### Snapshots

Both streams accept `?snapshot=true` and then begin with a named `snapshot` event describing the
state they start from:

*   for a channel - at the start, and again whenever it stops or starts -, its participants, the
    last page of its line's history (issue 557) with `earlier` (older ones over REST from there on);
    for a participant, also the approvals and questions its
    agents wait for, read from their stored turns, so that one asked before the client connected or
    before a restart is shown - a sensitive question only to whom it was asked -, each with the
    thread of the turn that waits (`thread_id`). The channel carries its open threads (`threads`:
    where each hangs, who opened it, its circle, to whom it was delegated; issue 595), as it does
    where it is fetched alone, read from its state whether it runs or not. A
    participant carries the threads it takes part in (`threads`), read from the history whether
    the channel runs or not, its turn under way in each (`turns_under_way`, by the thread's id),
    running or waiting, and the thread it answers in (`answering_in`), an agent participant where
    it stands (`state`), these read from the running channel - none of a channel that does not
    run -, all kept up by the stream; a
    client that connects during an answer shows it as under way. Only here, not
    where channels are listed, do participants carry what their model calls used, since that reads
    every agent's state;
*   for the global stream, every session with its channels.

The order matters: the server subscribes *first* and reads the state afterwards, so nothing that
happens while the snapshot is assembled is lost. The price is that an event may arrive twice;
clients drop duplicates by `MessageId`, entity id, or the position of a history's entry.

When a client falls behind and events are lost, a client that asked for snapshots is sent a fresh
one instead of a note that something is missing. This holds on both streams.

### Streams and the token

A stream does not outlive the token that authenticated it. The authentication middleware sees a
stream once, when it connects, and never again. So the server ends the response itself shortly
before the token expires, announced by a named `expired` event. `EventSource` reconnects, the new
request is authenticated like any other, and the snapshot it asks for restores whatever happened in
the gap. A client that is no longer entitled gets a `401` there instead.

Every stream also begins with an SSE `retry` field: the delay a client waits after an *unexpected*
break. A client that sees `expired` should reconnect at once, so that the planned handover does not
interrupt the output.

Streams authenticate through `require_stream_auth`, which differs from `require_auth` in one point:
it never renews the session. A stream that renewed would keep its own session alive for as long as
anything holds it open - a tab in the background, or a client that is not a browser at all - which
is precisely what the renewal rules are meant to bound. A stream therefore consumes a session; what
extends one is `POST /auth/refresh`.
