import assert from 'node:assert/strict'
import test from 'node:test'
import { canReuseExecutedResult } from './exportReuse.ts'

test('完整且 SQL 相同的已执行结果可直接导出，不重复执行复杂查询', () => {
  assert.equal(canReuseExecutedResult({ columns: ['id'], rows: [[1]] }, 'select 1', 'select 1'), true)
})

test('被查询行数上限截断的结果不能冒充全量导出', () => {
  assert.equal(canReuseExecutedResult({ columns: ['id'], rows: [[1]], truncated: true }, 'select 1', 'select 1'), false)
})
