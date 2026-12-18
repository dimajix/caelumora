# 649 — Users and agents are treated differently in places where no technical reason asks for it

**Status:** done
**Type:** feature
**Priority:** medium
**Area:** Sessions and channels
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** Only users may nudge, a mentioned agent is asked to respond while a mentioned user is not, a person opens threads only at the line while an agent opens them anywhere, and where users and agents rightly differ - questions, deletion - the reason stands nowhere at the check.

## The problem

Of about 60 places where the core tells users from agents, about 10 have no stated reason
(the architecture review, section 6, and
[actors-branch-sites.txt](../work/2026-11-29-architecture-review/actors-branch-sites.txt)):

- **Nudges** are admitted from users alone (`caelumora-kernel/src/channel/run.rs:1054-1059`). The
  technical part: a nudge counts no hop (`moderator/policy_moderator.rs:207-214`), so agents
  nudging each other would escape `max_agent_hops`.
- **A mentioned user is not asked to respond** (`policy_moderator.rs:524-531`); the frontends work
  out what concerns a user from the message (`Envelope::concerns`, `Message::addresses_a_user`).
  Decided so in issue [594](594-a-user-is-told-of-what-concerns-them-in-no-one-way.md), D2.
- **A person opens a thread only at the line** (`channel/threads.rs:294`); an agent opens one at
  any thread. Decided so in issue [557](557-a-conversation-cannot-go-on-two-ways-at-once.md) ("a
  person branches once"), to keep the frontends simple.
- **Questions by handle** are put to users alone (`channel/participants.rs:482`), and **a deleted
  user** is not followed in running channels as a deleted agent is - both with a reason that is
  written nowhere at the check.

## Why it matters

Users and agents are meant to be interchangeable unless a technical reason forbids it; a difference
without a stated reason is either a rule that should go or a reason that should be written down.

## Decided

With the maintainer on 2026-11-29 (answer 4 of the architecture review):

- (a) Agents may nudge; a nudge of an agent counts a hop.
- (b) Questions stay for users: they are answered by people, an agent is asked by a mention or a
  delegation; the reason is written at the check.
- (d) No follower of user deletions: a user acts only through a frontend, which a deleted record
  shuts out, while an agent acts on its own; the reason is written at `SessionFollower` and in
  CHANNELS.md.
- (e) A mentioned user is asked to respond as a mentioned agent is - an explicit signal of the
  server for the frontends instead of a predicate of their own. Reopens 594 D2.
- (f) The rule on threads moves into the frontends; the kernel lets persons and agents branch
  alike. Reopens 557 on that point.

## Considerations

- (e) changes the history's recipients for users and the frontends' detection of mentions; hops
  are still counted for messages of turns alone.

## Done when

- The rules above hold, with their tests; the reasons of (b) and (d) are written at their checks;
  CHANNELS.md describes asking and branching alike for users and agents.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T2 and
  section 6), with the maintainer's answer to its question 4.
- **2026-12-14** — Work begun on `issue-649-users-and-agents`. Point (c) of the review's answer 4,
  which this issue left out, is done: an operation a person invokes runs in the agent's turn since
  step 2 of [645](645-tools-and-commands-are-described-twice.md), and the request shows who caused
  the call since [648](648-approvals-and-questions-are-implemented-twice.md)
  (`Asked::initiator_id`). Decided with the maintainer: (a) is carried out now, at the door and in
  the moderator, though an agent has no way to nudge before step 3 of 645; (e) a mentioned user is
  asked whenever mentioned - also where the policy chooses an agent besides
  (`MentionsReplacePolicy::Agents`), beyond the limit of hops, and by `@all` -, and old histories,
  which hold no request to a user, lose the marks of their mentions in what concerns a user; (f)
  the REST API keeps opening threads at the line until a frontend offers more. The steps: 1, the
  reasons of (b) and (d) written at their checks and in APPROVALS.md and CHANNELS.md; 2, (f); 3,
  (a), the rule of hops shared by asking and nudging first; 4, (e), in the kernel, in what the
  server tells the frontends, and in the web UI. Step 1 done.
- **2026-12-14** — Step 2 done: (f), a person opens a thread at any open thread, as an agent does;
  `ChannelError::NotAtTheLine` and its REST code `not_at_the_line` are gone, the REST API and the
  web UI keep to the line.
- **2026-12-14** — Step 3 done: (a), a nudge is admitted from anyone (`SentBy::Anyone`), and the
  moderator counts the hop of one with turns by the rule its messages are counted by; beyond the
  limit a nudge asks nobody and, decided with the maintainer, tells nobody - there is no message to
  tell of; what an agent learns of it is decided with step 3 of
  [645](645-tools-and-commands-are-described-twice.md). Decided with the maintainer as well: only
  a user's nudge ends the quiet of its thread - a difference by the kind of the sender, with its
  reason: what a person cancelled only a person takes up again, and an agent's nudge in a quiet
  thread is mostly what remains of a turn the cancel raced, which asks nobody -, and a request to
  answer again by the same rule, checked once for both. `NudgesItself` stays checked twice: the
  user's actor answers it at once as the command's error, the door refuses it of any sender. The
  security suite holds an agent's nudge, its actor forged (`ChannelLoop::forge_agent`).
- **2026-12-14** — Step 4 cut in four, decided with the maintainer: 4a, the moderator's `Routing`
  says the reason for each it asks (`ask: BTreeMap<ActorId, RequestReason>`), and the channel
  records one request to respond for each reason, to all asked for it - so that 4b can ask users
  beside agents for other reasons; 4b, the kernel asks a mentioned user, also beyond the bound of
  span depth, and `ResponseRequested` names the message it asks about; 4c, what the server tells
  the frontends; 4d, the web UI. A user mentioned in a thread of a closed circle they are not in
  is not asked, as an agent is not, and loses the mark of the mention in what concerns them there.
  Step 4a done, without behaviour change but one: a `ResponderPolicy` that chooses an agent twice
  asks it once - none of the built-in policies does.
- **2026-12-14** — Step 4b done: the moderator asks every user taking part whom a message
  mentions, as mentioned, whatever else it decides - beside the agents the policy chose or could
  not choose, beyond the limit of hops and the bound of span depth, where their requests count no
  hops, since a user's answer starts a chain anew -, and a nudge of a user beyond the limit asks
  them as well (decided with the maintainer). `ResponseRequested` names the message it asks about
  (`message`; none for a nudge, none in an entry recorded before). Decided with the maintainer as
  well: a quiet thread asks its users still, for every reason, and no agent - a request sets an
  agent running after the cancel, while a user's starts nothing; this changes what step 3 recorded
  of an agent's nudge of a user in a quiet thread. The web UI shows a nudge's notice for a nudge
  alone; what concerns a user is still told by its mentions until 4c. Found on the way, for a
  commit of its own: a mention in a message nobody hears asks whom it mentions, and the notices of
  a chain cut off and of a policy undecided name the last message rather than the last heard.
- **2026-12-14** — Fixed what step 4b found, decided with the maintainer: the notices of a chain
  cut off and of a policy undecided name the last message heard of a turn, as its request does,
  not its last - which, of a turn ending in the results of its tools, nobody hears. And only a
  message heard asks whom it mentions, an agent or a user, by the rule the moderator hears and
  tells of names by: no sender built in ends a turn with a mention nobody hears, so this guards
  against one breaking that contract rather than fixing what happened.
- **2026-12-14** — Step 4c, decided with the maintainer: what concerns a user stays by the mention
  ([594](594-a-user-is-told-of-what-concerns-them-in-no-one-way.md) D2), and steps 4c and 4d as
  planned - the unread mark, the TUI and the web UI told by the requests - are dropped: what a user
  read is marked at a message, and a request comes after its message, after others' perhaps, at the
  end of a turn whose message that mentions them may be an early one - in another thread the only
  one the line shows them -, so a mark by requests stayed after all they could see was read (found
  by review of a first attempt, discarded). So neither loss announced above happens: old histories
  keep the marks of their mentions, and so does a user mentioned in a thread of a closed circle
  they are not in, as far as they see it. The `message` that step 4b gave `ResponseRequested` is
  removed again, since nothing reads it, and the digest of its entry is back at v2. What (e) is for
  now: a user is asked by the rule an agent is, the history records whom the moderator asked,
  users included, and the web UI shows a nudge by the same request; the documents give the reason
  the frontends tell what concerns a user by the mention.
- **2026-12-14** — Done. The rules decided hold, with their tests - (e) in the form step 4c left
  it: a mentioned user is asked as a mentioned agent is, and what concerns a user is still told by
  the mention -, and CHANNELS.md describes asking, nudging and branching alike for users and
  agents. Where they still differ, the reason stands at the check, among them: questions (b), the
  following of deletions (d), a quiet thread that asks its users alone and whose quiet only a
  person's nudge or request to answer again ends (steps 3 and 4b), and a request to a user, which
  counts no hop and is made beyond the bound of span depth (step 4b). The entry "Users and agents
  alike" of PATTERNS.md no longer says the rule is not kept yet.
- **2026-12-16** — [645](645-tools-and-commands-are-described-twice.md), step 4, offers an agent
  the session's operations, but not `/participant nudge`: what it sends goes in the issuer's name
  through their actor, and a second sender in an agent's name would lose the chain a nudge counts
  its hops by. An agent's nudge stays a person's, until it is an operation of the agent's own;
  `/agent wakeup` and `/agent cancel` stay a person's too, as only a person ends a thread's quiet.
- **2026-12-18** — The design of epic [692](692-epic-a-service-architecture.md) (section 7) takes
  the issue into the structure: the actor of a person becomes a kind of actor of its own, in
  `caelumora-persons`, registered with the sessions service as the agents' kinds are, so that the
  channel knows no actor by name; what only persons may do hangs on the actor's identity (649 b),
  not on where its code lies. Built with the sessions service's client API, step 6
  ([673](673-the-rest-routes-act-on-running-loops.md)).
