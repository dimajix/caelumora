// A step of a plan an agent works through (issues 258, 263): its answers, tool calls and results,
// and the answer that streams in, folded under one toggle headed by the step (`Fold`).

import React from 'react';
import {ListChecks} from 'lucide-react';
import type {PlanStep} from '../types';
import {Fold} from './Fold';

interface PlanStepsProps {
  /** Who works on the plan. */
  name: string;
  /** The step, or `null` if it is not known: the messages are then headed by the plan alone. */
  step: PlanStep | null;
  /** How many messages the step holds. */
  count: number;
  /** Whether it is the step its turn is in now: open then, folded once the turn moved on. */
  underWay: boolean;
  /**
   * Whether an answer of the step streams in, shown after its messages - also before it has any.
   */
  streaming: boolean;
  /** The messages, and the answer that streams in, as the chat renders them. */
  children: React.ReactNode;
}

export const PlanSteps: React.FC<PlanStepsProps> = ({name, step, count, underWay, streaming, children}) => {
  const which = step ? `step ${step.step_index + 1} of ${step.total_steps}` : 'the plan';
  const heading = (
    <>
      {name} {underWay ? 'works' : 'worked'} on {which}
      {step && <span className="font-medium"> · {step.description}</span>}
      {underWay
        ? <span className="inline-block ml-1.5 w-1.5 h-1.5 bg-green-500 rounded-full animate-working align-middle" />
        : <span className="opacity-70"> · {count} {count === 1 ? 'message' : 'messages'}</span>}
    </>
  );
  return (
    <Fold icon={ListChecks} heading={heading} open={underWay}>
      {(count > 0 || streaming) && children}
    </Fold>
  );
};
