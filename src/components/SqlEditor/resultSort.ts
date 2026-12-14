const RESULT_SORT_COLLATOR = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' })

function parseSortNumber(value: string): number | null {
  if (!/^-?(?:\d+\.?\d*|\d*\.\d+)(?:[eE][+-]?\d+)?$/.test(value)) return null
  const parsed = Number(value)
  return Number.isFinite(parsed) ? parsed : null
}

function parseSortTime(value: string): number | null {
  const text = value.trim()
  const match = text.match(
    /^(\d{4})[-/](\d{2})[-/](\d{2})(?:[ T](\d{2}):(\d{2}):(\d{2})(?:\.(\d{1,3}))?)?(?:Z|[+-]\d{2}:?\d{2})?$/,
  )
  if (!match) return null
  const [, year, month, day, hour = '0', minute = '0', second = '0', millisecond = '0'] = match
  const hasTimezone = /Z|[+-]\d{2}:?\d{2}$/.test(text)
  if (hasTimezone) {
    const parsed = Date.parse(text.replace(' ', 'T'))
    return Number.isFinite(parsed) ? parsed : null
  }
  const parsed = Date.UTC(
    Number(year),
    Number(month) - 1,
    Number(day),
    Number(hour),
    Number(minute),
    Number(second),
    Number(millisecond.padEnd(3, '0')),
  )
  return Number.isFinite(parsed) ? parsed : null
}

export function compareResultCellValues(left: string, right: string): number {
  const leftNumber = parseSortNumber(left)
  const rightNumber = parseSortNumber(right)
  if (leftNumber !== null && rightNumber !== null) return leftNumber - rightNumber
  const leftTime = parseSortTime(left)
  const rightTime = parseSortTime(right)
  if (leftTime !== null && rightTime !== null) return leftTime - rightTime
  return RESULT_SORT_COLLATOR.compare(left, right)
}
