// What the web UI reads of the inquiries of calls that wait for people (issue 648).
import {agentActor, isSystem, sameActor} from './actor';
import type {ActorId, Approval, Asked, Inquiry, Questions} from './types';

/** The approvals among `inquiries`, in their order. */
export function approvalsAmong(inquiries: Inquiry[]): Asked<Approval>[] {
  return inquiries.flatMap(inquiry => 'approval' in inquiry ? [inquiry.approval] : []);
}

/** The questions among `inquiries`, in their order. */
export function questionsAmong(inquiries: Inquiry[]): Asked<Questions>[] {
  return inquiries.flatMap(inquiry => 'questions' in inquiry ? [inquiry.questions] : []);
}

/**
 * The name of whom the call of `asked` was made on request of (`Asked::on_request_of`), or `null`
 * where its agent made it of its own accord: as `nameOf` names them, else the system, else someone
 * unknown.
 */
export function requesterOf<K>(asked: Asked<K>, nameOf: (actor: ActorId) => string | undefined): string | null {
  const by = asked.initiator_id;
  if (sameActor(by, agentActor(asked.agent_id))) return null;
  return nameOf(by) ?? (isSystem(by) ? 'system' : 'someone unknown');
}
