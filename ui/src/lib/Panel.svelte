<script lang="ts">
  import { tick, type Snippet } from 'svelte'

  interface Props {
    label: string
    children: Snippet
    onclose?: () => void
  }
  let { label, children, onclose }: Props = $props()

  const [WIDTH, HEIGHT, GAP] = [372, 420, 8]
  let box = $state<HTMLDialogElement>()
  let open = $state(false)
  let at = $state({ left: 0, top: 0 })

  /** Opens above a button, or below it where there is no room. */
  export async function show(button: HTMLElement) {
    const { left, top, bottom } = button.getBoundingClientRect()
    const fit = (value: number, size: number, room: number) => Math.max(GAP, Math.min(value, room - size - GAP))
    const above = top - HEIGHT - GAP
    at = { left: fit(left, WIDTH, innerWidth), top: above >= GAP ? above : fit(bottom + GAP, HEIGHT, innerHeight) }
    open = true
    // What is inside must be there to get the focus.
    await tick()
    box?.showModal()
  }
  export function close() {
    box?.close()
  }
</script>

<!-- Keys reach what is inside; a click on the dialog itself is a click outside the panel. -->
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<dialog
  bind:this={box}
  aria-label={label}
  style:left="{at.left}px"
  style:top="{at.top}px"
  style:width="{WIDTH}px"
  style:height="{HEIGHT}px"
  onclick={(e) => e.target === box && close()}
  onclose={() => {
    open = false
    onclose?.()
  }}
>
  {#if open}<div class="inside">{@render children()}</div>{/if}
</dialog>

<style>
  dialog {
    position: fixed;
    margin: 0;
    padding: 0;
    max-width: calc(100vw - 16px);
    max-height: calc(100vh - 16px);
    border: 1px solid var(--shelf);
    border-radius: 14px;
    background: var(--door);
    color: var(--ink);
    box-shadow: 0 8px 28px rgb(5 20 15 / 0.35);
    overflow: hidden;
    user-select: none;
  }
  dialog::backdrop {
    background: none;
  }
  .inside {
    display: flex;
    flex-direction: column;
    height: 100%;
  }
</style>
