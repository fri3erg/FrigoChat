// Every time is in Unix seconds.
const format = (options: Intl.DateTimeFormatOptions) => {
  const f = new Intl.DateTimeFormat('en-GB', options)
  return (ts: number) => f.format(ts * 1000)
}

export const clock = format({ hour: '2-digit', minute: '2-digit' })
const weekday = format({ weekday: 'long' })
const shortDate = format({ day: '2-digit', month: '2-digit', year: 'numeric' })
export const monthLabel = format({ month: 'long', year: 'numeric' })
export const longDate = format({ day: 'numeric', month: 'long', year: 'numeric' })

/** Calendar days between a time and now. */
function daysAgo(ts: number, now: number) {
  const midnight = (t: number) => new Date(t * 1000).setHours(0, 0, 0, 0)
  return Math.round((midnight(now) - midnight(ts)) / 86_400_000)
}

function recentDay(ts: number, now: number) {
  const days = daysAgo(ts, now)
  if (days === 1) return 'Yesterday'
  if (days > 1 && days < 7) return weekday(ts)
}

export const unixNow = () => Date.now() / 1000

export function listTime(ts: number, now = unixNow()) {
  return daysAgo(ts, now) <= 0 ? clock(ts) : (recentDay(ts, now) ?? shortDate(ts))
}

export function dayLabel(ts: number, now = unixNow()) {
  return daysAgo(ts, now) <= 0 ? 'Today' : (recentDay(ts, now) ?? longDate(ts))
}
