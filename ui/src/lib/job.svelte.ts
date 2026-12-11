import { leaveGroup, setArchived, type Jid } from './api'
import { attempt } from './session.svelte'

export type Task = 'archive' | 'leave'

/** Slow on purpose: WhatsApp may block an account that does many things at once. */
const PAUSE = { archive: 2500, leave: 20_000 }
const STEP = { archive: (chat: Jid) => setArchived(chat, true), leave: leaveGroup }

/** The clean-up that is running. It goes on while its dialog is closed. */
export const job = $state({ task: null as Task | null, done: 0, total: 0 })

/** Ends the pause and the job. */
let stop = () => {}
export const stopJob = () => stop()

export async function runJob(task: Task, chats: Jid[]) {
  if (job.task) return
  Object.assign(job, { task, done: 0, total: chats.length })
  let stopped = false
  const stopping = new Promise<void>((done) => (stop = () => ((stopped = true), done())))
  for (const chat of chats) {
    if (job.done) await Promise.race([stopping, new Promise((done) => setTimeout(done, PAUSE[task]))])
    if (stopped) break
    // A refusal may mean "too much": do not insist.
    const worked = await attempt('The clean-up stopped', async () => {
      await STEP[task](chat)
      return true
    })
    if (!worked) break
    job.done++
  }
  job.task = null
}
