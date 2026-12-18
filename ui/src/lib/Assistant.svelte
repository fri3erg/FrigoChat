<script lang="ts">
  import { addToClaude, claudeRunning, forgetDevice, getActivity, stopClaude, getAssistant, getLinks, setAssistant, trustedDevices, type Activity, type Assistant, type Every, type Links, type TrustedDevice } from './api'
  import { attempt } from './session.svelte'
  import { listTime } from './time'

  const PROGRAMS = [
    { target: 'code', name: 'Claude Code', after: 'Added. Start a new chat in Claude Code to use it.' },
    { target: 'desktop', name: 'Claude Desktop', after: 'Added. Open Claude Desktop again to use it.' },
  ] as const

  let box = $state<HTMLDialogElement>()
  let now = $state.raw<Assistant | null>(null)
  let saving = $state(false)
  let links = $state.raw<Links | null>(null)
  let activity = $state.raw<Activity[]>([])
  let devices = $state.raw<TrustedDevice[]>([])
  let adding = $state<string | null>(null)
  /** What adding led to, by program. */
  let notes = $state<Record<string, string>>({})

  /** Whether Claude works on a request or the check now; looked at while this is open. */
  let running = $state(false)
  $effect(() => {
    const look = () => claudeRunning().then((r) => (running = r)).catch(() => {})
    look()
    const timer = setInterval(() => box?.open && look(), 2000)
    return () => clearInterval(timer)
  })

  async function stop() {
    await attempt('Could not stop it', stopClaude)
    running = false
  }

  export function show() {
    notes = {}
    links = null
    box?.showModal()
    refresh()
    refreshLinks()
  }

  async function refresh() {
    await attempt('Could not read the settings', async () => {
      ;[now, activity, devices] = await Promise.all([getAssistant(), getActivity(100), trustedDevices()])
    })
  }

  async function set(change: Partial<Assistant>) {
    if (!now || saving) return
    const { enabled, ask, check, here } = { ...now, ...change }
    saving = true
    await attempt('Could not change the settings', () => setAssistant(enabled, ask, check, here))
    await refresh()
    saving = false
  }

  async function forget(device: number) {
    await attempt('Could not forget the device', () => forgetDevice(device))
    await refresh()
  }
  const day = (ts: number) => new Date(ts * 1000).toLocaleDateString(undefined, { day: 'numeric', month: 'short' })

  async function refreshLinks() {
    links = (await attempt('Could not look at the Claude programs', getLinks)) ?? links
  }

  async function add(target: 'code' | 'desktop', after: string) {
    adding = target
    try {
      await addToClaude(target)
      notes[target] = after
    } catch (e) {
      notes[target] = `${e}`
    }
    adding = null
    await refreshLinks()
  }

  const ACTIONS: Record<string, string> = {
    find_chats: 'Looked for chats',
    read_chat: 'Read',
    search_messages: 'Searched',
    get_file: 'Opened a file from',
    find_files: 'Looked for files',
    send: 'Send',
    draft: 'Draft',
    forward: 'Forward to',
    poll: 'Poll in',
    change_chat: 'Changed',
    inbox: 'To-do check read your chat',
    context: 'To-do check looked back',
    apply: 'To-do check saved',
    check: 'To-do check',
    ask: 'To-do check asked you',
    request: 'Request from your chat',
    confirmed: 'Sent what you confirmed',
    refused: 'Refused a request',
    'trust device': 'Trusted a device you confirmed',
    'forget device': 'Forgot a device',
  }
  const said = (a: Activity) =>
    [`${ACTIONS[a.action] ?? a.action}${a.name ? ` “${a.name}”` : ''}`, a.detail, ['ok', 'done'].includes(a.result) ? '' : a.result].filter(Boolean).join(', ')
</script>

<dialog bind:this={box} class="sheet assistant" aria-labelledby="assistant">
  <h2 id="assistant">Assistant</h2>
  {#if now}
    <label class="switch">
      <input type="checkbox" role="switch" checked={now.enabled} disabled={saving} onchange={(e) => set({ enabled: e.currentTarget.checked })} />
      <span>Let Claude use FrigoChat</span>
    </label>
    <p>
      Ask Claude on this PC to find, read, draft and send. What Claude reads goes to Anthropic, like anything you tell it.
    </p>
    <label class="switch">
      <input type="checkbox" role="switch" checked={now.ask} disabled={!now.enabled || saving} onchange={(e) => set({ ask: e.currentTarget.checked })} />
      <span>Ask me before each send</span>
    </label>
    <label class="switch">
      <input type="checkbox" role="switch" checked={now.here} disabled={!now.enabled || saving} onchange={(e) => set({ here: e.currentTarget.checked })} />
      <span>Run the to-do check on this PC</span>
    </label>
    <p>Turn it on on one PC only, your main one. It also answers @claude in your own chat. Your PCs share the to-do list.</p>
    <label class="every">
      <span>To-do check</span>
      <select value={now.check} disabled={!now.enabled || !now.here || saving} onchange={(e) => set({ check: e.currentTarget.value as Every })}>
        <option value="hour">Every hour</option>
        <option value="two_hours">Every two hours</option>
        <option value="never">Never</option>
      </select>
    </label>
    <p>Between 9 and 18, Claude reads what's new in your own chat and keeps your to-dos. Nothing new, no check.</p>

    {#if now.here}
      <h3>Devices that can ask</h3>
      <p>Your phone and this PC. Another linked device asks once, and you reply trust from your phone.</p>
      {#each devices as d (d.device)}
        <div class="program">
          <span>Linked device {d.device} <em>until {day(d.until)}</em></span>
          <button class="add" onclick={() => forget(d.device)}>Forget</button>
        </div>
      {/each}
    {/if}

    <h3>Connected to</h3>
    {#each PROGRAMS as { target, name, after }}
      <div class="program">
        <span>{name}</span>
        {#if !links}
          <em>Looking…</em>
        {:else if links[target] === 'added'}
          <em>Added</em>
        {:else if links[target] === 'not_installed'}
          <em>Not installed</em>
        {:else}
          <button class="add" disabled={!!adding} onclick={() => add(target, after)}>{adding === target ? 'Adding…' : 'Add'}</button>
        {/if}
        {#if notes[target]}<small role="status">{notes[target]}</small>{/if}
      </div>
    {/each}

    {#if running}
      <div class="running" role="status">
        <span>Claude is working on a request or the to-do check.</span>
        <button onclick={stop}>Stop</button>
      </div>
    {/if}
    <h3>Activity</h3>
    {#if activity.length}
      <ul>
        {#each activity as a}
          <li><time>{listTime(a.ts)}</time> <span>{said(a)}</span></li>
        {/each}
      </ul>
    {:else}
      <p>Nothing yet.</p>
    {/if}
  {/if}
  <footer><button class="primary" onclick={() => box?.close()}>Close</button></footer>
</dialog>

<style>
  .assistant {
    width: 500px;
  }
  .assistant[open] {
    display: flex;
    flex-direction: column;
    max-height: calc(100vh - 40px);
  }
  .running {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-top: 18px;
    padding: 10px 12px;
    border-radius: 10px;
    background: var(--open);
  }
  .running button {
    padding: 5px 14px;
    border-radius: 8px;
    color: var(--danger);
    font-weight: 600;
  }
  .every {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-top: 16px;
    font-weight: 600;
  }
  .every select {
    padding: 5px 8px;
    border: 1px solid var(--shelf);
    border-radius: 8px;
    background: var(--door);
    color: var(--ink);
    font: inherit;
    font-weight: 400;
  }
  .switch {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-top: 16px;
    font-weight: 600;
    cursor: pointer;
  }
  .switch input {
    appearance: none;
    flex: none;
    width: 38px;
    height: 22px;
    margin: 0;
    border: 1px solid var(--quiet);
    border-radius: 11px;
    background: var(--inside);
    cursor: pointer;
  }
  .switch input::before {
    content: '';
    display: block;
    width: 14px;
    height: 14px;
    margin: 3px;
    border-radius: 50%;
    background: var(--quiet);
  }
  .switch input:checked {
    border-color: var(--green);
    background: var(--green);
  }
  .switch input:checked::before {
    margin-left: 19px;
    background: var(--on-green);
  }
  .switch input:disabled {
    opacity: 0.5;
  }
  p {
    margin: 6px 0 0 50px;
  }
  h3 {
    margin: 22px 0 6px;
    font: 600 15px var(--name-font);
  }
  h3 + p {
    margin-left: 0;
  }
  .program {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    min-height: 36px;
  }
  em {
    font-style: normal;
    color: var(--quiet);
  }
  small {
    flex-basis: 100%;
    color: var(--quiet);
    overflow-wrap: anywhere;
  }
  .add {
    padding: 5px 16px;
    border: 1px solid var(--shelf);
    border-radius: 8px;
  }
  .add:hover {
    background: var(--hover);
  }
  ul {
    flex: 1;
    min-height: 60px;
    max-height: 220px;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    list-style: none;
  }
  li {
    display: flex;
    gap: 14px;
    padding: 4px 0;
  }
  li time {
    flex: none;
    width: 82px;
    color: var(--quiet);
  }
  li span {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  footer {
    margin-top: 20px;
  }
</style>
