<script lang="ts">
  import { onMount } from 'svelte'
  import { searched } from './searched.svelte'
  import { searchMessages, type Jid, type MessageView } from './api'
  import { attempt } from './session.svelte'

  interface Props {
    chat: Jid
    ongo: (message: MessageView) => void
    onclose: () => void
  }
  let { chat, ongo, onclose }: Props = $props()

  onMount(() => {
    focus()
    return () => (searched.words = '')
  })

  const MOST = 1000
  let field = $state<HTMLInputElement>()
  let query = $state('')
  /** Newest first. */
  let found = $state.raw<MessageView[] | null>(null)
  let at = $state(0)

  export function focus() {
    field?.focus()
    field?.select()
  }

  $effect(() => {
    const words = query.trim()
    searched.words = words
    if (words.length < 2) {
      found = null
      return
    }
    let stale = false
    const timer = setTimeout(async () => {
      const result = await attempt('Could not search', () => searchMessages(words, chat, MOST))
      if (stale) return
      found = result ?? []
      at = 0
      if (found.length) ongo(found[0])
    }, 200)
    return () => {
      stale = true
      clearTimeout(timer)
    }
  })

  function go(by: 1 | -1) {
    if (!found?.length) return
    at = (at + by + found.length) % found.length
    ongo(found[at])
  }

  function keydown(e: KeyboardEvent) {
    const by = e.key === 'Enter' ? (e.shiftKey ? -1 : 1) : e.key === 'ArrowUp' ? 1 : e.key === 'ArrowDown' ? -1 : 0
    if (!by || e.altKey) return
    e.preventDefault()
    go(by)
  }
</script>

<div class="search" role="search">
  <div class="pill">
    <svg viewBox="0 0 24 24" width="17" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round">
      <circle cx="10.5" cy="10.5" r="6" /><path d="m15 15 5 5" />
    </svg>
    <input bind:this={field} bind:value={query} type="text" placeholder="Search in this chat" aria-label="Search in this chat" spellcheck="false" onkeydown={keydown} />
    <span class="count" role="status">{found ? (found.length ? `${at + 1} of ${found.length}` : 'Nothing found') : ''}</span>
  </div>
  <button class="icon" title="Older (Enter)" aria-label="Older" disabled={!found?.length} onclick={() => go(1)}>
    <svg viewBox="0 0 24 24" width="20" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 15 6-6 6 6" /></svg>
  </button>
  <button class="icon" title="Newer (Shift+Enter)" aria-label="Newer" disabled={!found?.length} onclick={() => go(-1)}>
    <svg viewBox="0 0 24 24" width="20" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6" /></svg>
  </button>
  <button class="icon" title="Close (Esc)" aria-label="Close search" onclick={onclose}>✕</button>
</div>

<style>
  .search {
    display: flex;
    align-items: center;
    gap: 4px;
    flex: none;
    padding: 8px 14px 8px 24px;
    background: var(--door);
    border-bottom: 1px solid var(--shelf);
  }
  .pill {
    flex: 1;
    margin-right: 6px;
  }
  .count {
    flex: none;
    font: 13px var(--name-font);
    color: var(--quiet);
  }
</style>
