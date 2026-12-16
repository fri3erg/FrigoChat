<script lang="ts">
  import { hideSecrets } from './secrets'
  import { tick, untrack } from 'svelte'
  import { Virtualizer } from 'virtua/svelte'
  import type { Chat, MessageView } from './api'
  import ChatSearch from './ChatSearch.svelte'
  import { getMessage, getPinnedMessage } from './api'
  import Avatar from './Avatar.svelte'
  import type { Conversation } from './conversation.svelte'
  import MessageBubble from './MessageBubble.svelte'
  import { session, type ShowEmojis } from './session.svelte'
  import { dayLabel } from './time'
  import { firstUnread, newSince } from './unread'

  interface Props {
    chat: Chat
    conversation: Conversation
    /** The message picked with the keyboard to reply to. */
    selected: string | null
    /** The message that was clicked: the next Ctrl+Space replies to it. */
    clicked: string | null
    /** The message a search just went to. */
    found: string | null
    /** How many messages were unread when the chat was opened. */
    unread: number
    searching: boolean
    onclicked: (message: MessageView) => void
    onsearch: (open: boolean) => void
    ongo: (message: MessageView) => void
    onmedia: () => void
    onreply: (message: MessageView) => void
    onview: (src: string) => void
    onemoji: ShowEmojis
  }
  let { chat, conversation, selected, clicked, found, unread, searching, onclicked, onsearch, ongo, onmedia, onreply, onview, onemoji }: Props = $props()

  interface Row {
    message: MessageView
    /** Set on the first message of a day. */
    day: string | null
    /** The first of several messages by one person. */
    first: boolean
  }
  const rows = $derived(
    conversation.messages.map((message, i, all): Row => {
      const before = all[i - 1]
      const label = dayLabel(message.ts)
      const day = !before || dayLabel(before.ts) !== label ? label : null
      return { message, day, first: !!day || before.sender !== message.sender }
    }),
  )

  /** The number, because anybody can give themselves any name. */
  const about = $derived.by(() => {
    if (chat.jid === session.me) return 'Only you can see this chat'
    const [number, kind] = chat.jid.split('@')
    return kind === 's.whatsapp.net' && chat.name !== `+${number}` ? `+${number}` : null
  })

  let scroller = $state<HTMLDivElement>()
  let list = $state<Virtualizer<Row>>()
  let atBottom = $state(true)
  let height = $state(0)

  let search = $state<ChatSearch>()
  /** The message pinned at the top, for everybody. */
  let pinned = $state.raw<MessageView | null>(null)
  export async function refreshPinned() {
    pinned = await getPinnedMessage(chat.jid).catch(() => pinned)
  }
  $effect(() => {
    chat.jid
    refreshPinned()
  })
  export function focusSearch() {
    search?.focus()
  }

  /** Shows the newest message. Goes there twice, because sizes are known only once drawn. */
  export async function toBottom() {
    for (let i = 0; i < 2; i++) {
      await tick()
      list?.scrollToIndex(rows.length - 1, { align: 'end' })
      await new Promise(requestAnimationFrame)
    }
  }
  /** Brings a message to the middle. Goes there a few times, because sizes are known only once drawn. */
  export async function center(id: string) {
    for (let i = 0; i < 4; i++) {
      await tick()
      const index = rows.findIndex((r) => r.message.id === id)
      if (index >= 0) list?.scrollToIndex(index, { align: 'center' })
      await new Promise(requestAnimationFrame)
      await new Promise(requestAnimationFrame)
    }
  }
  export function reveal(id: string) {
    const index = rows.findIndex((r) => r.message.id === id)
    if (index >= 0) list?.scrollToIndex(index, { align: 'nearest' })
  }

  function scrolled() {
    if (!scroller) return
    const { scrollTop, scrollHeight, clientHeight } = scroller
    atBottom = scrollHeight - scrollTop - clientHeight < 60
    if (scrollTop < 800) conversation.loadOlder()
  }
  function stay() {
    if (atBottom) toBottom()
  }

  // The message box below grows and shrinks.
  $effect(() => {
    height
    untrack(stay)
  })

  /** The new messages line: before the oldest message that was unread on opening. Fixed once the chat has loaded. */
  let unreadFrom = $state<string | null>(null)
  let placed = false
  /** The newest message the user saw at the bottom: the jump down button counts what came after it. */
  let seen = $state<string | null>(null)
  const fresh = $derived(atBottom ? 0 : newSince(conversation.messages, seen))
  $effect(() => {
    if (atBottom) seen = conversation.messages.at(-1)?.id ?? null
  })

  $effect(() => {
    conversation.messages
    untrack(() => {
      if (!placed && conversation.messages.length) {
        placed = true
        unreadFrom = firstUnread(conversation.messages, unread)
        // Opens at the line, so the first new message is the first thing read.
        if (unreadFrom) return toLine(unreadFrom)
      }
      if (!conversation.grewAtTop) stay()
    })
  })

  /** Goes to the message that `message` replies to, if this PC has it. */
  async function toQuoted(message: MessageView) {
    if (!message.quoted_id) return
    const quoted = await getMessage(chat.jid, message.quoted_id).catch(() => null)
    if (quoted) ongo(quoted)
  }

  async function toLine(id: string) {
    for (let i = 0; i < 3; i++) {
      await tick()
      const index = rows.findIndex((r) => r.message.id === id)
      if (index >= 0) list?.scrollToIndex(index, { align: 'start', offset: -40 })
      await new Promise(requestAnimationFrame)
    }
  }
</script>

<section aria-label="Messages">
  <header>
    <Avatar jid={chat.jid} name={chat.name} group={chat.is_group} />
    <h1 class="clip">
      {chat.name}
      {#if about}<small>{about}</small>{/if}
    </h1>
    <button class="icon" title="Search in this chat (Ctrl+F)" aria-label="Search in this chat" onclick={() => onsearch(!searching)}>
      <svg viewBox="0 0 24 24" width="20" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round">
        <circle cx="10.5" cy="10.5" r="6" /><path d="m15 15 5 5" />
      </svg>
    </button>
    <button class="icon" title="Photos, videos and files" aria-label="Photos, videos and files" onclick={onmedia}>
      <svg viewBox="0 0 24 24" width="21" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" stroke-linecap="round">
        <rect x="3.5" y="5" width="17" height="14" rx="2.5" /><circle cx="8.7" cy="10" r="1.5" /><path d="m4 17 5-4 3.5 2.7L16 12l4.5 4" />
      </svg>
    </button>
  </header>
  {#if pinned}
    <button class="pinned" title="Go to the pinned message" onclick={() => pinned && ongo(pinned)}>
      <svg viewBox="0 0 24 24" width="16" fill="currentColor" aria-hidden="true">
        <path d="M8 3h8v2l-1 1v5l3 3v2h-5v5l-1 2-1-2v-5H6v-2l3-3V6L8 5z" />
      </svg>
      <span class="clip">{hideSecrets(pinned.display)}</span>
    </button>
  {/if}
  {#if searching}
    <ChatSearch bind:this={search} chat={chat.jid} {ongo} onclose={() => onsearch(false)} />
  {/if}
  <div class="scroller" bind:this={scroller} bind:clientHeight={height}>
    <div class="space"></div>
    <Virtualizer bind:this={list} data={rows} getKey={(r) => r.message.id} scrollRef={scroller} shift={conversation.grewAtTop} onscroll={scrolled}>
      {#snippet children({ message, day, first }, index)}
        {#if day}<div class="shelf"><span>{day}</span></div>{/if}
        {#if message.id === unreadFrom}<div class="shelf unread-line"><span>{unread === 1 ? '1 unread message' : `${unread} unread messages`}</span></div>{/if}
        <div class:first class:last={index === rows.length - 1}>
          <MessageBubble
            {message}
            showName={chat.is_group && !message.from_me && first}
            selected={message.id === selected}
            clicked={message.id === clicked}
            found={message.id === found}
            onquote={() => toQuoted(message)}
            onclicked={() => onclicked(message)}
            onreply={() => onreply(message)}
            {onview}
            {onemoji}
            onsize={stay}
          />
        </div>
      {/snippet}
    </Virtualizer>
  </div>
  {#if !atBottom}
    <button class="down" aria-label="Go to the newest message" title="Go to the newest message" onclick={toBottom}>
      <svg viewBox="0 0 24 24" width="22" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
        <path d="m6 9 6 6 6-6" />
      </svg>
      {#if fresh}<span class="fresh" aria-label="{fresh} new">{fresh > 99 ? '99+' : fresh}</span>{/if}
    </button>
  {/if}
</section>

<style>
  section {
    position: relative;
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
  }
  header {
    display: flex;
    align-items: center;
    gap: 14px;
    flex: none;
    height: 60px;
    padding: 0 14px 0 24px;
    background: var(--door);
    border-bottom: 1px solid var(--shelf);
  }
  header .icon + .icon {
    margin-left: -8px;
  }
  h1 {
    flex: 1;
    margin: 0;
    font: 600 20px/1.3 var(--name-font);
  }
  h1 small {
    display: block;
    font: 13px/1.2 var(--name-font);
    color: var(--quiet);
    user-select: text;
  }
  .pinned {
    display: flex;
    align-items: center;
    gap: 10px;
    flex: none;
    padding: 8px 24px;
    border-bottom: 1px solid var(--shelf);
    background: var(--door);
    color: var(--quiet);
    text-align: left;
  }
  .pinned:hover {
    background: var(--hover);
  }
  .pinned span {
    color: var(--ink);
  }
  .scroller {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    overflow-anchor: none;
  }
  /* Keeps a short chat at the bottom. */
  .space {
    flex-grow: 1;
  }
  .first {
    padding-top: 8px;
  }
  .last {
    padding-bottom: 14px;
  }
  .shelf {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 18px 24px 8px;
    font: 13px var(--name-font);
    color: var(--quiet);
  }
  .shelf::before,
  .shelf::after {
    content: '';
    flex: 1;
    height: 3px;
    border-radius: 2px;
    background: var(--shelf);
  }
  .unread-line {
    color: var(--green-ink);
    font-weight: 600;
  }
  .unread-line::before,
  .unread-line::after {
    background: var(--green);
  }
  .fresh {
    position: absolute;
    top: -7px;
    right: -5px;
    min-width: 21px;
    height: 21px;
    padding: 0 6px;
    border-radius: 11px;
    background: var(--magnet-shine), var(--green);
    color: var(--on-green);
    box-shadow: var(--magnet-shadow);
    font: 600 12px/21px var(--name-font);
    font-variant-numeric: tabular-nums;
    text-align: center;
  }
  .down {
    position: absolute;
    right: 22px;
    bottom: 16px;
    display: grid;
    place-items: center;
    width: 42px;
    height: 42px;
    border: 1px solid var(--shelf);
    border-radius: 50%;
    background: var(--door);
    box-shadow: 0 2px 8px rgb(10 40 40 / 0.2);
  }
</style>
