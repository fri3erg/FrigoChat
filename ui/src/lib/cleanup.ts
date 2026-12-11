import type { Chat } from './api'

const YEAR = 365.25 * 86_400

/** Chats to archive: nothing written for a year, and not pinned. Chats without a date are left alone. */
export const oldChats = (chats: Chat[], now: number) =>
  chats.filter((c) => c.last_ts > 0 && c.last_ts < now - YEAR && !c.archived && !c.pinned)

/** Groups to leave: nothing written for two years. */
export const silentGroups = (chats: Chat[], now: number) =>
  chats.filter((c) => c.is_group && c.last_ts > 0 && c.last_ts < now - 2 * YEAR && !c.left && !c.pinned)
