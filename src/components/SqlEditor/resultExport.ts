export type ResultTextFormat = 'csv' | 'json' | 'sql' | 'md'

function csvEscape(value: string | null): string {
  if (value === null) return ''
  return /[",\n\r]/.test(value) ? `"${value.replace(/"/g, '""')}"` : value
}

function* csvCellChunks(value: string | null): Generator<string> {
  if (value === null) return
  const quote = /[",\n\r]/.test(value)
  if (quote) yield '"'
  for (let offset = 0; offset < value.length;) {
    let end = Math.min(value.length, offset + 32 * 1024)
    const last = value.charCodeAt(end - 1)
    if (end < value.length && last >= 0xd800 && last <= 0xdbff) end--
    const part = value.slice(offset, end)
    yield quote ? part.replace(/"/g, '""') : part
    offset = end
  }
  if (quote) yield '"'
}

export function* formatResultTextChunks(
  columns: readonly string[],
  rows: Iterable<readonly (string | null)[]>,
  format: ResultTextFormat,
  totalRows: number,
  formatSqlRow: (row: readonly (string | null)[]) => string,
): Generator<string> {
  if (format === 'csv') {
    yield `${columns.map(csvEscape).join(',')}\n`
    if (totalRows === 0) yield '\n'
    for (const row of rows) {
      for (let index = 0; index < row.length; index++) {
        if (index > 0) yield ','
        yield* csvCellChunks(row[index])
      }
      yield '\n'
    }
    return
  }
  if (format === 'json') {
    if (totalRows === 0) {
      yield '[]'
      return
    }
    yield '[\n'
    let index = 0
    for (const row of rows) {
      const object = Object.fromEntries(columns.map((column, columnIndex) => [column, row[columnIndex]]))
      const pretty = JSON.stringify(object, null, 2).split('\n').map(line => `  ${line}`).join('\n')
      yield `${pretty}${index + 1 === totalRows ? '\n' : ',\n'}`
      index++
    }
    yield ']'
    return
  }
  if (format === 'sql') {
    yield `-- 共 ${totalRows} 行，请将 your_table 替换为实际表名\n`
    let index = 0
    for (const row of rows) {
      yield `${index > 0 ? '\n' : ''}${formatSqlRow(row)}`
      index++
    }
    yield '\n'
    return
  }
  const header = `| ${columns.join(' | ')} |`
  const divider = `| ${columns.map(column => '-'.repeat(Math.max(column.length, 3))).join(' | ')} |`
  yield `${header}\n${divider}\n`
  for (const row of rows) {
    yield `| ${row.map(value => (value ?? 'NULL').replace(/\|/g, '\\|')).join(' | ')} |\n`
  }
}
