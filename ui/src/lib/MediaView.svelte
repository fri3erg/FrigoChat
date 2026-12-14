<script lang="ts">
  import { convertFileSrc } from '@tauri-apps/api/core'
  import { onMount } from 'svelte'
  import { downloadMedia, openMedia, type MessageView } from './api'
  import AudioPlayer from './AudioPlayer.svelte'
  import { attempt, session } from './session.svelte'

  interface Props {
    message: MessageView
    onview: (src: string) => void
    /** The size on screen changed. */
    onsize: () => void
  }
  let { message, onview, onsize }: Props = $props()

  const AUTOMATIC_BYTES = 5 * 1024 * 1024
  const media = $derived(message.media!)
  const kind = $derived(message.kind)
  const src = $derived(media.state === 'ready' && media.local_path ? convertFileSrc(media.local_path) : null)
  const picture = $derived(kind.type === 'image' || kind.type === 'sticker')
  const name = $derived(kind.type === 'image' ? 'photo' : kind.type)

  const get = () => downloadMedia(message.chat, message.id)

  onMount(() => {
    // Not while scrolling past.
    const timer = setTimeout(() => {
      const small = media.size <= AUTOMATIC_BYTES
      if (picture && small && session.connected && media.state === 'not_downloaded') get().catch(() => {})
    }, 300)
    return () => clearTimeout(timer)
  })

  let fetchedAgain = false
  /** The file is gone from this PC. */
  function gone() {
    if (fetchedAgain || !session.connected) return
    fetchedAgain = true
    get().catch(() => {})
  }

  function size(bytes: number) {
    return bytes < 1e6 ? `${Math.max(1, Math.round(bytes / 1e3))} KB` : `${(bytes / 1e6).toFixed(1)} MB`
  }
</script>

{#if kind.type === 'voice_note' || kind.type === 'audio'}
  <AudioPlayer {message} />
{:else if kind.type === 'document'}
  <button
    class="file"
    disabled={media.state === 'downloading'}
    onclick={() => attempt('Could not open this file', () => openMedia(message.chat, message.id))}
  >
    <svg viewBox="0 0 24 24" width="28" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round">
      <path d="M6 2.5h8l5 5v14H6zM14 2.5v5h5" />
    </svg>
    <span class="clip">{kind.file_name || 'File'}</span>
    <small>
      {#if media.state === 'downloading'}Downloading…
      {:else if media.state === 'failed'}Download failed. Click to try again
      {:else}{size(media.size)}{/if}
    </small>
  </button>
{:else if src && kind.type === 'sticker'}
  <img class="sticker" {src} alt="Sticker" onload={onsize} onerror={gone} />
{:else if src && picture}
  <button class="picture" aria-label="Open photo" onclick={() => onview(src)}>
    <img {src} alt="" onload={onsize} onerror={gone} />
  </button>
{:else if src}
  <!-- svelte-ignore a11y_media_has_caption -->
  <video {src} controls preload="metadata" onloadedmetadata={onsize} onerror={gone}></video>
{:else}
  <button
    class="waiting"
    class:sticker={kind.type === 'sticker'}
    disabled={media.state === 'downloading'}
    onclick={() => attempt(`Could not download this ${name}`, get)}
  >
    {#if media.state === 'downloading'}Downloading…
    {:else if media.state === 'failed'}Download failed. Click to try again
    {:else}Download {name} ({size(media.size)}){/if}
  </button>
{/if}

<style>
  .picture {
    display: block;
  }
  .picture img,
  video {
    display: block;
    max-width: min(330px, 100%);
    max-height: 330px;
    min-height: 60px;
    border-radius: 7px;
  }
  .sticker {
    display: block;
    width: 160px;
    height: 160px;
    object-fit: contain;
  }
  .waiting {
    display: grid;
    place-items: center;
    width: 260px;
    max-width: 100%;
    height: 160px;
    padding: 16px;
    border-radius: 7px;
    text-align: center;
    background: var(--inside);
    color: var(--quiet);
  }
  .waiting.sticker {
    width: 160px;
  }
  .file {
    display: grid;
    grid-template: 'icon name' auto 'icon size' auto / 28px 1fr;
    align-items: center;
    gap: 0 10px;
    width: 290px;
    max-width: 100%;
    padding: 8px 10px;
    border-radius: 7px;
    background: color-mix(in srgb, var(--ink) 7%, transparent);
  }
  .file svg {
    grid-area: icon;
  }
  .file small {
    grid-area: size;
    color: var(--quiet);
  }
</style>
