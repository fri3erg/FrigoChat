<script module lang="ts">
  export interface Asked {
    title: string
    text: string
    /** What the button that goes ahead says. */
    action: string
    act: () => void
  }
</script>

<script lang="ts">
  let asked = $state.raw<Asked | null>(null)
  let box = $state<HTMLDialogElement>()

  export function ask(question: Asked) {
    asked = question
    box?.showModal()
  }
</script>

<dialog bind:this={box} class="sheet" aria-labelledby="question">
  <h2 id="question">{asked?.title}</h2>
  <p>{asked?.text}</p>
  <footer>
    <button onclick={() => box?.close()}>Cancel</button>
    <button
      class="primary"
      onclick={() => {
        box?.close()
        asked?.act()
      }}>{asked?.action}</button
    >
  </footer>
</dialog>
