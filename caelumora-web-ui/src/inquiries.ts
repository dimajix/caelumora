// The inquiries of calls that wait for people (issue 648), sorted by what they wait for.
import type {Approval, Asked, Inquiry, Questions} from './types';

/** The approvals among `inquiries`, in their order. */
export function approvalsAmong(inquiries: Inquiry[]): Asked<Approval>[] {
  return inquiries.flatMap(inquiry => 'approval' in inquiry ? [inquiry.approval] : []);
}

/** The questions among `inquiries`, in their order. */
export function questionsAmong(inquiries: Inquiry[]): Asked<Questions>[] {
  return inquiries.flatMap(inquiry => 'questions' in inquiry ? [inquiry.questions] : []);
}
