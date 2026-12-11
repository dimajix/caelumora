// The asks of calls that wait for people (issue 648), sorted by what they wait for.
import type {Approval, Ask, Asked, Questions} from './types';

/** The approvals among `asks`, in their order. */
export function approvalsAmong(asks: Ask[]): Asked<Approval>[] {
  return asks.flatMap(ask => 'approval' in ask ? [ask.approval] : []);
}

/** The questions among `asks`, in their order. */
export function questionsAmong(asks: Ask[]): Asked<Questions>[] {
  return asks.flatMap(ask => 'questions' in ask ? [ask.questions] : []);
}
