import test from 'node:test'
import assert from 'node:assert/strict'
import { createDiffReport, nextDiffIndex } from './textDiff.ts'

test('inserted line leaves following unchanged content aligned', () => {
  assert.equal(createDiffReport('甲\n乙\n丙', '甲\n新增\n乙\n丙', [{ fromA: 2, toA: 2, fromB: 2, toB: 5 }]), '  甲\n+ 新增\n  乙\n  丙')
})
test('deletions and replacements preserve Chinese and empty lines', () => {
  assert.equal(createDiffReport('原文\n\n删除', '修改\n', [{ fromA: 0, toA: 7, fromB: 0, toB: 3 }]), '- 原文\n- \n- 删除\n+ 修改')
  assert.equal(createDiffReport('', '', []), '')
  assert.equal(createDiffReport('相同\n', '相同\n', []), '  相同')
})
test('difference navigation wraps and starts in the requested direction', () => {
  assert.equal(nextDiffIndex(-1, 3, 1), 0)
  assert.equal(nextDiffIndex(-1, 3, -1), 2)
  assert.equal(nextDiffIndex(2, 3, 1), 0)
  assert.equal(nextDiffIndex(0, 3, -1), 2)
  assert.equal(nextDiffIndex(0, 0, 1), -1)
})
