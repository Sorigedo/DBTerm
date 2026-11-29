import test from 'node:test'
import assert from 'node:assert/strict'
import { shouldPromptUpdate } from './appUpdatePrompt.ts'

test('update prompt respects exact skipped version, delay and installed version', () => {
  assert.equal(shouldPromptUpdate('v0.2.2', '0.2.1', {}, 100), true)
  assert.equal(shouldPromptUpdate('v0.2.2', '0.2.1', { skippedVersion: '0.2.2' }, 100), false)
  assert.equal(shouldPromptUpdate('v0.2.3', '0.2.1', { skippedVersion: 'v0.2.2' }, 100), true)
  assert.equal(shouldPromptUpdate('v0.2.2', '0.2.1', { remindAfter: 200 }, 100), false)
  assert.equal(shouldPromptUpdate('v0.2.2', '0.2.1', { remindAfter: 200 }, 200), true)
  assert.equal(shouldPromptUpdate('v0.2.1', '0.2.1', {}, 100), false)
  assert.equal(shouldPromptUpdate('v0.1.27', '0.2.1', {}, 100), false)
})
