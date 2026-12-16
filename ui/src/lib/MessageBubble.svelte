<script module lang="ts">
  const QUICK = ['👍', '❤️', '😂', '😮', '😢', '🙏']
</script>

<script lang="ts">
  import { hideSecrets } from './secrets'
  import { react, resend, type MessageView } from './api'
  import { actions, canDelete, canTake, copy, selectedIn } from './actions.svelte'
  import { canEdit } from './edit'
  import { hue } from './Avatar.svelte'
  import type { Item } from './Menu.svelte'
  import MediaView from './MediaView.svelte'
  import PollView from './PollView.svelte'
  import RichText from './RichText.svelte'
  import { searched } from './searched.svelte'
  import { attempt, session, type ShowEmojis } from './session.svelte'
  import { isOnlyEmoji } from './text'
  import Ticks from './Ticks.svelte'
  import { clock } from './time'

  interface Props {
    message: MessageView
    /** In a group, above the first of several messages by one person. */
    showName: boolean
    selected: boolean
    clicked: boolean
    /** Just gone to, from a search: shown for a moment. */
    found: boolean
    /** Goes to the message this one replies to. */
    onquote?: () => void
    onclicked: () => void
    onreply: () => void
    onview: (src: string) => void
    onemoji: ShowEmojis
    onsize: () => void
  }
  let { message, showName, selected, clicked, found, onquote, onclicked, onreply, onview, onemoji, onsize }: Props = $props()

  const kind = $derived(message.kind.type)
  const hasMedia = $derived(!!message.media && ['image', 'video', 'sticker', 'document', 'voice_note', 'audio'].includes(kind))
  const placeholder = $derived(!hasMedia && kind !== 'text' && kind !== 'poll')
  const hasText = $derived(kind !== 'sticker' && !!message.text?.trim())
  const bare = $derived(kind === 'sticker' && hasMedia)
  /** Written by the assistant in the own chat: its messages start with its mark. */
  const assistant = $derived(message.from_me && !!message.text?.startsWith('🔶'))
  const large = $derived(kind === 'text' && isOnlyEmoji(message.display))
  const mine = $derived(message.reactions.find(([by]) => by === session.me)?.[1])
  const reactions = $derived([...new Set(message.reactions.map(([, emoji]) => emoji))])

  function click(e: MouseEvent) {
    // Not when it was for a link or a photo, or to select text.
    if (e.detail !== 1 || (e.target as Element).closest('a, button, video, input, .who') || getSelection()?.toString()) return
    onclicked()
  }

  let bubble = $state<HTMLDivElement>()
  let choosing = $state(false)
  /** The list of who reacted with what, opened from the reactions under the bubble. */
  let who = $state<HTMLDivElement>()
  function showWho(e: MouseEvent) {
    const at = (e.currentTarget as HTMLElement).getBoundingClientRect()
    if (!who) return
    who.style.top = `${Math.min(at.bottom + 6, innerHeight - 260)}px`
    who.style.left = `${Math.min(at.left, innerWidth - 260)}px`
    who.togglePopover()
  }

  function menu(e: MouseEvent) {
    if ((e.target as Element).closest('a')) return
    const selected = selectedIn(bubble!)
    const items: Item[] = [
      { label: 'Reply', act: onreply },
      { label: 'React…', act: () => (choosing = true) },
    ]
    if (canTake(message)) {
      items.push({ label: 'Copy', act: () => attempt('Could not copy', () => copy(message, selected)) })
      if (actions.forward) items.push({ label: 'Forward…', act: () => actions.forward!(message) })
    }
    if (actions.pin && message.kind.type !== 'deleted' && message.status !== 'failed') {
      items.push({ label: 'Pin or unpin…', act: () => actions.pin!(message, e) })
    }
    if (actions.edit && canEdit(message)) items.push({ label: 'Edit', act: () => actions.edit!(message) })
    if (actions.remove && canDelete(message)) items.push({ label: 'Delete for everybody…', act: () => actions.remove!(message) })
    actions.menu?.(e, items)
  }

  /** Choosing the same one again takes it back. */
  function choose(emoji: string) {
    choosing = false
    attempt('Could not react', () => react(message.chat, message.id, emoji === mine ? '' : emoji))
  }
</script>

<div class="row" class:mine={message.from_me}>
  <!-- With the keyboard, messages are picked with Ctrl+Space and the arrows. -->
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="bubble" bind:this={bubble} class:bare class:assistant class:clicked class:found onclick={click} oncontextmenu={menu} class:selected class:reacted={reactions.length}>
    {#if showName}<div class="name" style:--hue={hue(message.sender)}>{message.sender_name}</div>{/if}
    {#if message.forwarded}<div class="forwarded">↪ Forwarded</div>{/if}
    {#if message.quoted_id}
      {#if message.quoted}
        <button type="button" class="quote" title="Go to this message" onclick={onquote}>
          <strong>{message.quoted.from_me ? 'You' : message.quoted.sender_name}</strong>
          <span>{hideSecrets(message.quoted.display)}</span>
        </button>
      {:else}
        <div class="quote"><span>A message that is not on this PC</span></div>
      {/if}
    {/if}
    {#if hasMedia}<MediaView {message} {onview} {onsize} />{/if}
    {#if kind === 'poll'}
      <PollView {message} />
    {:else if placeholder}
      <!-- Audio from before FrigoChat kept what it needs to download it. -->
      <span class="text placeholder">{message.display}{kind === 'voice_note' || kind === 'audio' ? ' — open on phone' : ''}</span>
    {:else if hasText}
      <span class="text" class:large><RichText text={message.display} mark={searched.words} /></span>
    {/if}
    <span class="meta">
      {#if message.status === 'failed'}
        <button onclick={() => attempt('Could not send', () => resend(message.chat, message.id))}>Not sent. Try again</button>
      {/if}
      {#if message.edited}<span>edited</span>{/if}
      <time>{clock(message.ts)}</time>
      {#if message.from_me}<Ticks status={message.status} />{/if}
    </span>
    {#if reactions.length}
      <button class="reactions" title="Who reacted" aria-haspopup="dialog" onclick={showWho}>
        {reactions.join('')}{#if message.reactions.length > 1}<small>{message.reactions.length}</small>{/if}
      </button>
      <div class="who" popover="auto" bind:this={who} role="dialog" aria-label="Reactions">
        <ul>
          {#each message.reacted as r, i (i)}
            <li>
              <span class="emoji">{r.emoji}</span>
              <span class="clip">{r.name}</span>
              {#if i === 0 && mine && r.name === 'You'}
                <button class="remove" onclick={() => (who?.hidePopover(), choose(mine))}>Remove</button>
              {/if}
            </li>
          {/each}
        </ul>
      </div>
    {/if}
  </div>
  <div class="actions" class:choosing>
    {#if choosing}
      {#each QUICK as emoji}
        <button class="emoji" class:chosen={emoji === mine} aria-label="React with {emoji}" onclick={() => choose(emoji)}>{emoji}</button>
      {/each}
      {#if mine && !QUICK.includes(mine)}
        <button class="emoji chosen" aria-label="Remove your reaction" onclick={() => choose(mine)}>{mine}</button>
      {/if}
      <button class="icon" title="More emojis" aria-label="More emojis" onclick={(e) => onemoji(e.currentTarget, choose, () => (choosing = false))}>
        <svg viewBox="0 0 24 24" width="19" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M12 5v14M5 12h14" /></svg>
      </button>
      <button class="icon" aria-label="Close" onclick={() => (choosing = false)}>✕</button>
    {:else}
      <button class="icon" title="Reply (Ctrl+Space)" aria-label="Reply" onclick={onreply}>
        <svg viewBox="0 0 24 24" width="19" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
          <path d="M9 6 4 11l5 5M4 11h10c4 0 6 2.5 6 7" />
        </svg>
      </button>
      <button class="icon" title="More" aria-label="More for this message" aria-haspopup="menu" onclick={menu}>
        <svg viewBox="0 0 24 24" width="19" fill="currentColor"><circle cx="5.5" cy="12" r="1.7" /><circle cx="12" cy="12" r="1.7" /><circle cx="18.5" cy="12" r="1.7" /></svg>
      </button>
      <button class="icon" title="React" aria-label="React" onclick={() => (choosing = true)}>
        <svg viewBox="0 0 24 24" width="19" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round">
          <circle cx="12" cy="12" r="8.5" />
          <path d="M8.5 14c1.7 2.5 5.3 2.5 7 0M9.3 9.5v.1M14.7 9.5v.1" />
        </svg>
      </button>
    {/if}
  </div>
</div>

<style>
  .row {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 1px 24px;
  }
  .row.mine {
    flex-direction: row-reverse;
  }
  .bubble {
    position: relative;
    max-width: min(72%, 620px);
    padding: 6px 10px;
    border-radius: 4px 12px 12px;
    background: var(--theirs);
    box-shadow: 0 1px 1px var(--bubble-shade);
    overflow-wrap: anywhere;
    user-select: text;
  }
  .mine .bubble {
    border-radius: 12px 4px 12px 12px;
    background: var(--mine);
  }
  .bubble.bare {
    background: none;
    box-shadow: none;
  }
  /* The assistant's messages: an amber edge, like its 🔶, so they stand apart from the user's own notes. */
  .bubble.assistant {
    border-left: 3px solid var(--amber);
    background: linear-gradient(to right, light-dark(rgb(255 181 71 / 0.16), rgb(255 181 71 / 0.07)), transparent 45%), var(--mine);
  }
  .bubble.reacted {
    margin-bottom: 18px;
  }
  .bubble.clicked {
    box-shadow: 0 0 0 1.5px var(--green-ink);
  }
  /* Where a search led: a glow that fades, so the eye finds it. */
  .bubble.found {
    animation: found 2.4s ease-out;
  }
  @keyframes found {
    0%,
    35% {
      box-shadow: 0 0 0 3px var(--green), 0 0 18px 4px light-dark(rgb(37 211 102 / 0.45), rgb(53 162 102 / 0.5));
    }
    100% {
      box-shadow: 0 0 0 3px transparent, 0 0 18px 4px transparent;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .bubble.found {
      animation: none;
      outline: 3px solid var(--green);
    }
  }
  .bubble.selected {
    outline: 3px solid var(--green);
    outline-offset: 1px;
  }
  .name {
    font: 600 14px/1.4 var(--name-font);
    color: light-dark(hsl(var(--hue) 70% 30%), hsl(var(--hue) 65% 74%));
  }
  .forwarded {
    font-size: 12.5px;
    font-style: italic;
    color: var(--quiet);
  }
  .quote {
    display: flex;
    flex-direction: column;
    margin: 2px 0 6px;
    padding: 5px 10px;
    border-left: 3px solid var(--green);
    border-radius: 4px;
    background: color-mix(in srgb, var(--ink) 6%, transparent);
    font-size: 13.5px;
  }
  button.quote {
    width: 100%;
    text-align: left;
  }
  button.quote:hover {
    background: color-mix(in srgb, var(--ink) 11%, transparent);
  }
  .quote strong {
    font: 600 13.5px var(--name-font);
    color: var(--green-ink);
  }
  .quote span {
    color: var(--quiet);
  }
  .text {
    white-space: pre-wrap;
  }
  .text.large {
    display: block;
    font-size: 38px;
    line-height: 1.2;
  }
  .placeholder {
    font-style: italic;
    color: var(--quiet);
  }
  .meta {
    font-variant-numeric: tabular-nums;
    float: right;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    margin: 5px 0 -2px 12px;
    font: 12px/1.3 var(--name-font);
    color: var(--quiet);
    user-select: none;
  }
  .meta button {
    margin-right: 4px;
    color: var(--danger);
    text-decoration: underline;
  }
  .reactions {
    position: absolute;
    bottom: -17px;
    left: 8px;
    padding: 1px 7px;
    border: 1px solid var(--shelf);
    border-radius: 12px;
    background: var(--door);
    font-size: 14px;
    line-height: 20px;
    white-space: nowrap;
  }
  .mine .reactions {
    left: auto;
    right: 8px;
  }
  .who {
    position: fixed;
    inset: auto;
    width: 250px;
    max-height: 250px;
    margin: 0;
    padding: 6px 0;
    overflow-y: auto;
    border: 1px solid var(--shelf);
    border-radius: 10px;
    background: var(--door);
    color: var(--ink);
    box-shadow: 0 6px 24px rgb(0 0 0 / 0.35);
    user-select: none;
  }
  .who ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .who li {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px 14px;
  }
  .who .emoji {
    font-size: 18px;
  }
  .who .clip {
    flex: 1;
    min-width: 0;
  }
  .who .remove {
    color: var(--quiet);
    font-size: 12.5px;
    text-decoration: underline;
  }
  .reactions small {
    margin-left: 4px;
    color: var(--quiet);
  }
  .actions {
    display: flex;
    align-items: center;
    opacity: 0;
  }
  .row:hover .actions,
  .actions:focus-within,
  .actions.choosing {
    opacity: 1;
  }
  .actions.choosing {
    padding: 2px 6px;
    border: 1px solid var(--shelf);
    border-radius: 22px;
    background: var(--door);
  }
  .emoji {
    width: 34px;
    height: 34px;
    border-radius: 50%;
    text-align: center;
    font-size: 20px;
  }
  .emoji:hover,
  .emoji.chosen {
    background: var(--open);
  }
</style>
