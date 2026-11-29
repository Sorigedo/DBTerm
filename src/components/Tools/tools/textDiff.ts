export interface DiffChunkRange { fromA: number; toA: number; fromB: number; toB: number }

export function nextDiffIndex(current: number, count: number, direction: 1 | -1) {
  if (!count) return -1
  if (current < 0) return direction > 0 ? 0 : count - 1
  return (current + direction + count) % count
}

/** Use the merge engine's aligned chunks, keeping unchanged lines in exported reports. */
export function createDiffReport(left: string, right: string, chunks: readonly DiffChunkRange[]) {
  const lines = (value: string, prefix: string) => {
    if (!value) return []
    const content = value.endsWith('\n') ? value.slice(0, -1) : value
    return content.split('\n').map(line => prefix + line)
  }
  const output: string[] = []
  const append = (items: string[]) => { for (const item of items) output.push(item) }
  let position = 0
  for (const chunk of chunks) {
    append(lines(left.slice(position, chunk.fromA), '  '))
    append(lines(left.slice(chunk.fromA, chunk.toA), '- '))
    append(lines(right.slice(chunk.fromB, chunk.toB), '+ '))
    position = chunk.toA
  }
  append(lines(left.slice(position), '  '))
  return output.join('\n')
}
