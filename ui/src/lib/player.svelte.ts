import { Playing, type Heard } from './playing.ts'

let version = $state(0)

/** The one player of the window, for voice notes and audio. */
export const player = new Playing(new Audio(), () => version++)

/** What a message's sound is doing, followed as it changes. */
export function heard(key: string): Heard {
  version
  return player.state(key)
}
