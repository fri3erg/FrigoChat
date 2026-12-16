<script lang="ts">
  import { hideSecrets } from './secrets'
  import { onMount } from 'svelte'
  import { VList } from 'virtua/svelte'
  import { leaveGroup, listTodos, logout, onTodosChanged, reconnect, searchMessages, setArchived, setMuted, setPinned, type Chat, type Jid, type MessageView } from './api'
  import Assistant from './Assistant.svelte'
  import Avatar from './Avatar.svelte'
  import { excerpt } from './excerpt'
  import CleanUp from './CleanUp.svelte'
  import { job } from './job.svelte'
  import Menu, { type Item } from './Menu.svelte'
  import Question from './Question.svelte'
  import { attempt, session } from './session.svelte'
  import { listTime, unixNow } from './time'

  interface Props {
    /** The chats to list. */
    chats: Chat[]
    all: Chat[]
    /** Chats where something waits to be sent. */
    /** What waits in the message box of other chats. */
    drafted: Record<Jid, string>
    /** Whether the archived chats are listed. */
    archive: boolean
    open: Jid | null
    filter: string
    /** Why the app is offline, if it is. */
    offline: string | null
    onopen: (chat: Jid) => void
    onmessage: (message: MessageView) => void
    /** Whether the to-dos are shown instead of a chat. */
    todos: boolean
    ontodos: () => void
  }
  let { chats, all, drafted, archive = $bindable(), open, filter = $bindable(), offline, onopen, onmessage, todos, ontodos }: Props = $props()

  let field: HTMLInputElement
  /** The chats come first, so a chat has the same place here as in `chats`. */
  type Row = Chat | MessageView | 'messages'
  let list = $state<VList<Row>>()
  const FOUND = 100
  let messages = $state.raw<MessageView[]>([])
  const rows = $derived<Row[]>(messages.length ? [...chats, 'messages', ...messages] : chats)
  const names = $derived(new Map(all.map((c) => [c.jid, c.name])))

  $effect(() => {
    const query = filter.trim()
    if (query.length < 2) {
      messages = []
      return
    }
    let stale = false
    // Not for every letter.
    const timer = setTimeout(async () => {
      const result = await attempt('Could not search', () => searchMessages(query, null, FOUND))
      if (!stale) messages = result ?? []
    }, 150)
    return () => {
      stale = true
      clearTimeout(timer)
    }
  })

  function openFirst() {
    if (chats[0]) onopen(chats[0].jid)
    else if (messages[0]) onmessage(messages[0])
  }
  let menu = $state<Menu>()
  let question = $state<Question>()
  let cleanUp = $state<CleanUp>()
  let assistant = $state<Assistant>()
  let todoCount = $state(0)
  async function countTodos() {
    const got = await listTodos().catch(() => null)
    if (got) todoCount = got.todos.filter((t) => t.state === 'open' || t.state === 'probably_done').length
  }
  onMount(() => {
    countTodos()
    const stop = onTodosChanged(countTodos)
    return () => void stop.then((f) => f())
  })

  const archived = $derived(all.filter((c) => c.archived).length)

  export function focusFilter() {
    field.focus()
    field.select()
  }
  export function reveal(index: number) {
    list?.scrollToIndex(index, { align: 'nearest' })
  }

  function pin(chat: Chat) {
    if (!chat.pinned && all.filter((c) => c.pinned).length >= 3) session.complain('WhatsApp allows three pinned chats. Unpin one first.')
    else attempt('Could not change the pin', () => setPinned(chat.jid, !chat.pinned))
  }

  function chatMenu(e: MouseEvent, chat: Chat) {
    const items: Item[] = []
    if (!chat.archived) items.push({ label: chat.pinned ? 'Unpin' : 'Pin', act: () => pin(chat) })
    items.push({
      label: chat.archived ? 'Take out of the archive' : 'Archive',
      act: () => attempt('Could not change the archive', () => setArchived(chat.jid, !chat.archived)),
    })
    if (chat.muted) items.push({ label: 'Unmute', act: () => mute(chat, 0) })
    else items.push({ label: 'Mute notifications…', act: () => menu?.next(muteMenu(chat)) })
    if (chat.is_group && !chat.left) items.push({ label: 'Leave group…', act: () => leave(chat) })
    menu?.show(e, items)
  }

  const mute = (chat: Chat, until: number | null) => attempt('Could not change the notifications', () => setMuted(chat.jid, until))
  const muteFor = (chat: Chat, hours: number) => () => mute(chat, Math.floor(unixNow()) + hours * 3600)
  const muteMenu = (chat: Chat): Item[] => [
    { label: 'For 8 hours', act: muteFor(chat, 8) },
    { label: 'For a week', act: muteFor(chat, 7 * 24) },
    { label: 'Always', act: () => mute(chat, null) },
  ]

  function leave(chat: Chat) {
    question?.ask({
      title: `Leave “${chat.name}”?`,
      text: 'You stop getting its messages, and other members can see that you left. Somebody has to add you again if you change your mind.',
      action: 'Leave group',
      act: () => attempt('Could not leave the group', () => leaveGroup(chat.jid)),
    })
  }

  function unlink() {
    question?.ask({
      title: 'Unlink this PC?',
      text: 'New messages stop arriving here until you scan a QR code again. The messages already on this PC stay.',
      action: 'Unlink',
      act: () => attempt('Could not unlink', logout),
    })
  }

  function mainMenu(e: MouseEvent) {
    menu?.show(e, [
      { label: 'To-dos', act: ontodos },
      { label: 'Assistant…', act: () => assistant?.show() },
      { label: 'Clean up old chats…', act: () => cleanUp?.show() },
      { label: 'Unlink this PC…', act: unlink },
    ])
  }
</script>

<nav aria-label="Chats">
  <header>
    <label class="pill">
      <svg viewBox="0 0 24 24" width="17" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round">
        <circle cx="10.5" cy="10.5" r="6" /><path d="m15 15 5 5" />
      </svg>
      <input
        bind:this={field}
        bind:value={filter}
        type="search"
        placeholder="Search (Ctrl+K)"
        aria-label="Search chats and messages"
        spellcheck="false"
        onkeydown={(e) => {
          // Not also typed into the message box, which has the focus by then.
          if (e.key !== 'Enter') return
          e.preventDefault()
          openFirst()
        }}
      />
    </label>
    <button class="icon todos" class:on={todos} title="To-dos" aria-label="To-dos{todoCount ? `, ${todoCount} open` : ''}" onclick={ontodos}>
      <svg viewBox="0 0 24 24" width="21" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
        <path d="m4 6.5 1.6 1.6L8.5 5.2M4 12.5l1.6 1.6 2.9-2.9M4 18.5l1.6 1.6 2.9-2.9M12 7h8M12 13h8M12 19h8" />
      </svg>
      {#if todoCount}<span class="badge">{todoCount}</span>{/if}
    </button>
    <button class="icon" title="Menu" aria-label="Menu" aria-haspopup="menu" onclick={mainMenu}>
      <svg viewBox="0 0 24 24" width="20" fill="currentColor">
        <circle cx="12" cy="5" r="1.9" /><circle cx="12" cy="12" r="1.9" /><circle cx="12" cy="19" r="1.9" />
      </svg>
    </button>
  </header>

  {#if offline !== null}
    <div class="offline" role="status">
      <span title={offline}>Offline. Trying again by itself.</span>
      <button onclick={() => attempt('Could not connect', reconnect)}>Try now</button>
    </div>
  {/if}

  {#if job.task}
    <button class="fold" onclick={() => cleanUp?.show()}>
      {job.task === 'archive' ? 'Archiving' : 'Leaving groups'}: {job.done} of {job.total}
    </button>
  {/if}

  {#if archived && !filter}
    <button class="fold" aria-expanded={archive} onclick={() => (archive = !archive)}>
      {#if archive}
        <svg viewBox="0 0 24 24" width="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
          <path d="M19 12H5m6-6-6 6 6 6" />
        </svg>
        Back to all chats
      {:else}
        <svg viewBox="0 0 24 24" width="18" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
          <path d="M4 4.5h16v4H4zM5.5 8.5v11h13v-11M10 12.5h4" />
        </svg>
        Archived
        <span class="count">{archived}</span>
      {/if}
    </button>
  {/if}

  <div class="list">
    {#if rows.length}
      <VList bind:this={list} data={rows} getKey={(r) => (r === 'messages' ? r : 'jid' in r ? r.jid : `${r.chat} ${r.id}`)} itemSize={68}>
        {#snippet children(row)}
          {#if row === 'messages'}
            <h2>Messages</h2>
          {:else if 'jid' in row}
            {@render chatRow(row)}
          {:else}
            <button class="chat found" onclick={() => onmessage(row)}>
              <span class="name clip">{names.get(row.chat) ?? row.sender_name}</span>
              <time>{listTime(row.ts)}</time>
              <span class="preview clip">
                {#if row.from_me}You:{:else if row.chat.endsWith('@g.us')}{row.sender_name}:{/if}
                {#each excerpt(hideSecrets(row.display), filter) as piece}{#if piece.hit}<mark>{piece.text}</mark>{:else}{piece.text}{/if}{/each}
              </span>
            </button>
          {/if}
        {/snippet}
      </VList>
    {:else if filter}
      <p>Nothing matches “{filter}”.</p>
    {:else}
      <p>Getting your chats from the phone. Keep it unlocked and online; this can take a few minutes.</p>
    {/if}
  </div>
</nav>

{#snippet chatRow(chat: Chat)}
  <button class="chat" class:open={chat.jid === open} aria-current={chat.jid === open} onclick={() => onopen(chat.jid)} oncontextmenu={(e) => chatMenu(e, chat)}>
    <Avatar jid={chat.jid} name={chat.name} group={chat.is_group} />
    <span class="name clip">{chat.name}</span>
    <time class:unread={chat.unread}>{listTime(chat.last_ts)}</time>
    <span class="preview clip">{#if chat.jid in drafted}<strong class="draft">Draft:</strong> {drafted[chat.jid]}{:else}{hideSecrets(chat.last_preview)}{/if}</span>
    <span class="marks">
      {#if chat.muted}
        <svg viewBox="0 0 24 24" width="15" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" role="img" aria-label="Muted">
          <path d="M6.5 8.5V14L5 16.5h11.5M9 5.7A5.5 5.5 0 0 1 17.5 10v3.5M10.5 19.5a1.7 1.7 0 0 0 3 0M4 4l16 16" />
        </svg>
      {/if}
      {#if chat.pinned}
        <svg viewBox="0 0 24 24" width="15" fill="currentColor" role="img" aria-label="Pinned">
          <path d="M8 3h8v2l-1 1v5l3 3v2h-5v5l-1 2-1-2v-5H6v-2l3-3V6L8 5z" />
        </svg>
      {/if}
      {#if chat.unread}
        <span class="magnet" class:muted={chat.muted} aria-label="{chat.unread} unread">{chat.unread > 99 ? '99+' : chat.unread}</span>
      {/if}
    </span>
  </button>
{/snippet}

<Menu bind:this={menu} />
<Question bind:this={question} />
<CleanUp bind:this={cleanUp} chats={all} />
<Assistant bind:this={assistant} />

<style>
  .todos {
    position: relative;
  }
  .todos.on {
    background: var(--open);
    color: var(--green-ink);
  }
  .badge {
    position: absolute;
    top: 1px;
    right: 0;
    min-width: 17px;
    height: 17px;
    padding: 0 4px;
    border-radius: 9px;
    background: var(--magnet-shine), var(--green);
    color: var(--on-green);
    box-shadow: var(--magnet-shadow);
    font-size: 11px;
    font-weight: 700;
    line-height: 17px;
    text-align: center;
  }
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
  .pill {
    flex: 1;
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
  .fold {
    display: flex;
    align-items: center;
    gap: 12px;
    flex: none;
    height: 40px;
    padding: 0 18px;
    color: var(--quiet);
    font-family: var(--name-font);
  }
  .fold:hover {
    background: var(--hover);
  }
  .fold:focus-visible {
    outline-offset: -3px;
  }
  .count {
    margin-left: auto;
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
  .chat.found {
    grid-template: 'name time' auto 'preview preview' 21px / 1fr auto;
  }
  h2 {
    margin: 0;
    padding: 16px 14px 6px;
    font: 600 14px var(--name-font);
    color: var(--green-ink);
  }
  mark {
    background: none;
    color: var(--green-ink);
    font-weight: 600;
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
  .preview strong {
    font-weight: 600;
    color: var(--green-ink);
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
    background: var(--magnet-shine), var(--green);
    color: var(--on-green);
    box-shadow: var(--magnet-shadow);
    font-variant-numeric: tabular-nums;
  }
  .magnet.muted {
    background: var(--magnet-shine), var(--shelf);
    color: var(--ink);
  }
</style>
