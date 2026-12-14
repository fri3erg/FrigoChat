<script module lang="ts">
  export interface Item {
    label: string
    act: () => void
  }
</script>

<script lang="ts">
  import { tick } from 'svelte'

  let items = $state.raw<Item[]>([])
  let at = $state({ x: 0, y: 0 })
  let box = $state<HTMLDialogElement>()
  /** Where it is drawn: moved inside the window once its size is known. */
  let place = $state({ x: 0, y: 0 })

  /** Opens the menu where the mouse is, or below what was clicked. */
  export function show(e: MouseEvent, entries: Item[]) {
    e.preventDefault()
    const { left, bottom } = (e.currentTarget as HTMLElement).getBoundingClientRect()
    const mouse = e.type === 'contextmenu' && e.button === 2
    at = mouse ? { x: e.clientX, y: e.clientY } : { x: left, y: bottom }
    items = entries
    open()
  }

  /** Opens it again in the same place, for a choice within a choice. */
  export function next(entries: Item[]) {
    items = entries
    open()
  }

  /** Opens it inside the window, once its entries give it its size. */
  async function open() {
    place = at
    box?.showModal()
    await tick()
    const size = box?.getBoundingClientRect()
    if (!size) return
    const inside = (from: number, length: number, room: number) => Math.max(8, Math.min(from, room - length - 8))
    place = { x: inside(at.x, size.width, innerWidth), y: inside(at.y, size.height, innerHeight) }
  }

  function choose(item: Item) {
    box?.close()
    item.act()
  }

  function keydown(e: KeyboardEvent) {
    const step = { ArrowDown: 1, ArrowUp: -1 }[e.key]
    if (!step || !box) return
    e.preventDefault()
    const buttons = [...box.querySelectorAll('button')]
    const now = buttons.indexOf(document.activeElement as HTMLButtonElement)
    buttons[(now + step + buttons.length) % buttons.length].focus()
  }
</script>

<!-- Keys reach the buttons; a click on the dialog itself is a click outside the menu. -->
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<dialog
  bind:this={box}
  class="menu"
  aria-label="Menu"
  style:left="{place.x}px"
  style:top="{place.y}px"
  onclick={(e) => e.target === box && box.close()}
  oncontextmenu={(e) => {
    e.preventDefault()
    box?.close()
  }}
  onkeydown={keydown}
>
  {#each items as item}
    <button onclick={() => choose(item)}>{item.label}</button>
  {/each}
</dialog>

<style>
  .menu {
    position: fixed;
    margin: 0;
    padding: 0;
    width: max-content;
    min-width: 180px;
    border: 1px solid var(--shelf);
    border-radius: 10px;
    background: var(--door);
    color: var(--ink);
    box-shadow: 0 6px 20px rgb(5 20 15 / 0.3);
    overflow: hidden;
  }
  .menu::backdrop {
    background: none;
  }
  button {
    display: block;
    width: 100%;
    padding: 10px 16px;
  }
  button:hover,
  button:focus-visible {
    background: var(--open);
    outline: none;
  }
</style>
