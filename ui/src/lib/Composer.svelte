<script module lang="ts">
  import { SvelteSet } from 'svelte/reactivity'
  import type { Jid, MessageView } from './api'

  export interface Attachment {
    path: string
    name: string
    /** Address of the picture, for a pasted image. */
    preview?: string
  }
  /** What is being written in a chat. Kept while other chats are open. */
  export interface Draft {
    text: string
    quote: MessageView | null
    files: Attachment[]
  }
  /** Chats whose message is being sent. */
  export const busy = new SvelteSet<Jid>()
  export const attached = (path: string): Attachment => ({ path, name: path.split(/[\\/]/).pop() ?? path })
</script>

<script lang="ts">
  import { open } from '@tauri-apps/plugin-dialog'
  import { pasteImage, sendFile, sendSticker, sendText } from './api'
  import { attempt, type ShowEmojis } from './session.svelte'
  import StickerTray from './StickerTray.svelte'
  import NewPoll from './NewPoll.svelte'

  interface Props {
    chat: Jid
    draft: Draft
    /** A message to reply to is being picked with the keyboard. */
    picking: boolean
    onemoji: ShowEmojis
    onsent: () => void
  }
  let { chat, draft, picking, onemoji, onsent }: Props = $props()

  let field: HTMLTextAreaElement
  let tray = $state<StickerTray>()
  let newPoll = $state<NewPoll>()
  let sending = $state(false)
  const ready = $derived(!sending && (!!draft.text.trim() || draft.files.length > 0))

  export function refreshStickers() {
    tray?.refresh()
  }
  export function focus() {
    field.focus()
  }

  // Everything below that waits keeps its own `to` and `from`: another chat may be open when it goes on.

  async function send() {
    if (!ready) return
    sending = true
    busy.add(chat)
    const [to, from] = [chat, draft]
    const { text, quote } = from
    const files = [...from.files]
    let accepted = false
    // Cleared at once, so the next message can be written; given back if this one is refused.
    from.text = ''
    from.quote = null
    await attempt('Could not send', async () => {
      if (!files.length) await sendText(to, text.trim(), quote?.id ?? null)
      for (const file of files) {
        // The text and the quote go with the first file.
        await sendFile(to, file.path, (!accepted && text.trim()) || null, (!accepted && quote?.id) || null)
        accepted = true
        from.files.shift()
        if (file.preview) URL.revokeObjectURL(file.preview)
      }
      accepted = true
    })
    if (!accepted) {
      from.text = from.text ? `${text}\n${from.text}` : text
      from.quote ??= quote
    }
    sending = false
    busy.delete(to)
    if (accepted) onsent()
  }

  async function attach() {
    const from = draft
    const paths = await attempt('Could not choose files', () => open({ multiple: true }))
    from.files.push(...(paths ?? []).map(attached))
    field?.focus()
  }

  /** Puts an emoji where the cursor is. */
  function insert(emoji: string) {
    field.setRangeText(emoji, field.selectionStart, field.selectionEnd, 'end')
    draft.text = field.value
  }

  async function stick(hash: string) {
    const [to, from] = [chat, draft]
    const quote = from.quote
    from.quote = null
    const sent = await attempt('Could not send the sticker', () => sendSticker(to, hash, quote?.id ?? null))
    if (sent) onsent()
    else from.quote ??= quote
  }

  function paste(e: ClipboardEvent) {
    // Word and Excel add a picture of the text: the text is what was meant.
    if (e.clipboardData?.getData('text/plain')) return
    const image = [...(e.clipboardData?.files ?? [])].find((f) => f.type.startsWith('image/'))
    if (!image) return
    e.preventDefault()
    const from = draft
    attempt('Could not paste', async () => {
      const path = await pasteImage(image)
      from.files.push({ path, name: 'Pasted image', preview: URL.createObjectURL(image) })
    })
  }

  function keydown(e: KeyboardEvent) {
    if (e.key !== 'Enter' || e.shiftKey || e.isComposing) return
    e.preventDefault()
    send()
  }
</script>

<form
  onsubmit={(e) => {
    e.preventDefault()
    send()
  }}
>
  {#if picking}
    <p class="hint">Choose the message to reply to with ↑ and ↓, then press Enter. Esc cancels.</p>
  {:else if draft.quote}
    <div class="quote">
      <strong class="clip">{draft.quote.from_me ? 'You' : draft.quote.sender_name}</strong>
      <span class="clip">{draft.quote.display}</span>
      <button
        type="button"
        class="icon"
        aria-label="Don't reply to this message"
        title="Esc"
        onclick={() => {
          draft.quote = null
          focus()
        }}>✕</button
      >
    </div>
  {/if}
  {#if draft.files.length}
    <ul>
      {#each draft.files as file, i (file)}
        <li>
          {#if file.preview}<img src={file.preview} alt="" />{/if}
          <span class="clip" title={file.name}>{file.name}</span>
          <button type="button" aria-label="Remove {file.name}" disabled={sending} onclick={() => draft.files.splice(i, 1)}>✕</button>
        </li>
      {/each}
    </ul>
  {/if}
  <div class="line">
    <button type="button" class="icon" title="Attach files" aria-label="Attach files" onclick={attach}>
      <svg viewBox="0 0 24 24" width="22" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
        <path d="m20 11.5-8 8a5 5 0 0 1-7-7l8.5-8.5a3.3 3.3 0 0 1 4.7 4.7L9.8 17a1.7 1.7 0 0 1-2.4-2.4l7.6-7.6" />
      </svg>
    </button>
    <button
      type="button"
      class="icon"
      title="Emojis"
      aria-label="Emojis"
      onclick={(e) => onemoji(e.currentTarget, insert, () => field?.focus())}
    >
      <svg viewBox="0 0 24 24" width="22" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round">
        <circle cx="12" cy="12" r="8.5" />
        <path d="M8.5 14c1.7 2.5 5.3 2.5 7 0M9.3 9.5v.1M14.7 9.5v.1" />
      </svg>
    </button>
    <button type="button" class="icon" title="Stickers" aria-label="Stickers" onclick={(e) => tray?.show(e.currentTarget)}>
      <svg viewBox="0 0 24 24" width="22" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
        <path d="M20 13V7.5A3.5 3.5 0 0 0 16.5 4h-9A3.5 3.5 0 0 0 4 7.5v9A3.5 3.5 0 0 0 7.5 20H13zM20 13h-3.5a3.5 3.5 0 0 0-3.5 3.5V20" />
      </svg>
    </button>
    <button type="button" class="icon" title="Poll" aria-label="New poll" onclick={() => newPoll?.show(chat)}>
      <svg viewBox="0 0 24 24" width="21" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round">
        <path d="M6 20V11M12 20V5M18 20v-6" />
      </svg>
    </button>
    <textarea
      bind:this={field}
      bind:value={draft.text}
      rows="1"
      placeholder={draft.files.length ? 'Add a caption' : 'Write a message'}
      aria-label="Message"
      onkeydown={keydown}
      onpaste={paste}
    ></textarea>
    <button class="send" aria-label="Send" title="Send (Enter)" disabled={!ready}>
      <svg viewBox="0 0 24 24" width="20" fill="currentColor"><path d="M3 20.5 21.5 12 3 3.5V10l11 2-11 2z" /></svg>
    </button>
  </div>
</form>

<StickerTray bind:this={tray} onpick={stick} />
<NewPoll bind:this={newPoll} {onsent} />

<style>
  form {
    flex: none;
    padding: 10px 14px;
    background: var(--door);
    border-top: 1px solid var(--shelf);
  }
  .line {
    display: flex;
    align-items: end;
    gap: 8px;
  }
  textarea {
    flex: 1;
    min-width: 0;
    max-height: 180px;
    padding: 8px 14px;
    resize: none;
    field-sizing: content;
    border: 1px solid var(--shelf);
    border-radius: 18px;
    background: var(--inside);
    outline: none;
    line-height: 1.35;
  }
  textarea:focus {
    border-color: var(--green-ink);
  }
  textarea::placeholder {
    color: var(--quiet);
    opacity: 1;
  }
  .send {
    display: grid;
    place-items: center;
    flex: none;
    width: 38px;
    height: 38px;
    border-radius: 50%;
    background: var(--green);
    color: var(--on-green);
  }
  .send:disabled {
    background: var(--inside);
    color: var(--quiet);
    opacity: 1;
  }
  .hint {
    margin: 2px 4px 10px;
    color: var(--green-ink);
    font-weight: 600;
  }
  .quote {
    display: grid;
    grid-template-columns: 1fr auto;
    align-items: center;
    margin-bottom: 10px;
    padding: 4px 4px 4px 12px;
    border-left: 3px solid var(--green);
    border-radius: 4px;
    background: var(--inside);
  }
  .quote strong {
    grid-column: 1;
    font: 600 14px var(--name-font);
    color: var(--green-ink);
  }
  .quote span {
    grid-column: 1;
    font-size: 13.5px;
    color: var(--quiet);
  }
  .quote button {
    grid-area: 1 / 2 / 3;
  }
  ul {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    max-height: 150px;
    margin: 0 0 10px;
    padding: 0;
    overflow-y: auto;
    list-style: none;
  }
  li {
    display: flex;
    align-items: center;
    gap: 8px;
    max-width: 260px;
    padding: 6px 10px;
    border-radius: 8px;
    background: var(--inside);
  }
  li img {
    width: 44px;
    height: 44px;
    object-fit: cover;
    border-radius: 4px;
  }
</style>
