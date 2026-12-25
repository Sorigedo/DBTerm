export const EXPORT_SIZE_ROW_COUNT = 20_000

export const EXPORT_SIZE_SAMPLE = {
  columns: ['id', 'value'],
  rows: Array.from({ length: EXPORT_SIZE_ROW_COUNT }, (_, index) => [
    `row${String(index).padStart(6, '0')}`,
    `value-${index}`,
  ]),
}
