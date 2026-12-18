/** The parts of an audio element the player uses. */
export interface Sound {
  src: string
  currentTime: number
  duration: number
  paused: boolean
  play(): Promise<void>
  pause(): void
  addEventListener(type: string, fn: () => void): void
}

export interface Heard {
  paused: boolean
  at: number
  length: number
}

const SILENT: Heard = { paused: true, at: 0, length: 0 }

/**
 * The one sound that plays, kept outside the messages: a message scrolled away or another chat opened doesn't stop
 * it. Starting another sound stops the one before, as on the phone.
 */
export class Playing {
  /** The message whose sound is loaded. */
  key: string | null = null
  private gone?: () => void
  private sound: Sound

  constructor(sound: Sound, changed: () => void = () => {}) {
    this.sound = sound
    for (const type of ['play', 'pause', 'ended', 'timeupdate', 'loadedmetadata', 'error']) {
      sound.addEventListener(type, () => {
        if (type === 'ended') this.sound.currentTime = 0
        if (type === 'error') {
          const gone = this.gone
          this.gone = undefined
          this.key = null
          gone?.()
        }
        changed()
      })
    }
  }

  /** Plays or pauses the sound of a message. `gone` is told once if its file can't be played. */
  toggle(key: string, src: string, gone?: () => void) {
    if (this.load(key, src, gone) || this.sound.paused) this.sound.play().catch(() => {})
    else this.sound.pause()
  }

  /** Moves to a second of a message's sound; another message's sound is picked, paused there. */
  seek(key: string, src: string, secs: number) {
    if (this.load(key, src)) this.sound.pause()
    this.sound.currentTime = secs
  }

  state(key: string): Heard {
    if (key !== this.key) return SILENT
    const length = this.sound.duration
    return { paused: this.sound.paused, at: this.sound.currentTime, length: isFinite(length) ? length : 0 }
  }

  /** Whether another sound had to be loaded. */
  private load(key: string, src: string, gone?: () => void): boolean {
    if (key === this.key) return false
    this.sound.pause()
    this.key = key
    this.gone = gone
    this.sound.src = src
    this.sound.currentTime = 0
    return true
  }
}
