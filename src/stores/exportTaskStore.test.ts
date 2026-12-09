import test from 'node:test'
import assert from 'node:assert/strict'
import { useExportTaskStore } from './exportTaskStore.ts'

test('export task dock toggles independently from task updates', () => {
  useExportTaskStore.setState({ tasks: [], expanded: true })

  useExportTaskStore.getState().toggleExpanded()
  assert.equal(useExportTaskStore.getState().expanded, false)

  useExportTaskStore.getState().addTask({ connId: 'test', label: '导出', cancelable: false })
  assert.equal(useExportTaskStore.getState().expanded, true)

  useExportTaskStore.getState().toggleExpanded()
  assert.equal(useExportTaskStore.getState().expanded, false)
})
