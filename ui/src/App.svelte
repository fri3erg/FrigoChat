<script lang="ts">
  import { getCurrentWebview } from '@tauri-apps/api/webview'
  import { onMount } from 'svelte'
  import { answerDesk, closeChat, deleteForEveryone, getPinnedMessage, pinMessage, getMe, getMessage, getStatus, listChats, deskReady, onAgentAsk, onAgentAskExpired, onAgentDraft, onEvent, onOpenChat, openChat, type Chat, type Jid, type MessageView, type UiEvent, type Wanted } from './lib/api'
  import { actions } from './lib/actions.svelte'
  import Menu from './lib/Menu.svelte'
  import Question from './lib/Question.svelte'
  import Forward from './lib/Forward.svelte'
  import AskToSend from './lib/AskToSend.svelte'
  import ChatList from './lib/ChatList.svelte'
  import Composer, { attached, busy, stopEditing, type Draft } from './lib/Composer.svelte'
  import { draftPreview, placed, replaceable } from './lib/drafts'
  import { Conversation } from './lib/conversation.svelte'
  import ConversationView from './lib/ConversationView.svelte'
  import TodoBoard from './lib/TodoBoard.svelte'
  import QrScreen from './lib/QrScreen.svelte'
  import Gallery from './lib/Gallery.svelte'
  import EmojiPicker from './lib/EmojiPicker.svelte'
  import { plain } from './lib/emojis'
  import { loadPicture } from './lib/pictures.svelte'
  import { attempt, session } from './lib/session.svelte'

  type Status = Extract<UiEvent, { type: 'qr' | 'connection' | 'logged_out' }>

  let status = $state<Status | null>(null)
  let chats = $state.raw<Chat[]>([])
  let filter = $state('')
  /** Whether the archived chats are listed instead of the others. */
  let archive = $state(false)
  let open = $state.raw<Conversation | null>(null)
  let drafts = $state<Record<Jid, Draft>>({})
  /** The message picked with the keyboard to reply to. */
  let picked = $state<string | null>(null)
  /** The message that was clicked: the next Ctrl+Space replies to it. */
  let clicked = $state<string | null>(null)
  let searching = $state(false)
  let gallery = $state(false)
  /** A message that was searched for, marked for a moment. */
  let found = $state<string | null>(null)
  /** How many messages of the open chat were unread when it was opened. */
  let unreadAtOpen = $state(0)
  let photo = $state<string | null>(null)
  let dropping = $state(false)

  let list = $state<ChatList>()
  let view = $state<ConversationView>()
  let composer = $state<Composer>()
  let media = $state<Gallery>()
  let emojis = $state<EmojiPicker>()
  let asking = $state<AskToSend>()
  let messageMenu = $state<Menu>()
  actions.menu = (e, items) => messageMenu?.show(e, items)
  let question = $state<Question>()
  let forwarding = $state<Forward>()
  actions.forward = (message) => forwarding?.show(message)
  actions.pin = async (message, e) => {
    const pinned = await getPinnedMessage(message.chat).catch(() => null)
    const pin = (secs: number | null) => () =>
      attempt('Could not change the pin', async () => {
        await pinMessage(message.chat, message.id, secs)
        await view?.refreshPinned()
      })
    if (pinned?.id === message.id) return messageMenu?.next([{ label: 'Unpin', act: pin(null) }])
    messageMenu?.next([
      { label: 'Pin for 24 hours', act: pin(86_400) },
      { label: 'Pin for 7 days', act: pin(604_800) },
      { label: 'Pin for 30 days', act: pin(2_592_000) },
    ])
  }
  actions.edit = (message) => {
    const box = drafts[message.chat]
    if (!box) return
    picked = clicked = null
    box.editing = { id: message.id, display: message.display, before: box.editing?.before ?? box.text }
    box.quote = null
    box.text = message.text ?? message.display
    composer?.focus()
  }
  actions.remove = (message) => {
    const shown = message.display.length > 80 ? `${message.display.slice(0, 79)}…` : message.display
    question?.ask({
      title: 'Delete for everybody?',
      text: `“${shown}” will be replaced by “Deleted message” for everybody in this chat.`,
      action: 'Delete for everybody',
      act: () => attempt('Could not delete it', () => deleteForEveryone(message.chat, message.id)),
    })
  }

  const shown = $derived.by(() => {
    const wanted = plain(filter).trim()
    return wanted ? chats.filter((c) => plain(c.name).includes(wanted)) : chats.filter((c) => c.archived === archive)
  })
  // The last archived chat may have been taken out.
  $effect(() => {
    if (archive && !chats.some((c) => c.archived)) archive = false
  })
  const chat = $derived(open && chats.find((c) => c.jid === open!.chat))
  const draft = $derived(open && drafts[open.chat])
  const offline = $derived(status?.type === 'connection' && status.data.state === 'disconnected' ? status.data : null)
  /** Nothing more arrives until the user does something. */
  const stopped = $derived(status?.type === 'qr' || status?.type === 'logged_out' || (!!offline && !offline.retry))

  /** Chats where something waits to be sent. */
  const drafted = $derived(
    Object.fromEntries(
      Object.entries(drafts).flatMap(([jid, d]) => {
        const preview = jid === open?.chat ? null : draftPreview(d)
        return preview === null ? [] : [[jid, preview]]
      }),
    ) as Record<Jid, string>,
  )

  let going: string | null = null
  let unmark: ReturnType<typeof setTimeout>

  // While chats are copied from the phone, changes come much faster than anyone can read.
  let listing = false
  let listAgain = false
  async function refreshChats() {
    listAgain = true
    if (listing) return
    listing = true
    while (listAgain) {
      listAgain = false
      await attempt('Could not read the chats', async () => {
        chats = await listChats()
      })
      await new Promise((done) => setTimeout(done, 150))
    }
    listing = false
  }

  function handle(event: UiEvent) {
    switch (event.type) {
      case 'chats_changed':
        refreshChats()
        if (open && event.data.includes(open.chat)) view?.refreshPinned()
        // In a group it may also be the name of somebody who wrote there.
        if (open && (event.data.includes(open.chat) || chat?.is_group)) open.refresh()
        break
      case 'message_updated':
        if (event.data.chat !== open?.chat) break
        open.update(event.data.id)
        media?.update(event.data.id)
        break
      case 'stickers_changed':
        composer?.refreshStickers()
        break
      case 'picture_changed':
        loadPicture(event.data)
        break
      case 'qr':
      case 'connection':
      case 'logged_out':
        status = event
        session.connected = event.type === 'connection' && event.data.state === 'connected'
        if (session.connected) getMe().then((me) => (session.me = me))
    }
  }

  /** Whether the to-dos are shown in place of a chat. */
  let todos = $state(false)
  function showTodos() {
    if (open) close()
    todos = true
  }

  async function openJid(jid: Jid) {
    todos = false
    gallery = false
    if (open?.chat === jid) return composer?.focus()
    picked = found = clicked = null
    searching = false
    drafts[jid] ??= { text: '', quote: null, files: [] }
    // Before opening: opening marks them read.
    unreadAtOpen = chats.find((c) => c.jid === jid)?.unread ?? 0
    const conversation = new Conversation(jid)
    open = conversation
    await attempt('Could not open the chat', async () => {
      await conversation.refresh()
      if (open === conversation) await openChat(jid)
    })
    if (open === conversation) composer?.focus()
  }

  /** Opens the chat of a message that was searched for, at that message. */
  async function openMessage(message: MessageView) {
    await openJid(message.chat)
    await goTo(message)
  }

  /** Shows a message of the open chat. */
  async function goTo(message: MessageView) {
    gallery = false
    const conversation = open
    if (conversation?.chat !== message.chat) return
    going = message.id
    await attempt('Could not go to the message', () => conversation.reach(message.ts))
    // Another one may have been asked for meanwhile.
    if (open !== conversation || going !== message.id) return
    found = message.id
    await view?.center(message.id)
    clearTimeout(unmark)
    unmark = setTimeout(() => (found = null), 3000)
  }

  /** Puts what the assistant wrote in the message box, unless something is there. */
  async function takeDraft({ id, draft: { chat: jid, text, files, quoted } }: Wanted) {
    // Not under the user's hands: what they are typing would go there.
    if (jid === open?.chat && document.hasFocus()) return answerDesk(id, 'open')
    const quote = quoted ? await getMessage(jid, quoted).catch(() => null) : null
    // Its own earlier draft, as it left it, the assistant may replace; never what the user wrote.
    if (!replaceable(drafts[jid]) || busy.has(jid)) return answerDesk(id, 'in_use')
    drafts[jid] = placed({ text, quote, files: files.map(attached) })
    await answerDesk(id, 'yes')
    if (!document.hasFocus()) await openJid(jid)
  }

  /** After a send, the search that found the chat is done with. */
  function sent() {
    view?.toBottom()
    filter = ''
  }

  function close() {
    open = null
    picked = clicked = null
    searching = gallery = false
    attempt('Could not close the chat', closeChat)
  }

  /** Opens the chat above or below the open one. */
  function move(by: 1 | -1) {
    const at = shown.findIndex((c) => c.jid === open?.chat)
    const index = at < 0 ? 0 : Math.min(Math.max(at + by, 0), shown.length - 1)
    if (!shown[index]) return
    list?.reveal(index)
    openJid(shown[index].jid)
  }

  function quote(message: MessageView) {
    picked = clicked = null
    if (draft) draft.quote = message
    composer?.focus()
  }

  function pick(message: MessageView | undefined) {
    if (!message) return
    picked = message.id
    view?.reveal(message.id)
  }

  /** Keys while a message to reply to is being picked. Returns whether the key was used. */
  function pickKey(e: KeyboardEvent, messages: MessageView[]): boolean {
    const at = messages.findIndex((m) => m.id === picked)
    if (e.key === 'ArrowUp') {
      if (at <= 5) open?.loadOlder()
      pick(messages[Math.max(at - 1, 0)])
    } else if (e.key === 'ArrowDown') pick(messages[Math.min(at + 1, messages.length - 1)])
    else if (e.key === 'Enter' || (e.ctrlKey && e.code === 'Space')) quote(messages[at] ?? messages[messages.length - 1])
    else if (e.key === 'Escape') picked = null
    else {
      // Typing goes on with the message.
      if (e.key.length === 1 && !e.ctrlKey) picked = null
      return false
    }
    return true
  }

  function escape() {
    if (photo) photo = null
    else if (gallery) gallery = false
    else if (searching) {
      searching = false
      composer?.focus()
    } else if (clicked) clicked = null
    else if (filter) {
      filter = ''
      composer?.focus()
    } else if (draft?.editing) stopEditing(draft)
    else if (draft?.quote) draft.quote = null
    else if (open) close()
  }

  /** Returns whether the key was used. */
  function key(e: KeyboardEvent): boolean {
    if (photo) {
      if (e.key === 'Escape') photo = null
      return e.key === 'Escape'
    }
    if (gallery && e.key !== 'Escape' && !e.ctrlKey && !e.altKey) return false
    const replyKey = e.ctrlKey && e.code === 'Space'
    if (picked && open && !e.altKey && (replyKey || !e.ctrlKey)) return pickKey(e, open.messages)
    if (e.ctrlKey && e.key.toLowerCase() === 'f' && open) {
      gallery = false
      if (searching) view?.focusSearch()
      searching = true
    } else if (replyKey && open) {
      gallery = false
      const chosen = open.messages.find((m) => m.id === clicked)
      if (chosen) {
        quote(chosen)
        return true
      }
      composer?.focus()
      pick(open.messages.find((m) => m.id === draft?.quote?.id) ?? open.messages.at(-1))
    } else if (e.ctrlKey && e.key.toLowerCase() === 'k') list?.focusFilter()
    else if (e.altKey && e.key === 'ArrowDown') move(1)
    else if (e.altKey && e.key === 'ArrowUp') move(-1)
    else if (e.key === 'Escape') escape()
    else return false
    return true
  }

  function keydown(e: KeyboardEvent) {
    // The composer keeps the keys while it lists people to tag.
    if (stopped || e.isComposing || document.querySelector('dialog[open], .mentions')) return
    if (!key(e)) return
    e.preventDefault()
    // The message box must not also send on this Enter.
    e.stopPropagation()
  }

  onMount(() => {
    const stops = [
      onEvent(handle),
      onAgentDraft((wanted) => attempt('Could not take the draft', () => takeDraft(wanted))),
      onAgentAsk((wanted) => asking?.ask(wanted)),
      onAgentAskExpired((id) => asking?.expire(id)),
      onOpenChat((jid) => {
        photo = null
        document.querySelector<HTMLDialogElement>('dialog[open]')?.close()
        openJid(jid)
      }),
      getCurrentWebview().onDragDropEvent(({ payload }) => {
        const writable = !!draft && !chat?.left
        dropping = writable && (payload.type === 'enter' || payload.type === 'over')
        if (payload.type !== 'drop' || !writable) return
        draft.files.push(...payload.paths.map(attached))
        composer?.focus()
      }),
    ]
    attempt('Could not start', async () => {
      await Promise.all(stops)
      await deskReady()
      const now = await getStatus()
      if (now && !status) handle(now)
      await refreshChats()
    })
    return () => stops.forEach((stop) => stop.then((f) => f()))
  })
</script>

<svelte:window onkeydowncapture={keydown} />

{#if stopped}
  <QrScreen
    code={status?.type === 'qr' ? status.data : null}
    reason={offline?.reason ?? 'This PC is no longer linked to your phone. Connect to get a new QR code. The messages already here are kept.'}
  />
{:else}
  <div class="app">
    <ChatList bind:this={list} bind:filter bind:archive chats={shown} all={chats} {drafted} open={open?.chat ?? null} offline={offline?.reason ?? null} onopen={openJid} onmessage={openMessage} {todos} ontodos={showTodos} />
    <main>
      {#if todos}
        <TodoBoard />
      {:else if open && chat && draft}
        {#key open}
          <ConversationView
            bind:this={view}
            {chat}
            conversation={open}
            selected={picked}
            {found}
            unread={unreadAtOpen}
            {clicked}
            {searching}
            onclicked={(message) => {
              clicked = clicked === message.id ? null : message.id
              if (!searching) composer?.focus()
            }}
            onsearch={(open) => {
              searching = open
              if (!open) composer?.focus()
            }}
            ongo={goTo}
            onmedia={() => (gallery = true)}
            onreply={quote}
            onview={(src) => (photo = src)}
            onemoji={(button, pick, onclose) => emojis?.show(button, pick, { once: true, onclose })}
          />
          {#if chat.left}
            <p class="gone">You are no longer in this group.</p>
          {:else}
            <Composer bind:this={composer} chat={chat.jid} {draft} picking={!!picked} onemoji={(button, pick, onclose) => emojis?.show(button, pick, { onclose })} onsent={sent} />
          {/if}
        {/key}
        {#if gallery}
          {#key open}
            <Gallery bind:this={media} chat={chat.jid} onview={(src) => (photo = src)} ongo={goTo} onclose={() => (gallery = false)} />
          {/key}
        {/if}
        {#if dropping}<div class="drop">Drop files to attach them</div>{/if}
      {:else}
        <p class="empty">Open a chat on the left, or press Ctrl+K to find one, or a message.</p>
      {/if}
    </main>
  </div>
{/if}

<EmojiPicker bind:this={emojis} />
<AskToSend bind:this={asking} />
<Menu bind:this={messageMenu} />
<Question bind:this={question} />
<Forward bind:this={forwarding} {chats} />

{#if photo}
  <div class="photo" role="dialog" aria-label="Photo">
    <button aria-label="Close photo" onclick={() => (photo = null)}><img src={photo} alt="" /></button>
  </div>
{/if}

{#if session.problem}<div class="problem" role="alert">{session.problem}</div>
{:else if session.note}<div class="problem note" role="status">{session.note}</div>{/if}

<style>
  .app {
    display: flex;
    height: 100%;
    user-select: none;
  }
  main {
    position: relative;
    display: flex;
    flex-direction: column;
    flex: 1;
    min-width: 0;
  }
  .empty {
    margin: auto;
    color: var(--quiet);
  }
  .gone {
    margin: 0;
    padding: 18px;
    border-top: 1px solid var(--shelf);
    background: var(--door);
    color: var(--quiet);
    text-align: center;
  }
  .drop {
    position: absolute;
    inset: 12px;
    display: grid;
    place-items: center;
    border: 3px dashed var(--green);
    border-radius: 16px;
    background: color-mix(in srgb, var(--door) 88%, transparent);
    font: 600 22px var(--name-font);
  }
  .photo {
    position: fixed;
    inset: 0;
    background: rgb(5 15 15 / 0.9);
  }
  .photo button {
    display: grid;
    place-items: center;
    width: 100%;
    height: 100%;
    cursor: zoom-out;
  }
  .photo img {
    max-width: 94vw;
    max-height: 94vh;
  }
  .note {
    background: var(--door) !important;
    color: var(--ink) !important;
    border: 1px solid var(--shelf);
  }
  .problem {
    position: fixed;
    left: 50%;
    bottom: 84px;
    max-width: 560px;
    padding: 10px 18px;
    border-radius: 10px;
    background: light-dark(#2b1513, #ffdad6);
    color: light-dark(#fff, #410e0b);
    transform: translateX(-50%);
    overflow-wrap: anywhere;
  }
</style>
