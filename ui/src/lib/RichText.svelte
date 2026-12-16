<script lang="ts">
  import { openLink } from './api'
  import { attempt } from './session.svelte'
  import { SvelteSet } from 'svelte/reactivity'
  import { HIDDEN } from './secrets'
  import { marks, parse } from './text'

  /** `mark`: words to mark, as a search found them. */
  let { text, mark = '' }: { text: string; mark?: string } = $props()
  /** The keys and passwords clicked to be shown. */
  const shown = new SvelteSet<number>()

  function follow(e: MouseEvent, url: string) {
    e.preventDefault()
    attempt('Could not open the link', () => openLink(url))
  }
</script>

<!-- No line breaks between the pieces: they would show up as spaces. -->
{#each parse(text) as p, i}{#if p.secret && !shown.has(i)}<button class="secret" title="Hidden key or password: click to show" onclick={() => shown.add(i)}
      >{HIDDEN}</button
    >{:else if p.href}<a href={p.href} onclick={(e) => follow(e, p.href!)} onauxclick={(e) => follow(e, p.href!)}>{p.text}</a
    >{:else if p.code}<code>{p.text}</code>{:else}<span class:bold={p.bold} class:italic={p.italic} class:strike={p.strike}
      >{#if mark}{#each marks(p.text, mark) as m}{#if m.hit}<mark>{m.text}</mark>{:else}{m.text}{/if}{/each}{:else}{p.text}{/if}</span
    >{/if}{/each}

<style>
  a {
    color: var(--read);
  }
  .secret {
    padding: 0 3px;
    border: none;
    border-radius: 4px;
    background: color-mix(in srgb, currentColor 12%, transparent);
    color: inherit;
    font: inherit;
    letter-spacing: 1px;
    cursor: pointer;
  }
  .secret:hover {
    background: color-mix(in srgb, currentColor 20%, transparent);
  }
  mark {
    border-radius: 3px;
    background: light-dark(#ffe08a, #7a5a00);
    color: inherit;
  }
  code {
    font-family: 'Cascadia Mono', Consolas, monospace;
    font-size: 0.92em;
  }
  .bold {
    font-weight: 650;
  }
  .italic {
    font-style: italic;
  }
  .strike {
    text-decoration: line-through;
  }
</style>
