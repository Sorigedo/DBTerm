export interface ExportReuseResult {
  columns: string[]
  rows: unknown[][]
  truncated?: boolean
}

/** 只有结果完整且 SQL 完全一致时，导出才可以安全复用已执行结果。 */
export function canReuseExecutedResult(
  result: ExportReuseResult | null | undefined,
  targetSql: string,
  lastRunSql: string,
): boolean {
  return Boolean(result)
    && (result?.columns.length ?? 0) > 0
    && !result?.truncated
    && targetSql.trim() === lastRunSql.trim()
}
