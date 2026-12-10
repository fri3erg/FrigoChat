import type { Jid } from './api'

/** What any part of the window may need to know. */
export const session = $state({
  connected: false,
  me: null as Jid | null,
  /** A failed action, shown for a few seconds. */
  problem: null as string | null,
})

let timer: ReturnType<typeof setTimeout>

/** Runs something the user asked for, and says so when it fails. */
export async function attempt<T>(failure: string, action: () => Promise<T>): Promise<T | undefined> {
  try {
    return await action()
  } catch (e) {
    session.problem = `${failure}: ${e instanceof Error ? e.message : e}`
    clearTimeout(timer)
    timer = setTimeout(() => (session.problem = null), 6000)
  }
}
