import assert from 'node:assert/strict'
import test from 'node:test'
import { createAsyncDisposables } from './asyncDisposables.ts'

test('registration failure releases successful and still-pending listeners', async () => {
  const scope = createAsyncDisposables()
  let released = 0
  let resolveLate!: (dispose: () => void) => void
  const late = scope.track(new Promise<() => void>(resolve => { resolveLate = resolve }))
  await scope.track(Promise.resolve(() => { released++ }))
  await assert.rejects(scope.track(Promise.reject(new Error('registration failed'))))
  assert.equal(released, 1)
  assert.equal(scope.isDisposed(), true)
  resolveLate(() => { released++ })
  await late
  assert.equal(released, 2)
  scope.dispose()
  assert.equal(released, 2)
})

test('closing a terminal releases listeners that finish registering afterwards', async () => {
  const scope = createAsyncDisposables()
  let released = 0
  let resolveLate!: (dispose: () => void) => void
  const late = scope.track(new Promise<() => void>(resolve => { resolveLate = resolve }))
  scope.dispose()
  resolveLate(() => { released++ })
  await late
  assert.equal(released, 1)
})

test('live listeners remain registered until their terminal is disposed', async () => {
  const scope = createAsyncDisposables()
  let released = 0
  await Promise.all([1, 2, 3].map(() => scope.track(Promise.resolve(() => { released++ }))))
  assert.equal(scope.isDisposed(), false)
  assert.equal(released, 0)
  scope.dispose()
  scope.dispose()
  assert.equal(released, 3)
})
