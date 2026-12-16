<script lang="ts">
  import { openLink } from './api'
  import { attempt } from './session.svelte'
  import { marks, parse } from './text'

  /** `mark`: words to mark, as a search found them. */
  let { text, mark = '' }: { text: string; mark?: string } = $props()

  function follow(e: MouseEvent, url: string) {
    e.preventDefault()
    attempt('Could not open the link', () => openLink(url))
  }
</script>

<!-- No line breaks between the pieces: they would show up as spaces. -->
{#each parse(text) as p}{#if p.href}<a href={p.href} onclick={(e) => follow(e, p.href!)} onauxclick={(e) => follow(e, p.href!)}>{p.text}</a
    >{:else if p.code}<code>{p.text}</code>{:else}<span class:bold={p.bold} class:italic={p.italic} class:strike={p.strike}
      >{#if mark}{#each marks(p.text, mark) as m}{#if m.hit}<mark>{m.text}</mark>{:else}{m.text}{/if}{/each}{:else}{p.text}{/if}</span
    >{/if}{/each}

<style>
  a {
    color: var(--read);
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
