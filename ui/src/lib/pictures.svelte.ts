import { convertFileSrc } from '@tauri-apps/api/core'
import { getPicture, type Jid } from './api'

/** Profile pictures known so far. */
export const pictures = $state<Record<Jid, string>>({})

export async function loadPicture(jid: Jid) {
  // Letters are shown instead, so a failure needs no message.
  const path = await getPicture(jid).catch(() => null)
  if (path) pictures[jid] = convertFileSrc(path)
  else delete pictures[jid]
}
