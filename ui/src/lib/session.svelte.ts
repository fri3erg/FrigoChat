import type { Jid } from './api'

/** What any part of the window may need to know. */
let timer: ReturnType<typeof setTimeout>

export const session = $state({
  connected: false,
  me: null as Jid | null,
  /** A failed action, shown for a few seconds. */
  problem: null as string | null,
  complain(problem: string) {
    session.problem = problem
    clearTimeout(timer)
    timer = setTimeout(() => (session.problem = null), 6000)
  },
})

/** Opens the emoji picker at a button. */
export type ShowEmojis = (button: HTMLElement, pick: (emoji: string) => void, onclose?: () => void) => void

/** Runs something the user asked for, and says so when it fails. */
export async function attempt<T>(failure: string, action: () => Promise<T>): Promise<T | undefined> {
  try {
    return await action()
  } catch (e) {
    session.complain(`${failure}: ${e instanceof Error ? e.message : e}`)
  }
}
