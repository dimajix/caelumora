import type {
  AccessEntry,
  ActorId,
  AddParticipantRequest,
  Candidate,
  ChannelThread,
  Grant,
  CreateSkillRequest,
  SkillResponse,
  CreateGroupRequest,
  GroupResponse,
  CreateProjectRequest,
  ProjectResponse,
  Description,
  AgentToolsResponse,
  AgentResponse,
  CreateAgentRequest,
  PersonalityResponse,
  ApprovalRule,
  ChannelParticipant,
  TokenUsage,
  ChannelResponse,
  CommandDescription,
  HistoryPage,
  HistoryMessage,
  CommandReply,
  MessageContextResponse,
  CreateChannelRequest,
  CreateSessionRequest,
  CreateWorkspaceRequest,
  Deleted,
  FileEntry,
  StorageResponse,
  WorkspaceResponse,
  Message,
  PrivateNotes,
  PublishedNotes,
  SessionResponse,
  SessionSnapshot,
  SessionTemplate,
  ArtifactResponse,
  Compartment,
  ContentRef,
  ProfileRequest,
  ProfileResponse,
  QuestionResponse,
  UserResponse
} from '../types';
import type {Classification} from '../confidentiality';
import type {PrivacyPolicy} from '../privacy';

import {ensureOk} from '../errors';

const API_BASE = '/api';

/**
 * The query of a page of a history (issue 218): the one before `before`, or the last - of the
 * messages carrying attachments alone with `attachments` (issue 509), of the thread `thread`
 * (issue 595).
 */
function pageQuery(before?: number | null, attachments = false, thread?: string): string {
  const query = new URLSearchParams();
  if (before != null) query.set('before', String(before));
  if (attachments) query.set('attachments', 'true');
  if (thread) query.set('thread', thread);
  const asked = query.toString();
  return asked ? `?${asked}` : '';
}

/** A path inside a workspace, each part encoded, `/` kept between them. */
function filePath(path: string): string {
  return path.split('/').filter(part => part !== '').map(encodeURIComponent).join('/');
}

/**
 * The files of a workspace (issue 253), reached by the workspace itself, as
 * its access list lets the user (issue 23). Every path is one inside the
 * workspace, `/` between its parts.
 */
export interface WorkspaceFiles {
  /** The entries of the directory `path`; `''` is the workspace itself. */
  list(path: string): Promise<FileEntry[]>;
  /** Where the file is downloaded - a plain link; the cookie goes with it. */
  url(path: string): string;
  /** Uploads `file` as `path`, replacing what was there. */
  upload(path: string, file: Blob): Promise<void>;
  /** Removes a file, or a directory if it is empty. */
  remove(path: string): Promise<void>;
}

/**
 * The attachments of a channel's messages (issue 282): a file uploaded for a message the user is
 * about to write, an attachment downloaded through the message that carries it, and the messages
 * carrying them listed (issue 509).
 */
export interface ChannelAttachments {
  /**
   * Uploads `file` for a message being written or modified, classified `classification` - the
   * channel's if absent.
   */
  upload(file: File, classification?: Classification): Promise<ContentRef>;
  /**
   * Where attachment `attachment` of message `message` is downloaded - a plain link; the cookie
   * goes with it.
   */
  url(message: string, attachment: string): string;
  /**
   * A page of the channel's messages carrying attachments (issue 509), as far as the user's view of
   * its history reaches: the last ones, or those before `before`, the `earlier` of the page after
   * it. What a tool's result gave its model is no attachment and not among them.
   */
  list(before?: number | null): Promise<HistoryPage<Message>>;
}

/**
 * The artifacts of a channel (issue 271): those published there that the user may read, and where
 * their versions are downloaded - by the artifact (issue 23).
 */
export interface ChannelArtifacts {
  list(): Promise<ArtifactResponse[]>;
  /**
   * Where version `version` of artifact `artifact` is downloaded - a plain link; the cookie goes
   * with it.
   */
  url(artifact: string, version: number): string;
}

/** The files under `base`, an API path ending before `/files`. */
function filesAt(base: string): WorkspaceFiles {
  return {
    async list(path) {
      const res = await request(`${base}/files?path=${encodeURIComponent(path)}`);
      await ensureOk(res, 'Failed to list the files');
      return res.json();
    },
    url(path) {
      return `${API_BASE}${base}/files/${filePath(path)}`;
    },
    async upload(path, file) {
      const res = await request(`${base}/files/${filePath(path)}`, {method: 'PUT', body: file});
      await ensureOk(res, `Failed to upload ${path}`);
    },
    async remove(path) {
      const res = await request(`${base}/files/${filePath(path)}`, {method: 'DELETE'});
      await ensureOk(res, `Failed to delete ${path}`);
    },
  };
}

let onUnauthorized: (() => void) | null = null;

/**
 * `fetch` for API calls. The session lives in an `HttpOnly` cookie the
 * browser sends by itself; a `401` means it has expired or was never there,
 * and is reported to the handler set with `api.setUnauthorizedHandler`.
 */
async function request(path: string, init?: RequestInit): Promise<Response> {
  const res = await fetch(`${API_BASE}${path}`, {credentials: 'same-origin', ...init});
  if (res.status === 401) onUnauthorized?.();
  return res;
}

export const api = {
  /** Called whenever the server answers `401`, e.g. to show the login page. */
  setUnauthorizedHandler(handler: (() => void) | null) {
    onUnauthorized = handler;
  },

  /** Logs in and starts a session; throws on wrong credentials. */
  async login(username: string, password: string): Promise<UserResponse> {
    const res = await fetch(`${API_BASE}/auth/login`, {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ username, password }),
    });
    await ensureOk(res, 'Login is currently not possible');
    return res.json();
  },

  /** Renews the session; the server sets fresh cookies when one is due. */
  async refresh(): Promise<void> {
    const res = await request('/auth/refresh', {method: 'POST'});
    await ensureOk(res, 'Failed to renew the session');
  },

  async logout(): Promise<void> {
    await fetch(`${API_BASE}/auth/logout`, {method: 'POST', credentials: 'same-origin'});
  },

  /** The logged-in user, or null without a valid session. */
  async me(): Promise<UserResponse | null> {
    const res = await request('/auth/me');
    if (res.status === 401) return null;
    await ensureOk(res, 'Failed to fetch current user');
    return res.json();
  },

  /** The logged-in user's profile (issue 176). */
  async getProfile(): Promise<ProfileResponse> {
    const res = await request('/profile');
    await ensureOk(res, 'Failed to fetch the profile');
    return res.json();
  },

  /**
   * Adds a rule to the logged-in user's answers to tool calls given in advance (issue 13); answered
   * with its id.
   */
  async addApprovalRule(rule: ApprovalRule): Promise<ApprovalRule> {
    const res = await request('/profile/approval-rules', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({matcher: rule.matcher, decision: rule.decision, reach: rule.reach, expires_at: rule.expires_at}),
    });
    await ensureOk(res, 'Failed to add the rule');
    return res.json();
  },

  /** Takes one of the logged-in user's rules back (issue 13). */
  async removeApprovalRule(id: string): Promise<void> {
    const res = await request(`/profile/approval-rules/${id}`, {method: 'DELETE'});
    await ensureOk(res, 'Failed to remove the rule');
  },

  /** Sets the logged-in user's profile: their introduction and the language they prefer. */
  async updateProfile(profile: ProfileRequest): Promise<ProfileResponse> {
    const res = await request('/profile', {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(profile),
    });
    await ensureOk(res, 'Failed to save the profile');
    return res.json();
  },

  async getSessions(): Promise<SessionResponse[]> {
    const res = await request(`/sessions`);
    await ensureOk(res, 'Failed to fetch sessions');
    return res.json();
  },

  async getTemplates(): Promise<SessionTemplate[]> {
    const res = await request(`/templates`);
    await ensureOk(res, 'Failed to fetch templates');
    return res.json();
  },

  async getCompartments(): Promise<Compartment[]> {
    const res = await request(`/compartments`);
    await ensureOk(res, 'Failed to fetch compartments');
    return res.json();
  },

  /**
   * A session as `payload` asks for it: from its template, held in the language and time zone and
   * with the workspace it names in place of the template's (issues 266, 424, 425).
   */
  async createSession(payload: CreateSessionRequest): Promise<SessionResponse> {
    const res = await request(`/sessions`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
    });
    await ensureOk(res, 'Failed to create session');
    return res.json();
  },

  async createChannel(sessionId: string, channel: CreateChannelRequest): Promise<ChannelResponse> {
    const res = await request(`/sessions/${sessionId}/channels`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(channel),
    });
    await ensureOk(res, 'Failed to create the channel');
    return res.json();
  },

  async addParticipant(sessionId: string, channelId: string, participant: AddParticipantRequest): Promise<ChannelResponse> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/participants`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(participant),
    });
    await ensureOk(res, 'Failed to add the participant');
    return res.json();
  },

  /**
   * Whom the user could take into the session (issue 221): the users and agents whose names begin
   * with `prefix`, with whether they take part already - in `channelId` too - and why they cannot
   * be taken in. Only for whoever may change the session.
   */
  async searchCandidates(sessionId: string, prefix: string, channelId?: string): Promise<Candidate[]> {
    const query = new URLSearchParams({prefix});
    if (channelId) query.set('channel', channelId);
    const res = await request(`/sessions/${sessionId}/candidates?${query}`);
    await ensureOk(res, 'Failed to search whom to add');
    return res.json();
  },

  /** One participant, with who it is (issue 244). */
  async getParticipant(sessionId: string, channelId: string, actor: string): Promise<ChannelParticipant> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/participants/${actor}`);
    await ensureOk(res, 'Failed to fetch the participant');
    return res.json();
  },

  /**
   * What one participant's model calls used (issue 573), without the rest of it; `null` for one
   * that is no agent, or whose calls counted none yet.
   */
  async getParticipantUsage(sessionId: string, channelId: string, actor: string): Promise<TokenUsage | null> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/participants/${actor}/usage`);
    await ensureOk(res, 'Failed to fetch what the participant used');
    return res.json();
  },

  /** Removes `actor` - a user or an agent, as a path names it (`actorPath`) - from the channel. */
  async removeParticipant(sessionId: string, channelId: string, actor: string): Promise<void> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/participants/${actor}`, {
      method: 'DELETE',
    });
    await ensureOk(res, 'Failed to remove the participant');
  },

  /**
   * Takes `actor` - you, or an agent of yours - out of the channel by your own act (issue 562),
   * without the right to change it.
   */
  async leaveChannel(sessionId: string, channelId: string, actor: string): Promise<void> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/participants/${actor}/leave`, {
      method: 'POST',
    });
    await ensureOk(res, 'Failed to leave the channel');
  },

  async deleteChannel(sessionId: string, channelId: string): Promise<void> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}`, {
      method: 'DELETE',
    });
    await ensureOk(res, 'Failed to delete the channel');
  },

  async getChannels(sessionId: string): Promise<ChannelResponse[]> {
    const res = await request(`/sessions/${sessionId}/channels`);
    await ensureOk(res, 'Failed to fetch channels');
    return res.json();
  },

  async getChannel(sessionId: string, channelId: string): Promise<ChannelResponse> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}`);
    await ensureOk(res, 'Failed to fetch channel');
    return res.json();
  },

  /**
   * A page of the channel's history as the user may see it: messages, and how
   * turns ended (issue 258) - the last ones, or those before `before`, the
   * `earlier` of the page after it (issue 218); of the thread `thread` (issue 595), else as the
   * view of the line shows it.
   */
  async getHistory(sessionId: string, channelId: string, before?: number | null, thread?: string): Promise<HistoryPage<Message>> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/history${pageQuery(before, false, thread)}`);
    await ensureOk(res, 'Failed to fetch the history');
    return res.json();
  },

  /**
   * Marks the channel read up to `messageId` (issue 404): the newest message of
   * someone else the user was shown. A message before the one marked changes
   * nothing.
   */
  async markRead(sessionId: string, channelId: string, messageId: string): Promise<void> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/read`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ message_id: messageId }),
    });
    await ensureOk(res, 'Failed to mark the channel read');
  },

  /** Marks the thread `thread` read up to its message `messageId` (issue 595). */
  async markThreadRead(sessionId: string, channelId: string, thread: string, messageId: string): Promise<void> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/threads/${thread}/read`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ message_id: messageId }),
    });
    await ensureOk(res, 'Failed to mark the thread read');
  },

  /** The message `messageId` of the channel as it stands, if the user sees it (issue 218). */
  async getMessage(sessionId: string, channelId: string, messageId: string): Promise<Message> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/messages/${messageId}`);
    await ensureOk(res, 'Failed to fetch the message');
    return res.json();
  },

  /** Reclassifies the channel (issue 133); answers with the channel as it is now. */
  async reclassifyChannel(sessionId: string, channelId: string, classification: Classification): Promise<ChannelResponse> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/classification`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(classification),
    });
    await ensureOk(res, 'Failed to change the classification');
    return res.json();
  },

  /**
   * Has the channel held in `language` - in its session's if `null` (issues 56, 425); answers with
   * the channel as it is now.
   */
  /**
   * Sets what the channel restricts of the tool calls made in it (issue 13): rules that ask or
   * deny, replacing those it had.
   */
  async setChannelApprovalRules(sessionId: string, channelId: string, rules: ApprovalRule[]): Promise<ChannelResponse> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/approval-rules`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(rules),
    });
    await ensureOk(res, 'Failed to change the approval rules');
    return res.json();
  },

  /** Says what the channel is for (issue 245): `null` or blank removes one. */
  async setChannelDescription(sessionId: string, channelId: string, description: Description): Promise<ChannelResponse> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/description`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(description),
    });
    await ensureOk(res, 'Failed to change the description');
    return res.json();
  },

  async setChannelLanguage(sessionId: string, channelId: string, language: string | null): Promise<ChannelResponse> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/language`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(language),
    });
    await ensureOk(res, 'Failed to change the language');
    return res.json();
  },

  /**
   * Reclassifies message `messageId` of the channel (issues 133, 239) - one's
   * own, or any in a channel one owns, as a participant; the stream shows it
   * as `MessageReclassified`.
   */
  async reclassifyMessage(sessionId: string, channelId: string, messageId: string, classification: Classification): Promise<void> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/messages/${messageId}/classification`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(classification),
    });
    await ensureOk(res, 'Failed to change the classification');
  },

  /**
   * Writes a message of `content` - none if blank - carrying the attachments `attachments` uploaded
   * for it (issue 282), classified `classification` - the channel's if absent (issue 133) -, in
   * the thread `thread`, the line if absent (issue 602).
   */
  async sendMessage(sessionId: string, channelId: string, content: string, attachments: string[], classification?: Classification, thread?: string): Promise<void> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/messages`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ content: content.trim() ? content : null, attachments, classification, thread }),
    });
    await ensureOk(res, 'Failed to send message');
  },

  /**
   * Modifies the user's own message `messageId` to read `content` - none if blank - and to carry
   * `attachments` (issues 234, 282): those of it that are to stay, and new ones uploaded for it.
   * Classified as it is; the stream shows it as `MessageModified`.
   */
  async modifyMessage(sessionId: string, channelId: string, messageId: string, content: string, attachments: string[]): Promise<void> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/messages/${messageId}`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ content: content.trim() ? content : null, attachments }),
    });
    await ensureOk(res, 'Failed to edit the message');
  },

  /**
   * Takes the user's own message `messageId` back (issue 234); the stream shows it as
   * `MessageRevoked`.
   */
  async revokeMessage(sessionId: string, channelId: string, messageId: string): Promise<void> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/messages/${messageId}`, { method: 'DELETE' });
    await ensureOk(res, 'Failed to take the message back');
  },

  /**
   * Asks the agent that said `messageId` to answer again instead of it
   * (issue 234); it answers on the stream with `RetryAccepted` or `RetryRefused`.
   */
  async retryMessage(sessionId: string, channelId: string, messageId: string): Promise<void> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/messages/${messageId}/retry`, { method: 'POST' });
    await ensureOk(res, 'Failed to ask for another answer');
  },

  /**
   * Asks agent `actor` to answer again instead of its answer under way, the turn `turnId`
   * (issue 235).
   */
  async retryAnswer(sessionId: string, channelId: string, actor: string, turnId: string): Promise<void> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/participants/${actor}/retry`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ turn_id: turnId }),
    });
    await ensureOk(res, 'Failed to ask for another answer');
  },

  /** What `actor` - as a path names it (`actorPath`) - saw as it produced message `messageId`. */
  async getMessageContext(sessionId: string, channelId: string, actor: string, messageId: string): Promise<MessageContextResponse> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/actors/${actor}/messages/${messageId}/context`);
    await ensureOk(res, 'Failed to fetch the context');
    return res.json();
  },

  /**
   * A page of all that was offered to `actor` in the channel and what it said itself
   * (issues 207, 218), as `getHistory`.
   */
  async getAgentHistory(sessionId: string, channelId: string, actor: string, before?: number | null): Promise<HistoryPage<HistoryMessage>> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/actors/${actor}/history${pageQuery(before)}`);
    await ensureOk(res, 'Failed to fetch the history');
    return res.json();
  },

  /** The tools `actor` has now in the channel, in their tool sets (issue 194). */
  async getAgentTools(sessionId: string, channelId: string, actor: string): Promise<AgentToolsResponse> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/actors/${actor}/tools`);
    await ensureOk(res, 'Failed to fetch the tools');
    return res.json();
  },

  /**
   * The private notes agent `agent` - as its path names it (`actorPath`) - wrote in the channels
   * of the session the user may read, by channel name (issue 233).
   */
  async getPrivateNotes(sessionId: string, agent: string): Promise<PrivateNotes[]> {
    const res = await request(`/sessions/${sessionId}/actors/${agent}/private_notes`);
    await ensureOk(res, 'Failed to fetch the private notes');
    return res.json();
  },

  /** The commands the current user may use in the channel. */
  /** The notes every agent of a channel published (issue 17). */
  async getNotes(sessionId: string, channelId: string): Promise<PublishedNotes[]> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/notes`);
    await ensureOk(res, 'Failed to fetch notes');
    return res.json();
  },

  async getCommands(sessionId: string, channelId: string): Promise<CommandDescription[]> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/commands`);
    await ensureOk(res, 'Failed to fetch commands');
    return res.json();
  },

  /**
   * Runs a command in the thread `thread`, the line if absent (issue 602); an answer for the whole
   * channel arrives on the event stream.
   */
  async executeCommand(sessionId: string, channelId: string, line: string, thread?: string): Promise<CommandReply> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/commands`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ line, thread }),
    });
    await ensureOk(res, 'Failed to run the command');
    return res.json();
  },

  /** Ends the turn of one participant of the channel; the others go on (issue 235). */
  async cancelParticipant(sessionId: string, channelId: string, actor: string): Promise<void> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/participants/${actor}/cancel`, {
      method: 'POST',
    });
    await ensureOk(res, 'Failed to stop the answer');
  },

  /**
   * Ends the process `processId` of the workspace's shell, started in the channel, with what it
   * started (issue 294).
   */
  async killProcess(sessionId: string, channelId: string, processId: string): Promise<void> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/processes/${encodeURIComponent(processId)}/kill`, {method: 'POST'});
    await ensureOk(res, 'Failed to end the process');
  },

  /**
   * Interrupts the tool call `callId` of agent `actor` in its turn `turnId` alone; the turn
   * goes on (issue 276).
   */
  async interruptToolCall(sessionId: string, channelId: string, actor: string, turnId: string, callId: string): Promise<void> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/participants/${actor}/tool-calls/${encodeURIComponent(callId)}/cancel`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ turn_id: turnId }),
    });
    await ensureOk(res, 'Failed to interrupt the tool call');
  },

  async cancelChannel(sessionId: string, channelId: string): Promise<void> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/cancel`, {
      method: 'POST',
    });
    await ensureOk(res, 'Failed to cancel channel');
  },

  /**
   * Opens a thread at the message `message` of the line (issue 595), with the user and the agents
   * of theirs `founders` as its founders; the thread as the channel lists it.
   */
  async openThread(sessionId: string, channelId: string, message: string, founders: ActorId[]): Promise<ChannelThread> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/threads`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ message, founders }),
    });
    await ensureOk(res, 'Failed to open the thread');
    return res.json();
  },

  /** Ends the turns under way in the thread `thread` alone and keeps it quiet (issue 595). */
  async cancelThread(sessionId: string, channelId: string, thread: string): Promise<void> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/threads/${thread}/cancel`, {
      method: 'POST',
    });
    await ensureOk(res, 'Failed to stop the thread');
  },

  async deleteSession(sessionId: string): Promise<void> {
    const res = await request(`/sessions/${sessionId}`, {
      method: 'DELETE',
    });
    await ensureOk(res, 'Failed to delete session');
  },

  /**
   * Takes `actor` - you, or an agent of yours, as a path names it (`actorPath`) - out of the
   * session and every channel of it by your own act (issue 590).
   */
  async leaveSession(sessionId: string, actor: string): Promise<void> {
    const res = await request(`/sessions/${sessionId}/participants/${actor}/leave`, {
      method: 'POST',
    });
    await ensureOk(res, 'Failed to leave the session');
  },

  /**
   * Deletes an agent (issues 164, 314): it rests in every channel it takes
   * part in, as a former participant, and is kept, marked, until it is purged.
   */
  async deleteAgent(agentUuid: string): Promise<void> {
    const res = await request(`/agents/${agentUuid}`, {method: 'DELETE'});
    await ensureOk(res, 'Failed to delete the agent');
  },

  /** The agents the user may read (issue 227), on their own. */
  async getAgents(): Promise<AgentResponse[]> {
    const res = await request('/agents');
    await ensureOk(res, 'Failed to fetch the agents');
    return res.json();
  },

  /** The agents the user deleted and may read as such. */
  async getDeletedAgents(): Promise<Deleted[]> {
    const res = await request('/agents?deleted=true');
    await ensureOk(res, 'Failed to fetch the deleted agents');
    return res.json();
  },

  /** One agent, with the channels it takes part in that the user may read. */
  async getAgent(agentUuid: string): Promise<AgentResponse> {
    const res = await request(`/agents/${agentUuid}`);
    await ensureOk(res, 'Failed to fetch the agent');
    return res.json();
  },

  /** Makes an agent of a personality, the user's (issue 227). */
  async createAgent(payload: CreateAgentRequest): Promise<AgentResponse> {
    const res = await request('/agents', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
    });
    await ensureOk(res, 'Failed to create the agent');
    return res.json();
  },

  async renameAgent(agentUuid: string, name: string): Promise<AgentResponse> {
    const res = await request(`/agents/${agentUuid}`, {
      method: 'PATCH',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ name }),
    });
    await ensureOk(res, 'Failed to rename the agent');
    return res.json();
  },

  /** Restores the deleted agent: it takes part again in the channels it rested in. */
  async restoreAgent(agentUuid: string): Promise<AgentResponse> {
    const res = await request(`/agents/${agentUuid}/restore`, {method: 'POST'});
    await ensureOk(res, 'Failed to restore the agent');
    return res.json();
  },

  async purgeAgent(agentUuid: string): Promise<void> {
    const res = await request(`/agents/${agentUuid}/purge`, {method: 'POST'});
    await ensureOk(res, 'Failed to delete the agent for good');
  },

  /** The personalities the user may read - what they may make an agent of -, by name. */
  async getPersonalities(): Promise<PersonalityResponse[]> {
    const res = await request('/personalities');
    await ensureOk(res, 'Failed to fetch the personalities');
    return res.json();
  },

  /** The sessions you deleted and may read as such (issue 164). */
  async getDeletedSessions(): Promise<Deleted[]> {
    const res = await request('/sessions?deleted=true');
    await ensureOk(res, 'Failed to fetch the deleted sessions');
    return res.json();
  },

  /** Restores a deleted session (issue 164); it is not started until it is opened. */
  async restoreSession(sessionId: string): Promise<SessionSnapshot> {
    const res = await request(`/sessions/${sessionId}/restore`, {method: 'POST'});
    await ensureOk(res, 'Failed to restore the session');
    return res.json();
  },

  /** Removes a deleted session for good, with its channels (issue 164). */
  async purgeSession(sessionId: string): Promise<void> {
    const res = await request(`/sessions/${sessionId}/purge`, {method: 'POST'});
    await ensureOk(res, 'Failed to delete the session for good');
  },

  /** The channels deleted from a session that you may read as such (issue 164). */
  async getDeletedChannels(sessionId: string): Promise<Deleted[]> {
    const res = await request(`/sessions/${sessionId}/channels?deleted=true`);
    await ensureOk(res, 'Failed to fetch the deleted channels');
    return res.json();
  },

  /** Restores a deleted channel into its session and starts it again (issue 164). */
  async restoreChannel(sessionId: string, channelId: string): Promise<ChannelResponse> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/restore`, {method: 'POST'});
    await ensureOk(res, 'Failed to restore the channel');
    return res.json();
  },

  async renameSession(sessionId: string, name: string): Promise<SessionResponse> {
    const res = await request(`/sessions/${sessionId}`, {
      method: 'PATCH',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ name }),
    });
    await ensureOk(res, 'Failed to rename session');
    return res.json();
  },

  /** Changes whom the session lets read what was said in it (issue 134); only its owner may. */
  /**
   * Sets what the session restricts of tool calls in any of its channels (issue 13): rules that ask
   * or deny, replacing those it had.
   */
  /**
   * Has the channels of the session that hold no language of their own held in `language` - none in
   * particular if `null` (issue 425); answers with the session as it is now.
   */
  async setSessionLanguage(sessionId: string, language: string | null): Promise<SessionSnapshot> {
    const res = await request(`/sessions/${sessionId}/language`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(language),
    });
    await ensureOk(res, 'Failed to change the language');
    return res.json();
  },

  /**
   * Has the session held in the time zone `timeZone`, an IANA name - UTC if `null` (issue 424);
   * answers with the session as it is now.
   */
  async setSessionTimeZone(sessionId: string, timeZone: string | null): Promise<SessionSnapshot> {
    const res = await request(`/sessions/${sessionId}/time-zone`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(timeZone),
    });
    await ensureOk(res, 'Failed to change the time zone');
    return res.json();
  },

  /** Says what the session is for (issue 245): `null` or blank removes one. */
  async setSessionDescription(sessionId: string, description: Description): Promise<SessionSnapshot> {
    const res = await request(`/sessions/${sessionId}/description`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(description),
    });
    await ensureOk(res, 'Failed to change the description');
    return res.json();
  },

  async setSessionApprovalRules(sessionId: string, rules: ApprovalRule[]): Promise<SessionSnapshot> {
    const res = await request(`/sessions/${sessionId}/approval-rules`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(rules),
    });
    await ensureOk(res, 'Failed to change the approval rules');
    return res.json();
  },

  async setSessionPrivacy(sessionId: string, privacy: PrivacyPolicy): Promise<SessionSnapshot> {
    const res = await request(`/sessions/${sessionId}/privacy`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ privacy }),
    });
    await ensureOk(res, 'Failed to change the privacy');
    return res.json();
  },

  /**
   * The channel's event stream. With `snapshot`, it starts with a `snapshot`
   * event carrying the current state, so that nothing that happens while the
   * stream is being established is missed.
   */
  /** The event stream of a channel, to open with `openEventStream`. */
  channelEventsUrl(sessionId: string, channelId: string): string {
    return `${API_BASE}/sessions/${sessionId}/channels/${channelId}/events`;
  },

  /** The global event stream (sessions and channels), to open with `openEventStream`. */
  globalEventsUrl(): string {
    return `${API_BASE}/events`;
  },

  /** The user's own workspaces (issue 253). */
  async getWorkspaces(): Promise<WorkspaceResponse[]> {
    const res = await request('/workspaces');
    await ensureOk(res, 'Failed to fetch the workspaces');
    return res.json();
  },

  /** The user's workspaces they deleted. */
  async getDeletedWorkspaces(): Promise<Deleted[]> {
    const res = await request('/workspaces?deleted=true');
    await ensureOk(res, 'Failed to fetch the deleted workspaces');
    return res.json();
  },

  /** The storages a workspace can be made in. */
  async getStorages(): Promise<StorageResponse[]> {
    const res = await request('/workspaces/storages');
    await ensureOk(res, 'Failed to fetch the storages');
    return res.json();
  },

  async getWorkspace(workspaceId: string): Promise<WorkspaceResponse> {
    const res = await request(`/workspaces/${workspaceId}`);
    await ensureOk(res, 'Failed to fetch the workspace');
    return res.json();
  },

  async createWorkspace(payload: CreateWorkspaceRequest): Promise<WorkspaceResponse> {
    const res = await request('/workspaces', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
    });
    await ensureOk(res, 'Failed to create the workspace');
    return res.json();
  },

  async renameWorkspace(workspaceId: string, name: string): Promise<WorkspaceResponse> {
    const res = await request(`/workspaces/${workspaceId}`, {
      method: 'PATCH',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ name }),
    });
    await ensureOk(res, 'Failed to rename the workspace');
    return res.json();
  },

  /** Says what the workspace holds; `null` or empty takes it away. */
  async describeWorkspace(workspaceId: string, description: string | null): Promise<WorkspaceResponse> {
    const res = await request(`/workspaces/${workspaceId}/description`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ description }),
    });
    await ensureOk(res, 'Failed to describe the workspace');
    return res.json();
  },

  /** Reclassifies the workspace as a whole: lowering releases every file. */
  async reclassifyWorkspace(workspaceId: string, classification: Classification): Promise<WorkspaceResponse> {
    const res = await request(`/workspaces/${workspaceId}/classification`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(classification),
    });
    await ensureOk(res, 'Failed to reclassify the workspace');
    return res.json();
  },

  /** Deletes the workspace: kept, with its files, until it is purged. */
  async deleteWorkspace(workspaceId: string): Promise<void> {
    const res = await request(`/workspaces/${workspaceId}`, {method: 'DELETE'});
    await ensureOk(res, 'Failed to delete the workspace');
  },

  async restoreWorkspace(workspaceId: string): Promise<WorkspaceResponse> {
    const res = await request(`/workspaces/${workspaceId}/restore`, {method: 'POST'});
    await ensureOk(res, 'Failed to restore the workspace');
    return res.json();
  },

  /** Removes a deleted workspace for good, with its files. */
  async purgeWorkspace(workspaceId: string): Promise<void> {
    const res = await request(`/workspaces/${workspaceId}/purge`, {method: 'POST'});
    await ensureOk(res, 'Failed to delete the workspace for good');
  },

  /** The skills the user may read and is cleared for (issue 22), without their bodies. */
  async getSkills(): Promise<SkillResponse[]> {
    const res = await request('/skills');
    await ensureOk(res, 'Failed to fetch the skills');
    return res.json();
  },

  /** The user's skills they deleted. */
  async getDeletedSkills(): Promise<Deleted[]> {
    const res = await request('/skills?deleted=true');
    await ensureOk(res, 'Failed to fetch the deleted skills');
    return res.json();
  },

  /** One skill, with its body. */
  async getSkill(skillId: string): Promise<SkillResponse> {
    const res = await request(`/skills/${skillId}`);
    await ensureOk(res, 'Failed to fetch the skill');
    return res.json();
  },

  async createSkill(payload: CreateSkillRequest): Promise<SkillResponse> {
    const res = await request('/skills', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
    });
    await ensureOk(res, 'Failed to create the skill');
    return res.json();
  },

  async renameSkill(skillId: string, name: string): Promise<SkillResponse> {
    const res = await request(`/skills/${skillId}`, {
      method: 'PATCH',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ name }),
    });
    await ensureOk(res, 'Failed to rename the skill');
    return res.json();
  },

  /** Says anew what the skill is for, in a line. */
  async describeSkill(skillId: string, description: string): Promise<SkillResponse> {
    const res = await request(`/skills/${skillId}/description`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ description }),
    });
    await ensureOk(res, 'Failed to describe the skill');
    return res.json();
  },

  /** Writes anew what the skill tells agents. */
  async rewriteSkill(skillId: string, body: string): Promise<SkillResponse> {
    const res = await request(`/skills/${skillId}/body`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ body }),
    });
    await ensureOk(res, 'Failed to save the skill');
    return res.json();
  },

  async reclassifySkill(skillId: string, classification: Classification): Promise<SkillResponse> {
    const res = await request(`/skills/${skillId}/classification`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(classification),
    });
    await ensureOk(res, 'Failed to reclassify the skill');
    return res.json();
  },

  /** Deletes the skill: kept until it is purged. */
  async deleteSkill(skillId: string): Promise<void> {
    const res = await request(`/skills/${skillId}`, {method: 'DELETE'});
    await ensureOk(res, 'Failed to delete the skill');
  },

  async restoreSkill(skillId: string): Promise<SkillResponse> {
    const res = await request(`/skills/${skillId}/restore`, {method: 'POST'});
    await ensureOk(res, 'Failed to restore the skill');
    return res.json();
  },

  async purgeSkill(skillId: string): Promise<void> {
    const res = await request(`/skills/${skillId}/purge`, {method: 'POST'});
    await ensureOk(res, 'Failed to delete the skill for good');
  },

  /** The teams the user owns or belongs to (issue 286), with their members. */
  async getGroups(): Promise<GroupResponse[]> {
    const res = await request('/groups');
    await ensureOk(res, 'Failed to fetch the teams');
    return res.json();
  },

  /** The user's teams they deleted. */
  async getDeletedGroups(): Promise<Deleted[]> {
    const res = await request('/groups?deleted=true');
    await ensureOk(res, 'Failed to fetch the deleted teams');
    return res.json();
  },

  /** One group: a team, or the participants of a session or a channel. */
  async getGroup(groupId: string): Promise<GroupResponse> {
    const res = await request(`/groups/${groupId}`);
    await ensureOk(res, 'Failed to fetch the team');
    return res.json();
  },

  /** Makes a team of the user's, with nobody in it yet. */
  async createGroup(payload: CreateGroupRequest): Promise<GroupResponse> {
    const res = await request('/groups', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
    });
    await ensureOk(res, 'Failed to create the team');
    return res.json();
  },

  async renameGroup(groupId: string, name: string): Promise<GroupResponse> {
    const res = await request(`/groups/${groupId}`, {
      method: 'PATCH',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ name }),
    });
    await ensureOk(res, 'Failed to rename the team');
    return res.json();
  },

  /** Makes the users `userIds` the members of the team, replacing who was in it. */
  async setGroupMembers(groupId: string, userIds: string[]): Promise<GroupResponse> {
    const res = await request(`/groups/${groupId}/members`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(userIds),
    });
    await ensureOk(res, 'Failed to change the members of the team');
    return res.json();
  },

  /** Deletes the team: kept until it is purged. */
  async deleteGroup(groupId: string): Promise<void> {
    const res = await request(`/groups/${groupId}`, {method: 'DELETE'});
    await ensureOk(res, 'Failed to delete the team');
  },

  async restoreGroup(groupId: string): Promise<GroupResponse> {
    const res = await request(`/groups/${groupId}/restore`, {method: 'POST'});
    await ensureOk(res, 'Failed to restore the team');
    return res.json();
  },

  async purgeGroup(groupId: string): Promise<void> {
    const res = await request(`/groups/${groupId}/purge`, {method: 'POST'});
    await ensureOk(res, 'Failed to delete the team for good');
  },

  /**
   * The shared projects the user reaches (issue 467): their own, those they work on, those shared
   * with them.
   */
  async getProjects(): Promise<ProjectResponse[]> {
    const res = await request('/projects');
    await ensureOk(res, 'Failed to fetch the projects');
    return res.json();
  },

  /** The shared projects deleted that the user may read as such. */
  async getDeletedProjects(): Promise<Deleted[]> {
    const res = await request('/projects?deleted=true');
    await ensureOk(res, 'Failed to fetch the deleted projects');
    return res.json();
  },

  /** One project the user reads: a shared one, or a session's own. */
  async getProject(projectId: string): Promise<ProjectResponse> {
    const res = await request(`/projects/${projectId}`);
    await ensureOk(res, 'Failed to fetch the project');
    return res.json();
  },

  /** Makes a shared project of the user's, with nobody among its members yet. */
  async createProject(payload: CreateProjectRequest): Promise<ProjectResponse> {
    const res = await request('/projects', {
      method: 'POST',
      headers: {'Content-Type': 'application/json'},
      body: JSON.stringify(payload),
    });
    await ensureOk(res, 'Failed to create the project');
    return res.json();
  },

  async renameProject(projectId: string, name: string): Promise<ProjectResponse> {
    const res = await request(`/projects/${projectId}`, {
      method: 'PATCH',
      headers: {'Content-Type': 'application/json'},
      body: JSON.stringify({name}),
    });
    await ensureOk(res, 'Failed to rename the project');
    return res.json();
  },

  /** Says what the project is for; `null` or empty takes it away. */
  async describeProject(projectId: string, description: string | null): Promise<ProjectResponse> {
    const res = await request(`/projects/${projectId}/description`, {
      method: 'PUT',
      headers: {'Content-Type': 'application/json'},
      body: JSON.stringify({description}),
    });
    await ensureOk(res, 'Failed to describe the project');
    return res.json();
  },

  /** Makes the users `userIds` the members of the project, replacing who was among them. */
  async setProjectMembers(projectId: string, userIds: string[]): Promise<ProjectResponse> {
    const res = await request(`/projects/${projectId}/members`, {
      method: 'PUT',
      headers: {'Content-Type': 'application/json'},
      body: JSON.stringify(userIds),
    });
    await ensureOk(res, 'Failed to change the members of the project');
    return res.json();
  },

  /** Gives the project the access list `access`, replacing the one it had. */
  async setProjectAccess(projectId: string, access: AccessEntry[]): Promise<ProjectResponse> {
    const res = await request(`/projects/${projectId}/access`, {
      method: 'PUT',
      headers: {'Content-Type': 'application/json'},
      body: JSON.stringify(access.map(({kind, id, grant}) => ({kind, id, grant}))),
    });
    await ensureOk(res, 'Failed to share the project');
    return res.json();
  },

  /**
   * Lifts a session's own project into the user's scope or the global one under `name`: kept beyond
   * the session.
   */
  async liftProject(projectId: string, name: string, scope: 'user' | 'global'): Promise<ProjectResponse> {
    const res = await request(`/projects/${projectId}/lift`, {
      method: 'POST',
      headers: {'Content-Type': 'application/json'},
      body: JSON.stringify({name, scope}),
    });
    await ensureOk(res, 'Failed to keep the project');
    return res.json();
  },

  /** Deletes the project with its sessions and what lies in it: kept until it is purged. */
  async deleteProject(projectId: string): Promise<void> {
    const res = await request(`/projects/${projectId}`, {method: 'DELETE'});
    await ensureOk(res, 'Failed to delete the project');
  },

  async restoreProject(projectId: string): Promise<ProjectResponse> {
    const res = await request(`/projects/${projectId}/restore`, {method: 'POST'});
    await ensureOk(res, 'Failed to restore the project');
    return res.json();
  },

  async purgeProject(projectId: string): Promise<void> {
    const res = await request(`/projects/${projectId}/purge`, {method: 'POST'});
    await ensureOk(res, 'Failed to delete the project for good');
  },

  /**
   * The sessions that lie in a project - whose results go to it - that the user reads (issue 467).
   */
  async getProjectSessions(projectId: string): Promise<SessionResponse[]> {
    const res = await request(`/projects/${projectId}/sessions`);
    await ensureOk(res, 'Failed to fetch the sessions of the project');
    return res.json();
  },

  /** The artifacts that lie in a project, as the user reads them (issue 467). */
  async getProjectArtifacts(projectId: string): Promise<ArtifactResponse[]> {
    const res = await request(`/projects/${projectId}/artifacts`);
    await ensureOk(res, 'Failed to fetch the artifacts of the project');
    return res.json();
  },

  /**
   * Puts the session into the shared project `projectId`, or with `null` takes it out into its own
   * (issue 467).
   */
  async setSessionProject(sessionId: string, projectId: string | null): Promise<SessionSnapshot> {
    const res = projectId === null
      ? await request(`/sessions/${sessionId}/project`, {method: 'DELETE'})
      : await request(`/sessions/${sessionId}/project`, {
        method: 'PUT',
        headers: {'Content-Type': 'application/json'},
        body: JSON.stringify({project_id: projectId}),
      });
    await ensureOk(res, projectId === null ? 'Failed to take the session out of the project' : 'Failed to put the session into the project');
    return res.json();
  },

  /** The files of a workspace the user may read (issue 23), wherever it is used. */
  workspaceFiles(workspaceId: string): WorkspaceFiles {
    return filesAt(`/workspaces/${workspaceId}`);
  },

  /** Gives the user's workspace the access list `access`, replacing the one it had (issue 23). */
  async setWorkspaceAccess(workspaceId: string, access: AccessEntry[]): Promise<WorkspaceResponse> {
    const res = await request(`/workspaces/${workspaceId}/access`, {
      method: 'PUT',
      headers: {'Content-Type': 'application/json'},
      body: JSON.stringify(access.map(({kind, id, grant}) => ({kind, id, grant}))),
    });
    await ensureOk(res, 'Failed to share the workspace');
    return res.json();
  },

  /** The artifacts published in a channel, as its reader reaches them (issue 271). */
  channelArtifacts(sessionId: string, channelId: string): ChannelArtifacts {
    const base = `/sessions/${sessionId}/channels/${channelId}/artifacts`;
    return {
      async list() {
        const res = await request(base);
        await ensureOk(res, 'Failed to list the artifacts');
        return res.json();
      },
      url: (artifact, version) => api.artifactVersionUrl(artifact, version),
    };
  },

  /** The attachments of the messages of a channel (issue 282). */
  channelAttachments(sessionId: string, channelId: string): ChannelAttachments {
    const base = `/sessions/${sessionId}/channels/${channelId}`;
    return {
      async upload(file, classification) {
        const query = new URLSearchParams({name: file.name});
        if (classification) {
          query.set('level', classification.level);
          query.set('compartments', (classification.compartments ?? []).join(','));
        }
        const res = await request(`${base}/attachments?${query}`, {method: 'POST', body: file});
        await ensureOk(res, `Failed to attach ${file.name}`);
        return res.json();
      },
      url: (message, attachment) => `${API_BASE}${base}/messages/${message}/attachments/${attachment}`,
      async list(before) {
        const res = await request(`${base}/history${pageQuery(before, true)}`);
        await ensureOk(res, 'Failed to fetch the attachments');
        return res.json();
      },
    };
  },

  /**
   * Where version `version` of artifact `artifactId` is downloaded - a plain link; the cookie goes
   * with it.
   */
  artifactVersionUrl(artifactId: string, version: number): string {
    return `${API_BASE}/artifacts/${artifactId}/versions/${version}/content`;
  },

  /** The artifacts the user may read (issue 291): their own, and those shared with them by name. */
  async getArtifacts(): Promise<ArtifactResponse[]> {
    const res = await request('/artifacts');
    await ensureOk(res, 'Failed to fetch the artifacts');
    return res.json();
  },

  /** The user's artifacts they deleted. */
  async getDeletedArtifacts(): Promise<Deleted[]> {
    const res = await request('/artifacts?deleted=true');
    await ensureOk(res, 'Failed to fetch the deleted artifacts');
    return res.json();
  },

  /**
   * Artifact `artifactId`, with the versions the user may read, where each was published as far as
   * they may read its channel (issue 291), and for its owner whom it is shared with.
   */
  async getArtifact(artifactId: string): Promise<ArtifactResponse> {
    const res = await request(`/artifacts/${artifactId}`);
    await ensureOk(res, 'Failed to fetch the artifact');
    return res.json();
  },

  /** Says what the artifact is as a whole; `null` or empty takes it away. */
  async describeArtifact(artifactId: string, description: string | null): Promise<ArtifactResponse> {
    const res = await request(`/artifacts/${artifactId}/description`, {
      method: 'PUT',
      headers: {'Content-Type': 'application/json'},
      body: JSON.stringify({description}),
    });
    await ensureOk(res, 'Failed to describe the artifact');
    return res.json();
  },

  /**
   * Gives the user's artifact the access list `access` for the whole of it, replacing the one it
   * had (issue 23).
   */
  async setArtifactAccess(artifactId: string, access: AccessEntry[]): Promise<ArtifactResponse> {
    const res = await request(`/artifacts/${artifactId}/access`, {
      method: 'PUT',
      headers: {'Content-Type': 'application/json'},
      body: JSON.stringify(access),
    });
    await ensureOk(res, 'Failed to share the artifact');
    return res.json();
  },

  /** Deletes the artifact: kept, with its versions, until it is purged. */
  async deleteArtifact(artifactId: string): Promise<void> {
    const res = await request(`/artifacts/${artifactId}`, {method: 'DELETE'});
    await ensureOk(res, 'Failed to delete the artifact');
  },

  async restoreArtifact(artifactId: string): Promise<ArtifactResponse> {
    const res = await request(`/artifacts/${artifactId}/restore`, {method: 'POST'});
    await ensureOk(res, 'Failed to restore the artifact');
    return res.json();
  },

  /** Removes a deleted artifact for good, with its versions. */
  async purgeArtifact(artifactId: string): Promise<void> {
    const res = await request(`/artifacts/${artifactId}/purge`, {method: 'POST'});
    await ensureOk(res, 'Failed to delete the artifact for good');
  },

  /**
   * Attaches one of the user's workspaces to their session - shared with its
   * members as far as `share` says, with nobody if `null` (issue 23) -, or with
   * `null` takes it away, which leaves its access list as it is.
   */
  async setSessionWorkspace(sessionId: string, workspaceId: string | null, share: Grant | null = null): Promise<SessionSnapshot> {
    const res = workspaceId === null
      ? await request(`/sessions/${sessionId}/workspace`, {method: 'DELETE'})
      : await request(`/sessions/${sessionId}/workspace`, {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ workspace_id: workspaceId, ...(share ? {share} : {}) }),
      });
    await ensureOk(res, workspaceId === null ? 'Failed to detach the workspace' : 'Failed to attach the workspace');
    return res.json();
  },

  /** Whether the channel uses the session's workspace (issue 251). */
  async setChannelUsesWorkspace(sessionId: string, channelId: string, uses: boolean): Promise<ChannelResponse> {
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/uses-workspace`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ uses }),
    });
    await ensureOk(res, 'Failed to change the channel\'s use of the workspace');
    return res.json();
  },

  /** One session with its channels, as the global snapshot describes it. */
  async getSession(sessionId: string): Promise<SessionSnapshot> {
    const res = await request(`/sessions/${sessionId}`);
    await ensureOk(res, 'Failed to fetch session');
    return res.json();
  },

  /**
   * Answers the questions `questionId` of an agent's call (issue 165) - one response per question -
   * or, with `null`, declines them.
   */
  async answerQuestions(sessionId: string, channelId: string, questionId: string, responses: QuestionResponse[] | null): Promise<void> {
    const payload = responses === null ? { declined: true } : { responses };
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/questions/${questionId}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
    });
    await ensureOk(res, 'Failed to answer the questions');
  },

  async respondToApproval(sessionId: string, channelId: string, approvalId: string, approved: boolean): Promise<void> {
    const payload = {
      approval_id: approvalId,
      approved: approved
    };
    const res = await request(`/sessions/${sessionId}/channels/${channelId}/approvals`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
    });
    await ensureOk(res, 'Failed to respond to approval');
  }
};
