<script lang="ts">
  import { onMount } from 'svelte'
  import { checkNow, listTodos, onTodosChanged, setTodoDue, setTodoState, type Todo, type Todos } from './api'
  import { dueDate, dueIn, dueKind } from './due'
  import { attempt, session } from './session.svelte'

  const CATEGORIES = [
    ['reminder', 'Reminders'],
    ['everyday', 'Everyday'],
    ['ESN', 'ESN'],
  ] as const
  const STATUS = { open: 'Open', probably_done: 'Probably done', done: 'Done', dismissed: 'Dismissed' } as const

  let got = $state.raw<Todos | null>(null)
  let checking = $state(false)
  let now = $state(Date.now())
  /** The to-do whose deadline is being set, and what is typed so far. */
  let editing = $state<number | null>(null)
  let day = $state('')
  let time = $state('')

  const todos = $derived(got?.todos ?? [])
  const open = $derived(todos.filter((t) => t.state === 'open'))
  const probably = $derived(todos.filter((t) => t.state === 'probably_done'))
  const closed = $derived(todos.filter((t) => t.state === 'done' || t.state === 'dismissed').sort((a, b) => b.changed - a.changed))
  const sections = $derived([
    { title: 'Check these', items: probably, closed: false },
    ...CATEGORIES.map(([category, title]) => ({ title, items: open.filter((t) => t.category === category), closed: false })),
    { title: 'Other', items: open.filter((t) => !CATEGORIES.some(([c]) => c === t.category)), closed: false },
    { title: 'Done lately', items: closed, closed: true },
  ].filter((s) => s.items.length))

  async function refresh() {
    got = (await attempt('Could not read the to-dos', listTodos)) ?? got
  }

  onMount(() => {
    refresh()
    const stop = onTodosChanged(refresh)
    // Keeps "overdue" and the next check right while the view stays open.
    const tick = setInterval(() => (now = Date.now()), 60_000)
    return () => {
      clearInterval(tick)
      stop.then((f) => f())
    }
  })

  async function set(todo: Todo, state: 'open' | 'done' | 'dismissed') {
    await attempt('Could not change the to-do', () => setTodoState(todo.id, state))
    await refresh()
  }

  function editDue(todo: Todo) {
    editing = todo.id
    ;[day, time] = todo.due ? [todo.due.split('T')[0], todo.due.split('T')[1] ?? ''] : [new Date(now).toLocaleDateString('sv'), '']
  }

  async function saveDue(todo: Todo, due: string | null) {
    await attempt('Could not change the deadline', () => setTodoDue(todo.id, due))
    editing = null
    await refresh()
  }

  async function check() {
    checking = true
    const said = await attempt('The check failed', checkNow)
    checking = false
    if (said === 'nothing new') session.tell('Nothing new in your chat')
    else if (said) session.tell('To-dos checked')
    await refresh()
  }

  const two = (n: number) => String(n).padStart(2, '0')
  const clock = (d: Date) => `${two(d.getHours())}:${two(d.getMinutes())}`
  const words = (d: Date) => d.toLocaleDateString('en-GB', { weekday: 'short', day: 'numeric', month: 'short' }).replace(',', '')
  const at = (ts: number) => {
    const d = new Date(ts * 1000)
    return `${words(d)} ${clock(d)}`
  }
  /** `HH:MM` today, with the day otherwise. */
  const when = (ts: number) => {
    const d = new Date(ts * 1000)
    return d.toDateString() === new Date(now).toDateString() ? clock(d) : `${words(d)} ${clock(d)}`
  }
  /** The due time as a date, at the end of the day when it has no time. */
  const dueText = (due: string) => {
    const d = dueDate(due)
    return due.includes('T') ? `${words(d)} ${clock(d)}` : words(d)
  }

  /** When the next check may run: it only does with something new, between 9 and 19. */
  const next = $derived.by(() => {
    if (!got) return ''
    if (!got.enabled || !got.here || got.every === 'never') return 'Checks are off on this PC'
    if (got.checking || checking) return 'Checking now…'
    const gap = got.every === 'hour' ? 55 : 115
    const at = new Date(Math.max(now, ((got.last_check ?? 0) + gap * 60) * 1000))
    if (at.getHours() >= 19) at.setDate(at.getDate() + 1)
    if (at.getHours() >= 19 || at.getHours() < 9) at.setHours(9, 0, 0, 0)
    return `Next check after ${clock(at)}, if you wrote something`
  })
</script>

<section class="board" aria-labelledby="board">
  <header>
    <div>
      <h1 id="board">To-dos</h1>
      <p class="summary">
        {open.length} open{#if probably.length}, {probably.length} to check{/if}
        {#if got?.last_check}<span>Last check {when(got.last_check)}</span>{/if}
        <span>{next}</span>
      </p>
    </div>
    <button class="primary" disabled={checking || got?.checking} onclick={check}>{checking ? 'Checking…' : 'Check now'}</button>
  </header>

  <div class="list">
    {#each sections as { title, items, closed } (title)}
      <section class:closed>
        <h2>{title}</h2>
        <ul>
          {#each items as todo (todo.id)}
            <li class={todo.state}>
              <div class="main">
                <span class="what">{todo.text}</span>
                {#if todo.state !== 'open'}<span class="status">{STATUS[todo.state]}</span>{/if}
              </div>
              <div class="meta">
                {#if todo.due}
                  {@const kind = closed ? 'later' : dueKind(todo.due, now)}
                  <span class="chip {kind}">{kind === 'overdue' ? 'Overdue' : 'Due'} {dueText(todo.due)}{#if !closed}<span class="left">{` (${dueIn(todo.due, now)})`}</span>{/if}</span>
                {/if}
                <span>Added {at(todo.created)}</span>
                {#if todo.state === 'done'}<span>Done {at(todo.changed)}</span>{/if}
                {#if todo.state === 'dismissed'}<span>Dismissed {at(todo.changed)}</span>{/if}
              </div>
              {#if todo.state === 'probably_done'}<p class="evidence">Probably done: {todo.evidence}</p>{/if}
              {#if editing === todo.id}
                <form class="due" onsubmit={(e) => (e.preventDefault(), saveDue(todo, time ? `${day}T${time}` : day))}>
                  <label>Deadline <input type="date" bind:value={day} required /></label>
                  <label>Time <input type="time" bind:value={time} /></label>
                  <button class="save" disabled={!day}>Save</button>
                  {#if todo.due}<button type="button" onclick={() => saveDue(todo, null)}>Remove</button>{/if}
                  <button type="button" onclick={() => (editing = null)}>Cancel</button>
                </form>
              {/if}
              <div class="acts">
                {#if closed}
                  <button onclick={() => set(todo, 'open')}>Reopen</button>
                {:else}
                  <button onclick={() => set(todo, 'done')}>Done</button>
                  <button onclick={() => editDue(todo)}>Deadline</button>
                  {#if todo.state === 'probably_done'}
                    <button onclick={() => set(todo, 'open')}>Not done</button>
                  {:else}
                    <button onclick={() => set(todo, 'dismissed')}>Dismiss</button>
                  {/if}
                {/if}
              </div>
            </li>
          {/each}
        </ul>
      </section>
    {:else}
      {#if got}<p class="empty">Nothing to do. Write in your own chat and the next check adds it.</p>{/if}
    {/each}
  </div>
</section>

<style>
  .board {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 28px 40px 20px;
    border-bottom: 1px solid var(--shelf);
  }
  h1 {
    margin: 0;
    font: 600 30px var(--name-font);
  }
  .summary {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 18px;
    margin: 6px 0 0;
    color: var(--quiet);
  }
  .list {
    flex: 1;
    overflow-y: auto;
    padding: 8px 40px 40px;
  }
  .list > section,
  .list > .empty {
    max-width: 820px;
  }
  h2 {
    margin: 26px 0 10px;
    color: var(--green-ink);
    font: 600 15px var(--name-font);
  }
  ul {
    display: grid;
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 4px 16px;
    padding: 12px 14px 12px 16px;
    border: 1px solid var(--shelf);
    border-left: 4px solid var(--green);
    border-radius: 10px;
    background: var(--hover);
  }
  .main {
    display: flex;
    align-items: baseline;
    gap: 12px;
    min-width: 0;
  }
  .what {
    font-size: 17px;
    overflow-wrap: anywhere;
  }
  .status {
    flex: none;
    padding: 1px 9px;
    border-radius: 999px;
    background: var(--open);
    color: var(--green-ink);
    font-size: 12px;
    font-weight: 600;
  }
  .meta {
    grid-column: 1;
    display: flex;
    flex-wrap: wrap;
    gap: 2px 16px;
    color: var(--quiet);
    font-size: 13px;
  }
  /* Deadlines as chips: red when past, amber when later today, quiet otherwise. */
  .chip {
    padding: 0 8px;
    border-radius: 10px;
    background: var(--shelf);
    color: var(--ink);
    font: 600 12.5px/20px var(--name-font);
    font-variant-numeric: tabular-nums;
  }
  .chip.overdue {
    background: light-dark(#fbe1de, #3d0f0c);
    color: var(--danger);
  }
  .chip.today {
    background: light-dark(#fdebc8, #3a2600);
    color: var(--amber);
  }
  .evidence {
    grid-column: 1;
    margin: 2px 0 0;
    color: var(--ink);
    font-size: 14px;
    font-style: italic;
    opacity: 0.8;
  }
  .acts {
    grid-row: 1 / span 3;
    grid-column: 2;
    display: flex;
    align-items: center;
    gap: 4px;
  }
  .acts button {
    padding: 6px 12px;
    border-radius: 8px;
    color: var(--green-ink);
    font-weight: 600;
  }
  .acts button:hover {
    background: var(--open);
  }
  .due {
    grid-column: 1;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 12px;
    margin-top: 6px;
    font-size: 14px;
  }
  .due label {
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--quiet);
  }
  .due input {
    padding: 5px 8px;
    border: 1px solid var(--shelf);
    border-radius: 8px;
    background: var(--door);
    color: var(--ink);
  }
  .due button {
    padding: 5px 12px;
    border-radius: 8px;
    color: var(--green-ink);
    font-weight: 600;
  }
  .due button:hover {
    background: var(--open);
  }
  .due .save {
    background: var(--open);
  }
  li.probably_done {
    border-left-color: #d8a93b;
  }
  li.probably_done .status {
    background: color-mix(in srgb, #d8a93b 18%, transparent);
    color: #e9bf5c;
  }
  .closed li {
    border-left-color: var(--shelf);
    opacity: 0.65;
  }
  .closed .what {
    text-decoration: line-through;
    text-decoration-color: var(--quiet);
  }
  .closed .status {
    background: var(--shelf);
    color: var(--quiet);
  }
  .empty {
    margin-top: 32px;
    color: var(--quiet);
    font-size: 17px;
  }
</style>
