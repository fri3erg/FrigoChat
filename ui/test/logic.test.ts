import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { test } from 'node:test'
import type { Chat } from '../src/lib/api.ts'
import { oldChats, silentGroups } from '../src/lib/cleanup.ts'
import { searchEmojis, type Group } from '../src/lib/emojis.ts'
import { excerpt } from '../src/lib/excerpt.ts'
import { dueIn, dueKind } from '../src/lib/due.ts'
import { canEdit } from '../src/lib/edit.ts'
import { hideSecrets } from '../src/lib/secrets.ts'
import { draftPreview, placed, replaceable } from '../src/lib/drafts.ts'
import { mergeNewest } from '../src/lib/merge.ts'
import { Playing, type Sound } from '../src/lib/playing.ts'
import { isOnlyEmoji, marks, parse } from '../src/lib/text.ts'
import { firstUnread, newSince } from '../src/lib/unread.ts'
import { dayLabel, listTime } from '../src/lib/time.ts'

const at = (y: number, m: number, d: number, h = 12, min = 0) => new Date(y, m - 1, d, h, min).getTime() / 1000

test('links are found without the punctuation around them', () => {
  assert.deepEqual(parse('see (https://a.it/x?y=1), ok'), [
    { text: 'see (' },
    { text: 'https://a.it/x?y=1', href: 'https://a.it/x?y=1' },
    { text: '), ok' },
  ])
  assert.equal(parse('www.esn.org')[0].href, 'https://www.esn.org')
  assert.equal(parse('https://a.it/w_(b)')[0].href, 'https://a.it/w_(b)')
})

test('WhatsApp formatting', () => {
  assert.deepEqual(parse('a *b* _c_ ~d~ `e`'), [
    { text: 'a ' },
    { text: 'b', bold: true },
    { text: ' ' },
    { text: 'c', italic: true },
    { text: ' ' },
    { text: 'd', strike: true },
    { text: ' ' },
    { text: 'e', code: true },
  ])
  assert.deepEqual(parse('*_x_*'), [{ text: 'x', bold: true, italic: true }])
  assert.deepEqual(parse('```a *b*```'), [{ text: 'a *b*', code: true }])
})

test('ordinary text is left alone', () => {
  for (const text of ['2*3*4', 'a_b_c', '* a *', 'x * y * z', '', '~', '<b>hi</b>'])
    assert.equal(parse(text).map((s) => s.text).join(''), text)
  assert.deepEqual(parse('2*3*4'), [{ text: '2*3*4' }])
})

test('a link keeps its underscores', () => {
  assert.equal(parse('https://a.it/_b_ c')[0].text, 'https://a.it/_b_')
})

test('only a few emojis alone are shown large', () => {
  for (const text of ['😂', '❤️ 👍🏽', '👨‍👩‍👧', '🇮🇹']) assert.ok(isOnlyEmoji(text), text)
  for (const text of ['', '1', 'ok 👍', '😂😂😂😂', '#']) assert.ok(!isOnlyEmoji(text), text)
})

test('times in the chat list', () => {
  const now = at(2026, 12, 10, 9)
  assert.equal(listTime(at(2026, 12, 10, 8, 5), now), '08:05')
  assert.equal(listTime(at(2026, 12, 9, 23, 59), now), 'Yesterday')
  assert.equal(listTime(at(2026, 12, 5), now), 'Saturday')
  assert.equal(listTime(at(2026, 12, 3), now), '03/12/2026')
  assert.equal(dayLabel(at(2026, 12, 10, 0), now), 'Today')
  assert.equal(dayLabel(at(2026, 11, 2), now), '2 November 2026')
})

test('the newest page joins what is already loaded', () => {
  const m = (id: string, ts: number) => ({ id, ts })
  const old = [m('a', 1), m('b', 2), m('c', 3)]
  // b changed, d is new
  const page = [{ ...m('b', 2), changed: true }, m('c', 3), m('d', 4)]
  assert.deepEqual(mergeNewest(old, page).map((x) => x.id), ['a', 'b', 'c', 'd'])
  assert.equal(mergeNewest(old, page)[1], page[0])
  // So much arrived that there is a gap: start again from the newest page.
  assert.deepEqual(mergeNewest(old, [m('x', 8), m('y', 9)]).map((x) => x.id), ['x', 'y'])
  assert.deepEqual(mergeNewest(old, []), [])
  assert.deepEqual(mergeNewest([], page), page)
})

test('what the clean-up offers', () => {
  const now = at(2026, 12, 11)
  const chat = (jid: string, last_ts: number, more: Partial<Chat> = {}): Chat => ({
    jid, last_ts, name: jid, is_group: true, unread: 0, last_preview: '', muted: false, pinned: false, archived: false, left: false, ...more,
  })
  const chats = [
    chat('recent', at(2026, 1, 1)),
    chat('old', at(2025, 6, 1)),
    chat('silent', at(2024, 6, 1)),
    chat('person', at(2024, 6, 1), { is_group: false }),
    chat('pinned', at(2024, 6, 1), { pinned: true }),
    chat('archived', at(2024, 6, 1), { archived: true }),
    chat('left', at(2024, 6, 1), { left: true }),
    chat('no date', 0),
  ]
  assert.deepEqual(oldChats(chats, now).map((c) => c.jid), ['old', 'silent', 'person', 'left'])
  assert.deepEqual(silentGroups(chats, now).map((c) => c.jid), ['silent', 'archived'])
})

test('emojis are found by name, in English and Italian', () => {
  const groups: Group[] = JSON.parse(readFileSync(new URL('../src/lib/emojis.json', import.meta.url), 'utf8'))
  const find = (search: string) => searchEmojis(groups, search).map((e) => e[0])
  assert.equal(find('red heart')[0], '❤️')
  assert.ok(find('cuore').includes('❤️'))
  assert.ok(find('THUMB').includes('👍'))
  assert.equal(find('pizza')[0], '🍕')
  assert.deepEqual(find('  '), [])
  assert.deepEqual(find('qqqq'), [])
  const all = groups.flatMap((g) => g.emojis.map((e) => e[0]))
  assert.equal(new Set(all).size, all.length)
})

test('the part of a message around what was searched for', () => {
  const show = (text: string, search: string) => excerpt(text, search).map((p) => (p.hit ? `[${p.text}]` : p.text)).join('')
  assert.equal(show('Perché non vieni?', 'perche'), '[Perché] non vieni?')
  assert.equal(show('il frigo e\nil frigorifero', 'frig'), 'il [frigo] e il [frigorifero]')
  const long = `${'parola '.repeat(30)}ecco la bolletta della luce`
  assert.equal(show(long, 'boll lu'), '…parola ecco la [bolletta] della [luce]')
  assert.equal(show(`${'x'.repeat(60)} qui`, 'qui'), '…[qui]')
  assert.equal(show('niente', 'altro'), 'niente')
})

test('a hostile message does not freeze the window', () => {
  const start = performance.now()
  for (const text of [`http://a${')'.repeat(60_000)}`, '*a '.repeat(21_000), '`a'.repeat(30_000), '```a'.repeat(15_000)]) {
    assert.equal(parse(text).map((p) => p.text).join('').length > 10_000, true)
  }
  for (const text of ['*a '.repeat(3300), '`a'.repeat(4900), '```a`'.repeat(1900)]) parse(text)
  const ms = performance.now() - start
  assert.ok(ms < 1000, `${ms} ms`)
  assert.equal(parse('https://a.it/w_(b)).')[0].href, 'https://a.it/w_(b)')
})

const box = (text: string, files: string[] = []) => ({ text, quote: null, files: files.map((path) => ({ path, name: path.split('\\').pop()! })) })

test('the chat list shows what a draft says', () => {
  assert.equal(draftPreview(box('  ciao a tutti\nsecond line ')), 'ciao a tutti second line')
  assert.equal(draftPreview(box('', ['C:\\a\\photo.jpg'])), '📎 photo.jpg')
  assert.equal(draftPreview(box('see this', ['C:\\a\\photo.jpg'])), 'see this')
  assert.equal(draftPreview(box('   ')), null)
  assert.equal(draftPreview(undefined), null)
})

test('the assistant replaces only a draft of its own that the user left as it was', () => {
  assert.ok(replaceable(undefined))
  assert.ok(replaceable(box('')))
  assert.ok(!replaceable(box('typed by the user')))
  const mine = placed(box('from claude'))
  assert.ok(replaceable(mine))
  mine.text += ' and the user added this'
  assert.ok(!replaceable(mine))
  const withFile = placed(box('from claude', ['C:\\a\\x.pdf']))
  withFile.files.pop()
  assert.ok(!replaceable(withFile))
})

test('search words are marked in a message, whatever their case and accents', () => {
  assert.deepEqual(marks('Perché non vieni? PERCHE no', 'perche'), [
    { text: 'Perché', hit: true },
    { text: ' non vieni? ', hit: false },
    { text: 'PERCHE', hit: true },
    { text: ' no', hit: false },
  ])
  // Each word on its own, as the search finds them.
  assert.deepEqual(marks('ci vediamo domani sera', 'sera domani'), [
    { text: 'ci vediamo ', hit: false },
    { text: 'domani', hit: true },
    { text: ' ', hit: false },
    { text: 'sera', hit: true },
  ])
  assert.deepEqual(marks('ciao', ''), [{ text: 'ciao', hit: false }])
  assert.deepEqual(marks('a b', 'a'), [{ text: 'a b', hit: false }])
})

const m = (id: string, from_me = false) => ({ id, from_me })

test('the new messages line goes before the oldest unread message from others', () => {
  const chat = [m('1'), m('2'), m('3', true), m('4'), m('5')]
  assert.equal(firstUnread(chat, 2), '4')
  // The user's own messages from the phone don't count.
  assert.equal(firstUnread(chat, 3), '2')
  assert.equal(firstUnread(chat, 0), null)
  // More unread than are loaded: from the oldest loaded.
  assert.equal(firstUnread(chat, 50), '1')
})

test('the jump down button counts what others wrote since the user was at the bottom', () => {
  const chat = [m('1'), m('2'), m('3', true), m('4')]
  assert.equal(newSince(chat, '1'), 2)
  assert.equal(newSince(chat, '4'), 0)
  assert.equal(newSince(chat, null), 0)
  assert.equal(newSince(chat, 'gone'), 0)
})

test('a deadline chip says whether it is past, today or later', () => {
  const now = new Date(2026, 11, 16, 10, 0).getTime()
  assert.equal(dueKind('2026-12-15', now), 'overdue')
  assert.equal(dueKind('2026-12-16T09:00', now), 'overdue')
  // A day without a time lasts until its end.
  assert.equal(dueKind('2026-12-16', now), 'today')
  assert.equal(dueKind('2026-12-16T18:00', now), 'today')
  assert.equal(dueKind('2026-12-17T08:00', now), 'later')
})

test('only my own sent text messages can be edited, for 15 minutes', () => {
  const now = 10_000
  const m = (over: object) => ({ from_me: true, kind: { type: 'text' }, status: 'sent', ts: now - 60, ...over })
  assert.equal(canEdit(m({}), now), true)
  assert.equal(canEdit(m({ from_me: false }), now), false)
  assert.equal(canEdit(m({ kind: { type: 'image' } }), now), false)
  assert.equal(canEdit(m({ status: 'pending' }), now), false)
  assert.equal(canEdit(m({ status: 'failed' }), now), false)
  assert.equal(canEdit(m({ ts: now - 15 * 60 }), now), false)
})

test('a message being edited is no draft, and the assistant leaves it alone', () => {
  const box = { text: 'fixed', quote: null, files: [], editing: { id: '1', display: 'fixd', before: '' } }
  assert.equal(draftPreview(box), null)
  assert.equal(replaceable(box), false)
  assert.equal(replaceable({ ...box, text: '' }), false)
})

test('keys and passwords are hidden, the words around them are not', () => {
  const hidden = (text: string) => hideSecrets(text)
  const cases: [string, string][] = [
    ['bot 123456789:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw0 ok', 'bot •••••• ok'],
    ['key sk-ant-api03-abcdefghijklmnopqrstuvwx yes', 'key •••••• yes'],
    ['ghp_abcdefghijklmnopqrstuvwxyz0123456789', '••••••'],
    ['AIzaSyA1234567890abcdefghijklmnopqrstuv', '••••••'],
    ['aws AKIAIOSFODNN7EXAMPLE', 'aws ••••••'],
    ['password: Lupo.Mannaro to log in', 'password: •••••• to log in'],
    ['Pwd=hunter2', 'Pwd=••••••'],
    ['use Mario42!? tomorrow', 'use •••••• tomorrow'],
    ['ciao bella12#$x', 'ciao ••••••'],
  ]
  for (const [text, expected] of cases) assert.equal(hidden(text), expected, text)
  for (const text of ['at 10:30!', 'about 50%)', 'call me at 12:00', 'see https://a.it/x12!?', 'just text']) assert.equal(hidden(text), text, text)
})

test('a hidden key is a piece of its own, so it can be shown on a click', () => {
  assert.deepEqual(parse('pw: abc *bold*'), [{ text: 'pw: ' }, { text: 'abc', secret: true }, { text: ' ' }, { text: 'bold', bold: true }])
})

test('how far a deadline is, in the largest whole unit', () => {
  const now = new Date(2026, 11, 16, 10, 0).getTime()
  assert.equal(dueIn('2026-12-16T10:40', now), 'in 40m')
  assert.equal(dueIn('2026-12-16T16:30', now), 'in 6h')
  assert.equal(dueIn('2026-12-18T12:00', now), 'in 2d')
  assert.equal(dueIn('2026-12-16T07:00', now), '3h ago')
  assert.equal(dueIn('2026-12-16T09:59', now), '1m ago')
  assert.equal(dueIn('2026-12-16T10:00', now), 'now')
})

/** Stands in for the window's audio element. */
class FakeSound implements Sound {
  src = ''
  currentTime = 0
  duration = 0
  paused = true
  heard = new Map<string, () => void>()
  addEventListener(type: string, fn: () => void) {
    this.heard.set(type, fn)
  }
  fire(type: string) {
    this.heard.get(type)?.()
  }
  async play() {
    this.paused = false
    this.fire('play')
  }
  pause() {
    this.paused = true
    this.fire('pause')
  }
}

test('one sound plays at a time, and it keeps playing whatever is on screen', () => {
  const sound = new FakeSound()
  const player = new Playing(sound)
  player.toggle('a', 'file-a')
  assert.equal(sound.src, 'file-a')
  assert.deepEqual(player.state('a'), { paused: false, at: 0, length: 0 })
  assert.deepEqual(player.state('b'), { paused: true, at: 0, length: 0 })

  sound.currentTime = 4
  sound.duration = 10
  assert.deepEqual(player.state('a'), { paused: false, at: 4, length: 10 })

  player.toggle('b', 'file-b')
  assert.equal(sound.src, 'file-b')
  assert.deepEqual(player.state('a'), { paused: true, at: 0, length: 0 })
  assert.equal(player.state('b').paused, false)

  player.toggle('b', 'file-b')
  assert.equal(sound.paused, true)
  sound.fire('ended')
  assert.equal(sound.currentTime, 0)
})

test('moving along a sound that is not playing picks it, paused there', () => {
  const sound = new FakeSound()
  const player = new Playing(sound)
  player.toggle('a', 'file-a')
  player.seek('b', 'file-b', 3)
  assert.equal(sound.src, 'file-b')
  assert.equal(sound.paused, true)
  assert.equal(player.state('b').at, 3)
})

test('a sound whose file is gone is reported once, for that message', () => {
  const sound = new FakeSound()
  const player = new Playing(sound)
  const gone: string[] = []
  player.toggle('a', 'file-a', () => gone.push('a'))
  sound.fire('error')
  assert.deepEqual(gone, ['a'])
  assert.equal(player.state('a').paused, true)
})
