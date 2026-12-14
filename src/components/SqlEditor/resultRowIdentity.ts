export interface ResultRowIdentity<T> { row: T; sourceIndex: number }

export interface ResultRowView<T> { rows: T[]; sourceIndices: number[] | null }

export function narrowResultCandidates(
  previousSourceIndices: readonly number[] | null,
  previousQuery: string,
  nextQuery: string,
  previousColumn: number,
  nextColumn: number,
  sortUnchanged = true,
): readonly number[] | undefined {
  const previousNeedle = previousQuery.trim().toLowerCase()
  const nextNeedle = nextQuery.trim().toLowerCase()
  if (!sortUnchanged || previousColumn !== nextColumn || !previousNeedle
    || nextNeedle.length <= previousNeedle.length || !nextNeedle.startsWith(previousNeedle)) return undefined
  return previousSourceIndices ?? undefined
}

export function isResultViewSettled(
  filterText: string,
  deferredFilterText: string,
  filterCol: number,
  deferredFilterCol: number,
  sortCol: number,
  deferredSortCol: number,
  sortAsc: boolean,
  deferredSortAsc: boolean,
): boolean {
  return filterText === deferredFilterText
    && filterCol === deferredFilterCol
    && sortCol === deferredSortCol
    && sortAsc === deferredSortAsc
}

/** Reuse untouched rows; filtered/sorted views store numbers, not one object per row. */
export function projectResultView<T>(
  rows: T[], include?: (row: T) => boolean, compare?: (left: T, right: T) => number,
  candidates?: readonly number[],
): ResultRowView<T> {
  if (!include && !compare) return { rows, sourceIndices: null }
  const indices: number[] = []
  if (candidates) {
    for (const i of candidates) if (!include || include(rows[i])) indices.push(i)
  } else {
    for (let i = 0; i < rows.length; i++) if (!include || include(rows[i])) indices.push(i)
  }
  if (compare) indices.sort((a, b) => compare(rows[a], rows[b]))
  return { rows: indices.map(index => rows[index]), sourceIndices: indices }
}

export function sourceIndexAt<T>(view: ResultRowView<T>, index: number): number {
  return index < 0 || index >= view.rows.length ? -1 : view.sourceIndices?.[index] ?? index
}

export function visibleIndexOf<T>(view: ResultRowView<T>, sourceIndex: number): number {
  return view.sourceIndices ? view.sourceIndices.indexOf(sourceIndex)
    : sourceIndex >= 0 && sourceIndex < view.rows.length ? sourceIndex : -1
}

export function viewRangeSourceIndices<T>(view: ResultRowView<T>, first: number, last: number): number[] {
  const a = visibleIndexOf(view, first), b = visibleIndexOf(view, last)
  if (a < 0 || b < 0) return []
  const start = Math.min(a, b), end = Math.max(a, b)
  return view.sourceIndices ? view.sourceIndices.slice(start, end + 1)
    : Array.from({ length: end - start + 1 }, (_, i) => start + i)
}

export function projectResultRows<T>(
  rows: readonly T[], include: (row: T) => boolean, compare?: (left: T, right: T) => number,
): ResultRowIdentity<T>[] {
  const projected: ResultRowIdentity<T>[] = []
  rows.forEach((row, sourceIndex) => { if (include(row)) projected.push({ row, sourceIndex }) })
  if (compare) projected.sort((left, right) => compare(left.row, right.row))
  return projected
}

export function rowRangeSourceIndices<T>(rows: readonly ResultRowIdentity<T>[], first: number, last: number): number[] {
  const a = rows.findIndex(row => row.sourceIndex === first)
  const b = rows.findIndex(row => row.sourceIndex === last)
  if (a < 0 || b < 0) return []
  return rows.slice(Math.min(a, b), Math.max(a, b) + 1).map(row => row.sourceIndex)
}
