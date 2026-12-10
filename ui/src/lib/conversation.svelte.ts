import { getMessage, getMessages, type Jid, type MessageView } from './api'
import { mergeNewest } from './merge'

const PAGE = 60

/** The messages of the open chat, oldest first. */
export class Conversation {
  messages = $state.raw<MessageView[]>([])
  /** The last change added older messages, so the view must keep its place. */
  grewAtTop = $state(false)

  private reachedStart = false
  private loadingOlder = false
  private refreshWaiting = false
  /** One change at a time, so that a slow answer never overwrites a newer one. */
  private last: Promise<unknown> = Promise.resolve()

  constructor(readonly chat: Jid) {}

  private next(change: () => Promise<void>): Promise<void> {
    const result = this.last.then(change)
    this.last = result.catch(() => {})
    return result
  }

  /** Loads the newest messages. */
  async refresh() {
    if (this.refreshWaiting) return
    this.refreshWaiting = true
    await this.next(async () => {
      this.refreshWaiting = false
      const page = await getMessages(this.chat, null, PAGE)
      const merged = mergeNewest(this.messages, page)
      if (merged === page) this.reachedStart = page.length < PAGE
      this.grewAtTop = false
      this.messages = merged
    })
  }

  async loadOlder() {
    if (this.loadingOlder || this.reachedStart || !this.messages.length) return
    this.loadingOlder = true
    try {
      await this.next(async () => {
        const older = await getMessages(this.chat, this.messages[0].ts, PAGE)
        this.reachedStart = older.length < PAGE
        if (!older.length) return
        this.grewAtTop = true
        this.messages = [...older, ...this.messages]
      })
    } finally {
      this.loadingOlder = false
    }
  }

  async update(id: string) {
    await this.next(async () => {
      if (!this.messages.some((m) => m.id === id)) return
      const fresh = await getMessage(this.chat, id)
      if (fresh) this.messages = this.messages.map((m) => (m.id === id ? fresh : m))
    })
  }
}
