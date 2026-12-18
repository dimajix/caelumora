// A brief as a task (issue 690): where it stands and what came of it, derived from a conversation -
// the calls that gave a sub-agent its briefs, what its thread's delegate gave back of them, and the
// threads closed -, and what its giver is offered to do with it.

import type {ActorId, Message, OperationDescription, Outcome, ToolCall} from './types';
import {argumentsObject, isInvokedBy, operationOf, subAgentTold, textOf, type Given} from './messages';

/** The operations on a sub-agent, as a person names them in a line (`caelumora-subagents`). */
const OPERATIONS = {start: 'start subagent', ask: 'ask subagent', end: 'end subagent'} as const;

/** What an operation on a sub-agent does with it. */
export type SubAgentOperation = keyof typeof OPERATIONS;

/**
 * Where a task stands: its sub-agent at work on it, or `waiting` behind an earlier brief still at
 * work; what came of it as its delegate gave it back (`deferred`: its answer follows); or `ended` -
 * its sub-agent's thread closed with the brief open.
 */
export type TaskState = 'at_work' | 'waiting' | Outcome | 'ended';

/** A brief as a task: the call that gave it, its sub-agent, where it stands and what came of it. */
export interface Task {
  /** The thread that owns its sub-agent. */
  thread: string;
  /** Its sub-agent's name. */
  name: string;
  /** The call that gave the brief - its invoker the giver. */
  call: ToolCall;
  /** The brief, as the call gave it; `null` where it cannot be read. */
  brief: string | null;
  state: TaskState;
  /** What its delegate last gave back of it, once something was. */
  result?: Message;
  /** Whether it is the newest brief of its sub-agent here: where its sub-agent is given more. */
  latest: boolean;
  /** Whether its sub-agent's thread is open, as far as the conversation tells. */
  open: boolean;
}

/** What a task's giver is offered to do with it. */
export interface TaskOffers {
  /** Pass its answer on, as their own message. */
  passOn: boolean;
  /** Give its sub-agent a further brief. */
  briefAgain: boolean;
  /** End its sub-agent. */
  end: boolean;
}

/**
 * A task as what was given back of it tells of it: whether that is its last, and where it stood.
 */
export interface TaskTold {
  task: Task;
  /** Whether it is what was last given back of the task, where its giver acts on it. */
  current: boolean;
  /** Where the task stood as it was given back: where it stands, for the last. */
  state: TaskState;
}

/**
 * What `call` does with a sub-agent, told by the operation it is of (`operationOf`); `null` for a
 * call of another operation.
 */
export function subAgentOperationOf(call: ToolCall): SubAgentOperation | null {
  const operation = operationOf(call.function_name);
  const found = Object.entries(OPERATIONS).find(([, name]) => name === operation);
  return found ? found[0] as SubAgentOperation : null;
}

/**
 * The key a brief is known by (issue 690): the message carrying the call that gave it, and the
 * thread of its sub-agent - one message of a model may carry calls for two.
 */
export function taskKey(callingMessage: string, thread: string): string {
  return `${callingMessage}:${thread}`;
}

/** Whether a task in `state` still waits for something to come of it. */
function underWay(state: TaskState): boolean {
  return state === 'at_work' || state === 'waiting' || state === 'deferred';
}

/** The states after which its sub-agent takes a further brief. */
const ASKABLE: readonly TaskState[] = ['answered', 'unanswered', 'given_up'];

/**
 * The tasks the briefs among `messages` are, by `taskKey` - `messages` with their tool results
 * merged (`mergeToolResults`), in the order they were said: each call presented `subagent` that
 * started or asked a sub-agent, what was given back naming it (`Message.given`) - the last says
 * where it stands -, and the closing of its sub-agent's thread (`Message.closedThread`). A brief
 * still at work behind an earlier one of its sub-agent that is under way waits. What was given back
 * of a brief whose call is not among `messages` makes no task.
 *
 * That a thread was closed is read from its notice here, not from the threads the chat lists: those
 * are listed only to a reader of the whole channel (issue 655), and fetched again after a thread
 * opened, so that a task would seem ended before its thread was listed.
 */
export function tasksOf(messages: Message[]): Map<string, Task> {
  const tasks = new Map<string, Task>();
  const byId = new Map(messages.flatMap(m => m.id ? [[m.id, m] as const] : []));
  // The key of the newest brief of each sub-agent, by its thread.
  const newest = new Map<string, string>();
  for (const message of messages) {
    for (const call of message.id ? message.tool_calls ?? [] : []) {
      const result = message.tool_results?.find(r => r.id === call.id);
      const told = result ? subAgentTold(result) : null;
      if (!told || told.done === 'ended') continue;
      const key = taskKey(message.id!, told.thread);
      const brief = textOf(argumentsObject(call.arguments), 'brief');
      tasks.set(key, {thread: told.thread, name: told.name, call, brief, state: 'at_work', latest: false, open: true});
      newest.set(told.thread, key);
    }
    const back = givenBackOf(message.given);
    const task = back && tasks.get(taskKey(back.calling_message, back.from));
    if (back && task) {
      task.state = back.outcome;
      task.result = back.message ? byId.get(back.message) : undefined;
    }
    for (const task of message.closedThread ? tasks.values() : []) {
      if (task.thread !== message.closedThread) continue;
      task.open = false;
      if (underWay(task.state)) task.state = 'ended';
    }
  }
  for (const key of newest.values()) tasks.get(key)!.latest = true;
  // A brief at work behind one of its sub-agent still under way waits for it.
  const before = new Map<string, boolean>();
  for (const task of tasks.values()) {
    if (task.state === 'at_work' && before.get(task.thread)) task.state = 'waiting';
    before.set(task.thread, (before.get(task.thread) ?? false) || underWay(task.state));
  }
  return tasks;
}

/** What `given` tells of a brief: what was given back naming its call, from its thread. */
function givenBackOf(given: Given | undefined) {
  if (given?.kind !== 'back' || !given.back || given.from === undefined) return null;
  return {...given.back, from: given.from, message: given.message};
}

/**
 * The task among `tasks` that what `given` marks tells of (`Message.given`): what was given back of
 * a brief whose call is shown - its last, where it stands; an earlier one, where it stood then.
 * `null` for a brief given, and for what tells of no task shown.
 */
export function taskTold(tasks: ReadonlyMap<string, Task>, given: Given | undefined): TaskTold | null {
  const back = givenBackOf(given);
  const task = back && tasks.get(taskKey(back.calling_message, back.from));
  if (!back || !task) return null;
  const current = task.result?.id !== undefined && task.result.id === back.message;
  return {task, current, state: current ? task.state : back.outcome};
}

/**
 * What `me` is offered to do with `task`, among the operations `commands` they may invoke here:
 * nothing but as its giver; its answer passed on - put into the field to write in, which needs no
 * operation -, once it answered; a further brief only at what came of the newest brief of its
 * sub-agent, where it takes one; its end at the newest brief while its thread is open, also while
 * at work.
 */
export function offersOf(task: Task, me: ActorId, commands: OperationDescription[]): TaskOffers {
  const giver = isInvokedBy(task.call, me);
  const listed = (name: string) => commands.some(command => command.name === name);
  const live = giver && task.latest && task.open;
  return {
    passOn: giver && task.state === 'answered' && !!task.result?.content,
    briefAgain: live && ASKABLE.includes(task.state) && listed(OPERATIONS.ask),
    end: live && listed(OPERATIONS.end),
  };
}

/**
 * The line that gives the sub-agent of `thread` the further brief `brief`, its arguments in the
 * order `ask subagent` takes them.
 */
export function askLine(thread: string, brief: string): string {
  return `${OPERATIONS.ask} ${thread} ${brief}`;
}

/** The line that ends the sub-agent of `thread`. */
export function endLine(thread: string): string {
  return `${OPERATIONS.end} ${thread}`;
}
