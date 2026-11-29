import test from 'node:test'
import assert from 'node:assert/strict'
import { isNewerRelease } from './appUpdateVersion.ts'

test('stable releases compare numeric version components', () => {
  assert.equal(isNewerRelease('v0.1.28', '0.1.27'), true)
  assert.equal(isNewerRelease('v0.1.100', '0.1.27'), true)
  assert.equal(isNewerRelease('v0.2.0', '0.1.99'), true)
  assert.equal(isNewerRelease('v0.1.27', '0.1.27'), false)
  assert.equal(isNewerRelease('v0.1.26', '0.1.27'), false)
  assert.equal(isNewerRelease('v0.1.28-beta.1', '0.1.27'), false)
  assert.equal(isNewerRelease('invalid', '0.1.27'), false)
  assert.equal(isNewerRelease('v0.1.28', 'invalid'), false)
})
