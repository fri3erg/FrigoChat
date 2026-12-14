<script lang="ts">
  import { onMount } from 'svelte'
  import { checkNow, listTodos, onTodosChanged, setTodoState, type Todo } from './api'
  import { attempt, session } from './session.svelte'

  const SECTIONS = [
    ['reminder', 'Reminders'],
    ['everyday', 'Everyday'],
    ['ESN', 'ESN'],
  ] as const

  let box = $state<HTMLDialogElement>()
  let todos = $state.raw<Todo[]>([])
  let lastCheck = $state<number | null>(null)
  let checking = $state(false)

  const sections = $derived.by(() => {
    const known = SECTIONS.map(([category, title]) => ({ title, items: todos.filter((t) => t.category === category) }))
    const other = todos.filter((t) => !SECTIONS.some(([c]) => c === t.category))
    return [...known, { title: 'Other', items: other }].filter((s) => s.items.length)
  })

  export function show() {
    box?.showModal()
    refresh()
  }

  async function refresh() {
    const got = await attempt('Could not read the to-dos', listTodos)
    if (got) [todos, lastCheck] = [got.todos, got.last_check]
  }

  onMount(() => {
    const stop = onTodosChanged(() => box?.open && refresh())
    return () => void stop.then((f) => f())
  })

  async function set(todo: Todo, state: 'open' | 'done' | 'dismissed') {
    await attempt('Could not change the to-do', () => setTodoState(todo.id, state))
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
  /** `Mon 15 Dec 18:00`, or without the time. */
  function due(text: string) {
    const [day, time] = text.split('T')
    const [y, m, d] = day.split('-').map(Number)
    const date = new Date(y, m - 1, d)
    const words = date.toLocaleDateString('en-GB', { weekday: 'short', day: 'numeric', month: 'short' }).replace(',', '')
    return time ? `${words} ${time}` : words
  }
  const at = (ts: number) => {
    const d = new Date(ts * 1000)
    return `${two(d.getHours())}:${two(d.getMinutes())}`
  }
</script>

<dialog bind:this={box} class="sheet todos" aria-labelledby="todos">
  <h2 id="todos">To-dos</h2>
  <div class="list">
    {#each sections as { title, items } (title)}
      <h3>{title}</h3>
      <ul>
        {#each items as todo (todo.id)}
          <li class:probably={todo.state === 'probably_done'}>
            <div class="what">
              <span>{todo.text}</span>
              {#if todo.due}<time>{due(todo.due)}</time>{/if}
              {#if todo.state === 'probably_done'}<small>Probably done: {todo.evidence}</small>{/if}
            </div>
            <div class="acts">
              <button onclick={() => set(todo, 'done')}>Done</button>
              {#if todo.state === 'probably_done'}
                <button onclick={() => set(todo, 'open')}>Not done</button>
              {:else}
                <button onclick={() => set(todo, 'dismissed')}>Dismiss</button>
              {/if}
            </div>
          </li>
        {/each}
      </ul>
    {:else}
      <p>Nothing to do. Write in your own chat and the next check adds it.</p>
    {/each}
  </div>
  <footer>
    <span class="last">{lastCheck ? `Last check ${at(lastCheck)}` : 'No check yet'}</span>
    <button disabled={checking} onclick={check}>{checking ? 'Checking…' : 'Check now'}</button>
    <button class="primary" onclick={() => box?.close()}>Close</button>
  </footer>
</dialog>

<style>
  .todos {
    width: 460px;
  }
  .todos[open] {
    display: flex;
    flex-direction: column;
    max-height: calc(100vh - 40px);
  }
  .list {
    flex: 1;
    min-height: 120px;
    margin: 8px 0 16px;
    overflow-y: auto;
  }
  h3 {
    margin: 16px 0 6px;
    color: var(--green-ink);
    font-size: 13px;
    font-weight: 600;
  }
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px 0 8px 12px;
    border-left: 3px solid var(--green);
    margin: 4px 0;
  }
  li.probably {
    border-left-style: dashed;
  }
  li.probably .what span {
    color: var(--quiet);
  }
  .what {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  time,
  small {
    color: var(--quiet);
    font-size: 13px;
  }
  small {
    font-style: italic;
  }
  .acts {
    display: flex;
    flex: none;
    gap: 4px;
  }
  .acts button {
    padding: 4px 10px;
    border-radius: 6px;
    color: var(--green-ink);
    font-weight: 600;
  }
  .acts button:hover {
    background: var(--hover);
  }
  .last {
    flex: 1;
    color: var(--quiet);
    font-size: 13px;
  }
</style>
