// The interface with invented chats, for working on it without an account: `npm run dev`, then open
// http://localhost:1420/demo.html. Add ?qr, ?unlinked, ?offline or ?empty for the other screens. Not part of the app.
import { emit } from '@tauri-apps/api/event'
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks'
import type { Chat, MessageView, Todo, UiEvent } from './lib/api'

const ME = '390000000001@s.whatsapp.net'
const ADA = '390000000002@s.whatsapp.net'
const BRUNO = '390000000003@s.whatsapp.net'
const GROUP = '120001@g.us'
const now = Math.floor(Date.now() / 1000)

const picture = (w: number, h: number, colour: string) =>
  `data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}"><rect width="100%" height="100%" fill="${colour}"/><circle cx="50%" cy="50%" r="60" fill="#fff8"/></svg>`)}`

let ids = 0
function message(chat: string, sender: string, name: string, ago: number, more: Partial<MessageView> = {}): MessageView {
  const text = more.text ?? null
  return {
    id: `m${++ids}`,
    chat,
    sender,
    sender_name: name,
    from_me: sender === ME,
    ts: now - ago,
    kind: { type: 'text' },
    text,
    display: text ?? '',
    quoted_id: null,
    quoted: null,
    media: null,
    status: 'read',
    reactions: [],
    edited: false,
    forwarded: false,
    poll: null,
    ...more,
    reacted: named(more.reactions ?? []),
  }
}
const NAMES: Record<string, string> = { [ADA]: 'Ada', [BRUNO]: 'Bruno' }
const named = (reactions: [string, string][]) =>
  [...reactions].sort(([a], [b]) => +(b === ME) - +(a === ME)).map(([by, emoji]) => ({ name: by === ME ? 'You' : (NAMES[by] ?? by), emoji }))
const media = (mime: string, size: number, state: 'ready' | 'not_downloaded' | 'failed', local_path: string | null = null) => ({ mime, size, state, local_path })

/** A quiet tone as a WAV file, to play in the demo. */
function tone(secs: number) {
  const rate = 8000
  const samples = rate * secs
  const bytes = new DataView(new ArrayBuffer(44 + samples))
  const text = (at: number, word: string) => [...word].forEach((c, i) => bytes.setUint8(at + i, c.charCodeAt(0)))
  text(0, 'RIFF'); bytes.setUint32(4, 36 + samples, true); text(8, 'WAVEfmt ')
  bytes.setUint32(16, 16, true); bytes.setUint16(20, 1, true); bytes.setUint16(22, 1, true)
  bytes.setUint32(24, rate, true); bytes.setUint32(28, rate, true); bytes.setUint16(32, 1, true); bytes.setUint16(34, 8, true)
  text(36, 'data'); bytes.setUint32(40, samples, true)
  for (let i = 0; i < samples; i++) bytes.setUint8(44 + i, 128 + Math.round(8 * Math.sin((i / rate) * 2 * Math.PI * 440)))
  let binary = ''
  new Uint8Array(bytes.buffer).forEach((b) => (binary += String.fromCharCode(b)))
  return `data:audio/wav;base64,${btoa(binary)}`
}

const DAY = 86_400
const store: Record<string, MessageView[]> = {
  [GROUP]: [
    ...Array.from({ length: 300 }, (_, i) =>
      message(GROUP, [ADA, BRUNO, ME][i % 3], ['Ada', 'Bruno', 'Me'][i % 3], 3 * DAY - i * 60, {
        text: i % 7 ? `Old message ${i}` : `Old message ${i}, a longer one that says the same thing a few times over so that it needs more than one line to be shown in the window.`,
      }),
    ),
    message(GROUP, ADA, 'Ada', DAY + 900, { id: 'x', text: 'Who brings the *fridge*? See https://example.org/fridges, page 2.' }),
    message(GROUP, ADA, 'Ada', DAY + 800, { kind: { type: 'image' }, text: 'this one?', display: 'this one?', media: media('image/png', 90_000, 'ready', picture(900, 600, '#7fb7be')) }),
    ...['#b56576', '#355070', '#6d597a', '#588157', '#e0a458'].map((c, i) => message(GROUP, BRUNO, 'Bruno', 2 * DAY + i * 60, { kind: { type: 'image' }, media: media('image/jpeg', 90_000, i === 2 ? 'failed' : 'ready', i === 2 ? null : picture(800, 800 - i * 90, c)) })),
    message(GROUP, BRUNO, 'Bruno', DAY + 700, { text: 'Too big 😅', reactions: [[ADA, '😂'], [ME, '😂'], [BRUNO, '👍']] }),
    message(GROUP, ME, 'Me', 5000, { text: 'I have a van', quoted_id: 'x', quoted: { from_me: false, sender_name: 'Ada', display: 'Who brings the fridge?' } }),
    message(GROUP, BRUNO, 'Bruno', 4500, { text: 'Ten, not nine', edited: true }),
    message(GROUP, BRUNO, 'Bruno', 4400, { kind: { type: 'deleted' }, display: '🚫 Deleted message' }),
    message(GROUP, BRUNO, 'Bruno', 4000, { kind: { type: 'voice_note', secs: 30 }, display: '🎤 Voice note (0:30)' }),
    message(GROUP, BRUNO, 'Bruno', 3980, { kind: { type: 'voice_note', secs: 2 }, display: '🎤 Voice note (0:02)', media: media('audio/wav', 32_000, 'ready', tone(2)) }),
    message(GROUP, ADA, 'Ada', 3960, { kind: { type: 'audio' }, display: '🎵 Audio', media: media('audio/mpeg', 900_000, 'not_downloaded') }),
    message(GROUP, BRUNO, 'Bruno', 3900, { kind: { type: 'document', file_name: 'Fridge manual, final version with corrections.pdf' }, media: media('application/pdf', 2_400_000, 'not_downloaded') }),
    message(GROUP, ADA, 'Ada', 3000, { kind: { type: 'video' }, display: '🎬 Video', media: media('video/mp4', 12_000_000, 'not_downloaded') }),
    message(GROUP, ADA, 'Ada', 2000, { kind: { type: 'sticker' }, display: '💟 Sticker', media: media('image/webp', 30_000, 'ready', picture(300, 300, '#f2b84b')) }),
    message(GROUP, ME, 'Me', 1100, { text: '🔶 Sent to Ada: “Saturday at ten, bring the van keys”', status: 'read' }),
    message(GROUP, ME, 'Me', 1000, { text: '🙏', status: 'delivered' }),
    message(GROUP, ME, 'Me', 300, { text: 'wifi password: Lupo.Mannaro and the bot is 123456789:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw0, mine is Mario42!?', status: 'read' }),
    message(GROUP, ME, 'Me', 900, { text: 'Saturday at ten then. I need two people to carry it up the stairs, third floor, no lift.', status: 'failed' }),
  ],
  [ADA]: [
    message(ADA, ADA, 'Ada', 700, { text: 'Are you home?' }),
    message(ADA, ADA, 'Ada', 400, { kind: { type: 'call', video: false, missed: true }, display: '📞 Missed voice call — check phone' }),
  ],
}
const plainChat = { pinned: false, archived: false, left: false }
for (const all of Object.values(store)) all.sort((a, b) => a.ts - b.ts)
const chats: Chat[] = [
  { jid: GROUP, name: 'Moving day', is_group: true, unread: 0, muted: false, ...plainChat, last_ts: now - 900, last_preview: 'Saturday at ten then. I need two people to carry it' },
  { jid: ADA, name: 'Ada', is_group: false, unread: 2, muted: false, ...plainChat, pinned: true, last_ts: now - 400, last_preview: '📞 Missed voice call — check phone' },
  ...Array.from({ length: 300 }, (_, i) => ({
    jid: `39100${i}@s.whatsapp.net`, name: ['José', 'Carla', 'Dario', 'Elena'][i % 4] + ` ${i}`, is_group: i % 5 === 0,
    unread: i % 11 === 0 ? i * 2 : 0, muted: i % 6 === 0, ...plainChat, archived: i % 50 === 7, left: i === 10, last_ts: now - (i + 1) * 260_000, last_preview: 'See you there',
  })),
]

const screen = location.search.slice(1)
const status: UiEvent =
  screen === 'qr' ? { type: 'qr', data: '2@demo-code-that-links-nothing,AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=,BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB=,CCCCCCCCCCCCCCCC=' }
  : screen === 'unlinked' ? { type: 'logged_out' }
  : screen === 'offline' ? { type: 'connection', data: { state: 'disconnected', reason: 'no internet', retry: true } }
  : { type: 'connection', data: { state: 'connected' } }
const say = (event: UiEvent) => emit('ui-event', event)

function sent(chat: string, more: Partial<MessageView>): MessageView {
  const m = message(chat, ME, 'Me', 0, { ts: Math.floor(Date.now() / 1000), status: 'pending', ...more })
  const quoted = store[chat]?.find((q) => q.id === m.quoted_id)
  if (quoted) m.quoted = { from_me: quoted.from_me, sender_name: quoted.sender_name, display: quoted.display }
  ;(store[chat] ??= []).push(m)
  say({ type: 'chats_changed', data: [chat] })
  setTimeout(() => {
    const i = store[chat].indexOf(m)
    store[chat][i] = { ...m, status: 'sent' }
    say({ type: 'message_updated', data: { chat, id: m.id } })
  }, 400)
  return m
}

const stickers: Record<string, number> = { r1: now - 50, r2: now - 90, ...Object.fromEntries(Array.from({ length: 60 }, (_, i) => [`f${i}`, 0])) }
let recents = ['🙏', '😂']

function change(jid: string, to: Partial<Chat>) {
  Object.assign(chats.find((c) => c.jid === jid)!, to)
  say({ type: 'chats_changed', data: [jid] })
}

const pinned: Record<string, string | null> = {}
const assistant = { enabled: true, ask: false, check: 'hour', here: true, code: 'not_added', desktop: 'not_added' }
const ago = (secs: number) => Math.floor(Date.now() / 1000) - secs
const day = (offset: number, time: string) => {
  const d = new Date(Date.now() + offset * 86_400_000)
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}T${time}`
}
let todos: Todo[] = [
  { id: 1, text: 'Call the plumber', category: 'everyday', due: day(1, '18:00'), state: 'open', evidence: null, created: ago(7200), changed: ago(7200) },
  { id: 2, text: 'Buy milk', category: 'everyday', due: null, state: 'probably_done', evidence: 'Ada said she bought it', created: ago(90_000), changed: ago(3600) },
  { id: 3, text: 'Dentist appointment', category: 'reminder', due: day(-1, '10:00'), state: 'open', evidence: null, created: ago(200_000), changed: ago(200_000) },
  { id: 5, text: 'Book the van', category: 'everyday', due: day(0, '23:30'), state: 'open', evidence: null, created: ago(3000), changed: ago(3000) },
  { id: 4, text: 'Pay the rent', category: 'everyday', due: null, state: 'done', evidence: null, created: ago(300_000), changed: ago(5400) },
]

mockWindows('main')
mockIPC(
  (command, args: any) => {
    switch (command) {
      case 'get_status': return status
      case 'get_me': return ME
      case 'list_chats': return screen === 'empty' ? [] : chats.map((c) => ({ ...c })).sort((a, b) => +b.pinned - +a.pinned || b.last_ts - a.last_ts)
      case 'get_messages': {
        const before = (store[args.chat] ?? []).filter((m) => m.ts < (args.beforeTs ?? Infinity))
        return before.slice(-args.limit)
      }
      case 'get_message': return store[args.chat].find((m) => m.id === args.id) ?? null
      case 'open_chat': {
        chats.find((c) => c.jid === args.chat)!.unread = 0
        say({ type: 'chats_changed', data: [args.chat] })
        return
      }
      case 'send_text': return sent(args.chat, { text: args.text, display: args.text, quoted_id: args.quoted })
      case 'send_file': return sent(args.chat, { kind: { type: 'document', file_name: args.path }, text: args.caption, display: args.caption ?? '', quoted_id: args.quoted, media: media('', 1000, 'ready', args.path) })
      case 'get_picture': return args.jid === ADA ? picture(96, 96, '#c98b6b') : null
      case 'set_pinned': return change(args.chat, { pinned: args.pinned })
      case 'set_archived': return change(args.chat, { archived: args.archived, pinned: false })
      case 'set_muted': return change(args.chat, { muted: args.until !== 0 })
      case 'get_gallery': return (store[args.chat] ?? []).filter((m) => (args.gallery === 'files' ? ['document'] : ['image', 'video']).includes(m.kind.type)).reverse()
      case 'get_assistant': return { enabled: assistant.enabled, ask: assistant.ask, check: assistant.check, here: assistant.here }
      case 'list_todos': return { todos: todos.map((t) => ({ ...t })), last_check: ago(1800), checking: false, enabled: assistant.enabled, here: assistant.here, every: assistant.check }
      case 'set_todo_state':
        todos = todos.map((t) => (t.id === args.id ? { ...t, state: args.state, evidence: null, changed: ago(0) } : t))
        return void emit('todos_changed')
      case 'set_todo_due':
        todos = todos.map((t) => (t.id === args.id ? { ...t, due: args.due, changed: ago(0) } : t))
        return void emit('todos_changed')
      case 'claude_running': return true
      case 'stop_claude': return
      case 'check_now': return 'nothing new'
      case 'trusted_devices': return assistant.here ? [{ device: 5, since: now - 86_400, until: now + 29 * 86_400 }] : []
      case 'forget_device': return
      case 'get_links': return { code: assistant.code, desktop: assistant.desktop }
      case 'set_assistant': return void Object.assign(assistant, args)
      case 'add_to_claude': {
        if (args.target === 'desktop') throw 'Close Claude Desktop first (also in the tray), then try again.'
        assistant.code = 'added'
        return
      }
      case 'get_activity': return [
        { ts: now - 60, action: 'send', name: 'Ada', detail: 'text, 2 files', result: 'sent' },
        { ts: now - 90, action: 'draft', name: 'Moving day', detail: 'text', result: 'box not empty' },
        { ts: now - 200, action: 'read_chat', name: 'Moving day', detail: '30 messages', result: 'ok' },
        { ts: now - 90_000, action: 'find_chats', name: null, detail: '3 chats', result: 'ok' },
      ]
      case 'forward': {
        const original = store[args.chat].find((m) => m.id === args.id)!
        return args.to.map((to: string) => sent(to, { kind: original.kind, text: original.text, display: original.display, media: original.media, forwarded: true }))
      }
      case 'get_members': return args.group === GROUP ? [{ jid: ADA, tag: ADA.split('@')[0], name: 'Ada' }, { jid: BRUNO, tag: BRUNO.split('@')[0], name: 'Bruno' }, { jid: '390000000009@s.whatsapp.net', tag: '390000000009', name: '+390000000009' }] : []
      case 'create_poll': return sent(args.chat, { kind: { type: 'poll', question: args.question, options: args.options, multiple: args.multiple }, display: `📊 ${args.question}`, poll: { options: args.options.map((o: string) => [o, []]), mine: [] } })
      case 'vote': {
        const all = store[args.chat]
        const i = all.findIndex((m) => m.id === args.poll)
        const old = all[i].poll!
        const options = old.options.map(([o, names]) => [o, [...names.filter((n) => n !== 'You'), ...(args.options.includes(o) ? ['You'] : [])]] as [string, string[]])
        all[i] = { ...all[i], poll: { options, mine: args.options } }
        say({ type: 'message_updated', data: { chat: args.chat, id: args.poll } })
        return
      }
      case 'pin_message': pinned[args.chat] = args.secs ? args.id : null; say({ type: 'chats_changed', data: [args.chat] }); return
      case 'get_pinned_message': return store[args.chat]?.find((m) => m.id === pinned[args.chat]) ?? null
      case 'delete_for_everyone': {
        const all = store[args.chat]
        const i = all.findIndex((m) => m.id === args.id)
        all[i] = { ...all[i], kind: { type: 'deleted' }, text: null, display: '🚫 Deleted message', media: null }
        say({ type: 'message_updated', data: { chat: args.chat, id: args.id } })
        return
      }
      case 'edit_message': {
        const all = store[args.chat]
        const i = all.findIndex((m) => m.id === args.id)
        all[i] = { ...all[i], text: args.text, display: args.text, edited: true }
        say({ type: 'message_updated', data: { chat: args.chat, id: args.id } })
        return
      }
      case 'answer_desk': return void ((window as any).answers ??= []).push([args.id, args.answer])
      case 'desk_ready': return
      case 'leave_group': return change(args.group, { left: true })
      case 'list_stickers': return { fetching: false, stickers: Object.entries(stickers).map(([hash, last_used]) => ({ hash, favorite: hash.startsWith('f'), last_used, local_path: hash === 'f7' ? null : hash })) }
      case 'fetch_stickers': return
      case 'search_messages': return Object.values(store).flat().filter((m) => (!args.chat || m.chat === args.chat) && m.text?.toLowerCase().includes(args.query.toLowerCase())).sort((a, b) => b.ts - a.ts).slice(0, args.limit)
      case 'get_sticker': {
        if (args.hash === 'f5') throw new Error('the demo lost this one')
        return picture(200, 200, `hsl(${args.hash.slice(1) * 37} 60% 55%)`)
      }
      case 'send_sticker': {
        stickers[args.hash] = now
        return sent(args.chat, { kind: { type: 'sticker' }, display: '💟 Sticker', quoted_id: args.quoted, media: media('image/webp', 30_000, 'ready', picture(200, 200, '#f2b84b')) })
      }
      case 'get_emoji_recents': return recents
      case 'emoji_used': return void (recents = [args.emoji, ...recents.filter((e) => e !== args.emoji)])
      case 'paste_image': return 'C:\\pasted.png'
      case 'react': {
        const all = store[args.chat]
        const i = all.findIndex((m) => m.id === args.id)
        const others = all[i].reactions.filter(([by]) => by !== ME)
        const reactions: [string, string][] = args.emoji ? [...others, [ME, args.emoji]] : others
        all[i] = { ...all[i], reactions, reacted: named(reactions) }
        say({ type: 'message_updated', data: { chat: args.chat, id: args.id } })
        return
      }
      case 'download_media': throw new Error('the demo has no files')
    }
  },
  { shouldMockEvents: true },
)
;(window as any).__TAURI_INTERNALS__.convertFileSrc = (path: string) => path

// For the checks: what the app's side would send.
;(window as any).happen = emit

await import('./main')
