/** What a hidden key or password shows until it is clicked. */
export const HIDDEN = '••••••'

/** Keys in the shapes services give them out. */
const KEYS = [
  /\b\d{6,12}:[A-Za-z0-9_-]{30,}/g, // Telegram bot
  /\bsk-[A-Za-z0-9_-]{20,}/g, // OpenAI, Anthropic
  /\b(?:gh[pousr]_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{30,})/g, // GitHub
  /\bAIza[0-9A-Za-z_-]{30,}/g, // Google
  /\b(?:AKIA|ASIA)[0-9A-Z]{16}\b/g, // Amazon
  /\bxox[abprs]-[A-Za-z0-9-]{10,}/g, // Slack
  /\b[rs]k_(?:live|test)_[A-Za-z0-9]{16,}/g, // Stripe
  /\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}/g, // signed tokens
  /-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----/g,
  // What follows a word like "password:".
  /(?<=\b(?:password|passwd|passcode|passphrase|pwd|psw|pw|pass|token|secret|api[ _-]?key|chiave)\s*[:=]\s*)\S+/gi,
  // A word with two digits and then two signs, like Mario42!?: how passwords are often made.
  // It needs two letters, so 50%) or 10:30!! stay; links stay too.
  /(?<!\S)(?!https?:|www\.)(?=\S*\p{L}\S*\p{L})\S*\d{2}[!@#$%^&*()\-_=+[\]{};:'",.<>/?\\|~`€£§°]{2}\S*/gu,
]

/** Where the keys and passwords are in a text: start and end of each, in order, not overlapping. */
export function secretRanges(text: string): [number, number][] {
  const found = KEYS.flatMap((pattern) => [...text.matchAll(pattern)].map((m): [number, number] => [m.index!, m.index! + m[0].length]))
  found.sort((a, b) => a[0] - b[0] || b[1] - a[1])
  return found.reduce<[number, number][]>((all, [start, end]) => {
    const last = all.at(-1)
    if (last && start < last[1]) last[1] = Math.max(last[1], end)
    else all.push([start, end])
    return all
  }, [])
}

/** The text with its keys and passwords replaced by dots, for previews. */
export function hideSecrets(text: string): string {
  let shown = ''
  let end = 0
  for (const [start, stop] of secretRanges(text)) {
    shown += text.slice(end, start) + HIDDEN
    end = stop
  }
  return shown + text.slice(end)
}
