<script lang="ts" module>
  import { downloadMedia as fetchAgain } from './api'
  import { session as connection } from './session.svelte'

  /** Messages whose file was fetched again since the app started. */
  const fetched = new Set<string>()
  /** The file is gone from this PC: fetched again, once. Kept here, as the message may be off screen by then. */
  function gone(chat: string, id: string) {
    const key = `${chat} ${id}`
    if (fetched.has(key) || !connection.connected) return
    fetched.add(key)
    fetchAgain(chat, id).catch(() => {})
  }
</script>

<script lang="ts">
  import { convertFileSrc } from '@tauri-apps/api/core'
  import { downloadMedia, type MessageView } from './api'
  import { heard, player } from './player.svelte'
  import { attempt, session } from './session.svelte'

  let { message }: { message: MessageView } = $props()

  const media = $derived(message.media!)
  const voice = $derived(message.kind.type === 'voice_note')
  const what = $derived(voice ? 'voice note' : 'audio')
  const src = $derived(media.state === 'ready' && media.local_path ? convertFileSrc(media.local_path) : null)
  /** What WhatsApp says, until the file itself is known. */
  const stated = $derived(message.kind.type === 'voice_note' ? message.kind.secs : 0)

  /** The shared player plays it, so it goes on when the message is scrolled away. */
  const key = $derived(`${message.chat} ${message.id}`)
  const now = $derived(heard(key))
  const paused = $derived(now.paused)
  const at = $derived(now.at)
  /** Play as soon as the download is done. */
  let wanted = $state(false)

  const total = $derived(now.length || stated)
  const size = (bytes: number) => (bytes < 1e6 ? `${Math.max(1, Math.round(bytes / 1e3))} KB` : `${(bytes / 1e6).toFixed(1)} MB`)
  const clock = (secs: number) => `${Math.floor(secs / 60)}:${String(Math.floor(secs % 60)).padStart(2, '0')}`

  $effect(() => {
    if (wanted && src) {
      wanted = false
      play(src)
    }
  })

  async function toggle() {
    if (!src) {
      if (media.state === 'downloading') return
      wanted = true
      const got = await attempt(`Could not download this ${what}`, () => downloadMedia(message.chat, message.id))
      if (got === undefined) wanted = false
      return
    }
    play(src)
  }

  function play(src: string) {
    const { chat, id } = message
    player.toggle(key, src, () => gone(chat, id))
  }

  function seek(e: Event) {
    if (src && total) player.seek(key, src, +(e.currentTarget as HTMLInputElement).value)
  }
</script>

<div class="player" class:voice>
  <button
    class="play"
    aria-label={paused ? `Play ${what}` : 'Pause'}
    title={media.state === 'failed' ? 'Download failed. Click to try again' : undefined}
    disabled={media.state === 'downloading'}
    onclick={toggle}
  >
    {#if media.state === 'downloading'}
      <svg viewBox="0 0 24 24" width="20" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round">
        <path d="M12 4a8 8 0 1 0 8 8"><animateTransform attributeName="transform" type="rotate" from="0 12 12" to="360 12 12" dur="0.9s" repeatCount="indefinite" /></path>
      </svg>
    {:else if paused}
      <svg viewBox="0 0 24 24" width="20" fill="currentColor"><path d="M8 5.5v13l10.5-6.5z" /></svg>
    {:else}
      <svg viewBox="0 0 24 24" width="20" fill="currentColor"><path d="M7 5h3.5v14H7zM13.5 5H17v14h-3.5z" /></svg>
    {/if}
  </button>
  <input
    type="range"
    aria-label="Position"
    min="0"
    max={total || 1}
    step="0.1"
    value={at}
    disabled={!src}
    style:--done="{total ? (at / total) * 100 : 0}%"
    oninput={seek}
  />
  <span class="time">{!total && !src ? size(media.size) : clock(paused && !at ? total : paused ? at : total - at)}</span>
</div>

<style>
  .player {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 270px;
    max-width: 100%;
    padding: 4px 2px;
  }
  .play {
    display: grid;
    place-items: center;
    flex: none;
    width: 38px;
    height: 38px;
    border-radius: 50%;
    background: var(--green);
    color: var(--on-green);
  }
  .play:disabled {
    opacity: 0.7;
  }
  input {
    flex: 1;
    min-width: 0;
    height: 4px;
    appearance: none;
    border-radius: 2px;
    background: linear-gradient(to right, var(--green-ink) var(--done), color-mix(in srgb, var(--ink) 20%, transparent) var(--done));
    cursor: pointer;
  }
  input:disabled {
    cursor: default;
  }
  input::-webkit-slider-thumb {
    appearance: none;
    width: 12px;
    height: 12px;
    border-radius: 50%;
    background: var(--green-ink);
  }
  .time {
    flex: none;
    min-width: 34px;
    color: var(--quiet);
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }
</style>
