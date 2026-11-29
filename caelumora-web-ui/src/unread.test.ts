// The tests of what the session list tells of what waits for the user in a channel (issue 594):
// what waits, and whether more waits than before, which it notifies of; and of the message a
// conversation - the line, or a thread - is marked read up to (issue 404).

import {describe, expect, it} from 'vitest';
import type {Message} from './types';
import {ME, call, message, result} from './testing';
import {readUpTo, waitingLabel, waitsMore} from './unread';

describe('waitsMore', () => {
  it('tells an approval or questions asked since', () => {
    expect(waitsMore(undefined, {approvals: 1, questions: 0})).toBe(true);
    expect(waitsMore({approvals: 1, questions: 0}, {approvals: 1, questions: 1})).toBe(true);
  });

  it('is not what ended, nor what stays', () => {
    expect(waitsMore({approvals: 1, questions: 1}, {approvals: 0, questions: 1})).toBe(false);
    expect(waitsMore({approvals: 1, questions: 0}, {approvals: 1, questions: 0})).toBe(false);
  });
});

describe('waitingLabel', () => {
  it('counts what waits, and is empty where nothing does', () => {
    expect(waitingLabel({approvals: 1, questions: 2})).toBe('1 approval, 2 sets of questions');
    expect(waitingLabel({approvals: 0, questions: 1})).toBe('1 set of questions');
    expect(waitingLabel({approvals: 0, questions: 0})).toBe('');
    expect(waitingLabel(undefined)).toBe('');
  });
});

describe('readUpTo', () => {
  it('marks the newest message of someone else shown, not one of the user\'s own nor a notice', () => {
    const own = message('m2', ME);
    const notice: Message = {...message('m3'), nudged: true};
    const quiet: Message = {...message('m4'), content: null, tool_calls: [call('c1', 'quiet')], tool_results: [result('c1', 'ok', 'quiet')]};
    expect(readUpTo([message('m1'), own, notice, quiet], ME)).toBe('m1');
    expect(readUpTo([own], ME)).toBeNull();
  });

  it('passes over the owner\'s reasoning alone, told as the server sent it (issues 630, 631)', () => {
    const thought: Message = {...message('m2'), content: null, reasoning: 'weighing', reasoning_visibility: 'owner'};
    const noting: Message = {...thought, id: 'm3', tool_calls: [call('c1', 'quiet')], tool_results: [result('c1', 'ok', 'quiet')]};
    expect(readUpTo([message('m1'), thought], ME)).toBe('m1');
    expect(readUpTo([message('m1'), thought, noting], ME)).toBe('m3');
  });
});
