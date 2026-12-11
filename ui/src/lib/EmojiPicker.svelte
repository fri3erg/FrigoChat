<script lang="ts">
  import { emojiUsed, getEmojiRecents } from './api'
  import { plain, searchEmojis, type Emoji, type Group } from './emojis'
  import Panel from './Panel.svelte'

  let panel = $state<Panel>()
  let groups = $state.raw<Group[]>([])
  let recents = $state.raw<Emoji[]>([])
  let search = $state('')
  let scroller = $state<HTMLDivElement>()
  let picked: (emoji: string) => void
  let once = false
  let closed: (() => void) | undefined

  const shown = $derived.by((): Group[] => {
    if (plain(search).trim()) return [{ name: 'Found', emojis: searchEmojis(groups, search) }]
    return recents.length ? [{ name: 'Recent', emojis: recents }, ...groups] : groups
  })

  interface Options {
    /** Closes after one emoji. */
    once?: boolean
    onclose?: () => void
  }
  export async function show(button: HTMLElement, onpick: (emoji: string) => void, options: Options = {}) {
    picked = onpick
    once = !!options.once
    closed = options.onclose
    search = ''
    panel?.show(button)
    if (!groups.length) groups = (await import('./emojis.json')).default as unknown as Group[]
    const names = new Map(groups.flatMap((g) => g.emojis).map((e) => [e[0], e]))
    const last = await getEmojiRecents().catch(() => [])
    recents = last.map((e) => names.get(e) ?? [e, e, ''])
  }

  function pick(emoji: string) {
    // The recents on screen stay as they are, or the next click could hit another emoji.
    emojiUsed(emoji).catch(() => {})
    if (once) panel?.close()
    picked(emoji)
  }

  function keydown(e: KeyboardEvent) {
    const all = [...(scroller?.querySelectorAll<HTMLElement>('.grid button') ?? [])]
    const now = all.indexOf(document.activeElement as HTMLElement)
    if (now < 0) {
      if (e.key === 'ArrowDown') all[0]?.focus()
      else if (e.key === 'Enter' && search.trim()) all[0]?.click()
      else return
      return e.preventDefault()
    }
    let next = { ArrowRight: now + 1, ArrowLeft: now - 1 }[e.key]
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      // The nearest one in the next line, which may belong to another group.
      const here = all[now].getBoundingClientRect()
      const step = e.key === 'ArrowDown' ? 1 : -1
      for (let i = now + step, line: number | null = null; all[i]; i += step) {
        const { left, top } = all[i].getBoundingClientRect()
        if (top === here.top) continue
        if (line !== null && top !== line) break
        line = top
        if (next === undefined || Math.abs(left - here.left) < Math.abs(all[next].getBoundingClientRect().left - here.left)) next = i
      }
      if (next === undefined && step < 0) document.getElementById('emoji-search')?.focus()
    } else if (next === undefined) return
    e.preventDefault()
    if (next !== undefined) all[next]?.focus()
  }

  function jump(name: string) {
    search = ''
    // After the groups are back on screen.
    setTimeout(() => scroller?.querySelector(`[data-group="${name}"]`)?.scrollIntoView())
  }
</script>

<Panel bind:this={panel} label="Emojis" onclose={() => closed?.()}>
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="picker" onkeydown={keydown}>
    <!-- svelte-ignore a11y_autofocus -->
    <input id="emoji-search" type="search" bind:value={search} placeholder="Search emojis" aria-label="Search emojis" spellcheck="false" autofocus />
    <div class="groups">
      {#each groups as group}
        <button tabindex="-1" title={group.name} aria-label={group.name} onclick={() => jump(group.name)}>{group.emojis[0][0]}</button>
      {/each}
    </div>
    <div class="scroller" bind:this={scroller}>
      {#each shown as group (group.name)}
        <section data-group={group.name}>
          <h3>{group.name}</h3>
          <div class="grid">
            {#each group.emojis as [emoji, name] (emoji)}
              <button tabindex="-1" title={name} aria-label={name} onclick={() => pick(emoji)}>{emoji}</button>
            {:else}
              <p>No emoji matches “{search}”.</p>
            {/each}
          </div>
        </section>
      {/each}
    </div>
  </div>
</Panel>

<style>
  .picker {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
  }
  input {
    flex: none;
    height: 36px;
    margin: 12px 12px 6px;
    padding: 0 12px;
    border: 1px solid transparent;
    border-radius: 8px;
    background: var(--inside);
    outline: none;
  }
  input:focus {
    border-color: var(--green-ink);
  }
  input::placeholder {
    color: var(--quiet);
    opacity: 1;
  }
  .groups {
    display: flex;
    justify-content: space-between;
    flex: none;
    padding: 0 12px 4px;
    border-bottom: 1px solid var(--shelf);
  }
  button {
    display: grid;
    place-items: center;
    border-radius: 8px;
    font-family: 'Segoe UI Emoji', sans-serif;
  }
  button:hover,
  button:focus-visible {
    background: var(--open);
    outline: none;
  }
  .groups button {
    width: 34px;
    height: 32px;
    font-size: 18px;
  }
  .scroller {
    flex: 1;
    min-height: 0;
    padding: 0 12px 12px;
    overflow-y: auto;
  }
  /* Draws only the groups on screen. */
  section {
    content-visibility: auto;
    contain-intrinsic-size: auto 900px;
  }
  h3 {
    margin: 0;
    padding: 10px 2px 4px;
    font: 600 13.5px var(--name-font);
    color: var(--quiet);
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(8, 1fr);
  }
  .grid button {
    height: 40px;
    font-size: 25px;
    line-height: 1;
  }
  .grid p {
    grid-column: 1 / -1;
    color: var(--quiet);
    overflow-wrap: anywhere;
  }
</style>
