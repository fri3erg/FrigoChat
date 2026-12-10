<script lang="ts">
  import { renderSVG } from 'uqr'
  import { reconnect } from './api'
  import { attempt } from './session.svelte'

  /** `code` is the QR code to show. Without one, `reason` says why. */
  let { code, reason }: { code: string | null; reason: string } = $props()
  const image = $derived(code && `data:image/svg+xml,${encodeURIComponent(renderSVG(code, { border: 2 }))}`)
</script>

<main>
  <div class="door">
    {#if image}
      <div class="note">
        <span class="magnet"></span>
        <img src={image} alt="QR code to link this PC" />
      </div>
      <div class="text">
        <h1>Link your phone</h1>
        <ol>
          <li>Open WhatsApp on your phone.</li>
          <li>Go to Settings, then Linked devices.</li>
          <li>Tap Link a device and scan this code.</li>
        </ol>
        <p>Keep the phone unlocked and online while your chats are copied over.</p>
      </div>
    {:else}
      <div class="text">
        <h1>FrigoChat is not connected</h1>
        <p>{reason}</p>
        <button class="primary" onclick={() => attempt('Could not connect', reconnect)}>Connect</button>
      </div>
    {/if}
  </div>
</main>

<style>
  main {
    height: 100%;
    display: grid;
    place-items: center;
    padding: 32px;
    overflow: auto;
  }
  .door {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: center;
    gap: 24px 56px;
    padding: 64px 56px 48px;
    border: 1px solid var(--shelf);
    border-radius: 28px;
    background: var(--door);
  }
  .note {
    position: relative;
    width: 264px;
    padding: 14px;
    background: #fff;
    transform: rotate(-1.5deg);
    box-shadow: 0 2px 10px rgb(10 40 40 / 0.22);
  }
  .note img {
    display: block;
    width: 100%;
  }
  .magnet {
    position: absolute;
    top: -17px;
    left: 50%;
    width: 34px;
    height: 34px;
    margin-left: -17px;
    border-radius: 50%;
    background: var(--green);
    box-shadow:
      inset 0 -3px 0 rgb(0 0 0 / 0.14),
      0 3px 5px rgb(10 40 40 / 0.3);
  }
  .text {
    max-width: 320px;
  }
  h1 {
    margin: 0 0 12px;
    font: 600 28px/1.15 var(--name-font);
  }
  ol {
    margin: 0;
    padding-left: 20px;
  }
  li {
    margin: 6px 0;
  }
  p {
    margin: 16px 0;
    color: var(--quiet);
  }
</style>
