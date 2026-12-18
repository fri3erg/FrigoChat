// The app's commands and events. Types mirror the Rust ones they come from.
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'

export type Jid = string

export interface Chat {
  jid: Jid
  name: string
  is_group: boolean
  unread: number
  /** Unix seconds. */
  last_ts: number
  last_preview: string
  muted: boolean
  pinned: boolean
  archived: boolean
  /** A group the user is no longer in. */
  left: boolean
}

export interface Sticker {
  hash: string
  favorite: boolean
  /** Unix seconds; 0 if never. */
  last_used: number
  /** Missing until it is downloaded. */
  local_path: string | null
}

export type MessageKind =
  | { type: 'text' | 'image' | 'video' | 'sticker' | 'audio' | 'deleted' }
  | { type: 'document'; file_name: string }
  | { type: 'voice_note'; secs: number }
  | { type: 'call'; video: boolean; missed: boolean }
  | { type: 'unsupported'; type_name: string }
  | { type: 'poll'; question: string; options: string[]; multiple: boolean }

export interface Media {
  mime: string
  size: number
  local_path: string | null
  state: 'not_downloaded' | 'downloading' | 'ready' | 'failed'
}

export interface Message {
  id: string
  chat: Jid
  sender: Jid
  from_me: boolean
  ts: number
  kind: MessageKind
  text: string | null
  quoted_id: string | null
  media: Media | null
  status: 'failed' | 'pending' | 'sent' | 'delivered' | 'read'
  reactions: [Jid, string][]
  /** Who reacted with what: the user first, as "You". */
  reacted: { name: string; emoji: string }[]
  /** The sender changed the text later. */
  edited: boolean
  /** Passed on from another chat. */
  forwarded: boolean
}

export interface MessageView extends Message {
  sender_name: string
  /** The text to show: body, caption or placeholder. */
  display: string
  quoted: { from_me: boolean; sender_name: string; display: string } | null
  /** The votes, for a poll: each option with the names of those who chose it. */
  poll: { options: [string, string[]][]; mine: string[] } | null
}

export type UiEvent =
  | { type: 'chats_changed'; data: Jid[] }
  | { type: 'new_message'; data: Message }
  | { type: 'message_updated'; data: { chat: Jid; id: string } }
  | { type: 'qr'; data: string }
  | { type: 'connection'; data: { state: 'connected' } | { state: 'disconnected'; reason: string; retry: boolean } }
  | { type: 'picture_changed'; data: Jid }
  | { type: 'stickers_changed' }
  | { type: 'logged_out' }
  | { type: 'notify'; data: { chat: Jid; title: string; body: string } }

export const onEvent = (handle: (event: UiEvent) => void) =>
  listen<UiEvent>('ui-event', (e) => handle(e.payload))

/** Something the assistant wants to write to somebody. */
export interface Wanted {
  id: number
  draft: {
    chat: Jid
    name: string
    text: string
    /** Full paths. */
    files: string[]
    quoted: string | null
  }
}
/** To be put in the message box of its chat. */
export const onAgentDraft = (take: (wanted: Wanted) => void) => listen<Wanted>('agent-draft', (e) => take(e.payload))
/** To be sent, if the user agrees. */
export const onAgentAsk = (ask: (wanted: Wanted) => void) => listen<Wanted>('agent-ask', (e) => ask(e.payload))
/** For a draft: `yes` when it is in the box, `in_use` when something else is, `open` when the user writes in that chat. */
export type DeskAnswer = 'yes' | 'no' | 'in_use' | 'open'
export const answerDesk = (id: number, answer: DeskAnswer) => invoke<void>('answer_desk', { id, answer })
/** The window listens for drafts and questions. */
export const deskReady = () => invoke<void>('desk_ready')
/** A question that is no longer asked. */
export const onAgentAskExpired = (gone: (id: number) => void) => listen<number>('agent-ask-expired', (e) => gone(e.payload))

type Link = 'added' | 'not_added' | 'not_installed'
export interface Assistant {
  /** Whether Claude may use FrigoChat. */
  enabled: boolean
  /** Whether the user is asked before each send. */
  ask: boolean
  /** How often the to-do check reads the own chat, between 9 and 18. */
  check: Every
  /** Whether this PC runs the to-do check. */
  here: boolean
}
export type Every = 'hour' | 'two_hours' | 'never'
export interface Todo {
  id: number
  text: string
  category: string
  /** `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM`. */
  due: string | null
  state: 'open' | 'probably_done' | 'done' | 'dismissed'
  /** Why the check thinks it is done. */
  evidence: string | null
  created: number
  /** When it last changed: for a closed one, when it was closed. */
  changed: number
}
export interface Todos {
  /** Open and probably done, and those closed in the last week. */
  todos: Todo[]
  last_check: number | null
  checking: boolean
  /** Whether checks run on this PC, and how often. */
  enabled: boolean
  here: boolean
  every: Every
}
/** Whether the Claude programs know the tools. */
export interface Links {
  code: Link
  desktop: Link
}
/** Something the assistant did. */
export interface Activity {
  ts: number
  action: string
  /** Of the chat, if it was about one. */
  name: string | null
  detail: string
  result: string
}
export const getAssistant = () => invoke<Assistant>('get_assistant')
/** A linked device that may ask the assistant like the phone, trusted from the phone. */
export interface TrustedDevice {
  /** WhatsApp's number for it. */
  device: number
  since: number
  until: number
}
export const trustedDevices = () => invoke<TrustedDevice[]>('trusted_devices')
export const forgetDevice = (device: number) => invoke<void>('forget_device', { device })
/** Takes a few seconds. */
export const getLinks = () => invoke<Links>('get_links')
export const setAssistant = (enabled: boolean, ask: boolean, check: Every, here: boolean) => invoke<void>('set_assistant', { enabled, ask, check, here })
/** Whether Claude works on a request or the to-do check now. */
export const claudeRunning = () => invoke<boolean>('claude_running')
export const stopClaude = () => invoke<void>('stop_claude')
export const listTodos = () => invoke<Todos>('list_todos')
export const setTodoState = (id: number, state: 'open' | 'done' | 'dismissed') => invoke<void>('set_todo_state', { id, state })
/** `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM`; null removes it. */
export const setTodoDue = (id: number, due: string | null) => invoke<void>('set_todo_due', { id, due })
/** Answers with what the check said, or "nothing new". */
export const checkNow = () => invoke<string>('check_now')
export const onTodosChanged = (changed: () => void) => listen('todos_changed', () => changed())
export const addToClaude = (target: 'code' | 'desktop') => invoke<void>('add_to_claude', { target })
export const getActivity = (limit: number) => invoke<Activity[]>('get_activity', { limit })

/** A notification was clicked. */
export const onOpenChat = (open: (chat: Jid) => void) => listen<Jid>('open-chat', (e) => open(e.payload))

/** The last QR code or connection change, which may have come before this window was listening. */
export const getStatus = () => invoke<UiEvent | null>('get_status')
/** The user's own address, once linked. */
export const getMe = () => invoke<Jid | null>('get_me')
export const reconnect = () => invoke<void>('reconnect')
export const logout = () => invoke<void>('logout')
export const listChats = () => invoke<Chat[]>('list_chats')
export const getMessages = (chat: Jid, beforeTs: number | null, limit: number) =>
  invoke<MessageView[]>('get_messages', { chat, beforeTs, limit })
/** Messages of one chat or of all with these words, newest first. */
export const searchMessages = (query: string, chat: Jid | null, limit: number) =>
  invoke<MessageView[]>('search_messages', { query, chat, limit })
/** Every photo and video, or every file, of a chat. Newest first. */
export const getGallery = (chat: Jid, gallery: 'pictures' | 'files') =>
  invoke<MessageView[]>('get_gallery', { chat, gallery })
export const getMessage = (chat: Jid, id: string) => invoke<MessageView | null>('get_message', { chat, id })
export const openChat = (chat: Jid) => invoke<void>('open_chat', { chat })
export const closeChat = () => invoke<void>('close_chat')
export const sendText = (chat: Jid, text: string, quoted: string | null) =>
  invoke<MessageView>('send_text', { chat, text, quoted })
export const sendFile = (chat: Jid, path: string, caption: string | null, quoted: string | null) =>
  invoke<MessageView>('send_file', { chat, path, caption, quoted })
/** Tries again to send a message that failed. */
export const resend = (chat: Jid, id: string) => invoke<void>('resend', { chat, id })
/** Keeps a pasted image until it is sent. Returns its path. */
export const pasteImage = async (image: Blob) =>
  invoke<string>('paste_image', new Uint8Array(await image.arrayBuffer()))
export const downloadMedia = (chat: Jid, id: string) => invoke<string>('download_media', { chat, id })
/** Opens the file of a message in its Windows program, downloading it first if needed. */
export const openMedia = (chat: Jid, id: string) => invoke<void>('open_media', { chat, id })
export const openLink = (url: string) => invoke<void>('open_link', { url })
export const setPinned = (chat: Jid, pinned: boolean) => invoke<void>('set_pinned', { chat, pinned })
export const setArchived = (chat: Jid, archived: boolean) => invoke<void>('set_archived', { chat, archived })
/** `until` is in Unix seconds: 0 to hear the chat again, null for always. */
export const setMuted = (chat: Jid, until: number | null) => invoke<void>('set_muted', { chat, until })
export const leaveGroup = (group: Jid) => invoke<void>('leave_group', { group })
/** The file of a profile picture, or null if there is none or it can't be had now. */
export const getPicture = (jid: Jid) => invoke<string | null>('get_picture', { jid })
/** `fetching`: more may come in a moment. */
export const listStickers = () => invoke<{ stickers: Sticker[]; fetching: boolean }>('list_stickers')
/** Looks again for the ones that are missing. */
export const fetchStickers = () => invoke<void>('fetch_stickers')
/** The file of a sticker, downloading it first if needed. */
export const getSticker = (hash: string) => invoke<string>('get_sticker', { hash })
export const sendSticker = (chat: Jid, hash: string, quoted: string | null) =>
  invoke<MessageView>('send_sticker', { chat, hash, quoted })
/** The emojis picked last, newest first. */
export const getEmojiRecents = () => invoke<string[]>('get_emoji_recents')
export const emojiUsed = (emoji: string) => invoke<void>('emoji_used', { emoji })
/** Sends a message on to up to 5 chats, marked as forwarded. */
export const forward = (chat: Jid, id: string, to: Jid[]) => invoke<MessageView[]>('forward', { chat, id, to })
/** Pins a message at the top of a chat for everybody: `secs` is 86400, 604800 or 2592000; null unpins it. */
export const pinMessage = (chat: Jid, id: string, secs: number | null) => invoke<void>('pin_message', { chat, id, secs })
/** The message pinned at the top of a chat, while it is. */
export const getPinnedMessage = (chat: Jid) => invoke<MessageView | null>('get_pinned_message', { chat })
/** Somebody who can be tagged in a group: written in a text as `@` and `tag`. */
export interface Member {
  jid: Jid
  tag: string
  name: string
}
/** The members of a group, without the user. */
export const getMembers = (group: Jid) => invoke<Member[]>('get_members', { group })
/** Sends a poll: a question with 2 to 12 different options. */
export const createPoll = (chat: Jid, question: string, options: string[], multiple: boolean) =>
  invoke<MessageView>('create_poll', { chat, question, options, multiple })
/** No options takes the vote back. */
export const vote = (chat: Jid, poll: string, options: string[]) => invoke<void>('vote', { chat, poll, options })
/** Takes back one of the user's own messages, for everybody. */
export const deleteForEveryone = (chat: Jid, id: string) => invoke<void>('delete_for_everyone', { chat, id })
/** Changes the text of one of the user's own text messages. */
export const editMessage = (chat: Jid, id: string, text: string) => invoke<void>('edit_message', { chat, id, text })
/** An empty emoji takes the reaction back. */
export const react = (chat: Jid, id: string, emoji: string) => invoke<void>('react', { chat, id, emoji })
