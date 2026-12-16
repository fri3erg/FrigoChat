/** A piece of a message. Pieces are drawn as text, never as HTML. */
export interface Piece {
  text: string
  bold?: true
  italic?: true
  strike?: true
  code?: true
  href?: string
  /** A key or password: shown as dots until clicked. */
  secret?: true
}

import { secretRanges } from './secrets.ts'

type Style = Omit<Piece, 'text'>

const URL = /\b(?:https?:\/\/|www\.)[^\s<>"]+/gi
const CODE = /```([\s\S]+?)```|`([^`\n]+)`/g
/** Markers count only at the edges of words, so `2*3*4` and `snake_case_name` stay as they are. */
const MARKED = /(?<![\p{L}\p{N}*_~])([*_~])(?!\s)([^\n]*?[^\s])\1(?![\p{L}\p{N}])/gu
const STYLES: Record<string, Style> = { '*': { bold: true }, _: { italic: true }, '~': { strike: true } }

/** Longer texts are shown without formatting: looking for it would take too long. */
const FORMATTED = 10_000

/** Splits a message into formatted pieces and links. */
export function parse(text: string): Piece[] {
  if (text.length > FORMATTED) return links(text, {})
  return split(text, CODE, {}, (m) => secrets(m[1] ?? m[2], { code: true }, (text, style) => [{ text, ...style }]), links)
}

/** Keys and passwords become pieces of their own; `rest` handles the text between them. */
function secrets(text: string, style: Style, rest: (text: string, style: Style) => Piece[]): Piece[] {
  const pieces: Piece[] = []
  let end = 0
  for (const [start, stop] of secretRanges(text)) {
    if (start > end) pieces.push(...rest(text.slice(end, start), style))
    pieces.push({ text: text.slice(start, stop), ...style, secret: true })
    end = stop
  }
  if (end < text.length) pieces.push(...rest(text.slice(end), style))
  return pieces
}

function links(text: string, style: Style): Piece[] {
  return split(
    text,
    URL,
    style,
    (m) => {
      const link = trimmed(m[0])
      const href = /^www\./i.test(link) ? `https://${link}` : link
      const rest = m[0].slice(link.length)
      return [{ text: link, ...style, href }, ...(rest ? [{ text: rest, ...style }] : [])]
    },
    (plain, style) => secrets(plain, style, (plain, style) => (text.length > FORMATTED ? [{ text: plain, ...style }] : marked(plain, style))),
  )
}

function marked(text: string, style: Style): Piece[] {
  return split(
    text,
    MARKED,
    style,
    (m) => marked(m[2], { ...style, ...STYLES[m[1]] }),
    (plain) => [{ text: plain, ...style }],
  )
}

/** Handles each match with `found` and the text between matches with `between`. */
function split(
  text: string,
  pattern: RegExp,
  style: Style,
  found: (m: RegExpMatchArray) => Piece[],
  between: (text: string, style: Style) => Piece[],
): Piece[] {
  const pieces: Piece[] = []
  let end = 0
  for (const m of text.matchAll(pattern)) {
    if (m.index! > end) pieces.push(...between(text.slice(end, m.index), style))
    pieces.push(...found(m))
    end = m.index! + m[0].length
  }
  if (end < text.length) pieces.push(...between(text.slice(end), style))
  return joined(pieces)
}

/** Joins neighbours that look the same. */
function joined(pieces: Piece[]): Piece[] {
  const look = ({ text: _, ...style }: Piece) => JSON.stringify(style)
  return pieces.reduce<Piece[]>((all, piece) => {
    const last = all.at(-1)
    if (last && !piece.href && !piece.secret && look(last) === look(piece)) last.text += piece.text
    else all.push({ ...piece })
    return all
  }, [])
}

/** A link without the punctuation that follows it in a sentence. */
function trimmed(link: string): string {
  let unopened = link.split(')').length - link.split('(').length
  let end = link.length
  for (; ; end--) {
    const last = link[end - 1]
    if (last === ')' && unopened > 0) unopened--
    else if (!/[.,;:!?'*~]/.test(last)) return link.slice(0, end)
  }
}

const EMOJI = /^\p{RGI_Emoji}$/v

/** One to three emojis and nothing else. */
export function isOnlyEmoji(text: string): boolean {
  if (text.length > 60) return false
  const signs = [...new Intl.Segmenter().segment(text)].map((s) => s.segment).filter((s) => s.trim())
  return signs.length > 0 && signs.length <= 3 && signs.every((s) => EMOJI.test(s))
}

/** One character as search compares it: without case and accents. */
const fold = (c: string) => {
  const f = c.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()
  return f.length === 1 ? f : c.toLowerCase().slice(0, 1) || c
}

/** `text` in pieces, with each search word of two letters or more marked, whatever its case and accents. */
export function marks(text: string, query: string): { text: string; hit: boolean }[] {
  const chars = Array.from(text)
  const folded = chars.map(fold).join('')
  const words = query.split(/\s+/).map((w) => Array.from(w).map(fold).join('')).filter((w) => w.length >= 2)
  const hit = new Array<boolean>(chars.length).fill(false)
  for (const word of words) {
    for (let at = folded.indexOf(word); at >= 0; at = folded.indexOf(word, at + word.length)) hit.fill(true, at, at + word.length)
  }
  const pieces: { text: string; hit: boolean }[] = []
  chars.forEach((c, i) => {
    const last = pieces.at(-1)
    if (last && last.hit === hit[i]) last.text += c
    else pieces.push({ text: c, hit: hit[i] })
  })
  return pieces.length ? pieces : [{ text, hit: false }]
}
