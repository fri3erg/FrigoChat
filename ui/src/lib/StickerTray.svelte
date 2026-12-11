<script lang="ts">
  import { listStickers, type Sticker } from './api'
  import Panel from './Panel.svelte'
  import { attempt } from './session.svelte'
  import { stickerPicture } from './stickers'

  let { onpick }: { onpick: (hash: string) => void } = $props()

  const RECENT = 16
  let panel = $state<Panel>()
  let stickers = $state.raw<Sticker[] | null>(null)
  const recent = $derived((stickers ?? []).filter((s) => s.last_used).sort((a, b) => b.last_used - a.last_used).slice(0, RECENT))
  const groups = $derived([
    { name: 'Recent', stickers: recent },
    { name: 'Favourites', stickers: (stickers ?? []).filter((s) => s.favorite) },
  ])

  export async function show(button: HTMLElement) {
    panel?.show(button)
    stickers = (await attempt('Could not read the stickers', listStickers)) ?? stickers
  }

  /** Shows the picture once the sticker is in view, so that opening the tray doesn't download them all. */
  function picture(hash: string) {
    return (button: HTMLElement) => {
      const image = button.querySelector('img')!
      const watch = new IntersectionObserver(async ([entry]) => {
        if (!entry.isIntersecting || image.src) return
        try {
          image.src = await stickerPicture(hash)
        } catch {
          button.title = 'This sticker can’t be downloaded now'
        }
      })
      watch.observe(button)
      return () => watch.disconnect()
    }
  }

  function pick(button: HTMLElement, hash: string) {
    // Nobody should send what they can't see.
    if (!button.querySelector('img')?.naturalWidth) return
    panel?.close()
    onpick(hash)
  }
</script>

<Panel bind:this={panel} label="Stickers">
  <div class="scroller">
    {#if stickers && !stickers.length}
      <p>No stickers yet. Mark some as favourites on your phone and they appear here.</p>
    {/if}
    {#each groups as group (group.name)}
      {#if group.stickers.length}
        <h3>{group.name}</h3>
        <div class="grid">
          {#each group.stickers as { hash } (hash)}
            <button aria-label="Send sticker" onclick={(e) => pick(e.currentTarget, hash)} {@attach picture(hash)}>
              <img alt="" draggable="false" />
            </button>
          {/each}
        </div>
      {/if}
    {/each}
  </div>
</Panel>

<style>
  .scroller {
    flex: 1;
    min-height: 0;
    padding: 4px 12px 12px;
    overflow-y: auto;
  }
  h3 {
    margin: 0;
    padding: 10px 2px 6px;
    font: 600 13.5px var(--name-font);
    color: var(--quiet);
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 4px;
  }
  button {
    height: 82px;
    padding: 6px;
    border-radius: 10px;
  }
  button:hover,
  button:focus-visible {
    background: var(--open);
    outline: none;
  }
  img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: contain;
  }
  img:not([src]) {
    border-radius: 8px;
    background: var(--inside);
  }
  p {
    margin: 24px 12px;
    color: var(--quiet);
  }
</style>
