// The tests of how a brief is told as a task (issue 690): where it stands as what is given back of
// it says, which result is its own, and what its giver is offered to do with it.

import {describe, expect, it} from 'vitest';
import type {GivenBack, Message, OperationDescription, ToolCall} from './types';
import {givenToRead, threadNotice} from './messages';
import {askLine, endLine, offersOf, subAgentOperationOf, taskKey, taskTold, tasksOf} from './tasks';
import {CHANNEL, ME, OTHER_AGENT, THREAD, message, result} from './testing';

/** The thread of a second sub-agent. */
const OTHER_THREAD = 'thread-2';

/** The operations the user may invoke here: asking and ending a sub-agent. */
const COMMANDS: OperationDescription[] = [{name: 'ask subagent'}, {name: 'end subagent'}];

/**
 * A call `id` that gave the sub-agent of `thread` the brief `brief`, starting it or asking it, by
 * `invoker`, with its result.
 */
function briefCall(id: string, brief: string, done: 'started' | 'asked', thread: string, invoker: ToolCall['invoker']) {
  const args = done === 'started' ? {personality: 'helper', brief} : {subagent: thread, brief};
  const name = done === 'started' ? 'start_subagent' : 'ask_subagent';
  const call: ToolCall = {id, function_name: name, arguments: args, presentation: 'subagent', invoker};
  const told = {...result(id, 'ok', 'subagent'), content: JSON.stringify({subagent: `agent of ${thread}`, thread, [done]: 'told'})};
  return {call, told};
}

/**
 * The message `id` of `ME` carrying the call that gave the sub-agent of `THREAD` the brief `brief`,
 * starting it or asking it, with its result.
 */
function briefing(id: string, brief: string, done: 'started' | 'asked' = 'started', invoker: ToolCall['invoker'] = {person: 'user-1'}): Message {
  const {call, told} = briefCall(`call-${id}`, brief, done, THREAD, invoker);
  return {id, role: 'User', sender_id: ME, content: null, tool_calls: [call], tool_results: [told]};
}

/**
 * What the delegate of `thread` gave back into the line as `id`, telling of the brief given at
 * `calling`.
 */
function givenBack(id: string, calling: string, outcome: GivenBack['outcome'], content = 'found it', thread = THREAD): Message[] {
  return givenToRead(message(id, OTHER_AGENT, content), {Delegate: thread}, CHANNEL, {calling_message: calling, outcome});
}

/** The notice that `THREAD` was closed. */
const closed = threadNotice('closed', THREAD, ME, 'me', '2026-11-23T12:05:00Z');

/** The task of the brief given at `calling` to the sub-agent of `thread`, among `messages`. */
const taskIn = (messages: Message[], calling = 'c1', thread = THREAD) => tasksOf(messages).get(taskKey(calling, thread));

describe('tasksOf', () => {
  it('tells a brief at work, then answered, with its result', () => {
    expect(taskIn([briefing('c1', 'find it')])).toMatchObject({state: 'at_work', brief: 'find it', latest: true, open: true});
    const answered = taskIn([briefing('c1', 'find it'), ...givenBack('b1', 'c1', 'answered')]);
    expect(answered?.state).toBe('answered');
    expect(answered?.result?.id).toBe('b1');
  });

  it('reads a brief given as the call\'s JSON text', () => {
    const asText = briefing('c1', '');
    asText.tool_calls = [{...asText.tool_calls![0], arguments: JSON.stringify({personality: 'helper', brief: 'as text'})}];
    expect(taskIn([asText])?.brief).toBe('as text');
  });

  it('tells an answer that follows, and then the answer', () => {
    const follows = [briefing('c1', 'find it'), ...givenBack('b1', 'c1', 'deferred', 'still on it')];
    expect(taskIn(follows)?.state).toBe('deferred');
    const done = taskIn([...follows, ...givenBack('b2', 'c1', 'answered')]);
    expect(done?.state).toBe('answered');
    expect(done?.result?.id).toBe('b2');
  });

  it('tells what came of a brief its sub-agent could not be asked, or gave up', () => {
    expect(taskIn([briefing('c1', 'find it'), ...givenBack('b1', 'c1', 'not_asked', 'gone')])?.state).toBe('not_asked');
    expect(taskIn([briefing('c1', 'find it'), ...givenBack('b1', 'c1', 'given_up', 'failed')])?.state).toBe('given_up');
  });

  it('lets a queued further brief wait, and pairs it with its own result, the newest the latest', () => {
    const messages = [briefing('c1', 'find it'), briefing('c2', 'and this', 'asked')];
    expect(taskIn(messages, 'c2')).toMatchObject({state: 'waiting', latest: true, brief: 'and this'});
    const first = [...messages, ...givenBack('b1', 'c1', 'answered', 'first')];
    expect(taskIn(first)).toMatchObject({state: 'answered', latest: false});
    expect(taskIn(first, 'c2')?.state).toBe('at_work');
    const second = taskIn([...first, ...givenBack('b2', 'c2', 'unanswered', 'none')], 'c2');
    expect(second?.state).toBe('unanswered');
    expect(second?.result?.id).toBe('b2');
  });

  it('tells the briefs of one message for two sub-agents apart', () => {
    const one = briefCall('call-1', 'find it', 'started', THREAD, 'model');
    const two = briefCall('call-2', 'check it', 'started', OTHER_THREAD, 'model');
    const both: Message = {id: 'c1', role: 'Assistant', content: null, tool_calls: [one.call, two.call], tool_results: [one.told, two.told]};
    const messages = [both, ...givenBack('b1', 'c1', 'answered', 'found', OTHER_THREAD)];
    expect(taskIn(messages)?.state).toBe('at_work');
    expect(taskIn(messages, 'c1', OTHER_THREAD)).toMatchObject({state: 'answered', brief: 'check it'});
  });

  it('tells a brief left under way as its thread closed as ended, one answered as it was', () => {
    expect(taskIn([briefing('c1', 'find it'), closed])).toMatchObject({state: 'ended', open: false});
    const follows = [briefing('c1', 'find it'), ...givenBack('b1', 'c1', 'deferred', 'still on it'), closed];
    expect(taskIn(follows)?.state).toBe('ended');
    expect(taskIn([briefing('c1', 'find it'), ...givenBack('b1', 'c1', 'answered'), closed])).toMatchObject({state: 'answered', open: false});
  });

  it('tells a sub-agent ended while at work as having left, its leave given back before or after the close', () => {
    expect(taskIn([briefing('c1', 'find it'), ...givenBack('b1', 'c1', 'left', 'gone'), closed])).toMatchObject({state: 'left', open: false});
    expect(taskIn([briefing('c1', 'find it'), closed, ...givenBack('b1', 'c1', 'left', 'gone')])).toMatchObject({state: 'left', open: false});
  });

  it('makes no task of what was given back of a brief whose call is not shown, nor of a sub-agent ended', () => {
    expect(tasksOf(givenBack('b1', 'c0', 'answered')).size).toBe(0);
    const ending = briefing('c1', '');
    const ended = {...ending, tool_results: [{...ending.tool_results![0], content: JSON.stringify({subagent: 'x', thread: THREAD, ended: 'told'})}]};
    expect(tasksOf([ended]).size).toBe(0);
  });

  it('leaves what was given back before briefs were told unpaired', () => {
    const unpaired = givenToRead(message('b1', OTHER_AGENT), {Delegate: THREAD}, CHANNEL);
    expect(taskIn([briefing('c1', 'find it'), ...unpaired])?.state).toBe('at_work');
  });
});

describe('taskTold', () => {
  it('tells the last given back of a task where it stands, an earlier one where it stood', () => {
    const follows = givenBack('b1', 'c1', 'deferred', 'still on it');
    const answer = givenBack('b2', 'c1', 'answered');
    const tasks = tasksOf([briefing('c1', 'find it'), ...follows, ...answer]);
    expect(taskTold(tasks, follows[0].given)).toMatchObject({current: false, state: 'deferred'});
    expect(taskTold(tasks, answer[0].given)).toMatchObject({current: true, state: 'answered'});
  });

  it('tells nothing of a brief given, nor of what tells of no task shown', () => {
    const tasks = tasksOf([briefing('c1', 'find it')]);
    expect(taskTold(tasks, {kind: 'brief'})).toBeNull();
    expect(taskTold(tasks, givenBack('b1', 'c0', 'answered')[0].given)).toBeNull();
  });
});

describe('offersOf', () => {
  it('offers its giver the end while at work, and nothing more', () => {
    expect(offersOf(taskIn([briefing('c1', 'find it')])!, ME, COMMANDS)).toEqual({passOn: false, briefAgain: false, end: true});
  });

  it('offers its giver to pass the answer on and a further brief once answered', () => {
    const answered = taskIn([briefing('c1', 'find it'), ...givenBack('b1', 'c1', 'answered')])!;
    expect(offersOf(answered, ME, COMMANDS)).toEqual({passOn: true, briefAgain: true, end: true});
  });

  it('offers a further brief after an answer, none or a giving up alone', () => {
    const after = (outcome: GivenBack['outcome']) => offersOf(taskIn([briefing('c1', 'find it'), ...givenBack('b1', 'c1', outcome)])!, ME, COMMANDS).briefAgain;
    expect(['answered', 'unanswered', 'given_up'].every(o => after(o as GivenBack['outcome']))).toBe(true);
    expect(['deferred', 'not_asked', 'left'].some(o => after(o as GivenBack['outcome']))).toBe(false);
  });

  it('offers nothing to another than its giver, nor of an agent\'s brief', () => {
    const answered = [briefing('c1', 'find it'), ...givenBack('b1', 'c1', 'answered')];
    expect(offersOf(taskIn(answered)!, {User: 'user-2'}, COMMANDS)).toEqual({passOn: false, briefAgain: false, end: false});
    const agents = [briefing('c1', 'find it', 'started', 'model'), ...givenBack('b1', 'c1', 'answered')];
    expect(offersOf(taskIn(agents)!, ME, COMMANDS)).toEqual({passOn: false, briefAgain: false, end: false});
  });

  it('offers what is listed alone, a further brief and the end only at the newest brief of an open thread', () => {
    const answered = [briefing('c1', 'find it'), ...givenBack('b1', 'c1', 'answered')];
    expect(offersOf(taskIn(answered)!, ME, [])).toEqual({passOn: true, briefAgain: false, end: false});
    const further = [...answered, briefing('c2', 'more', 'asked')];
    expect(offersOf(taskIn(further)!, ME, COMMANDS)).toEqual({passOn: true, briefAgain: false, end: false});
    expect(offersOf(taskIn([...answered, closed])!, ME, COMMANDS)).toEqual({passOn: true, briefAgain: false, end: false});
  });

  it('issues its lines by the sub-agent\'s thread, as the operations take their arguments', () => {
    expect(askLine(THREAD, 'and this')).toBe(`ask subagent ${THREAD} and this`);
    expect(endLine(THREAD)).toBe(`end subagent ${THREAD}`);
  });
});

describe('subAgentOperationOf', () => {
  it('tells what a call does with a sub-agent by its operation', () => {
    expect(subAgentOperationOf({function_name: 'start_subagent', arguments: {}})).toBe('start');
    expect(subAgentOperationOf({function_name: 'ask_subagent', arguments: {}})).toBe('ask');
    expect(subAgentOperationOf({function_name: 'end_subagent', arguments: {}})).toBe('end');
    expect(subAgentOperationOf({function_name: 'read_notes', arguments: {}})).toBeNull();
  });
});
