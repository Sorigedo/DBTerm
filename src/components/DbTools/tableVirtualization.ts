export interface TableVirtualRange {
  start: number
  end: number
  topPad: number
  bottomPad: number
}

export function calculateTableVirtualRange(
  rowCount: number,
  scrollTop: number,
  viewportHeight: number,
  rowHeight: number,
  overscan: number,
  leadingContentHeight = 0,
): TableVirtualRange {
  const bodyScrollTop = Math.max(0, scrollTop - leadingContentHeight)
  const visibleCount = Math.ceil(viewportHeight / rowHeight) + overscan * 2
  const start = Math.min(rowCount, Math.max(0, Math.floor(bodyScrollTop / rowHeight) - overscan))
  const end = Math.min(rowCount, start + visibleCount)
  return {
    start,
    end,
    topPad: start * rowHeight,
    bottomPad: Math.max(0, (rowCount - end) * rowHeight),
  }
}
