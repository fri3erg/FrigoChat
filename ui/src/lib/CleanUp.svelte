<script lang="ts">
  import { SvelteSet } from 'svelte/reactivity'
  import type { Chat, Jid } from './api'
  import { oldChats, silentGroups } from './cleanup'
  import { job, runJob, stopJob, type Task } from './job.svelte'
  import { session } from './session.svelte'
  import { longDate, unixNow } from './time'

  let { chats }: { chats: Chat[] } = $props()

  let box = $state<HTMLDialogElement>()
  let task = $state<Task>('archive')
  let now = $state(0)
  /** What the user changed. Chats to archive are ticked at first, and groups to leave are not: that can't be undone. */
  const changed = new SvelteSet<string>()
  const key = (jid: Jid) => `${task} ${jid}`
  const ticked = (jid: Jid) => changed.has(key(jid)) !== (task === 'archive')

  const found = $derived({ archive: oldChats(chats, now), leave: silentGroups(chats, now) })
  const listed = $derived([...found[task]].sort((a, b) => a.last_ts - b.last_ts))
  const chosen = $derived(listed.filter((c) => ticked(c.jid)))

  export function show() {
    now = unixNow()
    changed.clear()
    box?.showModal()
  }

  const count = (n: number, thing: string) => `${n} ${thing}${n === 1 ? '' : 's'}`

  function toggle(jid: Jid) {
    if (!changed.delete(key(jid))) changed.add(key(jid))
  }
  function toggleAll() {
    const all = chosen.length === listed.length
    for (const c of listed) if (ticked(c.jid) === all) toggle(c.jid)
  }
</script>

<dialog bind:this={box} class="sheet cleanup" aria-labelledby="cleanup">
  <h2 id="cleanup">Clean up old chats</h2>
  {#if job.task}
    <p>
      {job.task === 'archive' ? 'Archived' : 'Left'}
      {job.done} of {job.total}. This goes slowly on purpose, so that WhatsApp does not block your account. You can close this and go on
      chatting, but keep FrigoChat open.
    </p>
    <progress value={job.done} max={job.total}></progress>
    <footer>
      <button onclick={stopJob}>Stop</button>
      <button class="primary" onclick={() => box?.close()}>Close</button>
    </footer>
  {:else}
    <div class="tabs">
      <button aria-pressed={task === 'archive'} onclick={() => (task = 'archive')}>Archive ({found.archive.length})</button>
      <button aria-pressed={task === 'leave'} onclick={() => (task = 'leave')}>Leave groups ({found.leave.length})</button>
    </div>
    <p>
      {#if task === 'archive'}
        Nothing was written in these for over a year. Archiving hides them here and on your phone; you can undo it at any time.
      {:else}
        Nothing was written in these groups for over two years. Leaving can’t be undone, and other members can see that you left.
        Tick the ones to leave.
      {/if}
    </p>
    {#if listed.length}
      <label class="all">
        <input type="checkbox" checked={chosen.length === listed.length} indeterminate={chosen.length > 0 && chosen.length < listed.length} onchange={toggleAll} />
        All
      </label>
      <ul>
        {#each listed as chat (chat.jid)}
          <li>
            <label>
              <input type="checkbox" checked={ticked(chat.jid)} onchange={() => toggle(chat.jid)} />
              <span class="clip">{chat.name}</span>
              <time>{longDate(chat.last_ts)}</time>
            </label>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="none">Nothing to {task === 'archive' ? 'archive' : 'leave'}.</p>
    {/if}
    <footer>
      <button onclick={() => box?.close()}>Cancel</button>
      <button class="primary" disabled={!chosen.length || !session.connected} onclick={() => runJob(task, chosen.map((c) => c.jid))}>
        {task === 'archive' ? `Archive ${count(chosen.length, 'chat')}` : `Leave ${count(chosen.length, 'group')}`}
      </button>
    </footer>
  {/if}
</dialog>

<style>
  .cleanup {
    width: 520px;
  }
  .tabs {
    display: flex;
    gap: 8px;
    margin-top: 16px;
  }
  .tabs button {
    padding: 7px 14px;
    border: 1px solid var(--shelf);
    border-radius: 8px;
    font-family: var(--name-font);
  }
  .tabs [aria-pressed='true'] {
    border-color: var(--green-ink);
    background: var(--open);
  }
  label {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 7px 12px;
    cursor: pointer;
  }
  input {
    flex: none;
    width: 17px;
    height: 17px;
    accent-color: var(--green);
  }
  .all {
    border-bottom: 1px solid var(--shelf);
  }
  ul {
    max-height: 42vh;
    margin: 0 0 20px;
    padding: 0;
    overflow-y: auto;
    list-style: none;
  }
  li label:hover {
    background: var(--hover);
  }
  time {
    margin-left: auto;
    white-space: nowrap;
    font: 13px var(--name-font);
    color: var(--quiet);
  }
  .none {
    margin: 32px 0;
    text-align: center;
  }
  progress {
    width: 100%;
    margin-bottom: 20px;
    accent-color: var(--green);
  }
</style>
