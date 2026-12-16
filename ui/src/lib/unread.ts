/** The parts of a message these helpers look at. */
interface Line {
  id: string
  from_me: boolean
}

/** The oldest of the last `unread` messages from others: the new messages line goes before it. Oldest first. */
export function firstUnread(messages: Line[], unread: number): string | null {
  if (unread <= 0) return null
  let left = unread
  let first: string | null = null
  for (let i = messages.length - 1; i >= 0 && left > 0; i--) {
    if (messages[i].from_me) continue
    first = messages[i].id
    left--
  }
  // More unread than are loaded: from the oldest loaded.
  return left > 0 ? (messages[0]?.id ?? first) : first
}

/** How many messages others wrote after `seen`, the newest one the user saw at the bottom. */
export function newSince(messages: Line[], seen: string | null): number {
  const at = seen === null ? -1 : messages.findIndex((m) => m.id === seen)
  if (at < 0) return 0
  return messages.slice(at + 1).filter((m) => !m.from_me).length
}
