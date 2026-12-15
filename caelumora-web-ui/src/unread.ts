// What is new to the user in the channels they read (issue 404), and what waits for them there
// (issue 594), told beside the channels and as notifications of the browser.
//
// The server counts it as a channel is listed or opened (`unread`), over what
// the user may read: the messages others said that one hears, after the last
// one the user read. The session list counts on from there with every such
// message the global stream announces (`said`) that the view of the line shows
// the user (`isSaidInLine`, issue 557), and the chat view marks a
// channel read as it shows its newest message of someone else. The mark only
// moves forward on the server; what another tab or device read is seen here
// on the next listing.
//
// What waits for the user in a channel - approvals, questions put to them - is the server's to
// count (issue 594): the list fetches the session again as the global stream tells that it changed
// for them (`waiting_changed`), and notifies where more waits than before.

import {api} from './api';
import {addresses, isOwn, isOwnersAlone, mergeToolResults, withoutQuietCalls} from './messages';
import type {ActorId, Message, Unread} from './types';

/** More new messages than this are shown as such. */
const MOST_SHOWN = 99;

/** How `count` new messages are shown: up to 99, more as such. */
export function unreadLabel(count: number): string {
  return count > MOST_SHOWN ? `${MOST_SHOWN}+` : String(count);
}

/** Whether `message` was said by someone other than `me`. */
export function isOthers(message: Message, me: ActorId): boolean {
  return message.sender_id !== undefined && !isOwn(message, me);
}

/**
 * The id of the message a conversation - the line, or a thread - is marked read up to among
 * `messages`, as the server sent them (issues 404, 595): the newest message of someone else the
 * chat shows - not one of quiet calls alone (`withoutQuietCalls`). Never one of `me`'s own, which
 * is shown before the channel takes it in; nor a notice of the UI's, which is in no history; nor
 * one of nothing but what the agent's owner sees (`isOwnersAlone`), which the server reads no mark
 * by (issues 630, 651), told before the chat leaves anything out of it (issue 631) - or the
 * newest message whose results it shows with its calls (issue 652). `null` if there is none.
 */
export function readUpTo(messages: Message[], me: ActorId): string | null {
  const ownersAlone = new Set(messages.filter(m => isOwnersAlone(m, me)).map(m => m.id));
  const shown = withoutQuietCalls(mergeToolResults(messages));
  const read = shown.findLast(m =>
    m.id && (m.role === 'User' || m.role === 'Assistant') && isOthers(m, me)
    && !m.givenUp && !m.commandOutput && !m.activity && !m.chainCutOff && !m.nudged
    && !ownersAlone.has(m.id)
  );
  if (!read?.id) return null;
  // The newest of the messages it holds: an agent's results, which its tool message carries apart
  // from the call they are shown with (`mergeToolResults`), are read with it - a heard one the
  // server counts as new (issue 652).
  const at = new Map(messages.map((m, index) => [m.id, index]));
  const held = (read.tool_results ?? []).flatMap(r => r.message_id && !ownersAlone.has(r.message_id) ? [r.message_id] : []);
  return held.reduce((newest, id) => (at.get(id) ?? -1) > (at.get(newest) ?? -1) ? id : newest, read.id);
}

/**
 * `unread` with `message` of someone else counted: one more, and addressed if it addresses `me`.
 */
export function countedIn(unread: Unread | undefined, message: Message, me: ActorId): Unread {
  return {
    messages: Math.min((unread?.messages ?? 0) + 1, MOST_SHOWN + 1),
    addressed: (unread?.addressed ?? false) || addresses(message, me),
    read_up_to: unread?.read_up_to,
  };
}

type ReadListener = (channelId: string, messageId: string) => void;
const readListeners = new Set<ReadListener>();

/**
 * Calls `listener` whenever a channel was marked read here, until the returned function is called.
 */
export function onChannelRead(listener: ReadListener): () => void {
  readListeners.add(listener);
  return () => {
    readListeners.delete(listener);
  };
}

/** Marks `channelId` read up to `messageId`, then tells whoever counts what is new in it. */
export async function markRead(sessionId: string, channelId: string, messageId: string): Promise<void> {
  await api.markRead(sessionId, channelId, messageId);
  readListeners.forEach(listener => listener(channelId, messageId));
}

/** Whether the browser can show notifications and the user has not decided yet whether it may. */
export function mayAskForNotifications(): boolean {
  return typeof Notification !== 'undefined' && Notification.permission === 'default';
}

/** Asks the user whether the browser may show notifications - only on something they did. */
export async function askForNotifications(): Promise<void> {
  if (mayAskForNotifications()) await Notification.requestPermission();
}

/** How much of a message a notification shows. */
const EXCERPT = 200;

/**
 * Shows `message`, which addresses the user, as a notification of the browser,
 * if they allowed it; `onOpen` when it is clicked.
 */
export function notifyAddressed(message: Message, channelName: string, onOpen: () => void): void {
  const content = message.content ?? '';
  const body = content.length > EXCERPT ? `${content.slice(0, EXCERPT)}…` : content;
  notify(`${message.sender_name || 'Someone'} in ${channelName}`, body, message.id, onOpen);
}

/**
 * How `waiting` inquiries are told: `2 waiting for you`; empty where nothing waits (issues 594,
 * 648).
 */
export function waitingLabel(waiting: number | undefined): string {
  return waiting ? `${waiting} waiting for you` : '';
}

/**
 * Whether more waits in `after` than in `before`: an inquiry put since (issue 594).
 */
export function waitsMore(before: number | undefined, after: number | undefined): boolean {
  return (after ?? 0) > (before ?? 0);
}

/**
 * Shows that `waiting` waits for the user in channel `channelId`, called `channelName` (issue 594),
 * as a notification of the browser, if they allowed it - in place of one shown of the channel
 * before; `onOpen` when it is clicked.
 */
export function notifyWaiting(waiting: number, channelId: string, channelName: string, onOpen: () => void): void {
  notify(`Waiting for you in ${channelName}`, waitingLabel(waiting), `waiting:${channelId}`, onOpen);
}

/**
 * Shows a notification of the browser, if the user allowed it: `title` and `body`, replacing one
 * shown with `tag`; `onOpen` when it is clicked.
 */
function notify(title: string, body: string, tag: string | undefined, onOpen: () => void): void {
  if (typeof Notification === 'undefined' || Notification.permission !== 'granted') return;
  const notification = new Notification(title, {body, tag});
  notification.onclick = () => {
    window.focus();
    onOpen();
    notification.close();
  };
}
