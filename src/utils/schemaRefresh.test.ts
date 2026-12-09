import assert from 'node:assert/strict'
import test from 'node:test'
import { notifySchemaChanged, onSchemaChanged } from './schemaRefresh.ts'

test('schema notifications coalesce identical changes in one microtask', async () => {
  const events: unknown[] = []
  const restoreWindow = (globalThis as any).window
  ;(globalThis as any).window = {
    addEventListener: (_name: string, handler: (event: CustomEvent) => void) => {
      ;(globalThis as any).__schemaHandler = handler
    },
    removeEventListener: () => {},
    dispatchEvent: (event: CustomEvent) => {
      ;(globalThis as any).__schemaHandler?.(event)
      return true
    },
  }
  const off = onSchemaChanged(event => events.push(event))

  notifySchemaChanged('conn-1', 'main')
  notifySchemaChanged('conn-1', 'main')
  assert.deepEqual(events, [])
  await Promise.resolve()
  assert.deepEqual(events, [{ connectionId: 'conn-1', schema: 'main' }])

  off()
  ;(globalThis as any).window = restoreWindow
})

test('schema notifications keep different targets separate', async () => {
  const events: unknown[] = []
  const restoreWindow = (globalThis as any).window
  ;(globalThis as any).window = {
    addEventListener: (_name: string, handler: (event: CustomEvent) => void) => {
      ;(globalThis as any).__schemaHandler = handler
    },
    removeEventListener: () => {},
    dispatchEvent: (event: CustomEvent) => {
      ;(globalThis as any).__schemaHandler?.(event)
      return true
    },
  }
  const off = onSchemaChanged(event => events.push(event))

  notifySchemaChanged('conn-1', 'main')
  notifySchemaChanged('conn-2', 'main')
  await Promise.resolve()
  assert.deepEqual(events, [
    { connectionId: 'conn-1', schema: 'main' },
    { connectionId: 'conn-2', schema: 'main' },
  ])

  off()
  ;(globalThis as any).window = restoreWindow
})
