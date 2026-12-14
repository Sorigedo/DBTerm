export function formatSelectedRowsTsv(rows: readonly (readonly (string | null)[])[]): string {
  return rows.map(row => row.map(value => value ?? '').join('\t')).join('\n')
}
