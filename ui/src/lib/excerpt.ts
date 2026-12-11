import { plain } from './emojis.ts'

/** The part of a text around the first word found, in pieces: `hit` marks what was searched for. */
export function excerpt(text: string, search: string): { text: string; hit: boolean }[] {
  const wanted = plain(search).split(/[^\p{L}\p{N}]+/u).filter(Boolean)
  const line = text.replace(/\s+/g, ' ')
  const words = [...line.matchAll(/[\p{L}\p{N}\p{M}]+/gu)]
    .filter((m) => wanted.some((w) => plain(m[0]).startsWith(w)))
    .map((m) => [m.index, m.index + m[0].length])
  if (!words.length) return [{ text: line, hit: false }]
  const pieces = []
  // Few words before, or the one found would be cut off at the end of the line.
  let at = words[0][0] > 24 ? line.indexOf(' ', words[0][0] - 20) + 1 : 0
  if (at > words[0][0]) at = words[0][0]
  if (at) pieces.push({ text: '…', hit: false })
  for (const [from, to] of words) {
    if (from > at) pieces.push({ text: line.slice(at, from), hit: false })
    pieces.push({ text: line.slice(from, to), hit: true })
    at = to
  }
  if (at < line.length) pieces.push({ text: line.slice(at), hit: false })
  return pieces
}
