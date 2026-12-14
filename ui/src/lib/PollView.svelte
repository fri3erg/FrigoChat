<script lang="ts">
  import { vote, type MessageView } from './api'
  import { attempt } from './session.svelte'

  let { message }: { message: MessageView } = $props()

  const kind = $derived(message.kind as { type: 'poll'; question: string; options: string[]; multiple: boolean })
  const tally = $derived(message.poll ?? { options: kind.options.map((o): [string, string[]] => [o, []]), mine: [] })
  const voters = $derived(new Set(tally.options.flatMap(([, names]) => names)).size)
  const most = $derived(Math.max(1, ...tally.options.map(([, names]) => names.length)))

  /** One more click on the chosen option takes it back. */
  function choose(option: string) {
    const mine = tally.mine
    let chosen: string[]
    if (kind.multiple) chosen = mine.includes(option) ? mine.filter((o) => o !== option) : [...mine, option]
    else chosen = mine.includes(option) ? [] : [option]
    attempt('Could not vote', () => vote(message.chat, message.id, chosen))
  }
</script>

<div class="poll">
  <strong class="question">{kind.question}</strong>
  <small>{kind.multiple ? 'Choose one or more' : 'Choose one'}</small>
  {#each tally.options as [option, names]}
    <button class="option" class:chosen={tally.mine.includes(option)} title={names.join(', ') || 'No votes yet'} onclick={() => choose(option)}>
      <span class="mark" class:round={!kind.multiple} aria-hidden="true"></span>
      <span class="name">{option}</span>
      <span class="count">{names.length}</span>
      <span class="bar" style:width="{(names.length / most) * 100}%"></span>
    </button>
  {/each}
  <small>{voters === 1 ? '1 person voted' : `${voters} people voted`}</small>
</div>

<style>
  .poll {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 240px;
    padding: 2px 0 4px;
  }
  .question {
    font: 600 15px var(--name-font);
  }
  small {
    color: var(--quiet);
  }
  .option {
    position: relative;
    display: grid;
    grid-template-columns: 18px 1fr auto;
    align-items: center;
    gap: 10px;
    padding: 6px 4px 10px;
    border-radius: 6px;
  }
  .option:hover {
    background: color-mix(in srgb, var(--ink) 6%, transparent);
  }
  .mark {
    width: 16px;
    height: 16px;
    border: 2px solid var(--quiet);
    border-radius: 4px;
  }
  .mark.round {
    border-radius: 50%;
  }
  .chosen .mark {
    border-color: var(--green);
    background: var(--green);
    box-shadow: inset 0 0 0 2px var(--theirs);
  }
  .count {
    font: 13px var(--name-font);
    color: var(--quiet);
  }
  .bar {
    position: absolute;
    left: 32px;
    bottom: 3px;
    height: 4px;
    max-width: calc(100% - 36px);
    border-radius: 2px;
    background: var(--green);
  }
</style>
