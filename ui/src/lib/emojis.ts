/** The emoji, its name, and more words to find it by (English and Italian). */
export type Emoji = [emoji: string, name: string, words: string]
export interface Group {
  name: string
  emojis: Emoji[]
}

/** Without accents and capitals, so "jose" finds "José". */
export const plain = (text: string) => text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()

/** Emojis that have every word of the search, or words starting with them. Best first. */
export function searchEmojis(groups: Group[], search: string): Emoji[] {
  const wanted = plain(search).split(/\s+/).filter(Boolean)
  if (!wanted.length) return []
  const found: [number, Emoji][] = []
  for (const emoji of groups.flatMap((g) => g.emojis)) {
    const name = plain(emoji[1])
    const words = [...name.split(/[\s:,-]+/), ...plain(emoji[2]).split(/[\s:,-]+/)]
    if (!wanted.every((w) => words.some((word) => word.startsWith(w)))) continue
    const asked = wanted.join(' ')
    const rank = name === asked ? 0 : name.startsWith(asked) ? 1 : words.includes(asked) ? 2 : 3
    found.push([rank, emoji])
  }
  return found.sort((a, b) => a[0] - b[0]).map(([, emoji]) => emoji)
}
