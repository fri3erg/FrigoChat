<script lang="ts">
  import type { Message } from './api'

  let { status }: { status: Message['status'] } = $props()
  const labels = { failed: 'Not sent', pending: 'Sending', sent: 'Sent', delivered: 'Delivered', read: 'Read' }
</script>

<svg class={status} viewBox="0 0 18 12" width="18" height="12" role="img" aria-label={labels[status]}>
  <title>{labels[status]}</title>
  {#if status === 'pending'}
    <circle cx="12" cy="6" r="4.6" />
    <path d="M12 3.4V6l1.7 1" />
  {:else if status === 'failed'}
    <circle cx="12" cy="6" r="5" />
    <path d="M12 3.2v3.2M12 8.7v.1" />
  {:else if status === 'sent'}
    <path d="m6 6.5 3 3L16 2" />
  {:else}
    <path d="m1.5 6.5 3 3L11.5 2M8.2 8.7l.8.8L16 2" />
  {/if}
</svg>

<style>
  svg {
    flex: none;
    fill: none;
    stroke: var(--quiet);
    stroke-width: 1.5;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .read {
    stroke: var(--read);
  }
  .failed {
    stroke: var(--danger);
  }
</style>
