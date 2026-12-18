// Helpers for showing messages, shared by the chat and the context panel.

import type {ActorId, ChannelParticipant, Envelope, GivenBack, GivenUpReason, HistoryItem, Message, PlanStep, Rejection, RetryRefused, TokenUsage, ToolCall, CallPresentation, ToolResult, CallVisibility} from './types';
import {classificationLabel} from './confidentiality';
import {actorKey, delegatedThreadOf, isSystem, sameActor} from './actor';
import {handleOf} from './mention';
import type {Said} from './globalEvents';

/** Whether `message` was said by `me` (issue 407); one without a sender is no one's own. */
export function isOwn(message: Message, me: ActorId): boolean {
  return message.sender_id !== undefined && sameActor(message.sender_id, me);
}

/**
 * The name of the person on whose word `call`, said in `message`, was made (issue 645), as they
 * take part among `participants` - none for the model's own call, for a person's call of their own,
 * which says nothing besides its sender, and for one who no longer takes part.
 */
export function onWordOf(call: ToolCall, message: Message, participants: ChannelParticipant[]): string | undefined {
  const invoker = call.invoker;
  if (typeof invoker !== 'object') return undefined;
  const person: ActorId = {User: invoker.person};
  if (isOwn(message, person)) return undefined;
  return participants.find(p => sameActor(p.id, person))?.name;
}

/**
 * Whether a participant hears `message` when someone else said it, as the kernel's
 * `Message::is_heard` says: said or answered in words or attachments, or carrying a call or a
 * result that is heard - a public act, as its operation declares it (issues 587, 652) -, not a
 * step of a plan.
 */
export function isHeard(message: Message): boolean {
  const saysSomething = Boolean(message.content) || (message.attachments?.length ?? 0) > 0;
  const carriesHeard = (message.tool_calls ?? []).some(call => call.heard)
    || (message.tool_results ?? []).some(result => result.heard);
  return !message.internal && (saysSomething || carriesHeard);
}

/** Whether `message` addresses `me` - by name or as one of everyone (`addressees`). */
export function addresses(message: Message, me: ActorId): boolean {
  return (message.addressees ?? []).some(addressed => sameActor(addressed, me));
}

/**
 * A call's arguments as an object, whether they came as one or as its JSON text; `null` if neither.
 */
export function argumentsObject(args: unknown): Record<string, unknown> | null {
  let value = args;
  if (typeof value === 'string') {
    try {
      value = JSON.parse(value);
    } catch {
      return null;
    }
  }
  return value !== null && typeof value === 'object' && !Array.isArray(value) ? value as Record<string, unknown> : null;
}

/** A field of `fields` if it is a string, else `null`. */
export function textOf(fields: Record<string, unknown> | null, key: string): string | null {
  const value = fields?.[key];
  return typeof value === 'string' ? value : null;
}

export function formatArguments(args: unknown): string {
  return typeof args === 'string' ? args : JSON.stringify(args);
}

/**
 * What of a call only the agent's owner sees (issues 54, 133, 281) - `call`, `arguments and
 * result`, `arguments` or `result` - or `null` if the channel sees all of it.
 */
export function ownerOnly(visibility: CallVisibility | undefined): string | null {
  if (!visibility) return null;
  if (visibility.call === 'owner') return 'call';
  const parts = [visibility.arguments === 'owner' ? 'arguments' : null, visibility.result === 'owner' ? 'result' : null];
  const owners = parts.filter(part => part !== null);
  return owners.length > 0 ? owners.join(' and ') : null;
}

/** Whether `me` invoked `call` (issue 645): a person's call, of theirs. */
export function isInvokedBy(call: ToolCall, me: ActorId): boolean {
  return typeof call.invoker === 'object' && sameActor({User: call.invoker.person}, me);
}

/**
 * Whether `call` is shown to `me` only as whoever may read the agent's context is given it (issue
 * 651): hidden from the channel, and not invoked by them - a call `me` invoked is theirs to see
 * (issue 645).
 */
export function isOwnersCall(call: ToolCall, me: ActorId): boolean {
  return call.visibility?.call === 'owner' && !isInvokedBy(call, me);
}

/**
 * Whether nothing of `msg` is shown to `me` but what only the agent's owner sees (issues 630, 651):
 * its reasoning, its calls (`isOwnersCall`) and results hidden from the channel - what only
 * whoever may read the agent's context is given of a message of which nothing is published. A
 * result is told by its visibility alone: it carries no invoker here, and the result of a call
 * `me` invoked stands with that call in a person's message, or in a tool message, which neither
 * a read mark nor a thread is taken at. The server reads the history for a read mark or a thread
 * without such a message, so that it marks nothing read and opens no thread. Asked of `msg` as the
 * server sent it, before the chat leaves anything out of it (`withoutQuietCalls`, issue 631).
 */
export function isOwnersAlone(msg: Message, me: ActorId): boolean {
  const calls = msg.tool_calls ?? [];
  const results = msg.tool_results ?? [];
  const owners = !!msg.reasoning || calls.length > 0 || results.length > 0;
  return owners && !msg.content && (msg.attachments ?? []).length === 0
    && (!msg.reasoning || msg.reasoning_visibility === 'owner')
    && calls.every(call => isOwnersCall(call, me))
    && results.every(result => result.visibility?.call === 'owner');
}

/**
 * The ids of the messages among `messages`, as the server sent them, at which `me` may open a
 * thread (issue 595): stored messages of a person or an agent said in the line `line` - not of
 * another thread that addresses them -, not taken back, no step of a plan, nor of nothing but what
 * the agent's owner sees (`isOwnersAlone`, issues 630, 631, 651).
 */
export function threadOrigins(messages: Message[], line: string, me: ActorId): Set<string> {
  const origins = messages.filter(m =>
    !m.revoked && !m.internal && (m.role === 'User' || m.role === 'Assistant') && m.thread === line
    && !isOwnersAlone(m, me));
  return new Set(origins.flatMap(m => m.id ? [m.id] : []));
}

/**
 * `messages` with every tool result put with the message holding the call it answers - found by
 * the call's id, the last before it with that call, wherever it stands -, so that a call and its
 * result are shown together; a result moved keeps the id of the message that carries it
 * (`ToolResult.message_id`). A tool message whose results all went to their calls is left out; a
 * result whose call is not among `messages` stays where it is.
 */
export function mergeToolResults(messages: Message[]): Message[] {
  return mergeToolResultsAmong(messages, message => message, (_, message) => message);
}

/**
 * The operation a call of the tool `toolName` is of, in its words, as a person names it and the
 * tools are listed (issue 645): the name a model calls it by with each `_` a space between two
 * words - the reverse of how a model is offered an operation (`OperationDescription.name`),
 * `load_skill` is `load skill`. The terminal reads it as the domain reads a tool named in code
 * (`OperationName::of_tool_name`), which splits a word where its case changes besides: the two
 * differ only for a name no operation is offered by, a remote tool's of old, `createIssue`.
 */
export function operationOf(toolName: string): string {
  return toolName.replaceAll('_', ' ');
}

/**
 * How a call is shown (issue 589): by its own presentation until its result came, then by the
 * result's; one that has none is presented `default`.
 */
export function presentationOf(call: ToolCall, result?: ToolResult): CallPresentation {
  return (result ? result.presentation : call.presentation) ?? 'default';
}

/**
 * `messages` as the chat shows them: without the calls presented `quiet` that did not fail - while
 * they run, or done -, their results with them, and without a message that held nothing else. What
 * they did shows elsewhere; one that failed, or was abandoned, is shown as any other.
 */
export function withoutQuietCalls(messages: Message[]): Message[] {
  return messages.flatMap(msg => {
    const calls = msg.tool_calls ?? [];
    const quiet = calls.filter(call => {
      const result = msg.tool_results?.find(r => r.id === call.id);
      const failed = result ? !!result.status && result.status !== 'ok' : msg.abandoned;
      return presentationOf(call, result) === 'quiet' && !failed;
    });
    if (quiet.length === 0) return [msg];
    const tool_calls = calls.filter(call => !quiet.includes(call));
    const tool_results = (msg.tool_results ?? []).filter(result => !quiet.some(call => call.id !== undefined && call.id === result.id));
    const empty = !msg.content && !msg.reasoning && (msg.attachments ?? []).length === 0 && tool_calls.length === 0;
    return empty ? [] : [{...msg, tool_calls, tool_results}];
  });
}

/**
 * `items` - messages among other rows - with their tool results merged as `mergeToolResults` merges
 * them, across the other rows: `messageOf` gives the message an item is, if it is one, and
 * `withMessage` the item with its message changed.
 */
export function mergeToolResultsAmong<T>(items: T[], messageOf: (item: T) => Message | undefined, withMessage: (item: T, message: Message) => T): T[] {
  const merged: T[] = [];
  // Where among `merged` the message holding each call stands, by the call's id.
  const holders = new Map<string, number>();
  for (const item of items) {
    const msg = messageOf(item);
    if (!msg) {
      merged.push(item);
      continue;
    }
    const kept: ToolResult[] = [];
    for (const result of msg.tool_results ?? []) {
      const at = result.id === undefined ? undefined : holders.get(result.id);
      const holder = at === undefined ? undefined : messageOf(merged[at]);
      if (at === undefined || !holder) {
        kept.push(result);
      } else {
        const moved = msg.id === undefined ? result : {...result, message_id: msg.id};
        merged[at] = withMessage(merged[at], {...holder, tool_results: [...(holder.tool_results ?? []), moved]});
      }
    }
    if (msg.role === 'Tool' && kept.length === 0 && msg.tool_results?.length) continue;
    merged.push(kept.length === (msg.tool_results?.length ?? 0) ? item : withMessage(item, {...msg, tool_results: kept}));
    for (const call of msg.tool_calls ?? []) {
      if (call.id !== undefined) holders.set(call.id, merged.length - 1);
    }
  }
  return merged;
}

/** Where a process of a workspace's shell stands: the domain's `ProcessStatus`. */
type ProcessStatus = 'running' | 'completed' | 'killed' | 'failed';

/**
 * What a shell tool answers of a process (issue 251): the domain's `ProcessState`, as far as it is
 * read here.
 */
export interface ProcessState {
  id: string;
  status: ProcessStatus;
  output: string;
  truncated: boolean;
  exit_code?: number;
}

/**
 * Where the process `result` tells of stands: of a call presented `shell` that answered, the state
 * its tool gave its model; `null` for any other, as `process_state` of
 * `caelumora_api::workspace::shell`.
 */
export function processState(result: ToolResult): ProcessState | null {
  if (result.presentation !== 'shell' || (result.status && result.status !== 'ok')) return null;
  try {
    const parsed = JSON.parse(result.content);
    return typeof parsed?.id === 'string' && typeof parsed?.status === 'string' && typeof parsed?.output === 'string' ? parsed : null;
  } catch {
    return null;
  }
}

/** What was done with a sub-agent, as its operation's result names it (issue 690). */
export type SubAgentDone = 'started' | 'asked' | 'ended';

/** A sub-agent started, asked or ended, as its operation's result tells of it (issue 690). */
export interface SubAgentTold {
  /** The sub-agent's name. */
  name: string;
  /** The thread that owns it. */
  thread: string;
  done: SubAgentDone;
}

/**
 * What `result` tells of a sub-agent: of a call presented `subagent` that answered, its name, its
 * thread and what was done - the key the catalogue's text for its model stands under -; `null` for
 * any other, or one that cannot be read (issue 690).
 */
export function subAgentTold(result: ToolResult): SubAgentTold | null {
  if (result.presentation !== 'subagent' || (result.status && result.status !== 'ok')) return null;
  try {
    const parsed = JSON.parse(result.content);
    const done = (['started', 'asked', 'ended'] as const).find(key => typeof parsed?.[key] === 'string');
    if (typeof parsed?.subagent !== 'string' || typeof parsed?.thread !== 'string' || !done) return null;
    return {name: parsed.subagent, thread: parsed.thread, done};
  } catch {
    return null;
  }
}

/** The sentence a person is told of `told` (issue 690): what was done with the sub-agent named. */
export function subAgentSentence(told: SubAgentTold): string {
  switch (told.done) {
    case 'started': return `${told.name} works on the brief`;
    case 'asked': return `${told.name} was asked`;
    case 'ended': return `${told.name} was ended`;
  }
}

/**
 * The processes that results among `messages` show ended (issue 294): those of a result presented
 * `shell` (`processState`) not `running`.
 */
export function endedProcesses(messages: Message[]): Set<string> {
  const ended = new Set<string>();
  for (const msg of messages) {
    for (const result of msg.tool_results ?? []) {
      const process = processState(result);
      if (process && process.status !== 'running') ended.add(process.id);
    }
  }
  return ended;
}

/**
 * The digests of what the messages of each turn among `messages` carry, by the turn's id: a tool's
 * result there that gave or showed the same content leaves it to the message (issue 535). A copy
 * `attach` makes keeps the digest of what it copied.
 */
export function attachedByTurn(messages: Message[]): Map<string, Set<string>> {
  const attached = new Map<string, Set<string>>();
  for (const msg of messages) {
    if (!msg.turn_id || !msg.attachments?.length) continue;
    const digests = attached.get(msg.turn_id) ?? new Set<string>();
    for (const attachment of msg.attachments) digests.add(attachment.digest);
    attached.set(msg.turn_id, digests);
  }
  return attached;
}

/** Why a turn was given up (issues 145, 258), in this page's words. */
export function givenUpText(reason: GivenUpReason): string {
  switch (reason.kind) {
    case 'failed':
      return `It failed: ${reason.message}`;
    case 'lowered':
      return `The channel was lowered to ${classificationLabel(reason.channel)} while it ran.`;
    case 'left':
      return 'The agent left the channel.';
    case 'retried':
      return 'Its answer was asked for again while it was under way.';
    case 'call_limit':
      return `It asked its model ${reason.calls} times, as often as one answer or one step of a plan may, and was not done.`;
  }
}

/**
 * Whether the agent may be asked to answer anew after a turn given up so
 * (issues 259, 411), as the server's `GivenUpReason::may_be_answered_again`
 * has it: one that failed, whose channel was lowered or that reached the
 * limit of its model calls.
 */
export function mayBeAnsweredAgain(reason: GivenUpReason): boolean {
  return reason.kind === 'failed' || reason.kind === 'lowered' || reason.kind === 'call_limit';
}

/**
 * The notice of a turn given up (issues 145, 258), as the chat shows it -
 * live and from the history alike, named for its turn so that it is shown
 * once: whose turn it was, why, and when.
 */
export function givenUpNotice(turnId: string, reason: GivenUpReason, actor: ActorId, name: string | undefined, at: string, spanId?: string): Message {
  return {
    id: `turn-given-up:${turnId}`,
    role: 'System',
    content: givenUpText(reason),
    sender_id: actor,
    sender_name: name,
    turn_id: turnId,
    givenUp: reason,
    span_id: spanId,
    timestamp: at,
  };
}

/**
 * The mark of a step of a plan beginning (issue 263), as the chat keeps it -
 * live and from the history alike, named for its turn and step so that it
 * is kept once: whose turn it is, which step, and when.
 */
export function planStepMark(turnId: string, step: PlanStep, actor: ActorId, name: string | undefined, at: string): Message {
  return {
    id: `plan-step:${turnId}:${step.step_index}`,
    role: 'System',
    content: null,
    sender_id: actor,
    sender_name: name,
    turn_id: turnId,
    planStep: {step_index: step.step_index, total_steps: step.total_steps, description: step.description},
    timestamp: at,
  };
}

/**
 * The id of a notice the history records (issue 417), live and from the
 * history alike: the position of its entry - the envelope's `position`, the
 * item's `seq` -, so that it is shown once; none if it is not known.
 */
export function entryId(position: number | undefined): string | undefined {
  return position === undefined ? undefined : `entry:${position}`;
}

/**
 * The notice of a command an agent carried out (issue 269) - a record of old, read back from the
 * history: an agent carries out what a person asks of it as a call now (issue 645) -, named for
 * the turn it was carried out in so that it is shown once: which command, by which agent, when, on
 * whose word where that is known, and what it answered, to whom it was answered (issue 417).
 */
export function commandNotice(turnId: string, command: string, args: string, agent: ActorId, agentName: string | undefined, issuer: string | undefined, at: string, answer: {output: string; private: boolean}): Message {
  return {
    id: `command:${turnId}`,
    role: 'System',
    content: answer.output,
    sender_id: agent,
    sender_name: agentName,
    turn_id: turnId,
    commandOutput: {command, args, private: answer.private, agent: agentName ?? 'An agent', issuer},
    timestamp: at,
  };
}

/**
 * The notice of a command of the channel (issues 28, 417) - `/agent wakeup` - and
 * what it answered, as `senderName` ran it, at the position `position`.
 */
export function channelCommandNotice(command: string, output: string, senderName: string | undefined, at: string, position?: number): Message {
  return {
    id: entryId(position),
    role: 'System',
    content: output,
    sender_name: senderName,
    commandOutput: {command, private: false},
    timestamp: at,
  };
}

/**
 * The notice that an agent, called `agentName`, did not carry out `command` for `reason` (issue
 * 269) - for its issuer alone -, a record of old read back from the history (issue 645): named
 * for the turn `turnId` it failed in, so that it is shown once, at the position `position` where
 * it had none.
 */
export function commandFailedNotice(turnId: string | null, command: string, reason: string, agentName: string | undefined, at: string, position?: number): Message {
  return {
    id: turnId ? `command:${turnId}` : entryId(position),
    role: 'System',
    content: reason,
    sender_name: agentName,
    commandOutput: {command, private: true, agent: agentName, failed: true},
    timestamp: at,
  };
}

/** The notice that `senderName` asks you to respond (issue 278). */
export function nudgeNotice(senderName: string | undefined, at: string, position?: number): Message {
  return {id: entryId(position), role: 'System', content: null, sender_name: senderName, nudged: true, timestamp: at};
}

/** The notice that a chain between agents was cut off at its limit (issue 200). */
export function chainCutOffNotice(maxAgentHops: number, notAsked: ActorId[], at: string, position?: number): Message {
  return {id: entryId(position), role: 'System', content: null, chainCutOff: {maxAgentHops, notAsked}, timestamp: at};
}

/** The notice that it could not be decided who responds, so nobody was asked (issue 441). */
export function responderUndecidedNotice(at: string, position?: number): Message {
  return {id: entryId(position), role: 'System', content: null, responderUndecided: true, timestamp: at};
}

/**
 * The notice that your message mentioned `mentioned` by name, whom its thread could not bring in
 * (issue 602).
 */
export function notDrawnInNotice(mentioned: ActorId[], at: string, position?: number): Message {
  return {id: entryId(position), role: 'System', content: null, notDrawnIn: {mentioned}, timestamp: at};
}

/** The notice that `agentName` did not answer again, for `reason` (issue 234). */
export function retryRefusedNotice(reason: RetryRefused, agentName: string | undefined, at: string, position?: number): Message {
  return {id: entryId(position), role: 'System', content: null, sender_name: agentName, retryRefused: reason, timestamp: at};
}

/**
 * The notice that what you sent, of the kind `rejected`, was not let in, for `reason` (issue 304).
 */
export function eventRejectedNotice(rejected: string, reason: Rejection, at: string, position?: number): Message {
  return {id: entryId(position), role: 'System', content: null, eventRejected: {rejected, reason}, timestamp: at};
}

/**
 * The notice that what you sent, of the kind `refused`, was not taken by `byName`, the actor it
 * went to, for `reason` (issue 567).
 */
export function eventRefusedNotice(refused: string, reason: Rejection, byName: string | undefined, at: string, position?: number): Message {
  return {id: entryId(position), role: 'System', content: null, sender_name: byName, eventRefused: {refused, reason}, timestamp: at};
}

/**
 * The notice of something an agent does of its own accord (issue 284), as
 * the chat shows it: under way, kept by its turn until it ends - one turn
 * may do it more than once -, then ended with what came of it, `output`,
 * named for when it ended so that it is shown once, live and from the
 * history alike.
 */
export function activityNotice(turnId: string, activity: string, agent: ActorId, agentName: string | undefined, at: string, output?: string): Message {
  return {
    id: output === undefined ? activityUnderWay(turnId) : `activity:${turnId}:${at}`,
    role: 'System',
    content: output ?? null,
    sender_id: agent,
    sender_name: agentName,
    turn_id: turnId,
    activity: {activity, agent: agentName ?? 'An agent', underWay: output === undefined},
    timestamp: at,
  };
}

/** The id of the notice of the activity of turn `turnId` under way. */
export function activityUnderWay(turnId: string): string {
  return `activity:${turnId}:under-way`;
}

/** How the chat names someone called `name` in a notice: by handle, as a mention would. */
function named(name: string): string {
  const handle = handleOf(name);
  return handle ? `@${handle}` : name;
}

/**
 * The notice that `participant`, called `name`, joined or left the channel
 * (issue 408), as the chat shows it - live and from the history alike, named
 * for whom and when so that it is shown once: by their own act, the system's,
 * or that of `by`, called `byName`.
 */
export function participantNotice(change: 'joined' | 'left', participant: ActorId, name: string, by: ActorId, byName: string, at: string): Message {
  const who = named(name);
  const joined = change === 'joined';
  const content = sameActor(by, participant)
    ? `${who} has ${change} the channel`
    : isSystem(by)
      ? `${who} was ${joined ? 'added to' : 'removed from'} the channel`
      : `${named(byName)} has ${joined ? 'added' : 'removed'} ${who} ${joined ? 'to' : 'from'} the channel`;
  return {
    id: `participant-${change}:${actorKey(participant)}:${at}`,
    role: 'System',
    content,
    sender_id: by,
    sender_name: byName,
    participant: change,
    timestamp: at,
  };
}

/**
 * The notice that `byName` opened or closed the thread `thread` (issue 557), as the chat shows it -
 * live and from the history alike, named for the thread so that it is shown once. What is said in
 * the thread is left out of the line.
 */
export function threadNotice(change: 'opened' | 'closed', thread: string, by: ActorId, byName: string, at: string): Message {
  return {
    id: `thread-${change}:${thread}`,
    role: 'System',
    content: `${named(byName)} has ${change} a thread`,
    sender_id: by,
    sender_name: byName,
    timestamp: at,
    ...(change === 'closed' ? {closedThread: thread} : {}),
  };
}

/**
 * The notice that `byName` delegated the thread `thread` to `recipientName` (issue 621), as the
 * chat shows it - live and from the history alike, named for the thread, which is delegated once,
 * so that it is shown once.
 */
export function delegationNotice(thread: string, recipientName: string, by: ActorId, byName: string, at: string): Message {
  return {
    id: `thread-delegated:${thread}`,
    role: 'System',
    content: `${named(byName)} has delegated a thread to ${named(recipientName)}`,
    sender_id: by,
    sender_name: byName,
    timestamp: at,
  };
}

/** What a thread's delegate gave to read, as the notice heading it marks it (`Message.given`). */
export type Given = NonNullable<Message['given']>;

/**
 * The chat's messages for `message`, which the delegate `by` gave to read in `thread` (issues 557,
 * 690): a notice heading it, whose words the chat draws of what it marks (`Given`), and the
 * message itself - both kept once by the message's id. Given in the thread the delegate delegates
 * into it is a brief, as the kernel's `Envelope::is_brief` tells it; else it is given back from
 * there, telling of its brief where `back` says.
 */
export function givenToRead(message: Message, by: ActorId, thread: string | undefined, back?: GivenBack): Message[] {
  const from = delegatedThreadOf(by) ?? undefined;
  const given: Given = from !== undefined && from === thread
    ? {kind: 'brief'}
    : {kind: 'back', from, message: message.id, back};
  const notice: Message = {id: `given:${message.id}`, role: 'System', content: null, timestamp: message.timestamp, given};
  return [notice, message];
}

/**
 * Whether the line's view of a channel shows `envelope` to `me` (issue 557), as the kernel's
 * `Envelope::is_shown_in_line` says: what happens in the line - whose id is the channel's - or in
 * the whole channel, and of every other thread its approvals and its questions, which its calls
 * wait for, and a message that addresses `me`. Of those the events a user is delivered alone; what
 * happens in the whole channel known by its kind, since an event names only its context's thread.
 */
export function isShownInLine(envelope: Envelope, me: ActorId): boolean {
  const event = envelope.event;
  if (envelope.context.thread_id === envelope.context.channel_id) return true;
  if (typeof event === 'string') return false;
  const answeredApproval = event.InquiryAnswered !== undefined && 'approval' in event.InquiryAnswered.answer;
  const waitedFor = event.InquiryPut || answeredApproval || event.InquiryDecided || event.InquiryClosed;
  const said = event.CompleteMessageGenerated;
  const addressesMe = said !== undefined && isHeard(said) && addresses(said, me);
  return Boolean(waitedFor || isOfWholeChannel(envelope) || addressesMe);
}

/**
 * Whether `envelope` tells of what happens in the whole channel rather than in the thread its
 * context names (issue 557), known by its kind: a thread opened, closed or delegated (issue 621), a
 * change of a message, which reaches whoever shows the message.
 */
export function isOfWholeChannel(envelope: Envelope): boolean {
  const event = envelope.event;
  if (typeof event === 'string') return false;
  return Boolean(event.ThreadOpened || event.ThreadClosed || event.ThreadDelegated || event.MessageModified
    || event.MessageRevoked || event.MessageReclassified);
}

/**
 * Whether the view of the thread `thread` shows `envelope` (issue 595): what happens in it, and in
 * the whole channel.
 */
export function isShownInThread(envelope: Envelope, thread: string): boolean {
  return envelope.context.thread_id === thread || isOfWholeChannel(envelope);
}

/**
 * Whether the line's view of its channel shows `said` to `me` (issue 557): a message announced as
 * said in the line, or one that addresses `me` in another thread - as `isShownInLine` shows it
 * live.
 */
export function isSaidInLine(said: Said, me: ActorId): boolean {
  return said.thread === said.channelId || addresses(said.message, me);
}

/**
 * The chat's messages for `items` of a channel's history (issue 258): each
 * message said, the mark of each step of a plan begun (issue 263), the
 * notice of a turn given up, that of a command carried out or not (issue
 * 269), that of what an agent did of its own accord (issue 284) - whose, as
 * `nameOf` names them -, that of who joined or left (issue 408), named as
 * they were then, the notices the reader was given (issue 417), what came
 * back from a thread and which threads were opened and closed (issue 557). A
 * turn that finished, and an agent answering again, show nothing of their own.
 */
export function chatMessages(items: HistoryItem<Message>[], nameOf: (actor: ActorId) => string | undefined): Message[] {
  return items.flatMap((item): Message[] => {
    if ('said' in item) return [{...item.said, thread: item.thread}];
    if ('plan_step_started' in item) {
      const {turn_id, actor, at, ...step} = item.plan_step_started;
      return [planStepMark(turn_id, step, actor, nameOf(actor), at)];
    }
    if ('turn_given_up' in item) {
      const {turn_id, actor, reason, at} = item.turn_given_up;
      return [givenUpNotice(turn_id, reason, actor, nameOf(actor), at)];
    }
    if ('command_executed' in item) {
      const {turn_id, actor, issuer, command, args, output, to, at} = item.command_executed;
      return turn_id
        ? [commandNotice(turn_id, command, args, actor, nameOf(actor), nameOf(issuer), at, {output, private: to !== null})]
        : [channelCommandNotice(command, output, nameOf(actor), at, item.seq)];
    }
    if ('command_failed' in item) {
      const {turn_id, actor, command, reason, at} = item.command_failed;
      return [commandFailedNotice(turn_id, command, reason, nameOf(actor), at, item.seq)];
    }
    if ('retry_refused' in item) {
      const {reason, actor, at} = item.retry_refused;
      return [retryRefusedNotice(reason, nameOf(actor), at, item.seq)];
    }
    if ('chain_cut_off' in item) {
      const {max_agent_hops, not_asked, at} = item.chain_cut_off;
      return [chainCutOffNotice(max_agent_hops, not_asked, at, item.seq)];
    }
    if ('not_drawn_in' in item) {
      const {mentioned, at} = item.not_drawn_in;
      return [notDrawnInNotice(mentioned, at, item.seq)];
    }
    if ('responder_undecided' in item) {
      return [responderUndecidedNotice(item.responder_undecided.at, item.seq)];
    }
    if ('event_rejected' in item) {
      const {rejected, reason, at} = item.event_rejected;
      return [eventRejectedNotice(rejected, reason, at, item.seq)];
    }
    if ('event_refused' in item) {
      const {by, refused, reason, at} = item.event_refused;
      return [eventRefusedNotice(refused, reason, nameOf(by), at, item.seq)];
    }
    if ('response_requested' in item) {
      // A nudge alone shows a notice; a request for a mention has the message that made it.
      const {by, reason, at} = item.response_requested;
      return reason === 'nudged' ? [nudgeNotice(nameOf(by), at, item.seq)] : [];
    }
    if ('activity_finished' in item) {
      const {turn_id, actor, activity, output, at} = item.activity_finished;
      return [activityNotice(turn_id, activity, actor, nameOf(actor), at, output)];
    }
    if ('participant_joined' in item) {
      const {participant, name, by, by_name, at} = item.participant_joined;
      return [participantNotice('joined', participant, name, by, by_name, at)];
    }
    if ('participant_left' in item) {
      const {participant, name, by, by_name, at} = item.participant_left;
      return [participantNotice('left', participant, name, by, by_name, at)];
    }
    if ('given_to_read' in item) {
      const {message, by, back} = item.given_to_read;
      return givenToRead(message, by, item.thread, back);
    }
    if ('thread_opened' in item) {
      const {thread, by, by_name, at} = item.thread_opened;
      return [threadNotice('opened', thread, by, by_name, at)];
    }
    if ('thread_closed' in item) {
      const {thread, by, by_name, at} = item.thread_closed;
      return [threadNotice('closed', thread, by, by_name, at)];
    }
    if ('thread_delegated' in item) {
      const {thread, recipient_name, by, by_name, at} = item.thread_delegated;
      return [delegationNotice(thread, recipient_name, by, by_name, at)];
    }
    return [];
  });
}

/**
 * A row of the chat: a message, or a step of a plan (issues 258, 263) - the
 * internal messages of one step of a turn, shown together under the step
 * and folded, with the name of whose turn it is. `step` is `null` where it
 * is not known: a history from before steps were recorded, or one cut off in
 * the middle of a step.
 */
export type ChatRow =
  | {kind: 'message'; message: Message}
  | {kind: 'steps'; turnId: string | null; sender: string | undefined; step: PlanStep | null; messages: Message[]};

/**
 * The rows `messages` are shown as: the mark of a step begins a row of its
 * own, and each internal message joins the row right before it if that is
 * of its turn. Interrupted by another's - agents answering at once - it
 * begins a row of its own, under the step its turn was last in. `messages`
 * have their tool results merged (`mergeToolResults`), so that a step's call
 * and its result stay one message.
 */
export function chatRows(messages: Message[]): ChatRow[] {
  const rows: ChatRow[] = [];
  // The step each turn is in, as its last mark said.
  const steps = new Map<string | null, PlanStep>();
  for (const message of messages) {
    const last = rows[rows.length - 1];
    const turnId = message.turn_id ?? null;
    if (message.planStep) {
      steps.set(turnId, message.planStep);
      rows.push({kind: 'steps', turnId, sender: message.sender_name, step: message.planStep, messages: []});
    } else if (!message.internal) {
      rows.push({kind: 'message', message});
    } else if (joinsSteps(last, turnId)) {
      last.messages.push(message);
    } else {
      rows.push({kind: 'steps', turnId, sender: message.sender_name, step: steps.get(turnId) ?? null, messages: [message]});
    }
  }
  return rows;
}

/**
 * Whether an internal message of the turn `turnId` joins `row`, the last row before it, rather than
 * beginning a row of its own (`chatRows`): where that row is the turn's step.
 */
export function joinsSteps(row: ChatRow | undefined, turnId: string | null): row is Extract<ChatRow, {kind: 'steps'}> {
  return row?.kind === 'steps' && row.turnId === turnId;
}

/**
 * The turn a row was said in, or `null` for what was said outside of any - a user's message, a
 * notice of the channel.
 */
export function rowTurn(row: ChatRow): string | null {
  return row.kind === 'message' ? row.message.turn_id ?? null : row.turnId;
}

/** Rows of the chat shown together as of one turn (issue 415): the range `start..end` of them. */
export interface TurnGroup {
  /** The turn they were said in; `null` for a row outside of any. */
  turnId: string | null;
  start: number;
  end: number;
}

/**
 * The rows `rows` are shown in grouped by turn (issue 415): consecutive rows of the same turn form
 * one group, every row outside of a turn one of its own. A turn interrupted by another's - agents
 * answering at once - goes on in a group of its own, and so does one where the new messages begin,
 * `breakAt`.
 */
export function turnGroups(rows: ChatRow[], breakAt: number | null): TurnGroup[] {
  const groups: TurnGroup[] = [];
  rows.forEach((row, index) => {
    const turnId = rowTurn(row);
    const last = groups[groups.length - 1];
    if (last && turnId !== null && last.turnId === turnId && index !== breakAt) {
      last.end = index + 1;
    } else {
      groups.push({turnId, start: index, end: index + 1});
    }
  });
  return groups;
}

/**
 * The groups of a sub-agent's thread under a brief given in it (issue 690): the brief, and the work
 * it led to up to the next brief.
 */
export interface BriefGroups {
  /**
   * The groups of the brief: its notice (`Message.given`) and the brief itself. None for what came
   * before the first brief shown, whose brief lies on a page not read, and in a conversation given
   * no brief.
   */
  brief: TurnGroup[];
  /** The groups of the work the brief led to. */
  work: TurnGroup[];
  /** How many messages the work holds, those of a plan's steps counted one by one. */
  messages: number;
  /** Whether its work is shown open rather than folded. */
  open: boolean;
}

/**
 * The groups `groups` of the rows `rows` (`turnGroups`) under the briefs given among them (issue
 * 690): each brief heads the groups after it up to the next brief; what comes before the first
 * brief shown is under none, and so is all of a conversation given no brief. A brief is two groups,
 * its notice's and the next, the brief's own: the kernel gives a brief no turn, so that neither
 * joins a group of another row.
 *
 * The work of the newest brief is open, and that of one holding a new message - where the new
 * messages begin, `breakAt`, or after it -; the rest folded, as read.
 *
 * It tells neither where a brief stands nor which message of a turn answers it, the kernel's rule
 * (issue 619): that is told at the brief's task, in the thread it was given from
 * (`GivenBack::outcome`).
 */
export function briefGroups(rows: ChatRow[], groups: TurnGroup[], breakAt: number | null): BriefGroups[] {
  const briefs: BriefGroups[] = [];
  for (const group of groups) {
    const first = rows[group.start];
    const current = briefs[briefs.length - 1];
    if (first.kind === 'message' && first.message.given?.kind === 'brief') {
      briefs.push({brief: [group], work: [], messages: 0, open: false});
    } else if (current?.brief.length === 1 && current.work.length === 0) {
      // The brief itself, right after its notice.
      current.brief.push(group);
    } else {
      if (!current) briefs.push({brief: [], work: [], messages: 0, open: false});
      const under = briefs[briefs.length - 1];
      under.work.push(group);
      for (const row of rows.slice(group.start, group.end)) {
        under.messages += row.kind === 'message' ? 1 : row.messages.length;
      }
    }
  }
  briefs.forEach((under, index) => {
    const holdsNew = breakAt !== null && under.work.some(group => group.end > breakAt);
    under.open = index === briefs.length - 1 || holdsNew;
  });
  return briefs;
}

// The month by name ("29. Sept. 2026, 15:24"): at the small size timestamps
// are shown in, dots between digits are hard to make out.
const DATE_TIME = new Intl.DateTimeFormat(undefined, {
  year: 'numeric', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit',
});
const FULL_DATE_TIME = new Intl.DateTimeFormat(undefined, {dateStyle: 'full', timeStyle: 'medium'});

/**
 * A message's timestamp for display: date and time in the browser's time
 * zone and locale, and the full form with seconds for a tooltip - or `null`
 * if it is missing or unreadable.
 */
export function formatTimestamp(timestamp: string | undefined): {short: string; full: string} | null {
  if (!timestamp) return null;
  const date = new Date(timestamp);
  if (Number.isNaN(date.getTime())) return null;
  return {short: DATE_TIME.format(date), full: FULL_DATE_TIME.format(date)};
}

const SIZE = new Intl.NumberFormat(undefined, {maximumFractionDigits: 1});

/** A size in bytes as people read it, e.g. `1.4 MB`. */
export function formatSize(bytes: number): string {
  const units = ['B', 'kB', 'MB', 'GB'];
  let value = bytes;
  let unit = 0;
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1000;
    unit += 1;
  }
  return `${SIZE.format(value)} ${units[unit]}`;
}

const TOKENS = new Intl.NumberFormat();
const SHORT_TOKENS = new Intl.NumberFormat(undefined, {notation: 'compact', maximumFractionDigits: 1});

/** A number of tokens in full, e.g. `40,512`. */
export function formatTokens(tokens: number): string {
  return TOKENS.format(tokens);
}

/** A number of tokens in short, e.g. `40.5K`. */
export function formatTokensShort(tokens: number): string {
  return SHORT_TOKENS.format(tokens);
}

/**
 * How full a context was, as a share of its size between 0 and 1 - `tokens`
 * of prompt and answer against `size` - or `null` if the size is not known.
 */
export function fillLevel(tokens: number, size: number | undefined): number | null {
  return size ? Math.min(tokens / size, 1) : null;
}

/** Usage statistics under a heading, as label/value rows (issue 219). */
export interface StatGroup {
  title: string;
  rows: Array<[string, string]>;
}

/** A share of a context, e.g. `8 %`. */
function percent(level: number): string {
  return `${Math.round(level * 100)} %`;
}

/**
 * What an agent's calls used (issue 209), in two groups: its context - what
 * it holds now, against the context's size (issue 284) - and its usage,
 * summed over all calls, which grows much faster since every call is given
 * the whole context again.
 */
export function tokenUsageGroups(usage: TokenUsage): StatGroup[] {
  const level = fillLevel(usage.context_tokens, usage.context_size);
  const context: Array<[string, string]> = [['Tokens', formatTokens(usage.context_tokens)]];
  if (level === null) {
    context.push(['Size', 'unknown']);
  } else {
    context.push(['Size', formatTokens(usage.context_size!)], ['Filled', percent(level)]);
  }
  return [
    {title: 'Context', rows: context},
    {title: `Usage of all ${formatTokens(usage.calls)} ${usage.calls === 1 ? 'call' : 'calls'}`, rows: [
      ['Total input tokens', formatTokens(usage.prompt_tokens)],
      ['Total output tokens', formatTokens(usage.completion_tokens)],
    ]},
  ];
}

/** A duration the LLM backend reported in nanoseconds, in seconds. */
function seconds(nanoseconds: number): string {
  return `${(nanoseconds / 1e9).toFixed(2)} s`;
}

/**
 * The usage statistics of a message, grouped into its tokens and its
 * times, leaving out what was not reported; empty for messages that have
 * none (issue 43).
 */
export function usageGroups(message: Message): StatGroup[] {
  const measures = message.measures ?? {};
  const tokens: Array<[string, string]> = [];
  if (measures.prompt_tokens != null) tokens.push(['Input tokens', formatTokens(measures.prompt_tokens)]);
  if (measures.completion_tokens != null) tokens.push(['Output tokens', formatTokens(measures.completion_tokens)]);
  const level = fillLevel((measures.prompt_tokens ?? 0) + (measures.completion_tokens ?? 0), measures.context_size);
  if (level !== null && measures.context_size) {
    tokens.push(['Context', `${percent(level)} of ${formatTokens(measures.context_size)}`]);
  }
  const times: Array<[string, string]> = [];
  if (measures.prompt_duration != null) times.push(['Prompt time', seconds(measures.prompt_duration)]);
  if (measures.completion_duration != null) times.push(['Completion time', seconds(measures.completion_duration)]);
  if (measures.total_duration != null) times.push(['Total time', seconds(measures.total_duration)]);
  if (measures.completion_tokens != null && measures.completion_duration) {
    times.push(['Speed', `${(measures.completion_tokens / (measures.completion_duration / 1e9)).toFixed(1)} tokens/s`]);
  }
  return [
    {title: 'Tokens', rows: tokens},
    {title: 'Time', rows: times},
  ].filter(group => group.rows.length > 0);
}
