/** What a message box holds: the parts these helpers look at. */
interface Box {
  text: string
  quote: { id: string } | null
  files: { path: string; name: string }[]
  /** What the assistant put there, if it did: see `placed`. */
  placed?: string
  /** One of the user's sent messages, being changed: no draft. */
  editing?: { id: string } | null
}

const sign = (box: Box) => JSON.stringify([box.text, box.quote?.id ?? null, box.files.map((f) => f.path)])
const empty = (box: Box) => !box.text.trim() && !box.quote && box.files.length === 0 && !box.editing

/** What the chat list shows of a draft: its text on one line, or its first file. `null` when the box is empty. */
export function draftPreview(box: Box | undefined): string | null {
  if (!box || box.editing) return null
  const text = box.text.trim().replace(/\s+/g, ' ')
  if (text) return text
  return box.files.length ? `📎 ${box.files[0].name}` : null
}

/** The box as the assistant leaves it: marked as its own, so a later draft of the assistant may replace it. */
export function placed<T extends Box>(box: T): T {
  box.placed = sign(box)
  return box
}

/** The assistant may write here: the box is empty, or holds its own draft that the user left as it was. */
export const replaceable = (box: Box | undefined) => !box || empty(box) || box.placed === sign(box)
