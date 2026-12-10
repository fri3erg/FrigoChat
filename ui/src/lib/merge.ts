/** Joins the newest page (oldest first) to the messages already loaded. A page never splits a second. */
export function mergeNewest<T extends { id: string; ts: number }>(loaded: T[], page: T[]): T[] {
  if (!page.length || !loaded.length) return page
  const newest = loaded[loaded.length - 1]
  if (newest.ts < page[0].ts) return page
  return [...loaded.filter((m) => m.ts < page[0].ts), ...page]
}
