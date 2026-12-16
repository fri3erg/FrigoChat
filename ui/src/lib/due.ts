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
