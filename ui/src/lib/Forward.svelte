<script lang="ts">
  import { hideSecrets } from './secrets'
  import { forward, type Chat, type Jid, type MessageView } from './api'
  import Avatar from './Avatar.svelte'
  import { plain } from './emojis'
  import { attempt, session } from './session.svelte'

  let { chats }: { chats: Chat[] } = $props()

  /** WhatsApp's own limit. */
  const MOST = 5
  let box = $state<HTMLDialogElement>()
  let message = $state.raw<MessageView | null>(null)
  let search = $state('')
  let chosen = $state<Jid[]>([])

  const shown = $derived.by(() => {
    const words = plain(search).split(/\s+/).filter(Boolean)
    const open = chats.filter((c) => !c.left && words.every((w) => plain(c.name).includes(w)))
    return open.slice(0, 60)
  })

  export function show(what: MessageView) {
    message = what
    search = ''
    chosen = []
    box?.showModal()
  }

  function toggle(jid: Jid) {
    if (chosen.includes(jid)) chosen = chosen.filter((c) => c !== jid)
    else if (chosen.length < MOST) chosen = [...chosen, jid]
  }

  async function go() {
    if (!message || !chosen.length) return
    const [what, to] = [message, chosen]
    box?.close()
    const done = await attempt('Could not forward it', () => forward(what.chat, what.id, to))
    if (done) session.tell(to.length === 1 ? 'Forwarded' : `Forwarded to ${to.length} chats`)
  }
</script>

<dialog bind:this={box} class="sheet forward" aria-labelledby="forward">
  <h2 id="forward">Forward to…</h2>
  {#if message}<p class="what clip">{hideSecrets(message.display)}</p>{/if}
  <label class="pill">
    <svg viewBox="0 0 24 24" width="17" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round">
      <circle cx="10.5" cy="10.5" r="6" /><path d="m15 15 5 5" />
    </svg>
    <input bind:value={search} placeholder="Search" aria-label="Search chats" spellcheck="false" />
  </label>
  <ul>
    {#each shown as chat (chat.jid)}
      <li>
        <label class:off={!chosen.includes(chat.jid) && chosen.length >= MOST}>
          <input
            type="checkbox"
            checked={chosen.includes(chat.jid)}
            disabled={!chosen.includes(chat.jid) && chosen.length >= MOST}
            onchange={() => toggle(chat.jid)}
          />
          <Avatar jid={chat.jid} name={chat.name} group={chat.is_group} />
          <span class="clip">{chat.name}</span>
        </label>
      </li>
    {:else}
      <p>No chat has this name.</p>
    {/each}
  </ul>
  <footer>
    <span class="count">{chosen.length ? `${chosen.length} of at most ${MOST}` : ''}</span>
    <button onclick={() => box?.close()}>Cancel</button>
    <button class="primary" disabled={!chosen.length} onclick={go}>Forward</button>
  </footer>
</dialog>

<style>
  .forward {
    width: 420px;
  }
  .forward[open] {
    display: flex;
    flex-direction: column;
    max-height: calc(100vh - 40px);
  }
  .what {
    margin: 6px 0 12px;
  }
  ul {
    flex: 1;
    min-height: 120px;
    margin: 10px 0 16px;
    padding: 0;
    overflow-y: auto;
    list-style: none;
  }
  li label {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 6px 8px;
    border-radius: 8px;
    cursor: pointer;
  }
  li label:hover {
    background: var(--hover);
  }
  li label.off {
    opacity: 0.5;
    cursor: default;
  }
  li input {
    flex: none;
    width: 17px;
    height: 17px;
    accent-color: var(--green);
  }
  li :global(.avatar) {
    width: 36px;
    height: 36px;
    font-size: 15px;
  }
  .count {
    margin-right: auto;
    color: var(--quiet);
  }
</style>
