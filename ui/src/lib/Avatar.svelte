<script module lang="ts">
  /** The same person always gets the same colour. */
  export function hue(jid: string) {
    let h = 0
    for (const c of jid) h = (h * 31 + c.charCodeAt(0)) % 9973
    return (h % 12) * 30
  }
</script>

<script lang="ts">
  import { loadPicture, pictures } from './pictures.svelte'

  let { jid, name, group }: { jid: string; name: string; group: boolean } = $props()
  const letter = $derived([...name].find((c) => /[\p{L}\p{N}]/u.test(c))?.toUpperCase() ?? '#')
  const picture = $derived(pictures[jid])

  // Not for chats that only pass by while scrolling.
  $effect(() => {
    const wanted = jid
    const timer = setTimeout(() => loadPicture(wanted), 200)
    return () => clearTimeout(timer)
  })
</script>

<span class="avatar" style:--hue={hue(jid)} aria-hidden="true">
  {#if picture}
    <img src={picture} alt="" draggable="false" />
  {:else if group}
    <svg viewBox="0 0 24 24" width="24" fill="currentColor">
      <circle cx="9" cy="8.5" r="3.5" />
      <path d="M2 19c0-3.6 3-5.8 7-5.8s7 2.2 7 5.8z" />
      <circle cx="17" cy="9.5" r="2.6" />
      <path d="M17.6 19H22c0-3.2-2-5-5-5.1-.4 0-.8 0-1.2.1 1.2 1.3 1.8 3 1.8 5z" />
    </svg>
  {:else}{letter}{/if}
</span>

<style>
  img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .avatar {
    overflow: hidden;
    display: grid;
    place-items: center;
    flex: none;
    width: 44px;
    height: 44px;
    border-radius: 50%;
    font: 600 18px var(--name-font);
    background: light-dark(hsl(var(--hue) 45% 88%), hsl(var(--hue) 28% 20%));
    color: light-dark(hsl(var(--hue) 55% 28%), hsl(var(--hue) 50% 76%));
  }
</style>
