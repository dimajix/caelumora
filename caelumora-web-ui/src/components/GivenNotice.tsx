// The notice heading what a thread's delegate gave to read (issues 557, 690): a brief given in its
// sub-agent's thread, or what it gave back where the thread was opened - headed by the task it
// tells of, where its call is shown.

import React from 'react';
import {Bot, ScrollText} from 'lucide-react';
import type {Message} from '../types';
import {useShownChannel} from '../shownChannel';
import {taskTold} from '../tasks';
import {Notice} from './Notice';
import {TaskView} from './TaskView';

/**
 * The notice `message` that heads what a thread's delegate gave to read (`Message.given`): a brief
 * given; what is given back of a brief whose call is shown, headed by its task (`taskTold`) - its
 * last with where it stands and what its giver may do with it, an earlier one with where it stood
 * then -; else that it came back from a thread.
 */
export const GivenNotice: React.FC<{message: Message}> = ({message}) => {
  const {tasks} = useShownChannel();
  if (message.given?.kind === 'brief') {
    return <Notice message={message} icon={ScrollText} heading={<span>Given as a brief</span>} />;
  }
  const told = tasks ? taskTold(tasks, message.given) : null;
  if (!told) return <Notice message={message} icon={Bot} heading={<span>Given back to read from a thread</span>} />;
  return (
    <Notice message={message} icon={Bot} heading={<span>What {told.task.name} gave back</span>}>
      <TaskView task={told.task} state={told.state} actions={told.current} />
    </Notice>
  );
};
