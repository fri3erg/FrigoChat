<script module lang="ts">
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
  export const attached = (path: string): Attachment => ({ path, name: path.split(/[\\/]/).pop() ?? path })
</script>

<script lang="ts">
  import { open } from '@tauri-apps/plugin-dialog'
  import { pasteImage, sendFile, sendText } from './api'
  import { attempt } from './session.svelte'

  interface Props {
    chat: Jid
    draft: Draft
    /** A message to reply to is being picked with the keyboard. */
    picking: boolean
    onsent: () => void
  }
  let { chat, draft, picking, onsent }: Props = $props()

  let field: HTMLTextAreaElement
  let sending = $state(false)
  const ready = $derived(!sending && (!!draft.text.trim() || draft.files.length > 0))

  export function focus() {
    field.focus()
  }

  // Everything below that waits keeps its own `to` and `from`: another chat may be open when it goes on.

  async function send() {
    if (!ready) return
    sending = true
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
    if (accepted) onsent()
  }

  async function attach() {
    const from = draft
    const paths = await attempt('Could not choose files', () => open({ multiple: true }))
    from.files.push(...(paths ?? []).map(attached))
    field?.focus()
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
    padding: 8px 12px;
    resize: none;
    field-sizing: content;
    border: 1px solid transparent;
    border-radius: 8px;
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
