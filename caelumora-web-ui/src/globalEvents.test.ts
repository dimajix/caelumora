// The tests of what the views read of an event of the global stream: for whom what waits in a
// channel changed (issue 594), and what the session list does with a session's change.

import {describe, expect, it} from 'vitest';
import type {GlobalEvent} from './types';
import {sessionChange, waitingChanged} from './globalEvents';
import {CHANNEL, ME} from './testing';

const SESSION = 'session-1';

/** A channel's custom change `name` with `data`, as the global stream sends it. */
function custom(name: string, data: unknown): GlobalEvent {
  return {kind: 'channel', id: CHANNEL, within: SESSION, change: {Custom: {name, data}}};
}

describe('waitingChanged', () => {
  it('tells where and for whom what waits changed', () => {
    expect(waitingChanged(custom('waiting_changed', ME))).toEqual({sessionId: SESSION, channelId: CHANNEL, user: ME});
  });

  it('is nothing for another change of the channel', () => {
    expect(waitingChanged(custom('said', {message: {}, thread: CHANNEL}))).toBeNull();
    expect(waitingChanged({kind: 'channel', id: CHANNEL, within: SESSION, change: 'Deleted'})).toBeNull();
  });
});

describe('sessionChange', () => {
  it('renames a session the stream says renamed (issue 638)', () => {
    expect(sessionChange({kind: 'session', id: SESSION, change: {Renamed: 'Planning'}}))
      .toEqual({kind: 'rename', sessionId: SESSION, name: 'Planning'});
  });

  it('fetches a session again whose channel was renamed', () => {
    expect(sessionChange({kind: 'channel', id: CHANNEL, within: SESSION, change: {Renamed: 'side'}}))
      .toEqual({kind: 'refresh', sessionId: SESSION});
  });

  it('fetches a session again for another update, and ignores what is no change of it', () => {
    expect(sessionChange({kind: 'session', id: SESSION, change: {Updated: {LanguageChanged: 'de'}}}))
      .toEqual({kind: 'refresh', sessionId: SESSION});
    expect(sessionChange({kind: 'session', id: SESSION, change: {Custom: {name: 'started', data: null}}}))
      .toEqual({kind: 'ignore'});
  });
});
