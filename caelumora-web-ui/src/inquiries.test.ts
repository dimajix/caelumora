// The tests of on whose request a call that waits for people was made (issue 648).

import {describe, expect, it} from 'vitest';
import {agentIdOf, sameActor} from './actor';
import {requesterOf} from './inquiries';
import {AGENT, CHANNEL, ME, THREAD, call} from './testing';
import type {ActorId, Approval, Asked} from './types';

/** An approval of a call of `AGENT`'s, made on request of `initiator`. */
function approval(initiator: ActorId): Asked<Approval> {
  const agent_id = agentIdOf(AGENT) ?? '';
  return {id: 'i1', session_id: 's1', channel_id: CHANNEL, thread_id: THREAD, agent_id, initiator_id: initiator, tool_call: call('c1')};
}

describe('requesterOf', () => {
  const nameOf = (actor: ActorId) => sameActor(actor, ME) ? 'Alice' : undefined;

  it('names whoever caused the call', () => {
    expect(requesterOf(approval(ME), nameOf)).toBe('Alice');
  });

  it('is nobody where the agent made it of its own accord', () => {
    expect(requesterOf(approval(AGENT), nameOf)).toBeNull();
  });

  it('names the system, and else someone unknown', () => {
    expect(requesterOf(approval('System'), nameOf)).toBe('system');
    expect(requesterOf(approval({User: 'user-2'}), nameOf)).toBe('someone unknown');
  });
});
