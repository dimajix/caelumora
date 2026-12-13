// One message as the chat shows it - reasoning, content, tool calls with their status and result -
// shared by the chat and the context and history panels (issue 41), with the parts of it the chat
// draws apart: its reasoning and its footer.

import React, {useState} from 'react';
import {Brain, Check, ChevronDown, ChevronRight, Copy, EyeOff, Info} from 'lucide-react';
import type {ActorId, ChannelParticipant, Message, ToolCall} from '../types';
import {cn} from '../classNames';
import {MarkdownMessage} from './MarkdownMessage';
import {mentionedHandles} from '../mention';
import {formatTimestamp, isOwn, usageGroups} from '../messages';
import {HoverCard} from './HoverCard';
import {UsageStats} from './UsageStats';
import {ToolCallView} from './ToolCallView';
import {AttachmentList} from './AttachmentList';
import {useShownChannel} from '../shownChannel';
import {sameActor} from '../actor';
import {Timestamp} from './Timestamp';

/**
 * An "(i)" that reveals a message's usage statistics - on hover, on keyboard
 * focus, and on tap, where there is no hover (issues 43, 219). Nothing for
 * messages without statistics.
 */
const UsageInfo: React.FC<{message: Message}> = ({message}) => {
  const groups = usageGroups(message);
  if (groups.length === 0) return null;
  return (
    <HoverCard content={<UsageStats groups={groups} />} focusable={false}>
      <button
        type="button"
        aria-label="Usage statistics"
        className="p-0.5 opacity-60 hover:opacity-100 focus:opacity-100 align-middle"
      >
        <Info size={13} />
      </button>
    </HoverCard>
  );
};

/**
 * A message's reasoning (issue 216), folded under a "Thought" toggle that the user opens - it is
 * often longer than the answer. `thinking` while it is still streaming in and nothing of the answer
 * has followed; `ownerOnly` if it is the agent's owner's, which only whoever may read the agent's
 * context is given (issue 630) - while it streams and once complete alike.
 */
export const Reasoning: React.FC<{text: string; thinking?: boolean; ownerOnly?: boolean}> = ({text, thinking, ownerOnly}) => {
  const [open, setOpen] = useState(false);
  return (
    <div className="mb-2">
      <button
        type="button"
        onClick={() => setOpen(o => !o)}
        aria-expanded={open}
        className="flex items-center gap-1 text-xs opacity-60 hover:opacity-100 focus:opacity-100"
      >
        {open ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
        <Brain size={13} />
        {thinking ? (
          <span className="inline-flex items-center gap-1.5">
            Thinking
            <span className="w-1.5 h-1.5 bg-green-500 rounded-full animate-working" />
          </span>
        ) : 'Thought'}
        {ownerOnly && (
          <span className="flex items-center gap-1 text-[11px] ml-1" title="Who sees this reasoning">
            <EyeOff size={11} />
            owner only
          </span>
        )}
      </button>
      {open && (
        <div className="mt-1 pl-3 border-l-2 border-gray-200 dark:border-gray-600 text-sm opacity-75">
          <MarkdownMessage content={text} />
        </div>
      )}
    </div>
  );
};

/** Copies the message's text - as stored, Markdown included - and confirms it briefly. */
const CopyButton: React.FC<{text: string}> = ({text}) => {
  const [copied, setCopied] = useState(false);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch (error) {
      console.error('Copying to the clipboard failed', error);
    }
  };
  return (
    <button
      type="button"
      onClick={copy}
      className="p-0.5 opacity-60 hover:opacity-100 focus:opacity-100"
      title={copied ? 'Copied' : 'Copy to clipboard'}
      aria-label="Copy to clipboard"
    >
      {copied ? <Check size={13} /> : <Copy size={13} />}
    </button>
  );
};

/**
 * The bottom row of a message: when it was written and the icons about it -
 * usage statistics, copying, and whatever `actions` the caller adds. Dimmed
 * per item, not as a whole: opacity on the row would make the usage tooltip
 * in it translucent too.
 */
export const MessageFooter: React.FC<{message: Message; actions?: React.ReactNode}> = ({message, actions}) => (
  <div className="mt-2 flex items-center gap-2 text-[11px]">
    <Timestamp timestamp={message.timestamp} className="opacity-60" />
    {message.modified && (
      <span className="opacity-60" title={`Edited ${formatTimestamp(message.modified)?.full ?? ''}`}>edited</span>
    )}
    <UsageInfo message={message} />
    {message.content && <CopyButton text={message.content} />}
    {actions}
  </div>
);

interface MessageViewProps {
  message: Message;
  /** Who views it: their own messages stand on the right, in a colour of their own (issue 407). */
  me: ActorId;
  /** The channel's participants, for highlighting `@`-mentions. */
  participants: ChannelParticipant[];
  /** Labels shown next to the sender, e.g. "internal". */
  badges?: string[];
  /** Further icons for the footer, e.g. showing the message's context. */
  actions?: React.ReactNode;
  className?: string;
  /** Interrupts one of its calls alone while it runs (issue 276); offered where given. */
  onInterruptCall?: (call: ToolCall) => void;
  /**
   * Where it stands among the messages of its turn shown together (issue
   * 415): not `first`, it is not headed with its sender's name; not `last`,
   * it has no corner pointing at its sender. Shown alone where not given.
   */
  inTurn?: {first: boolean; last: boolean};
}

/**
 * The name of the person on whose word `call` was made (issue 645), as they take part in the
 * channel - none for the model's own call, and for one who no longer takes part.
 */
function invokerName(call: ToolCall, participants: ChannelParticipant[]): string | undefined {
  const invoker = call.invoker;
  if (typeof invoker !== 'object') return undefined;
  return participants.find(p => sameActor(p.id, {User: invoker.person}))?.name;
}

export const MessageView: React.FC<MessageViewProps> = ({message: msg, me, participants, badges, actions, className, onInterruptCall, inTurn}) => {
  const {attachments} = useShownChannel();
  const own = isOwn(msg, me);
  const named = inTurn?.first ?? true;
  const last = inTurn?.last ?? true;
  return (
    <div
      className={cn(
        "max-w-[80%] p-3 rounded-lg shadow-xs",
        own
          ? cn("ml-auto bg-blue-600 text-white", last && "rounded-br-none")
          : cn("bg-white dark:bg-gray-700 text-gray-900 dark:text-gray-100 border border-gray-200 dark:border-gray-600", last && "rounded-bl-none"),
        className
      )}
    >
      {(named || (badges && badges.length > 0)) && (
        <div className="text-xs font-semibold mb-1 uppercase tracking-wider flex items-center gap-2">
          {named && <span className="opacity-70">{msg.sender_name || msg.role}</span>}
          {badges?.map(badge => (
            <span key={badge} className="opacity-70 normal-case font-normal px-1.5 rounded-sm border border-current">{badge}</span>
          ))}
        </div>
      )}

      {msg.reasoning && <Reasoning text={msg.reasoning} ownerOnly={msg.reasoning_visibility === 'owner'} />}

      {msg.content && (
        <MarkdownMessage
          content={msg.content}
          invert={own}
          hardBreaks={msg.role === 'User'}
          mentions={mentionedHandles(msg, participants)}
        />
      )}

      <AttachmentList items={msg.attachments ?? []} messageId={msg.id} attachments={attachments} classification={msg.classification} />

      {msg.tool_calls && msg.tool_calls.length > 0 && (
        <div className="mt-2 space-y-2">
          {msg.tool_calls.map((call, cidx) => (
            <ToolCallView key={cidx} call={call} result={msg.tool_results?.find(r => r.id === call.id)} messageId={msg.id} turnId={msg.turn_id} abandoned={msg.abandoned}
              onWordOf={invokerName(call, participants)}
              onInterrupt={onInterruptCall && call.id ? () => onInterruptCall(call) : undefined} />
          ))}
        </div>
      )}

      <MessageFooter message={msg} actions={actions} />
    </div>
  );
};
