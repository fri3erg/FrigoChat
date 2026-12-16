import { convertFileSrc } from '@tauri-apps/api/core'
import type { MessageView } from './api'
import type { Item } from './Menu.svelte'
import { session } from './session.svelte'

/** What can be done with a message, besides replying and reacting. Set by the window, used by every bubble. */
export const actions: {
  /** Opens the menu with these entries. */
  menu?: (e: MouseEvent, items: Item[]) => void
  forward?: (message: MessageView) => void
  pin?: (message: MessageView, e: MouseEvent) => void
  remove?: (message: MessageView) => void
  edit?: (message: MessageView) => void
} = {}

/** Kinds that only the phone can open, or that are gone. */
const NOTHING_TO_TAKE = ['voice_note', 'audio', 'call', 'deleted', 'unsupported']
/** How long WhatsApp lets a message be deleted for everybody. */
export const DELETE_WITHIN_SECS = 2 * 86_400 + 12 * 3_600

export const canTake = (m: MessageView) => !NOTHING_TO_TAKE.includes(m.kind.type) && m.status !== 'failed'

export const canDelete = (m: MessageView, now = Date.now() / 1000) =>
  m.from_me && m.kind.type !== 'deleted' && m.status !== 'failed' && m.status !== 'pending' && now - m.ts < DELETE_WITHIN_SECS

/** What is selected inside an element. Read before a menu opens: opening it clears the selection. */
export function selectedIn(element: Element): string {
  const selection = getSelection()
  return selection && !selection.isCollapsed && element.contains(selection.anchorNode) ? selection.toString() : ''
}

/** Copies the selected part, or else the message: its text, and the picture of a photo. */
export async function copy(message: MessageView, selected: string) {
  const text = selected || (message.text ?? (message.kind.type === 'text' ? message.display : ''))
  const path = message.media?.state === 'ready' ? message.media.local_path : null
  if (!selected && message.kind.type === 'image' && path) {
    const items: Record<string, Blob> = { 'image/png': await png(convertFileSrc(path)) }
    if (text) items['text/plain'] = new Blob([text], { type: 'text/plain' })
    await navigator.clipboard.write([new ClipboardItem(items)])
  } else {
    await navigator.clipboard.writeText(text)
  }
  session.tell('Copied')
}

/** Clipboards take PNG pictures only. */
async function png(src: string): Promise<Blob> {
  const picture = new Image()
  picture.src = src
  await picture.decode()
  const canvas = new OffscreenCanvas(picture.naturalWidth, picture.naturalHeight)
  canvas.getContext('2d')!.drawImage(picture, 0, 0)
  return canvas.convertToBlob({ type: 'image/png' })
}
