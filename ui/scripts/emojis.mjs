// Writes ../src/lib/emojis.json, the list of the emoji picker, from the npm package emojibase-data (MIT).
// Only needed for new emojis: npm pack emojibase-data, unpack it, then node ui/scripts/emojis.mjs <its folder>.
import { readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

const read = (language) => JSON.parse(readFileSync(join(process.argv[2], language, 'data.json'), 'utf8'))
/** The newest emojis that a phone and Windows of today can draw. */
const NEWEST = 16
const GROUPS = [
  ['Smileys', [0]],
  ['People', [1]],
  ['Animals and nature', [3]],
  ['Food and drink', [4]],
  ['Travel and places', [5]],
  ['Activities', [6]],
  ['Objects', [7]],
  ['Symbols', [8]],
  ['Flags', [9]],
]

const italian = new Map(read('it').map((e) => [e.hexcode, e]))
const words = (e) => [e?.label, ...(e?.tags ?? [])].join(' ').toLowerCase()
const english = read('en').filter((e) => e.version <= NEWEST)
const list = GROUPS.map(([name, numbers]) => ({
  name,
  emojis: english
    .filter((e) => numbers.includes(e.group))
    .sort((a, b) => a.order - b.order)
    .map((e) => {
      const label = e.label.toLowerCase()
      const others = new Set(`${words(e)} ${words(italian.get(e.hexcode))}`.split(/\s+/).filter((w) => w && !label.split(' ').includes(w)))
      return [e.emoji, label, [...others].join(' ')]
    }),
}))
const lines = list.map((g) => `{"name":${JSON.stringify(g.name)},"emojis":[\n${g.emojis.map((e) => JSON.stringify(e)).join(',\n')}\n]}`)
writeFileSync(new URL('../src/lib/emojis.json', import.meta.url), `[\n${lines.join(',\n')}\n]\n`)
