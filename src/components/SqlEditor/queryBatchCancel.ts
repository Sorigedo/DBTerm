export interface CancellableBatchItem {
  result: unknown | null
  error: string
  cancelled?: boolean
  skipped?: boolean
}

/** Mutate a single known statement slot without copying a potentially huge batch. */
export function updateBatchItem<T>(items: T[], index: number, update: (item: T) => T): T[] {
  if (index >= 0 && index < items.length) items[index] = update(items[index])
  return items
}

export function markBatchSkippedFrom<T extends CancellableBatchItem>(
  items: T[],
  startIndex: number,
  message = '前序语句执行失败，后续语句未执行',
): T[] {
  for (let index = Math.max(0, startIndex); index < items.length; index++) {
    const item = items[index]
    if (item.result || item.error || item.cancelled || item.skipped) continue
    items[index] = { ...item, skipped: true, error: index === startIndex ? message : item.error }
  }
  return items
}

export function markBatchCancelledFrom<T extends CancellableBatchItem>(
  items: T[],
  startIndex: number,
  message = '查询已取消',
): T[] {
  for (let index = Math.max(0, startIndex); index < items.length; index++) {
    const item = items[index]
    if (item.result || item.error || item.cancelled) continue
    items[index] = { ...item, cancelled: true, error: index === startIndex ? message : item.error }
  }
  return items
}
