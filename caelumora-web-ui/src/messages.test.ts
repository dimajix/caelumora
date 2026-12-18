// The tests of how the chat reads what the channel says (issue 595): which events the line's view
// shows, how tool calls and their results are shown together, at which messages a thread may be
// opened, and how a sub-agent's thread is grouped by its briefs.

import {describe, expect, it} from 'vitest';
import type {Message} from './types';
import {briefGroups, chatMessages, chatRows, givenToRead, isHeard, isOwnersAlone, isSaidInLine, onWordOf, operationOf, isShownInLine, isShownInThread, mergeToolResults, subAgentSentence, subAgentTold, threadOrigins, turnGroups, withoutQuietCalls, type TurnGroup} from './messages';
import {AGENT, CHANNEL, ME, OTHER_AGENT, THREAD, call, envelope, message, participant, result} from './testing';

describe('isShownInLine', () => {
  it('shows what happens in the line', () => {
    expect(isShownInLine(envelope({CompleteMessageGenerated: message('m1')}), ME)).toBe(true);
    expect(isShownInLine(envelope({ResponseStarted: {turn_id: 'turn-1'}}), ME)).toBe(true);
  });

  it('leaves out what is said in another thread, but a message that addresses the reader', () => {
    const said = message('m1');
    expect(isShownInLine(envelope({CompleteMessageGenerated: said}, AGENT, THREAD), ME)).toBe(false);
    expect(isShownInLine(envelope({TurnFinished: {turn_id: 'turn-1', messages: []}}, AGENT, THREAD), ME)).toBe(false);
    const mentioning = {...said, addressees: [ME]};
    expect(isShownInLine(envelope({CompleteMessageGenerated: mentioning}, AGENT, THREAD), ME)).toBe(true);
  });

  it('shows of another thread what waits for a person, and what happens in the whole channel', () => {
    const asked = {InquiryClosed: {id: 'question-1'}};
    expect(isShownInLine(envelope(asked, AGENT, THREAD), ME)).toBe(true);
    const opened = {ThreadOpened: {thread: THREAD, origin: {thread: CHANNEL, message: 'm1'}}};
    expect(isShownInLine(envelope(opened, AGENT, THREAD), ME)).toBe(true);
    const delegated = {ThreadDelegated: {thread: THREAD, recipient: OTHER_AGENT, recipient_name: 'helper'}};
    expect(isShownInThread(envelope(delegated), THREAD)).toBe(true);
  });
});

describe('isShownInThread', () => {
  it('shows what happens in the thread and in the whole channel, nothing of the line', () => {
    expect(isShownInThread(envelope({CompleteMessageGenerated: message('m1')}, AGENT, THREAD), THREAD)).toBe(true);
    expect(isShownInThread(envelope({CompleteMessageGenerated: message('m1')}), THREAD)).toBe(false);
    const revoked = {MessageRevoked: {message: 'm1', at: '2026-11-23T12:01:00Z'}};
    expect(isShownInThread(envelope(revoked), THREAD)).toBe(true);
  });
});

describe('isSaidInLine', () => {
  it('shows a message said in the line, or one of another thread that addresses the reader', () => {
    const said = {sessionId: 'session-1', channelId: CHANNEL, thread: CHANNEL, message: message('m1')};
    expect(isSaidInLine(said, ME)).toBe(true);
    expect(isSaidInLine({...said, thread: THREAD}, ME)).toBe(false);
    expect(isSaidInLine({...said, thread: THREAD, message: {...said.message, addressees: [ME]}}, ME)).toBe(true);
  });
});

describe('isHeard', () => {
  it('hears words and calls that are heard, whoever made them, not work (issue 652)', () => {
    expect(isHeard(message('m1'))).toBe(true);
    expect(isHeard({...message('m1'), internal: true})).toBe(false);
    const working: Message = {...message('m1'), content: null, tool_calls: [call('c1')]};
    expect(isHeard(working)).toBe(false);
    expect(isHeard({...working, tool_calls: [{...call('c1'), heard: true}]})).toBe(true);
    expect(isHeard({...working, role: 'User', sender_id: ME})).toBe(false);
    const results: Message = {id: 'm2', role: 'Tool', content: null, tool_results: [{...result('c1'), heard: true}]};
    expect(isHeard(results)).toBe(true);
    expect(isHeard({...results, tool_results: [result('c1')]})).toBe(false);
  });
});

describe('isOwnersAlone', () => {
  const HIDDEN = {call: 'owner', arguments: 'owner', result: 'owner'} as const;

  it('tells a message of nothing but the owner\'s reasoning (issue 630)', () => {
    const thought: Message = {...message('m1'), content: null, reasoning: 'weighing', reasoning_visibility: 'owner'};
    expect(isOwnersAlone(thought, ME)).toBe(true);
    expect(isOwnersAlone({...thought, content: 'and said'}, ME)).toBe(false);
    expect(isOwnersAlone({...thought, reasoning_visibility: 'channel'}, ME)).toBe(false);
    expect(isOwnersAlone({...thought, reasoning: undefined}, ME)).toBe(false);
  });

  it('tells a message of nothing but calls hidden from the channel, but one the reader invoked (issue 651)', () => {
    const hidden: Message = {...message('m1'), content: null, tool_calls: [{...call('c1'), visibility: HIDDEN}]};
    expect(isOwnersAlone(hidden, ME)).toBe(true);
    const results: Message = {id: 'm2', role: 'Tool', content: null, tool_results: [{...result('c1'), visibility: HIDDEN}]};
    expect(isOwnersAlone(results, ME)).toBe(true);
    const published: Message = {...hidden, tool_calls: [...hidden.tool_calls ?? [], call('c2')]};
    expect(isOwnersAlone(published, ME)).toBe(false);
    const mine: Message = {...hidden, tool_calls: [{...call('c1'), visibility: HIDDEN, invoker: {person: 'user-1'}}]};
    expect(isOwnersAlone(mine, ME)).toBe(false);
  });
});

describe('threadOrigins', () => {
  it('names the messages said in the line that a thread may hang at (issue 595)', () => {
    const said: Message = {...message('m1'), thread: CHANNEL};
    const others: Message[] = [
      {...message('m2'), thread: THREAD},
      {...message('m3'), thread: CHANNEL, revoked: '2026-11-29T12:00:00Z'},
      {...message('m4'), thread: CHANNEL, internal: true},
      {id: 'm5', role: 'Tool', thread: CHANNEL, content: null, tool_results: [result('c1')]},
    ];
    expect(threadOrigins([said, ...others], CHANNEL, ME)).toEqual(new Set(['m1']));
  });

  it('leaves out the owner\'s reasoning alone, told as the server sent it (issues 630, 631)', () => {
    const thought: Message = {
      ...message('m1'), thread: CHANNEL, content: null, reasoning: 'weighing', reasoning_visibility: 'owner',
    };
    const noting: Message = {
      ...thought, id: 'm2', tool_calls: [call('c1', 'quiet')], tool_results: [result('c1', 'ok', 'quiet')],
    };
    expect(threadOrigins([thought, noting], CHANNEL, ME)).toEqual(new Set(['m2']));
  });
});

describe('tool calls', () => {

  it('shows a result with the call it answers, and leaves the tool message out', () => {
    const calling: Message = {...message('m1'), tool_calls: [call('c1')]};
    const answered: Message = {id: 'm2', role: 'Tool', content: null, tool_results: [result('c1')]};
    const merged = mergeToolResults([calling, answered]);
    expect(merged.map(m => m.id)).toEqual(['m1']);
    expect(merged[0].tool_results?.map(r => [r.id, r.message_id])).toEqual([['c1', 'm2']]);
  });

  it('leaves a result whose call is not shown where it is', () => {
    const answered: Message = {id: 'm2', role: 'Tool', content: null, tool_results: [result('c1')]};
    expect(mergeToolResults([message('m1'), answered])).toEqual([message('m1'), answered]);
  });

  it('leaves out a quiet call that did not fail, and a message that held nothing else', () => {
    const quiet: Message = {...message('m1', AGENT, ''), tool_calls: [call('c1', 'quiet')], tool_results: [result('c1', 'ok', 'quiet')]};
    expect(withoutQuietCalls([quiet])).toEqual([]);
    const failed: Message = {...quiet, tool_results: [result('c1', 'failed', 'quiet')]};
    expect(withoutQuietCalls([failed])).toEqual([failed]);
    const saying: Message = {...quiet, content: 'looked it up'};
    expect(withoutQuietCalls([saying])).toEqual([{...saying, tool_calls: [], tool_results: []}]);
  });
});

describe('operationOf', () => {
  it('reads the name a model calls a tool by into the words of its operation', () => {
    expect(operationOf('load_skill')).toBe('load skill');
    expect(operationOf('tracker-api_issues_list')).toBe('tracker-api issues list');
    expect(operationOf('echo')).toBe('echo');
  });
});

describe('onWordOf', () => {
  it('names the person on whose word a call is made, where another says it (issue 645)', () => {
    const alice = {User: 'user-alice'};
    const taking_part = [participant(alice, 'alice')];
    const theirs = {...call('c1'), invoker: {person: 'user-alice'}};
    expect(onWordOf(theirs, message('m1', AGENT), taking_part)).toBe('alice');
    expect(onWordOf(call('c1'), message('m1', AGENT), taking_part)).toBeUndefined();
    expect(onWordOf(theirs, message('m1', alice), taking_part)).toBeUndefined();
    expect(onWordOf({...theirs, invoker: {person: 'user-gone'}}, message('m1', AGENT), taking_part)).toBeUndefined();
  });
});

describe('subAgentTold', () => {
  // Issue 690: a person is told what was done with a sub-agent in a sentence of its own, built of
  // the result its model is given too.
  const told = (content: string, status: 'ok' | 'failed' = 'ok') =>
    subAgentTold({...result('c1', status, 'subagent'), content});

  it('reads the name, the thread and what was done', () => {
    const started = told(JSON.stringify({subagent: 'curious-researcher', thread: 't-1', started: 'For the model.'}));
    expect(started).toEqual({name: 'curious-researcher', thread: 't-1', done: 'started'});
    expect(subAgentSentence(started!)).toBe('curious-researcher works on the brief');
    const asked = told(JSON.stringify({subagent: 'curious-researcher', thread: 't-1', asked: '…'}));
    expect(subAgentSentence(asked!)).toBe('curious-researcher was asked');
    const ended = told(JSON.stringify({subagent: 'curious-researcher', thread: 't-1', ended: '…'}));
    expect(subAgentSentence(ended!)).toBe('curious-researcher was ended');
  });

  it('reads nothing of a failure, of another presentation, or of what it cannot read', () => {
    const content = JSON.stringify({subagent: 'x', thread: 't-1', started: '…'});
    expect(told(content, 'failed')).toBeNull();
    expect(subAgentTold({...result('c1', 'ok', 'shell'), content})).toBeNull();
    expect(told('not JSON')).toBeNull();
    expect(told(JSON.stringify({subagent: 'x', thread: 't-1'}))).toBeNull();
  });
});

describe('givenToRead', () => {
  it('marks a brief given in its delegate\'s own thread, and what it gave back elsewhere', () => {
    const [brief] = givenToRead(message('m1', ME), {Delegate: THREAD}, THREAD);
    expect(brief.given).toEqual({kind: 'brief'});
    expect(brief.content).toBeNull();
    const back = {calling_message: 'c1', outcome: 'answered' as const};
    const [notice, given] = givenToRead(message('m2'), {Delegate: THREAD}, CHANNEL, back);
    expect(notice.given).toEqual({kind: 'back', from: THREAD, message: 'm2', back});
    expect(notice.id).toBe('given:m2');
    expect(given.id).toBe('m2');
  });

  it('marks them alike from the history', () => {
    const at = '2026-11-23T12:00:00Z';
    const items = [
      {seq: 1, thread: THREAD, given_to_read: {recipient: OTHER_AGENT, by: {Delegate: THREAD}, message: message('m1', ME), at}},
      {seq: 2, thread: CHANNEL, given_to_read: {recipient: ME, by: {Delegate: THREAD}, message: message('m2', AGENT), back: {calling_message: 'c1', outcome: 'answered' as const}, at}},
    ];
    const read = chatMessages(items, () => undefined);
    expect(read[0].given).toEqual({kind: 'brief'});
    expect(read[2].given).toMatchObject({kind: 'back', from: THREAD, back: {calling_message: 'c1'}});
  });
});

describe('briefGroups', () => {
  /** The brief `id` given in `THREAD`, as the chat holds it: its notice, and itself. */
  const brief = (id: string): Message[] => givenToRead(message(id, ME, 'find it'), {Delegate: THREAD}, THREAD);
  /** A message of the sub-agent's work in the turn `turn`, a step of it with `internal`. */
  const work = (id: string, turn: string, internal = false): Message => ({...message(id), turn_id: turn, internal});
  /** `messages` under their briefs, the new ones beginning at the row `breakAt`. */
  const underBriefs = (messages: Message[], breakAt: number | null = null) => {
    const rows = chatRows(messages);
    return {rows, briefs: briefGroups(rows, turnGroups(rows, breakAt), breakAt)};
  };
  /** The groups of `messages` under their briefs, each by the ids of its messages. */
  const grouped = (messages: Message[]) => {
    const {rows, briefs} = underBriefs(messages);
    const ids = (groups: TurnGroup[]) => groups.flatMap(group => rows.slice(group.start, group.end))
      .flatMap(row => row.kind === 'message' ? [row.message.id] : row.messages.map(m => m.id));
    return briefs.map(under => ({brief: ids(under.brief), work: ids(under.work), messages: under.messages}));
  };
  /** Which briefs' work among `messages` is open, the new ones beginning at the row `breakAt`. */
  const opened = (messages: Message[], breakAt: number | null = null) =>
    underBriefs(messages, breakAt).briefs.map(under => under.open);
  /** Two briefs, each with its work: rows 0-2 and 3-5. */
  const twoBriefs = [...brief('b1'), work('w1', 't1'), ...brief('b2'), work('w2', 't2')];

  it('heads the work of each brief by it, up to the next', () => {
    const messages = [...brief('b1'), work('w1', 't1', true), work('w2', 't1'), ...brief('b2'), work('w3', 't2')];
    expect(grouped(messages)).toEqual([
      {brief: ['given:b1', 'b1'], work: ['w1', 'w2'], messages: 2},
      {brief: ['given:b2', 'b2'], work: ['w3'], messages: 1},
    ]);
  });

  it('counts the messages of a plan\'s steps one by one', () => {
    const messages = [...brief('b1'), work('w1', 't1', true), work('w2', 't1', true), work('w3', 't1')];
    expect(grouped(messages)[0].messages).toBe(3);
  });

  it('heads no work yet of a brief just given', () => {
    expect(grouped(brief('b1'))).toEqual([{brief: ['given:b1', 'b1'], work: [], messages: 0}]);
  });

  it('puts what came before the first brief shown under none, and a conversation given none whole', () => {
    expect(grouped([work('w0', 't0'), ...brief('b1'), work('w1', 't1')])).toEqual([
      {brief: [], work: ['w0'], messages: 1},
      {brief: ['given:b1', 'b1'], work: ['w1'], messages: 1},
    ]);
    expect(grouped([message('m1', ME), message('m2')])).toEqual([{brief: [], work: ['m1', 'm2'], messages: 2}]);
    expect(briefGroups([], [], null)).toEqual([]);
  });

  it('opens the newest brief\'s work and folds an earlier one\'s', () => {
    expect(opened(twoBriefs)).toEqual([false, true]);
  });

  it('opens an earlier brief\'s work where the new messages begin in it', () => {
    expect(opened(twoBriefs, 2)).toEqual([true, true]);
  });

  it('opens an earlier brief\'s work where the new messages begin at the brief', () => {
    const threeBriefs = [...twoBriefs, ...brief('b3'), work('w3', 't3')];
    expect(opened(threeBriefs, 3)).toEqual([false, true, true]);
  });
});
