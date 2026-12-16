/** How long WhatsApp lets a message be edited. */
export const EDIT_WITHIN_SECS = 15 * 60

/** Whether this is one of the user's own sent text messages that WhatsApp still lets them change. */
export const canEdit = (
  m: { from_me: boolean; kind: { type: string }; status: string | null; ts: number },
  now = Date.now() / 1000,
) => m.from_me && m.kind.type === 'text' && m.status !== 'failed' && m.status !== 'pending' && now - m.ts < EDIT_WITHIN_SECS
