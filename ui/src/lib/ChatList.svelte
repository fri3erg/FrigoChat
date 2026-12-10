<script lang="ts">
  import { VList } from 'virtua/svelte'
  import { logout, reconnect, type Chat, type Jid } from './api'
  import Avatar from './Avatar.svelte'
  import { attempt } from './session.svelte'
  import { listTime } from './time'

  interface Props {
    chats: Chat[]
    open: Jid | null
    filter: string
    /** Why the app is offline, if it is. */
    offline: string | null
    onopen: (chat: Jid) => void
  }
  let { chats, open, filter = $bindable(), offline, onopen }: Props = $props()

  let field: HTMLInputElement
  let list = $state<VList<Chat>>()
  let question = $state<HTMLDialogElement>()

  export function focusFilter() {
    field.focus()
    field.select()
  }
  export function reveal(index: number) {
    list?.scrollToIndex(index, { align: 'nearest' })
  }

  function unlink() {
    question?.close()
    attempt('Could not unlink', logout)
  }
</script>

<nav aria-label="Chats">
  <header>
    <input
      bind:this={field}
      bind:value={filter}
      type="search"
      placeholder="Find a chat (Ctrl+K)"
      aria-label="Find a chat"
      spellcheck="false"
      onkeydown={(e) => e.key === 'Enter' && chats[0] && onopen(chats[0].jid)}
    />
    <button class="icon" title="Unlink this PC" aria-label="Unlink this PC" onclick={() => question?.showModal()}>
      <svg viewBox="0 0 24 24" width="20" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
        <path d="M14 4H6v16h8M11 12h9m-3.5-3.5L20 12l-3.5 3.5" />
      </svg>
    </button>
  </header>

  {#if offline !== null}
    <div class="offline" role="status">
      <span title={offline}>Offline. Trying again by itself.</span>
      <button onclick={() => attempt('Could not connect', reconnect)}>Try now</button>
    </div>
  {/if}

  <div class="list">
    {#if chats.length}
      <VList bind:this={list} data={chats} getKey={(c) => c.jid} itemSize={68}>
        {#snippet children(chat)}
          <button class="chat" class:open={chat.jid === open} aria-current={chat.jid === open} onclick={() => onopen(chat.jid)}>
            <Avatar jid={chat.jid} name={chat.name} group={chat.is_group} />
            <span class="name clip">{chat.name}</span>
            <time class:unread={chat.unread}>{listTime(chat.last_ts)}</time>
            <span class="preview clip">{chat.last_preview}</span>
            <span class="marks">
              {#if chat.muted}
                <svg viewBox="0 0 24 24" width="15" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" role="img" aria-label="Muted">
                  <path d="M6.5 8.5V14L5 16.5h11.5M9 5.7A5.5 5.5 0 0 1 17.5 10v3.5M10.5 19.5a1.7 1.7 0 0 0 3 0M4 4l16 16" />
                </svg>
              {/if}
              {#if chat.unread}
                <span class="magnet" class:muted={chat.muted} aria-label="{chat.unread} unread">{chat.unread > 99 ? '99+' : chat.unread}</span>
              {/if}
            </span>
          </button>
        {/snippet}
      </VList>
    {:else if filter}
      <p>No chat matches “{filter}”.</p>
    {:else}
      <p>Getting your chats from the phone. Keep it unlocked and online; this can take a few minutes.</p>
    {/if}
  </div>
</nav>

<dialog bind:this={question} aria-labelledby="unlink-title">
  <h2 id="unlink-title">Unlink this PC?</h2>
  <p>New messages stop arriving here until you scan a QR code again. The messages already on this PC stay.</p>
  <footer>
    <button onclick={() => question?.close()}>Cancel</button>
    <button class="primary" onclick={unlink}>Unlink</button>
  </footer>
</dialog>

<style>
  nav {
    display: flex;
    flex-direction: column;
    flex: none;
    width: 320px;
    background: var(--door);
    border-right: 1px solid var(--shelf);
  }
  header {
    display: flex;
    align-items: center;
    gap: 4px;
    flex: none;
    height: 60px;
    padding: 0 8px 0 12px;
  }
  input {
    flex: 1;
    min-width: 0;
    height: 36px;
    padding: 0 12px;
    border: 1px solid transparent;
    border-radius: 8px;
    background: var(--inside);
    outline: none;
  }
  input:focus {
    border-color: var(--green-ink);
  }
  input::placeholder {
    color: var(--quiet);
    opacity: 1;
  }
  .offline {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 8px 14px;
    background: light-dark(#fff3d6, #463a1c);
    font-size: 13px;
  }
  .offline button {
    font-weight: 600;
    text-decoration: underline;
  }
  .list {
    flex: 1;
    min-height: 0;
  }
  .list p {
    margin: 24px;
    color: var(--quiet);
    overflow-wrap: anywhere;
  }
  .chat {
    display: grid;
    grid-template: 'avatar name time' auto 'avatar preview marks' 21px / 44px 1fr auto;
    align-content: center;
    align-items: center;
    gap: 1px 12px;
    width: 100%;
    height: 68px;
    padding: 0 14px;
  }
  .chat > :global(.avatar) {
    grid-area: avatar;
  }
  .chat:hover {
    background: var(--hover);
  }
  .chat.open {
    background: var(--open);
  }
  .chat:focus-visible {
    outline-offset: -3px;
  }
  .name {
    grid-area: name;
    font: 500 16px/1.35 var(--name-font);
  }
  time {
    grid-area: time;
    text-align: right;
    font: 12.5px var(--name-font);
    color: var(--quiet);
  }
  time.unread {
    color: var(--green-ink);
  }
  .preview {
    grid-area: preview;
    font-size: 13.5px;
    color: var(--quiet);
  }
  .marks {
    grid-area: marks;
    display: flex;
    align-items: center;
    justify-content: end;
    gap: 6px;
    color: var(--quiet);
  }
  .magnet {
    min-width: 21px;
    height: 21px;
    padding: 0 6px;
    border-radius: 11px;
    text-align: center;
    font: 600 12.5px/21px var(--name-font);
    background: var(--green);
    color: var(--on-green);
    box-shadow: 0 1px 2px rgb(10 40 40 / 0.3);
  }
  .magnet.muted {
    background: var(--shelf);
    color: var(--ink);
    box-shadow: none;
  }
  dialog {
    width: 380px;
    padding: 24px;
    border: 0;
    border-radius: 14px;
    background: var(--door);
    color: var(--ink);
  }
  dialog::backdrop {
    background: rgb(5 20 20 / 0.45);
  }
  h2 {
    margin: 0;
    font: 600 20px var(--name-font);
  }
  dialog p {
    color: var(--quiet);
  }
  footer {
    display: flex;
    align-items: center;
    justify-content: end;
    gap: 20px;
  }
</style>
