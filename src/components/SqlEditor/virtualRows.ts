export interface VirtualRowRange {
  start: number
  end: number
  top: number
  bottom: number
}

/** Calculate a fixed-height row window without changing the underlying result list. */
export function getVirtualRowRange(
  total: number,
  scrollTop: number,
  viewportHeight: number,
  rowHeight: number,
  overscan = 12,
): VirtualRowRange {
  if (total <= 0 || rowHeight <= 0) return { start: 0, end: 0, top: 0, bottom: 0 }
  const safeTotal = Math.max(0, Math.floor(total))
  const safeScrollTop = Math.max(0, scrollTop)
  const safeViewport = Math.max(0, viewportHeight)
  const safeOverscan = Math.max(0, Math.floor(overscan))
  const start = Math.max(0, Math.min(safeTotal, Math.floor(safeScrollTop / rowHeight) - safeOverscan))
  const visibleCount = Math.ceil(safeViewport / rowHeight) + safeOverscan * 2
  const end = Math.min(safeTotal, start + visibleCount)
  return {
    start,
    end,
    top: start * rowHeight,
    bottom: Math.max(0, (safeTotal - end) * rowHeight),
  }
}
