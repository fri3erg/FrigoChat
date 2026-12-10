<script lang="ts">
  import { openLink } from './api'
  import { attempt } from './session.svelte'
  import { parse } from './text'

  let { text }: { text: string } = $props()

  function follow(e: MouseEvent, url: string) {
    e.preventDefault()
    attempt('Could not open the link', () => openLink(url))
  }
</script>

<!-- No line breaks between the pieces: they would show up as spaces. -->
{#each parse(text) as p}{#if p.href}<a href={p.href} onclick={(e) => follow(e, p.href!)} onauxclick={(e) => follow(e, p.href!)}>{p.text}</a
    >{:else if p.code}<code>{p.text}</code>{:else}<span class:bold={p.bold} class:italic={p.italic} class:strike={p.strike}>{p.text}</span>{/if}{/each}

<style>
  a {
    color: var(--read);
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
