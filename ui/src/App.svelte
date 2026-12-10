<script lang="ts">
  // Bare on purpose: shows that the commands and events work. Task 7 builds the real interface.
  import { getStatus, listChats, onEvent, type Chat, type UiEvent } from './lib/api'

  let status = $state<UiEvent | null>(null)
  let chats = $state<Chat[]>([])

  function handle(event: UiEvent) {
    if (event.type === 'chats_changed') listChats().then((c) => (chats = c))
    if (event.type === 'qr' || event.type === 'connection' || event.type === 'logged_out') status = event
  }

  onEvent(handle).then(async () => {
    status = await getStatus()
    chats = await listChats()
  })
</script>

<h1>FrigoChat</h1>
<p>
  {#if status?.type === 'connection'}{status.data.state}
  {:else if status?.type === 'qr'}waiting for the QR code to be scanned
  {:else}starting{/if}
</p>
<p>{chats.length} chats</p>
