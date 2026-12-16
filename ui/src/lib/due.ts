/** A deadline as a date: one without a time lasts until the end of its day. */
export function dueDate(due: string): Date {
  const [day, time] = due.split('T')
  const [y, m, d] = day.split('-').map(Number)
  const [h, min] = (time ?? '23:59').split(':').map(Number)
  return new Date(y, m - 1, d, h, min)
}

/** How a deadline's chip looks: past, later today, or another day. */
export function dueKind(due: string, now: number): 'overdue' | 'today' | 'later' {
  const at = dueDate(due)
  if (at.getTime() < now) return 'overdue'
  return at.toDateString() === new Date(now).toDateString() ? 'today' : 'later'
}

/** How far a deadline is, in its largest whole unit: "in 6h", "3d ago". */
export function dueIn(due: string, now: number): string {
  const minutes = Math.round((dueDate(due).getTime() - now) / 60_000)
  const away = Math.abs(minutes)
  if (away === 0) return 'now'
  const size = away < 60 ? `${away}m` : away < 24 * 60 ? `${Math.floor(away / 60)}h` : `${Math.floor(away / (24 * 60))}d`
  return minutes > 0 ? `in ${size}` : `${size} ago`
}
