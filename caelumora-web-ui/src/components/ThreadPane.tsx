// The pane of a thread beside the line (issue 595): what it is - whose sub-agent's, who takes part
// in it -, and its conversation, read and followed as the line is, written in where its circle is
// open.

import React from 'react';
import {MessagesSquare, X} from 'lucide-react';
import type {ChannelThread} from '../types';
import type {Classification} from '../confidentiality';
import type {UserInput} from '../command';
import type {Conversation} from '../conversation';
import {cannotWriteIn} from '../channel';
import {useChatChannel} from '../chatChannel';
import {describeThread} from '../threads';
import {ConversationView, type NewSince} from './ConversationView';

interface ThreadPaneProps {
  thread: ChannelThread;
  conversation: Conversation;
  /** Reads the page of its history before those shown. */
  onLoadEarlier: () => Promise<void>;
  /** Sends `input` into it, as `ConversationView` does. */
  onSend: (input: UserInput, attached: string[], release: Classification | null) => Promise<void>;
  /** Stops what is generated in it alone (issue 595). */
  onStop: () => void;
  /** Where its new messages began as it was opened (issue 595). */
  newSince?: NewSince;
  /** Marks it read up to a message (issue 595). */
  onRead: (message: string) => Promise<void>;
  /** Closes the pane: the channel's panel shows again. */
  onClose: () => void;
  /** What waits for the user in it: the approvals and questions of its calls. */
  children?: React.ReactNode;
}

/** The thread `thread` as its pane shows it, its conversation `conversation`. */
export const ThreadPane: React.FC<ThreadPaneProps> = ({thread, conversation, onLoadEarlier, onSend, onStop, newSince, onRead, onClose, children}) => {
  const {participants, takesPart, channel} = useChatChannel();
  const {title, takingPart} = describeThread(thread, participants);
  // A closed circle is a sub-agent's: nobody outside says anything in it (issue 602).
  const cannotWrite = cannotWriteIn(channel, takesPart)
    ?? (thread.opening.circle === 'closed'
      ? 'Only those it was opened with speak in this thread: whoever started its sub-agent gives it a further brief, or ends it, where they started it.'
      : undefined);
  return (
    <div className="flex-1 flex flex-col min-h-0 min-w-0">
      <div className="flex items-center gap-2 px-4 py-2 border-b border-gray-200 dark:border-gray-700 bg-white dark:bg-gray-900">
        <MessagesSquare size={16} className="text-gray-500 dark:text-gray-400" />
        <div className="flex-1 min-w-0">
          <h3 className="text-sm font-semibold truncate">{title}</h3>
          {takingPart.length > 0 && (
            <p className="text-xs text-gray-500 dark:text-gray-400 truncate">{takingPart.map(m => m.name).join(', ')}</p>
          )}
        </div>
        <button
          type="button"
          onClick={onClose}
          className="p-1 rounded-sm text-gray-400 hover:text-gray-700 dark:hover:text-gray-200"
          title="Close the thread"
          aria-label="Close the thread"
        >
          <X size={16} />
        </button>
      </div>
      <ConversationView
        key={`${channel?.id}:${thread.id}`}
        conversation={conversation}
        onLoadEarlier={onLoadEarlier}
        draftKey={`${channel?.id}:${thread.id}`}
        onSend={onSend}
        onStop={onStop}
        newSince={newSince}
        onRead={onRead}
        cannotWrite={cannotWrite}
      >
        {children}
      </ConversationView>
    </div>
  );
};
