export function formatSelectedRowsTsv(rows: readonly (readonly (string | null)[])[]): string {
  return rows.map(row => row.map(value => value ?? '').join('\t')).join('\n')
}

export async function collectSortedRowIndices(
  keys: Iterable<string>,
  rowCount: number,
  batchSize = 16_384,
  yieldToUi: () => Promise<void> = () => new Promise(resolve => setTimeout(resolve, 0)),
): Promise<number[]> {
  const size = Math.max(1, Math.floor(batchSize))
  const indices: number[] = []
  let visited = 0
  for (const key of keys) {
    const index = Number.parseInt(key, 10)
    if (Number.isSafeInteger(index) && index >= 0 && index < rowCount) indices.push(index)
    if (++visited % size === 0) await yieldToUi()
  }
  if (indices.length < 2) return indices

  let source = indices
  let target = new Array<number>(indices.length)
  for (let width = 1; width < source.length; width *= 2) {
    let work = 0
    for (let start = 0; start < source.length; start += width * 2) {
      const middle = Math.min(start + width, source.length)
      const end = Math.min(start + width * 2, source.length)
      let left = start
      let right = middle
      let output = start
      while (left < middle && right < end) {
        target[output++] = source[left] <= source[right] ? source[left++] : source[right++]
        if (++work === size) { await yieldToUi(); work = 0 }
      }
      while (left < middle) {
        target[output++] = source[left++]
        if (++work === size) { await yieldToUi(); work = 0 }
      }
      while (right < end) {
        target[output++] = source[right++]
        if (++work === size) { await yieldToUi(); work = 0 }
      }
    }
    ;[source, target] = [target, source]
  }
  return source
}

export async function formatIndexedRowsInChunks(
  count: number,
  formatRow: (index: number) => string,
  separator = '\n',
  chunkSize = 2000,
  yieldToUi: () => Promise<void> = () => new Promise(resolve => {
    if (typeof requestAnimationFrame === 'function') requestAnimationFrame(() => resolve())
    else setTimeout(resolve, 0)
  }),
): Promise<string> {
  const chunks: string[] = []
  for (let start = 0; start < count; start += chunkSize) {
    const end = Math.min(count, start + chunkSize)
    const lines: string[] = []
    for (let index = start; index < end; index++) lines.push(formatRow(index))
    chunks.push(lines.join(separator))
    if (end < count) await yieldToUi()
  }
  return chunks.join(separator)
}
