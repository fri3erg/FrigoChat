<script lang="ts">
  import { convertFileSrc } from '@tauri-apps/api/core'
  import { onMount } from 'svelte'
  import { downloadMedia, getGallery, getMessage, openMedia, type Jid, type MessageView } from './api'
  import { attempt, session } from './session.svelte'
  import { longDate, monthLabel } from './time'

  interface Props {
    chat: Jid
    onview: (src: string) => void
    /** Goes to the message in the chat. */
    ongo: (message: MessageView) => void
    onclose: () => void
  }
  let { chat, onview, ongo, onclose }: Props = $props()

  let shown = $state<'pictures' | 'files'>('pictures')
  let items = $state.raw<MessageView[] | null>(null)

  $effect(() => {
    const wanted = shown
    items = null
    attempt('Could not read the media of this chat', () => getGallery(chat, wanted)).then((found) => {
      if (wanted === shown) items = found ?? []
    })
  })

  const months = $derived.by(() => {
    const all: { name: string; items: MessageView[] }[] = []
    for (const item of items ?? []) {
      const name = monthLabel(item.ts)
      if (all.at(-1)?.name !== name) all.push({ name, items: [] })
      all.at(-1)!.items.push(item)
    }
    return all
  })

  /** A message changed: perhaps its file has arrived. */
  export async function update(id: string) {
    if (!items?.some((m) => m.id === id)) return
    const fresh = await getMessage(chat, id).catch(() => null)
    if (fresh) items = items?.map((m) => (m.id === id ? fresh : m)) ?? null
  }

  const src = (m: MessageView) => (m.media?.state === 'ready' && m.media.local_path ? convertFileSrc(m.media.local_path) : null)

  function open(m: MessageView) {
    const picture = src(m)
    if (m.kind.type === 'image' && picture) onview(picture)
    else if (m.kind.type === 'image') attempt('Could not download this photo', () => downloadMedia(chat, m.id))
    else attempt('Could not open this file', () => openMedia(chat, m.id))
  }

  let scroller = $state<HTMLDivElement>()
  /** Photos are downloaded when they come into view, and not while scrolling past. */
  function fetchInView(m: MessageView) {
    return (tile: HTMLElement) => {
      if (m.kind.type !== 'image' || m.media?.state !== 'not_downloaded') return
      let timer: ReturnType<typeof setTimeout>
      const watch = new IntersectionObserver(([entry]) => {
        clearTimeout(timer)
        if (!entry.isIntersecting || !session.connected) return
        timer = setTimeout(() => {
          watch.disconnect()
          downloadMedia(chat, m.id).catch(() => {})
        }, 400)
      })
      watch.observe(tile)
      return () => {
        clearTimeout(timer)
        watch.disconnect()
      }
    }
  }

  onMount(() => scroller?.focus())
</script>

{#snippet goTo(m: MessageView)}
  <button class="go" title="Show in the chat" aria-label="Show in the chat" onclick={() => ongo(m)}>
    <svg viewBox="0 0 24 24" width="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
      <path d="M4 5h16v11H11l-5 4v-4H4z" />
    </svg>
  </button>
{/snippet}

<section aria-label="Media of this chat">
  <header>
    <button class="icon" title="Back to the chat (Esc)" aria-label="Back to the chat" onclick={onclose}>
      <svg viewBox="0 0 24 24" width="22" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M19 12H5m6-6-6 6 6 6" /></svg>
    </button>
    <button class="tab" aria-pressed={shown === 'pictures'} onclick={() => (shown = 'pictures')}>Photos and videos</button>
    <button class="tab" aria-pressed={shown === 'files'} onclick={() => (shown = 'files')}>Files</button>
  </header>
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
  <div class="scroller" bind:this={scroller} tabindex="0">
    {#if items && !items.length}
      <p>No {shown === 'pictures' ? 'photos or videos' : 'files'} in this chat on this PC.</p>
    {/if}
    {#each months as month (month.name)}
      <h2>{month.name}</h2>
      {#if shown === 'pictures'}
        <div class="grid">
          {#each month.items as m (m.id)}
            <div class="tile" {@attach fetchInView(m)}>
              <button class="picture" title="{m.from_me ? 'You' : m.sender_name}, {longDate(m.ts)}" onclick={() => open(m)}>
                {#if m.kind.type === 'image' && src(m)}
                  <img src={src(m)} alt="" loading="lazy" decoding="async" />
                {:else if m.media?.state === 'downloading'}
                  <span>Downloading…</span>
                {:else if m.kind.type === 'video'}
                  <svg viewBox="0 0 24 24" width="34" fill="currentColor" role="img" aria-label="Video"><path d="M8 5.5v13l11-6.5z" /></svg>
                {:else if m.media?.state === 'failed'}
                  <span>Could not download</span>
                {/if}
              </button>
              {@render goTo(m)}
            </div>
          {/each}
        </div>
      {:else}
        {#each month.items as m (m.id)}
          <div class="file">
            <button onclick={() => open(m)}>
              <strong class="clip">{m.kind.type === 'document' ? m.kind.file_name || 'File' : ''}</strong>
              <small>{m.media?.state === 'downloading' ? 'Downloading…' : `${m.from_me ? 'You' : m.sender_name}, ${longDate(m.ts)}`}</small>
            </button>
            {@render goTo(m)}
          </div>
        {/each}
      {/if}
    {/each}
  </div>
</section>

<style>
  section {
    position: absolute;
    inset: 0;
    z-index: 2;
    display: flex;
    flex-direction: column;
    background: var(--inside);
  }
  header {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: none;
    height: 60px;
    padding: 0 16px;
    border-bottom: 1px solid var(--shelf);
    background: var(--door);
  }
  .tab {
    padding: 7px 14px;
    border-radius: 18px;
    font: 500 15px var(--name-font);
    color: var(--quiet);
  }
  .tab:hover {
    background: var(--hover);
  }
  .tab[aria-pressed='true'] {
    background: var(--open);
    color: var(--ink);
  }
  .scroller {
    flex: 1;
    min-height: 0;
    padding: 0 20px 20px;
    overflow-y: auto;
    outline: none;
  }
  h2 {
    margin: 0;
    padding: 18px 2px 8px;
    font: 600 15px var(--name-font);
    color: var(--quiet);
  }
  p {
    margin: 40px 0;
    text-align: center;
    color: var(--quiet);
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(130px, 1fr));
    gap: 4px;
  }
  .tile {
    position: relative;
    aspect-ratio: 1;
    content-visibility: auto;
  }
  .picture {
    display: grid;
    place-items: center;
    width: 100%;
    height: 100%;
    border-radius: 6px;
    background: var(--theirs);
    color: var(--quiet);
    font-size: 13px;
    text-align: center;
    overflow: hidden;
  }
  .picture img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .go {
    display: grid;
    place-items: center;
    flex: none;
    width: 30px;
    height: 30px;
    border-radius: 50%;
    background: var(--door);
    color: var(--ink);
    opacity: 0;
  }
  .tile .go {
    position: absolute;
    right: 6px;
    bottom: 6px;
  }
  .tile:hover .go,
  .file:hover .go,
  .go:focus-visible {
    opacity: 1;
  }
  .file {
    display: flex;
    align-items: center;
    padding: 0 10px;
    border-radius: 8px;
  }
  .file:hover {
    background: var(--hover);
  }
  .file > button:first-child {
    display: grid;
    flex: 1;
    min-width: 0;
    padding: 9px 4px;
  }
  .file strong {
    font-weight: 500;
  }
  .file small {
    color: var(--quiet);
  }
</style>
