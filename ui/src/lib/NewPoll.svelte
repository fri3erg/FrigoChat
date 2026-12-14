<script lang="ts">
  import { tick } from 'svelte'
  import { createPoll, type Jid } from './api'
  import { attempt } from './session.svelte'

  let { onsent }: { onsent: () => void } = $props()

  const MOST = 12
  let box = $state<HTMLDialogElement>()
  let chat = $state<Jid>('')
  let question = $state('')
  let options = $state<string[]>(['', ''])
  let multiple = $state(false)
  let sending = $state(false)

  const filled = $derived(options.map((o) => o.trim()).filter(Boolean))
  const ready = $derived(!!question.trim() && filled.length >= 2 && new Set(filled).size === filled.length && !sending)

  export async function show(to: Jid) {
    ;[chat, question, options, multiple] = [to, '', ['', ''], false]
    box?.showModal()
    await tick()
    box?.querySelector('input')?.focus()
  }

  /** A new empty field appears once the last one is used. */
  function typed(i: number) {
    if (i === options.length - 1 && options[i].trim() && options.length < MOST) options.push('')
  }

  async function send() {
    if (!ready) return
    sending = true
    const done = await attempt('Could not send the poll', () => createPoll(chat, question, filled, multiple))
    sending = false
    if (!done) return
    box?.close()
    onsent()
  }
</script>

<dialog bind:this={box} class="sheet new-poll" aria-labelledby="new-poll">
  <h2 id="new-poll">New poll</h2>
  <form
    onsubmit={(e) => {
      e.preventDefault()
      send()
    }}
  >
    <label>Question <input bind:value={question} maxlength="255" /></label>
    <fieldset>
      <legend>Options</legend>
      {#each options as _, i}
        <input bind:value={options[i]} placeholder="Option {i + 1}" maxlength="100" aria-label="Option {i + 1}" oninput={() => typed(i)} />
      {/each}
    </fieldset>
    <label class="several"><input type="checkbox" bind:checked={multiple} /> Allow several answers</label>
    <footer>
      <button type="button" onclick={() => box?.close()}>Cancel</button>
      <button class="primary" disabled={!ready}>{sending ? 'Sending…' : 'Send poll'}</button>
    </footer>
  </form>
</dialog>

<style>
  .new-poll {
    width: 420px;
  }
  .new-poll[open] {
    display: flex;
    flex-direction: column;
    max-height: calc(100vh - 40px);
  }
  form {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-height: 0;
    margin-top: 14px;
  }
  label {
    display: flex;
    flex-direction: column;
    gap: 6px;
    font-weight: 600;
  }
  fieldset {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-height: 0;
    margin: 0;
    padding: 0;
    border: 0;
    overflow-y: auto;
  }
  legend {
    margin-bottom: 6px;
    font-weight: 600;
  }
  input:not([type='checkbox']) {
    height: 36px;
    padding: 0 12px;
    border: 1px solid var(--shelf);
    border-radius: 8px;
    background: var(--inside);
    font-weight: 400;
    outline: none;
  }
  input:focus {
    border-color: var(--green-ink);
  }
  .several {
    flex-direction: row;
    align-items: center;
    font-weight: 400;
  }
  .several input {
    width: 17px;
    height: 17px;
    accent-color: var(--green);
  }
</style>
