// A brief as a task (issue 690): the brief, where it stands and what its giver may do with it - at
// the call that gave it, and heading what its sub-agent's delegate gave back of it, where that
// came.

import React, {useContext, useState} from 'react';
import {ChatChannelContext} from '../chatChannel';
import {cn} from '../classNames';
import {useShownChannel} from '../shownChannel';
import {offersOf, type Task, type TaskState} from '../tasks';

/** Where a task stands, in words. */
function stateText(state: TaskState): string {
  switch (state) {
    case 'at_work': return 'at work';
    case 'waiting': return 'waits for the brief before it';
    case 'deferred': return 'its answer follows';
    case 'answered': return 'answered';
    case 'unanswered': return 'ended without an answer';
    case 'given_up': return 'given up';
    case 'not_asked': return 'could not be asked';
    case 'left': return 'left before it answered';
    case 'ended': return 'ended';
  }
}

/**
 * The task `task` as it stands at `state` - where it stands, unless shown as it stood earlier -:
 * its brief and where it stood, and - with `actions`, in the chat - what the user may do with it
 * as its giver (`offersOf`): pass its answer on, give its sub-agent a further brief, end it - which
 * cannot be undone, and so asks once more in its place.
 */
export const TaskView: React.FC<{task: Task; state?: TaskState; actions: boolean}> = ({task, state = task.state, actions}) => {
  const chat = useContext(ChatChannelContext);
  const {onPassOn, onBriefAgain, onEndSubAgent} = useShownChannel();
  // Whether ending it waits for a second click.
  const [ending, setEnding] = useState(false);
  const offers = actions && chat ? offersOf(task, chat.me, chat.commands) : null;
  const button = "rounded-sm px-1.5 py-0.5 border border-gray-300 dark:border-gray-600 hover:bg-gray-200 dark:hover:bg-gray-800";
  const answer = task.result?.content;
  return (
    <div className="text-[11px] space-y-1 min-w-0">
      {task.brief && (
        <div className="whitespace-pre-wrap wrap-break-word line-clamp-4 border-l-2 border-gray-300 dark:border-gray-600 pl-2 opacity-80" title={task.brief}>
          {task.brief}
        </div>
      )}
      <div className="flex flex-wrap items-center gap-1.5">
        <span className="font-semibold">{stateText(state)}</span>
        {offers?.passOn && onPassOn && answer && (
          <button type="button" className={button} onClick={() => onPassOn(answer)} title="Put the answer into the field to write in, as your own message">
            Pass on
          </button>
        )}
        {offers?.briefAgain && onBriefAgain && (
          <button type="button" className={button} onClick={() => onBriefAgain(task)} title={`Give ${task.name} a further brief`}>
            Further brief
          </button>
        )}
        {offers?.end && onEndSubAgent && (
          <button
            type="button"
            className={cn(button, ending && "font-semibold")}
            onClick={() => ending ? onEndSubAgent(task) : setEnding(true)}
            onBlur={() => setEnding(false)}
            title={`End ${task.name} and close its thread`}
            aria-label={ending ? `End ${task.name}? Click again` : `End ${task.name}`}
          >
            {ending ? 'End? Click again' : 'End'}
          </button>
        )}
      </div>
    </div>
  );
};
