import { convertFileSrc } from '@tauri-apps/api/core'
import { getSticker } from './api'

const asked = new Map<string, Promise<string>>()

/** The address of a sticker's picture. Asked for once, even if the sticker is listed twice. */
export function stickerPicture(hash: string): Promise<string> {
  let picture = asked.get(hash)
  if (!picture) {
    picture = getSticker(hash).then(convertFileSrc)
    asked.set(hash, picture)
    // Tried again the next time it comes into view.
    picture.catch(() => asked.delete(hash))
  }
  return picture
}
