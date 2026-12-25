export interface ResultRowSelectionRange {
  start: number
  end: number
  sourceIndices: readonly number[] | null
}

export interface ResultRowSelection {
  range: ResultRowSelectionRange | null
  included: ReadonlySet<string>
  excluded: ReadonlySet<string>
}

export function emptyResultRowSelection(): ResultRowSelection {
  return { range: null, included: new Set(), excluded: new Set() }
}

export function singleResultRowSelection(key: string): ResultRowSelection {
  return { range: null, included: new Set([key]), excluded: new Set() }
}

export function rangeResultRowSelection(
  first: number,
  last: number,
  sourceIndices: readonly number[] | null,
): ResultRowSelection {
  const start = Math.max(0, Math.min(first, last))
  const end = Math.max(start, Math.max(first, last))
  const indices = sourceIndices?.slice(start, end + 1).sort((a, b) => a - b) ?? null
  return { range: { start, end, sourceIndices: indices }, included: new Set(), excluded: new Set() }
}

export function resultRowSelectionSize(selection: ResultRowSelection): number {
  const rangeSize = selection.range
    ? selection.range.sourceIndices?.length ?? selection.range.end - selection.range.start + 1
    : 0
  return rangeSize - selection.excluded.size + selection.included.size
}

export function isResultRowSelected(
  selection: ResultRowSelection,
  key: string,
): boolean {
  if (selection.included.has(key)) return true
  const range = selection.range
  const sourceIndex = Number(key)
  if (range && Number.isSafeInteger(sourceIndex)) {
    const inRange = range.sourceIndices
      ? containsSortedIndex(range.sourceIndices, sourceIndex)
      : sourceIndex >= range.start && sourceIndex <= range.end
    if (inRange) return !selection.excluded.has(key)
  }
  return selection.included.has(key)
}

function containsSortedIndex(indices: readonly number[], value: number): boolean {
  let low = 0
  let high = indices.length
  while (low < high) {
    const middle = low + Math.floor((high - low) / 2)
    if (indices[middle] < value) low = middle + 1
    else high = middle
  }
  return indices[low] === value
}

export function toggleResultRowSelection(
  selection: ResultRowSelection,
  key: string,
  _visibleIndex?: number,
): ResultRowSelection {
  const sourceIndex = Number(key)
  const range = selection.range
  const inRange = range !== null && Number.isSafeInteger(sourceIndex) && (range.sourceIndices
    ? containsSortedIndex(range.sourceIndices, sourceIndex)
    : sourceIndex >= range.start && sourceIndex <= range.end)

  if (inRange) {
    const excluded = new Set(selection.excluded)
    const included = new Set(selection.included)
    included.delete(key)
    if (excluded.has(key)) excluded.delete(key)
    else excluded.add(key)
    return { ...selection, included, excluded }
  }

  const included = new Set(selection.included)
  if (included.has(key)) included.delete(key)
  else included.add(key)
  return { ...selection, included }
}

export function* iterateResultRowSelection(selection: ResultRowSelection): IterableIterator<string> {
  const range = selection.range
  if (range) {
    const count = range.sourceIndices?.length ?? range.end - range.start + 1
    for (let offset = 0; offset < count; offset++) {
      const sourceIndex = range.sourceIndices?.[offset] ?? range.start + offset
      const key = String(sourceIndex)
      if (!selection.excluded.has(key)) yield key
    }
  }
  yield* selection.included
}
