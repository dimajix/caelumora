// The tests of what the session list tells of what waits for the user in a channel (issue 594):
// what waits, and whether more waits than before, which it notifies of; and of the message a
// conversation - the line, or a thread - is marked read up to (issue 404).

import {describe, expect, it} from 'vitest';
import type {Message} from './types';
import {ME, call, message, result} from './testing';
import {readUpTo, waitingLabel, waitsMore} from './unread';

describe('waitsMore', () => {
  it('tells an inquiry put since', () => {
    expect(waitsMore(undefined, 1)).toBe(true);
    expect(waitsMore(1, 2)).toBe(true);
  });

  it('is not what ended, nor what stays', () => {
    expect(waitsMore(2, 1)).toBe(false);
    expect(waitsMore(1, 1)).toBe(false);
  });
});

describe('waitingLabel', () => {
  it('counts what waits, and is empty where nothing does', () => {
    expect(waitingLabel(3)).toBe('3 waiting for you');
    expect(waitingLabel(1)).toBe('1 waiting for you');
    expect(waitingLabel(0)).toBe('');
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

  it('reads up to the tool message whose heard results are shown with their call (issue 652)', () => {
    const calling: Message = {...message('m2'), content: null, tool_calls: [{...call('c1'), heard: true}]};
    const answered: Message = {id: 'm3', role: 'Tool', sender_id: calling.sender_id, content: null, tool_results: [{...result('c1'), heard: true}]};
    expect(readUpTo([message('m1'), calling, answered], ME)).toBe('m3');
  });

  it('passes over a call hidden from the channel alone, but one the reader invoked (issue 651)', () => {
    const visibility = {call: 'owner', arguments: 'owner', result: 'owner'} as const;
    const hidden: Message = {...message('m2'), content: null, tool_calls: [{...call('c1'), visibility}]};
    expect(readUpTo([message('m1'), hidden], ME)).toBe('m1');
    const mine: Message = {...hidden, tool_calls: [{...call('c1'), visibility, invoker: {person: 'user-1'}}]};
    expect(readUpTo([message('m1'), mine], ME)).toBe('m2');
  });
});
