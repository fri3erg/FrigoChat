<script lang="ts">
  import { tick, untrack } from 'svelte'
  import { Virtualizer } from 'virtua/svelte'
  import type { Chat, MessageView } from './api'
  import Avatar from './Avatar.svelte'
  import type { Conversation } from './conversation.svelte'
  import MessageBubble from './MessageBubble.svelte'
  import type { ShowEmojis } from './session.svelte'
  import { dayLabel } from './time'

  interface Props {
    chat: Chat
    conversation: Conversation
    /** The message picked with the keyboard to reply to. */
    selected: string | null
    onreply: (message: MessageView) => void
    onview: (src: string) => void
    onemoji: ShowEmojis
  }
  let { chat, conversation, selected, onreply, onview, onemoji }: Props = $props()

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

  let scroller = $state<HTMLDivElement>()
  let list = $state<Virtualizer<Row>>()
  let atBottom = $state(true)
  let height = $state(0)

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

  $effect(() => {
    conversation.messages
    untrack(() => {
      if (!conversation.grewAtTop) stay()
    })
  })
</script>

<section aria-label="Messages">
  <header>
    <Avatar jid={chat.jid} name={chat.name} group={chat.is_group} />
    <h1 class="clip">{chat.name}</h1>
  </header>
  <div class="scroller" bind:this={scroller} bind:clientHeight={height}>
    <div class="space"></div>
    <Virtualizer bind:this={list} data={rows} getKey={(r) => r.message.id} scrollRef={scroller} shift={conversation.grewAtTop} onscroll={scrolled}>
      {#snippet children({ message, day, first }, index)}
        {#if day}<div class="shelf"><span>{day}</span></div>{/if}
        <div class:first class:last={index === rows.length - 1}>
          <MessageBubble
            {message}
            showName={chat.is_group && !message.from_me && first}
            selected={message.id === selected}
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
    padding: 0 24px;
    background: var(--door);
    border-bottom: 1px solid var(--shelf);
  }
  h1 {
    margin: 0;
    font: 600 20px/1.3 var(--name-font);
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
