<script lang="ts">
  import { answerDesk, type Wanted } from './api'

  /** Questions wait for each other. */
  let questions = $state.raw<Wanted[]>([])
  const asked = $derived(questions[0])
  let box = $state<HTMLDialogElement>()
  let yes = false

  /** It was asked too long ago: the answer no longer counts. */
  export function expire(id: number) {
    if (asked?.id === id) box?.close()
    else questions = questions.filter((q) => q.id !== id)
  }

  export function ask(question: Wanted) {
    // Keys meant for another program must not reach a message box meanwhile. One shown already has them.
    if (!asked) (document.activeElement as HTMLElement | null)?.blur()
    questions = [...questions, question]
  }

  $effect(() => {
    if (!asked) return
    yes = false
    box?.showModal()
  })

  /** Closing it in any way but with Send means no. */
  function closed() {
    const { id } = asked
    answerDesk(id, yes ? 'yes' : 'no').catch(() => {})
    // Focus would go back to a message box, and keys meant for another program would land there.
    ;(document.activeElement as HTMLElement | null)?.blur()
    questions = questions.slice(1)
  }

  const fileName = (path: string) => path.split(/[\\/]/).pop()
</script>

<dialog bind:this={box} class="sheet" aria-labelledby="ask-to-send" onclose={closed}>
  {#if asked}
    <h2 id="ask-to-send">Send this to {asked.draft.name}?</h2>
    {#if asked.draft.text}<p class="text">{asked.draft.text}</p>{/if}
    {#if asked.draft.files.length}
      <ul>
        {#each asked.draft.files as file}<li title={file}>{fileName(file)}</li>{/each}
      </ul>
    {/if}
    <footer>
      <!-- First, so that a key pressed by chance doesn't send. -->
      <button onclick={() => box?.close()}>Don’t send</button>
      <button
        class="primary"
        onclick={() => {
          yes = true
          box?.close()
        }}>Send</button
      >
    </footer>
  {/if}
</dialog>

<style>
  dialog {
    width: 440px;
  }
  .text {
    max-height: 40vh;
    overflow-y: auto;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    color: var(--ink);
  }
  ul {
    max-height: 25vh;
    margin: 12px 0 20px;
    padding-left: 20px;
    overflow: auto;
  }
</style>
