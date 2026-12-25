export type ExportFormat = 'csv' | 'tsv' | 'jsonl' | 'sql' | 'json' | 'md' | 'xlsx' | 'parquet'
export type CachedTextFormat = Exclude<ExportFormat, 'xlsx' | 'parquet'>

type CachedResult = { columns: string[]; rows: (string | null)[][] }

function cachedCsv(value: string | null): string {
  if (value === null) return ''
  return /[",\n\r]/.test(value) ? `"${value.replace(/"/g, '""')}"` : value
}

function* cachedDelimitedCellChunks(value: string | null): Generator<string> {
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

function cachedSql(value: string | null): string {
  if (value === null) return 'NULL'
  if (/^-?\d+(\.\d+)?$/.test(value)) return value
  return `'${value.replace(/'/g, "''")}'`
}

export function canReuseCachedResult(format: ExportFormat): format is Exclude<ExportFormat, 'parquet'> {
  return format !== 'parquet'
}

export function formatCachedText(result: CachedResult, format: CachedTextFormat, table: string): string {
  return Array.from(formatCachedTextChunks(result, format, table)).join('')
}

export function* formatCachedTextChunks(result: CachedResult, format: CachedTextFormat, table: string): Generator<string> {
  const { columns, rows } = result
  const delimiter = format === 'tsv' ? '\t' : ','
  if (format === 'csv' || format === 'tsv') {
    yield `${columns.map(cachedCsv).join(delimiter)}\n`
    if (rows.length === 0) yield '\n'
    for (const row of rows) {
      for (let index = 0; index < row.length; index++) {
        if (index > 0) yield delimiter
        yield* cachedDelimitedCellChunks(row[index])
      }
      yield '\n'
    }
    return
  }
  if (format === 'json') {
    if (rows.length === 0) {
      yield '[]'
      return
    }
    yield '[\n'
    for (let index = 0; index < rows.length; index++) {
      const object = Object.fromEntries(columns.map((column, columnIndex) => [column, rows[index][columnIndex] ?? null]))
      const pretty = JSON.stringify(object, null, 2).split('\n').map(line => `  ${line}`).join('\n')
      yield `${pretty}${index + 1 === rows.length ? '\n' : ',\n'}`
    }
    yield ']'
    return
  }
  if (format === 'jsonl') {
    if (rows.length === 0) yield '\n'
    for (const row of rows) {
      const object = Object.fromEntries(columns.map((column, index) => [column, row[index] ?? null]))
      yield `${JSON.stringify(object)}\n`
    }
    return
  }
  if (format === 'sql') {
    if (rows.length === 0) yield '\n'
    for (const row of rows) {
      yield `INSERT INTO ${table} (${columns.join(', ')}) VALUES (${row.map(cachedSql).join(', ')});\n`
    }
    return
  }
  const header = `| ${columns.join(' | ')} |`
  const divider = `| ${columns.map(column => '-'.repeat(Math.max(column.length, 3))).join(' | ')} |`
  yield `${header}\n${divider}\n`
  for (const row of rows) {
    yield `| ${row.map(value => (value ?? 'NULL').replace(/\|/g, '\\|').replace(/[\r\n]+/g, ' ')).join(' | ')} |\n`
  }
}

export function* boundedTextChunks(parts: Iterable<string>, maxCodeUnits = 256 * 1024): Generator<string> {
  const limit = Math.max(2, Math.floor(maxCodeUnits))
  let pending = ''
  for (const part of parts) {
    pending += part
    while (pending.length >= limit) {
      let boundary = limit
      const last = pending.charCodeAt(boundary - 1)
      if (last >= 0xd800 && last <= 0xdbff) boundary--
      yield pending.slice(0, boundary)
      pending = pending.slice(boundary)
    }
  }
  if (pending) yield pending
}

export function* boundedRowBatches<T extends readonly (string | null)[]>(
  rows: Iterable<T>,
  maxEstimatedBytes = 256 * 1024,
): Generator<T[]> {
  const limit = Math.max(1, Math.floor(maxEstimatedBytes))
  let batch: T[] = []
  let batchBytes = 0
  for (const row of rows) {
    const rowBytes = 32 + row.reduce((total, value) => total + (value?.length ?? 0) * 3 + 8, 0)
    if (batch.length > 0 && batchBytes + rowBytes > limit) {
      yield batch
      batch = []
      batchBytes = 0
    }
    batch.push(row)
    batchBytes += rowBytes
    if (batchBytes >= limit) {
      yield batch
      batch = []
      batchBytes = 0
    }
  }
  if (batch.length > 0) yield batch
}
